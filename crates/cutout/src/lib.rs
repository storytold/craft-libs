//! Cutout: an image as flat sheets of cut paper.
//!
//! 1. **Tone bands**: each pixel's band is the plain mean of its three channels, cut into Number of
//!    Levels equal steps (four levels: below 64, 128, 192 and the rest, on 0–255). Colours of
//!    different hue but the same mean share a band.
//! 2. **Regions**: 4-connected areas of one band. Regions smaller than the Edge Simplicity area
//!    merge, smallest first, into the neighbour they share most border with. The area depends on
//!    the slider alone, not on the image size. Each region is filled with the mean colour of its own
//!    pixels, so a region mixing hues comes out as their average.
//! 3. **Edges**: the cracks between regions are linked into chains from junction to junction
//!    (where three regions meet, or the canvas edge). Each crack is moved along its normal to where
//!    the pixels on either side say the edge is (an anti-aliased pixel is part one colour, part the
//!    other). A chain is fitted once, so two neighbouring shapes share one and the same edge.
//! 4. **Outlines**: straight-sided polygons. Sharp bends stay corners; the runs between are
//!    simplified (Douglas–Peucker) to a tolerance that grows with Edge Simplicity and shrinks with
//!    Edge Fidelity.
//! 5. **Fill**: each region is scan-converted with exact area coverage, so edges are anti-aliased
//!    and the coverages of shapes that share an edge sum to one: no seams.
//!
//! Tracing reads the whole image and runs once; filling runs per tile and gives the same pixels, to
//! within rounding, whatever the tiling.
//!
//! Each stage is its own module: `regions` (1–2), `edges` (3), `curves` (4) and `fill` (5);
//! [`trace`] runs them in turn. From PhotoCraft.
//!
//! ```
//! use craft_cutout::{Rect, Settings, trace};
//!
//! // Dark on the left, light on the right.
//! let picture: Vec<[f32; 3]> = (0..32 * 16).map(|i| if i % 32 < 16 { [0.1; 3] } else { [0.9; 3] }).collect();
//! let whole = Rect::new(0, 0, 32, 16);
//! let paper = trace(&picture, whole, &Settings::new(4, 2.0, 2.0));
//! assert_eq!(paper.render(whole).len(), picture.len());
//! // One row of it.
//! assert_eq!(paper.render(Rect::new(0, 3, 32, 4)).len(), 32);
//! ```

#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod curves;
mod edges;
mod fill;
mod par;
mod regions;
mod util;

use curves::{bounds, fit};
use edges::follow_edges;
use fill::line_clipped;
use regions::{components, merge_regions};

type Px = [f32; 3];
type Pt = [f32; 2];

/// The tone band of a pixel: the mean of its three channels in `levels` equal steps.
fn band(p: Px, levels: usize) -> u8 {
    let v = (p[0] + p[1] + p[2]) / 3.0;
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    ((v * levels as f32) as usize).min(levels - 1) as u8
}

/// Region id of the area outside the image.
const OUT: u32 = u32::MAX;

/// An area of whole pixels: columns `x0..x1` and rows `y0..y1`. Empty when an end is not past its
/// start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// The first column.
    pub x0: i32,
    /// The first row.
    pub y0: i32,
    /// The column after the last.
    pub x1: i32,
    /// The row after the last.
    pub y1: i32,
}

impl Rect {
    /// The columns `x0..x1` of the rows `y0..y1`.
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    /// How many columns it has.
    pub fn width(&self) -> u32 {
        if self.x1 > self.x0 { self.x1.abs_diff(self.x0) } else { 0 }
    }

    /// How many rows it has.
    pub fn height(&self) -> u32 {
        if self.y1 > self.y0 { self.y1.abs_diff(self.y0) } else { 0 }
    }

    /// Its columns, rows and pixels, when it has any and they can be counted.
    fn size(&self) -> Option<(usize, usize, usize)> {
        let (w, h) = (self.width() as usize, self.height() as usize);
        w.checked_mul(h).filter(|n| *n > 0).map(|n| (w, h, n))
    }
}

/// The filter's three sliders.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Number of Levels (2–8): how many tone bands.
    levels: usize,
    /// Edge Simplicity (0–10): smaller shapes merge and outlines simplify more.
    simplicity: f32,
    /// Edge Fidelity (1–3): more corners are kept.
    fidelity: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self { levels: 4, simplicity: 4.0, fidelity: 2.0 }
    }
}

