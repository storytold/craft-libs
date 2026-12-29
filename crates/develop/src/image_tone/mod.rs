//! Exposure, Contrast, Highlights, Shadows, Whites and Blacks on rendered pixels, as measured.
//!
//! The six controls work on display-referred sRGB pixels (an adjustment layer's input), not on
//! scene-linear raw data. Exposure, Whites down and Blacks up are the same curve on every image.
//! Contrast, Whites up and Blacks down follow the image's tones, Highlights and Shadows each pixel's
//! surroundings. So the image is measured once, on a copy of at most [`COPY_SIDE`] cells a side
//! ([`ImageCopy`]), and the resolved controls ([`ImageTone`]) then change any part of the image on
//! its own, with the same result however the image is cut into tiles.
//!
//! Provenance: the reference application was measured as a black box on synthetic images and on
//! photographs and renders owned by a contributor (grey ramps in, levels out); none of its code or
//! data was used. The tables, their interpolation and the models are this crate's own. The
//! measurements and models are from storytold/photocraft#12228 by @fusaocom, those on ramps that
//! leave out the brightest or darkest levels from storytold/photocraft#6543.
//!
//! Order: Exposure, Contrast, Highlights, Shadows, Whites, Blacks. Exposure, Contrast and the
//! directions that clip (Whites up, Blacks down) act on linear ProPhoto RGB with the hue kept: the
//! largest and smallest channels go through the curve, the middle one keeps its place between
//! them. The directions that compress (Whites down, Blacks up) scale the pixel by the change of its
//! luminance.

mod adaptive;
mod curves;
mod local;

use adaptive::Tones;
use curves::Row;
use local::{Plane, Slider, ToneMove};

use crate::camera_raw::util::{linear_to_srgb, par_rows, srgb_to_linear};

/// Most cells of an [`ImageCopy`] along the image's long side.
pub const COPY_SIDE: usize = 384;

/// The floor added to a luminance before its log2.
const FLOOR: f32 = 1.0 / 65536.0;

/// The furthest from 0 an encoded channel is read. Display-referred pixels lie in 0 to 1; without a
/// bound a huge value overflows in linear light and ends as NaN.
const MAX_ENCODED: f32 = 16.0;

/// Colour exponents of Highlights and Shadows, for raising and for lowering: a move of `d` stops
/// raises the colour ratios to the luminance to the power `2^(-c * d)`.
const HIGHLIGHTS_COLOUR: (f32, f32) = (0.8, 0.787);
const SHADOWS_COLOUR: (f32, f32) = (0.082, 0.05);

type Mat = [[f32; 3]; 3];
/// Linear sRGB (D65, adapted to D50) to linear ProPhoto RGB (D50), and back.
const SRGB_TO_PROPHOTO: Mat = [[0.529_345, 0.330_072, 0.140_580], [0.098_374, 0.873_461, 0.028_167], [0.016_883, 0.117_672, 0.865_444]];
const PROPHOTO_TO_SRGB: Mat = [[2.034_078, -0.727_334, -0.306_739], [-0.228_813, 1.231_731, -0.002_920], [-0.008_570, -0.153_286, 1.161_857]];

/// The six controls; all 0, the default, changes nothing. Start from the default and set the fields.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ToneControls {
    /// Stops, -5 to 5.
    pub exposure: f32,
    /// -100 to 100, as the four below.
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
}

impl ToneControls {
    /// Each control within its range, 0 where it is not a number.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let within = |v: f32, m: f32| if v.is_finite() { v.clamp(-m, m) } else { 0.0 };
        Self {
            exposure: within(self.exposure, 5.0),
            contrast: within(self.contrast, 100.0),
            highlights: within(self.highlights, 100.0),
            shadows: within(self.shadows, 100.0),
            whites: within(self.whites, 100.0),
            blacks: within(self.blacks, 100.0),
        }
    }

    pub fn is_identity(self) -> bool {
        self.sanitized() == Self::default()
    }

    /// Whether the result depends on the whole image, so [`ImageTone::new`] needs its copy.
    pub fn reads_image(self) -> bool {
        let c = self.sanitized();
        c.contrast != 0.0 || c.highlights != 0.0 || c.shadows != 0.0 || c.whites > 0.0 || c.blacks < 0.0
    }
}

