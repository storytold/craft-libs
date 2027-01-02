//! Metafiles: reads Windows Metafiles (WMF), Enhanced Metafiles (EMF), EMF+, QuickDraw PICT and
//! binary Computer Graphics Metafiles (CGM) into a neutral vector model, and (feature `write`)
//! writes EMF, WMF and QuickDraw pictures (PICT).
//!
//! [`parse`] plays a file's records on a model of the device context and returns a [`Picture`]:
//! filled and stroked paths with their line styles, pattern fills, RGBA bitmaps and text strings,
//! each with the clip it was drawn under, in a picture frame with y down. Nothing in the model
//! belongs to an application: mapping it onto a document (or drawing it) is the caller's.
//! [`Picture::place`] fits a picture into a rectangle for callers that draw it. [`parse_blended`]
//! gives a picture with the blends that inverted shapes need. [`parse_pict`]
//! reads QuickDraw pictures ([`parse_pict_blended`] with the blends their transfer modes need) and
//! [`parse_cgm`] binary Computer Graphics Metafiles into the same model.
//!
//! Text stays font-agnostic: a [`Text`] item names the font the file asks for and carries the
//! string, its advances and alignment; the caller resolves the font and draws the glyphs.
//!
//! The reader is pure Rust over byte slices (no file system), so it builds for wasm. [`PartReader`]
//! reads the same files from a source that can seek, without holding them whole. Every read is
//! bounds-checked and every count is capped; hostile input yields a shorter picture or an [`Error`],
//! never a panic. Records follow MS-WMF, MS-EMF and MS-EMFPLUS, and CGM elements ISO/IEC 8632-3;
//! the README lists the records read and the limits. Records of a type the reader does not know
//! are counted in [`Picture::skipped_records`]; a parse stopped at a limit, images left out, clips
//! not applied and raster operations not played are reported in the other `Picture` fields.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod budget;
mod bytes;
mod canvas;
pub mod cgm;
mod clip;
mod cliprect;
mod combine;
mod dib;
mod emf;
mod emfplus;
mod eof;
mod frame;
mod geom;
mod limits;
mod parts;
pub mod pict;
mod place;
mod plusclip;
mod rop;
mod size;
mod text;
mod tiff;
mod units;
mod wmf;

#[cfg(feature = "write")]
pub mod write;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::io;
use std::sync::Arc;

use bytes::Bytes;
use canvas::Raw;
pub use cgm::{Cgm, CgmError, CgmNotes, is_cgm, parse as parse_cgm};
pub use eof::ends_early;
use geom::{Op, P};
pub use limits::Limits;
use parts::Input;
pub use parts::PartReader;
pub use pict::{Blend, Blended, TruncationReason, is_pict, parse as parse_pict, parse_blended as parse_pict_blended};
pub use place::{MAX_BITMAP_SIDE, PlacedClip, PlacedItem, bez_path, crop_window, pull_in_boxes};
pub use size::size;
pub use text::{Font, HAlign, SYMBOL_CHARSET, Text, VAlign};
pub use units::{EmfDevice, EmfPhysicalSize, UnitFacts, unit_facts};

/// Items kept from each chunk of a file ([`Limits`]). Past the cap the parse stops and keeps what it
/// has.
pub(crate) const MAX_ITEMS: usize = 200_000;
/// Object table slots (WMF handles, EMF object indices).
pub(crate) const MAX_OBJECTS: usize = 4096;
/// Largest bitmap in pixels (about 40 megapixels, 160 MB of RGBA).
pub(crate) const MAX_PIXELS: usize = 40_000_000;
/// DC save-stack depth.
pub(crate) const MAX_STACK: usize = 1024;
/// Points in one record, and operations that each chunk of a file ([`Limits`]) adds to an open path
/// bracket.
pub(crate) const MAX_PATH_OPS: usize = 2_000_000;
/// Bytes of path ops and pixels kept from each chunk of a file ([`Limits`], about 256 MB).
pub(crate) const MAX_BYTES: usize = 256 * 1024 * 1024;
/// Maximum metafile nesting depth (EMF+ metafile images and WMF-wrapped EMFs).
pub(crate) const MAX_NESTED_DEPTH: u8 = 3;

