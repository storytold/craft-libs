//! Drawing state shared by the WMF and EMF readers: window/viewport mapping and the EMF world
//! transform, pen and brush selection through an object table, the DC save stack and path brackets.
//! Output is device-space items; `lib.rs` maps them into the picture frame.

use std::sync::{Arc, OnceLock};

use crate::clip::Rects;
use crate::combine::{self, Combine, MAX_REGION_RECTS};
use crate::dib::Rgba;
use crate::geom::{Op, P, lead_cubic};
use crate::plusclip::STEPS_PER_POINT;
use crate::text::{ETO_CLIPPED, ETO_OPAQUE, Font, TA_UPDATECP, Text, align};
use crate::{Blend, Cap, Join, LineStyle, MAX_BYTES, MAX_ITEMS, MAX_OBJECTS, MAX_PATH_OPS, MAX_STACK, budget, clip, frame, limits, rop};

pub(crate) const MM_TEXT: u32 = 1;
const MM_ISOTROPIC: u32 = 7;
const MM_ANISOTROPIC: u32 = 8;
const STOCK: u32 = 0x8000_0000;
pub(crate) const PS_NULL: u32 = 5;
/// Pen style bits; the rest of the style word holds end-cap, join and type flags.
pub(crate) const PS_STYLE_MASK: u32 = 0x0F;
pub(crate) const BS_SOLID: u32 = 0;
/// Cells on the longer side of a computed (gradient or texture) fill tile.
const SHADE_RES: usize = 128;
pub(crate) const BS_NULL: u32 = 1;
pub(crate) const BS_HATCHED: u32 = 2;
/// BS_PATTERN, BS_DIBPATTERN and BS_DIBPATTERNPT: the brush paints a bitmap tile.
const BS_PATTERN: u32 = 3;
const BS_DIBPATTERN: u32 = 5;
const BS_DIBPATTERNPT: u32 = 6;
const WINDING: u32 = 2;
/// The mix modes that SETROP2 takes.
pub(crate) const R2_MODES: std::ops::RangeInclusive<u32> = 1..=16;
/// SETROP2 mix modes. R2_NOP leaves the destination alone: outlines and fills draw nothing.
/// R2_NOT inverts what is below. R2_XORPEN and R2_MASKPEN draw the classic see-through shadow (XOR a
/// colour, AND a pattern, XOR the colour again); the others draw as R2_COPYPEN and are counted.
const R2_NOT: u32 = 6;
const R2_XORPEN: u32 = 7;
const R2_MASKPEN: u32 = 9;
const R2_NOP: u32 = 11;
pub(crate) const R2_COPYPEN: u32 = 13;
/// SETBKMODE OPAQUE: text cells and hatch gaps are filled with the background colour.
const OPAQUE: u32 = 2;
/// Truth tables of raster operations that fill (see `rop.rs`).
const PATCOPY: u8 = 0xF0;
const BLACKNESS: u8 = 0x00;
const WHITENESS: u8 = 0xFF;
/// Device pixels per millimetre assumed for WMF (96 dpi), and for EMF files without a device size.
const DEFAULT_PX_PER_MM: f64 = 96.0 / 25.4;

