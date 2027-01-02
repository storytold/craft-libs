//! EMF+ (MS-EMFPLUS): GDI+ drawing records carried in EMF comment records.
//!
//! Most EMF+ files are *dual*: the same picture is also drawn with plain EMF records as a
//! fallback for GDI. Office draws metafiles with GDI+, which plays the EMF+ records and skips
//! the plain ones (except after EmfPlusGetDC), and a fallback can be incomplete (a nested
//! metafile it lacks), so this reader does the same. It plays the records:
//! - brushes (solid, hatch, texture, linear and path gradients), pens, paths, images, fonts,
//!   string formats and regions, including objects split across several records;
//! - rectangles, polygons, lines, ellipses, paths and Béziers;
//! - bitmaps (raw pixel formats, and PNG/JPEG/GIF/TIFF/BMP payloads) and strings (DrawString,
//!   DrawDriverString with character codes);
//! - world and page transforms, save/restore and containers;
//! - arcs and pies;
//! - clipping to rectangles, paths and regions in every combine mode (see `plusclip.rs`; merging the
//!   outlines of overlapping areas needs the `clip-ops` feature);
//! - nested metafile images, and glyph-index driver strings in the Windows core fonts;
//! - cardinal splines (DrawCurve, DrawClosedCurve, FillClosedCurve), FillRegion, and Clear
//!   (over the picture frame).
//!
//! Every drawing record of MS-EMFPLUS §2.3.4 is played. Not drawn: image attributes and glyph
//! indices of other fonts. Deliberately ignored: rendering hints (antialias, text hint,
//! interpolation, pixel offset, compositing; the renderer has its own), SetRenderingOrigin (hatch
//! phase), SerializableObject image effects, the terminal-server records SetTSGraphics and
//! SetTSClip, and StrokeFillPath (0x4037), which the specification lists but gives no layout for
//! and GDI+ doesn't write.

use std::collections::HashMap;
use std::sync::Arc;

use crate::budget;
use crate::bytes::Bytes;
use crate::canvas::{BS_NULL, BS_SOLID, Brush, Canvas, LogFont, PS_NULL, Pen, R2_COPYPEN, RawTile, Xform, emfplus_hatch_tile, mul};
use crate::canvas::{MAX_CLIP_PATHS, Raw, RawClip, RawClipPath};
use crate::cliprect::{MAX_AREA_CLIP_WORK, clip_polygon_within, is_rect, ops_bbox, pts_bbox, rect_poly};
use crate::dib::Rgba;
use crate::geom::{Op, P};
use crate::limits;
use crate::plusclip::{Area, Mode, STEPS_PER_POINT};
use crate::text::{ETO_CLIPPED, Font};
use crate::{ClipPath, Item, LineStyle, MAX_STACK, Picture, Played, Seg, Tile};

/// "EMF+" as the comment identifier of an EMR_COMMENT holding EMF+ records.
pub(crate) const EMF_PLUS: u32 = 0x2B46_4D45;
const IDENTITY: Xform = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
/// GDI+ allows 64 objects; ids are a byte.
pub(crate) const MAX_OBJECTS: usize = 64;
/// Points per path or point list read, as the plain EMF reader caps paths.
pub(crate) const MAX_POINTS: usize = 100_000;
/// Gradient stops read from a brush.
pub(crate) const MAX_STOPS: usize = 256;
/// Characters per string.
pub(crate) const MAX_CHARS: usize = 32_768;
/// Bytes gathered for one object split across records.
pub(crate) const MAX_OBJECT_BYTES: usize = 64 * 1024 * 1024;
/// Nesting depth of region nodes.
pub(crate) const MAX_REGION_DEPTH: usize = 32;
/// Region nodes and path points parsed together, including nodes in sibling branches.
pub(crate) const MAX_REGION_WORK: usize = MAX_POINTS;

const TA_RIGHT: u32 = 2;
const TA_CENTER: u32 = 6;
const TA_BOTTOM: u32 = 8;
const TA_BASELINE: u32 = 24;

/// What a brush paints. Coordinates are in brush space, which `xf` maps to world space.
#[derive(Clone)]
enum Fill {
    Solid([u8; 4]),
    Hatch { style: u32, fg: [u8; 4], bg: [u8; 4] },
    Linear { rect: [f64; 4], stops: Stops, wrap: u32, xf: Xform },
    Radial { center: P, radius: P, stops: Stops, xf: Xform },
    Texture { img: Arc<Rgba>, wrap: u32, xf: Xform },
}

/// A gradient's positions, in order, and the colour at each. Every fill with the brush shares them.
type Stops = Arc<[(f64, [u8; 4])]>;

impl Fill {
    /// One colour standing for the brush (pens and text draw solid).
    fn color(&self) -> [u8; 4] {
        match self {
            Fill::Solid(c) | Fill::Hatch { fg: c, .. } => *c,
            Fill::Linear { stops, .. } | Fill::Radial { stops, .. } => ramp(stops, 0.5),
            Fill::Texture { img, .. } => img.px.get(..4).and_then(|c| c.try_into().ok()).unwrap_or([0, 0, 0, 255]),
        }
    }

    /// The colour at a brush-space point.
    fn sample(&self, p: P) -> [u8; 4] {
        match self {
            Fill::Solid(c) | Fill::Hatch { fg: c, .. } => *c,
            Fill::Linear { rect, stops, wrap, .. } => {
                let t = if rect[2] == 0.0 { 0.0 } else { (p.0 - rect[0]) / rect[2] };
                ramp(stops, wrap_t(t, *wrap))
            }
            Fill::Radial { center, radius, stops, .. } => {
                let (dx, dy) = ((p.0 - center.0) / radius.0.max(1e-9), (p.1 - center.1) / radius.1.max(1e-9));
                ramp(stops, dx.hypot(dy).min(1.0))
            }
            Fill::Texture { img, wrap, .. } => {
                let (w, h) = (img.w as f64, img.h as f64);
                if w == 0.0 || h == 0.0 {
                    return [0, 0, 0, 0];
                }
                if *wrap == 4 && !((0.0..w).contains(&p.0) && (0.0..h).contains(&p.1)) {
                    return [0, 0, 0, 0];
                }
                let x = (p.0.rem_euclid(w) as usize).min(img.w - 1);
                let y = (p.1.rem_euclid(h) as usize).min(img.h - 1);
                let i = (y * img.w + x) * 4;
                img.px.get(i..i + 4).and_then(|c| c.try_into().ok()).unwrap_or([0, 0, 0, 0])
            }
        }
    }

    fn xf(&self) -> Xform {
        match self {
            Fill::Linear { xf, .. } | Fill::Radial { xf, .. } | Fill::Texture { xf, .. } => *xf,
            _ => IDENTITY,
        }
    }
}

/// Where `t` lands under a wrap mode: tiled, mirrored (flip modes) or clamped.
fn wrap_t(t: f64, wrap: u32) -> f64 {
    if !t.is_finite() {
        return 0.0;
    }
    match wrap {
        1 | 3 => {
            let m = t.rem_euclid(2.0);
            if m > 1.0 { 2.0 - m } else { m }
        }
        4 => t.clamp(0.0, 1.0),
        _ => t.rem_euclid(1.0),
    }
}

/// The colour at `t` along sorted stops. It is worked out for every pixel of a gradient's tile, so the
/// stops around `t` are found by halving the list.
fn ramp(stops: &[(f64, [u8; 4])], t: f64) -> [u8; 4] {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return [0, 0, 0, 0] };
    if t <= first.0 {
        return first.1;
    }
    let next = stops.partition_point(|s| {
        #[cfg(test)]
        counted::add(&counted::STOPS);
        s.0 < t
    });
    let before = next.checked_sub(1).and_then(|i| stops.get(i));
    let (Some(&(a, ca)), Some(&(b, cb))) = (before, stops.get(next)) else { return last.1 };
    let k = if b > a { (t - a) / (b - a) } else { 0.0 };
    lerp(ca, cb, k)
}

/// Work that takes no steps from the budget, counted for the tests.
#[cfg(test)]
mod counted {
    use std::cell::Cell;
    use std::thread::LocalKey;

    thread_local! {
        /// Gradient stops compared with a position.
        pub static STOPS: Cell<usize> = const { Cell::new(0) };
        /// Painters made for a record.
        pub static PAINTERS: Cell<usize> = const { Cell::new(0) };
        /// Drawings the painter began.
        pub static DRAWS: Cell<usize> = const { Cell::new(0) };
    }

    pub fn add(count: &'static LocalKey<Cell<usize>>) {
        count.set(count.get() + 1);
    }
}

fn lerp(a: [u8; 4], b: [u8; 4], k: f64) -> [u8; 4] {
    let mut c = [0u8; 4];
    for i in 0..4 {
        c[i] = (f64::from(a[i]) + (f64::from(b[i]) - f64::from(a[i])) * k).round().clamp(0.0, 255.0) as u8;
    }
    c
}

#[derive(Clone)]
struct FontObj {
    em: f64,
    unit: u32,
    style: u32,
    family: String,
}

#[derive(Clone, Copy, Debug, Default)]
struct Format {
    flags: u32,
    align: u32,
    line_align: u32,
}

enum ImageData {
    Bitmap(Rgba),
    /// A nested WMF or EMF (EMF+) picture.
    Meta(Played),
}

/// Metafile images inside metafile images, at most.
#[cfg(test)]
pub(crate) const MAX_NESTING: usize = crate::MAX_NESTED_DEPTH as usize;

#[derive(Clone)]
enum Obj {
    Brush(Fill),
    Pen {
        color: [u8; 4],
        width: f64,
    },
    Path(Vec<Op>),
    Image(Arc<ImageData>),
    /// An image object that could not be read or kept (past a limit, or in a form the reader does
    /// not decode): drawing it counts a dropped image. The size of a bitmap, when its header gives one.
    LostImage(Option<(usize, usize)>),
    /// A texture brush whose image was not read or kept. It is counted as a dropped image when it is
    /// stored, and the slot is left empty.
    LostBrush,
    Font(FontObj),
    Format(Format),
    /// A region in world units. The flag is set when the area differs from the region the file
    /// describes (see [`region_node`]).
    Region(Area, bool),
}

/// An object arriving in several records: its id, type, total size and the bytes so far.
struct Partial {
    id: usize,
    kind: u16,
    total: usize,
    data: Vec<u8>,
}

struct Saved {
    id: u32,
    world: Xform,
    page: f64,
    clip: Area,
    /// Bytes of the polygons of this clip and of the ones saved before it.
    held: usize,
}

pub(crate) struct Plus {
    /// An EMF+ header said the file is dual: its plain EMF records are only a GDI fallback.
    dual: bool,
    /// An EmfPlusGetDC record opened a window of plain EMF records, until the next EMF+ record.
    gdi: bool,
    dpi: f64,
    world: Xform,
    page: f64,
    /// The clip in device units. The canvas has been charged for its paths.
    clip: Area,
    objects: Vec<Option<Obj>>,
    /// Whether the metafile image in each object slot has added its counts to the canvas.
    reported: Vec<bool>,
    /// Texture brushes not kept since the canvas last took the count.
    lost_brushes: u32,
    object_bytes: usize,
    stack: Vec<Saved>,
    partial: Option<Partial>,
    /// Nesting depth of the outer metafile being played.
    depth: u8,
    /// The picture frame in device units (`[x, y, w, h]`), what Clear paints.
    pub frame: Option<[f64; 4]>,
}

impl Plus {
    pub fn new(depth: u8) -> Self {
        Plus {
            dual: false,
            gdi: false,
            dpi: 96.0,
            world: IDENTITY,
            page: 1.0,
            clip: Area::everything(),
            objects: vec![None; MAX_OBJECTS],
            reported: vec![false; MAX_OBJECTS],
            lost_brushes: 0,
            object_bytes: 0,
            stack: Vec::new(),
            partial: None,
            depth,
            frame: None,
        }
    }

    /// Whether the plain EMF record that follows is drawn: always, except in a dual file outside
    /// an EmfPlusGetDC window.
    pub fn plays_gdi(&self) -> bool {
        !self.dual || self.gdi
    }

    /// Plays the EMF+ records of one EMR_COMMENT payload (after the identifier), which the comment says
    /// has `stated` bytes. A record that is not read in full, or that runs past the payload or the
    /// stated bytes, sets [`Canvas::unread`].
    pub fn comment(&mut self, cv: &mut Canvas, data: Bytes, stated: usize) {
        self.gdi = false;
        let mut pos = 0usize;
        while !cv.full() {
            // Up to three bytes after the last record pad the comment.
            let Some(tail) = data.tail(pos).filter(|tail| tail.0.len() > 3) else { break };
            let Some((typ, flags, size, rec)) = record_at(tail) else {
                cv.unread = true;
                break;
            };
            // Any EMF+ record ends a GetDC window; EmfPlusGetDC opens it again for its own.
            self.gdi = false;
            let read = self.record(cv, typ, flags, rec).is_some();
            cv.unread |= !read || size > tail.0.len() || size > stated.saturating_sub(pos);
            let Some(next) = pos.checked_add(size) else { break };
            pos = next;
        }
    }

    /// Whether an object split across records still waits for its other pieces.
    pub fn unfinished(&self) -> bool {
        self.partial.is_some()
    }

    /// World units to device pixels before the canvas's own mapping.
    fn xf(&self) -> Xform {
        mul(self.world, [self.page, 0.0, 0.0, self.page, 0.0, 0.0])
    }

    /// Draws under the current clip, whose polygon and paths it shares.
    fn painter(&self) -> Painter {
        #[cfg(test)]
        counted::add(&counted::PAINTERS);
        Painter { xf: self.xf(), clip: self.clip.clone() }
    }