/// An image reduced to at most [`COPY_SIDE`] cells a side: the mean linear colour of each block of
/// pixels, weighted by alpha. Blocks that hold nothing are left out of the image's tones and count
/// as its mean luminance around their neighbours.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageCopy {
    w: usize,
    h: usize,
    /// Cells per pixel of the image the copy stands for, across and down: one over the block side
    /// the cells were averaged over, whatever the image's size.
    scale: [f32; 2],
    /// The size of the image the copy stands for.
    size: [usize; 2],
    exact: bool,
    cells: Vec<Option<[f32; 3]>>,
}

impl ImageCopy {
    /// The copy of a `w * h` image of straight-alpha, sRGB-encoded RGBA pixels; `None` when `px` is
    /// empty or not that size.
    pub fn new(px: &[[f32; 4]], w: usize, h: usize) -> Option<Self> {
        if px.is_empty() || w.checked_mul(h) != Some(px.len()) {
            return None;
        }
        let f = w.max(h).div_ceil(COPY_SIDE).max(1);
        let (cw, ch) = (w.div_ceil(f), h.div_ceil(f));
        let mut cells = vec![None; cw * ch];
        par_rows(&mut cells, cw, 1, |cy, row| {
            for (cx, cell) in row.iter_mut().enumerate() {
                let mut sum = [0.0f64; 4];
                for y in cy * f..((cy + 1) * f).min(h) {
                    for q in &px[y * w + cx * f..y * w + ((cx + 1) * f).min(w)] {
                        if q[3] > 0.0 && q.iter().all(|v| v.is_finite()) {
                            for k in 0..3 {
                                sum[k] += f64::from(linear(q[k].max(0.0))) * f64::from(q[3]);
                            }
                            sum[3] += f64::from(q[3]);
                        }
                    }
                }
                *cell = (sum[3] > 0.0).then(|| [0, 1, 2].map(|k| (sum[k] / sum[3]) as f32));
            }
        });
        Some(Self { w: cw, h: ch, scale: [1.0 / f as f32; 2], size: [w, h], exact: f == 1, cells })
    }

    /// This copy as the copy of an image `w * h` pixels large that this image was itself a
    /// reduction of.
    #[must_use]
    pub fn of_larger(self, w: usize, h: usize) -> Self {
        let exact = self.exact && w == self.w && h == self.h;
        let scale = [self.scale[0] * self.size[0] as f32 / w.max(1) as f32, self.scale[1] * self.size[1] as f32 / h.max(1) as f32];
        Self { scale, size: [w, h], exact, ..self }
    }

    fn map(&mut self, f: impl Fn([f32; 3]) -> [f32; 3]) {
        for c in self.cells.iter_mut().flatten() {
            *c = f(*c);
        }
    }

    /// The tones of the cells that hold something.
    fn tones(&self) -> Tones {
        let of = |f: &dyn Fn([f32; 3]) -> f32| self.cells.iter().flatten().map(|c| f(*c)).collect::<Vec<f32>>();
        let (mut u, mut darkest, mut brightest) = (
            of(&log_luminance),
            of(&|c| 0.5 * (log_luminance(c) + (c.into_iter().fold(f32::INFINITY, f32::min).max(0.0) + FLOOR).log2())),
            of(&|c| (c.into_iter().fold(0.0, f32::max) + FLOOR).log2()),
        );
        if u.is_empty() {
            return Tones { low: -16.0, median: -1.0, high: 0.0, mean: -1.0, darkest: -16.0, brightest: 0.0 };
        }
        let mean = (u.iter().map(|v| f64::from(*v)).sum::<f64>() / u.len() as f64) as f32;
        for v in [&mut u, &mut darkest, &mut brightest] {
            v.sort_by(f32::total_cmp);
        }
        let at = |u: &[f32], q: f32| {
            let x = (u.len() - 1) as f32 * q;
            let i = (x as usize).min(u.len() - 1);
            let j = (i + 1).min(u.len() - 1);
            u[i] + (u[j] - u[i]) * (x - i as f32)
        };
        Tones { low: at(&u, 0.01), median: at(&u, 0.5), high: at(&u, 0.99), mean, darkest: at(&darkest, 0.01), brightest: at(&brightest, 0.99) }
    }

