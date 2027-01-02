//! Phase One and Leaf IIQ. Layout and coding measured on the CC0 IIQ and
//! Phase One TIF files on raw.pixls.us (2026-12). TIFF 6.0 describes only
//! the preview. Offsets in RawC are relative to its signature at byte 8.
//!
//! Evidence from raw.pixls.us file IDs: 4221 stores words, 4220 uses
//! companded codes. 2020/2021 and 2022/2023 are L/Sv2 pairs at two
//! resolutions. 3695/3696/3697 show the 16-bit, L and Sv2 scales on
//! the same sensor. Row trailers give independent byte counts for
//! checking the code lengths, and the RGB IFD gives a reference for
//! orientation, crop and colour. No external decoder is needed.
//!
//! Sensor defects, black trims and measured split CCD response records
//! are interpreted here. See docs/iiq.md for the calibration scope.
//! See also DNG 1.7 ch. 7 for the representation of sensor defects.
use crate::{
    BlackLevel, Camera, Cfa, ColorData, LevelSource, LevelSources, Limits, Mode, Opcode, OpcodeLists, Orientation, RawData, RawError, RawFormat,
    RawImage, RawNotices, Rect, Result,
};
use craft_tiff::{ParseOptions, Tiff};
use rayon::prelude::*;

mod calibration;

fn corrupt() -> RawError {
    RawError::Corrupt("invalid IIQ directory or data range".into())
}

fn word(bytes: &[u8]) -> Result<usize> {
    Ok(u32::from_le_bytes(bytes.first_chunk().copied().ok_or_else(corrupt)?) as usize)
}

struct Directory<'a> {
    base: &'a [u8],
    entries: &'a [u8],
    stride: usize,
}

impl<'a> Directory<'a> {
    // RawC includes a type field. The embedded calibration directory omits it.
    fn new(base: &'a [u8], stride: usize) -> Result<Self> {
        let offset = word(base.get(8..).ok_or_else(corrupt)?)?;
        let dir = base.get(offset..).ok_or_else(corrupt)?;
        let size = word(dir)?.checked_mul(stride).filter(|n| *n <= 4096 * stride).ok_or_else(corrupt)?;
        let entries = dir.get(8..8 + size).ok_or_else(corrupt)?;
        Ok(Self { base, entries, stride })
    }
    fn entry(&self, tag: usize) -> Option<&[u8]> {
        self.entries.chunks_exact(self.stride).find(|e| word(e) == Ok(tag)).map(|e| &e[self.stride - 8..])
    }
    fn scalar(&self, tag: usize) -> Result<usize> {
        let e = self.entry(tag).ok_or_else(corrupt)?;
        if word(e)? != 4 {
            return Err(corrupt());
        }
        word(&e[4..])
    }
    fn block(&self, tag: usize) -> Result<&'a [u8]> {
        self.value(self.entry(tag).ok_or_else(corrupt)?)
    }
    fn value(&self, e: &[u8]) -> Result<&'a [u8]> {
        let start = word(&e[4..])?;
        self.base.get(start..).and_then(|b| b.get(..word(e).ok()?)).ok_or_else(corrupt)
    }
    fn floats<const N: usize>(&self, tag: usize) -> Option<[f32; N]> {
        let b = self.block(tag).ok()?;
        if b.len() != N * 4 {
            return None;
        }
        let mut v = [0.; N];
        for (x, s) in v.iter_mut().zip(b.as_chunks::<4>().0) {
            *x = f32::from_le_bytes(*s);
        }
        v.iter().all(|x| x.is_finite()).then_some(v)
    }
}

/// Return the only range that a header read may omit. Reject overlaps
/// with the directory itself or another out-of-line RawC value.
pub(super) fn sensor_range(bytes: &[u8]) -> Option<(u64, u64)> {
    let base = bytes.get(8..)?;
    let dir = Directory::new(base, 16).ok()?;
    let e = dir.entry(0x10f)?;
    let start = word(&e[4..]).ok()?;
    let end = start.checked_add(dir.block(0x10f).ok()?.len())?;
    let off = word(base.get(8..)?).ok()?;
    if start < 12 || (start < off + 8 + dir.entries.len() && end > off) {
        return None;
    }
    for entry in dir.entries.as_chunks::<16>().0 {
        let len = word(&entry[8..]).ok()?;
        // Even one-word row indexes and black tables are offset-backed.
        let tag = word(entry).ok()?;
        if tag != 0x10f && (len > 4 || matches!(tag, 0x21c | 0x223 | 0x225)) {
            let at = word(&entry[12..]).ok()?;
            if at < end && at.checked_add(len)? > start {
                return None;
            }
        }
    }
    Some((8 + start as u64, 8 + end as u64))
}

// Read high bits first from little-endian 32-bit words.
struct Bits<'a> {
    src: &'a [u8],
    cache: u64,
    left: u32,
}
impl Bits<'_> {
    fn take(&mut self, n: u32) -> Result<i32> {
        if self.left < n {
            let (w, rest) = self.src.split_first_chunk::<4>().ok_or_else(|| RawError::Corrupt("short IIQ row".into()))?;
            self.src = rest;
            self.cache = (self.cache << 32) | u64::from(u32::from_le_bytes(*w));
            self.left += 32;
        }
        self.left -= n;
        Ok(((self.cache >> self.left) & ((1 << n) - 1)) as i32)
    }
    fn width(&mut self, prev: u32) -> Result<u32> {
        // A leading one retains the width. Otherwise a truncated unary
        // count (1..5 zeros) and one selector bit identify a pair of codes.
        let mut zeros = 0;
        while zeros < 5 && self.take(1)? == 0 {
            zeros += 1;
        }
        if zeros == 0 {
            if prev == 0 {
                return Err(corrupt());
            }
            return Ok(prev);
        }
        Ok([[8, 7], [6, 9], [11, 10], [5, 12], [14, 13]][zeros - 1][self.take(1)? as usize])
    }
}