    /// Plays a record. None when it is not read in full; `Some` also for one that is read and draws
    /// nothing.
    fn record(&mut self, cv: &mut Canvas, typ: u16, flags: u16, r: Bytes) -> Option<()> {
        if IGNORED.contains(&typ) {
            return Some(());
        }
        if typ == 0x4001 {
            self.dual = flags & 1 != 0;
            if let Some(d) = r.u32(8).map(f64::from).filter(|d| *d > 0.0 && *d < 100_000.0) {
                self.dpi = d;
            }
            // Version, flags and the two resolutions.
            return (r.0.len() >= 16).then_some(());
        }
        if typ == 0x4004 {
            self.gdi = true;
            return Some(());
        }
        let done = match typ {
            0x4008 => {
                let done = self.object(flags, r, cv.used().saturating_add(self.clip_bytes()));
                for _ in 0..std::mem::take(&mut self.lost_brushes) {
                    cv.drop_image();
                }
                done
            }
            0x4009 | 0x4013 | 0x401A..=0x401C | 0x4036 => self.record_image_text_region(cv, typ, flags, r),
            0x4025..=0x4035 => self.record_state(cv, typ, flags, r),
            0x4010..=0x4012 | 0x4016..=0x4019 => self.record_curve(cv, typ, flags, r),
            _ => self.record_shape(cv, typ, flags, r),
        };
        // What this player retains (objects, a continued object's pieces, the current and saved
        // clips) shares the canvas's byte budget.
        cv.hold(self.object_bytes.saturating_add(self.partial.as_ref().map_or(0, |p| p.data.len())).saturating_add(self.clip_bytes()));
        done
    }

    /// Bytes of the polygons of the current clip and of every saved one. The clip paths are shared
    /// with the items drawn under them, so the canvas is charged for those.
    fn clip_bytes(&self) -> usize {
        self.stack.last().map_or(0, |s| s.held).saturating_add(self.clip.poly_bytes())
    }

    /// Rectangle, polygon, ellipse and path records.
    fn record_shape(&mut self, cv: &mut Canvas, typ: u16, flags: u16, r: Bytes) -> Option<()> {
        let compressed = flags & 0x4000 != 0;
        let id = usize::from(flags & 0xFF);
        match typ {
            0x400A => {
                let fill = self.brush_of(flags, r.u32(0)?)?;
                let list = rects(r, 8, r.u32(4)? as usize, compressed, &mut cv.unread)?;
                let p = self.painter();
                for rc in list {
                    if cv.full() {
                        break;
                    }
                    p.fill(cv, &rect_ops(rc), &fill);
                }
                Some(())
            }
            0x400B => {
                let pen = self.pen(id)?;
                let list = rects(r, 4, r.u32(0)? as usize, compressed, &mut cv.unread)?;
                let p = self.painter();
                for rc in list {
                    if cv.full() {
                        break;
                    }
                    p.stroke(cv, &rect_ops(rc), pen);
                }
                Some(())
            }
            0x400C => {
                let fill = self.brush_of(flags, r.u32(0)?)?;
                let pts = points(r, 8, r.u32(4)? as usize, compressed, &mut cv.unread)?;
                self.painter().fill(cv, &poly_ops(&pts, true), &fill);
                Some(())
            }
            0x400D => {
                let pen = self.pen(id)?;
                let pts = points(r, 4, r.u32(0)? as usize, compressed, &mut cv.unread)?;
                self.painter().stroke(cv, &poly_ops(&pts, flags & 0x2000 != 0), pen);
                Some(())
            }
            0x400E => {
                let fill = self.brush_of(flags, r.u32(0)?)?;
                let rect = *rects(r, 4, 1, compressed, &mut cv.unread)?.first()?;
                self.painter().fill(cv, &ellipse_ops(rect), &fill);
                Some(())
            }
            0x400F => {
                let pen = self.pen(id)?;
                let rect = *rects(r, 0, 1, compressed, &mut cv.unread)?.first()?;
                self.painter().stroke(cv, &ellipse_ops(rect), pen);
                Some(())
            }
            0x4014 => {
                let fill = self.brush_of(flags, r.u32(0)?)?;
                let ops = self.path(id)?;
                if pays_for(cv, ops) {
                    self.painter().fill(cv, ops, &fill);
                }
                Some(())
            }
            0x4015 => {
                let ops = self.path(id)?;
                let pen = self.pen(r.u32(0)? as usize)?;
                if pays_for(cv, ops) {
                    self.painter().stroke(cv, ops, pen);
                }
                Some(())
            }
            _ => None,
        }
    }

    /// Curve, bezier and arc records.
    fn record_curve(&mut self, cv: &mut Canvas, typ: u16, flags: u16, r: Bytes) -> Option<()> {
        let compressed = flags & 0x4000 != 0;
        let id = usize::from(flags & 0xFF);
        match typ {
            0x4019 => {
                let pen = self.pen(id)?;
                let pts = points(r, 4, r.u32(0)? as usize, compressed, &mut cv.unread)?;
                let Some((first, rest)) = pts.split_first() else { return Some(()) };
                let mut ops = vec![Op::M(*first)];
                ops.extend(rest.as_chunks::<3>().0.iter().map(|c| Op::C(c[0], c[1], c[2])));
                self.painter().stroke(cv, &ops, pen);
                Some(())
            }
            // Cardinal splines: FillClosedCurve, DrawClosedCurve, DrawCurve.
            0x4016 => {
                let fill = self.brush_of(flags, r.u32(0)?)?;
                let tension = finite(r.f32(4)?)?;
                let pts = points(r, 12, r.u32(8)? as usize, compressed, &mut cv.unread)?;
                self.painter().fill(cv, &curve_ops(&pts, tension, true, 0, usize::MAX), &fill);
                Some(())
            }
            0x4017 => {
                let pen = self.pen(id)?;
                let tension = finite(r.f32(0)?)?;
                let pts = points(r, 8, r.u32(4)? as usize, compressed, &mut cv.unread)?;
                self.painter().stroke(cv, &curve_ops(&pts, tension, true, 0, usize::MAX), pen);
                Some(())
            }
            0x4018 => {
                let pen = self.pen(id)?;
                let tension = finite(r.f32(0)?)?;
                let (offset, segments) = (r.u32(4)? as usize, r.u32(8)? as usize);
                let pts = points(r, 16, r.u32(12)? as usize, compressed, &mut cv.unread)?;
                self.painter().stroke(cv, &curve_ops(&pts, tension, false, offset, segments), pen);
                Some(())
            }
            0x4010 => {
                let fill = self.brush_of(flags, r.u32(0)?)?;
                let [start, sweep] = floats::<2>(r, 4)?;
                let rect = *rects(r, 12, 1, compressed, &mut cv.unread)?.first()?;
                self.painter().fill(cv, &arc_ops(rect, start, sweep, true), &fill);
                Some(())
            }
            0x4011 | 0x4012 => {
                let pen = self.pen(id)?;
                let [start, sweep] = floats::<2>(r, 0)?;
                let rect = *rects(r, 8, 1, compressed, &mut cv.unread)?.first()?;
                self.painter().stroke(cv, &arc_ops(rect, start, sweep, typ == 0x4011), pen);
                Some(())
            }
            _ => None,
        }
    }

    /// Clear, region fill, image and text records.
    fn record_image_text_region(&mut self, cv: &mut Canvas, typ: u16, flags: u16, r: Bytes) -> Option<()> {
        let compressed = flags & 0x4000 != 0;
        let id = usize::from(flags & 0xFF);
        match typ {
            // Clear: the whole picture in one colour, whatever the clip (a transparent clear
            // leaves nothing to draw).
            0x4009 => {
                let c = argb(r.u32(0)?);
                let [x, y, w, h] = self.frame?;
                if c[3] == 0 || !(w > 0.0 && h > 0.0) {
                    return Some(());
                }
                let to_device = invert(mul(cv.world(), cv.device_affine()))?;
                let p = Painter { xf: to_device, clip: Area::everything() };
                p.fill(cv, &rect_ops([x, y, x + w, y + h]), &Fill::Solid(c));
                Some(())
            }
            // FillRegion: the region's area (as the clip reads it).
            0x4013 => {
                let fill = self.brush_of(flags, r.u32(0)?)?;
                let Some(Some(Obj::Region(area, _))) = self.objects.get(id) else { return None };
                if !cv.work(area.points().saturating_mul(STEPS_PER_POINT)) {
                    return Some(());
                }
                self.fill_region(cv, area.clone(), &fill)
            }
            0x401A => {
                let dst = *rects(r, 24, 1, compressed, &mut cv.unread)?.first()?;
                let Some(img) = self.image(cv, id, r) else { return Some(()) };
                self.draw_image(cv, &img, r, [dst[0], dst[1], dst[2] - dst[0], dst[3] - dst[1]])
            }
            0x401B => {
                let pts = points(r, 28, 3, compressed, &mut cv.unread)?;
                let (p0, p1, p2) = (*pts.first()?, *pts.get(1)?, *pts.get(2)?);
                let Some(img) = self.image(cv, id, r) else { return Some(()) };
                // The destination parallelogram's top-left, top-right and bottom-left corners; a
                // sheared or rotated one is drawn into its bounding rectangle's axes.
                let dst = [p0.0, p0.1, p1.0 - p0.0 + (p2.0 - p0.0), p2.1 - p0.1 + (p1.1 - p0.1)];
                self.draw_image(cv, &img, r, dst)
            }
            0x401C => self.draw_string(cv, flags, r),
            0x4036 => self.draw_driver_string(cv, flags, r),
            _ => None,
        }
    }

    /// Fills a region (world units): its polygon, its one path, or the picture frame for any other
    /// region, under a clip of the paths that are left. Without a frame, the smallest path that has
    /// bounds stands in for it. The picture then takes its size from what is filled, so that ends at
    /// the box the region's shapes have in common.
    fn fill_region(&self, cv: &mut Canvas, mut area: Area, fill: &Fill) -> Option<()> {
        let shared = area.shared_box();
        if area.is_nothing() || shared.is_some_and(|[l, t, r, b]| l >= r || t >= b) {
            // Shapes beside each other have nothing in common to fill.
            return Some(());
        }
        let to_device = mul(self.xf(), cv.device_affine());
        let bounded = area.paths.iter().enumerate().filter(|(_, p)| p.even_odd && !p.inverse);
        let size = |[l, t, r, b]: [f64; 4]| (r - l) * (b - t);
        let boxes = bounded.filter_map(|(i, p)| Some((i, ops_bbox(&p.ops)?)));
        let smallest = boxes.min_by(|a, b| size(a.1).total_cmp(&size(b.1)));
        // The shared box, for a shape that reaches past it in a file without a frame.
        let cut = |b: [f64; 4]| shared.filter(|s| self.frame.is_none() && (b[0] < s[0] || b[1] < s[1] || b[2] > s[2] || b[3] > s[3])).map(rect_poly);
        // The size of the box around a shape as it is drawn.
        let drawn = |a: &Area| a.map(to_device).and_then(|a| a.shared_box()).map_or(f64::INFINITY, size);
        let room = area.paths.len() + self.clip.paths.len() <= MAX_CLIP_PATHS;
        let ops = match (area.poly.take(), smallest.filter(|_| self.frame.is_none() || area.paths.len() == 1)) {
            (Some(pts), _) => {
                let part = pts_bbox(&pts).and_then(cut).and_then(|to| {
                    // Cutting would round a rectangle that reaches very far out to nothing.
                    if is_rect(&pts) { Some(to) } else { budget::within(MAX_AREA_CLIP_WORK, |left| clip_polygon_within(&pts, &to, left)) }
                });
                poly_ops(part.as_deref().unwrap_or(&pts), true)
            }
            // The path is left among the clip paths, with its curves. It is filled whole when there is
            // no room for one more there, or when the transform makes the turned box the larger one.
            (None, Some((i, b)))
                if room
                    && let Some(to) = cut(b)
                    && let Some(path) = area.paths.get(i)
                    && drawn(&Area::polygon(to.clone())) < drawn(&Area { poly: None, paths: vec![path.clone()] }) =>
            {
                poly_ops(&to, true)
            }
            (None, Some((i, _))) => area.paths.swap_remove(i).ops.clone(),
            (None, None) => {
                let [x, y, w, h] = self.frame?;
                let back = invert(to_device)?;
                poly_ops(&rect_poly([x, y, x + w, y + h]).into_iter().map(|p| apply(back, p)).collect::<Vec<_>>(), true)
            }
        };
        let mut painter = self.painter();
        if !area.paths.is_empty() {
            let Some(rest) = area.map(to_device) else {
                cv.ignore_clip();
                return Some(());
            };
            // The record is a few bytes, however many corners the clip has.
            if !cv.work(painter.clip.corners()) {
                return Some(());
            }
            let (clip, inexact) = Area::combine((painter.clip, false), (rest, false), Mode::Intersect);
            if inexact {
                // Without those paths the fill would cover what the region leaves out.
                cv.ignore_clip();
                return Some(());
            }
            painter.clip = self.keep(cv, clip)?;
        }
        // The region's outlines follow the even-odd rule, whatever fill mode the GDI records set.
        cv.save_dc();
        cv.set_polyfill(1);
        painter.fill(cv, &ops, fill);
        cv.restore_dc(-1);
        Some(())
    }

    /// `clip` with the canvas charged for the paths that the current clip does not hold. None, with
    /// the parse stopped, when that is past the byte limit.
    fn keep(&self, cv: &mut Canvas, mut clip: Area) -> Option<Area> {
        for p in &mut clip.paths {
            if !self.clip.paths.iter().any(|held| Arc::ptr_eq(held, p)) {
                *p = cv.keep_clip(p.clone())?;
            }
        }
        Some(clip)
    }