/// A parsed metafile. Items use coordinates in `0..width` and `0..height`, y down.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Picture {
    /// Size of the drawing in its own units: points for placeable WMF, EMF and CGM (from the frame),
    /// device or logical units otherwise.
    pub width: f32,
    pub height: f32,
    pub items: Vec<Item>,
    /// Records of a type the reader does not know (neither drawn nor known to change nothing that
    /// is kept), region paints and gradient fills whose data cannot be read or that are past a limit
    /// (see the README), and `SETROP2` records with a mode that does not exist. A caller can tell its user that part of the file was not read. An EMF+
    /// metafile image adds the records skipped inside it once, the first time it is drawn.
    pub skipped_records: u32,
    /// The reader returned partial artwork after reaching a limit, such as the item budget,
    /// clip depth or the number of operations in a path bracket. Truncation reported by a nested
    /// metafile also sets this flag. Some other per-record limits can still shorten data without
    /// setting it (see the README).
    pub truncated: bool,
    /// Granular reason why decoding halted early, distinguishing premature EOF from safety budget exhaustion.
    pub truncation_reason: Option<TruncationReason>,
    /// Images the file asks to draw that the reader did not read: bitmaps past a size, item, byte or
    /// decode limit or in a form the reader cannot decode, EMF+ metafile images that do not parse or
    /// are nested deeper than 3 levels, and pattern or texture brushes whose bitmap was not read, a
    /// pen's brush included (counted when the brush or pen is created). An image whose source rectangle selects none of its pixels, or that
    /// has no pixels, draws nothing and is not counted. Bitmaps left out while clipping to an EMF+
    /// clip (see the README's limits) are not counted here.
    pub dropped_images: u32,
    /// Clip changes the reader does not apply as the file asks. Clips are intersected, cut and
    /// combined with shapes beside them exactly. Merging the outlines of overlapping shapes (a
    /// union, or a combination with a clip made of several shapes) needs the `clip-ops` feature;
    /// without it, for shapes past the README's limits, and once the file has used up its work
    /// budget, a GDI clip stays as it was, an EMF+ union is drawn as the rectangle around both areas
    /// and the other EMF+ modes keep the area they started from. Regions of more rectangles than are
    /// read, and regions that cannot be read, are counted too. Drawing after a counted change may
    /// show more or less than the file asks. A change that cannot alter the clip is not counted.
    pub ignored_clips: u32,
    /// Raster operations that need the pixels already drawn, which a picture does not hold: those
    /// that invert some of them, such as `DSTINVERT`, a region inversion, or `PATINVERT` with a brush
    /// that is not black ([`parse_blended`] gives the first two as items). So is each shape drawn as
    /// a copy under a `SETROP2` mix mode that the reader does not play, `R2_NOT` among them unless
    /// [`parse_blended`] reads the file. The bits an operation takes from the source and the brush are drawn. An
    /// operation that reads the brush when none is selected draws its source as copied and is counted
    /// as well. In a QuickDraw picture, the drawing whose transfer mode the reader does not know, or
    /// whose result can differ from QuickDraw's (see the README).
    pub unplayed_raster_ops: u32,
}

/// How the ends of an open stroke and of its dashes are drawn (`PS_ENDCAP_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cap {
    #[default]
    Round,
    Square,
    Flat,
}

/// How the corners of a stroke are drawn (`PS_JOIN_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Join {
    #[default]
    Round,
    Bevel,
    Miter,
}

/// Caps, joins and dashes of a stroke. The default is GDI's: round caps and joins, a miter limit
/// of 10, a solid line.
#[derive(Debug, Clone, PartialEq)]
pub struct LineStyle {
    pub cap: Cap,
    pub join: Join,
    /// Longest miter as a multiple of the stroke width (for [`Join::Miter`]).
    pub miter_limit: f32,
    /// Dash, gap, dash, gap… lengths in the units of the stroke width, starting at the path's
    /// start. Empty is a solid line.
    pub dash: Vec<f32>,
}

impl Default for LineStyle {
    fn default() -> Self {
        LineStyle { cap: Cap::Round, join: Join::Round, miter_limit: 10.0, dash: Vec::new() }
    }
}