// IIQ Sv2 uses a separate row grammar. Two-bit 01/10/11 adjust the
// previous range by -1/0/+1. 00 introduces an absolute range code.
// The upper state (12) escapes to a literal 14-bit sample.
fn sv2_range(bits: &mut Bits<'_>, previous: i32) -> Result<i32> {
    let change = bits.take(2)?;
    if change != 0 {
        let next = previous + change - 2;
        return if (3..=12).contains(&next) { Ok(next) } else { Err(corrupt()) };
    }
    for pair in [[6, 5], [4, 7], [9, 8], [3, 10]] {
        if bits.take(1)? != 0 {
            return Ok(pair[bits.take(1)? as usize]);
        }
    }
    Ok(12 - bits.take(1)?)
}

fn sv2(bits: &mut Bits<'_>, row: &mut [u16]) -> Result<()> {
    let minimum = bits.take(16)?;
    if minimum != 3 {
        return Err(RawError::Unsupported(format!("IIQ Sv2 row parameter {minimum}")));
    }
    let mut ranges = [0; 2];
    let mut last = [0; 2];
    for group in row.chunks_mut(8) {
        if group.len() < 8 {
            for value in group {
                *value = (bits.take(14)? as u16) << 2;
            }
            break;
        }
        for range in &mut ranges {
            *range = sv2_range(bits, *range)?;
        }
        // One precision per group, independent quantization steps per parity.
        let precision = if bits.take(1)? != 0 { minimum } else { minimum + 1 + bits.take(2)? };
        for (j, sample) in group.iter_mut().enumerate() {
            let k = j % 2;
            let range = ranges[k];
            let value = if range == 12 {
                bits.take(14)?
            } else {
                let code = bits.take(precision as u32)?;
                // A lane narrower than the shared precision carries zero
                // padding (the other parity still uses its full code).
                let delta = if range < precision {
                    if code != 0 {
                        return Err(corrupt());
                    }
                    0
                } else {
                    ((code - (1 << (precision - 1))) << (range - precision)) + 1
                };
                last[k] + delta
            };
            if !(0..=16383).contains(&value) {
                return Err(RawError::Corrupt("IIQ Sv2 predictor outside range".into()));
            }
            last[k] = value;
            *sample = (value as u16) << 2;
        }
    }
    Ok(())
}

fn predictive(bits: &mut Bits<'_>, row: &mut [u16], format: usize) -> Result<()> {
    let mut widths = [0; 2];
    let mut last = [0i32; 2];

    for group in row.chunks_mut(8) {
        // The literal tail of S can contain linear 14-bit monitor
        // values outside the companded range (CC0 4220, last six sites).
        let max_code = match format {
            5 if group.len() == 8 => 255,
            8 => 65535,
            _ => 16383,
        };
        // Even and odd sites have independent predictors. A partial group
        // at the right edge is always literal, without a width prefix.
        for n in &mut widths {
            *n = if group.len() == 8 { bits.width(*n)? } else { 14 };
        }
        for (j, sample) in group.iter_mut().enumerate() {
            let k = j % 2;
            let n = widths[k];
            let code = if n == 14 { bits.take(16)? } else { last[k] + bits.take(n)? + 1 - (1 << (n - 1)) };
            if !(0..=max_code).contains(&code) {
                return Err(RawError::Corrupt("IIQ predictor outside range".into()));
            }
            last[k] = code;
            // L records 14-bit samples, 8 records full 16-bit samples.
            // S compands the low codes: black 1024 is near 32, midscale near 180.
            *sample = match format {
                8 => code as u16,
                5 if code < 256 => (code * code) as u16,
                _ => (code as u16) << 2,
            };
        }
    }
    Ok(())
}

fn unpack(src: &[u8], row: &mut [u16], format: usize) -> Result<()> {
    let mut bits = Bits { src, cache: 0, left: 0 };
    if format == 6 {
        sv2(&mut bits, row)?;
    } else {
        predictive(&mut bits, row, format)?;
    }
    if !bits.src.is_empty() {
        return Err(RawError::Corrupt("unused IIQ row words".into()));
    }
    Ok(())
}