    /// Save / restore, transform and clip records.
    fn record_state(&mut self, cv: &mut Canvas, typ: u16, flags: u16, r: Bytes) -> Option<()> {
        let id = usize::from(flags & 0xFF);
        match typ {
            0x4025 | 0x4028 => r.u32(0).map(|i| self.push(cv, i)),
            0x4027 => r.u32(24).map(|i| self.push(cv, i)),
            0x4026 | 0x4029 => r.u32(0).map(|i| self.pop(i)),
            0x402A => matrix(r, 0).map(|m| self.world = m),
            0x402B => {
                self.world = IDENTITY;
                Some(())
            }
            0x402C => matrix(r, 0).and_then(|m| self.apply(m, flags)),
            0x402D => self.apply([1.0, 0.0, 0.0, 1.0, f64::from(r.f32(0)?), f64::from(r.f32(4)?)], flags),
            0x402E => self.apply([f64::from(r.f32(0)?), 0.0, 0.0, f64::from(r.f32(4)?), 0.0, 0.0], flags),
            0x402F => {
                let a = f64::from(r.f32(0)?).to_radians();
                self.apply([a.cos(), a.sin(), -a.sin(), a.cos(), 0.0, 0.0], flags)
            }
            0x4030 => {
                let page = f64::from(r.f32(0)?) * unit_px(u32::from(flags & 0xFF), self.dpi);
                if page.is_finite() && page > 0.0 && page < 1.0e6 {
                    self.page = page;
                }
                Some(())
            }
            0x4031 => {
                self.clip = Area::everything();
                Some(())
            }
            0x4032 => {
                let [x, y, w, h] = floats::<4>(r, 0)?;
                self.combine(cv, flags, &Area::polygon(rect_poly([x, y, x + w, y + h])), false)
            }
            0x4033 => {
                // The record is a few bytes, however long the path it names: pay before copying it.
                let Some(Some(Obj::Path(ops))) = self.objects.get(id) else { return None };
                if !budget::spend(ops.len().saturating_mul(STEPS_PER_POINT)) {
                    cv.ignore_clip();
                    return Some(());
                }
                let area = Area::path(ops.clone());
                self.combine(cv, flags, &area, false)
            }
            0x4034 => {
                let Some(Some(Obj::Region(area, inexact))) = self.objects.get(id) else { return None };
                if !area.read() {
                    cv.ignore_clip();
                    return Some(());
                }
                let (area, inexact) = (area.clone(), *inexact);
                self.combine(cv, flags, &area, inexact)
            }
            0x4035 => {
                let [dx, dy] = floats::<2>(r, 0)?;
                let a = mul(self.xf(), cv.device_affine());
                let (ox, oy) = (dx * a[0] + dy * a[2], dx * a[1] + dy * a[3]);
                match self.clip.map([1.0, 0.0, 0.0, 1.0, ox, oy]) {
                    Some(moved) => self.clip = self.keep(cv, moved)?,
                    None => cv.ignore_clip(),
                }
                Some(())
            }
            _ => None,
        }
    }

    /// Without the `A` flag a transform is applied before the world transform (prepended).
    fn apply(&mut self, m: Xform, flags: u16) -> Option<()> {
        self.world = if flags & 0x2000 != 0 { mul(self.world, m) } else { mul(m, self.world) };
        Some(())
    }

    /// Saves the state. The saved clip shares the current one's polygon and paths. Past [`MAX_STACK`]
    /// levels the parse stops, since later restores could no longer match the file.
    fn push(&mut self, cv: &mut Canvas, id: u32) {
        if self.stack.len() < MAX_STACK {
            let held = self.clip_bytes();
            self.stack.push(Saved { id, world: self.world, page: self.page, clip: self.clip.clone(), held });
        } else {
            cv.stop();
        }
    }

    fn pop(&mut self, id: u32) {
        if let Some(i) = self.stack.iter().rposition(|s| s.id == id) {
            let s = self.stack.swap_remove(i);
            (self.world, self.page, self.clip) = (s.world, s.page, s.clip);
            self.stack.truncate(i);
        }
    }

    /// Combines a new clip area (world units) with the current clip under the record's combine mode.
    /// `inexact` says the new area already differs from what the file asks (see [`region_node`]).
    /// The change is counted in the canvas's `ignored_clips` when the clip it leaves can differ from
    /// what the file asks. An unknown mode leaves the clip as it was.
    fn combine(&mut self, cv: &mut Canvas, flags: u16, new: &Area, inexact: bool) -> Option<()> {
        let mode = Mode::read(u32::from((flags >> 8) & 0xF))?;
        let mapped = if self.clip.read() { new.map(mul(self.xf(), cv.device_affine())) } else { None };
        let Some(new) = mapped else {
            cv.ignore_clip();
            return Some(());
        };
        let (clip, ignored) = Area::combine((self.clip.clone(), false), (new, inexact), mode);
        if ignored {
            cv.ignore_clip();
        }
        self.clip = self.keep(cv, clip)?;
        Some(())
    }

    /// Stores an object, or keeps a piece of one until the others follow. None when a list in it is
    /// cut to a limit, when its pieces hold less than the size they state, and when it takes the place
    /// of an object that still waits for pieces. An object that does not parse leaves its slot empty,
    /// so the record that uses it is the one that is not read.
    fn object(&mut self, flags: u16, r: Bytes, canvas_used: usize) -> Option<()> {
        let id = usize::from(flags & 0xFF);
        let kind = (flags >> 8) & 0x7F;
        let mut cut = false;
        if flags & 0x8000 != 0 {
            // A continued object: the total size, then this record's share of the bytes.
            let total = capped(r.u32(0)? as usize, MAX_OBJECT_BYTES, &mut cut);
            let chunk = r.tail(4)?.0;
            let mut p = match self.partial.take() {
                Some(p) if p.id == id && p.kind == kind && p.total == total => p,
                other => {
                    cut |= other.is_some();
                    Partial { id, kind, total, data: Vec::new() }
                }
            };
            let room = p.total.saturating_sub(p.data.len());
            p.data.extend_from_slice(&chunk[..chunk.len().min(room)]);
            if p.data.len() >= p.total {
                let obj = parse_object(p.kind, Bytes(&p.data), self.depth, &mut cut);
                self.store(p.id, obj, canvas_used);
            } else {
                self.partial = Some(p);
            }
            return (!cut).then_some(());
        }
        let obj = match self.partial.take() {
            // The last piece of a continued object comes without the continue flag.
            Some(mut p) if p.id == id && p.kind == kind => {
                let room = p.total.saturating_sub(p.data.len());
                p.data.extend_from_slice(&r.0[..r.0.len().min(room)]);
                cut = p.data.len() < p.total;
                parse_object(kind, Bytes(&p.data), self.depth, &mut cut)
            }
            other => {
                cut = other.is_some();
                parse_object(kind, r, self.depth, &mut cut)
            }
        };
        self.store(id, obj, canvas_used);
        (!cut).then_some(())
    }

    /// `canvas_used` is what the canvas and the clips already retain: objects and items share one budget.
    fn store(&mut self, id: usize, obj: Option<Obj>, canvas_used: usize) {
        let Some(slot) = self.objects.get_mut(id) else { return };
        if let Some(old) = slot.take() {
            self.object_bytes = self.object_bytes.saturating_sub(Self::obj_cost(&old));
        }
        if let Some(r) = self.reported.get_mut(id) {
            *r = false;
        }
        if let Some(new_obj) = obj {
            let cost = Self::obj_cost(&new_obj);
            if matches!(new_obj, Obj::LostBrush) {
                self.lost_brushes = self.lost_brushes.saturating_add(1);
            } else if self.object_bytes.saturating_add(cost).saturating_add(canvas_used) <= limits::count(crate::MAX_BYTES) {
                self.object_bytes += cost;
                *slot = Some(new_obj);
            } else if let Obj::Image(img) = &new_obj {
                // A metafile image refused here has its own counts dropped with it.
                let size = match img.as_ref() {
                    ImageData::Bitmap(b) => Some((b.w, b.h)),
                    ImageData::Meta(_) => None,
                };
                *slot = Some(Obj::LostImage(size));
            } else if let Obj::Brush(Fill::Texture { .. }) = new_obj {
                self.lost_brushes = self.lost_brushes.saturating_add(1);
            }
        }
    }

    fn obj_cost(obj: &Obj) -> usize {
        match obj {
            Obj::Image(img) => match img.as_ref() {
                ImageData::Bitmap(rgba) => rgba.px.len(),
                ImageData::Meta(played) => picture_cost(&played.picture.items),
            },
            Obj::Brush(Fill::Texture { img, .. }) => img.px.len(),
            Obj::Path(ops) => ops.len().saturating_mul(std::mem::size_of::<Op>()),
            Obj::Region(area, _) => area.bytes(),
            _ => 0,
        }
    }

    fn path(&self, id: usize) -> Option<&[Op]> {
        match self.objects.get(id)? {
            Some(Obj::Path(ops)) => Some(ops),
            _ => None,
        }
    }

    fn pen(&self, id: usize) -> Option<([u8; 4], f64)> {
        match self.objects.get(id)? {
            Some(Obj::Pen { color, width }) => Some((*color, *width)),
            _ => None,
        }
    }

    /// The image object `id` for the draw record `r`. A lost one gives None and is counted as a
    /// dropped image, unless the record's source rectangle selects none of its pixels. A metafile
    /// image adds what it left out to the canvas's counts the first time it is drawn. A slot without
    /// an image also gives None, and sets [`Canvas::unread`].
    fn image(&mut self, cv: &mut Canvas, id: usize, r: Bytes) -> Option<Arc<ImageData>> {
        match self.objects.get(id).and_then(Option::as_ref) {
            Some(Obj::Image(img)) => {
                if let (ImageData::Meta(played), Some(reported)) = (img.as_ref(), self.reported.get_mut(id))
                    && !*reported
                {
                    cv.add_losses(&played.picture);
                    cv.unread |= played.unread;
                    *reported = true;
                }
                Some(img.clone())
            }
            Some(Obj::LostImage(size)) => {
                let misses = size.zip(source_px(r)).is_some_and(|((w, h), src)| crate::dib::src_misses(w, h, src));
                if !misses {
                    cv.drop_image();
                }
                None
            }
            _ => {
                cv.unread = true;
                None
            }
        }
    }

    /// The brush of a fill record: an ARGB value with the `S` flag, else a brush object.
    fn brush_of(&self, flags: u16, v: u32) -> Option<Fill> {
        if flags & 0x8000 != 0 {
            return Some(Fill::Solid(argb(v)));
        }
        match self.objects.get(v as usize)? {
            Some(Obj::Brush(f)) => Some(f.clone()),
            _ => None,
        }
    }

    /// DrawImage and DrawImagePoints: the source rectangle (pixels) cut from the image, drawn
    /// into world rectangle `dst` = `[x, y, w, h]`.
    fn draw_image(&self, cv: &mut Canvas, img: &ImageData, r: Bytes, dst: [f64; 4]) -> Option<()> {
        // One image can be drawn any number of times, and a draw outside the clip keeps no bytes.
        if cv.hidden() {
            return Some(());
        }
        let img = match img {
            ImageData::Bitmap(b) => b,
            ImageData::Meta(Played { picture: pic, .. }) => {
                // A nested picture without a size draws nothing; [`Self::image`] still reports what
                // it left out.
                if pic.width > 0.0 && pic.height > 0.0 {
                    self.painter().picture(cv, dst, pic);
                }
                return Some(());
            }
        };
        let src = source_px(r)?;
        if !cv.work(crate::dib::src_pixels(img.w, img.h, src).saturating_mul(4) / BYTES_PER_STEP) {
            cv.drop_image();
            return Some(());
        }
        // A source rectangle beside the image selects nothing to draw.
        if let Some((part, dst)) = crate::dib::clip_blit(img, src, dst) {
            self.painter().image(cv, dst, part);
        }
        Some(())
    }

    fn font(&self, id: usize) -> Option<FontObj> {
        match self.objects.get(id)? {
            Some(Obj::Font(f)) => Some(f.clone()),
            _ => None,
        }
    }

    /// The font as a LOGFONT whose height is in world units.
    fn log_font(&self, f: &FontObj) -> LogFont {
        let em = if f.unit == 0 { f.em } else { f.em * unit_px(f.unit, self.dpi) / self.page };
        let font = Font {
            family: f.family.clone(),
            height: -(em.clamp(0.0, 1.0e6) as f32),
            weight: if f.style & 1 != 0 { 700 } else { 400 },
            italic: f.style & 2 != 0,
            underline: f.style & 4 != 0,
            strike: f.style & 8 != 0,
            ..Font::default()
        };
        LogFont { font, escapement: 0.0 }
    }

    /// DrawString: lines of text laid out in a rectangle by the string format's alignments.
    fn draw_string(&self, cv: &mut Canvas, flags: u16, r: Bytes) -> Option<()> {
        let font = self.font(usize::from(flags & 0xFF))?;
        let color = self.brush_of(flags, r.u32(0)?)?.color();
        let fmt = match self.objects.get(r.u32(4)? as usize) {
            Some(Some(Obj::Format(f))) => *f,
            _ => Format::default(),
        };
        let len = cv.chars_read(r.u32(8)? as usize, MAX_CHARS);
        let [x, y, w, h] = floats::<4>(r, 12)?;
        let units: Vec<u16> = (0..len).map(|i| r.u16(28 + i * 2)).collect::<Option<_>>()?;
        let lf = self.log_font(&font);
        let em = f64::from(-lf.font.height);
        let wrap = w > 0.0 && fmt.flags & 0x1000 == 0;
        let lines: Vec<Vec<u16>> = units
            .split(|u| *u == 0x0A)
            .flat_map(|l| {
                let l: Vec<u16> = l.iter().copied().filter(|u| *u != 0x0D).collect();
                if wrap { wrap_line(&l, w, em) } else { vec![l] }
            })
            .collect();
        let line_h = em * 1.2;
        let (ax, ta_h) = match fmt.align {
            1 => (x + w / 2.0, TA_CENTER),
            2 => (x + w, TA_RIGHT),
            _ => (x, 0),
        };
        let block = line_h * lines.len() as f64;
        let top = match fmt.line_align {
            1 => y + (h - block) / 2.0,
            2 => y + h - block,
            _ => y,
        };
        let clip = (w > 0.0 && h > 0.0 && fmt.flags & 0x4000 == 0).then_some([x, y, x + w, y + h]);
        let p = self.painter();
        for (i, line) in lines.iter().enumerate() {
            if cv.full() {
                break;
            }
            if line.is_empty() {
                continue;
            }
            let (text, dx) = crate::text::decode_utf16(line, &[]);
            let at = (ax, top + line_h * i as f64);
            let (at, ta) = if fmt.line_align == 2 && lines.len() == 1 { ((ax, y + h), ta_h | TA_BOTTOM) } else { (at, ta_h) };
            p.text(cv, at, text, dx, TextStyle { color, font: lf.clone(), align: ta, clip }, IDENTITY);
        }
        Some(())
    }