/// Linear interpolation in a per-step table over Edge Simplicity 0–10.
fn by_simplicity(table: &[f32; 11], simplicity: f32) -> f32 {
    let s = if simplicity.is_finite() { simplicity.clamp(0.0, 10.0) } else { 0.0 };
    let i = (s.floor() as usize).min(9);
    let t = s - i as f32;
    table[i] + (table[i + 1] - table[i]) * t
}

impl Settings {
    /// Number of Levels `levels` (2–8 tone bands), Edge Simplicity `simplicity` (0–10; more merges
    /// smaller shapes and simplifies the outlines) and Edge Fidelity `fidelity` (1–3; more keeps
    /// more corners). Values outside those ranges count as their nearest end, and one that is not a
    /// number as the default's.
    pub fn new(levels: usize, simplicity: f32, fidelity: f32) -> Self {
        let usual = Self::default();
        let within = |v: f32, usual: f32, lo: f32, hi: f32| if v.is_nan() { usual } else { v.clamp(lo, hi) };
        Self {
            levels: levels.clamp(2, 8),
            simplicity: within(simplicity, usual.simplicity, 0.0, 10.0),
            fidelity: within(fidelity, usual.fidelity, 1.0, 3.0),
        }
    }

    /// Regions with fewer pixels merge into a neighbour: the smallest squares that stay are 5 px
    /// wide at Simplicity 0–2, 10 px at 4, 39 px at 6 and 71 px at 7, whatever the image's size.
    fn min_area(&self) -> u32 {
        const AREA: [f32; 11] = [25.0, 25.0, 25.0, 50.0, 100.0, 400.0, 1500.0, 5000.0, 10000.0, 16000.0, 30000.0];
        by_simplicity(&AREA, self.simplicity).round() as u32
    }
    /// Douglas–Peucker tolerance of the straight outlines, in pixels: coarser with more Edge
    /// Simplicity, finer with more Edge Fidelity.
    fn tolerance(&self) -> f32 {
        const TOL: [f32; 11] = [0.5, 0.5, 0.6, 0.8, 1.0, 1.5, 2.5, 4.0, 7.0, 12.0, 20.0];
        by_simplicity(&TOL, self.simplicity) * 2f32.powf(2.0 - self.fidelity.clamp(1.0, 3.0))
    }
    /// Below Edge Fidelity 2 the outline is rounded off before it is fitted: points averaged with
    /// this many neighbours either side (3 at fidelity 1).
    fn rounding(&self) -> usize {
        ((2.0 - self.fidelity.clamp(1.0, 3.0)) * 3.0).round().max(0.0) as usize
    }
    /// Turns sharper than this stay corners.
    fn corner_turn(&self) -> f32 {
        (100.0 - 22.5 * self.fidelity.clamp(1.0, 3.0)).to_radians()
    }
}

/// A traced image: the shapes and their colours, ready to fill any tile.
#[derive(Clone, Debug)]
pub struct Traced {
    /// Document position of the traced window's top-left pixel; outlines are relative to it.
    x0: i32,
    y0: i32,
    /// Fitted edges (polylines), each shared by the one or two regions it separates.
    chains: Vec<Vec<Pt>>,
    /// Per chain, its bounding box `[x0, y0, x1, y1]`.
    chain_boxes: Vec<[f32; 4]>,
    regions: Vec<Region>,
}

/// One shape: its flat colour, bounding box and outline.
#[derive(Clone, Debug)]
struct Region {
    colour: Px,
    bbox: [f32; 4],
    /// The chains around the region, reversed where the region is on their right.
    edges: Vec<(u32, bool)>,
}

/// How many pixels wide and high [`Traced::scaled`] makes a picture at most: up to it, an `f32` holds
/// the place of an outline to a sixteenth of a pixel.
const WIDEST: f64 = 1_048_576.0;

/// The bounding box of no point.
const NOWHERE: [f32; 4] = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];

