//! One-pass Bayer development, for playback: normalisation, white balance, the [Malvar](super::Method::Malvar) demosaic,
//! the crop and the caller's colour, a strip of rows at a time. Ported from
//! FilmCraft's DNG decoder (vangel76, filmcraft #1068).

use super::demosaic::{malvar, reflect};
use super::{Cfa, Normalized, RawData, RawDevelopExt, RawImage, Result, deferred_linearization_table, normalized_sample, stretched_height};
use crate::raster::{Image, par_rows};

/// Output rows developed together. Each strip normalises the four mosaic rows around it again.
const STRIP: usize = 32;

/// Bound the strip before multiplying. A short, wide crop can fit on wasm32 even when 32 full rows would not.
fn strip_size(width: usize, height: usize) -> Option<(usize, usize)> {
    let rows = height.min(STRIP);
    Some((rows, width.checked_mul(rows)?))
}

/// Most entries in a table of normalised samples.
const MAX_TABLE: usize = 1 << 21;

/// The default crop of a Bayer raw: `pixel` of each pixel's white-balanced camera RGB.
///
/// Samples are multiplied by the `gains` of their colour and clipped to 1 before the demosaic. A clipped highlight
/// thus stays neutral, if no gain is less than 1 (as in [`CameraTransform::wb`](super::color::CameraTransform::wb)).
/// With OpcodeList1 or OpcodeList2, normalization retains a full active-area float mosaic. OpcodeList1 can also
/// require a full working copy of the sensor samples. Without those opcodes the mosaic is read a strip at a time.
///
/// Nothing is reconstructed. Like any Malvar demosaic, it overshoots at hard edges, also below 0 and above 1.
///
/// `None` for what takes more than one pass (`OpcodeList3`, pixels that aren't square), data that isn't a Bayer mosaic
/// of at least 4 × 4, or gains that aren't positive and finite.
pub fn develop_single_pass<T: Copy + Default + Send>(
    raw: &RawImage,
    gains: [f32; 3],
    pixel: impl Fn([f32; 3]) -> T + Sync + Send,
) -> Result<Option<Image<T>>> {
    raw.validate()?;
    let Some(cfa) = raw.cfa.as_ref().filter(|c| raw.cpp == 1 && c.is_bayer() && (c.pattern[0] == 1) == (c.pattern[3] == 1)) else { return Ok(None) };
    let (w, h) = (raw.active_area.width, raw.active_area.height);
    let crop = raw.develop_crop(w, h);
    if w < 4
        || h < 4
        || !raw.opcodes.list3.is_empty()
        || stretched_height(crop.height, raw.pixel_aspect) != crop.height
        || !gains.iter().all(|g| g.is_finite() && *g > 0.0)
    {
        return Ok(None);
    }
    let Some((rows_per_strip, chunk)) = strip_size(crop.width, crop.height) else { return Ok(None) };
    let cfa = cfa.shifted(raw.active_area.x, raw.active_area.y);
    let mosaic = Mosaic::new(raw, gains, &cfa)?;
    let mut out = Image::<T>::new(crop.width, crop.height);
    par_rows(&mut out.data, chunk, |strip, out| {
        let y0 = crop.y + strip * rows_per_strip;
        let y1 = y0 + out.len() / crop.width;
        let top = y0.saturating_sub(2);
        let mut rows = vec![0f32; ((y1 + 2).min(h) - top) * w];
        for (y, row) in (top..).zip(rows.chunks_exact_mut(w)) {
            mosaic.row(y, row);
        }
        for (y, out) in (y0..).zip(out.chunks_exact_mut(crop.width)) {
            let row = |dy: isize| {
                let start = (reflect(y as isize + dy, h) - top) * w;
                &rows[start..start + w]
            };
            let around = [row(-2), row(-1), row(0), row(1), row(2)];
            malvar::row(around, [cfa.color_at(0, y), cfa.color_at(1, y)], crop.x, out, &pixel);
        }
    });
    Ok(Some(out))
}

/// The active area's white-balanced samples.
struct Mosaic<'a> {
    raw: &'a RawImage,
    /// The gains of one 2 × 2 period of the pattern.
    gains: [[f32; 2]; 2],
    scale: f32,
    linearization: Option<&'a [u16]>,
    source: Source<'a>,
}