impl LineStyle {
    /// The same style with its dash lengths times `k`. None when a length stops being finite.
    fn scaled(&self, k: f64) -> Option<LineStyle> {
        let dash = self.dash.iter().map(|d| f(f64::from(*d) * k)).collect::<Option<Vec<f32>>>()?;
        Some(LineStyle { dash, ..self.clone() })
    }
}

/// A clip path, in picture units: a path the file selects as a clip (`SELECTCLIPPATH`, an EMF+ clip
/// path or region), or a combination of clips. Items clipped by the same path share it, so
/// `Arc::ptr_eq` tells which items a clip covers.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipPath {
    pub segs: Vec<Seg>,
    pub even_odd: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A filled and/or stroked path, in picture coordinates.
    Path {
        segs: Vec<Seg>,
        fill: Option<[u8; 4]>,
        /// Colour and width in picture units.
        stroke: Option<([u8; 4], f32)>,
        /// Caps, joins and dashes of the stroke (dash lengths in picture units).
        line: LineStyle,
        even_odd: bool,
        /// Clip region in picture units, each rectangle `[x0, y0, x1, y1]`. None is the default clip.
        region: Option<Vec<[f32; 4]>>,
        /// Clip paths: the item shows inside all of them (and inside `region`). Outermost first.
        clips: Vec<Arc<ClipPath>>,
    },
    /// A bitmap stretched into `rect` = `[x, y, w, h]` (picture units), RGBA8 rows top-down, straight
    /// alpha.
    Bitmap {
        rect: [f32; 4],
        /// The unit square (the whole bitmap, y down) to picture space as affine coefficients
        /// `[a, b, c, d, e, f]` (`x' = a·x + c·y + e`, `y' = b·x + d·y + f`, kurbo's order). For an
        /// upright bitmap this is `rect` again (`[w, 0, 0, h, x, y]`); under a world transform that
        /// turns or skews the bitmap it carries the turn, and `rect` is the box around the turned bitmap.
        transform: [f64; 6],
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        /// Clip region in picture units. None is the default clip.
        region: Option<Vec<[f32; 4]>>,
        /// Clip paths, as on [`Item::Path`].
        clips: Vec<Arc<ClipPath>>,
    },
    /// A path filled with a repeating tile (pattern and hatch brushes). Items filled with the same
    /// brush share its tile.
    Pattern {
        segs: Vec<Seg>,
        even_odd: bool,
        tile: Arc<Tile>,
        /// Clip region in picture units. None is the default clip.
        region: Option<Vec<[f32; 4]>>,
        /// Clip paths, as on [`Item::Path`].
        clips: Vec<Arc<ClipPath>>,
    },
    /// A text string.
    Text(Box<Text>),
}

impl Item {
    /// The clip region and the clip paths the item shows inside.
    pub(crate) fn clip(&self) -> (Option<&[[f32; 4]]>, &[Arc<ClipPath>]) {
        let (region, clips) = match self {
            Item::Path { region, clips, .. } | Item::Bitmap { region, clips, .. } | Item::Pattern { region, clips, .. } => (region, clips),
            Item::Text(t) => (&t.region, &t.clips),
        };
        (region.as_deref(), clips)
    }
}

/// A brush tile: RGBA8 rows top-down (transparent where the brush leaves the background), each
/// pixel `cell` picture units, with a tile's top-left corner at `origin`.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub cell: [f32; 2],
    pub origin: [f32; 2],
    /// The tile is a gradient or a texture sampled over the one shape it fills, which it covers
    /// without repeating.
    pub sampled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("not a WMF or EMF file")]
    NotMetafile,
    #[error("not a PICT file")]
    NotPict,
    #[error("metafile header is truncated or invalid")]
    BadHeader,
    #[error("metafile has no readable records")]
    NoRecords,
}

/// The picture frame in device units (`rect` = `[x, y, w, h]`) and, when the file states one, its
/// size in picture units.
pub(crate) struct Frame {
    pub rect: [f64; 4],
    pub size: Option<(f64, f64)>,
}