fn pixels(dir: &Directory<'_>, width: usize, height: usize, format: usize, mode: Mode) -> Result<Vec<u16>> {
    let src = dir.block(0x10f)?;
    let count = width * height;
    if format == 0 {
        let words = src.get(..count * 2).ok_or_else(corrupt)?.as_chunks::<2>().0;
        return Ok(if mode == Mode::Full { words.iter().copied().map(u16::from_le_bytes).collect() } else { Vec::new() });
    }
    if !matches!(format, 3 | 5 | 6 | 8) {
        return Err(RawError::Unsupported(format!("IIQ encoding {format}")));
    }
    let offsets = dir.block(0x21c)?;
    // Include both range prefixes per group and the literal tail.
    let groups = width / 8;
    let tail = width % 8;
    let row_bits = if format == 6 { 16 + groups * (8 * 3 + 5) + tail * 14 } else { groups * (8 * 5 + 2) + tail * 16 };
    if offsets.len() != height * 4 || src.len() / height < 4 + 4 * row_bits.div_ceil(32) {
        return Err(corrupt());
    }
    // The bottom sensor half can be written in reverse or interleaved.
    // Sort for bounds, keeping the logical row number for placement.
    let mut order: Vec<_> = offsets.as_chunks::<4>().0.iter().enumerate().map(|(y, b)| (u32::from_le_bytes(*b) as usize, y)).collect();
    order.sort_unstable();
    order.push((src.len(), height));
    if order[0].0 != 0 {
        return Err(corrupt());
    }
    // Validate the row index and each physical size before reserving
    // the full mosaic. Even the shortest row has a trailer word.
    let mut payloads = vec![&[][..]; height];
    for pair in order.windows(2) {
        let start = pair[0].0;
        let record = src.get(start..pair[1].0).ok_or_else(corrupt)?;
        let (payload, trailer) = record.split_last_chunk::<4>().ok_or_else(corrupt)?;
        if (mode == Mode::Full && word(trailer)? != record.len()) || !payload.len().is_multiple_of(4) || payload.len() < row_bits.div_ceil(8) {
            return Err(corrupt());
        }
        payloads[pair[0].1] = payload;
    }
    if mode == Mode::Header {
        return Ok(Vec::new());
    }
    let mut out = zeroed(count)?;
    out.par_chunks_exact_mut(width).zip(payloads).try_for_each(|(row, payload)| unpack(payload, row, format))?;
    Ok(out)
}

// MAX_SAMPLES u16 words are 2 GiB, beyond isize::MAX on a 32-bit target,
// where `vec!` would panic on capacity overflow instead of failing.
fn zeroed(count: usize) -> Result<Vec<u16>> {
    let mut v = Vec::new();
    v.try_reserve_exact(count).map_err(|_| RawError::Limit("IIQ mosaic allocation"))?;
    v.resize(count, 0);
    Ok(v)
}

// Each row has left/right black offsets and each column has top/bottom
// offsets. BlackLevel's separable deltas cannot express a split, so remove
// only these signed offsets, leaving the common pedestal in the samples.
fn correct(dir: &Directory<'_>, width: usize, height: usize, data: &mut [u16], levels: (u16, u16), origin: (usize, usize)) -> Result<()> {
    let table = |tag, len, split, limit| -> Result<(&[[u8; 4]], usize)> {
        if dir.entry(tag).is_none() {
            return Ok((&[], 0));
        }
        let b = dir.block(tag)?;
        let mid = dir.scalar(split)?;
        if b.len() != len * 4 || mid > limit {
            return Err(corrupt());
        }
        Ok((b.as_chunks::<4>().0, mid))
    };
    let (rows, mx) = table(0x223, height, 0x222, width)?;
    let (cols, my) = table(0x225, width, 0x224, height)?;
    if data.is_empty() {
        return Ok(());
    }
    let delta = |p: Option<&[u8; 4]>, second: bool| -> i32 {
        let [a, b, c, d] = p.copied().unwrap_or_default();
        i16::from_le_bytes(if second { [c, d] } else { [a, b] }) as i32
    };
    let trimmed = |x: usize, y: usize, v: u16| i32::from(v) - delta(rows.get(y), x >= mx) - delta(cols.get(x), y >= my);
    // A negative trim may put a highlight above u16 until the response gain.
    if calibration::apply(dir, width, data, levels, origin, trimmed).is_none() && !(rows.is_empty() && cols.is_empty()) {
        data.par_chunks_exact_mut(width).enumerate().for_each(|(y, line)| {
            for (x, v) in line.iter_mut().enumerate() {
                *v = calibration::settle(*v, levels.1, trimmed(x, y, *v) as f32);
            }
        });
    }
    Ok(())
}

fn defects(dir: &Directory<'_>, width: usize, height: usize, phase: u32) -> Option<Opcode> {
    let cal = dir.block(0x110).ok()?;
    if !cal.starts_with(b"IIII") {
        return None;
    }
    let entries = Directory::new(cal, 12).ok()?.block(0x400).ok()?;
    if entries.len() % 8 != 0 || entries.len() / 8 > 65536 {
        return None;
    }
    let mut points = Vec::new();
    let mut rects = Vec::new();
    for &[a, b, c, d, e, f, _, _] in entries.as_chunks::<8>().0 {
        let x = u32::from(u16::from_le_bytes([a, b]));
        let y = u32::from(u16::from_le_bytes([c, d]));
        if x >= width as u32 || y >= height as u32 {
            continue;
        }
        match u16::from_le_bytes([e, f]) {
            129 => points.push((y, x)),
            131 | 137 if y == 0 => rects.push([0, x, height as u32, x + 1]),
            _ => {}
        }
    }
    // An empty list would still force consumers onto the opcode path.
    (!points.is_empty() || !rects.is_empty()).then_some(Opcode::FixBadPixelsList { bayer_phase: phase, points, rects })
}