enum Source<'a> {
    /// What `OpcodeList1` or `OpcodeList2` left.
    Normalized(Normalized),
    /// Integer samples, and what each of their codes becomes.
    Table(&'a [u16], Table),
    Samples,
}

/// The white-balanced value of every code, for each site of the black level and CFA patterns' common period.
struct Table {
    values: Vec<f32>,
    codes: usize,
    rows: usize,
    cols: usize,
}

impl<'a> Mosaic<'a> {
    fn new(raw: &'a RawImage, gains: [f32; 3], cfa: &Cfa) -> Result<Self> {
        let range = raw.white_at(0) - raw.black.mean();
        let mut mosaic = Mosaic {
            raw,
            gains: [0, 1].map(|y| [0, 1].map(|x| gains[cfa.color_at(x, y) as usize])),
            scale: if range > 0.0 { 1.0 / range } else { 1.0 },
            linearization: deferred_linearization_table(raw),
            source: Source::Samples,
        };
        if !raw.opcodes.list1.is_empty() || !raw.opcodes.list2.is_empty() {
            mosaic.source = Source::Normalized(raw.normalized()?);
        } else if let RawData::U16(codes) = &raw.data
            && let Some(table) = mosaic.table()
        {
            mosaic.source = Source::Table(codes, table);
        }
        Ok(mosaic)
    }

    /// `None` when there is no such period (black-level deltas), or when the table would take longer than the samples.
    fn table(&self) -> Option<Table> {
        let black = &self.raw.black;
        if !black.delta_h.is_empty() || !black.delta_v.is_empty() {
            return None;
        }
        let period = |n: usize| if n.max(1).is_multiple_of(2) { Some(n.max(1)) } else { n.max(1).checked_mul(2) };
        let (rows, cols) = (period(black.repeat_rows)?, period(black.repeat_cols)?);
        let codes = 1usize << self.raw.bits.clamp(1, 16);
        let len = rows.checked_mul(cols)?.checked_mul(codes)?;
        if len > MAX_TABLE.min(self.raw.data.len()) {
            return None;
        }
        let mut values = vec![0f32; len];
        par_rows(&mut values, codes, |site, values| {
            for (code, v) in values.iter_mut().enumerate() {
                *v = self.value(code as f32, site % cols, site / cols);
            }
        });
        Some(Table { values, codes, rows, cols })
    }

    /// The stored sample `code` at (x, y) of the active area.
    fn value(&self, code: f32, x: usize, y: usize) -> f32 {
        self.balanced(normalized_sample(code, self.linearization, self.raw.black.at(x, y, 0, 1), self.scale), x, y)
    }

    /// The lower bound only keeps a float raw's extremes from overflowing: noise is well within it.
    fn balanced(&self, v: f32, x: usize, y: usize) -> f32 {
        // OpcodeList2 can produce NaN even from finite sensor samples.
        if v.is_nan() { 0.0 } else { (v * self.gains[y & 1][x & 1]).clamp(-1.0, 1.0) }
    }

    /// Row `y` of the active area.
    fn row(&self, y: usize, out: &mut [f32]) {
        let a = self.raw.active_area;
        let start = (a.y + y) * self.raw.width + a.x;
        match &self.source {
            Source::Normalized(n) => {
                for (x, (o, &v)) in out.iter_mut().zip(&n.data[y * n.width..]).enumerate() {
                    *o = self.balanced(v, x, y);
                }
            }
            Source::Table(codes, t) => {
                let sites = &t.values[(y % t.rows) * t.cols * t.codes..][..t.cols * t.codes];
                for (p, (out, codes)) in out.chunks_mut(t.cols).zip(codes[start..].chunks(t.cols)).enumerate() {
                    for (i, ((o, &code), values)) in out.iter_mut().zip(codes).zip(sites.chunks_exact(t.codes)).enumerate() {
                        *o = match values.get(usize::from(code)) {
                            Some(&v) => v,
                            None => self.value(f32::from(code), p * t.cols + i, y),
                        };
                    }
                }
            }
            Source::Samples => {
                for (x, o) in out.iter_mut().enumerate() {
                    *o = self.value(self.raw.data.get(start + x), x, y);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