/// Parses a WMF (placeable or plain) or EMF file for a caller that draws items one over another
/// without blending. What the file inverts is counted in [`Picture::unplayed_raster_ops`]: a shape
/// under the mix mode `R2_NOT` is drawn in its own colors, and a region inversion and `DSTINVERT`
/// are left out. Another raster operation that inverts draws the bits it takes from the source and
/// the brush.
pub fn parse(bytes: &[u8]) -> Result<Picture, Error> {
    // Memory is refused only by `Limits::with_room`.
    Limits::default().parse(bytes).unwrap_or(Err(Error::NoRecords))
}

/// [`Limits::parse`] for a file in memory or read in parts.
pub(crate) fn parse_input(input: Input<'_>, limits: Limits) -> io::Result<Result<Picture, Error>> {
    limits.run(|| play(input, 0, None, false).map(|played| played.picture))
}

/// Parses a WMF, EMF or QuickDraw picture with the blends its items need: what a WMF or an EMF
/// inverts (shapes under `R2_NOT`, region inversions, and `DSTINVERT`, also through a mask that
/// leaves the rest alone) is white with [`Blend::Difference`]. In a metafile image of an EMF+ file it is counted as [`parse`] counts it.
pub fn parse_blended(bytes: &[u8]) -> Result<Blended, Error> {
    // Memory is refused only by `Limits::with_room`.
    Limits::default().parse_blended(bytes).unwrap_or(Err(Error::NoRecords))
}

/// [`Limits::parse_blended`] for a file in memory or read in parts.
pub(crate) fn parse_blended_input(input: Input<'_>, limits: Limits) -> io::Result<Result<Blended, Error>> {
    limits.run(|| play(input, 0, None, true).map(|Played { picture, blends, .. }| Blended { picture, blends }))
}

/// A picture, with what the reader of the file around it also needs to know.
#[derive(Debug, PartialEq)]
pub(crate) struct Played {
    pub picture: Picture,
    /// See [`Blended::blends`]. Empty when the file was played without blends.
    pub blends: Vec<Option<Blend>>,
    /// See [`canvas::Canvas::unread`].
    pub unread: bool,
}

/// [`parse`] for a metafile inside the one being parsed: it draws on the same budgets.
pub(crate) fn parse_nested(bytes: &[u8], depth: u8) -> Result<Played, Error> {
    limits::nested(|| play(Input::memory(bytes), depth, None, false))
}