    /// The log2 luminance of every cell, the mean where a cell holds nothing.
    fn plane(&self) -> Plane {
        let mean = self.tones().mean;
        Plane { w: self.w, h: self.h, v: self.cells.iter().map(|c| c.map_or(mean, log_luminance)).collect() }
    }

    /// Moves each cell by `moves` (stops), with the colour exponents `colour`.
    fn move_cells(&mut self, moves: &ToneMove, colour: f32) {
        for (c, d) in self.cells.iter_mut().zip(moves.cells()) {
            if let Some(c) = c {
                *c = moved(*c, *d, colour * *d);
            }
        }
    }
}

/// How a curve acts on a pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
enum On {
    /// Each channel, the hue kept.
    Channels,
    /// The luminance; the pixel is scaled by its change.
    Luminance,
}

impl On {
    /// The linear pixel `c` through `row`.
    fn changed(self, c: [f32; 3], row: &Row) -> [f32; 3] {
        match self {
            On::Channels => hue_kept(c, row),
            On::Luminance => {
                let l = luminance(c);
                if l > 1e-7 { c.map(|v| v * (curves::at(row, l) / l)) } else { c }
            }
        }
    }
}

/// The controls resolved for one image: [`apply`](Self::apply) changes any part of it.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageTone {
    scale: [f32; 2],
    exposure: Option<Row>,
    contrast: Option<Row>,
    highlights: Option<(ToneMove, f32)>,
    shadows: Option<(ToneMove, f32)>,
    whites: Option<(Row, On)>,
    blacks: Option<(Row, On)>,
}

impl ImageTone {
    /// Resolves `controls` for the image `copy` was made of. Without a copy the controls that need
    /// one ([`ToneControls::reads_image`]) are left out.
    pub fn new(controls: &ToneControls, copy: Option<&ImageCopy>) -> Self {
        let c = controls.sanitized();
        let mut out = Self {
            scale: copy.map_or([1.0; 2], |i| i.scale),
            exposure: (c.exposure != 0.0).then(|| curves::exposure(c.exposure)),
            contrast: None,
            highlights: None,
            shadows: None,
            whites: (c.whites < 0.0).then(|| (curves::whites_down(c.whites), On::Luminance)),
            blacks: (c.blacks > 0.0).then(|| (curves::blacks(c.blacks), On::Luminance)),
        };
        let Some(copy) = copy.filter(|_| c.reads_image()) else { return out };
        // Each control reads the image as the ones before it left it.
        let mut image = copy.clone();
        if let Some(row) = &out.exposure {
            image.map(|c| hue_kept(c, row));
        }
        if c.contrast != 0.0 {
            let row = adaptive::contrast(c.contrast, image.tones());
            image.map(|c| hue_kept(c, &row));
            out.contrast = Some(row);
        }
        let mut local = |slider, amount: f32, colour: (f32, f32)| {
            if amount == 0.0 {
                return None;
            }
            let m = ToneMove::new(slider, amount, &image.plane(), image.exact)?;
            let colour = if amount > 0.0 { colour.0 } else { colour.1 };
            image.move_cells(&m, colour);
            Some((m, colour))
        };
        out.highlights = local(Slider::Highlights, c.highlights, HIGHLIGHTS_COLOUR);
        out.shadows = local(Slider::Shadows, c.shadows, SHADOWS_COLOUR);
        if c.whites > 0.0 {
            out.whites = Some((adaptive::whites_up(c.whites, image.tones()), On::Channels));
        }
        if c.blacks < 0.0 {
            if let Some((row, on)) = &out.whites {
                image.map(|c| on.changed(c, row));
            }
            out.blacks = Some((adaptive::blacks_down(c.blacks, image.tones()), On::Channels));
        }
        out
    }