    /// DrawDriverString with character codes (CmapLookup): positioned glyphs on a baseline.
    fn draw_driver_string(&self, cv: &mut Canvas, flags: u16, r: Bytes) -> Option<()> {
        let font = self.font(usize::from(flags & 0xFF))?;
        let color = self.brush_of(flags, r.u32(0)?)?.color();
        let opts = r.u32(4)?;
        let n = cv.chars_read(r.u32(12)? as usize, MAX_CHARS);
        if n == 0 {
            return Some(());
        }
        let mut units: Vec<u16> = (0..n).map(|i| r.u16(16 + i * 2)).collect::<Option<_>>()?;
        if opts & 1 == 0 {
            // Glyph indices into the font. The crate knows no fonts, but the classic Windows core
            // fonts keep the standard Macintosh glyph order for ASCII, so those map back.
            units = glyphs_to_chars(&font.family, &units)?;
        }
        let pos = points(r, 16 + n * 2, n, false, &mut cv.unread)?;
        let m = if r.u32(8)? != 0 { matrix(r, 16 + n * 10)? } else { IDENTITY };
        let lf = self.log_font(&font);
        let first = *pos.first()?;
        let dx: Vec<f32> = if opts & 4 != 0 {
            Vec::new()
        } else {
            let mut d: Vec<f32> = pos.windows(2).map(|w| (w[1].0 - w[0].0) as f32).collect();
            d.push(d.last().copied().unwrap_or(-lf.font.height * 0.5));
            d
        };
        let (text, dx) = crate::text::decode_utf16(&units, &dx);
        self.painter().text(cv, first, text, dx, TextStyle { color, font: lf, align: TA_BASELINE, clip: None }, m);
        Some(())
    }
}

/// Records that draw nothing and change nothing the picture keeps: the end of the file, comments,
/// `SetRenderingOrigin` and the rendering hints, effects, and the terminal-server records.
const IGNORED: &[u16] = &[0x4002, 0x4003, 0x401D, 0x401E, 0x401F, 0x4020, 0x4021, 0x4022, 0x4023, 0x4024, 0x4038, 0x4039, 0x403A];

/// The record at the start of `tail`: its type, its flags, its size, which can run past `tail`, and
/// its data. None when the data runs past `tail` or past the size.
fn record_at(tail: Bytes<'_>) -> Option<(u16, u16, usize, Bytes<'_>)> {
    let (typ, flags, size, held) = (tail.u16(0)?, tail.u16(2)?, tail.u32(4)? as usize, tail.u32(8)? as usize);
    if held > size.checked_sub(12)? {
        return None;
    }
    Some((typ, flags, size, Bytes(tail.slice(12, held)?)))
}

/// Page unit to device pixels: world, display and pixel are 1; point, inch, document, mm.
fn unit_px(unit: u32, dpi: f64) -> f64 {
    match unit {
        3 => dpi / 72.0,
        4 => dpi,
        5 => dpi / 300.0,
        6 => dpi / 25.4,
        _ => 1.0,
    }
}

struct TextStyle {
    color: [u8; 4],
    font: LogFont,
    align: u32,
    /// World clip rectangle `[l, t, r, b]`.
    clip: Option<[f64; 4]>,
}

/// Draws through the canvas with EMF+'s transform, clip and its own pen or brush, then puts the
/// canvas's GDI state back.
struct Painter {
    xf: Xform,
    clip: Area,
}

impl Painter {
    /// Copies no corner of the clip: the canvas is charged for the corners as it holds items against
    /// them.
    fn begin(&self, cv: &mut Canvas, pre: Xform) {
        #[cfg(test)]
        counted::add(&counted::DRAWS);
        let world = cv.world();
        cv.save_dc();
        // EMF+ drawing has no mix mode: that of the plain records does not change it.
        cv.set_rop2(R2_COPYPEN);
        cv.modify_world(mul(mul(pre, self.xf), world), 4);
        cv.set_clip(self.clip.poly.clone());
        cv.set_plus_paths(self.clip.paths.clone());
    }

    fn end(&self, cv: &mut Canvas) {
        cv.restore_dc(-1);
        cv.set_clip(None);
        cv.set_plus_paths(Vec::new());
    }

    fn no_pen(cv: &mut Canvas) {
        cv.set_pen(Pen::new(PS_NULL, 0.0, [0, 0, 0, 0]));
    }

    fn fill(&self, cv: &mut Canvas, ops: &[Op], fill: &Fill) {
        self.begin(cv, IDENTITY);
        Self::no_pen(cv);
        match fill {
            Fill::Solid(c) => {
                cv.set_brush(Brush::new(BS_SOLID, *c));
                cv.shape(ops.to_vec(), true, false);
            }
            Fill::Hatch { style, fg, bg } => match emfplus_hatch_tile(*style, *fg, Some(*bg)) {
                Some(px) => cv.tile_shape(ops, RawTile::new(8, 8, px, cv.pattern_px)),
                // The documentation gives the remaining hatch styles no spacing or shape that a tile
                // could be made from: they fill with the blend of their two colours.
                None => {
                    cv.set_brush(Brush::new(BS_SOLID, lerp(*fg, *bg, 0.5)));
                    cv.shape(ops.to_vec(), true, false);
                }
            },
            _ => {
                // Device point to brush space: invert brush space → world → device.
                if let Some(inv) = invert(mul(fill.xf(), cv.device_affine())) {
                    cv.shade_shape(ops, &|p| fill.sample(apply(inv, p)));
                }
            }
        }
        self.end(cv);
    }

    fn stroke(&self, cv: &mut Canvas, ops: &[Op], (color, width): ([u8; 4], f64)) {
        self.begin(cv, IDENTITY);
        cv.set_pen(Pen::new(0, width, color));
        cv.set_brush(Brush::new(BS_NULL, [0, 0, 0, 0]));
        cv.shape(ops.to_vec(), false, true);
        self.end(cv);
    }

    fn image(&self, cv: &mut Canvas, dst: [f64; 4], img: Rgba) {
        self.begin(cv, IDENTITY);
        if cv.full() {
            // The canvas has no level left to save its state on.
            cv.drop_image();
        } else {
            cv.bitmap(dst, img);
        }
        self.end(cv);
    }

    /// A nested metafile's picture stretched into world rectangle `dst` = `[x, y, w, h]`.
    /// A file can draw one picture any number of times with a few bytes each, so what a draw copies
    /// is taken from the work budget before it is copied, kept or not.
    fn picture(&self, cv: &mut Canvas, [x, y, w, h]: [f64; 4], pic: &Picture) {
        self.begin(cv, IDENTITY);
        let (sx, sy) = (w / f64::from(pic.width), h / f64::from(pic.height));
        let m = mul([sx, 0.0, 0.0, sy, x, y], cv.device_affine());
        let scale = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
        let pt = |a: f32, b: f32| apply(m, (f64::from(a), f64::from(b)));
        let ops = |segs: &[Seg]| -> Vec<Op> {
            segs.iter()
                .map(|s| match *s {
                    Seg::Move(a, b) => Op::M(pt(a, b)),
                    Seg::Line(a, b) => Op::L(pt(a, b)),
                    Seg::Cubic(a, b, c, d, e, f) => Op::C(pt(a, b), pt(c, d), pt(e, f)),
                    Seg::Close => Op::Z,
                })
                .collect()
        };
        // The nested picture's clips, in device units: each item shows inside its own clips as well
        // as the canvas's. Items under the same clip share it.
        let mut held: HashMap<*const ClipPath, Arc<RawClipPath>> = HashMap::new();
        let mut last_region: Option<(&[[f32; 4]], Arc<RawClipPath>)> = None;
        // Its tiles as well, one for each brush.
        let mut tiles: HashMap<*const Tile, Arc<RawTile>> = HashMap::new();
        for item in &pic.items {
            let (region, clips) = item.clip();
            let own = 1 + clips.len() + region.map_or(0, <[_]>::len);
            if cv.full() || !cv.work(copy_steps(item).saturating_add(own)) {
                break;
            }
            let mut paths = Vec::with_capacity(clips.len() + 1);
            if let Some(rects) = region {
                let shared = last_region.as_ref().filter(|(r, _)| *r == rects).map(|(_, p)| p.clone());
                let path = shared.or_else(|| {
                    // Five operations a rectangle.
                    if !cv.work(rects.len().saturating_mul(5 * STEPS_PER_POINT)) {
                        return None;
                    }
                    let mut path = RawClipPath::rects(&rects.iter().map(|r| r.map(f64::from)).collect::<Vec<_>>());
                    for op in &mut path.ops {
                        *op = match *op {
                            Op::M(p) => Op::M(apply(m, p)),
                            Op::L(p) => Op::L(apply(m, p)),
                            Op::C(a, b, c) => Op::C(apply(m, a), apply(m, b), apply(m, c)),
                            Op::Z => Op::Z,
                        };
                    }
                    cv.keep_clip(Arc::new(path))
                });
                let Some(path) = path else { break };
                last_region = Some((rects, path.clone()));
                paths.push(path);
            }
            for c in clips {
                let path = match held.get(&Arc::as_ptr(c)) {
                    Some(p) => p.clone(),
                    None => {
                        if !cv.work(c.segs.len().saturating_mul(STEPS_PER_POINT)) {
                            break;
                        }
                        let shape = RawClipPath::new(ops(&c.segs), c.even_odd);
                        let Some(p) = cv.keep_clip(Arc::new(shape)) else { break };
                        held.insert(Arc::as_ptr(c), p.clone());
                        p
                    }
                };
                paths.push(path);
            }
            if cv.full() {
                break;
            }
            let region = RawClip { rects: None, paths };
            let raw = match item {
                Item::Path { segs, fill, stroke, line, even_odd, .. } => Raw::Path {
                    ops: ops(segs),
                    fill: *fill,
                    stroke: stroke.map(|(c, w)| (c, f64::from(w) * scale)),
                    line: LineStyle { dash: line.dash.iter().map(|d| (f64::from(*d) * scale) as f32).collect(), ..line.clone() },
                    even_odd: *even_odd,
                    region,
                },
                Item::Pattern { segs, even_odd, tile, .. } => {
                    // Brush tiles stay upright on the device; gradients and textures turn with the
                    // picture. A turned one, whose cells are square, gets at most about four times the
                    // cells that its own tile would have with square cells of its shorter cell side,
                    // so many thin shapes stay within the byte limit.
                    let turned = m[1] != 0.0 || m[2] != 0.0;
                    if turned && let Some(shade) = nested_shade(tile, m) {
                        let [across, down] = tile.cell.map(f64::from);
                        let most = tile.rgba.len() as f64 * (across.max(down) / across.min(down));
                        cv.shade_device(ops(segs), *even_odd, region, most as usize, &shade);
                        continue;
                    }
                    let shared = tiles.get(&Arc::as_ptr(tile)).cloned();
                    let tile = match shared {
                        Some(t) => t,
                        None => {
                            if !cv.work(tile.rgba.len() / BYTES_PER_STEP) || !cv.charge(tile.rgba.len()) {
                                break;
                            }
                            let t = Arc::new(nested_tile(tile, m));
                            tiles.insert(Arc::as_ptr(tile), t.clone());
                            t
                        }
                    };
                    Raw::Pattern { ops: ops(segs), even_odd: *even_odd, tile, region }
                }
                Item::Bitmap { transform, width, height, rgba, .. } => {
                    // Composing first can round away a small outer shift at the child's origin
                    // and move a corner across the clip edge.
                    let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|p| apply(m, apply(*transform, p)));
                    let [first, _, _, last] = corners;
                    let Some(bounds @ [left, top, right, bottom]) = pts_bbox(&corners) else { continue };
                    let rect = [left, top, right - left, bottom - top];
                    let mut img = Rgba { w: *width as usize, h: *height as usize, px: rgba.clone() };
                    let turned = mul(*transform, m);
                    let xf = if turned[1] == 0.0 && turned[2] == 0.0 {
                        crate::dib::flip(&mut img, first.0 > last.0, first.1 > last.1);
                        [rect[2], 0.0, 0.0, rect[3], rect[0], rect[1]]
                    } else {
                        turned
                    };
                    Raw::Bitmap { rect, xf, mapped_bounds: Some(bounds), img, region }
                }
                Item::Text(t) => {
                    let mut t = t.clone();
                    t.transform = mul(t.transform, m);
                    if let Some([x0, y0, x1, y1]) = t.clip {
                        let (p, q) = (pt(x0, y0), pt(x1, y1));
                        t.clip = Some([p.0.min(q.0) as f32, p.1.min(q.1) as f32, p.0.max(q.0) as f32, p.1.max(q.1) as f32]);
                    }
                    Raw::Text { text: t, region }
                }
            };
            cv.push_device(raw);
        }
        self.end(cv);
    }

    fn text(&self, cv: &mut Canvas, at: P, text: String, dx: Vec<f32>, style: TextStyle, pre: Xform) {
        self.begin(cv, pre);
        cv.set_text_style(style.color, style.font, style.align);
        let (opts, rect) = match style.clip {
            Some(c) => (ETO_CLIPPED, Some(c)),
            None => (0, None),
        };
        cv.text(at, text, dx, opts, rect);
        self.end(cv);
    }
}

/// Pixel bytes copied for one step of work: a block is copied far faster than pixels are worked out.
const BYTES_PER_STEP: usize = 64;

/// Whether to draw a stored path: something of it can be kept, and the work budget has the steps for
/// it. The record that draws it is a few bytes, however long the path is.
fn pays_for(cv: &mut Canvas, ops: &[Op]) -> bool {
    !cv.hidden() && cv.work(ops.len().saturating_mul(STEPS_PER_POINT))
}