/// The bounding box of the chains `edges` names, whose own are `boxes`.
fn around(boxes: &[[f32; 4]], edges: &[(u32, bool)]) -> [f32; 4] {
    edges.iter().filter_map(|(k, _)| boxes.get(*k as usize)).fold(NOWHERE, |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

/// Traces `c`, the sRGB colour (each channel 0–1) of every pixel of `r`, row by row. A sample that
/// is not finite counts as 0. An empty `r`, or a `c` of another length, traces to nothing.
pub fn trace(c: &[[f32; 3]], r: Rect, s: &Settings) -> Traced {
    trace_pixels(c, None, r, s)
}

/// [`trace`] for a picture with transparent pixels: those that are false in `covered`, row by row like
/// `c`. Shapes start from covered pixels and extend to nearby transparent pixels. Transparent pixels
/// count for no shape's colour, area, or shared borders. If no pixel is covered, the result is one black
/// region. A `covered` of another length than `c` traces to nothing.
pub fn trace_covered(c: &[[f32; 3]], covered: &[bool], r: Rect, s: &Settings) -> Traced {
    trace_pixels(c, Some(covered), r, s)
}

/// [`trace`], or [`trace_covered`] with the pixels that are covered.
fn trace_pixels(c: &[[f32; 3]], covered: Option<&[bool]>, r: Rect, s: &Settings) -> Traced {
    let empty = Traced { x0: r.x0, y0: r.y0, chains: Vec::new(), chain_boxes: Vec::new(), regions: Vec::new() };
    let fits = |n: usize| n == c.len() && covered.is_none_or(|v| v.len() == n);
    let Some((w, h, _)) = r.size().filter(|(_, _, n)| fits(*n)) else { return empty };
    // A non-finite sample (32-bit documents can hold them) would make its region's mean colour,
    // and so its edges and fill, non-finite: count it as 0 from here on.
    let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
    let owned: Vec<Px>;
    let c: &[Px] = if c.iter().flatten().all(|v| v.is_finite()) {
        c
    } else {
        owned = c.iter().map(|p| p.map(clean)).collect();
        &owned
    };
    let levels = s.levels.clamp(2, 8);
    let mut labels = vec![0u8; w * h];
    par::chunks_mut(&mut labels, w, |y, row| {
        for (o, p) in row.iter_mut().zip(&c[y * w..(y + 1) * w]) {
            *o = band(*p, levels);
        }
    });
    let (comp, n) = components(&labels, covered, w, h);
    let (reg, colours) = merge_regions(&comp, n, (c, covered), w, h, s);
    let (chains, sides) = follow_edges(&reg, &colours, (c, covered), w, h);
    let chains: Vec<Vec<Pt>> = par::map(chains.len(), |i| fit(&chains[i].0, chains[i].1, s));
    let chain_boxes: Vec<[f32; 4]> = chains.iter().map(|ch| bounds(ch)).collect();
    let mut regions: Vec<Region> = colours.into_iter().map(|colour| Region { colour, bbox: NOWHERE, edges: Vec::new() }).collect();
    for (k, &(left, right)) in sides.iter().enumerate() {
        for (side, rev) in [(left, false), (right, true)] {
            if let Some(g) = regions.get_mut(side as usize) {
                g.edges.push((k as u32, rev));
            }
        }
    }
    for g in &mut regions {
        g.bbox = around(&chain_boxes, &g.edges);
    }
    Traced { x0: r.x0, y0: r.y0, chains, chain_boxes, regions }
}

impl Traced {
    /// The same shapes at another size: the point `p` of an outline, in the coordinates it was traced
    /// in, lies at `p * scale + offset`. What is traced on a small copy of a picture fills the full-size
    /// picture with sharp edges, and its sizes are those of the copy. A pixel partly outside the traced
    /// area takes the full colour of the shapes in it, unless they cover less than a millionth of it.
    /// `None` when `scale` is not above zero, when an outline or the origin of the traced area would leave
    /// the range of an `i32`, or when the result would be more than 1,048,576 whole pixels wide or high.
    pub fn scaled(&self, scale: f64, offset: [f64; 2]) -> Option<Traced> {
        if !(scale > 0.0 && scale.is_finite()) {
            return None;
        }
        let range = f64::from(i32::MIN)..=f64::from(i32::MAX);
        let from = [f64::from(self.x0) * scale + offset[0], f64::from(self.y0) * scale + offset[1]];
        // The box around all outlines, or the origin where there are none.
        let all = self.chain_boxes.iter().copied().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        let [x0, y0, x1, y1] = all.unwrap_or([0.0; 4]).map(f64::from);
        let place = |v: f64, axis: usize| v * scale + from[axis];
        let low = [place(x0, 0), place(y0, 1)];
        if ![low[0], low[1], place(x1, 0), place(y1, 1)].iter().all(|v| range.contains(v)) {
            return None;
        }
        // Outlines stay relative to the whole pixel at the start of their box, so they keep their
        // precision far out, and however often they are scaled.
        let origin = low.map(f64::floor);
        let stored = |v: f64, axis: usize| (place(v, axis) - origin[axis]) as f32;
        // The size as it is stored, in whole pixels: rounding to an `f32` can make the widest picture a
        // part of a pixel wider, and one just below the next whole pixel that pixel wider.
        let span = |lo: f64, hi: f64, axis: usize| f64::from(stored(hi, axis)) - f64::from(stored(lo, axis));
        if span(x0, x1, 0).max(span(y0, y1, 1)).floor() > WIDEST {
            return None;
        }
        let point = |p: &Pt| [0, 1].map(|axis| stored(f64::from(p[axis]), axis));
        let chains: Vec<Vec<Pt>> = self.chains.iter().map(|chain| chain.iter().map(point).collect()).collect();
        let chain_boxes: Vec<[f32; 4]> = chains.iter().map(|chain| bounds(chain)).collect();
        let regions =
            self.regions.iter().map(|g| Region { colour: g.colour, bbox: around(&chain_boxes, &g.edges), edges: g.edges.clone() }).collect();
        Some(Traced { x0: origin[0] as i32, y0: origin[1] as i32, chains, chain_boxes, regions })
    }

    /// The cut paper over `r`, in the coordinates it was traced in: the sRGB colour of every pixel,
    /// row by row. Pixels outside the traced area are black. It holds about 20 bytes per pixel of `r`,
    /// so the caller limits the size of `r`.
    pub fn render(&self, r: Rect) -> Vec<[f32; 3]> {
        let Some((w, h, n)) = r.size() else { return Vec::new() };
        let mut col = vec![[0.0f32; 3]; n];
        let mut weight = vec![0.0f32; n];
        let stride = w + 2;
        let mut acc = vec![0.0f32; stride * h];
        let from = |traced: i32, tile: i32| (i64::from(traced) - i64::from(tile)) as f32;
        let (ox, oy) = (from(self.x0, r.x0), from(self.y0, r.y0));
        let (wf, hf) = (w as f32, h as f32);
        for g in &self.regions {
            let b = [g.bbox[0] + ox, g.bbox[1] + oy, g.bbox[2] + ox, g.bbox[3] + oy];
            if b[2] <= 0.0 || b[0] >= wf || b[3] <= 0.0 || b[1] >= hf {
                continue;
            }
            for &(k, rev) in &g.edges {
                let (Some(pts), Some(cb)) = (self.chains.get(k as usize), self.chain_boxes.get(k as usize)) else { continue };
                // Chains left of the tile still count (they wind the rows they cross); chains to
                // its right or above or below it don't.
                if cb[0] + ox >= wf || cb[3] + oy <= 0.0 || cb[1] + oy >= hf {
                    continue;
                }
                for seg in pts.windows(2) {
                    let (a, z) = if rev { (seg[1], seg[0]) } else { (seg[0], seg[1]) };
                    line_clipped(&mut acc, stride, h, [a[0] + ox, a[1] + oy], [z[0] + ox, z[1] + oy]);
                }
            }
            let y0 = b[1].floor().max(0.0) as usize;
            let y1 = (b[3].ceil().max(0.0) as usize).min(h);
            // The columns the shape is in, with one more on either side for rounding.
            let xs = (b[0].floor().max(0.0) as usize).saturating_sub(1);
            let right = b[2].ceil().max(0.0) as usize;
            let (xe, used) = ((right + 1).min(w), (right + 3).min(stride));
            for y in y0..y1 {
                let row = &mut acc[y * stride..(y + 1) * stride];
                let mut sum = 0.0f32;
                for (x, v) in row.iter().enumerate().take(xe).skip(xs) {
                    sum += v;
                    let cov = sum.abs().min(1.0);
                    if cov > 0.0 {
                        let i = y * w + x;
                        let paint = g.colour;
                        col[i] = [col[i][0] + paint[0] * cov, col[i][1] + paint[1] * cov, col[i][2] + paint[2] * cov];
                        weight[i] += cov;
                    }
                }
                row[xs..used].fill(0.0);
            }
        }
        for (p, &wt) in col.iter_mut().zip(&weight) {
            if wt > 1e-6 {
                *p = [p[0] / wt, p[1] / wt, p[2] / wt];
            }
        }
        col
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dist2(a: Px, b: Px) -> f32 {
        (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
    }

    fn settings(levels: usize, simplicity: f32, fidelity: f32) -> Settings {
        Settings { levels, simplicity, fidelity }
    }

    /// Total coverage of every pixel: each pixel is covered exactly once by the shapes.
    fn coverage(t: &Traced, r: Rect) -> Vec<f32> {
        let (w, h) = (r.width() as usize, r.height() as usize);
        let mut weight = vec![0.0f32; w * h];
        let stride = w + 2;
        let mut acc = vec![0.0f32; stride * h];
        for g in &t.regions {
            for &(k, rev) in &g.edges {
                for seg in t.chains[k as usize].windows(2) {
                    let (a, z) = if rev { (seg[1], seg[0]) } else { (seg[0], seg[1]) };
                    line_clipped(&mut acc, stride, h, a, z);
                }
            }
            for y in 0..h {
                let mut sum = 0.0;
                for x in 0..w {
                    sum += acc[y * stride + x];
                    weight[y * w + x] += sum.abs().min(1.0);
                }
                acc[y * stride..(y + 1) * stride].fill(0.0);
            }
        }
        weight
    }

    #[test]
    fn shapes_cover_every_pixel_once_with_no_seams() {
        // Blobs of four colours touching each other and the canvas edge, with T-junctions,
        // saddles and holes.
        let (w, h) = (48usize, 36usize);
        let pal = [[0.1, 0.1, 0.1], [0.9, 0.2, 0.2], [0.2, 0.7, 0.3], [0.95, 0.95, 0.9]];
        let c: Vec<Px> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let k = ((x / 7.0).sin() + (y / 5.0).cos() + (x * y / 90.0).sin()).abs() * 1.6;
                pal[(k as usize).min(3)]
            })
            .collect();
        let r = Rect::new(0, 0, w as i32, h as i32);
        for fidelity in [1.0, 3.0] {
            let t = trace(&c, r, &settings(4, 2.0, fidelity));
            assert!(t.regions.len() > 4);
            let cov = coverage(&t, r);
            let worst = cov.iter().map(|v| (v - 1.0).abs()).fold(0.0, f32::max);
            assert!(worst < 1e-3, "coverage off by {worst}");
        }
    }

    #[test]
    fn edge_fidelity_changes_the_outlines_a_little() {
        // Edge Fidelity nudges the outlines of large smooth shapes: it changes few pixels.
        let (w, h) = (160usize, 120usize);
        let pal = [[0.1, 0.1, 0.1], [0.9, 0.3, 0.2], [0.3, 0.6, 0.9]];
        let c: Vec<Px> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let k = ((x / 17.0).sin() * 1.3 + (y / 13.0).cos() + (x * y / 900.0).sin()).abs();
                pal[(k as usize).min(2)]
            })
            .collect();
        let r = Rect::new(0, 0, w as i32, h as i32);
        let out = |f: f32| trace(&c, r, &settings(3, 2.0, f)).render(r);
        let changed = |a: &[Px], b: &[Px]| a.iter().zip(b).filter(|(p, q)| dist2(**p, **q) > 0.01).count() as f32 / a.len() as f32;
        let (loose, normal, tight) = (out(1.0), out(2.0), out(3.0));
        for (name, a, b) in [("1 vs 2", &loose, &normal), ("2 vs 3", &normal, &tight)] {
            let f = changed(a, b);
            assert!(f > 0.002 && f < 0.06, "fidelity {name}: {f}");
        }
    }

    #[test]
    fn empty_images_trace_to_nothing() {
        for r in [Rect::new(0, 0, 0, 4), Rect::new(0, 0, 4, 0), Rect::new(0, 0, 0, 0), Rect::new(5, 5, -5, 9), Rect::new(0, 0, 3, 3)] {
            let t = trace(&[], r, &settings(4, 2.0, 1.0));
            assert!(t.regions.is_empty());
            assert!(t.chains.is_empty());
            assert!(t.render(r).iter().all(|p| *p == [0.0; 3]));
        }
    }

    #[test]
    fn settings_out_of_range_count_as_the_nearest_end() {
        let s = Settings::new(99, f32::INFINITY, -4.0);
        assert_eq!((s.levels, s.simplicity, s.fidelity), (8, 10.0, 1.0));
        let usual = Settings::default();
        let s = Settings::new(0, f32::NAN, f32::NAN);
        assert_eq!((s.levels, s.simplicity, s.fidelity), (2, usual.simplicity, usual.fidelity));
    }

    #[test]
    fn filling_does_not_depend_on_the_tiling() {
        let (w, h) = (40usize, 30usize);
        // Two tone bands, so slanted edges run through the tiles.
        let c: Vec<Px> = (0..w * h).map(|i| if ((i % w) / 6 + (i / w) / 5) % 3 == 0 { [0.9, 0.6, 0.3] } else { [0.1, 0.3, 0.5] }).collect();
        let r = Rect::new(10, 20, 10 + w as i32, 20 + h as i32);
        let t = trace(&c, r, &settings(3, 1.0, 2.0));
        assert!(t.regions.len() > 4);
        let whole = t.render(r);
        for tile in [Rect::new(10, 20, 23, 31), Rect::new(23, 31, 50, 50), Rect::new(37, 20, 50, 33)] {
            let part = t.render(tile);
            for y in tile.y0..tile.y1 {
                for x in tile.x0..tile.x1 {
                    let a = whole[((y - r.y0) as usize) * w + (x - r.x0) as usize];
                    let b = part[((y - tile.y0) as usize) * tile.width() as usize + (x - tile.x0) as usize];
                    assert!(dist2(a, b) < 1e-8, "({x}, {y}): {a:?} vs {b:?}");
                }
            }
        }
    }

    /// A slanted edge traced at one size stays one sharp edge at eight times the size: a pixel is
    /// mixed only where the edge runs through it, however large the pixels of the copy are.
    #[test]
    fn scaled_shapes_have_sharp_edges_in_the_same_place() {
        let (w, h) = (40usize, 30usize);
        let c: Vec<Px> = (0..w * h).map(|i| if i % w < 10 + (i / w) / 2 { [0.1, 0.2, 0.1] } else { [0.9, 0.8, 0.9] }).collect();
        let r = Rect::new(5, 7, 5 + w as i32, 7 + h as i32);
        let t = trace(&c, r, &settings(4, 2.0, 2.0));
        let small = t.render(r);
        let (scale, offset) = (8, [3.0, -2.0]);
        let large = t.scaled(f64::from(scale), offset).unwrap();
        // The traced area in the new coordinates.
        let to = Rect::new(r.x0 * scale + 3, r.y0 * scale - 2, r.x1 * scale + 3, r.y1 * scale - 2);
        let out = large.render(to);
        let n = scale as usize;
        let mixed = |p: &Px| p[0] > 0.11 && p[0] < 0.89;
        for (y, row) in out.chunks_exact(w * n).enumerate() {
            let blends = row.iter().filter(|p| mixed(p)).count();
            assert!(blends <= 2, "row {y}: {blends} mixed pixels");
        }
        // Each pixel of the copy is the mean of those it became.
        for (i, p) in small.iter().enumerate() {
            let (x, y) = (i % w * n, i / w * n);
            let sum: f32 = (0..n * n).map(|k| out[(y + k / n) * w * n + x + k % n][0]).sum();
            assert!((sum / (n * n) as f32 - p[0]).abs() < 1e-3, "pixel {i}");
        }
    }

    /// Two hues of one tone, each beside transparent pixels given its colour, and a light corner that is
    /// mostly transparent.
    #[test]
    fn transparent_pixels_count_for_no_colour_or_area() {
        let (w, h) = (20usize, 20usize);
        let r = Rect::new(0, 0, w as i32, h as i32);
        let (red, blue, light) = ([0.5, 0.1, 0.1], [0.1, 0.1, 0.5], [0.9; 3]);
        let c: Vec<Px> = (0..w * h)
            .map(|i| match (i % w, i / w) {
                (x, y) if x >= 12 && y >= 12 => light,
                (x, _) if x < 10 => red,
                _ => blue,
            })
            .collect();
        let covered: Vec<bool> = (0..w * h).map(|i| if i % w < 10 { i / w < 5 } else { i / w < 15 && (i / w < 13 || i % w < 16) }).collect();
        let out = trace_covered(&c, &covered, r, &settings(4, 0.0, 2.0)).render(r);
        // Too few light pixels are covered for a shape, so all make up one in the mean of those covered.
        let count = |of: Px| c.iter().zip(&covered).filter(|(p, v)| **v && **p == of).count() as f32;
        let all = [red, blue, light].map(count);
        let mean = [0, 1, 2].map(|k| (red[k] * all[0] + blue[k] * all[1] + light[k] * all[2]) / all.iter().sum::<f32>());
        assert!(out.iter().all(|p| dist2(*p, mean) < 1e-6), "{:?}, expected {mean:?}", out[0]);
        // With every pixel covered the light corner is a shape.
        assert_eq!(trace_covered(&c, &vec![true; w * h], r, &settings(4, 0.0, 2.0)).render(r), trace(&c, r, &settings(4, 0.0, 2.0)).render(r));
        assert_eq!(trace(&c, r, &settings(4, 0.0, 2.0)).regions.len(), 2);
        assert!(trace_covered(&c, &covered[1..], r, &settings(4, 0.0, 2.0)).regions.is_empty());
    }

    /// Dark and light side by side, with the lower part of the dark side transparent: the shapes meet
    /// between two transparent pixels and between a transparent and a covered one.
    #[test]
    fn the_colour_of_transparent_pixels_moves_no_outline() {
        let (w, h) = (24usize, 24usize);
        let r = Rect::new(0, 0, w as i32, h as i32);
        let covered: Vec<bool> = (0..w * h).map(|i| i % w >= 12 || i / w < 8).collect();
        let outlines = |hidden: f32| {
            let shade = |i: usize| if i % w < 12 { 0.1 } else { 0.9 };
            let c: Vec<Px> = (0..w * h).map(|i| [if covered[i] { shade(i) } else { hidden }; 3]).collect();
            let t = trace_covered(&c, &covered, r, &settings(4, 0.0, 3.0));
            assert_eq!(t.regions.len(), 2);
            t.chains
        };
        let dark = outlines(0.1);
        for hidden in [0.0, 0.3, 0.9] {
            assert_eq!(outlines(hidden), dark, "{hidden}");
        }
    }

    #[test]
    fn transparent_pixels_do_not_join_the_arms_of_a_u() {
        let (w, h) = (32, 32);
        let (red, blue, light) = ([0.5, 0.1, 0.1], [0.1, 0.1, 0.5], [0.9; 3]);
        let c: Vec<Px> = (0..w * h)
            .map(|i| {
                if i / w >= 24 {
                    light
                } else if i % w < w / 2 {
                    red
                } else {
                    blue
                }
            })
            .collect();
        let covered: Vec<bool> = (0..w * h).map(|i| i / w >= 24 || !(8..24).contains(&(i % w))).collect();
        let r = Rect::new(0, 0, w as i32, h as i32);
        let out = trace_covered(&c, &covered, r, &Settings::default()).render(r);
        for (i, colour) in [(12 * w + 4, red), (12 * w + 28, blue), (28 * w + 16, light)] {
            assert!(dist2(out[i], colour) < 1e-6, "{:?}", out[i]);
        }
    }

    #[test]
    fn a_scale_or_place_that_cannot_be_drawn_is_refused() {
        let t = trace(&[[0.5; 3]; 4], Rect::new(0, 0, 2, 2), &Settings::default());
        for scale in [0.0, -1.0, f64::NAN, f64::INFINITY, WIDEST] {
            assert!(t.scaled(scale, [0.0; 2]).is_none(), "{scale}");
        }
        assert!(t.scaled(1.0, [f64::NAN, 0.0]).is_none());
        assert!(t.scaled(1.0, [f64::from(i32::MAX), 0.0]).is_none());
        // The first and the last place in range keep the picture whole.
        for x in [i32::MIN, i32::MAX - 2] {
            let far = t.scaled(1.0, [f64::from(x), 0.0]).unwrap();
            assert_eq!(far.render(Rect::new(x, 0, x + 2, 2)), t.render(Rect::new(0, 0, 2, 2)), "{x}");
        }
        let empty = trace(&[], Rect::new(0, 0, 0, 0), &Settings::default());
        assert_eq!(empty.scaled(2.0, [0.0; 2]).unwrap().render(Rect::new(0, 0, 1, 1)), [[0.0; 3]]);
    }

    /// Shapes far from the origin of a first scaling are as wide as they are, not as far as they lie.
    #[test]
    fn scaling_twice_draws_what_scaling_once_does() {
        let t = trace(&[[0.5; 3]; 4], Rect::new(0, 0, 2, 2), &Settings::default());
        let once = t.scaled(262_144.0, [1_572_864.0; 2]).unwrap();
        let twice = t.scaled(0.125, [0.75; 2]).unwrap().scaled(2_097_152.0, [0.0; 2]).unwrap();
        // Two pixels on either side of the first and the last corner.
        for (at, inside) in [(1_572_864, 3), (2_097_152, 0)] {
            let r = Rect::new(at - 1, at - 1, at + 1, at + 1);
            let out = twice.render(r);
            assert_eq!(out, once.render(r), "{at}");
            let filled: Vec<bool> = out.iter().map(|p| p[0] > 0.0).collect();
            assert_eq!(filled, [0, 1, 2, 3].map(|i| i == inside), "{at}");
        }
    }

    #[test]
    fn the_widest_picture_is_drawn_from_any_part_of_a_pixel() {
        let t = trace(&[[0.5; 3]; 4], Rect::new(0, 0, 2, 2), &Settings::default());
        // The far edge of the last one is rounded up when it is stored, and it can still be scaled again.
        for offset in [0.0, 0.5, -0.25, 0.09375] {
            let widest = t.scaled(WIDEST / 2.0, [offset; 2]).unwrap();
            assert!(widest.scaled(1.0, [0.0; 2]).is_some(), "{offset}");
            assert!(t.scaled(WIDEST / 2.0 + 1.0, [offset; 2]).is_none(), "{offset}");
        }
    }

    /// Half a pixel over the widest is stored as it is. A fiftieth of a pixel below the next whole one is
    /// stored as that one, which is too wide.
    #[test]
    fn a_picture_that_is_stored_too_wide_is_refused() {
        let half = WIDEST / 2.0;
        // As wide as high, then only wide, then only high.
        for (w, h) in [(2, 2), (2, 1), (1, 2)] {
            let t = trace(&vec![[0.5; 3]; w * h], Rect::new(0, 0, w as i32, h as i32), &Settings::default());
            let fits = t.scaled(half + 0.25, [0.0; 2]).unwrap();
            assert!(fits.scaled(1.0, [0.0; 2]).is_some(), "{w}x{h}");
            assert!(t.scaled(half + 0.49, [0.0; 2]).is_none(), "{w}x{h}");
        }
    }

    #[test]
    fn a_tile_far_from_the_traced_area_is_black() {
        let t = trace(&[[0.5; 3]], Rect::new(i32::MAX - 1, 0, i32::MAX, 1), &Settings::default());
        assert_eq!(t.render(Rect::new(i32::MIN, 0, i32::MIN + 1, 1)), [[0.0; 3]]);
    }

    /// A NaN or infinite sample must not reach a region's colour, its edges or the fill.
    #[test]
    fn non_finite_samples_give_finite_covered_output() {
        let (w, h) = (24usize, 16usize);
        let mut c: Vec<Px> = (0..w * h).map(|i| if i % w < 12 { [0.1, 0.1, 0.1] } else { [0.9, 0.8, 0.7] }).collect();
        c[3 * w + 4] = [f32::NAN, 0.5, 0.5];
        c[8 * w + 15] = [f32::INFINITY, f32::NEG_INFINITY, 0.2];
        c[12 * w + 12] = [f32::NAN; 3];
        let r = Rect::new(0, 0, w as i32, h as i32);
        for simplicity in [0.0, 4.0] {
            let t = trace(&c, r, &settings(4, simplicity, 2.0));
            assert!(t.regions.iter().all(|g| g.colour.iter().all(|v| v.is_finite())), "region colours finite");
            assert!(t.chains.iter().flatten().flatten().all(|v| v.is_finite()), "outlines finite");
            let out = t.render(r);
            assert!(out.iter().flatten().all(|v| v.is_finite()), "pixels finite");
            let worst = coverage(&t, r).iter().map(|v| (v - 1.0).abs()).fold(0.0, f32::max);
            assert!(worst < 1e-3, "coverage off by {worst}");
        }
    }

    #[test]
    fn noise_merges_into_neighbours_and_a_six_pixel_square_survives_at_simplicity_0() {
        let (w, h) = (32usize, 32usize);
        let c: Vec<Px> = (0..w * h)
            .map(|i| {
                // Noise inside one band (1/6 to 2/6 at six levels).
                let v = 0.2 + (i * 7919 % 251) as f32 / 251.0 * 0.06;
                if (11..17).contains(&(i % w)) && (11..17).contains(&(i / w)) { [0.9, 0.9, 0.9] } else { [v, v, v] }
            })
            .collect();
        let r = Rect::new(0, 0, w as i32, h as i32);
        assert_eq!(trace(&c, r, &settings(6, 0.0, 2.0)).regions.len(), 2, "the speck stays at simplicity 0");
        assert_eq!(trace(&c, r, &settings(6, 10.0, 2.0)).regions.len(), 1, "the speck merges at simplicity 10");
    }

    #[test]
    fn a_square_stays_from_the_documented_width_on() {
        // The area around the largest square is itself too large to merge.
        let r = Rect::new(0, 0, 200, 200);
        let shapes = |side: usize, simplicity: f32| {
            let inside = 10..10 + side;
            let c: Vec<Px> =
                (0..200 * 200).map(|i| if inside.contains(&(i % 200)) && inside.contains(&(i / 200)) { [0.9; 3] } else { [0.1; 3] }).collect();
            trace(&c, r, &settings(4, simplicity, 2.0)).regions.len()
        };
        for (simplicity, smallest) in [(0.0, 5), (2.0, 5), (4.0, 10), (6.0, 39), (7.0, 71)] {
            assert_eq!(shapes(smallest, simplicity), 2, "{smallest} px stay at simplicity {simplicity}");
            assert_eq!(shapes(smallest - 1, simplicity), 1, "{} px merge at simplicity {simplicity}", smallest - 1);
        }
    }
}