    /// Changes `px`, straight-alpha sRGB-encoded RGBA pixels in rows of `width` whose first pixel is
    /// the image's pixel `origin` (which may lie outside it). Alpha and fully transparent
    /// pixels are kept.
    pub fn apply(&self, px: &mut [[f32; 4]], width: usize, origin: [i32; 2]) {
        par_rows(px, width, 1, |dy, row| {
            let y = (origin[1] as f32 + dy as f32 + 0.5) * self.scale[1] - 0.5;
            for (dx, q) in row.iter_mut().enumerate() {
                if q[3] > 0.0 {
                    let x = (origin[0] as f32 + dx as f32 + 0.5) * self.scale[0] - 0.5;
                    let o = self.pixel([q[0], q[1], q[2]].map(linear), x, y);
                    for k in 0..3 {
                        q[k] = linear_to_srgb(o[k]).clamp(0.0, 1.0);
                    }
                }
            }
        });
    }

    /// One linear pixel at the cell position `(x, y)`.
    fn pixel(&self, mut c: [f32; 3], x: f32, y: f32) -> [f32; 3] {
        for row in [&self.exposure, &self.contrast].into_iter().flatten() {
            c = hue_kept(c, row);
        }
        for (m, colour) in [&self.highlights, &self.shadows].into_iter().flatten() {
            let d = m.at(x, y, log_luminance(c));
            c = moved(c, d, colour * d);
        }
        for (row, on) in [&self.whites, &self.blacks].into_iter().flatten() {
            c = on.changed(c, row);
        }
        c
    }
}

/// An encoded channel in linear light.
fn linear(v: f32) -> f32 {
    srgb_to_linear(v.clamp(-MAX_ENCODED, MAX_ENCODED))
}

fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn log_luminance(c: [f32; 3]) -> f32 {
    (luminance(c).max(0.0) + FLOOR).log2()
}

fn mat(m: &Mat, v: [f32; 3]) -> [f32; 3] {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

/// `row` on a linear sRGB pixel in ProPhoto RGB with the hue kept: the largest and smallest channels
/// go through the curve, the middle one keeps its place between them.
fn hue_kept(c: [f32; 3], row: &Row) -> [f32; 3] {
    if c[0] == c[1] && c[1] == c[2] {
        return [curves::at(row, c[0]); 3];
    }
    let p = mat(&SRGB_TO_PROPHOTO, c);
    let (lo, hi) = p.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    if hi <= lo {
        return mat(&PROPHOTO_TO_SRGB, p.map(|v| curves::at(row, v)));
    }
    let (flo, fhi) = (curves::at(row, lo), curves::at(row, hi));
    mat(&PROPHOTO_TO_SRGB, p.map(|v| flo + (fhi - flo) * (v - lo) / (hi - lo)))
}

/// A linear pixel moved by `d` stops, its colour ratios to the luminance raised to `2^-e`.
fn moved(c: [f32; 3], d: f32, e: f32) -> [f32; 3] {
    let gain = d.exp2();
    let l = luminance(c);
    if e != 0.0 && l > 1e-6 && c.iter().all(|v| *v >= 0.0) {
        let beta = (-e).exp2();
        let o = c.map(|v| l * (v / l).powf(beta));
        let lo = luminance(o);
        if lo > 1e-9 {
            return o.map(|v| v * l * gain / lo);
        }
    }
    c.map(|v| v * gain)
}