/// Steps of work to copy what an item of a nested picture draws: its pixels, or its points. Its clips
/// and its tile are counted where they are copied, once for the items that share them.
fn copy_steps(item: &Item) -> usize {
    let points = match item {
        Item::Path { segs, line, .. } => segs.len().saturating_add(line.dash.len()),
        Item::Pattern { segs, .. } => segs.len(),
        Item::Bitmap { rgba, .. } => return rgba.len() / BYTES_PER_STEP,
        Item::Text(t) => t.text.len().saturating_add(t.dx.len()),
    };
    points.saturating_mul(STEPS_PER_POINT)
}

/// The color at a device position of a nested picture's gradient or texture `tile`, where `m` places
/// the picture on the device. None for a brush tile.
pub(crate) fn nested_shade(tile: &Tile, m: Xform) -> Option<impl Fn(P) -> [u8; 4] + '_> {
    let inv = invert(m).filter(|_| tile.sampled)?;
    // The box of a turned shape reaches past the shape, where the colors at the tile's edges go on.
    let index = |v: f64, axis: usize, n: u32| {
        let i = (v - f64::from(tile.origin[axis])) / f64::from(tile.cell[axis]);
        (i as usize).min((n as usize).saturating_sub(1))
    };
    Some(move |at: P| {
        let (x, y) = apply(inv, at);
        let i = (index(y, 1, tile.height) * tile.width as usize + index(x, 0, tile.width)) * 4;
        tile.rgba.get(i..i + 4).and_then(|c| c.try_into().ok()).unwrap_or([0; 4])
    })
}

/// A nested picture's tile as `m` places the picture on the device: stretched and mirrored with it.
/// A tile stays upright, so in a turned picture only its size and corner follow.
pub(crate) fn nested_tile(tile: &Tile, m: Xform) -> RawTile {
    let mut img = Rgba { w: tile.width as usize, h: tile.height as usize, px: tile.rgba.clone() };
    let mut origin = apply(m, (f64::from(tile.origin[0]), f64::from(tile.origin[1])));
    let (kx, ky) = if m[1] == 0.0 && m[2] == 0.0 {
        (m[0], m[3])
    } else {
        let k = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
        (k, k)
    };
    let cell = [f64::from(tile.cell[0]) * kx.abs(), f64::from(tile.cell[1]) * ky.abs()];
    crate::dib::flip(&mut img, kx < 0.0, ky < 0.0);
    if kx < 0.0 {
        origin.0 -= cell[0] * img.w as f64;
    }
    if ky < 0.0 {
        origin.1 -= cell[1] * img.h as f64;
    }
    RawTile { w: img.w, h: img.h, px: img.px, cell, origin, sampled: tile.sampled }
}

fn apply(m: Xform, p: P) -> P {
    (p.0 * m[0] + p.1 * m[2] + m[4], p.0 * m[1] + p.1 * m[3] + m[5])
}

fn invert(m: Xform) -> Option<Xform> {
    let det = m[0] * m[3] - m[1] * m[2];
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(m[4] * a + m[5] * c), -(m[4] * b + m[5] * d)])
}

/// ARGB (0xAARRGGBB) to RGBA.
fn argb(v: u32) -> [u8; 4] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8, (v >> 24) as u8]
}

fn floats<const N: usize>(r: Bytes, off: usize) -> Option<[f64; N]> {
    let mut v = [0.0; N];
    for (i, x) in v.iter_mut().enumerate() {
        *x = f64::from(r.f32(off + i * 4)?);
    }
    v.iter().all(|x| x.is_finite()).then_some(v)
}

fn matrix(r: Bytes, off: usize) -> Option<Xform> {
    floats::<6>(r, off)
}

/// The object of type `kind`. A list in it that is longer than its limit sets `cut`, and so does a
/// string format that ends before its fields do, since a string without one is drawn all the same.
fn parse_object(kind: u16, r: Bytes, depth: u8, cut: &mut bool) -> Option<Obj> {
    match kind {
        1 => brush(r, cut).map(Obj::Brush).or_else(|| lost_texture(r).then_some(Obj::LostBrush)),
        2 => pen(r, cut),
        3 => path(r, cut).map(Obj::Path),
        4 => region(r, cut),
        5 => Some(image(r, depth).map_or_else(|| Obj::LostImage(bitmap_size(r)), |i| Obj::Image(Arc::new(i)))),
        6 => font(r, cut),
        7 => {
            let format = string_format(r);
            *cut |= format.is_none();
            format.map(Obj::Format)
        }
        _ => None,
    }
}

/// A string format object: version, flags, language, then the two alignments.
fn string_format(r: Bytes) -> Option<Format> {
    Some(Format { flags: r.u32(4)?, align: r.u32(12)?, line_align: r.u32(16)? })
}

/// A brush object: version, type, then the type's data.
fn brush(r: Bytes, cut: &mut bool) -> Option<Fill> {
    let d = r.tail(8)?;
    match r.u32(4)? {
        0 => Some(Fill::Solid(argb(d.u32(0)?))),
        1 => Some(Fill::Hatch { style: d.u32(0)?, fg: argb(d.u32(4)?), bg: argb(d.u32(8)?) }),
        2 => {
            let bflags = d.u32(0)?;
            let wrap = d.u32(4)?;
            let (xf, off) = if bflags & 0x2 != 0 { (matrix(d, 8)?, 32) } else { (IDENTITY, 8) };
            let ImageData::Bitmap(img) = image(d.tail(off)?, crate::MAX_NESTED_DEPTH)? else { return None };
            Some(Fill::Texture { img: Arc::new(img), wrap, xf })
        }
        3 => path_gradient(d, cut),
        4 => linear_gradient(d, cut),
        _ => None,
    }
}

/// The positions of the gradient stops counted at `off`, at most [`MAX_STOPS`], and the data after
/// all of them, which has one value for each.
fn stop_positions<'a>(d: Bytes<'a>, off: usize, cut: &mut bool) -> Option<(Vec<f64>, Bytes<'a>)> {
    let count = d.u32(off)? as usize;
    let list = d.tail(off + 4)?;
    let pos = (0..capped(count, MAX_STOPS, cut)).map(|i| list.f32(i * 4).map(f64::from)).collect::<Option<_>>()?;
    Some((pos, list.tail(count.checked_mul(4)?)?))
}

fn linear_gradient(d: Bytes, cut: &mut bool) -> Option<Fill> {
    let bflags = d.u32(0)?;
    let wrap = d.u32(4)?;
    let rect = floats::<4>(d, 8)?;
    let (c0, c1) = (argb(d.u32(24)?), argb(d.u32(28)?));
    let mut off = 40;
    let mut xf = IDENTITY;
    if bflags & 0x2 != 0 {
        xf = matrix(d, off)?;
        off += 24;
    }
    let mut stops = vec![(0.0, c0), (1.0, c1)];
    if bflags & 0x4 != 0 {
        // Preset colours: positions, then one colour each.
        let (pos, list) = stop_positions(d, off, cut)?;
        let cols: Vec<[u8; 4]> = (0..pos.len()).map(|i| list.u32(i * 4).map(argb)).collect::<Option<_>>()?;
        stops = pos.into_iter().zip(cols).collect();
    } else if bflags & 0x8 != 0 {
        // Blend factors: positions, then how far from the start colour to the end colour.
        let (pos, list) = stop_positions(d, off, cut)?;
        let fac: Vec<f64> = (0..pos.len()).map(|i| list.f32(i * 4).map(f64::from)).collect::<Option<_>>()?;
        stops = pos.into_iter().zip(fac).map(|(p, k)| (p, lerp(c0, c1, k.clamp(0.0, 1.0)))).collect();
    }
    stops.retain(|s| s.0.is_finite());
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    (!stops.is_empty()).then(|| Fill::Linear { rect, stops: stops.into(), wrap, xf })
}

/// A path gradient: from the centre colour to the (first) surrounding colour at the boundary,
/// taken as the ellipse in the boundary's bounding rectangle.
fn path_gradient(d: Bytes, cut: &mut bool) -> Option<Fill> {
    let bflags = d.u32(0)?;
    let center_c = argb(d.u32(8)?);
    let [cx, cy] = floats::<2>(d, 12)?;
    let nc = d.u32(20)? as usize;
    let surround = if nc > 0 { argb(d.u32(24)?) } else { center_c };
    let mut off = nc.checked_mul(4)?.checked_add(24)?;
    let bbox = if bflags & 0x1 != 0 {
        let size = d.u32(off)? as usize;
        let b = ops_bbox(&path(d.tail(off + 4)?, cut)?)?;
        off = size.checked_add(off + 4)?;
        b
    } else {
        let n = d.u32(off)? as usize;
        let pts = points(d, off + 4, n, false, cut)?;
        off = n.checked_mul(8)?.checked_add(off + 4)?;
        ops_bbox(&poly_ops(&pts, true))?
    };
    let xf = if bflags & 0x2 != 0 { matrix(d, off)? } else { IDENTITY };
    let radius = ((bbox[2] - bbox[0]) / 2.0, (bbox[3] - bbox[1]) / 2.0);
    Some(Fill::Radial { center: (cx, cy), radius, stops: [(0.0, center_c), (1.0, surround)].into(), xf })
}

/// A pen object: version, type, then pen data (flags, unit, width, optional fields), then a brush.
fn pen(r: Bytes, cut: &mut bool) -> Option<Obj> {
    let pflags = r.u32(8)?;
    let width = f64::from(r.f32(16)?);
    let mut off = 20usize;
    for (bit, len) in [(0x1, 24), (0x2, 4), (0x4, 4), (0x8, 4), (0x10, 4), (0x20, 4), (0x40, 4), (0x80, 4)] {
        if pflags & bit != 0 {
            off += len;
        }
    }
    for bit in [0x100, 0x200, 0x400] {
        if pflags & bit != 0 {
            let list = if bit == 0x200 { 0 } else { (r.u32(off)? as usize).checked_mul(4)? };
            off = off.checked_add(4)?.checked_add(list)?;
        }
    }
    for bit in [0x800, 0x1000] {
        if pflags & bit != 0 {
            off = (r.u32(off)? as usize).checked_add(off + 4)?;
        }
    }
    let data = r.tail(off)?;
    // A pen whose texture brush was not read is counted like a lost brush object.
    let Some(fill) = brush(data, cut) else {
        return lost_texture(data).then_some(Obj::LostBrush);
    };
    let color = fill.color();
    Some(Obj::Pen { color, width: if width.is_finite() { width.clamp(0.0, 1.0e5) } else { 0.0 } })
}

/// A path object: points, then one type byte per point (start, line, Bézier; 0x80 closes).
fn path(r: Bytes, cut: &mut bool) -> Option<Vec<Op>> {
    let count = r.u32(4)? as usize;
    let n = capped(count, MAX_POINTS, cut);
    let pflags = r.u32(8)?;
    if pflags & 0x1800 != 0 {
        // Relative (0x0800) and run-length encoded (0x1000) points: not read yet.
        return None;
    }
    let compressed = pflags & 0x4000 != 0;
    let pts = points(r, 12, n, compressed, cut)?;
    // The types follow all the points the path counts, also those past the limit.
    let toff = count.checked_mul(if compressed { 4 } else { 8 })?.checked_add(12)?;
    let types = r.slice(toff, n)?;
    let mut ops = Vec::with_capacity(n + 4);
    let mut i = 0;
    while i < n {
        let (t, p) = (types[i], pts[i]);
        match t & 0x07 {
            0 => ops.push(Op::M(p)),
            3 if i + 2 < n => {
                ops.push(Op::C(p, pts[i + 1], pts[i + 2]));
                if types[i + 2] & 0x80 != 0 {
                    ops.push(Op::Z);
                }
                i += 3;
                continue;
            }
            _ => ops.push(Op::L(p)),
        }
        if t & 0x80 != 0 {
            ops.push(Op::Z);
        }
        i += 1;
    }
    Some(ops)
}

/// A region object as an area in world units.
fn region(r: Bytes, cut: &mut bool) -> Option<Obj> {
    let mut work = 0;
    region_node(r, 8, 0, &mut work, cut).map(|(a, _, inexact)| Obj::Region(a, inexact))
}

/// One region node at `off`: its area, its length in bytes, and whether the area differs from the
/// node's (a combination that could not be worked out, see [`Area::combine`]).
fn region_node(r: Bytes, off: usize, depth: usize, work: &mut usize, cut: &mut bool) -> Option<(Area, usize, bool)> {
    *work = work.checked_add(1)?;
    if depth > MAX_REGION_DEPTH || *work > MAX_REGION_WORK {
        return None;
    }
    match r.u32(off)? {
        0x1000_0000 => {
            let [x, y, w, h] = floats::<4>(r, off + 4)?;
            Some((Area::polygon(rect_poly([x.min(x + w), y.min(y + h), x.max(x + w), y.max(y + h)])), 20, false))
        }
        0x1000_0001 => {
            let size = r.u32(off + 4)? as usize;
            if size < 12 {
                return None;
            }
            let data = Bytes(r.slice(off + 8, size)?);
            let points = (data.u32(4)? as usize).min(MAX_POINTS);
            *work = work.checked_add(points)?;
            if *work > MAX_REGION_WORK {
                return None;
            }
            Some((Area::path(path(data, cut)?), 8usize.checked_add(size)?, false))
        }
        0x1000_0002 => Some((Area::nothing(), 4, false)),
        0x1000_0003 => Some((Area::everything(), 4, false)),
        node => {
            let mode = Mode::read(node)?;
            let (a, la, ia) = region_node(r, off + 4, depth + 1, work, cut)?;
            let (b, lb, ib) = region_node(r, off.checked_add(4 + la)?, depth + 1, work, cut)?;
            let (out, inexact) = Area::combine((a, ia), (b, ib), mode);
            Some((out, (4 + la).checked_add(lb)?, inexact))
        }
    }
}