// Both matrices operate on balanced RGB (near-unit row sums). Prefer
// 0x226 when it preserves neutrals: it gives closer normalized RGB to
// the embedded Credo chart previews. Older files carry only 0x106.
// Assume linear sRGB primaries and use the D50-adapted RGB to XYZ transform.
//
// A matrix whose rows each sum to 1 keeps any balanced neutral neutral, so
// it says nothing about which light the multipliers in 0x107 balance for.
// Inverting it alone as the XYZ to camera matrix treats unbalanced camera
// values as balanced, and the as-shot white then lands off the Planckian
// locus by however far the multipliers are from 1. The camera matrix is
// therefore stated for the camera's own values at the as-shot balance:
// the as-shot white is D50, and the returned flag records that it was
// assumed rather than measured.
fn color(dir: &Directory<'_>, wb: Option<[f32; 3]>) -> (ColorData, bool) {
    [0x226, 0x106]
        .into_iter()
        .filter_map(|tag| dir.floats::<9>(tag))
        .filter(|m| m.as_chunks::<3>().0.iter().all(|r| (0.95..1.05).contains(&r.iter().sum::<f32>())))
        .find_map(|m| calibrated_color(m, wb.unwrap_or([1.; 3])))
        .map_or_else(|| (ColorData::default(), false), |c| (c, true))
}

fn calibrated_color(m: [f32; 9], wb: [f32; 3]) -> Option<ColorData> {
    let mut color = ColorData::default();
    let mut rgb = [[0.; 3]; 3];
    for (r, row) in rgb.iter_mut().enumerate() {
        let sum = m[3 * r..3 * r + 3].iter().sum::<f32>();
        for (c, v) in row.iter_mut().enumerate() {
            *v = f64::from(m[r * 3 + c] / sum);
        }
    }
    let xyz = [[0.436075, 0.385065, 0.143080], [0.222505, 0.716879, 0.060617], [0.013932, 0.097105, 0.714173]];
    let mut forward = [[0.; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            forward[r][c] = (0..3).map(|k| xyz[r][k] * rgb[k][c]).sum::<f64>();
        }
    }
    let [[a, b, c], [d, e, f], [g, h, i]] = forward;
    let adj =
        [[e * i - f * h, c * h - b * i, b * f - c * e], [f * g - d * i, a * i - c * g, c * d - a * f], [d * h - e * g, b * g - a * h, a * e - b * d]];
    let det = a * adj[0][0] + b * adj[1][0] + c * adj[2][0];
    if det.abs() > 1e-6 && rgb.iter().flatten().all(|x| x.abs() < 8.) {
        color.illuminant[0] = 23;
        color.forward_matrix[0] = Some(forward);
        // Balanced = multipliers x camera, so camera = balanced / multipliers.
        let mut cm = adj.map(|row| row.map(|v| v / det));
        for (row, k) in cm.iter_mut().zip(wb) {
            *row = row.map(|v| v / f64::from(k));
        }
        color.color_matrix[0] = Some(cm);
        Some(color)
    } else {
        None
    }
}

fn outer_tiff(bytes: &[u8]) -> Result<Tiff> {
    // The Exif MakerNote can encompass the entire RawC (including
    // hundreds of megabytes of samples). Only IFD0 supplies camera tags.
    Ok(Tiff::parse_with(bytes, &ParseOptions { follow_children: false, max_ifds: 1, value_budget: Some(1 << 20), ..Default::default() })?)
}

fn exif_orientation(turns: usize) -> u16 {
    match turns {
        1 => 6,
        2 => 3,
        3 => 8,
        _ => 1,
    }
}
pub(super) fn orientation(bytes: &[u8]) -> Option<u16> {
    Some(exif_orientation(Directory::new(bytes.get(8..)?, 16).ok()?.scalar(0x100).ok()?))
}

pub(super) fn preview(bytes: &[u8]) -> Option<Vec<u8>> {
    let turns = Directory::new(bytes.get(8..)?, 16).ok()?.scalar(0x100).ok()?;
    crate::preview::rgb_preview(&outer_tiff(bytes).ok()?, bytes, turns)
}