/// Plays a file. `size` takes the place of the size an EMF states. With `blends`, items can need a
/// [`Blend`] with what is below them.
fn play(input: Input<'_>, depth: u8, size: Option<(f64, f64)>, blends: bool) -> Result<Played, Error> {
    if depth > MAX_NESTED_DEPTH {
        return Err(Error::NoRecords);
    }
    let b = Bytes(input.head);
    let (cv, frame) = if emf::is_emf(b) {
        let (cv, mut frame) = emf::parse(input, depth, blends)?;
        if size.is_some() {
            let rect = frame.map(|f| f.rect).or_else(|| bbox(&cv.items).map(|[x0, y0, x1, y1]| [x0, y0, x1 - x0, y1 - y0]));
            frame = rect.map(|rect| Frame { rect, size });
        }
        (cv, frame)
    } else if wmf::is_wmf(b) {
        // A WMF converted from an EMF can carry the original in MFCOMMENT escapes; Office draws
        // the WMF's own records (its dx rounding shows), so the copy is used only when the outer
        // WMF produces no drawing items of its own, or when the conversion left out a picture that
        // the copy still has and the copy is read to its end.
        let mut parsed = wmf::parse(input, blends)?;
        let nothing_drawn = parsed.cv.items.is_empty();
        // The size of a placeable WMF is in points, and that of any other is its window in logical
        // units. The EMF fills it, so a caller scales both by the same unit. An EMF that states its
        // own size in points keeps that in a placeable WMF.
        let own_size = parsed.frame.as_ref().map(|f| f.size.unwrap_or((f.rect[2], f.rect[3])));
        let own_size = own_size.filter(|&(w, h)| [w, h].into_iter().all(|v| f(v).is_some_and(|v| v > 0.0)));
        let both_in_points = parsed.frame.as_ref().is_some_and(|f| f.size.is_some())
            && parsed.embedded_emf.as_deref().is_some_and(|emf| emf::frame_from_header(Bytes(emf)).is_some());
        if nothing_drawn || (own_size.is_some() && lost_a_blended_picture(&parsed)) {
            if parsed.embedded_emf_capped {
                parsed.cv.truncated_inside = true;
            } else if let Some(emf_bytes) = parsed.embedded_emf.as_deref()
                && emf::is_emf(Bytes(emf_bytes))
            {
                if depth >= MAX_NESTED_DEPTH {
                    parsed.cv.truncated_inside = true;
                } else {
                    let size = own_size.filter(|_| !both_in_points);
                    let read = || play(Input::memory(emf_bytes), depth + 1, size, blends).ok();
                    if !nothing_drawn {
                        // Nothing of the WMF's drawing is shown, so what it left out is not reported.
                        if let Some(played) = limits::optional(read).filter(|played| read_whole_with_bitmap(played, &parsed.cv)) {
                            return Ok(played);
                        }
                    } else if let Some(mut played) = limits::nested(read) {
                        let pic = &mut played.picture;
                        pic.skipped_records = pic.skipped_records.saturating_add(parsed.cv.skipped);
                        pic.truncated |= parsed.cv.full() || parsed.cv.truncated_inside;
                        pic.dropped_images = pic.dropped_images.saturating_add(parsed.cv.dropped_images);
                        pic.ignored_clips = pic.ignored_clips.saturating_add(parsed.cv.ignored_clips);
                        pic.unplayed_raster_ops = pic.unplayed_raster_ops.saturating_add(parsed.cv.unplayed_raster_ops);
                        played.unread |= parsed.cv.unread;
                        return Ok(played);
                    }
                }
            }
        }
        (parsed.cv, parsed.frame)
    } else if pict::is_pict(input.head) {
        return pict::play(input, blends).map(|Blended { picture, blends }| Played { picture, blends, unread: false });
    } else {
        return Err(Error::NotMetafile);
    };
    if limits::refused() {
        // The file gives no picture, so none is built.
        return Err(Error::NoRecords);
    }
    let (skipped, truncated, unread) = (cv.skipped, cv.full() || cv.truncated_inside, cv.unread);
    let (dropped_images, ignored_clips, unplayed_raster_ops) = (cv.dropped_images, cv.ignored_clips, cv.unplayed_raster_ops);
    let mut kept = Vec::new();
    let pic = if blends {
        let (raw, all) = cv.into_blended();
        build_kept(raw, frame, |i| kept.push(all.get(i).copied().flatten()))
    } else {
        build(cv.items, frame)
    };
    let picture = Picture { skipped_records: skipped, truncated, dropped_images, ignored_clips, unplayed_raster_ops, ..pic };
    Ok(Played { picture, blends: kept, unread })
}

/// Whether the EMF a WMF was converted from has a picture that the WMF is missing. A WMF has no
/// record for a picture with alpha (`EMR_ALPHABLEND`), and the conversion leaves it out: of the icon
/// and caption that stand for a file embedded in a document, only the caption is then left. An EMF
/// that stops before its end record may miss other drawing, so it does not count.
fn lost_a_blended_picture(parsed: &wmf::ParsedWmf) -> bool {
    !parsed.cv.items.iter().any(|item| matches!(item, Raw::Bitmap { .. }))
        && parsed.cv.dropped_images == 0
        && parsed.embedded_emf.as_deref().is_some_and(|emf| emf::is_whole_with_alpha_blend(Bytes(emf)))
}

/// Whether the EMF shows a bitmap, is complete, and has no dropped images, skipped records or records
/// that were not read in full. It can report no more ignored clips or unplayed raster operations than
/// the WMF.
fn read_whole_with_bitmap(played: &Played, wmf: &canvas::Canvas) -> bool {
    let pic = &played.picture;
    !played.unread
        && !pic.truncated
        && pic.dropped_images == 0
        && pic.skipped_records == 0
        && pic.ignored_clips <= wmf.ignored_clips
        && pic.unplayed_raster_ops <= wmf.unplayed_raster_ops
        && pic.items.iter().any(|item| matches!(item, Item::Bitmap { .. }))
}