/// An elliptical arc in `rect` from `start` sweeping `sweep` degrees (clockwise on screen), as
/// cubics; a pie adds the lines to and from the centre.
fn arc_ops([l, t, r, b]: [f64; 4], start: f64, sweep: f64, pie: bool) -> Vec<Op> {
    let (cx, cy, rx, ry) = ((l + r) / 2.0, (t + b) / 2.0, (r - l) / 2.0, (b - t) / 2.0);
    let sweep = sweep.clamp(-360.0, 360.0);
    // GDI+ angles are along rays from the centre; turn them into the ellipse's parameter.
    let param = |deg: f64| {
        let a = deg.to_radians();
        (rx * a.sin()).atan2(ry * a.cos())
    };
    let t0 = param(start);
    let mut dt = if sweep.abs() >= 360.0 { sweep.signum() * std::f64::consts::TAU } else { param(start + sweep) - t0 };
    if sweep.abs() < 360.0 {
        while sweep > 0.0 && dt < 0.0 {
            dt += std::f64::consts::TAU;
        }
        while sweep < 0.0 && dt > 0.0 {
            dt -= std::f64::consts::TAU;
        }
    }
    let at = |t: f64| (cx + rx * t.cos(), cy + ry * t.sin());
    let mut ops = Vec::with_capacity(8);
    if pie {
        ops.push(Op::M((cx, cy)));
        ops.push(Op::L(at(t0)));
    } else {
        ops.push(Op::M(at(t0)));
    }
    let n = ((dt.abs() / std::f64::consts::FRAC_PI_2).ceil() as usize).clamp(1, 4);
    let step = dt / n as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    for i in 0..n {
        let (a, e) = (t0 + step * i as f64, t0 + step * (i + 1) as f64);
        let (p0, p3) = (at(a), at(e));
        let c1 = (p0.0 - k * rx * a.sin(), p0.1 + k * ry * a.cos());
        let c2 = (p3.0 + k * rx * e.sin(), p3.1 - k * ry * e.cos());
        ops.push(Op::C(c1, c2, p3));
    }
    if pie {
        ops.push(Op::Z);
    }
    ops
}

/// A font object: em size, unit, style flags, then the family name in UTF-16.
fn font(r: Bytes, cut: &mut bool) -> Option<Obj> {
    let em = f64::from(r.f32(4)?);
    let n = capped(r.u32(20)? as usize, 64, cut);
    let units: Vec<u16> = (0..n).map(|i| r.u16(24 + i * 2)).collect::<Option<_>>()?;
    let family = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
    em.is_finite().then_some(Obj::Font(FontObj { em, unit: r.u32(8)?, style: r.u32(12)?, family }))
}

/// An image object: a bitmap of raw pixels or a compressed (PNG, JPEG, GIF…) file, or a nested
/// metafile.
fn image(r: Bytes, depth: u8) -> Option<ImageData> {
    match r.u32(4)? {
        1 => bitmap(r).map(ImageData::Bitmap),
        2 => metafile(r, depth).map(ImageData::Meta),
        _ => None,
    }
}

/// A metafile image: type, size, then a WMF (placeable or not) or EMF file, parsed as a picture. An
/// image that holds fewer bytes than that size is played from those, and is not read in full.
fn metafile(r: Bytes, depth: u8) -> Option<Played> {
    let size = r.u32(12)? as usize;
    let held = r.tail(16)?.0;
    if depth >= crate::MAX_NESTED_DEPTH {
        return None;
    }
    let mut played = crate::parse_nested(held.get(..size).unwrap_or(held), depth + 1).ok()?;
    played.unread |= size > held.len();
    Some(played)
}

/// The size in pixels of a bitmap image object, read from its header (a compressed one's from the
/// image file's header) even when its pixels are not, so a draw whose source rectangle selects none
/// of them, or of a bitmap without pixels, is not counted as lost.
fn bitmap_size(r: Bytes) -> Option<(usize, usize)> {
    if r.u32(4)? != 1 {
        return None;
    }
    if r.u32(24)? == 1 {
        crate::dib::compressed_size(r.tail(28)?.0)
    } else {
        Some((usize::try_from(r.i32(8)?).ok()?, usize::try_from(r.i32(12)?).ok()?))
    }
}

/// Whether a brush object that did not parse is a texture brush (type 2) with an image to draw: its
/// image is a metafile, is not readable, or is a bitmap whose header gives it pixels.
fn lost_texture(r: Bytes) -> bool {
    if r.u32(4) != Some(2) {
        return false;
    }
    let image = r.tail(8).and_then(|d| {
        let off = if d.u32(0)? & 0x2 != 0 { 32 } else { 8 };
        d.tail(off)
    });
    !image.and_then(bitmap_size).is_some_and(|(w, h)| w == 0 || h == 0)
}

/// The source rectangle of DrawImage or DrawImagePoints in pixels; all zeros (the whole image) when
/// it is given in another unit.
fn source_px(r: Bytes) -> Option<[i64; 4]> {
    let [sx, sy, sw, sh] = floats::<4>(r, 8)?;
    Some(if r.u32(4)? == 2 { [sx, sy, sw, sh].map(|v| v.round().clamp(-1.0e9, 1.0e9) as i64) } else { [0; 4] })
}

/// Bytes the items of a nested picture own: path segments, dashes, clip rectangles, pixels and
/// text, with each shared pattern tile and clip path counted once.
fn picture_cost(items: &[Item]) -> usize {
    let segs = |s: &Vec<Seg>| s.len().saturating_mul(std::mem::size_of::<Seg>());
    let region = |r: &Option<Vec<[f32; 4]>>| r.as_ref().map_or(0, |v| v.len().saturating_mul(16));
    let mut tiles = std::collections::HashSet::new();
    let mut clip_paths = std::collections::HashSet::new();
    let mut total = 0usize;
    for item in items {
        let (own, r, clips) = match item {
            Item::Path { segs: s, line, region: r, clips, .. } => (segs(s).saturating_add(line.dash.len().saturating_mul(4)), r, clips),
            Item::Bitmap { rgba, region: r, clips, .. } => (rgba.len(), r, clips),
            Item::Pattern { segs: s, tile, region: r, clips, .. } => {
                let tile_bytes = if tiles.insert(Arc::as_ptr(tile)) { tile.rgba.len() } else { 0 };
                (segs(s).saturating_add(tile_bytes), r, clips)
            }
            Item::Text(t) => {
                let own = t.text.len().saturating_add(t.dx.len().saturating_mul(std::mem::size_of::<f32>())).saturating_add(t.font.family.len());
                (own, &t.region, &t.clips)
            }
        };
        let clip_bytes = clips.iter().filter(|c| clip_paths.insert(Arc::as_ptr(c))).map(|c| segs(&c.segs)).fold(0usize, usize::saturating_add);
        total = total.saturating_add(128).saturating_add(own).saturating_add(region(r)).saturating_add(clip_bytes);
    }
    total
}

fn bitmap(r: Bytes) -> Option<Rgba> {
    let (w, h, stride) = (r.u32(8)? as i32, r.u32(12)? as i32, r.u32(16)? as i32);
    let format = r.u32(20)?;
    let data = r.tail(28)?;
    if r.u32(24)? == 1 {
        return crate::dib::decode_compressed(data.0);
    }
    let (w, h) = (usize::try_from(w).ok()?, usize::try_from(h).ok()?);
    if w == 0 || h == 0 || w.checked_mul(h)? > crate::MAX_PIXELS {
        return None;
    }
    let bpp = ((format >> 8) & 0xFF) as usize;
    let (pal, pixels) = if format & 0x0001_0000 != 0 {
        // Indexed formats carry a palette first: flags, count, ARGB entries.
        // No index reaches an entry past the 256th.
        let count = data.u32(4)? as usize;
        let pal: Vec<[u8; 4]> = (0..count.min(256)).map(|i| data.u32(8 + i * 4).map(argb)).collect::<Option<_>>()?;
        (pal, data.tail(count.checked_mul(4)?.checked_add(8)?)?)
    } else {
        (Vec::new(), data)
    };
    if !(matches!(bpp, 16 | 24 | 32) || matches!(bpp, 1 | 4 | 8) && !pal.is_empty()) {
        return None;
    }
    let row = (w.checked_mul(bpp)?).div_ceil(8);
    let stride_abs = (stride.unsigned_abs() as usize).max(row);
    pixels.slice((h - 1).checked_mul(stride_abs)?, row)?;
    if !limits::may_add(w * h * 4) {
        return None;
    }
    let mut px = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let line = pixels.slice(y.checked_mul(stride_abs)?, row)?;
        for x in 0..w {
            let c = match (format, bpp) {
                (_, 1 | 4 | 8) if !pal.is_empty() => {
                    let bit = x * bpp;
                    let byte = *line.get(bit / 8)?;
                    let i = (byte >> (8 - bpp - bit % 8)) & ((1u16 << bpp) - 1) as u8;
                    pal.get(usize::from(i)).copied().unwrap_or([0, 0, 0, 255])
                }
                (_, 24) => {
                    let p = line.get(x * 3..x * 3 + 3)?;
                    [p[2], p[1], p[0], 255]
                }
                (0x0002_2009, 32) => {
                    let p = line.get(x * 4..x * 4 + 4)?;
                    [p[2], p[1], p[0], 255]
                }
                (0x000E_200B, 32) => {
                    let p = line.get(x * 4..x * 4 + 4)?;
                    let a = u32::from(p[3]);
                    let un = |v: u8| (u32::from(v) * 255 + a / 2).checked_div(a).map_or(v, |c| c.min(255) as u8);
                    [un(p[2]), un(p[1]), un(p[0]), p[3]]
                }
                (_, 32) => {
                    let p = line.get(x * 4..x * 4 + 4)?;
                    [p[2], p[1], p[0], p[3]]
                }
                (0x0002_1006, 16) => {
                    let v = u16::from_le_bytes([*line.get(x * 2)?, *line.get(x * 2 + 1)?]);
                    let s = |v: u16, bits: u32| ((u32::from(v) * 255) / ((1 << bits) - 1)) as u8;
                    [s(v >> 11, 5), s((v >> 5) & 0x3F, 6), s(v & 0x1F, 5), 255]
                }
                (_, 16) => {
                    let v = u16::from_le_bytes([*line.get(x * 2)?, *line.get(x * 2 + 1)?]);
                    let s = |v: u16| ((u32::from(v & 0x1F) * 255) / 31) as u8;
                    [s(v >> 10), s(v >> 5), s(v), 255]
                }
                _ => return None,
            };
            px.extend_from_slice(&c);
        }
    }
    // A negative stride stores the rows bottom-up.
    let mut img = Rgba { w, h, px };
    if stride < 0 {
        crate::dib::flip(&mut img, false, true);
    }
    Some(img)
}

/// How much of `count` is read, at most `most`. A count that is cut sets `cut`.
fn capped(count: usize, most: usize, cut: &mut bool) -> usize {
    *cut |= count > most;
    count.min(most)
}

/// `n` points at `off`: 16-bit integers when compressed, else 32-bit floats. A list of more than
/// [`MAX_POINTS`] ends there and sets `cut`.
fn points(r: Bytes, off: usize, n: usize, compressed: bool, cut: &mut bool) -> Option<Vec<P>> {
    let n = capped(n, MAX_POINTS, cut);
    let mut v = Vec::with_capacity(n);
    for i in 0..n {
        v.push(if compressed {
            (f64::from(r.i16(off + i * 4)?), f64::from(r.i16(off + i * 4 + 2)?))
        } else {
            let (x, y) = (f64::from(r.f32(off + i * 8)?), f64::from(r.f32(off + i * 8 + 4)?));
            if !(x.is_finite() && y.is_finite()) {
                return None;
            }
            (x, y)
        });
    }
    Some(v)
}

/// `n` rectangles (x, y, w, h) at `off`, as `[l, t, r, b]`. Each takes two of the [`MAX_POINTS`]; a
/// longer list ends there and sets `cut`.
fn rects(r: Bytes, off: usize, n: usize, compressed: bool, cut: &mut bool) -> Option<Vec<[f64; 4]>> {
    let n = capped(n, MAX_POINTS / 2, cut);
    let pts = points(r, off, n * 2, compressed, cut)?;
    Some(pts.as_chunks::<2>().0.iter().map(|c| [c[0].0, c[0].1, c[0].0 + c[1].0, c[0].1 + c[1].1]).collect())
}

fn rect_ops([l, t, r, b]: [f64; 4]) -> Vec<Op> {
    crate::geom::rect(l, t, r, b)
}

fn finite(v: f32) -> Option<f64> {
    v.is_finite().then_some(f64::from(v))
}

/// A GDI+ cardinal spline through `pts` as cubic Béziers: each segment's control points lie a
/// third of `tension` (GDI+'s default 0.5) along the neighbouring chords. `closed` joins the
/// last point back to the first; an open curve draws `segments` segments from point `offset`.
fn curve_ops(pts: &[P], tension: f64, closed: bool, offset: usize, segments: usize) -> Vec<Op> {
    let n = pts.len();
    if n < 2 {
        return Vec::new();
    }
    let k = tension.clamp(0.0, 10.0) / 3.0;
    let at = |i: isize| -> P {
        let i = if closed { i.rem_euclid(n as isize) as usize } else { i.clamp(0, n as isize - 1) as usize };
        pts.get(i).copied().unwrap_or((0.0, 0.0))
    };
    let (first, count) = if closed { (0, n) } else { (offset.min(n - 1), segments.min(n - 1 - offset.min(n - 1))) };
    let mut ops = vec![Op::M(at(first as isize))];
    for s in first..first + count {
        let i = s as isize;
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let c1 = (p1.0 + (p2.0 - p0.0) * k, p1.1 + (p2.1 - p0.1) * k);
        let c2 = (p2.0 - (p3.0 - p1.0) * k, p2.1 - (p3.1 - p1.1) * k);
        ops.push(Op::C(c1, c2, p2));
    }
    if closed {
        ops.push(Op::Z);
    }
    ops
}

fn poly_ops(pts: &[P], close: bool) -> Vec<Op> {
    let mut ops: Vec<Op> = pts.iter().enumerate().map(|(i, p)| if i == 0 { Op::M(*p) } else { Op::L(*p) }).collect();
    if close {
        ops.push(Op::Z);
    }
    ops
}