pub(crate) fn decode(bytes: &[u8], mode: Mode, limits: &Limits) -> Result<RawImage> {
    let dir = Directory::new(bytes.get(8..).ok_or_else(corrupt)?, 16)?;
    let width = dir.scalar(0x108)?;
    let height = dir.scalar(0x109)?;
    if width == 0 || height == 0 || width > 65536 || height > 65536 || width > limits.samples() / height {
        return Err(RawError::Limit("IIQ image dimensions"));
    }
    let x = dir.scalar(0x10a)?;
    let y = dir.scalar(0x10b)?;
    let w = dir.scalar(0x10c)?;
    let h = dir.scalar(0x10d)?;
    if w == 0 || h == 0 || x > width || y > height || w > width - x || h > height - y {
        return Err(corrupt());
    }
    let tiff = outer_tiff(bytes)?;
    let format = dir.scalar(0x10e)?;

    // Clip in the same scale as the expanded samples.
    let white = match format {
        3 | 6 => 16383 << 2,
        5 => 255 * 255,
        _ => 65535,
    };

    let (black, source) = if dir.entry(0x21d).is_some() { (dir.scalar(0x21d)?, LevelSource::Metadata) } else { (0, LevelSource::Fallback) };
    if black >= white {
        return Err(corrupt());
    }
    let orientation = Orientation::from_exif(exif_orientation(dir.scalar(0x100)?));
    let mut samples = pixels(&dir, width, height, format, mode)?;
    correct(&dir, width, height, &mut samples, (black as u16, white as u16), (x, y))?;
    let wb_multipliers = dir.floats::<3>(0x107).filter(|v| v.iter().all(|x| (0.01..100.).contains(x))).map(|v| v.map(|x| x / v[1]));
    let (color, assumed_white) = color(&dir, wb_multipliers);
    // RGGB starts at the active origin, including on sensors with odd margins.
    let phase = ((y % 2) * 2 + x % 2) as u32;
    let cfa = Cfa::bayer_static("RGGB").shifted(x % 2, y % 2);
    let mut opcodes = OpcodeLists::default();
    opcodes.list1.extend(defects(&dir, width, height, phase));
    let image = RawImage {
        format: RawFormat::Iiq,
        width,
        height,
        cpp: 1,
        data: RawData::U16(samples),
        bits: 16,
        cfa: Some(cfa),
        black: BlackLevel::uniform(black as f32),
        white: vec![white as f32],
        active_area: Rect::new(x, y, w, h),
        crop: Rect::new(0, 0, w, h),
        orientation,
        color,
        wb_multipliers,
        linearized: false,
        linearization_table: None,
        pixel_aspect: 1.,
        opcodes,
        camera: tiff.ifds.first().map(Camera::from_ifd0).unwrap_or_default(),
        cinema: Default::default(),
        lens_metadata: Default::default(),
        level_sources: LevelSources { black: source, white: LevelSource::Fallback },
        notices: RawNotices { assumed_white, ..Default::default() },
    };
    image.validate_for(mode)?;
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    // A minimal TIFF IFD and an independently addressed RawC directory.
    // Keep every offset relative to the start of RawC.
    fn file(format: u32, payload: &[u8]) -> Vec<u8> {
        let mut base = b"IIIICwaR".to_vec();
        base.extend(12u32.to_le_bytes());
        let entries = [
            (0x100, 4, 1),
            (0x108, 4, 4),
            (0x109, 4, 2),
            (0x10a, 4, 1),
            (0x10b, 4, 0),
            (0x10c, 4, 2),
            (0x10d, 4, 2),
            (0x10e, 4, format),
            (0x10f, payload.len() as u32, 512),
            (0x21c, 8, 320),
            (0x21d, 4, 1024),
            (0x222, 4, 2),
            (0x223, 8, 328),
            (0x224, 4, 1),
            (0x225, 16, 336),
            (0x106, 36, 352),
            (0x107, 12, 388),
            (0x110, 48, 400),
        ];
        base.extend((entries.len() as u32).to_le_bytes());
        base.extend([0; 4]);
        for (tag, size, value) in entries {
            base.extend([tag, 4, size, value].into_iter().flat_map(u32::to_le_bytes));
        }
        base.resize(320, 0);
        base.extend([12, 0].into_iter().flat_map(u32::to_le_bytes));
        base.extend([1, -1, 2, -2, 3, -3, 3, -3, 3, -3, 3, -3].into_iter().flat_map(i16::to_le_bytes));
        base.extend([1.2, -0.2, 0., 0., 1., 0., 0., -0.1, 1.1, 4., 2., 3.].into_iter().flat_map(f32::to_le_bytes));
        base.extend(b"IIII");
        base.extend([1, 12, 1, 0, 0x400, 16, 32].into_iter().flat_map(u32::to_le_bytes));
        base.extend([1, 1, 129, 0, 2, 0, 131, 0].into_iter().flat_map(u16::to_le_bytes));
        base.resize(512, 0);
        base.extend(payload);
        let mut bytes = b"II*\0".to_vec();
        bytes.extend((base.len() as u32 + 8).to_le_bytes());
        bytes.extend(base);
        bytes.extend([1, 274, 3, 1, 0, 1, 0, 0, 0].into_iter().flat_map(u16::to_le_bytes));
        bytes
    }

    #[test]
    fn defect_table_without_usable_records_adds_no_opcode() {
        let mut b = file(0, &[0; 16]);
        // Move the point out of bounds and give the column an unknown kind.
        b[8 + 400 + 32..8 + 400 + 34].copy_from_slice(&4u16.to_le_bytes());
        b[8 + 400 + 44..8 + 400 + 46].copy_from_slice(&7u16.to_le_bytes());
        assert!(crate::decode(&b).unwrap().opcodes.list1.is_empty());
    }

    #[test]
    fn mosaic_beyond_address_space_is_a_limit_error() {
        // On 32-bit, 2^30 u16 samples exceed isize::MAX bytes. Exercise
        // the same overflow here with a count that does so on 64-bit.
        assert!(matches!(zeroed(isize::MAX as usize / 2 + 1), Err(RawError::Limit(_))));
        assert_eq!(zeroed(3).unwrap(), [0; 3]);
    }

    #[test]
    fn one_word_row_index_is_still_offset_backed() {
        let mut b = file(8, &vec![0; 256 * 1024]);
        b[28 + 9 * 16 + 8..28 + 10 * 16].copy_from_slice(&[4u32, 512 + 128 * 1024].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>());
        assert!(sensor_range(&b).is_none());
    }

    #[test]
    fn singular_preferred_matrix_falls_back_to_valid_matrix() {
        let mut b = file(0, &[0; 16]);
        let expected = crate::decode(&b).unwrap().color.forward_matrix;
        b[28 + 17 * 16..28 + 18 * 16].copy_from_slice(&[0x226u32, 4, 36, 400].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>());
        b[408..444].copy_from_slice(&[1f32, 0., 0.].repeat(3).into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>());
        assert_eq!(crate::decode(&b).unwrap().color.forward_matrix, expected);
    }

    // A back report: 0x226 and 0x106 with no red-blue terms and rows summing
    // to 1, and tungsten multipliers. The white the camera matrix gives for
    // the file's own multipliers was far off the locus (5211 K, tint +279).
    #[test]
    fn balanced_matrix_places_the_as_shot_white_at_its_reference_white() {
        let mut b = file(0, &[0; 16]);
        let floats = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>();
        b[360..396].copy_from_slice(&floats(&[1.28, -0.28, 0., -0.05, 1.18, -0.13, 0., -0.25, 1.25]));
        b[396..408].copy_from_slice(&floats(&[1.8205, 1., 2.5653]));
        b[28 + 17 * 16..28 + 18 * 16].copy_from_slice(&[0x226u32, 4, 36, 400].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>());
        b[408..444].copy_from_slice(&floats(&[1.95, -0.95, 0., -0.25, 1.75, -0.5, 0., -0.95, 1.95]));
        let image = crate::decode(&b).unwrap();
        let wb = image.wb_multipliers.unwrap();
        let cm = image.color.color_matrix[0].unwrap();
        let fm = image.color.forward_matrix[0].unwrap();
        // XYZ of the camera's neutral (1 / multipliers) through the inverse of the camera matrix.
        let [[a, b, c], [d, e, f], [g, h, i]] = cm;
        let adj = [
            [e * i - f * h, c * h - b * i, b * f - c * e],
            [f * g - d * i, a * i - c * g, c * d - a * f],
            [d * h - e * g, b * g - a * h, a * e - b * d],
        ];
        let det = a * adj[0][0] + b * adj[1][0] + c * adj[2][0];
        let neutral = wb.map(|k| 1. / f64::from(k));
        let white = adj.map(|row| (0..3).map(|k| row[k] * neutral[k]).sum::<f64>() / det);
        let reference = fm.map(|row| row.iter().sum::<f64>());
        let xy = |v: [f64; 3]| [v[0] / v.iter().sum::<f64>(), v[1] / v.iter().sum::<f64>()];
        let (got, want) = (xy(white), xy(reference));
        assert!((got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6, "{got:?} vs {want:?}");
        assert!(image.notices.assumed_white);
        // Without a matrix that keeps neutrals, none is stated and nothing is assumed.
        let mut b = file(0, &[0; 16]);
        b[360..396].copy_from_slice(&floats(&[2., 0., 0., 0., 1., 0., 0., 0., 1.]));
        let image = crate::decode(&b).unwrap();
        assert!(image.color.color_matrix[0].is_none() && !image.notices.assumed_white);
    }

    #[test]
    fn rawc_geometry_split_black_and_calibration_survive_probe() {
        let b = file(0, &[2000u16.to_le_bytes(); 8].concat());
        let image = crate::decode(&b).unwrap();
        assert_eq!(image.info(), crate::probe_info(&b).unwrap());
        assert_eq!(image.data, RawData::U16(vec![1996, 1996, 1998, 1998, 2001, 2001, 2005, 2005]));
        assert_eq!(image.black.mean(), 1024.);
        assert_eq!(image.active_area, Rect::new(1, 0, 2, 2));
        assert_eq!(image.cfa.unwrap().color_at(1, 0), 0);
        assert_eq!(image.wb_multipliers, Some([2., 1., 1.5]));
        let f = image.color.forward_matrix[0].unwrap();
        let m = image.color.color_matrix[0].unwrap();
        // The camera matrix undoes the forward matrix and then the multipliers.
        let wb = image.wb_multipliers.unwrap();
        for (r, (row, k)) in m.iter().zip(wb).enumerate() {
            for (c, _) in f.iter().enumerate() {
                let product = row.iter().zip(&f).map(|(v, fr)| v * fr[c]).sum::<f64>() * f64::from(k);
                assert!((product - f64::from(r == c)).abs() < 1e-6);
            }
        }
        assert!(matches!(&image.opcodes.list1[..],[Opcode::FixBadPixelsList{points,rects,..}] if points==&[(1,1)] && rects==&[[0,2,2,3]]));
    }

    #[test]
    fn rows_are_placed_by_index_and_bounded_by_their_own_trailer() {
        let mut words = [0x20002000, 0x20002000, 12, 0x10001000, 0x10001000, 12];
        let bytes = |w: [u32; 6]| file(8, &w.into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>());
        let image = crate::decode(&bytes(words)).unwrap();
        assert_eq!(image.data, RawData::U16(vec![4092, 4092, 4094, 4094, 8193, 8193, 8197, 8197]));
        words[2] = 16;
        assert!(crate::decode(&bytes(words)).is_err());
    }

    fn pack(mut s: String) -> Vec<u8> {
        while !s.len().is_multiple_of(32) {
            s.push('0');
        }

        s.as_bytes().chunks(32).flat_map(|w| u32::from_str_radix(std::str::from_utf8(w).unwrap(), 2).unwrap().to_le_bytes()).collect()
    }

    #[test]
    fn sv2_literals_shared_precision_and_independent_ranges() {
        let mut s = String::from("0000000000000011");
        // Both lanes literal, followed by a delta group with ranges
        // five and four and three bits of precision.
        s.push_str("00000000000000011");
        for _ in 0..4 {
            s.push_str("0000000110010000000011001000");
        }
        s.push_str("0011000101");
        for _ in 0..4 {
            s.push_str("101011");
        }
        // Raise even range, keep odd range. At precision five the
        // latter carries padding and must not drift.
        s.push_str("1110001");
        for _ in 0..4 {
            s.push_str("1000100000");
        }
        s.push_str("0000000000000100000000000010");
        let src = pack(s);
        let mut out = [0; 26];
        unpack(&src, &mut out, 6).unwrap();
        assert_eq!(out[6..10], [400, 800, 420, 796]);
        assert_eq!(out[14..18], [480, 784, 492, 784]);
        assert_eq!(out[22..], [528, 784, 4, 8]);
        assert!(unpack(&src[..src.len() - 4], &mut out, 6).is_err());
    }

    #[test]
    fn alternating_predictors_and_width_reuse_cross_word_boundaries() {
        // 0010 = six bits, 011 = seven bits. Then retain both widths.
        let mut s = String::from("0010011");
        for _ in 0..4 {
            s.push_str("1000001000001");
        }
        s.push_str("11");
        for _ in 0..4 {
            s.push_str("0111110111111");
        }
        let src = pack(s);
        let mut out = [0; 16];
        unpack(&src, &mut out, 3).unwrap();
        assert_eq!(out, [4, 8, 8, 16, 12, 24, 16, 32, 16, 32, 16, 32, 16, 32, 16, 32]);
        unpack(&src, &mut out, 5).unwrap();
        assert_eq!(out[14..], [16, 64]);
        assert!(unpack(&src[..12], &mut out, 3).is_err());
        assert!(unpack(&[255; 16], &mut out, 3).is_err());
    }

    #[test]
    fn limits_and_truncated_private_ranges_fail_before_decode() {
        let mut b = file(0, &[0; 16]);
        let limits = Limits { max_samples: 7, ..Default::default() };
        assert!(matches!(crate::probe_info_with(&b, &limits), Err(RawError::Limit(_))));
        assert!(crate::decode(&file(0, &[0; 15])).is_err());
        b[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(crate::decode(&b).is_err());
    }

    #[test]
    fn header_rejects_duplicate_or_out_of_bounds_row_offsets() {
        let mut bytes = file(8, &[0; 24]);
        for off in [0u32, 8, 13, 24, u32::MAX] {
            bytes[328..332].copy_from_slice(&off.to_le_bytes());
            assert!(crate::probe_info(&bytes).is_err(), "row offset {off}");
        }
    }

    #[test]
    fn rejects_out_of_range_codes_instead_of_wrapping_the_tone_curve() {
        for (format, value) in [(5, 256u16), (3, 16384)] {
            let mut out = [0; 8];
            let src = pack(format!("000000000000{value:016b}{}", "0".repeat(112)));
            assert!(unpack(&src, &mut out, format).is_err());
        }
    }

    #[test]
    fn s_literals_can_include_linear_monitor_words() {
        let mut out = [0; 2];
        unpack(&0x00200100u32.to_le_bytes(), &mut out, 5).unwrap();
        assert_eq!(out, [1024, 1024]);
    }

    #[test]
    fn rawc_header_plan_skips_the_mosaic_even_inside_an_exif_note() {
        let mut b = file(0, &vec![0; 512 * 1024]);
        let end = b.len();
        let ifd = word(&b[4..]).unwrap();
        b[ifd..ifd + 2].copy_from_slice(&2u16.to_le_bytes());
        b.truncate(end - 4);
        b.extend([34665u16, 4, 1, 0].into_iter().flat_map(u16::to_le_bytes));
        b.extend(((end + 12) as u32).to_le_bytes());
        b.extend([0; 4]);
        b.extend([1u16, 37500, 7].into_iter().flat_map(u16::to_le_bytes));
        b.extend([512 * 1024u32, 8, 0].into_iter().flat_map(u32::to_le_bytes));
        let (plan, buf, loaded) = crate::sparse::tests::run(&b, 32, 0xcc);
        assert!(matches!(plan, crate::sparse::HeaderPlan::Ready));
        assert!(!loaded.contains(0, b.len() as u64));
        assert_eq!(crate::probe_info(&buf).unwrap(), crate::probe_info(&b).unwrap());
    }

    #[test]
    fn two_tap_response_is_applied_above_the_pedestal_after_black_trims() {
        // Uniform target. The right amplifier needs 0.95 times the signal.
        let mut b = file(0, &[1978u16, 1978, 2026, 2026, 1973, 1973, 2019, 2019].into_iter().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
        b[8 + 400 + 20..8 + 400 + 32].copy_from_slice(&[0x419u32, 36, 32].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>());
        b[8 + 400 + 32..8 + 400 + 68].copy_from_slice(
            &[f32::from_bits(84297), 0., 0., -0.05, -0.05, 0., 0., 0., 25.].into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>(),
        );
        b[8 + 20 + 17 * 16 + 8..8 + 20 + 17 * 16 + 12].copy_from_slice(&68u32.to_le_bytes());
        let raw = crate::decode(&b).unwrap();
        assert_eq!(raw.data, RawData::U16(vec![1974; 8]));
        b[520 + 4..520 + 6].copy_from_slice(&65000u16.to_le_bytes());
        b[8 + 328 + 2..8 + 328 + 4].copy_from_slice(&(-1003i16).to_le_bytes());
        let raw = crate::decode(&b).unwrap();
        assert_eq!(raw.data.get(2), 62751.);
    }

    #[test]
    fn samples_clipped_in_the_file_stay_clipped_after_trims_and_a_two_tap_gain() {
        // As above, with a clipped sample on each side of the split. The left
        // one only loses its black trims, the right one also gets 0.95 times.
        let payload = |clipped: bool| {
            let top = if clipped { 65535 } else { 1978 };
            [top, 1978, top, 2026, 1973, 1973, 2019, 2019].into_iter().flat_map(u16::to_le_bytes).collect::<Vec<_>>()
        };
        let decode = |clipped| {
            let mut b = file(0, &payload(clipped));
            b[8 + 400 + 20..8 + 400 + 32].copy_from_slice(&[0x419u32, 36, 32].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>());
            b[8 + 400 + 32..8 + 400 + 68].copy_from_slice(
                &[f32::from_bits(84297), 0., 0., -0.05, -0.05, 0., 0., 0., 25.].into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>(),
            );
            b[8 + 20 + 17 * 16 + 8..8 + 20 + 17 * 16 + 12].copy_from_slice(&68u32.to_le_bytes());
            crate::decode(&b).unwrap()
        };
        let (raw, reference) = (decode(true), decode(false));
        let white = raw.white_at(0);
        assert!(raw.data.get(0) >= white && raw.data.get(2) >= white, "{:?}", raw.data);
        for i in [1, 3, 4, 5, 6, 7] {
            assert!(reference.data.get(i) < white);
            assert_eq!(raw.data.get(i), reference.data.get(i), "sample {i}");
        }
        // Without a response record, the trims alone are applied.
        let (raw, reference) = (crate::decode(&file(0, &payload(true))).unwrap(), crate::decode(&file(0, &payload(false))).unwrap());
        assert!(raw.data.get(0) >= white && raw.data.get(2) >= white, "{:?}", raw.data);
        for i in [1, 3, 4, 5, 6, 7] {
            assert_eq!(raw.data.get(i), reference.data.get(i), "sample {i}");
        }
    }

    #[test]
    fn upright_rgb_preview_returns_in_sensor_order() {
        let mut b = file(0, &[0; 16]);
        let at = word(&b[4..]).unwrap();
        b.truncate(at);
        let start = at as u32 + 2 + 7 * 12 + 4;
        b.extend(7u16.to_le_bytes());
        for (tag, value) in [(256u16, 2), (257, 1), (258, 8), (262, 2), (273, start), (277, 3), (279, 6)] {
            b.extend([tag, 4, 1, 0].into_iter().flat_map(u16::to_le_bytes));
            b.extend(value.to_le_bytes());
        }
        b.extend([0; 4]);
        b.extend([1, 2, 3, 4, 5, 6]);
        let result = crate::embedded_preview(&b).unwrap();
        let t = Tiff::parse(&result).unwrap();
        let info = t.ifds[0].image().unwrap();
        assert_eq!((info.width, info.height), (1, 2));
        let chunk = info.single_chunk(result.len() as u64).unwrap();
        assert_eq!(craft_tiff::image::chunk_bytes(&result, &chunk).unwrap(), [4, 5, 6, 1, 2, 3]);
        assert!(crate::embedded_jpeg_preview(&b).is_none());
        b[28 + 7 * 16 + 12..28 + 8 * 16].copy_from_slice(&9u32.to_le_bytes());
        assert_eq!(crate::embedded_preview(&b), Some(result));
        assert_eq!(crate::orientation(&b), Some(6));
        let mut mixed = b.clone();
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xc0, 0, 11, 8, 0, 120, 0, 160, 1, 1, 17, 0];
        jpeg.extend([0x55; 1200]);
        jpeg.extend([0xff, 0xd9]);
        let off = mixed.len() as u32;
        mixed[at + 2 + 7 * 12..at + 6 + 7 * 12].copy_from_slice(&off.to_le_bytes());
        mixed.extend(1u16.to_le_bytes());
        mixed.extend([46u16, 7].into_iter().flat_map(u16::to_le_bytes));
        mixed.extend([jpeg.len() as u32, off + 18, 0].into_iter().flat_map(u32::to_le_bytes));
        mixed.extend(&jpeg);
        assert_eq!(crate::embedded_preview_covering(&mixed, 100).as_deref().map(<[u8]>::len), Some(jpeg.len()));
        assert_eq!(crate::embedded_preview_covering(&mixed, 200), crate::embedded_preview(&mixed));
        b.pop();
        assert!(crate::embedded_preview(&b).is_none());
    }

    #[test]
    fn hostile_rawc_ranges_and_every_truncation_are_bounded() {
        let good = file(0, &[0; 16]);
        for n in 0..good.len() - 18 {
            assert!(crate::decode(&good[..n]).is_err());
        }
        let limits = Limits { max_samples: 8, ..Default::default() };
        // Exercise the TIFF pointer, directory count, and every RawC
        // size and offset, including the embedded calibration directory.
        for at in [4, 16, 20, 416, 420, 436, 440].into_iter().chain((0..18).flat_map(|i| [36 + 16 * i, 40 + 16 * i])) {
            for v in [0u32, 1, 65536, u32::MAX - 1, u32::MAX] {
                let mut b = good.clone();
                b[at..at + 4].copy_from_slice(&v.to_le_bytes());
                if let Ok(raw) = crate::decode_with(&b, &limits) {
                    assert!(raw.data.len() <= limits.max_samples);
                    assert_eq!(raw.info(), crate::probe_info_with(&b, &limits).unwrap());
                }
            }
        }
    }
}