/// True when the bytes start like a WMF (placeable or plain header) or an EMF.
pub fn is_metafile(bytes: &[u8]) -> bool {
    sniff(bytes).is_some()
}

/// A metafile format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Enhanced Metafile (32-bit coordinates, Bézier curves, paths and clipping), with or without
    /// EMF+ records.
    Emf,
    /// Windows Metafile, with or without a placeable header (16-bit coordinates, polygons).
    Wmf,
}

/// The metafile format `bytes` start like, if any.
pub fn sniff(bytes: &[u8]) -> Option<Kind> {
    let b = Bytes(bytes);
    if emf::is_emf(b) {
        Some(Kind::Emf)
    } else if wmf::is_wmf(b) {
        Some(Kind::Wmf)
    } else {
        None
    }
}

/// Maps device-space output into the picture frame. Without a usable frame the frame is the bounding
/// box of the drawing, so the origin is still the top-left of what was drawn.
pub(crate) fn build(raw: Vec<Raw>, frame: Option<Frame>) -> Picture {
    build_kept(raw, frame, |_| ())
}

/// [`build`], calling `kept` with the index in `raw` of every item the picture gets, in order.
pub(crate) fn build_kept(raw: Vec<Raw>, frame: Option<Frame>, mut kept: impl FnMut(usize)) -> Picture {
    let frame = frame.filter(|f| f.rect.iter().all(|v| v.is_finite()) && f.rect[2] > 0.0 && f.rect[3] > 0.0);
    let (rect, size) = match frame {
        Some(f) => (f.rect, f.size.unwrap_or((f.rect[2], f.rect[3]))),
        None => match bbox(&raw) {
            Some([x0, y0, x1, y1]) => ([x0, y0, x1 - x0, y1 - y0], (x1 - x0, y1 - y0)),
            None => return Picture::default(),
        },
    };
    let sx = if rect[2] > 0.0 { size.0 / rect[2] } else { 1.0 };
    let sy = if rect[3] > 0.0 { size.1 / rect[3] } else { 1.0 };
    let tf = move |p: P| ((p.0 - rect[0]) * sx, (p.1 - rect[1]) * sy);
    let stroke_scale = (sx + sy) / 2.0;
    // No stroke is wider than the picture's diagonal: anything wider is a mapping artefact.
    let diag = size.0.hypot(size.1);
    // Tiles shared by several fills stay shared.
    let mut tiles: HashMap<*const canvas::RawTile, (Arc<canvas::RawTile>, Arc<Tile>)> = HashMap::new();
    // So do clip paths. None is a path with a point that is not finite: its items are left out.
    let mut clip_paths: ClipCache = HashMap::new();
    let everything = everything_drawn(&raw, rect);
    let mut clip = |region: canvas::RawClip| -> Option<ItemClip> {
        let mut paths = Vec::with_capacity(region.paths.len());
        for raw in region.paths {
            let key = Arc::as_ptr(&raw);
            let mapped = match clip_paths.get(&key) {
                Some((_, c)) => c.clone(),
                None => {
                    // Everything outside a path is, under the even-odd rule, the path in a rectangle
                    // around it and all that is drawn. An item too far away for the picture does not
                    // take the rectangle with it.
                    let outer = if raw.inverse { around(&raw.ops, everything) } else { Vec::new() };
                    let held = |p: P| {
                        let ((x, y), most) = (tf(p), f64::from(f32::MAX));
                        (x.clamp(-most, most), y.clamp(-most, most))
                    };
                    let outer = outer.iter().map(|op| seg(op, held));
                    let c = outer
                        .chain(raw.ops.iter().map(|op| seg(op, tf)))
                        .collect::<Option<Vec<Seg>>>()
                        .map(|segs| Arc::new(ClipPath { segs, even_odd: raw.even_odd }));
                    // The raw path is kept with its key, so the address is never reused by another.
                    clip_paths.insert(key, (raw, c.clone()));
                    c
                }
            };
            paths.push(mapped?);
        }
        Some((map_region(region.rects.as_deref(), &tf)?, paths))
    };
    let mut item = |r: Raw| match r {
        Raw::Path { ops, fill, stroke, line, even_odd, region } => {
            let segs = ops.iter().map(|op| seg(op, tf)).collect::<Option<Vec<Seg>>>()?;
            if segs.len() < 2 {
                return None;
            }
            let stroke = stroke.and_then(|(c, w)| Some((c, f((w * stroke_scale).min(diag))?)));
            let (region, clips) = clip(region)?;
            Some(Item::Path { segs, fill, stroke, line: line.scaled(stroke_scale)?, even_odd, region, clips })
        }
        Raw::Bitmap { rect: r, xf, img, region, .. } => {
            let (x, y) = tf((r[0], r[1]));
            let rect = [f(x)?, f(y)?, f(r[2] * sx)?, f(r[3] * sy)?];
            let (e, g) = tf((xf[4], xf[5]));
            let transform = [xf[0] * sx, xf[1] * sy, xf[2] * sx, xf[3] * sy, e, g];
            if !transform.iter().all(|v| v.is_finite()) {
                return None;
            }
            let (region, clips) = clip(region)?;
            Some(Item::Bitmap { rect, transform, width: img.w as u32, height: img.h as u32, rgba: img.px, region, clips })
        }
        Raw::Pattern { ops, even_odd, tile, region } => {
            let segs = ops.iter().map(|op| seg(op, tf)).collect::<Option<Vec<Seg>>>()?;
            if segs.len() < 2 {
                return None;
            }
            let key = Arc::as_ptr(&tile);
            let tile = match tiles.get(&key) {
                Some((_, t)) => t.clone(),
                None => {
                    let (ox, oy) = tf(tile.origin);
                    let t = Arc::new(Tile {
                        width: u32::try_from(tile.w).ok()?,
                        height: u32::try_from(tile.h).ok()?,
                        rgba: tile.px.clone(),
                        cell: [f(tile.cell[0] * sx)?, f(tile.cell[1] * sy)?],
                        origin: [f(ox)?, f(oy)?],
                        sampled: tile.sampled,
                    });
                    // The raw tile is kept with its key, so the address is never reused by another.
                    tiles.insert(key, (tile.clone(), t.clone()));
                    t
                }
            };
            let (region, clips) = clip(region)?;
            Some(Item::Pattern { segs, even_odd, tile, region, clips })
        }
        Raw::Text { mut text, region } => {
            // Device to picture: scale by (sx, sy) after moving the frame's corner to the origin.
            let [a, b, c, d, e, g] = text.transform;
            let (e, g) = tf((e, g));
            text.transform = [a * sx, b * sy, c * sx, d * sy, e, g];
            if !text.transform.iter().all(|v| v.is_finite()) {
                return None;
            }
            if let Some([x0, y0, x1, y1]) = text.clip {
                let (p, q) = (tf((f64::from(x0), f64::from(y0))), tf((f64::from(x1), f64::from(y1))));
                text.clip = Some([f(p.0.min(q.0))?, f(p.1.min(q.1))?, f(p.0.max(q.0))?, f(p.1.max(q.1))?]);
            }
            (text.region, text.clips) = clip(region)?;
            Some(Item::Text(text))
        }
    };
    let items = raw.into_iter().enumerate().filter_map(|(i, r)| item(r).inspect(|_| kept(i))).collect();
    Picture { width: f(size.0).unwrap_or(0.0), height: f(size.1).unwrap_or(0.0), items, ..Picture::default() }
}