/// An ellipse in its bounding box, as four cubic arcs.
fn ellipse_ops([l, t, r, b]: [f64; 4]) -> Vec<Op> {
    let (cx, cy, rx, ry) = ((l + r) / 2.0, (t + b) / 2.0, (r - l) / 2.0, (b - t) / 2.0);
    let k = 0.552_284_75;
    let (ox, oy) = (rx * k, ry * k);
    vec![
        Op::M((cx + rx, cy)),
        Op::C((cx + rx, cy + oy), (cx + ox, cy + ry), (cx, cy + ry)),
        Op::C((cx - ox, cy + ry), (cx - rx, cy + oy), (cx - rx, cy)),
        Op::C((cx - rx, cy - oy), (cx - ox, cy - ry), (cx, cy - ry)),
        Op::C((cx + ox, cy - ry), (cx + rx, cy - oy), (cx + rx, cy)),
        Op::Z,
    ]
}

/// Core fonts whose first glyphs follow the standard Macintosh order (glyph 3 is the space,
/// glyphs 3..=97 are U+0020..=U+007E).
const MAC_ORDER_FONTS: &[&str] =
    &["arial", "arial black", "times new roman", "courier new", "verdana", "georgia", "tahoma", "trebuchet ms", "comic sans ms", "impact"];

/// Glyph indices of a known font back to ASCII; None when the font is unknown or a glyph is
/// outside the ASCII range.
fn glyphs_to_chars(family: &str, glyphs: &[u16]) -> Option<Vec<u16>> {
    let family = family.trim().to_ascii_lowercase();
    if !MAC_ORDER_FONTS.contains(&family.as_str()) {
        return None;
    }
    glyphs.iter().map(|g| (3..=97).contains(g).then_some(g + 29)).collect()
}

/// A rough advance for a character in ems: the metafile crate has no fonts, so line breaks for
/// wrapped strings use typical proportional widths.
fn char_em(u: u16) -> f64 {
    match char::from_u32(u32::from(u)).unwrap_or('x') {
        ' ' | 'i' | 'l' | 'j' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' | 'I' | 'f' | 't' | 'r' => 0.3,
        'm' | 'w' | 'M' | 'W' => 0.85,
        c if c.is_ascii_uppercase() || c.is_ascii_digit() => 0.62,
        c if (c as u32) >= 0x2E80 => 1.0,
        _ => 0.52,
    }
}

/// Greedy word wrap of one line to `width` world units at em size `em`; a word longer than the
/// line breaks between characters.
fn wrap_line(line: &[u16], width: f64, em: f64) -> Vec<Vec<u16>> {
    if em <= 0.0 || !width.is_finite() {
        return vec![line.to_vec()];
    }
    let trimmed = |v: &[u16]| v.iter().rposition(|u| *u != 0x20).map_or(0, |i| i + 1);
    let measure = |v: &[u16]| v.iter().map(|u| char_em(*u) * em).sum::<f64>();

    let mut out: Vec<Vec<u16>> = Vec::new();
    let mut cur: Vec<u16> = Vec::new();
    let mut cur_total_w = 0.0;

    for word in line.split_inclusive(|u| *u == 0x20) {
        let n_non_space = trimmed(word);
        let word_non_space_w = measure(&word[..n_non_space]);
        let word_total_w = measure(word);

        if cur.is_empty() {
            if word_non_space_w <= width {
                cur.extend_from_slice(word);
                cur_total_w = word_total_w;
                continue;
            }
        } else if cur_total_w + word_non_space_w <= width {
            cur.extend_from_slice(word);
            cur_total_w += word_total_w;
            continue;
        }

        if !cur.is_empty() {
            let n = trimmed(&cur);
            cur.truncate(n);
            out.push(std::mem::take(&mut cur));
        }

        if word_non_space_w <= width {
            cur.extend_from_slice(word);
            cur_total_w = word_total_w;
            continue;
        }

        // A word wider than the line on its own: break it between characters.
        let mut cur_w = 0.0;
        for &u in word {
            let u_w = char_em(u) * em;
            if cur.is_empty() {
                cur.push(u);
                cur_w = u_w;
            } else if cur_w + u_w <= width {
                cur.push(u);
                cur_w += u_w;
            } else {
                let n = trimmed(&cur);
                cur.truncate(n);
                out.push(std::mem::take(&mut cur));
                cur.push(u);
                cur_w = u_w;
            }
        }
        cur_total_w = cur_w;
    }
    let n = cur.iter().rposition(|u| *u != 0x20).map_or(0, |i| i + 1);
    cur.truncate(n);
    out.push(cur);
    out
}

#[cfg(test)]
mod cost_tests {
    use super::*;
    use crate::{ClipPath, Tile};

    #[test]
    fn a_nested_skewed_bitmap_touching_the_clip_keeps_its_rounded_edge() {
        let edge = -f64::EPSILON / 4.0;
        let bitmap = Item::Bitmap {
            rect: [-2.0, 0.0, 2.0, 1.125],
            transform: [2.0, 0.125, 0.0, 1.0, -2.0, 0.0],
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
            region: None,
            clips: Vec::new(),
        };
        let pic = Picture { width: 2.0, height: 2.0, items: vec![bitmap], ..Default::default() };
        let painter = Painter { xf: [1.0, 0.0, 0.0, 1.0, edge, 0.0], clip: Area::polygon(rect_poly([-2.0, -1.0, edge, 2.0])) };
        let mut cv = Canvas::new();
        painter.picture(&mut cv, [0.0, 0.0, 2.0, 2.0], &pic);
        assert!(matches!(cv.items.as_slice(), [Raw::Bitmap { .. }]));
    }

    #[test]
    fn only_a_readable_raw_bitmap_asks_for_room() {
        thread_local! {
            static ASKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
        }

        let data = |format, bytes| {
            let mut data = [0u32, 0, 1, 2, 8, format, 0].map(u32::to_le_bytes).concat();
            data.resize(data.len() + bytes, 0);
            data
        };
        crate::Limits::for_chunks(std::num::NonZeroUsize::new(2).unwrap())
            .with_room(|bytes| {
                ASKED.set(ASKED.get() + bytes);
                true
            })
            .run(|| {
                assert!(limits::may_hold(crate::MAX_BYTES - 7));
                assert!(bitmap(Bytes(&data(0x3000, 16))).is_none());
                assert!(bitmap(Bytes(&data(0x2000, 11))).is_none());
                assert_eq!(ASKED.get(), 0);
                assert!(bitmap(Bytes(&data(0x2000, 12))).is_some());
                assert_eq!(ASKED.get(), 2 * crate::MAX_BYTES as u64);
            })
            .unwrap();
    }

    #[test]
    fn a_shared_pattern_tile_and_clip_path_are_charged_once() {
        let tile = Arc::new(Tile { width: 512, height: 512, rgba: vec![0; 1 << 20], cell: [1.0, 1.0], origin: [0.0, 0.0], sampled: false });
        let clip = Arc::new(ClipPath { segs: vec![Seg::Close; 1 << 16], even_odd: false });
        let item = || Item::Pattern {
            segs: vec![Seg::Move(0.0, 0.0), Seg::Line(1.0, 1.0)],
            even_odd: false,
            tile: tile.clone(),
            region: None,
            clips: vec![clip.clone()],
        };
        let items: Vec<Item> = (0..257).map(|_| item()).collect();
        let shared = (1 << 20) + (1 << 16) * std::mem::size_of::<Seg>();
        let cost = picture_cost(&items);
        assert!(cost >= shared && cost < shared + (1 << 20), "{cost}");
    }

    #[test]
    fn every_draw_of_a_nested_picture_is_taken_from_the_work_budget() {
        let square = |region, clips| Item::Path {
            segs: vec![Seg::Move(0.0, 0.0), Seg::Line(9.0, 0.0), Seg::Line(9.0, 9.0), Seg::Close],
            fill: Some([0, 0, 0, 255]),
            stroke: None,
            line: LineStyle::default(),
            even_odd: false,
            region,
            clips,
        };
        // A clip path of 1000 points, a clip region of 1000 rectangles in a column, and a bitmap.
        let points = (0..1000).map(|i| Seg::Line(i as f32, (i % 7) as f32));
        let path = Arc::new(ClipPath { segs: [Seg::Move(0.0, 0.0)].into_iter().chain(points).collect(), even_odd: false });
        let column = (0..1000).map(|i| [0.0, i as f32 * 2.0, 9.0, i as f32 * 2.0 + 1.0]).collect();
        let bitmap = Item::Bitmap {
            rect: [0.0, 0.0, 9.0, 9.0],
            transform: [9.0, 0.0, 0.0, 9.0, 0.0, 0.0],
            width: 100,
            height: 100,
            rgba: vec![255; 40_000],
            region: None,
            clips: Vec::new(),
        };
        // A shape filled with a tile of 10,000 pixels.
        let tile = Arc::new(Tile { width: 100, height: 100, rgba: vec![255; 40_000], cell: [1.0; 2], origin: [0.0; 2], sampled: false });
        let pattern = || Item::Pattern {
            segs: vec![Seg::Move(0.0, 0.0), Seg::Line(9.0, 0.0), Seg::Line(9.0, 9.0), Seg::Close],
            even_odd: false,
            tile: tile.clone(),
            region: None,
            clips: Vec::new(),
        };
        // Shapes that share the tile in one draw pay for one copy of it: room for one, and no more.
        let pic = Picture { width: 10.0, height: 10.0, items: vec![pattern(); 10], ..Default::default() };
        crate::budget::start(1300);
        let mut cv = Canvas::new();
        Painter { xf: IDENTITY, clip: Area::everything() }.picture(&mut cv, [0.0, 0.0, 10.0, 10.0], &pic);
        assert_eq!((cv.items.len(), cv.full()), (10, false));
        for (item, steps) in [(square(None, vec![path]), 40_000), (square(Some(column), Vec::new()), 200_000), (bitmap, 1600), (pattern(), 1600)] {
            let pic = Picture { width: 10.0, height: 10.0, items: vec![item], ..Default::default() };
            let draw = |cv: &mut Canvas, clip: Area| {
                let painter = Painter { xf: IDENTITY, clip };
                for _ in 0..10 {
                    painter.picture(cv, [0.0, 0.0, 10.0, 10.0], &pic);
                }
            };
            // Two draws fit, and the third stops the parse.
            crate::budget::start(steps);
            let mut cv = Canvas::new();
            draw(&mut cv, Area::everything());
            assert_eq!((cv.items.len(), cv.full()), (2, true));
            // Draws that the EMF+ clip leaves nothing of cost the same.
            crate::budget::start(steps);
            let mut cv = Canvas::new();
            draw(&mut cv, Area::polygon(rect_poly([500.0, 500.0, 510.0, 510.0])));
            assert!(cv.full());
        }
    }

    #[test]
    fn every_draw_of_an_image_is_taken_from_the_work_budget() {
        let img = ImageData::Bitmap(Rgba { w: 100, h: 100, px: vec![255; 40_000] });
        // DrawImage data: image attributes, source unit (pixels), source rectangle, destination.
        let floats = [0.0f32, 0.0, 100.0, 100.0, 0.0, 0.0, 9.0, 9.0].map(f32::to_le_bytes).concat();
        let rec = [0u32.to_le_bytes().to_vec(), 2u32.to_le_bytes().to_vec(), floats].concat();
        let mut plus = Plus::new(0);
        plus.clip = Area::polygon(rect_poly([500.0, 500.0, 510.0, 510.0]));
        // Two draws fit. The third stops at its pixels, or at the corners of the clip after them.
        for steps in [1600, 2 * 629 + 625 + 3] {
            crate::budget::start(steps);
            let mut cv = Canvas::new();
            for full in [false, false, true] {
                plus.draw_image(&mut cv, &img, Bytes(&rec), [0.0, 0.0, 9.0, 9.0]);
                assert_eq!((cv.full(), cv.dropped_images), (full, u32::from(full)), "{steps} steps");
            }
            assert!(cv.items.is_empty(), "the image is outside the clip");
        }
        // Under an empty clip region nothing is copied, so nothing is taken.
        crate::budget::start(1600);
        let mut cv = Canvas::new();
        cv.intersect_clip_rect([0.0, 0.0, 1.0, 1.0]);
        cv.exclude_clip_rect([0.0, 0.0, 1.0, 1.0]);
        for _ in 0..10 {
            plus.draw_image(&mut cv, &img, Bytes(&rec), [0.0, 0.0, 9.0, 9.0]);
        }
        assert!(cv.items.is_empty() && !cv.full());
        // An image is counted as well when the canvas has no level left to save its state on.
        crate::budget::start(1600);
        let mut cv = Canvas::new();
        for _ in 0..crate::MAX_STACK {
            cv.save_dc();
        }
        assert!(!cv.full());
        plus.draw_image(&mut cv, &img, Bytes(&rec), [0.0, 0.0, 9.0, 9.0]);
        assert_eq!((cv.full(), cv.dropped_images), (true, 1));
    }

    #[test]
    fn every_draw_of_a_stored_path_is_taken_from_the_work_budget() {
        let mut plus = Plus::new(0);
        let zigzag = (0..1000).map(|i| (f64::from(i % 100), f64::from(i % 7))).collect::<Vec<_>>();
        plus.store(0, Some(Obj::Path(poly_ops(&zigzag, true))), 0);
        plus.store(1, Some(Obj::Pen { color: [0, 0, 0, 255], width: 1.0 }), 0);
        plus.clip = Area::polygon(rect_poly([500.0, 500.0, 510.0, 510.0]));
        // FillPath with a color, and DrawPath with the pen in slot 1.
        for (typ, flags, data) in [(0x4014, 0x8000, [0, 0, 0, 0xFF]), (0x4015, 0, [1, 0, 0, 0])] {
            crate::budget::start(40_000);
            let mut cv = Canvas::new();
            for full in [false, false, true] {
                plus.record(&mut cv, typ, flags, Bytes(&data));
                assert_eq!(cv.full(), full, "{typ:#x}");
            }
            assert!(cv.items.is_empty(), "the path is outside the clip");
        }
    }