/// Affine transform `[m11, m12, m21, m22, dx, dy]` in EMF XFORM order: `x' = x·m11 + y·m21 + dx`.
pub(crate) type Xform = [f64; 6];
const IDENTITY: Xform = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a` then `b` in EMF row-vector convention: the matrix product `a × b`.
pub(crate) fn mul(a: Xform, b: Xform) -> Xform {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Pen {
    /// The whole PS_* style word: line style (low nibble), end cap (0xF00) and join (0xF000).
    pub style: u32,
    /// Logical width; 0 means a cosmetic one-pixel hairline.
    pub width: f64,
    pub color: [u8; 4],
    /// PS_USERSTYLE dash and gap lengths (logical units; device pixels for a cosmetic pen).
    pub entries: Vec<f64>,
}

impl Pen {
    pub fn new(style: u32, width: f64, color: [u8; 4]) -> Self {
        Pen { style, width, color, entries: Vec::new() }
    }
}

/// PS_USERSTYLE entries kept from one pen (GDI allows 16).
pub(crate) const MAX_DASH_ENTRIES: usize = 16;
/// Clip paths nested on one device context. One more merges them into one path.
pub(crate) const MAX_CLIP_PATHS: usize = 32;
/// Clip paths remembered, so a file that goes back and forth between a few clips holds each once.
const KEPT_CLIPS: usize = 16;
/// Steps of work charged for each rectangle a region record combines with the clip (it is mapped,
/// sorted, made a figure of a path and compared with the clips remembered) or paints, and for each
/// shape of a gradient record.
pub(crate) const STEPS_PER_RECT: usize = 32;
const PS_DASH: u32 = 1;
const PS_DOT: u32 = 2;
const PS_DASHDOT: u32 = 3;
const PS_DASHDOTDOT: u32 = 4;
const PS_USERSTYLE: u32 = 7;
const PS_ENDCAP_MASK: u32 = 0x0F00;
const PS_ENDCAP_SQUARE: u32 = 0x0100;
const PS_ENDCAP_FLAT: u32 = 0x0200;
const PS_JOIN_MASK: u32 = 0xF000;
const PS_JOIN_BEVEL: u32 = 0x1000;
const PS_JOIN_MITER: u32 = 0x2000;
/// GDI's default miter limit.
const DEFAULT_MITER: f64 = 10.0;

/// The clip an item is drawn under, in device units.
#[derive(Clone, Default)]
pub(crate) struct RawClip {
    /// The clip region as rectangles. None is the default clip.
    pub rects: Option<Rects>,
    /// Clip paths (SELECTCLIPPATH): the item shows inside all of them.
    pub paths: Vec<Arc<RawClipPath>>,
}

/// The clip region and the metaregion it is inside, as rectangles in device units. A clone shares
/// all three lists.
#[derive(Clone, Default)]
struct Region {
    /// None is the default clip (the whole surface). An empty list draws nothing.
    clip: Option<Rects>,
    /// The rectangle of the metaregion, if it has one. It holds one at most.
    meta: Option<Rects>,
    /// What the two leave together, which drawing is limited to (see [`Canvas::set_regions`]).
    shown: Option<Rects>,
}

/// A clip path in device units.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawClipPath {
    pub ops: Vec<Op>,
    pub even_odd: bool,
    /// The clip is everything outside the path (which then has the even-odd rule).
    pub inverse: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Brush {
    pub style: u32,
    pub color: [u8; 4],
    /// HS_* hatch style of a BS_HATCHED brush.
    pub hatch: u32,
    /// The tile of a pattern brush.
    pub pattern: Option<Arc<Pattern>>,
}

impl Brush {
    pub fn new(style: u32, color: [u8; 4]) -> Self {
        Brush { style, color, hatch: 0, pattern: None }
    }

    /// A pattern brush painting `img`. A monochrome brush paints its dark pixels in the text
    /// colour and its light ones in the background colour. None for an empty or oversized tile.
    pub fn pattern(img: Rgba, mono: bool) -> Option<Self> {
        if img.w == 0 || img.h == 0 || img.w > MAX_TILE_SIDE || img.h > MAX_TILE_SIDE || img.px.len() != img.w * img.h * 4 {
            return None;
        }
        let pattern = Arc::new(Pattern { w: img.w, h: img.h, px: img.px, mono, plain: OnceLock::new(), inverting: OnceLock::new() });
        Some(Brush { style: BS_DIBPATTERNPT, color: [0, 0, 0, 255], hatch: 0, pattern: Some(pattern) })
    }
}

/// The brush among the stock objects `i`, WHITE_BRUSH to NULL_BRUSH and DC_BRUSH.
fn stock_brush(i: u32) -> Option<Brush> {
    let solid = |v: u8| Some(Brush::new(BS_SOLID, [v, v, v, 255]));
    match i {
        0 | 18 => solid(255),
        1 => solid(192),
        2 => solid(128),
        3 => solid(64),
        4 => solid(0),
        5 => Some(Brush::new(BS_NULL, [0, 0, 0, 255])),
        _ => None,
    }
}

/// A pattern brush's tile, top-down RGBA.
#[derive(PartialEq, Debug)]
pub(crate) struct Pattern {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
    pub mono: bool,
    /// The tile as drawn when nothing recolours it, shared by every fill with this brush.
    pub plain: OnceLock<Arc<RawTile>>,
    /// The tile in white with the same alpha, for shapes that invert what is below them. None when
    /// every pixel is opaque.
    pub inverting: OnceLock<Option<Arc<RawTile>>>,
}

/// Largest pattern tile side kept (GDI brushes are typically 8×8).
pub(crate) const MAX_TILE_SIDE: usize = 256;

#[derive(Clone, Debug)]
pub(crate) enum Obj {
    Pen(Pen),
    Brush(Brush),
    Font(Arc<LogFont>),
    /// A WMF region: rectangles `[l, t, r, b]` in logical units. None is one that was not read.
    Region(Option<Arc<Vec<[f64; 4]>>>),
    /// Palettes: they take a table slot but draw nothing.
    Other,
}

/// A font object: the neutral [`Font`] and its escapement (tenths of a degree, counter-clockwise),
/// which the text transform takes.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct LogFont {
    pub font: Font,
    pub escapement: f64,
}

/// A brush tile in device units: `cell` device units across and down per tile pixel, with a tile's
/// top-left corner at `origin`.
#[derive(Debug, PartialEq)]
pub(crate) struct RawTile {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
    pub cell: [f64; 2],
    pub origin: P,
    /// See [`crate::Tile::sampled`].
    pub sampled: bool,
}

impl RawTile {
    /// A tile of square pixels laid from the device origin.
    pub fn new(w: usize, h: usize, px: Vec<u8>, cell: f64) -> RawTile {
        RawTile { w, h, px, cell: [cell; 2], origin: (0.0, 0.0), sampled: false }
    }

    /// The tile's color at a device position.
    fn at(&self, p: P) -> [u8; 4] {
        let cell = |v: f64, size: f64, n: usize| ((v / size).floor().rem_euclid(n as f64) as usize).min(n.saturating_sub(1));
        let (x, y) = (cell(p.0 - self.origin.0, self.cell[0], self.w), cell(p.1 - self.origin.1, self.cell[1], self.h));
        let i = (y * self.w + x) * 4;
        self.px.get(i..i + 4).and_then(|c| c.try_into().ok()).unwrap_or([0; 4])
    }
}

/// What a fill paints.
enum Paint {
    Solid([u8; 4]),
    Tile(Arc<RawTile>),
}

impl Paint {
    fn at(&self, p: P) -> [u8; 4] {
        match self {
            Paint::Solid(c) => *c,
            Paint::Tile(t) => t.at(p),
        }
    }
}

/// The raster operations a bitmap is drawn with, as truth tables (see `rop.rs`): `fore` where the
/// mask is set or there is no mask, `back` elsewhere.
pub(crate) struct Rops {
    pub fore: u8,
    pub back: u8,
    pub mask: Option<Mask>,
}

impl Rops {
    pub fn one(table: u8) -> Self {
        Rops { fore: table, back: table, mask: None }
    }
}

/// A one-bit bitmap that chooses between two raster operations, repeated when it is smaller than
/// the drawing.
pub(crate) struct Mask {
    /// White where the mask is set.
    pub img: Rgba,
    /// The mask pixel at the top-left corner of the drawing.
    pub org: [f64; 2],
    /// Mask pixels across and down the whole drawing.
    pub size: [f64; 2],
    /// The part of the drawing the bitmap covers, `[x, y, w, h]` with the whole as 1 by 1.
    pub part: [f64; 4],
}

impl Mask {
    /// Whether the mask is set under the point `(u, v)` of the bitmap (0 to 1 across and down).
    fn set(&self, u: f64, v: f64) -> bool {
        let at = |i: usize, t: f64, n: usize| {
            let p = self.org[i] + ((self.part[i] + t * self.part[i + 2]) * self.size[i]).floor();
            (p.rem_euclid(n as f64) as usize).min(n.saturating_sub(1))
        };
        let i = (at(1, v, self.img.h) * self.img.w + at(0, u, self.img.w)) * 4;
        self.img.px.get(i).is_some_and(|c| *c != 0)
    }
}

/// Converts a COLORREF (0x00BBGGRR) to opaque RGBA.
pub(crate) fn colorref(c: u32) -> [u8; 4] {
    [(c & 0xFF) as u8, ((c >> 8) & 0xFF) as u8, ((c >> 16) & 0xFF) as u8, 255]
}

/// Millimetres per logical unit of the metric map modes (LOMETRIC, HIMETRIC, LOENGLISH, HIENGLISH, TWIPS).
fn metric_mm(mode: u32) -> Option<f64> {
    match mode {
        2 => Some(0.1),
        3 => Some(0.01),
        4 => Some(25.4 / 100.0),
        5 => Some(25.4 / 1000.0),
        6 => Some(25.4 / 1440.0),
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Mapping {
    wo: P,
    we: P,
    vo: P,
    ve: P,
    mode: u32,
    world: Xform,
    /// Device pixels per millimetre on each axis (EMF: from szlDevice and szlMillimeters).
    px_mm: P,
}

impl Mapping {
    fn identity() -> Self {
        Mapping {
            wo: (0.0, 0.0),
            we: (1.0, 1.0),
            vo: (0.0, 0.0),
            ve: (1.0, 1.0),
            mode: MM_TEXT,
            world: IDENTITY,
            px_mm: (DEFAULT_PX_PER_MM, DEFAULT_PX_PER_MM),
        }
    }

    /// Logical point to device point: world transform, then window to viewport.
    pub fn device(&self, p: P) -> P {
        let w = self.world;
        let (x, y) = (p.0 * w[0] + p.1 * w[2] + w[4], p.0 * w[1] + p.1 * w[3] + w[5]);
        let (sx, sy) = self.ratios();
        ((x - self.wo.0) * sx + self.vo.0, (y - self.wo.1) * sy + self.vo.1)
    }

    /// Window-to-viewport scale per axis. MM_TEXT fixes the scale at 1; the metric modes use a fixed
    /// scale with y up; MM_ISOTROPIC uses one scale on both axes (the smaller magnitude, each axis's
    /// sign kept); anisotropic and unknown modes use the extents as given.
    fn ratios(&self) -> (f64, f64) {
        if self.mode == MM_TEXT {
            return (1.0, 1.0);
        }
        if let Some(mm) = metric_mm(self.mode) {
            return (mm * self.px_mm.0, -mm * self.px_mm.1);
        }
        let (rx, ry) = (ratio(self.ve.0, self.we.0), ratio(self.ve.1, self.we.1));
        if self.mode == MM_ISOTROPIC {
            let s = rx.abs().min(ry.abs());
            return (if rx < 0.0 { -s } else { s }, if ry < 0.0 { -s } else { s });
        }
        (rx, ry)
    }

    /// Approximate device length per logical length, for pen widths.
    fn scale(&self) -> f64 {
        let w = self.world;
        let det = (w[0] * w[3] - w[1] * w[2]).abs().sqrt();
        let (sx, sy) = self.ratios();
        det * (sx.abs() + sy.abs()) / 2.0
    }

    /// True when the window-to-viewport extents set the scale (the isotropic and anisotropic modes).
    pub fn uses_extents(&self) -> bool {
        matches!(self.mode, MM_ISOTROPIC | MM_ANISOTROPIC)
    }

    pub fn window_ext(&self) -> P {
        self.we
    }

    pub fn viewport_ext(&self) -> P {
        self.ve
    }

    /// The window in device units as `[x, y, w, h]` with positive extents, used as the picture frame
    /// of a plain WMF.
    pub fn window_rect(&self) -> [f64; 4] {
        let a = self.device(self.wo);
        let b = self.device((self.wo.0 + self.we.0, self.wo.1 + self.we.1));
        [a.0.min(b.0), a.1.min(b.1), (b.0 - a.0).abs(), (b.1 - a.1).abs()]
    }
}

fn ratio(num: f64, den: f64) -> f64 {
    if den == 0.0 { 1.0 } else { num / den }
}

/// Output of drawing, in device units. Path points are already mapped; `lib.rs` normalises them.
/// `region` is the clip the item was drawn under.
#[derive(Clone)]
pub(crate) enum Raw {
    Path {
        ops: Vec<Op>,
        fill: Option<[u8; 4]>,
        stroke: Option<([u8; 4], f64)>,
        /// Caps, joins and dashes of the stroke (dash lengths in device units).
        line: LineStyle,
        even_odd: bool,
        region: RawClip,
    },
    /// A path filled with a repeating tile.
    Pattern { ops: Vec<Op>, even_odd: bool, tile: Arc<RawTile>, region: RawClip },
    /// `xf` maps the unit square onto the bitmap's place: `[a, b, c, d, e, f]` with
    /// `x' = a·x + c·y + e`, `y' = b·x + d·y + f`. `rect` is `[x, y, w, h]` of the same place when
    /// the mapping neither turns nor skews it, and the box around it when it does.
    Bitmap {
        rect: [f64; 4],
        xf: [f64; 6],
        /// Bounds `[l, t, r, b]` from the original mapped corners, when available. Those of a turned
        /// bitmap that crosses an EMF+ clip polygon are around what the polygon shows of it.
        mapped_bounds: Option<[f64; 4]>,
        img: Rgba,
        region: RawClip,
    },
    /// Text whose transform and clip are in device units.
    Text { text: Box<Text>, region: RawClip },
}

impl Raw {
    pub(crate) fn lead_cubic(&mut self) {
        if let Raw::Path { ops, .. } | Raw::Pattern { ops, .. } = self {
            lead_cubic(ops);
        }
    }

    pub(crate) fn set_region(&mut self, region: RawClip) {
        *self.region_mut() = region;
    }

    fn region_mut(&mut self) -> &mut RawClip {
        match self {
            Raw::Path { region, .. } | Raw::Pattern { region, .. } | Raw::Bitmap { region, .. } | Raw::Text { region, .. } => region,
        }
    }

    pub(crate) fn region(&self) -> &RawClip {
        match self {
            Raw::Path { region, .. } | Raw::Pattern { region, .. } | Raw::Bitmap { region, .. } | Raw::Text { region, .. } => region,
        }
    }
}

/// Text drawing state: colours, background mode, alignment and the selected font.
#[derive(Clone)]
struct TextState {
    color: [u8; 4],
    bk_color: [u8; 4],
    bk_opaque: bool,
    align: u32,
    font: Option<Arc<LogFont>>,
}

#[derive(Clone)]
struct Saved {
    map: Mapping,
    pen: Pen,
    brush: Brush,
    even_odd: bool,
    rop2: u32,
    text: TextState,
    region: Region,
    clip_paths: Vec<Arc<RawClipPath>>,
    meta_paths: Vec<Arc<RawClipPath>>,
    miter: f64,
    arc_clockwise: bool,
}

pub(crate) struct Canvas {
    pub items: Vec<Raw>,
    /// Can the caller blend items? Without it, what the file inverts is counted in
    /// [`Canvas::unplayed_raster_ops`]: a shape under R2_NOT is drawn as a copy, and a region or a
    /// rectangle to invert is left out.
    pub blends: bool,
    /// The items that invert what is below them, by their place in `items` and in that order, each
    /// with the white copy of it that goes below all items.
    paper: Vec<(usize, Raw)>,
    pub map: Mapping,
    /// True once SETWINDOWEXT was seen, so a plain WMF has a frame to use.
    pub window_set: bool,
    /// True once the file set the viewport extent itself (not the player, see [`Canvas::play_into`]).
    pub viewport_set: bool,
    saved: Vec<Saved>,
    /// Bytes held by the items so far (path ops and pixels), capped at [`MAX_BYTES`] a chunk.
    used: usize,
    /// Bytes retained outside the canvas (EMF+ objects and clips) that count against the same cap.
    held: usize,
    objects: Vec<Option<Obj>>,
    /// Indices below `objects.len()` that hold no object, so the WMF handle table finds its lowest
    /// free slot without scanning.
    free: std::collections::BTreeSet<usize>,
    pen: Pen,
    brush: Brush,
    even_odd: bool,
    /// SETROP2 mix mode.
    rop2: u32,
    /// The colour of the last fill drawn with R2_XORPEN, for the see-through shadow idiom.
    xor_color: Option<[u8; 4]>,
    text: TextState,
    /// Device units per pattern-brush pixel: brushes are laid out in 96-dpi pixels.
    pub pattern_px: f64,
    pos: P,
    in_path: bool,
    path: Vec<Op>,
    full: bool,
    /// The clip region and the metaregion (SETMETARGN), which every clip is inside.
    region: Region,
    /// Device bounds of the picture, so excluding from the default clip has a surface to cut.
    surface: Option<[f64; 4]>,
    /// EMF+ convex device clip polygon: drawing is cut to it geometrically.
    plus_clip: Option<Arc<[P]>>,
    /// EMF+ clip paths beside that polygon, which items are clipped to like `clip_paths`.
    plus_paths: Vec<Arc<RawClipPath>>,
    /// Clip paths beside the clip region, at most [`MAX_CLIP_PATHS`]: drawing shows inside all of
    /// them. Innermost last.
    clip_paths: Vec<Arc<RawClipPath>>,
    /// Clip paths of the metaregion, at most [`MAX_CLIP_PATHS`].
    meta_paths: Vec<Arc<RawClipPath>>,
    /// The tile of the last fill, shared by the fills after it that paint the same.
    last_tile: Option<Arc<RawTile>>,
    /// The last [`KEPT_CLIPS`] clip paths added, shared when the same one is added again. Newest last.
    last_clips: Vec<Arc<RawClipPath>>,
    /// SETMITERLIMIT.
    miter: f64,
    /// SETARCDIRECTION is AD_CLOCKWISE.
    arc_clockwise: bool,
    /// Where the open figure of the path bracket started (logical), for CLOSEFIGURE.
    fig_start: P,
    /// See [`crate::Picture::skipped_records`].
    pub skipped: u32,
    /// Bitmaps a record asks to draw whose pixels were not read (see [`crate::Picture::dropped_images`]).
    pub dropped_images: u32,
    /// Clip changes not applied as the file asks (see [`crate::Picture::ignored_clips`]).
    pub ignored_clips: u32,
    /// Raster operations not played (see [`crate::Picture::unplayed_raster_ops`]).
    pub unplayed_raster_ops: u32,
    /// Artwork was shortened by a path limit or by a limit inside a nested picture.
    pub truncated_inside: bool,
    /// A record of a known type was not read in full: it ends before its fields do, counts more than
    /// it holds or than a limit allows, names an object that was not read, or has text by glyph
    /// number that cannot be turned into characters. A file that stops before its end record sets it
    /// too. A record that is read and draws nothing does not. Only a WMF that chooses between its own
    /// drawing and its EMF asks for it.
    pub unread: bool,
}

impl Canvas {
    pub fn new() -> Self {
        Canvas {
            items: Vec::new(),
            blends: false,
            paper: Vec::new(),
            map: Mapping::identity(),
            window_set: false,
            viewport_set: false,
            saved: Vec::new(),
            used: 0,
            held: 0,
            objects: Vec::new(),
            free: std::collections::BTreeSet::new(),
            pen: Pen::new(0, 0.0, [0, 0, 0, 255]),
            brush: Brush::new(BS_SOLID, [255, 255, 255, 255]),
            even_odd: true,
            rop2: R2_COPYPEN,
            xor_color: None,
            text: TextState { color: [0, 0, 0, 255], bk_color: [255, 255, 255, 255], bk_opaque: true, align: 0, font: None },
            pattern_px: 1.0,
            pos: (0.0, 0.0),
            in_path: false,
            path: Vec::new(),
            full: false,
            region: Region::default(),
            surface: None,
            plus_clip: None,
            plus_paths: Vec::new(),
            clip_paths: Vec::new(),
            meta_paths: Vec::new(),
            last_tile: None,
            last_clips: Vec::new(),
            miter: DEFAULT_MITER,
            arc_clockwise: false,
            fig_start: (0.0, 0.0),
            skipped: 0,
            dropped_images: 0,
            ignored_clips: 0,
            unplayed_raster_ops: 0,
            truncated_inside: false,
            unread: false,
        }
    }

    /// Device bounds `[x0, y0, x1, y1]` of the picture. Used when a clip record cuts the default clip.
    pub fn set_clip_surface(&mut self, rect: [f64; 4]) {
        self.surface = clip::normalize(rect);
    }

    /// True once the item cap is hit, where the readers stop and keep what they have, or the caller
    /// has no more room.
    pub fn full(&self) -> bool {
        self.full || limits::refused()
    }

    /// Stops the parse, for a player that has reached a limit of its own.
    pub fn stop(&mut self) {
        self.full = true;
    }

    /// Bytes the canvas has retained so far.
    pub fn used(&self) -> usize {
        self.used
    }

    /// Records the bytes another part of the player retains, so the items and they stay within
    /// [`MAX_BYTES`] a chunk together. The parse stops when there is no room for them.
    pub fn hold(&mut self, bytes: usize) {
        self.held = bytes;
        self.ask_room();
    }

    /// Stops the parse when the caller has no room for what the canvas and the player beside it hold.
    fn ask_room(&mut self) {
        self.ask_room_for(0);
    }

    /// [`Canvas::ask_room`] with `bytes` more, which a list is about to grow by. False when there is no
    /// room.
    fn ask_room_for(&mut self, bytes: usize) -> bool {
        let items = limits::bytes_of::<Raw>(self.items.capacity());
        let paper = limits::bytes_of::<(usize, Raw)>(self.paper.capacity());
        let path = limits::bytes_of::<Op>(self.path.capacity());
        let held = [self.held, items, paper, path].into_iter().fold(self.used, usize::saturating_add);
        let fits = limits::may_hold(held.saturating_add(bytes));
        self.full |= !fits;
        fits
    }

    /// Bytes retained outside the canvas that share its budget (see [`Canvas::hold`]).
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.held
    }

    /// Whether `cost` more bytes would take the canvas and what is held beside it past [`MAX_BYTES`]
    /// a chunk.
    fn over_budget(&self, cost: usize) -> bool {
        self.used.saturating_add(self.held).saturating_add(cost) > limits::count(MAX_BYTES)
    }

    /// Adds `bytes` to what the canvas retains. False, with the parse stopped, when that is past
    /// [`MAX_BYTES`] a chunk or there is no room for them.
    pub fn charge(&mut self, bytes: usize) -> bool {
        if self.over_budget(bytes) {
            self.full = true;
        } else {
            self.used += bytes;
            self.ask_room();
        }
        !self.full
    }

    /// Takes `steps` from the file's work budget. False, with the parse stopped, when less is left.
    pub fn work(&mut self, steps: usize) -> bool {
        if !budget::spend(steps) {
            self.full = true;
        }
        !self.full
    }

    /// Whether nothing drawn now is kept: the clip is empty, or the parse is stopping.
    pub fn hidden(&self) -> bool {
        self.full || self.region.shown.as_ref().is_some_and(|r| r.is_empty())
    }

    /// Changes the clip region and the metaregion's rectangle, and works out what they leave
    /// together, so that no save or drawing has to. Reading the clip against the metaregion is taken
    /// from the work budget; nothing is shown when the steps are not there.
    fn set_regions(&mut self, clip: Option<Rects>, meta: Option<Rects>) {
        let shown = match (&meta, &clip) {
            (None, c) => c.clone(),
            (m, None) => m.clone(),
            (Some(m), Some(c)) => match m.first() {
                Some(r) if self.work(c.len()) => Some(clip::intersect(Some(c), *r).into()),
                _ => Some(Rects::default()),
            },
        };
        self.region = Region { clip, meta, shown };
    }

    /// Changes the clip region inside the same metaregion.
    fn set_clip_region(&mut self, clip: Option<Rects>) {
        self.set_regions(clip, self.region.meta.clone());
    }

    fn push(&mut self, raw: Raw) {
        self.push_with(raw, Some);
    }

    fn push_with(&mut self, mut raw: Raw, bound: fn(Raw) -> Option<Raw>) {
        raw.lead_cubic();
        match self.plus_clip.take() {
            None => {
                if let Some(raw) = bound(raw) {
                    self.push_raw(raw);
                } else {
                    self.full |= budget::empty();
                }
            }
            Some(c) => {
                // Every item is held against each corner of the polygon.
                if self.work(c.len()) {
                    let had = raw.region().paths.len();
                    for r in crate::cliprect::clip_raw(raw, &c) {
                        let Some(mut r) = bound(r) else { break };
                        // A turned bitmap at an edge has the polygon as one more clip path, which the
                        // bitmaps under the same polygon share.
                        if let Some(own) = r.region_mut().paths.get_mut(had) {
                            let Some(kept) = self.keep_clip(own.clone()) else { break };
                            *own = kept;
                        }
                        self.push_raw(r);
                    }
                    // The item may have gone for want of steps.
                    self.full |= budget::empty();
                }
                self.plus_clip = Some(c);
            }
        }
    }

    fn push_raw(&mut self, mut raw: Raw) {
        let rects = self.region.shown.clone();
        if rects.as_ref().is_some_and(|r| r.is_empty()) {
            return;
        }
        // An item of a nested picture comes with clip paths of its own.
        let paths: Vec<_> = [&self.meta_paths, &self.clip_paths, &self.plus_paths, &raw.region().paths].into_iter().flatten().cloned().collect();
        // A clip path's own ops were charged when it was selected; an item holds a pointer to it. The
        // rectangles are shared here, but the picture gets a list for each item.
        let region_cost =
            rects.as_ref().map_or(0, |c| c.len() * std::mem::size_of::<[f64; 4]>()) + paths.capacity() * std::mem::size_of::<Arc<RawClipPath>>();
        raw.set_region(RawClip { rects, paths });
        let cost = match &raw {
            // What is held, capacity and all.
            Raw::Path { ops, line, .. } => ops.capacity().saturating_mul(std::mem::size_of::<Op>()).saturating_add(line.dash.capacity() * 4),
            // Shared tiles were charged when they were made. One made for this item alone counts here.
            Raw::Pattern { ops, tile, .. } => {
                let own = if Arc::strong_count(tile) == 1 { tile.px.capacity() } else { 0 };
                ops.capacity().saturating_mul(std::mem::size_of::<Op>()).saturating_add(64).saturating_add(own)
            }
            Raw::Bitmap { img, .. } => img.px.capacity(),
            Raw::Text { text: t, .. } => {
                t.text.capacity().saturating_add(t.dx.capacity().saturating_mul(4)).saturating_add(t.font.family.capacity()).saturating_add(128)
            }
        }
        .saturating_add(region_cost);
        if self.items.len().saturating_add(self.paper.len()) >= limits::count(MAX_ITEMS) || self.over_budget(cost) {
            self.full = true;
        } else {
            self.used += cost;
            if self.ask_room_for(limits::growth(&self.items, 1)) {
                self.items.push(raw);
            }
        }
    }

    pub fn set_window_org(&mut self, p: P) {
        self.map.wo = p;
    }

    pub fn set_window_ext(&mut self, e: P) {
        self.map.we = e;
        self.window_set = true;
    }

    pub fn set_viewport_org(&mut self, p: P) {
        self.map.vo = p;
    }

    pub fn set_viewport_ext(&mut self, e: P) {
        self.map.ve = e;
        self.viewport_set = true;
    }

    /// Sets up the mapping the way a player does before it plays a WMF into a target: anisotropic,
    /// `window` (`[x, y, w, h]` in logical units) onto a viewport of `size` at the origin. The file's
    /// own window records then replace the window; the viewport stays unless the file sets one.
    /// Without a window (a plain WMF) only the viewport extent is set: the map mode and viewport
    /// origin stay the file's.
    pub fn play_into(&mut self, window: Option<[f64; 4]>, size: P) {
        if let Some([x, y, w, h]) = window {
            self.map.mode = MM_ANISOTROPIC;
            self.map.wo = (x, y);
            self.map.we = (w, h);
            self.map.vo = (0.0, 0.0);
        }
        self.map.ve = size;
    }

    pub fn set_map_mode(&mut self, mode: u32) {
        self.map.mode = mode;
    }

    /// Device pixels per millimetre (x, y) for the metric map modes. Ignored unless both are positive.
    pub fn set_device_mm(&mut self, px_mm: P) {
        if px_mm.0.is_finite() && px_mm.1.is_finite() && px_mm.0 > 0.0 && px_mm.1 > 0.0 {
            self.map.px_mm = px_mm;
        }
    }

    pub fn set_polyfill(&mut self, mode: u32) {
        self.even_odd = mode != WINDING;
    }

    /// SETROP2. R2_NOP draws nothing; R2_NOT inverts what is below (see [`Canvas::blends`]);
    /// R2_XORPEN and R2_MASKPEN are read as the see-through shadow idiom (see
    /// [`Canvas::fill_paint`]); the other mix modes draw as copy, and each shape drawn so is counted
    /// in [`Canvas::unplayed_raster_ops`]. A mode that does not exist leaves the current one in place
    /// and is counted in [`Canvas::skipped`].
    pub fn set_rop2(&mut self, mode: u32) {
        if R2_MODES.contains(&mode) {
            self.rop2 = mode;
        } else {
            self.skip();
        }
    }

    pub fn set_text_color(&mut self, c: u32) {
        self.text.color = colorref(c);
    }

    pub fn set_bk_color(&mut self, c: u32) {
        self.text.bk_color = colorref(c);
    }

    pub fn set_bk_mode(&mut self, mode: u32) {
        self.text.bk_opaque = mode == OPAQUE;
    }

    pub fn set_text_align(&mut self, ta: u32) {
        self.text.align = ta;
    }

    /// The character set of the selected font (ANSI without one).
    pub fn font_charset(&self) -> u8 {
        self.text.font.as_ref().map_or(0, |f| crate::text::text_charset(&f.font))
    }

    /// EMF SETWORLDTRANSFORM (`mode` 4) and MODIFYWORLDTRANSFORM (1 identity, 2 left, 3 right, 4 set).
    /// An unknown mode leaves the world transform as it was.
    pub fn modify_world(&mut self, x: Xform, mode: u32) {
        match mode {
            1 => self.map.world = IDENTITY,
            2 => self.map.world = mul(x, self.map.world),
            3 => self.map.world = mul(self.map.world, x),
            4 => self.map.world = x,
            _ => {}
        }
    }

    /// The current world transform (EMF+ draws through it).
    pub fn world(&self) -> Xform {
        self.map.world
    }

    /// Sets the pen and brush directly (EMF+ records name their own pen and brush).
    pub fn set_pen(&mut self, pen: Pen) {
        self.pen = pen;
    }

    pub fn set_brush(&mut self, brush: Brush) {
        self.brush = brush;
    }

    /// Sets the EMF+ convex device clip polygon (None: unclipped).
    pub fn set_clip(&mut self, clip: Option<Arc<[P]>>) {
        self.plus_clip = clip;
    }

    /// Sets the EMF+ clip paths, whose bytes the caller has charged.
    pub fn set_plus_paths(&mut self, paths: Vec<Arc<RawClipPath>>) {
        self.plus_paths = paths;
    }

    /// Logical to device as one affine transform (the mapping is affine).
    pub fn device_affine(&self) -> Xform {
        let o = self.map.device((0.0, 0.0));
        let x = self.map.device((1.0, 0.0));
        let y = self.map.device((0.0, 1.0));
        [x.0 - o.0, x.1 - o.1, y.0 - o.0, y.1 - o.1, o.0, o.1]
    }

    /// Text colour, font and alignment set directly (EMF+ strings name their own font and brush);
    /// the background is transparent.
    pub fn set_text_style(&mut self, color: [u8; 4], font: LogFont, align: u32) {
        self.text.color = color;
        self.text.bk_opaque = false;
        self.text.align = align;
        self.text.font = Some(Arc::new(font));
    }

    /// Pushes an item already in device units (a nested metafile's drawing).
    pub fn push_device(&mut self, raw: Raw) {
        if matches!(&raw, Raw::Bitmap { region, .. } if !region.paths.is_empty()) {
            // The outer polygon checks the original bounds before the nested clips shrink them.
            self.push_with(raw, crate::cliprect::bound_nested_bitmap);
        } else {
            self.push(raw);
        }
    }

    /// Fills logical `ops` with a ready-made tile, laid from the device origin.
    pub fn tile_shape(&mut self, ops: &[Op], tile: RawTile) {
        let mut dev: Vec<Op> = ops.iter().map(|o| self.map_op(*o)).collect();
        lead_cubic(&mut dev);
        if dev.len() < 2 || self.hidden() || !self.work(tile.w * tile.h) {
            return;
        }
        if let Some(tile) = self.share_tile(tile) {
            let even_odd = self.even_odd;
            self.push(Raw::Pattern { ops: dev, even_odd, tile, region: RawClip::default() });
        }
    }

    /// `tile` for a fill: the last fill's when that is the same, else this one, charged to the
    /// canvas. None, with the parse stopped, when it is past the byte limit.
    fn share_tile(&mut self, tile: RawTile) -> Option<Arc<RawTile>> {
        if let Some(last) = self.last_tile.as_ref().filter(|t| ***t == tile) {
            return Some(last.clone());
        }
        let bytes = tile.px.capacity();
        self.charge(bytes).then(|| self.last_tile.insert(Arc::new(tile)).clone())
    }

    /// Fills logical `ops` with a colour computed per device point (gradients, textures): a tile
    /// of at most [`SHADE_RES`] cells on the longer side, laid out so that its one repeat covers
    /// the shape.
    pub fn shade_shape(&mut self, ops: &[Op], shade: &dyn Fn(P) -> [u8; 4]) {
        // A full canvas or an empty clip keeps nothing more, so do not sample a tile for it.
        if self.hidden() {
            return;
        }
        let dev: Vec<Op> = ops.iter().map(|o| self.map_op(*o)).collect();
        self.shade_device(dev, self.even_odd, RawClip::default(), SHADE_RES * SHADE_RES, shade);
    }

    /// [`Canvas::shade_shape`] for device ops inside `region`, with about `most` cells or fewer over
    /// the shape's box.
    pub fn shade_device(&mut self, mut dev: Vec<Op>, even_odd: bool, region: RawClip, most: usize, shade: &dyn Fn(P) -> [u8; 4]) {
        lead_cubic(&mut dev);
        let Some(area) = self.shaded_box(&dev) else { return };
        let (width, height) = (area[2] - area[0], area[3] - area[1]);
        let side = width.max(height);
        // A thin shape has few cells across, so it can have more along.
        let cells = ((most as f64 * side / width.min(height)).sqrt() as usize).clamp(1, SHADE_RES);
        let cell = side / cells as f64;
        let count = |v: f64| ((v / cell).ceil() as usize).min(cells);
        if let Some(tile) = self.shaded_tile(area, [count(width), count(height)], [cell; 2], shade) {
            self.push(Raw::Pattern { ops: dev, even_odd, tile: Arc::new(tile), region });
        }
    }

    /// The box of a shape in device units that a tile is to be sampled over. None when none is
    /// needed: nothing drawn now is kept, or the shape has no size or lies beside the clip polygon.
    fn shaded_box(&mut self, dev: &[Op]) -> Option<[f64; 4]> {
        if self.hidden() || dev.len() < 2 {
            return None;
        }
        let area = crate::cliprect::ops_bbox(dev)?;
        let side = (area[2] - area[0]).max(area[3] - area[1]);
        if !(side.is_finite() && side > 0.0) {
            return None;
        }
        if let Some(clip) = self.plus_clip.clone()
            && (!self.work(clip.len()) || crate::cliprect::misses(area, &clip))
        {
            return None;
        }
        Some(area)
    }

    /// `shade` sampled over a box in `count` columns and rows of `cell` device units, and a spare one
    /// of each. The tile starts at the box's corner, so its first and last columns are at the edges
    /// of its image and smoothing does not mix them. None, with the parse stopped, when the work
    /// budget does not have a step for each cell.
    fn shaded_tile(&mut self, [l, t, r, b]: [f64; 4], count: [usize; 2], cell: [f64; 2], shade: &dyn Fn(P) -> [u8; 4]) -> Option<RawTile> {
        let [w, h] = count.map(|n| n + 1);
        if !self.work(w * h) {
            return None;
        }
        // Column or row `i` is sampled in the middle of the part of it that the box covers, and the
        // spare last one as the one before it.
        let middle = |lo: f64, hi: f64, cell: f64, i: usize| {
            let last = (((hi - lo) / cell - 1e-6).ceil() - 1.0).max(0.0);
            let from = lo + (i as f64).min(last) * cell;
            (from + (from + cell).min(hi)) / 2.0
        };
        let mut px = Vec::with_capacity(w * h * 4);
        for j in 0..h {
            let y = middle(t, b, cell[1], j);
            for i in 0..w {
                px.extend_from_slice(&shade((middle(l, r, cell[0], i), y)));
            }
        }
        Some(RawTile { w, h, px, cell, origin: (l, t), sampled: true })
    }

    /// GRADIENTFILL: fills the logical polygon `shape` with colors (16 bits a channel) that change
    /// evenly over the plane through three `corners`, which need not be corners of the shape. The mix
    /// mode does not change them. The tile has a column or row for each step of 1/256 that a channel
    /// takes across or down the shape, up to one for each device unit and [`SHADE_RES`]. Smoothed, it
    /// is the same gradient, except that a diagonal triangle thinner than a cell does not keep the
    /// colors across it apart. A shape of one color is a solid fill, and corners on one line fill
    /// nothing.
    pub fn fill_gradient(&mut self, shape: &[P], corners: [(P, [u16; 3]); 3]) {
        let mut dev: Vec<Op> = shape.iter().map(|p| Op::L(self.map.device(*p))).collect();
        if let Some(first) = dev.first_mut()
            && let Op::L(p) = *first
        {
            *first = Op::M(p);
        }
        dev.push(Op::Z);
        let Some(area) = self.shaded_box(&dev) else { return };
        let [(from, color), (p, at_p), (q, at_q)] = corners.map(|(p, c)| (self.map.device(p), c.map(f64::from)));
        let (p, q) = ((p.0 - from.0, p.1 - from.1), (q.0 - from.0, q.1 - from.1));
        let det = p.0 * q.1 - p.1 * q.0;
        if !det.is_normal() {
            return;
        }
        // What each channel gains in one device unit across, and in one down.
        let gain = |i: usize| (at_p[i] - color[i], at_q[i] - color[i]);
        let across = [0, 1, 2].map(|i| (gain(i).0 * q.1 - gain(i).1 * p.1) / det);
        let down = [0, 1, 2].map(|i| (gain(i).1 * p.0 - gain(i).0 * q.0) / det);
        let shade = |at: P| {
            let [r, g, b] = [0, 1, 2].map(|i| (color[i] + (at.0 - from.0) * across[i] + (at.1 - from.1) * down[i]) / 256.0);
            // A float past the ends of a byte becomes the nearest one.
            [r as u8, g as u8, b as u8, 255]
        };
        let count = |side: f64, gain: [f64; 3]| {
            let steps = gain.iter().fold(0.0, |most: f64, g| most.max(g.abs())) * side / 256.0;
            (steps.min(side).ceil() as usize).clamp(1, SHADE_RES)
        };
        let (width, height) = (area[2] - area[0], area[3] - area[1]);
        let counts = [count(width, across), count(height, down)];
        if across == [0.0; 3] && down == [0.0; 3] {
            self.push_filled(dev, false, Some(Paint::Solid(shade(from))));
        } else if let Some(tile) = self.shaded_tile(area, counts, [width / counts[0] as f64, height / counts[1] as f64], &shade) {
            self.push_filled(dev, false, Some(Paint::Tile(Arc::new(tile))));
        }
    }

    /// Pushes the drawing state. Past [`MAX_STACK`] levels the parse stops, since later restores
    /// could no longer match the file. A save shares the region lists, the font, the brush tile and
    /// the outline of every clip path: it copies at most [`MAX_DASH_ENTRIES`] lengths and two lists
    /// of [`MAX_CLIP_PATHS`] pointers.
    pub fn save_dc(&mut self) {
        if self.saved.len() < MAX_STACK {
            self.saved.push(Saved {
                map: self.map,
                pen: self.pen.clone(),
                brush: self.brush.clone(),
                even_odd: self.even_odd,
                rop2: self.rop2,
                text: self.text.clone(),
                region: self.region.clone(),
                clip_paths: self.clip_paths.clone(),
                meta_paths: self.meta_paths.clone(),
                miter: self.miter,
                arc_clockwise: self.arc_clockwise,
            });
        } else {
            self.full = true;
        }
    }

    /// Negative `n` pops `-n` levels; positive `n` restores absolute level `n`.
    pub fn restore_dc(&mut self, n: i32) {
        let idx = if n < 0 { self.saved.len().checked_sub(n.unsigned_abs() as usize) } else { (n as usize).checked_sub(1) };
        let Some(idx) = idx else { return };
        if idx >= self.saved.len() {
            return;
        }
        self.saved.truncate(idx + 1);
        let Some(s) = self.saved.pop() else { return };
        self.map = s.map;
        self.pen = s.pen;
        self.brush = s.brush;
        self.even_odd = s.even_odd;
        self.rop2 = s.rop2;
        self.text = s.text;
        self.region = s.region;
        self.clip_paths = s.clip_paths;
        self.meta_paths = s.meta_paths;
        self.miter = s.miter;
        self.arc_clockwise = s.arc_clockwise;
    }

    /// The logical rectangle as a device rectangle. A scale or translation keeps the rectangle; a
    /// rotation stores the bounds of the rotated corners.
    fn device_rect(&self, [l, t, r, b]: [f64; 4]) -> Option<[f64; 4]> {
        let corners = [(l, t), (r, t), (l, b), (r, b)].map(|p| self.map.device(p));
        if !corners.iter().all(|p| p.0.is_finite() && p.1.is_finite()) {
            return None;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in corners {
            x0 = x0.min(p.0);
            y0 = y0.min(p.1);
            x1 = x1.max(p.0);
            y1 = y1.max(p.1);
        }
        clip::normalize([x0, y0, x1, y1])
    }

    /// INTERSECTCLIPRECT: later drawing is limited to this logical rectangle as well.
    pub fn intersect_clip_rect(&mut self, logical: [f64; 4]) {
        let clip = self.device_rect(logical).map(|rect| clip::intersect(self.region.clip.as_deref(), rect));
        self.set_clip_region(Some(clip.unwrap_or_default().into()));
    }

    /// EXCLUDECLIPRECT: this logical rectangle is removed from the clip.
    pub fn exclude_clip_rect(&mut self, logical: [f64; 4]) {
        self.select_clip_rects(&[logical], clip::RGN_DIFF);
    }

    /// EXTSELECTCLIPRGN: combine these logical rectangles, up to [`MAX_REGION_RECTS`], with the clip
    /// in a `RGN_*` mode. The clip stays a list of rectangles where it can, and takes clip paths for
    /// the rest.
    pub fn select_clip_rects(&mut self, logical: &[[f64; 4]], mode: u32) {
        let logical = logical.get(..MAX_REGION_RECTS).unwrap_or(logical);
        // A record that selects a region again costs a few bytes, however large the region is.
        if !self.work(logical.len() * STEPS_PER_RECT) {
            return;
        }
        let rects: Vec<[f64; 4]> = logical.iter().filter_map(|r| self.device_rect(*r)).collect();
        // Adding to a clip that clip paths cut has to take the paths in. Every other mode works on
        // the rectangles alone, inside the same paths.
        let merges = matches!(mode, clip::RGN_OR | clip::RGN_XOR) && !self.clip_paths.is_empty();
        if !merges && let Some(clip) = clip::try_combine(self.region.clip.as_deref(), &rects, mode, self.surface) {
            if mode == clip::RGN_COPY {
                self.clip_paths.clear();
            }
            self.set_clip_region(clip.map(Into::into));
            return;
        }
        self.combine_clip(RawClipPath::rects(&rects), mode);
    }

    /// The default clip: later records are not limited by a region or a clip path (the metaregion
    /// stays).
    pub fn reset_clip(&mut self) {
        self.set_clip_region(None);
        self.clip_paths.clear();
    }

    /// SELECTCLIPPATH: the bracketed path is combined with the clip in a `RGN_*` mode and the
    /// bracket is emptied. The path uses the current fill mode.
    pub fn select_clip_path(&mut self, mode: u32) {
        let ops = std::mem::take(&mut self.path);
        self.in_path = false;
        self.combine_clip(RawClipPath::new(ops, self.even_odd), mode);
        self.ask_room();
    }

    /// Combines the clip with one shape. A combination that cannot be worked out leaves the clip as
    /// it was and is counted in `ignored_clips`.
    fn combine_clip(&mut self, shape: RawClipPath, mode: u32) {
        let how = match mode {
            clip::RGN_COPY => {
                self.reset_clip();
                return self.push_clip(shape);
            }
            clip::RGN_AND => return self.push_clip(shape),
            clip::RGN_DIFF => {
                return match shape.inverted() {
                    Some(outside) => self.push_clip(outside),
                    None => self.ignore_clip(),
                };
            }
            clip::RGN_OR => Combine::Or,
            clip::RGN_XOR => Combine::Xor,
            _ => return,
        };
        // A shape that encloses no area changes nothing, and neither does adding to a clip that is
        // still the whole surface.
        let unclipped = self.region.clip.is_none() && self.clip_paths.is_empty();
        if shape.is_nothing() || (unclipped && how == Combine::Or) {
            return;
        }
        match self.clip_shape().and_then(|c| combine::combine(&c, &shape, how)) {
            Some(clip) => {
                self.reset_clip();
                self.push_clip(clip);
            }
            None => self.ignore_clip(),
        }
    }

    /// The clip region and the clip paths as one shape.
    fn clip_shape(&self) -> Option<RawClipPath> {
        let region = self.region.clip.as_deref().map(RawClipPath::rects);
        combine::fold(region.iter().chain(self.clip_paths.iter().map(|p| &**p)))
    }

    /// Limits drawing to one shape more. At [`MAX_CLIP_PATHS`] the clip paths are merged into one;
    /// when they cannot be, the clip stays as it was and the change is counted in `ignored_clips`.
    fn push_clip(&mut self, shape: RawClipPath) {
        // Neither a shape that covers everything nor one the clip is inside already changes it.
        if shape.is_everything() || self.clip_paths.iter().any(|p| **p == shape) {
            return;
        }
        if shape.is_nothing() {
            return self.set_clip_region(Some(Rects::default()));
        }
        let shape = if self.clip_paths.len() < MAX_CLIP_PATHS {
            shape
        } else {
            let Some(merged) = combine::fold(self.clip_paths.iter().map(|p| &**p).chain([&shape])) else {
                return self.ignore_clip();
            };
            self.clip_paths.clear();
            if merged.is_nothing() {
                return self.set_clip_region(Some(Rects::default()));
            }
            merged
        };
        if let Some(shape) = self.keep_clip(Arc::new(shape)) {
            self.clip_paths.push(shape);
        }
    }

    /// A clip path charged to the canvas. Files select the same clip over and over, so one that is
    /// the same as one of the last few is held, and charged, once. None, with the parse stopped, when
    /// it is past the byte limit.
    pub fn keep_clip(&mut self, shape: Arc<RawClipPath>) -> Option<Arc<RawClipPath>> {
        let shape = match self.last_clips.iter().rposition(|p| *p == shape) {
            Some(i) => self.last_clips.remove(i),
            None if !self.charge(shape.bytes()) => return None,
            None => {
                if self.last_clips.len() >= KEPT_CLIPS {
                    self.last_clips.remove(0);
                }
                shape
            }
        };
        self.last_clips.push(shape.clone());
        Some(shape)
    }

    /// OFFSETCLIPRGN: moves the clip region by the logical vector `d`.
    pub fn offset_clip(&mut self, d: P) {
        let (o, p) = (self.map.device((0.0, 0.0)), self.map.device(d));
        let d = (p.0 - o.0, p.1 - o.1);
        if !(d.0.is_finite() && d.1.is_finite()) || d == (0.0, 0.0) {
            return;
        }
        if let Some(rects) = &self.region.clip {
            let moved = rects.iter().map(|r| [r[0] + d.0, r[1] + d.1, r[2] + d.0, r[3] + d.1]).collect();
            self.set_clip_region(Some(moved));
        }
        for p in std::mem::take(&mut self.clip_paths) {
            if !self.work(p.ops.len() * STEPS_PER_POINT) {
                return;
            }
            let ops: Vec<Op> = p.ops.iter().map(|op| crate::geom::offset(*op, d)).collect();
            let moved = RawClipPath { ops, ..*p };
            let Some(moved) = self.keep_clip(Arc::new(moved)) else { return };
            self.clip_paths.push(moved);
        }
    }

    /// SETMETARGN: the clip region is cut into the metaregion, which every later clip is inside, and
    /// starts again as the default clip. Past [`MAX_CLIP_PATHS`] the metaregion's paths are merged
    /// into one; when they cannot be, the ones past it are left out and counted in `ignored_clips`.
    pub fn set_meta_region(&mut self) {
        let mut added = std::mem::take(&mut self.clip_paths);
        match self.region.shown.clone() {
            // The rectangle the metaregion has holds as well: these are cut to it.
            Some(r) if r.len() > 1 => {
                self.set_clip_region(None);
                let Some(shape) = self.keep_clip(Arc::new(RawClipPath::rects(&r))) else { return };
                added.push(shape);
            }
            r => self.set_regions(None, r),
        }
        for shape in added {
            if !self.work(shape.ops.len().saturating_mul(self.meta_paths.len())) {
                return;
            }
            if !self.meta_paths.contains(&shape) {
                self.meta_paths.push(shape);
            }
        }
        if self.meta_paths.len() <= MAX_CLIP_PATHS {
            return;
        }
        match combine::fold(self.meta_paths.iter().map(|p| &**p)) {
            Some(merged) => {
                self.meta_paths.clear();
                if merged.is_nothing() {
                    self.set_regions(None, Some(Rects::default()));
                } else if let Some(merged) = self.keep_clip(Arc::new(merged)) {
                    self.meta_paths.push(merged);
                }
            }
            None => {
                self.meta_paths.truncate(MAX_CLIP_PATHS);
                self.ignore_clip();
            }
        }
    }

    /// META_SELECTCLIPREGION: the region in slot `i` replaces the clip. An empty slot is no region,
    /// which selects the default clip, and so does the null handle 0 when slot 0 holds another kind
    /// of object. Any other handle of such an object leaves the clip as it was.
    pub fn select_region(&mut self, i: u32) {
        match self.objects.get(i as usize).cloned().flatten() {
            Some(Obj::Region(region)) => self.clip_to_region(region.as_deref()),
            Some(_) if i != 0 => self.ignore_clip(),
            _ => self.reset_clip(),
        }
    }

    fn clip_to_region(&mut self, region: Option<&Vec<[f64; 4]>>) {
        match region {
            Some(rects) => self.select_clip_rects(rects, clip::RGN_COPY),
            None => self.ignore_clip(),
        }
    }

    /// ABORTPATH: closes and discards the path bracket.
    pub fn abort_path(&mut self) {
        self.in_path = false;
        self.path = Vec::new();
        self.ask_room();
    }

    /// SETMITERLIMIT. Limits below 1 are invalid and ignored, as GDI does.
    pub fn set_miter_limit(&mut self, limit: f64) {
        if limit.is_finite() && limit >= 1.0 {
            self.miter = limit;
        }
    }

    /// SETARCDIRECTION: AD_CLOCKWISE (2) or AD_COUNTERCLOCKWISE (1, the default).
    pub fn set_arc_direction(&mut self, dir: u32) {
        self.arc_clockwise = dir == 2;
    }

    /// The start and end of an arc record in the order the counter-clockwise arc builder takes
    /// them: a clockwise arc from `s` to `e` covers what a counter-clockwise one from `e` to `s` does.
    pub fn arc_ends(&self, s: P, e: P) -> (P, P) {
        if self.arc_clockwise { (e, s) } else { (s, e) }
    }

    /// OFFSETWINDOWORG and OFFSETVIEWPORTORG (WMF): the window or viewport origin moved by `d`.
    pub fn offset_org(&mut self, window: bool, d: P) {
        let o = if window { &mut self.map.wo } else { &mut self.map.vo };
        *o = (o.0 + d.0, o.1 + d.1);
    }

    /// SCALEVIEWPORTEXTEX and SCALEWINDOWEXTEX (and WMF's SCALEVIEWPORTEXT and SCALEWINDOWEXT): the
    /// extent times `num / den` on each axis. A zero denominator leaves the extent alone.
    pub fn scale_ext(&mut self, window: bool, x: (f64, f64), y: (f64, f64)) {
        if x.1 == 0.0 || y.1 == 0.0 {
            return;
        }
        let e = if window { &mut self.map.we } else { &mut self.map.ve };
        *e = (e.0 * x.0 / x.1, e.1 * y.0 / y.1);
    }

    /// Stores an object in `slot` (EMF index), or in the lowest free slot (WMF handle table).
    pub fn add_object(&mut self, slot: Option<usize>, obj: Obj) {
        // A pattern brush's pixels and a region's rectangles count against the byte budget like
        // drawn items.
        let cost = match &obj {
            Obj::Brush(Brush { pattern: Some(p), .. }) => p.px.len(),
            Obj::Region(Some(rects)) => rects.len() * std::mem::size_of::<[f64; 4]>(),
            _ => 0,
        };
        if !self.charge(cost) {
            return;
        }
        match slot {
            Some(i) if i < MAX_OBJECTS => {
                // Growing the table leaves the slots between the old end and `i` free.
                self.free.extend(self.objects.len()..i);
                if self.objects.len() <= i {
                    self.objects.resize(i + 1, None);
                }
                self.free.remove(&i);
                if let Some(s) = self.objects.get_mut(i) {
                    *s = Some(obj);
                }
            }
            Some(_) => {}
            None => match self.free.pop_first() {
                Some(i) => {
                    if let Some(s) = self.objects.get_mut(i) {
                        *s = Some(obj);
                    }
                }
                None if self.objects.len() < MAX_OBJECTS => self.objects.push(Some(obj)),
                None => {}
            },
        }
    }

    pub fn delete_object(&mut self, i: u32) {
        let i = i as usize;
        if let Some(s) = self.objects.get_mut(i) {
            *s = None;
            self.free.insert(i);
        }
    }

    /// Selects an object by index; indices with the high bit set are stock objects.
    pub fn select(&mut self, i: u32) {
        if i & STOCK != 0 {
            return self.select_stock(i & !STOCK);
        }
        match self.objects.get(i as usize).cloned().flatten() {
            Some(Obj::Pen(p)) => self.pen = p,
            Some(Obj::Brush(b)) => self.brush = b,
            Some(Obj::Font(f)) => self.text.font = Some(f),
            Some(Obj::Region(region)) => self.clip_to_region(region.as_deref()),
            Some(Obj::Other) | None => {}
        }
    }

    /// The brush that a handle names, stock brushes included.
    fn brush_object(&self, i: u32) -> Option<Brush> {
        if i & STOCK != 0 {
            return stock_brush(i & !STOCK);
        }
        match self.objects.get(i as usize)? {
            Some(Obj::Brush(b)) => Some(b.clone()),
            _ => None,
        }
    }

    /// The rectangles of the WMF region that a handle names. None for one that was not read.
    pub fn region_object(&self, i: u32) -> Option<Arc<Vec<[f64; 4]>>> {
        match self.objects.get(i as usize)? {
            Some(Obj::Region(region)) => region.clone(),
            _ => None,
        }
    }

    fn select_stock(&mut self, i: u32) {
        let white = [255, 255, 255, 255];
        let black = [0, 0, 0, 255];
        if let Some(brush) = stock_brush(i) {
            self.brush = brush;
        }
        match i {
            6 => self.pen = Pen::new(0, 0.0, white),
            7 | 19 => self.pen = Pen::new(0, 0.0, black),
            8 => self.pen = Pen::new(PS_NULL, 0.0, black),
            // The stock fonts (OEM_FIXED_FONT … DEFAULT_GUI_FONT): drawn in the default face.
            10..=17 => self.text.font = None,
            _ => {}
        }
    }

    fn map_op(&self, op: Op) -> Op {
        match op {
            Op::M(p) => Op::M(self.map.device(p)),
            Op::L(p) => Op::L(self.map.device(p)),
            Op::C(a, b, c) => Op::C(self.map.device(a), self.map.device(b), self.map.device(c)),
            Op::Z => Op::Z,
        }
    }

    /// The current brush's paint. Hatch and monochrome brushes take the background colour (when
    /// the background mode is opaque) and the text colour. Under R2_MASKPEN (destination AND
    /// brush) a tile's white pixels keep what is below, and its black ones take the colour of the
    /// XOR fill before it: XOR, AND, XOR again leaves that colour where the tile is black.
    fn fill_paint(&mut self) -> Option<Paint> {
        self.paint_with(self.rop2)
    }

    /// [`Canvas::fill_paint`] under the mix mode `rop2`. None as well when the clip hides whatever
    /// is drawn. Tiles built here are paid for from the file's work budget.
    fn paint_with(&mut self, rop2: u32) -> Option<Paint> {
        if self.hidden() {
            return None;
        }
        let cell = self.pattern_px;
        match self.brush.style {
            BS_SOLID => Some(Paint::Solid(self.brush.color)),
            BS_HATCHED => {
                let bg = self.text.bk_opaque.then_some(self.text.bk_color);
                self.hatch_paint(self.brush.color, bg)
            }
            BS_PATTERN | BS_DIBPATTERN | BS_DIBPATTERNPT => {
                let p = self.brush.pattern.clone()?;
                if !p.mono && rop2 != R2_MASKPEN {
                    if p.plain.get().is_none() && !self.charge(p.px.len()) {
                        return None;
                    }
                    return Some(Paint::Tile(p.plain.get_or_init(|| Arc::new(RawTile::new(p.w, p.h, p.px.clone(), cell))).clone()));
                }
                if !self.work(p.w * p.h) {
                    return None;
                }
                let mut px = p.px.clone();
                for c in px.as_chunks_mut::<4>().0 {
                    if p.mono {
                        let light = u16::from(c[0]) + u16::from(c[1]) + u16::from(c[2]) >= 384;
                        let v = if light { self.text.bk_color } else { self.text.color };
                        *c = [v[0], v[1], v[2], 255];
                    }
                    if rop2 == R2_MASKPEN {
                        if c[..3] == [255, 255, 255] {
                            c[3] = 0;
                        } else if c[..3] == [0, 0, 0]
                            && let Some(x) = self.xor_color
                        {
                            *c = x;
                        }
                    }
                }
                self.share_tile(RawTile::new(p.w, p.h, px, cell)).map(Paint::Tile)
            }
            _ => None,
        }
    }

    /// The brush's hatch in `fg`, its gaps in `bg` or transparent. None for an unknown hatch.
    fn hatch_paint(&mut self, fg: [u8; 4], bg: Option<[u8; 4]>) -> Option<Paint> {
        let px = hatch_tile(self.brush.hatch, fg, bg)?;
        let cell = self.pattern_px;
        self.work(8 * 8).then(|| self.share_tile(RawTile::new(8, 8, px, cell))).flatten().map(Paint::Tile)
    }

    /// Pushes device ops filled with `fill` and stroked with `stroke`: a tile fill and its outline
    /// are two items.
    fn push_shape(&mut self, ops: Vec<Op>, fill: Option<Paint>, stroke: Option<([u8; 4], f64)>) {
        self.push_painted(ops, self.even_odd, fill, stroke);
    }

    /// Pushes device ops filled with `fill` under the fill rule `even_odd`.
    fn push_filled(&mut self, ops: Vec<Op>, even_odd: bool, fill: Option<Paint>) {
        self.push_painted(ops, even_odd, fill, None);
    }

    fn push_painted(&mut self, ops: Vec<Op>, even_odd: bool, fill: Option<Paint>, stroke: Option<([u8; 4], f64)>) {
        let region = RawClip::default();
        let line = if stroke.is_some() { self.line_style() } else { LineStyle::default() };
        match fill {
            Some(Paint::Tile(tile)) => {
                if stroke.is_some() {
                    self.push(Raw::Pattern { ops: ops.clone(), even_odd, tile, region: region.clone() });
                    self.push(Raw::Path { ops, fill: None, stroke, line, even_odd, region });
                } else {
                    self.push(Raw::Pattern { ops, even_odd, tile, region });
                }
            }
            Some(Paint::Solid(c)) => self.push(Raw::Path { ops, fill: Some(c), stroke, line, even_odd, region }),
            None if stroke.is_some() => self.push(Raw::Path { ops, fill: None, stroke, line, even_odd, region }),
            None => {}
        }
    }

    /// Draws a shape in device ops under the mix mode, filled with the brush (`fill`) and outlined
    /// with the pen (`stroke`).
    fn paint_shape(&mut self, ops: Vec<Op>, even_odd: bool, fill: bool, stroke: bool) {
        if self.mix_skips(fill) || ops.len() < 2 {
            return;
        }
        let stroke = if stroke { self.stroke_pen() } else { None };
        if self.rop2 == R2_NOT && self.blends {
            let fill = if fill { self.inverting_paint() } else { None };
            let stroke = stroke.map(|(_, width)| ([255; 4], width));
            // A hatch with gaps and its outline are two items, which invert twice where they overlap.
            if self.push_inverted(|cv| cv.push_painted(ops, even_odd, fill, stroke)) > 1 {
                self.unplayed_rop();
            }
            return;
        }
        let fill = if fill { self.fill_paint() } else { None };
        let copied = match self.rop2 {
            R2_XORPEN | R2_NOP | R2_COPYPEN => false,
            // Black gives black whatever is below it, and the tile of a pattern brush is played.
            R2_MASKPEN => {
                let other = |c: [u8; 4]| c[..3] != [0; 3];
                let filled = match &fill {
                    Some(Paint::Solid(c)) => other(*c),
                    Some(Paint::Tile(_)) => self.brush.style == BS_HATCHED,
                    None => false,
                };
                filled || stroke.is_some_and(|(c, _)| other(c))
            }
            _ => true,
        };
        let before = self.items.len();
        self.push_painted(ops, even_odd, fill, stroke);
        if copied && self.items.len() > before {
            self.unplayed_rop();
        }
    }

    /// The white paint that inverts where the current brush draws: the gaps of a hatch and the
    /// transparent pixels of a pattern stay as they are.
    fn inverting_paint(&mut self) -> Option<Paint> {
        if self.hidden() {
            return None;
        }
        let white = [255; 4];
        match self.brush.style {
            BS_SOLID => Some(Paint::Solid(white)),
            BS_HATCHED if self.text.bk_opaque => hatch_tile(self.brush.hatch, white, None).map(|_| Paint::Solid(white)),
            BS_HATCHED => self.hatch_paint(white, None),
            BS_PATTERN | BS_DIBPATTERN | BS_DIBPATTERNPT => {
                let (p, cell) = (self.brush.pattern.clone()?, self.pattern_px);
                let tile = if let Some(tile) = p.inverting.get() {
                    tile
                } else {
                    // The two colors of a monochrome brush are opaque.
                    let gaps = !p.mono && p.px.as_chunks::<4>().0.iter().any(|c| c[3] != 255);
                    if gaps && !self.charge(p.px.len()) {
                        return None;
                    }
                    p.inverting.get_or_init(|| {
                        gaps.then(|| {
                            let mut px = p.px.clone();
                            for c in px.as_chunks_mut::<4>().0 {
                                c[..3].fill(255);
                            }
                            Arc::new(RawTile::new(p.w, p.h, px, cell))
                        })
                    })
                };
                Some(tile.clone().map_or(Paint::Solid(white), Paint::Tile))
            }
            _ => None,
        }
    }

    /// Keeps the white items that `draw` pushes as ones that invert what is below them, each with a
    /// copy of it that goes below all items. When they do not all fit, none is kept and the parse
    /// stops. Gives the number of items that `draw` pushed and that are kept.
    fn push_inverted(&mut self, draw: impl FnOnce(&mut Self)) -> usize {
        if self.hidden() {
            return 0;
        }
        let (from, used) = (self.items.len(), self.used);
        draw(self);
        let added = self.items.len() - from;
        if added == 0 {
            return 0;
        }
        // A copy holds no more than the item does.
        let fits = self.items.len().saturating_add(self.paper.len()).saturating_add(added) <= limits::count(MAX_ITEMS)
            && self.charge(self.used - used)
            && self.ask_room_for(limits::growth(&self.paper, added));
        if !fits {
            self.full = true;
            self.items.truncate(from);
            return 0;
        }
        self.paper.extend(self.items.iter().enumerate().skip(from).map(|(i, raw)| (i, raw.clone())));
        added
    }

    /// The items with the white copies below them, and how each mixes with those before it.
    pub fn into_blended(self) -> (Vec<Raw>, Vec<Option<Blend>>) {
        let below = self.paper.len();
        let mut blends = vec![None; below + self.items.len()];
        for (i, _) in &self.paper {
            if let Some(blend) = blends.get_mut(below + i) {
                *blend = Some(Blend::Difference);
            }
        }
        (self.paper.into_iter().map(|(_, raw)| raw).chain(self.items).collect(), blends)
    }

    /// Whether the mix mode suppresses drawing: R2_NOP draws nothing, and R2_XORPEN shapes only
    /// remember their fill colour (an XOR pair cancels; the see-through shadow idiom draws its
    /// pattern in that colour).
    fn mix_skips(&mut self, fill: bool) -> bool {
        match self.rop2 {
            R2_NOP => true,
            R2_XORPEN => {
                if fill && self.brush.style == BS_SOLID {
                    self.xor_color = Some(self.brush.color);
                }
                true
            }
            _ => false,
        }
    }

    fn stroke_pen(&self) -> Option<([u8; 4], f64)> {
        if (self.pen.style & PS_STYLE_MASK) == PS_NULL {
            return None;
        }
        // A cosmetic pen (width 0) stays 0: the renderers draw that as a hairline.
        let w = if self.pen.width == 0.0 { 0.0 } else { self.pen.width.abs() * self.map.scale() };
        Some((self.pen.color, w))
    }

    /// Caps, joins, the miter limit and dashes of the current pen, dash lengths in device units.
    /// PS_DASH, PS_DOT, PS_DASHDOT and PS_DASHDOTDOT are 3:1 dashes and 1:1 dots of the pen's
    /// width (one device pixel for a cosmetic pen); PS_USERSTYLE gives its own lengths.
    fn line_style(&self) -> LineStyle {
        let s = self.pen.style;
        let cap = match s & PS_ENDCAP_MASK {
            PS_ENDCAP_SQUARE => Cap::Square,
            PS_ENDCAP_FLAT => Cap::Flat,
            _ => Cap::Round,
        };
        let join = match s & PS_JOIN_MASK {
            PS_JOIN_BEVEL => Join::Bevel,
            PS_JOIN_MITER => Join::Miter,
            _ => Join::Round,
        };
        // A cosmetic pen's lengths are device pixels.
        let scale = if self.pen.width == 0.0 { 1.0 } else { self.map.scale() };
        let w = self.pen.width.abs() * scale;
        let u = if w.is_finite() && w > 0.0 { w } else { 1.0 };
        let dash: Vec<f64> = match s & PS_STYLE_MASK {
            PS_DASH => vec![3.0 * u, u],
            PS_DOT => vec![u, u],
            PS_DASHDOT => vec![3.0 * u, u, u, u],
            PS_DASHDOTDOT => vec![3.0 * u, u, u, u, u, u],
            PS_USERSTYLE => self.pen.entries.iter().map(|e| e * scale).collect(),
            _ => Vec::new(),
        };
        // A pattern with a negative or non-finite length, or with no length at all, draws a solid line.
        let ok = dash.iter().all(|d| d.is_finite() && *d >= 0.0 && *d <= f64::from(f32::MAX)) && dash.iter().any(|d| *d > 0.0);
        LineStyle { cap, join, miter_limit: self.miter as f32, dash: if ok { dash.iter().map(|d| *d as f32).collect() } else { Vec::new() } }
    }

    fn push_path_ops(&mut self, ops: impl IntoIterator<Item = Op>) {
        let most = limits::count(MAX_PATH_OPS);
        for op in ops {
            if self.path.len() >= most {
                self.truncated_inside = true;
                break;
            }
            let growth = limits::growth(&self.path, 1);
            if growth > 0 && !self.ask_room_for(growth) {
                break;
            }
            self.path.push(op);
        }
    }

    /// Draws logical-space ops with the current pen (`stroke`) and brush (`fill`), or appends them to
    /// the open path bracket, where fill and stroke wait for FILLPATH/STROKEPATH.
    pub fn shape(&mut self, mut dev: Vec<Op>, fill: bool, stroke: bool) {
        // Maps in place: the caller's vector becomes the device-space path, no second copy.
        for op in &mut dev {
            *op = self.map_op(*op);
        }
        if self.in_path {
            return self.push_path_ops(dev);
        }
        lead_cubic(&mut dev);
        self.paint_shape(dev, self.even_odd, fill, stroke);
    }

    pub fn move_to(&mut self, p: P) {
        if self.in_path {
            self.push_path_ops([Op::M(self.map.device(p))]);
        }
        self.pos = p;
        self.fig_start = p;
    }

    /// LINETO from the current point, then moves the current point to `p`.
    pub fn line_to(&mut self, p: P) {
        self.line_chain(&[p], false, true);
    }

    /// Lines from the current point through `pts` (POLYLINETO), or a polyline from the current point.
    pub fn line_chain(&mut self, pts: &[P], fill: bool, stroke: bool) {
        // Inside an open bracket the path already ends at the current point, so no MoveTo is needed.
        let mut ops = if self.in_path && !self.path.is_empty() { Vec::new() } else { self.start_figure() };
        ops.extend(pts.iter().map(|p| Op::L(*p)));
        if let Some(last) = pts.last() {
            self.pos = *last;
        }
        self.shape(ops, fill, stroke);
    }

    /// POLYBEZIER: cubic segments that start a new figure at `from`. The current point is unchanged.
    pub fn bezier(&mut self, from: P, pts: &[P]) {
        let mut ops = vec![Op::M(from)];
        ops.extend(cubics(pts));
        self.shape(ops, false, true);
    }

    /// POLYBEZIERTO: cubic segments from the current point through groups of three control or end
    /// points; the current point moves to the last point. Inside an open bracket the path already
    /// ends at the current point, so no MoveTo is needed.
    pub fn bezier_to(&mut self, pts: &[P]) {
        let mut ops = if self.in_path && !self.path.is_empty() { Vec::new() } else { self.start_figure() };
        ops.extend(cubics(pts));
        if let Some(last) = pts.last() {
            self.pos = *last;
        }
        self.shape(ops, false, true);
    }

    pub fn poly(&mut self, pts: &[P], close: bool, fill: bool, stroke: bool) {
        let Some(first) = pts.first() else { return };
        let mut ops = vec![Op::M(*first)];
        ops.extend(pts.iter().skip(1).map(|p| Op::L(*p)));
        if close {
            ops.push(Op::Z);
        }
        self.shape(ops, fill, stroke);
    }

    pub fn begin_path(&mut self) {
        self.abort_path();
        self.in_path = true;
    }

    pub fn end_path(&mut self) {
        self.in_path = false;
    }

    /// A figure that starts at the current position, which CLOSEFIGURE comes back to.
    fn start_figure(&mut self) -> Vec<Op> {
        self.fig_start = self.pos;
        vec![Op::M(self.pos)]
    }

    /// CLOSEFIGURE: closes the open figure; the current position goes back to where it started.
    pub fn close_figure(&mut self) {
        if self.in_path {
            self.push_path_ops([Op::Z]);
            self.pos = self.fig_start;
        }
    }

    /// FILLPATH, STROKEPATH and STROKEANDFILLPATH: paints the bracketed path and empties it.
    /// STROKEANDFILLPATH closes the open figures first, as GDI does, so the outline runs all the
    /// way round what is filled.
    pub fn paint_path(&mut self, fill: bool, stroke: bool) {
        let mut ops = std::mem::take(&mut self.path);
        lead_cubic(&mut ops);
        if fill && stroke {
            ops = close_figures(ops);
        }
        self.paint_shape(ops, self.even_odd, fill, stroke);
        self.ask_room();
    }

    /// Fills a logical rectangle `[l, t, r, b]` with the current brush (PATBLT, PATCOPY blits). The
    /// raster operation of such a record says how it combines, so R2_NOT does not invert it.
    pub fn fill_brush_rect(&mut self, [l, t, r, b]: [f64; 4]) {
        if self.mix_skips(true) {
            return;
        }
        let fill = self.fill_paint();
        let dev: Vec<Op> = crate::geom::rect(l, t, r, b).iter().map(|o| self.map_op(*o)).collect();
        self.push_shape(dev, fill, None);
    }

    /// Fills a logical rectangle `[l, t, r, b]` with a solid colour (ROP fills such as BLACKNESS).
    pub fn fill_rect_with(&mut self, [l, t, r, b]: [f64; 4], color: [u8; 4]) {
        let dev: Vec<Op> = crate::geom::rect(l, t, r, b).iter().map(|o| self.map_op(*o)).collect();
        self.push(Raw::Path { ops: dev, fill: Some(color), stroke: None, line: LineStyle::default(), even_odd: true, region: RawClip::default() });
    }

    /// FILLRGN and PAINTRGN: fills a region of logical rectangles with the brush that handle `brush`
    /// names, or with the current one. A handle that names no brush is counted in `skipped`.
    pub fn fill_region(&mut self, rects: &[[f64; 4]], brush: Option<u32>) {
        let brush = match brush.map(|i| self.brush_object(i)) {
            Some(None) => return self.skip(),
            named => named.flatten(),
        };
        let rects = self.region_to_paint(rects);
        self.paint_rects(&rects, brush);
    }

    /// FRAMERGN: fills the band inside a region's edge that strokes of the logical `width` (the
    /// vertical ones) and `height` (the horizontal ones) cover, with the brush that a handle names.
    /// Negative sizes are read without their sign, as a pen's width is. A handle that names no brush,
    /// and a frame of more than [`frame::MAX_STROKES`] rectangles a direction, are counted in
    /// `skipped`.
    pub fn frame_region(&mut self, rects: &[[f64; 4]], brush: u32, width: f64, height: f64) {
        let Some(brush) = self.brush_object(brush) else { return self.skip() };
        let rects = self.region_to_paint(rects);
        match frame::frame(&rects, width.abs(), height.abs(), &mut |steps| self.work(steps)) {
            Some(band) if self.work(band.len() * STEPS_PER_RECT) => self.paint_rects(&band, Some(brush)),
            None if !self.full => self.skip(),
            _ => {}
        }
    }

    /// INVERTRGN: inverts the region, or counts it as DSTINVERT over it is counted when the caller
    /// cannot blend.
    pub fn invert_region(&mut self, rects: &[[f64; 4]]) {
        let rects = self.region_to_paint(rects);
        if rects.is_empty() {
            return;
        }
        if self.blends {
            self.invert_rects(&rects);
        } else {
            self.unplayed_rop();
        }
    }

    /// Inverts what is below logical rectangles that run the same way round, once where they overlap.
    fn invert_rects(&mut self, rects: &[[f64; 4]]) {
        let ops = self.rects_ops(rects);
        self.push_inverted(|cv| cv.push_filled(ops, false, Some(Paint::Solid([255; 4]))));
    }

    /// Logical rectangles as one shape in device ops.
    fn rects_ops(&self, rects: &[[f64; 4]]) -> Vec<Op> {
        rects.iter().flat_map(|[l, t, r, b]| crate::geom::rect(*l, *t, *r, *b)).map(|o| self.map_op(o)).collect()
    }

    /// The rectangles of a region that have an area, their sides in order. None of them when nothing
    /// drawn now is kept. A record that names a region again costs a few bytes, however many
    /// rectangles it has, so each one is taken from the work budget.
    fn region_to_paint(&mut self, rects: &[[f64; 4]]) -> Vec<[f64; 4]> {
        if self.hidden() || !self.work(rects.len() * STEPS_PER_RECT) {
            return Vec::new();
        }
        rects.iter().filter_map(|r| clip::normalize(*r)).collect()
    }

    /// Fills logical rectangles, their sides in order, as one shape with `brush` or the current one.
    /// The rectangles all run the same way round, so where they overlap the winding rule fills once.
    fn paint_rects(&mut self, rects: &[[f64; 4]], brush: Option<Brush>) {
        if rects.is_empty() {
            return;
        }
        let selected = brush.map(|b| std::mem::replace(&mut self.brush, b));
        if !self.mix_skips(true) && self.brush.style != BS_NULL {
            let ops = self.rects_ops(rects);
            self.paint_shape(ops, false, true, false);
        }
        if let Some(brush) = selected {
            self.brush = brush;
        }
    }

    /// Counts a record that was not played (see [`crate::Picture::skipped_records`]).
    pub fn skip(&mut self) {
        self.skipped = self.skipped.saturating_add(1);
    }

    /// How many of the `count` characters of a string are read, at most `most`. A string that is cut
    /// sets [`Canvas::unread`].
    pub fn chars_read(&mut self, count: usize, most: usize) -> usize {
        self.unread |= count > most;
        count.min(most)
    }

    /// Whether a raster operation draws without a source bitmap (such as PATCOPY or BLACKNESS).
    pub fn sourceless(rop: u32) -> bool {
        !rop::uses_source(rop::table(rop))
    }

    /// Fills a logical rectangle `[x, y, w, h]` for a source-less raster operation: with the brush,
    /// with black or white, or with the brush's colors as the operation changes them. An operation
    /// that reads a source, or a rectangle without a width or a height, draws nothing here.
    pub fn fill_rop(&mut self, [x, y, w, h]: [f64; 4], rop: u32) {
        if w == 0.0 || h == 0.0 {
            return;
        }
        let rect = [x, y, x + w, y + h];
        match rop::table(rop) {
            PATCOPY => self.fill_brush_rect(rect),
            BLACKNESS => self.fill_rect_with(rect, [0, 0, 0, 255]),
            WHITENESS => self.fill_rect_with(rect, [255, 255, 255, 255]),
            rop::NOP => {}
            rop::DSTINVERT if self.blends => self.invert_rects(&[rect]),
            table if !rop::uses_source(table) => self.fill_pattern_rop(rect, table),
            _ => {}
        }
    }

    /// Fills a logical rectangle `[l, t, r, b]` with the brush as operation `table` changes it. What
    /// the operation inverts is counted in `unplayed_raster_ops`.
    fn fill_pattern_rop(&mut self, [l, t, r, b]: [f64; 4], table: u8) {
        if self.hidden() {
            return;
        }
        let white = [255; 4];
        let paint = if rop::uses_pattern(table) { self.paint_with(R2_COPYPEN) } else { Some(Paint::Solid(white)) };
        let mut inverts = false;
        let mut mix = |c: [u8; 4]| {
            let m = rop::pixel(table, c, white);
            inverts |= m.inverts;
            m.rgba
        };
        let fill = match paint {
            None if self.full => return,
            None => return self.unplayed_rop(),
            Some(Paint::Solid(c)) => Some(mix(c)).filter(|c| c[3] > 0).map(Paint::Solid),
            Some(Paint::Tile(tile)) => {
                if !self.work(tile.w * tile.h) {
                    return;
                }
                let px: Vec<u8> = tile.px.as_chunks::<4>().0.iter().flat_map(|c| mix(*c)).collect();
                let drawn = px.as_chunks::<4>().0.iter().any(|c| c[3] > 0);
                drawn.then(|| self.share_tile(RawTile { px, ..*tile })).flatten().map(Paint::Tile)
            }
        };
        if inverts {
            self.unplayed_rop();
        }
        let dev: Vec<Op> = crate::geom::rect(l, t, r, b).iter().map(|o| self.map_op(*o)).collect();
        self.push_shape(dev, fill, None);
    }

    /// Counts a raster operation the canvas does not play (see [`crate::Picture::unplayed_raster_ops`]).
    pub fn unplayed_rop(&mut self) {
        self.unplayed_raster_ops = self.unplayed_raster_ops.saturating_add(1);
    }

    /// Counts a clip change the canvas does not apply as the file asks (see
    /// [`crate::Picture::ignored_clips`]).
    pub fn ignore_clip(&mut self) {
        self.ignored_clips = self.ignored_clips.saturating_add(1);
    }

    /// Draws `text` (one `dx` advance per character, or none) with the current font, colours and
    /// alignment. The reference point is `at`, or the current position under TA_UPDATECP (which
    /// then moves past the string). `rect` (logical `[l, t, r, b]`) is filled with the background
    /// colour under ETO_OPAQUE and clips the text under ETO_CLIPPED. Text ignores the mix mode, as
    /// GDI's does.
    pub fn text(&mut self, at: P, text: String, dx: Vec<f32>, options: u32, rect: Option<[f64; 4]>) {
        if let (true, Some(r)) = (options & ETO_OPAQUE != 0, rect) {
            self.fill_rect_with(r, self.text.bk_color);
        }
        let lf = self.text.font.as_deref().cloned().unwrap_or_default();
        let update = self.text.align & TA_UPDATECP != 0;
        let origin = if update { self.pos } else { at };
        let (h_align, v_align) = align(self.text.align);
        let o = self.map.device(origin);
        let ux = self.map.device((origin.0 + 1.0, origin.1));
        let uy = self.map.device((origin.0, origin.1 + 1.0));
        let (ux, uy) = ((ux.0 - o.0, ux.1 - o.1), (uy.0 - o.0, uy.1 - o.1));
        if update {
            // The current position moves along the baseline past the string (back past it when
            // right-aligned). Without a dx array the advance is estimated from the height.
            let adv: f64 = if dx.is_empty() {
                f64::from(lf.font.height.abs().max(1.0)) * 0.5 * text.chars().count() as f64
            } else {
                dx.iter().map(|d| f64::from(*d)).sum()
            };
            let adv = match h_align {
                crate::HAlign::Left => adv,
                crate::HAlign::Right => -adv,
                crate::HAlign::Center => 0.0,
            };
            let theta = (lf.escapement / 10.0).to_radians();
            let y_sign = if uy.1 < 0.0 { 1.0 } else { -1.0 };
            let p = (origin.0 + adv * theta.cos(), origin.1 + adv * theta.sin() * y_sign);
            if p.0.is_finite() && p.1.is_finite() {
                self.pos = p;
            }
        }
        let (sx, sy) = (ux.0.hypot(ux.1), uy.0.hypot(uy.1));
        let drawable = !text.is_empty() && [sx, sy, o.0, o.1].iter().all(|v| v.is_finite()) && sx > 0.0 && sy > 0.0;
        if !drawable {
            return;
        }
        // The baseline runs along the device direction of the logical x axis (rotated by a world
        // transform; a mirroring mapping does not mirror glyphs), turned counter-clockwise by the
        // escapement.
        let det = ux.0 * uy.1 - ux.1 * uy.0;
        let phi = if det > 0.0 { ux.1.atan2(ux.0) } else { ux.1.atan2(ux.0.abs()) };
        let a = phi - (lf.escapement / 10.0).to_radians();
        let (c, s) = (a.cos(), a.sin());
        let clip = match (options & ETO_CLIPPED != 0, rect) {
            (true, Some([l, t, r, b])) => {
                let (p, q) = (self.map.device((l, t)), self.map.device((r, b)));
                Some([p.0.min(q.0) as f32, p.1.min(q.1) as f32, p.0.max(q.0) as f32, p.1.max(q.1) as f32])
            }
            _ => None,
        };
        self.push(Raw::Text {
            text: Box::new(Text {
                transform: [sx * c, sx * s, -sy * s, sy * c, o.0, o.1],
                text,
                dx,
                font: lf.font,
                color: self.text.color,
                background: self.text.bk_opaque.then_some(self.text.bk_color),
                h_align,
                v_align,
                clip,
                region: None,
                clips: Vec::new(),
            }),
            region: RawClip::default(),
        });
    }

    /// A bitmap stretched into a logical rectangle `[x, y, w, h]`. A negative extent mirrors the
    /// bitmap, as the mapping does. Under a world transform that turns or skews, the pixels stay
    /// as they are and the item's transform carries the turn.
    pub fn bitmap(&mut self, rect: [f64; 4], img: Rgba) {
        self.bitmap_at(corners(rect), img);
    }

    /// A bitmap stretched into the logical parallelogram whose top-left, top-right, bottom-left and
    /// bottom-right corners are `at`.
    fn bitmap_at(&mut self, at: [P; 4], mut img: Rgba) {
        let [a, ux, uy, b] = at.map(|p| self.map.device(p));
        let dev = [a.0.min(b.0), a.1.min(b.1), (b.0 - a.0).abs(), (b.1 - a.1).abs()];
        // Upright: the top-right corner is level with the top-left, the bottom-left below it.
        let tol = 1e-9 * (dev[2] + dev[3]).max(1.0);
        let xf = if (ux.1 - a.1).abs() <= tol && (uy.0 - a.0).abs() <= tol {
            crate::dib::flip(&mut img, a.0 > b.0, a.1 > b.1);
            [dev[2], 0.0, 0.0, dev[3], dev[0], dev[1]]
        } else {
            [ux.0 - a.0, ux.1 - a.1, uy.0 - a.0, uy.1 - a.1, a.0, a.1]
        };
        // A turned bitmap's rectangle is the box around its four corners.
        let xs = [a.0, b.0, ux.0, uy.0];
        let ys = [a.1, b.1, ux.1, uy.1];
        let (x0, x1) = (xs.iter().copied().fold(f64::INFINITY, f64::min), xs.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        let (y0, y1) = (ys.iter().copied().fold(f64::INFINITY, f64::min), ys.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        let dev = if xf[1] == 0.0 && xf[2] == 0.0 { dev } else { [x0, y0, x1 - x0, y1 - y0] };
        let was_full = self.full;
        self.push(Raw::Bitmap { rect: dev, xf, mapped_bounds: Some([x0, y0, x1, y1]), img, region: RawClip::default() });
        // A bitmap the item or byte limit refuses is counted once, however many pieces a clip cuts it into.
        if self.full && !was_full {
            self.drop_image();
        }
    }

    /// Draws a bitmap that a record asked to combine with raster operation `rop`. `dib::prepare` has
    /// applied the operations that read neither the brush nor what they invert.
    pub fn bitmap_rop(&mut self, rect: [f64; 4], img: Rgba, rop: u32) {
        match rop::table(rop) {
            rop::SRCCOPY | rop::SRCAND | rop::SRCPAINT | rop::SRCINVERT => self.bitmap(rect, img),
            table => self.bitmap_rops(corners(rect), img, &Rops::one(table)),
        }
    }

    /// Draws a bitmap in the logical parallelogram `at` (see [`Canvas::bitmap_at`]) combined with
    /// the brush by `rops`. The brush is read at the center of each source pixel. An operation that
    /// needs a brush when none is selected copies the source, or draws nothing when it takes no
    /// source; it is counted in `unplayed_raster_ops` if selected by a pixel. For a caller that
    /// blends, DSTINVERT through a mask that leaves the rest alone is given as an inversion.
    /// Other destination inversions are counted as unplayed.
    pub fn bitmap_rops(&mut self, at: [P; 4], mut img: Rgba, rops: &Rops) {
        if self.hidden() {
            return;
        }
        let mut tables = [rops.back, rops.fore];
        let uses_brush = tables.map(rop::uses_pattern);
        let paint = if uses_brush.contains(&true) { self.paint_with(R2_COPYPEN) } else { Some(Paint::Solid([255; 4])) };
        let missing_brush = paint.is_none();
        let mut unplayed = false;
        let paint = paint.unwrap_or_else(|| {
            for (t, uses_brush) in tables.iter_mut().zip(uses_brush) {
                if uses_brush {
                    *t = if rop::uses_source(*t) { rop::SRCCOPY } else { rop::NOP };
                }
            }
            Paint::Solid([255; 4])
        });
        if self.full || !self.work(img.w.saturating_mul(img.h)) {
            return self.drop_image();
        }
        let [a, ux, uy, _] = at.map(|p| self.map.device(p));
        let (w, h) = (img.w as f64, img.h as f64);
        let mut drawn = false;
        let inverts = self.blends && tables.contains(&rop::DSTINVERT) && tables.iter().all(|t| matches!(*t, rop::NOP | rop::DSTINVERT));
        for (i, px) in img.px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (u, v) = (((i % img.w) as f64 + 0.5) / w, ((i / img.w) as f64 + 0.5) / h);
            let set = rops.mask.as_ref().is_none_or(|m| m.set(u, v));
            let side = usize::from(set);
            unplayed |= missing_brush && uses_brush[side];
            if inverts {
                let inverted = tables[side] == rop::DSTINVERT;
                *px = if inverted { [255; 4] } else { [0; 4] };
                drawn |= inverted;
                continue;
            }
            let below = (a.0 + (ux.0 - a.0) * u + (uy.0 - a.0) * v, a.1 + (ux.1 - a.1) * u + (uy.1 - a.1) * v);
            let m = rop::pixel(tables[side], paint.at(below), *px);
            *px = m.rgba;
            unplayed |= m.inverts;
            drawn |= m.rgba[3] > 0;
        }
        let before = self.items.len();
        if drawn && inverts {
            let dropped = self.dropped_images;
            self.push_inverted(|cv| cv.bitmap_at(at, img));
            // The bitmap fitted and its copy did not.
            if self.full && self.dropped_images == dropped {
                self.drop_image();
            }
        } else if drawn {
            self.bitmap_at(at, img);
        }
        if unplayed && (!drawn || self.items.len() > before) {
            self.unplayed_rop();
        }
    }

    /// Counts a bitmap a record asked to draw that the reader could not keep (see
    /// [`crate::Picture::dropped_images`]).
    pub fn drop_image(&mut self) {
        self.dropped_images = self.dropped_images.saturating_add(1);
    }

    /// Adds what a nested picture left out to this canvas's counts.
    pub fn add_losses(&mut self, pic: &crate::Picture) {
        self.dropped_images = self.dropped_images.saturating_add(pic.dropped_images);
        self.ignored_clips = self.ignored_clips.saturating_add(pic.ignored_clips);
        self.unplayed_raster_ops = self.unplayed_raster_ops.saturating_add(pic.unplayed_raster_ops);
        self.skipped = self.skipped.saturating_add(pic.skipped_records);
        self.truncated_inside |= pic.truncated;
    }
}

/// The top-left, top-right, bottom-left and bottom-right corners of a rectangle `[x, y, w, h]`.
pub(crate) fn corners([x, y, w, h]: [f64; 4]) -> [P; 4] {
    [(x, y), (x + w, y), (x, y + h), (x + w, y + h)]
}

/// An 8×8 GDI hatch tile (HS_HORIZONTAL through HS_DIAGCROSS). None for an unknown GDI style.
pub(crate) fn hatch_tile(style: u32, fg: [u8; 4], bg: Option<[u8; 4]>) -> Option<Vec<u8>> {
    hatch_tile_inner(style, fg, bg, false)
}

/// An 8×8 GDI+ tile for the HatchStyle values whose pattern the public documentation gives: the six
/// basic styles, the twelve percentage styles, and the lines, grids and checkerboards of
/// [`emfplus_line_hatch`]. Percentage styles use a Bayer tile with the specified foreground coverage.
/// The other GDI+ styles are only named after what they resemble, and use the fallback in
/// `emfplus::Painter::fill`.
pub(crate) fn emfplus_hatch_tile(style: u32, fg: [u8; 4], bg: Option<[u8; 4]>) -> Option<Vec<u8>> {
    hatch_tile_inner(style, fg, bg, true)
}

fn hatch_tile_inner(style: u32, fg: [u8; 4], bg: Option<[u8; 4]>, gdi_plus: bool) -> Option<Vec<u8>> {
    if style > 5 && !gdi_plus {
        return None;
    }
    // An 8×8 Bayer matrix keeps percentage hatches evenly distributed in a small, repeatable
    // tile. The twelve values are GDI+'s Percent05 through Percent90 styles.
    const BAYER: [[u8; 8]; 8] = [
        [0, 48, 12, 60, 3, 51, 15, 63],
        [32, 16, 44, 28, 35, 19, 47, 31],
        [8, 56, 4, 52, 11, 59, 7, 55],
        [40, 24, 36, 20, 43, 27, 39, 23],
        [2, 50, 14, 62, 1, 49, 13, 61],
        [34, 18, 46, 30, 33, 17, 45, 29],
        [10, 58, 6, 54, 9, 57, 5, 53],
        [42, 26, 38, 22, 41, 25, 37, 21],
    ];
    const PERCENT: [u32; 12] = [5, 10, 20, 25, 30, 40, 50, 60, 70, 75, 80, 90];
    let mut px = Vec::with_capacity(8 * 8 * 4);
    for y in 0..8u32 {
        for x in 0..8u32 {
            let (h, v, f, b) = (y == 7, x == 7, x == y, x + y == 7);
            let on = match style {
                0 => h,
                1 => v,
                2 => f,
                3 => b,
                4 => h || v,
                5 => f || b,
                6..=17 if gdi_plus => {
                    let count = (PERCENT[(style - 6) as usize] * 64 + 50) / 100;
                    u32::from(BAYER[y as usize][x as usize]) < count
                }
                _ if gdi_plus => emfplus_line_hatch(style, x, y)?,
                _ => return None,
            };
            px.extend(if on { fg } else { bg.unwrap_or([0, 0, 0, 0]) });
        }
    }
    Some(px)
}

/// Whether the pixel at (`x`, `y`) of the 8×8 tile of a GDI+ hatch style is in the foreground, for the
/// styles that the documentation gives as lines spaced 50 or 75 percent closer than the basic ones
/// (8 pixels apart, 1 wide) or two or three times as wide, a grid of such lines, diagonal lines that
/// cross, and checkerboards, the large one with squares twice the size of the small one's.
/// None for the styles it only describes by what they look like.
fn emfplus_line_hatch(style: u32, x: u32, y: u32) -> Option<bool> {
    // The distance along a row to the lines that fall to the right (0 on one) and to the left (7 on one).
    let (down, up) = ((x + 8 - y) % 8, (x + y) % 8);
    Some(match style {
        // Light, dark and wide diagonal lines, each to the right and to the left.
        18 => down.is_multiple_of(4),
        19 => up % 4 == 3,
        20 => down % 4 < 2,
        21 => up % 4 > 1,
        22 => matches!(down, 7 | 0 | 1),
        23 => matches!(up, 6 | 7 | 0),
        // Light, narrow and dark lines, each vertical and horizontal.
        24 => x % 4 == 3,
        25 => y % 4 == 3,
        26 => x % 2 == 1,
        27 => y % 2 == 1,
        28 => x % 4 > 1,
        29 => y % 4 > 1,
        // The small grid, the small and the large checkerboard, and the outlined diamond.
        48 => x % 4 == 3 || y % 4 == 3,
        49 => (x / 2 + y / 2).is_multiple_of(2),
        50 => (x / 4 + y / 4).is_multiple_of(2),
        51 => down == 0 || up == 7,
        _ => return None,
    })
}

/// `ops` with every open figure closed.
fn close_figures(ops: Vec<Op>) -> Vec<Op> {
    let mut out = Vec::with_capacity(ops.len() + 1);
    for op in ops {
        if matches!(op, Op::M(_)) && !matches!(out.last(), None | Some(Op::Z | Op::M(_))) {
            out.push(Op::Z);
        }
        out.push(op);
    }
    if !matches!(out.last(), None | Some(Op::Z | Op::M(_))) {
        out.push(Op::Z);
    }
    out
}

/// Cubic segments from groups of three points (control, control, end). A trailing partial group is
/// dropped.
fn cubics(pts: &[P]) -> Vec<Op> {
    let mut ops = Vec::with_capacity(pts.len() / 3);
    let mut it = pts.iter().copied();
    while let (Some(a), Some(b), Some(e)) = (it.next(), it.next(), it.next()) {
        ops.push(Op::C(a, b, e));
    }
    ops
}

#[cfg(test)]
mod shared_clip_tests {
    use super::*;
    use crate::clip::{MAX_CLIP_RECTS, RGN_COPY, counted};
    use crate::geom::rect;

    const TIMES: usize = 1000;

    fn row(n: usize) -> Vec<[f64; 4]> {
        (0..n).map(|i| [i as f64 * 3.0, 0.0, i as f64 * 3.0 + 2.0, 10.0]).collect()
    }

    /// Fills a small square inside the first rectangle of [`row`].
    fn draw(cv: &mut Canvas) {
        cv.shape(rect(0.5, 1.0, 1.5, 2.0), true, false);
    }

    /// Draws that an EMF+ clip polygon elsewhere leaves nothing of.
    fn draw_beside_the_polygon(cv: &mut Canvas) {
        cv.set_clip(Some(crate::cliprect::rect_poly([900.0, 900.0, 910.0, 910.0]).into()));
        for _ in 0..TIMES {
            assert!(!cv.hidden());
            draw(cv);
        }
        cv.set_clip(None);
    }

    #[test]
    fn saves_and_drawings_copy_no_rectangle_of_the_clip() {
        budget::start(budget::MAX_WORK);
        let mut cv = Canvas::new();
        cv.intersect_clip_rect([0.0, 0.0, 1000.0, 10.0]);
        cv.set_meta_region();
        counted::READ.set(0);
        cv.select_clip_rects(&row(MAX_CLIP_RECTS), RGN_COPY);
        assert_eq!(counted::READ.get(), MAX_CLIP_RECTS, "the clip is read against the metaregion once");
        let shown = cv.region.shown.clone().expect("a list of rectangles");
        assert_eq!(shown.len(), MAX_CLIP_RECTS);
        let holders = || Arc::strong_count(&shown);
        assert_eq!(holders(), 2);
        for _ in 0..TIMES {
            cv.save_dc();
            assert_eq!(holders(), 3, "a save");
            cv.restore_dc(-1);
            assert_eq!(holders(), 2);
        }
        draw_beside_the_polygon(&mut cv);
        assert_eq!((cv.items.len(), cv.used(), holders()), (0, 0, 2));
        // An item shares the list as well, and is charged for the copy that the picture gets.
        draw(&mut cv);
        assert!(cv.items[0].region().rects.as_ref().is_some_and(|r| Arc::ptr_eq(r, &shown)));
        assert!(cv.used() >= MAX_CLIP_RECTS * std::mem::size_of::<[f64; 4]>());
        assert_eq!(counted::READ.get(), MAX_CLIP_RECTS, "nothing since has read the clip");
        // Beside the metaregion nothing is shown, which a drawing can tell without reading the clip.
        cv.select_clip_rects(&[[2000.0, 0.0, 2010.0, 10.0]], RGN_COPY);
        counted::READ.set(0);
        for _ in 0..TIMES {
            assert!(cv.hidden());
            draw(&mut cv);
        }
        assert_eq!((cv.items.len(), counted::READ.get(), cv.full()), (1, 0, false));
    }

    #[test]
    fn a_region_of_many_rectangles_is_one_shared_path() {
        budget::start(budget::MAX_WORK);
        let mut cv = Canvas::new();
        cv.select_clip_rects(&row(MAX_REGION_RECTS), RGN_COPY);
        assert!(cv.region.clip.is_none() && cv.clip_paths.len() == 1);
        let path = cv.clip_paths[0].clone();
        assert_eq!(path.ops.len(), 5 * MAX_REGION_RECTS);
        // The clip, the clips remembered and this test hold it.
        let (holders, used) = (|| Arc::strong_count(&path), cv.used());
        assert_eq!(holders(), 3);
        for _ in 0..TIMES {
            cv.save_dc();
            assert_eq!(holders(), 4, "a save");
            cv.restore_dc(-1);
            assert_eq!(holders(), 3);
        }
        draw_beside_the_polygon(&mut cv);
        assert_eq!((cv.items.len(), cv.used(), holders()), (0, used, 3));
        draw(&mut cv);
        assert_eq!((cv.items.len(), holders()), (1, 4), "an item");
    }

    #[test]
    fn a_clip_read_against_the_metaregion_is_taken_from_the_work_budget() {
        let mut cv = Canvas::new();
        cv.intersect_clip_rect([0.0, 0.0, 1000.0, 10.0]);
        cv.set_meta_region();
        // Eight rectangles are paid for as the record's, and then for the reading.
        for (steps, full) in [(8 * STEPS_PER_RECT + 8, false), (8 * STEPS_PER_RECT + 7, true)] {
            budget::start(steps as u64);
            cv.select_clip_rects(&row(8), RGN_COPY);
            assert_eq!((cv.full(), cv.hidden()), (full, full), "{steps} steps");
            draw(&mut cv);
            assert_eq!(cv.items.len(), 1, "drawn with the steps, and not without");
        }
    }
}

#[cfg(test)]
mod room_tests {
    use super::*;
    use crate::{Limits, LineStyle};

    /// Whether `read` is refused memory when a picture has room for `room` bytes and the caller gives
    /// no more.
    fn refused(room: usize, read: impl Fn(&mut Canvas)) -> bool {
        let limits = Limits::for_chunks(2.try_into().unwrap()).with_room(|_| false);
        let out = limits.run(|| {
            let mut cv = Canvas::new();
            cv.hold(MAX_BYTES - room);
            read(&mut cv);
        });
        out.is_err_and(|e| e.kind() == std::io::ErrorKind::OutOfMemory)
    }

    #[test]
    fn an_item_asks_for_room_before_its_list_grows() {
        let push = |cv: &mut Canvas| {
            cv.items.reserve_exact(1);
            for _ in 0..2 {
                let (line, region) = (LineStyle::default(), RawClip::default());
                cv.push_raw(Raw::Path { ops: Vec::new(), fill: None, stroke: None, line, even_odd: false, region });
            }
            assert_eq!(cv.items.len(), if limits::refused() { 1 } else { 2 });
        };
        // The list of one item grows to four.
        let grown = limits::bytes_of::<Raw>(4);
        assert!(!refused(grown, push));
        assert!(refused(grown - 1, push));
    }

    #[test]
    fn a_path_asks_for_room_before_its_list_grows() {
        let push = |cv: &mut Canvas| {
            cv.push_path_ops([Op::Z; 5]);
            assert_eq!(cv.path.len(), if limits::refused() { 4 } else { 5 });
        };
        let grown = limits::bytes_of::<Op>(8);
        assert!(!refused(grown, push));
        assert!(refused(grown - 1, push));
    }
}

#[cfg(test)]
mod object_table_tests {
    use super::*;

    fn pen(id: u32) -> Obj {
        Obj::Pen(Pen::new(0, 0.0, [id as u8, (id >> 8) as u8, 0, 255]))
    }

    fn id_of(o: &Option<Obj>) -> Option<u32> {
        match o {
            Some(Obj::Pen(p)) => Some(u32::from(p.color[0]) | u32::from(p.color[1]) << 8),
            _ => None,
        }
    }

    /// The table as it was before the free-slot set: a scan from index 0 for every handle-table create.
    struct Naive(Vec<Option<u32>>);

    impl Naive {
        fn add(&mut self, slot: Option<usize>, id: u32) {
            match slot {
                Some(i) if i < MAX_OBJECTS => {
                    if self.0.len() <= i {
                        self.0.resize(i + 1, None);
                    }
                    self.0[i] = Some(id);
                }
                Some(_) => {}
                None => match self.0.iter().position(Option::is_none) {
                    Some(i) => self.0[i] = Some(id),
                    None if self.0.len() < MAX_OBJECTS => self.0.push(Some(id)),
                    None => {}
                },
            }
        }

        fn delete(&mut self, i: u32) {
            if let Some(s) = self.0.get_mut(i as usize) {
                *s = None;
            }
        }
    }

    #[test]
    fn handle_table_picks_the_same_slots_as_the_first_free_scan() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for round in 0..20 {
            // Small tables exercise reuse; some rounds also run past the cap and use explicit EMF slots.
            let span = if round % 2 == 0 { 12 } else { MAX_OBJECTS as u64 + 50 };
            let (mut cv, mut naive) = (Canvas::new(), Naive(Vec::new()));
            for id in 0..20_000u32 {
                match rnd(10) {
                    0..=4 => {
                        cv.add_object(None, pen(id));
                        naive.add(None, id);
                    }
                    5 | 6 if round >= 10 => {
                        let slot = rnd(span + 20) as usize;
                        cv.add_object(Some(slot), pen(id));
                        naive.add(Some(slot), id);
                    }
                    _ => {
                        let i = rnd(span + 5) as u32;
                        cv.delete_object(i);
                        naive.delete(i);
                    }
                }
                if id % 500 == 0 || id == 19_999 {
                    let got: Vec<Option<u32>> = cv.objects.iter().map(id_of).collect();
                    assert_eq!(got, naive.0, "round {round}, step {id}");
                }
            }
        }
    }
}