/// A rectangle `[x0, y0, x1, y1]` with room around the frame `[x, y, w, h]` and every item, or None
/// when no item is clipped to the outside of a path.
fn everything_drawn(raw: &[Raw], [x, y, w, h]: [f64; 4]) -> Option<[f64; 4]> {
    raw.iter().any(|r| r.region().paths.iter().any(|p| p.inverse)).then(|| {
        let frame = [x, y, x + w, y + h];
        let b = bbox(raw).map_or(frame, |b| [b[0].min(frame[0]), b[1].min(frame[1]), b[2].max(frame[2]), b[3].max(frame[3])]);
        // Outlines and text reach past the points they are placed by.
        let room = (b[2] - b[0]) + (b[3] - b[1]);
        [b[0] - room, b[1] - room, b[2] + room, b[3] + room]
    })
}

/// A rectangle around the path `ops` and `everything`, clear of the path's edges.
fn around(ops: &[Op], everything: Option<[f64; 4]>) -> Vec<Op> {
    let path = cliprect::ops_bbox(ops).filter(|b| b.iter().all(|v| v.is_finite()));
    let around = match (path, everything) {
        (Some(p), Some(e)) => {
            let room = (p[2] - p[0]) + (p[3] - p[1]);
            Some([e[0].min(p[0] - room), e[1].min(p[1] - room), e[2].max(p[2] + room), e[3].max(p[3] + room)])
        }
        (p, e) => p.or(e),
    };
    around.map(|[l, t, r, b]| geom::rect(l, t, r, b)).unwrap_or_default()
}