    #[test]
    fn cutting_items_to_the_clip_is_taken_from_the_work_budget() {
        // A square over the edge of a triangle: the corners for the item, and more to cut it.
        let clip = [(0.0, 0.0), (100.0, 0.0), (0.0, 100.0)];
        let over = |cv: &mut Canvas| {
            cv.set_clip(Some(clip.into()));
            cv.push_device(Raw::Path {
                ops: crate::geom::rect(40.0, 40.0, 60.0, 60.0),
                fill: Some([0, 0, 0, 255]),
                stroke: None,
                line: LineStyle::default(),
                even_odd: false,
                region: RawClip::default(),
            });
        };
        crate::budget::start(crate::budget::MAX_WORK);
        let mut cv = Canvas::new();
        over(&mut cv);
        assert_eq!(cv.items.len(), 1);
        // Steps for the three corners and one more do not cut it, which stops the parse.
        crate::budget::start(4);
        let mut cv = Canvas::new();
        over(&mut cv);
        assert!(cv.items.is_empty() && cv.full());
        // A masked bitmap: 100 pixels against three corners, eight tests a step.
        let triangle = [(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)];
        for (steps, kept) in [(37, false), (38, true)] {
            crate::budget::start(steps);
            let img = Rgba { w: 10, h: 10, px: vec![255; 400] };
            assert_eq!(crate::cliprect::crop([0.0, 0.0, 10.0, 10.0], img, &triangle).is_some(), kept, "{steps} steps");
        }
    }

    #[test]
    fn a_nested_picture_is_charged_for_its_pixels() {
        let bitmap = Item::Bitmap {
            rect: [0.0; 4],
            transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            width: 1024,
            height: 1024,
            rgba: vec![0; 4 << 20],
            region: None,
            clips: Vec::new(),
        };
        assert!(picture_cost(&[bitmap]) >= 4 << 20);
    }

    #[test]
    fn an_object_is_not_stored_past_what_the_canvas_already_holds() {
        let mut plus = Plus::new(0);
        let path = || Some(Obj::Path(vec![Op::Z; 1000]));
        plus.store(0, path(), crate::MAX_BYTES - 100);
        assert!(plus.objects[0].is_none() && plus.object_bytes == 0);
        plus.store(0, path(), 0);
        assert!(plus.objects[0].is_some());
        // A file of two chunks may hold twice as much.
        let stored = crate::Limits::for_chunks(std::num::NonZeroUsize::new(2).unwrap()).run(|| {
            let mut plus = Plus::new(0);
            plus.store(0, path(), crate::MAX_BYTES - 100);
            plus.objects[0].is_some()
        });
        assert!(stored.unwrap());
    }

    #[test]
    fn an_image_or_texture_past_the_byte_budget_is_counted() {
        let (mut plus, mut cv) = (Plus::new(0), Canvas::new());
        let img = || Rgba { w: 4, h: 4, px: vec![0; 64] };
        plus.store(0, Some(Obj::Image(Arc::new(ImageData::Bitmap(img())))), crate::MAX_BYTES);
        assert!(matches!(plus.objects[0], Some(Obj::LostImage(Some((4, 4))))));
        // DrawImage data: image attributes, source unit (pixels), source rectangle, destination.
        let draw = |sx: f32| {
            let floats = [sx, 0.0, 1.0, 1.0, 0.0, 0.0, 9.0, 9.0].map(f32::to_le_bytes).concat();
            [0u32.to_le_bytes().to_vec(), 2u32.to_le_bytes().to_vec(), floats].concat()
        };
        assert!(plus.image(&mut cv, 0, Bytes(&draw(10.0))).is_none());
        assert_eq!(cv.dropped_images, 0, "a source rectangle beside the pixels draws nothing");
        assert!(plus.image(&mut cv, 0, Bytes(&draw(0.0))).is_none());
        assert_eq!(cv.dropped_images, 1);
        let texture = Fill::Texture { img: Arc::new(img()), wrap: 0, xf: IDENTITY };
        plus.store(1, Some(Obj::Brush(texture.clone())), crate::MAX_BYTES);
        assert!(plus.objects[1].is_none());
        assert_eq!(plus.lost_brushes, 1);
        plus.store(1, Some(Obj::Brush(texture)), 0);
        assert!(plus.objects[1].is_some());
        assert_eq!(plus.lost_brushes, 1);
    }

    #[test]
    fn pieces_of_a_continued_object_count_against_the_shared_budget() {
        let (mut plus, mut cv) = (Plus::new(0), Canvas::new());
        // Image object (kind 5), id 0, continued: 1000 bytes announced, 100 delivered.
        let mut rec = 1000u32.to_le_bytes().to_vec();
        rec.extend([0u8; 100]);
        plus.record(&mut cv, 0x4008, 0x8000 | (5 << 8), Bytes(&rec));
        assert_eq!(cv.held(), 100);
    }

    #[test]
    fn a_continued_object_larger_than_the_limit_is_not_read_in_full() {
        for (total, read) in [(MAX_OBJECT_BYTES, Some(())), (MAX_OBJECT_BYTES + 1, None)] {
            let piece = [total as u32, 0].map(u32::to_le_bytes).concat();
            assert_eq!(Plus::new(0).object(0x8000 | (5 << 8), Bytes(&piece), 0), read, "{total} bytes");
        }
    }

    #[test]
    fn current_and_saved_clips_count_against_the_shared_budget() {
        let (mut plus, mut cv) = (Plus::new(0), Canvas::new());
        let pts = vec![(0.0, 0.0); 1000];
        plus.clip = Area::polygon(pts);
        // Two saves; restoring the second one leaves the first.
        for id in [1u32, 2] {
            plus.record(&mut cv, 0x4025, 0, Bytes(&id.to_le_bytes()));
        }
        assert_eq!(cv.held(), 3 * 1000 * std::mem::size_of::<P>());
        plus.record(&mut cv, 0x4026, 0, Bytes(&2u32.to_le_bytes()));
        assert_eq!(cv.held(), 2 * 1000 * std::mem::size_of::<P>());
        // Restoring the saved state releases the charge of what it dropped.
        plus.stack.clear();
        plus.clip = Area::everything();
        plus.record(&mut cv, 0x40FF, 0, Bytes(&[]));
        assert_eq!(cv.held(), 0);
    }

    /// The data of a record: `u32` fields, then `f32` fields.
    fn data(ints: &[u32], floats: &[f32]) -> Vec<u8> {
        ints.iter().map(|v| v.to_le_bytes()).chain(floats.iter().map(|v| v.to_le_bytes())).flatten().collect()
    }

    /// A player whose clip is a square of 100 units, with a font in slot 2 and a pen in slot 1.
    fn clipped() -> Plus {
        let mut plus = Plus::new(0);
        plus.clip = Area::polygon(rect_poly([0.0, 0.0, 100.0, 100.0]));
        plus.store(1, Some(Obj::Pen { color: [0, 0, 0, 255], width: 1.0 }), 0);
        plus.store(2, Some(Obj::Font(FontObj { em: 12.0, unit: 0, style: 0, family: String::new() })), 0);
        plus
    }

    #[test]
    fn saves_and_drawings_share_the_corners_of_the_clip() {
        // Nothing is taken from the budget, so nothing needs one.
        crate::budget::start(0);
        let (mut plus, mut cv) = (clipped(), Canvas::new());
        let corners = plus.clip.poly.clone().expect("a polygon");
        let holders = || Arc::strong_count(&corners);
        assert_eq!(holders(), 2);
        plus.record(&mut cv, 0x4025, 0, Bytes(&[0; 4]));
        assert_eq!((plus.stack.len(), holders()), (1, 3), "a saved clip");
        let painter = plus.painter();
        assert_eq!(holders(), 4, "a painter");
        painter.begin(&mut cv, IDENTITY);
        assert_eq!(holders(), 5, "the canvas it draws on");
        painter.end(&mut cv);
        assert_eq!(holders(), 4);
        // FillRects, DrawRects and DrawString with nothing to draw make a painter that begins no
        // drawing. A list that is cut short is refused before there is a painter.
        for (typ, flags, rec, painters) in [
            (0x400A, 0x8000, data(&[0xFF00_0000, 0], &[]), 1),
            (0x400A, 0x8000, data(&[0xFF00_0000, 5], &[]), 0),
            (0x400B, 1, data(&[0], &[]), 1),
            (0x400B, 1, data(&[5], &[]), 0),
            (0x401C, 0x8002, data(&[0xFF00_0000, 9, 0], &[0.0; 4]), 1),
        ] {
            counted::PAINTERS.set(0);
            counted::DRAWS.set(0);
            plus.record(&mut cv, typ, flags, Bytes(&rec));
            assert_eq!((counted::PAINTERS.get(), counted::DRAWS.get(), cv.full()), (painters, 0, false), "{typ:#x}");
        }
    }

    #[test]
    fn a_list_of_shapes_or_lines_ends_with_the_work_budget() {
        let rects = data(&[10], &[10.0, 10.0, 50.0, 50.0].repeat(10));
        let lines = [data(&[0xFF00_0000, 9, 20], &[0.0; 4]), "a\n".repeat(10).encode_utf16().flat_map(u16::to_le_bytes).collect()].concat();
        for (typ, flags, rec) in [(0x400B, 1, rects), (0x401C, 0x8002, lines)] {
            // Each one is held against the four corners of the clip. The third is not paid for.
            crate::budget::start(11);
            counted::DRAWS.set(0);
            let (mut plus, mut cv) = (clipped(), Canvas::new());
            plus.record(&mut cv, typ, flags, Bytes(&rec));
            assert_eq!((cv.items.len(), counted::DRAWS.get(), cv.full()), (2, 3, true), "{typ:#x}");
        }
    }

    #[test]
    fn a_region_fill_pays_for_the_corners_of_the_clip_before_reading_them() {
        let ell = |far: f64| {
            let pts = [(0.0, 0.0), (far, 0.0), (far, 10.0), (10.0, 10.0), (10.0, far), (0.0, far)];
            Area::path(poly_ops(&pts, true)).paths
        };
        let region = Area { poly: None, paths: [ell(20.0), ell(30.0)].concat() };
        assert_eq!(region.points(), 14);
        // The region is read twice; then come the corners of the clip, and those of the fill's cut.
        let read = 2 * 14 * STEPS_PER_POINT as u64;
        for (steps, drawn) in [(read + 3, 0), (read + 9, 1)] {
            crate::budget::start(steps);
            counted::DRAWS.set(0);
            let (mut plus, mut cv) = (clipped(), Canvas::new());
            plus.frame = Some([0.0, 0.0, 100.0, 100.0]);
            plus.store(3, Some(Obj::Region(region.clone(), false)), 0);
            plus.record(&mut cv, 0x4013, 0x8003, Bytes(&data(&[0xFF00_0000], &[])));
            assert_eq!((counted::DRAWS.get(), cv.items.len(), cv.full()), (drawn, drawn, drawn == 0), "{steps} steps");
        }
    }

    #[test]
    fn a_gradient_reads_few_of_its_stops_for_a_pixel_and_none_beside_the_clip() {
        let stops: Stops = (0..=255u8).map(|i| (f64::from(i) / 255.0, [i, i, i, 255])).collect();
        let square = data(&[0, 1], &[0.0, 0.0, 100.0, 100.0]);
        let fill = |clip: Area, steps: u64| {
            crate::budget::start(steps);
            counted::STOPS.set(0);
            let (mut plus, mut cv) = (Plus::new(0), Canvas::new());
            plus.clip = clip;
            let brush = Fill::Linear { rect: [0.0, 0.0, 100.0, 100.0], stops: stops.clone(), wrap: 4, xf: IDENTITY };
            plus.store(0, Some(Obj::Brush(brush)), 0);
            plus.record(&mut cv, 0x400A, 0, Bytes(&square));
            cv
        };
        let cv = fill(Area::everything(), crate::budget::MAX_WORK);
        let [Raw::Pattern { tile, .. }] = &cv.items[..] else { panic!("expected one gradient") };
        // Halving 256 stops takes about nine comparisons; a walk along them takes 128 on average.
        let read = counted::STOPS.get();
        assert!(read > 0 && read <= 16 * tile.w * tile.h, "{read} stops for {} by {} pixels", tile.w, tile.h);
        // Beside the clip only its four corners are read, and nothing is sampled.
        let cv = fill(Area::polygon(rect_poly([500.0, 500.0, 510.0, 510.0])), 4);
        assert_eq!((cv.items.len(), cv.full(), counted::STOPS.get()), (0, false, 0));
    }

    #[test]
    fn a_gradient_takes_the_colors_around_a_position() {
        let stops = [(0.0, [0; 4]), (0.5, [100; 4]), (0.5, [200; 4]), (1.0, [250; 4])];
        for (t, c) in [(-1.0, 0), (0.0, 0), (0.25, 50), (0.5, 100), (0.75, 225), (1.0, 250), (2.0, 250), (f64::NAN, 250)] {
            assert_eq!(ramp(&stops, t), [c; 4], "at {t}");
        }
        assert_eq!(ramp(&[], 0.5), [0; 4]);
    }

    #[test]
    fn a_clip_path_is_charged_once_however_often_it_is_set() {
        crate::budget::start(crate::budget::MAX_WORK);
        let (mut plus, mut cv) = (Plus::new(0), Canvas::new());
        // An L is no convex polygon, so the clip holds its path.
        let ell = [(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0), (10.0, 20.0), (0.0, 20.0)];
        plus.store(0, Some(Obj::Path(poly_ops(&ell, true))), 0);
        plus.record(&mut cv, 0x4033, 0, Bytes(&[]));
        let once = cv.used();
        assert!(once >= 7 * std::mem::size_of::<Op>() && plus.clip.paths.len() == 1);
        for _ in 0..10 {
            plus.record(&mut cv, 0x4033, 0, Bytes(&[]));
        }
        assert_eq!(cv.used(), once);
        // A region object is charged for the paths it holds.
        let region = Obj::Region(plus.clip.clone(), false);
        assert!(Plus::obj_cost(&region) >= 7 * std::mem::size_of::<Op>());
    }
}