/// An item's clip in picture units: the region rectangles and the clip paths.
type ItemClip = (Option<Vec<[f32; 4]>>, Vec<Arc<ClipPath>>);

/// Device clip paths already mapped into the picture, by address.
type ClipCache = HashMap<*const canvas::RawClipPath, (Arc<canvas::RawClipPath>, Option<Arc<ClipPath>>)>;

/// Copies a region for one item. Every item was charged for the rectangles it is drawn under, so the
/// copies stay within the byte limit.
fn map_region(region: Option<&[[f64; 4]]>, tf: &impl Fn(P) -> P) -> Option<Option<Vec<[f32; 4]>>> {
    let Some(rects) = region else { return Some(None) };
    let mut out = Vec::with_capacity(rects.len());
    for &[x0, y0, x1, y1] in rects {
        let (p, q) = (tf((x0, y0)), tf((x1, y1)));
        out.push([f(p.0.min(q.0))?, f(p.1.min(q.1))?, f(p.0.max(q.0))?, f(p.1.max(q.1))?]);
    }
    Some(Some(out))
}

fn f(v: f64) -> Option<f32> {
    let v = v as f32;
    v.is_finite().then_some(v)
}

fn seg(op: &Op, tf: impl Fn(P) -> P) -> Option<Seg> {
    let pt = |p: P| {
        let (x, y) = tf(p);
        Some((f(x)?, f(y)?))
    };
    Some(match *op {
        Op::M(p) => {
            let (x, y) = pt(p)?;
            Seg::Move(x, y)
        }
        Op::L(p) => {
            let (x, y) = pt(p)?;
            Seg::Line(x, y)
        }
        Op::C(a, b, c) => {
            let (x1, y1) = pt(a)?;
            let (x2, y2) = pt(b)?;
            let (x3, y3) = pt(c)?;
            Seg::Cubic(x1, y1, x2, y2, x3, y3)
        }
        Op::Z => Seg::Close,
    })
}

/// Bounding box `[x0, y0, x1, y1]` over the finite points of the output.
fn bbox(raw: &[Raw]) -> Option<[f64; 4]> {
    let mut b: Option<[f64; 4]> = None;
    let mut grow = |p: P| {
        if p.0.is_finite() && p.1.is_finite() {
            b = Some(match b {
                None => [p.0, p.1, p.0, p.1],
                Some([x0, y0, x1, y1]) => [x0.min(p.0), y0.min(p.1), x1.max(p.0), y1.max(p.1)],
            });
        }
    };
    for r in raw {
        match r {
            Raw::Path { ops, .. } | Raw::Pattern { ops, .. } => {
                for op in ops {
                    match *op {
                        Op::M(p) | Op::L(p) => grow(p),
                        Op::C(a, c, d) => {
                            grow(a);
                            grow(c);
                            grow(d);
                        }
                        Op::Z => {}
                    }
                }
            }
            Raw::Bitmap { rect: [x, y, w, h], mapped_bounds, .. } => {
                let [l, t, r, b] = mapped_bounds.unwrap_or([*x, *y, x + w, y + h]);
                grow((l, t));
                grow((r, b));
            }
            Raw::Text { text: t, .. } => grow((t.transform[4], t.transform[5])),
        }
    }
    b
}
