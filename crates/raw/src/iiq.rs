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
//! Only black trims and sensor defects are interpreted here. The
//! remaining factory calibration records are not applied.
//! See also DNG 1.7 ch. 7 for the representation of sensor defects.
use crate::{
    BlackLevel, Camera, Cfa, ColorData, LevelSource, LevelSources, Limits, Mode, Opcode, OpcodeLists, Orientation, RawData, RawError, RawFormat,
    RawImage, Rect, Result,
};
use craft_tiff::Tiff;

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
        let e = self.entry(tag).ok_or_else(corrupt)?;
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
        // Even and odd sites have independent predictors. A partial group
        // at the right edge is always literal, without a width prefix.
        for n in &mut widths {
            *n = if group.len() == 8 { bits.width(*n)? } else { 14 };
        }
        for (j, sample) in group.iter_mut().enumerate() {
            let k = j % 2;
            let n = widths[k];
            let code = if n == 14 { bits.take(16)? } else { last[k] + bits.take(n)? + 1 - (1 << (n - 1)) };
            if !(0..=65535).contains(&code) {
                return Err(RawError::Corrupt("IIQ predictor outside range".into()));
            }
            last[k] = code;
            // L records 14-bit samples, 8 records full 16-bit samples.
            // S compands the low codes: black 1024 is near 32, midscale near 180.
            *sample = match format {
                8 => code as u16,
                5 if code < 256 => (code * code) as u16,
                _ => (code as u16).saturating_mul(4),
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
    let min_bits = if format == 6 { 3 } else { 5 };
    if offsets.len() != height * 4 || (src.len() as u64) * 8 < count as u64 * min_bits {
        return Err(corrupt());
    }
    if mode == Mode::Header {
        return Ok(Vec::new());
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
    for pair in order.windows(2) {
        let start = pair[0].0;
        let record = src.get(start..pair[1].0).ok_or_else(corrupt)?;
        let (payload, trailer) = record.split_last_chunk::<4>().ok_or_else(corrupt)?;
        if word(trailer)? != record.len() || !payload.len().is_multiple_of(4) || (payload.len() as u64) * 8 < width as u64 * min_bits {
            return Err(corrupt());
        }
    }
    let mut out = vec![0; count];
    for pair in order.windows(2) {
        let (start, y) = pair[0];
        let payload = &src[start..pair[1].0 - 4];
        unpack(payload, &mut out[y * width..][..width], format)?;
    }
    Ok(out)
}

// Each row has left/right black offsets and each column has top/bottom
// offsets. BlackLevel's separable deltas cannot express a split, so remove
// only these signed offsets, leaving the common pedestal in the samples.
fn correct_black(dir: &Directory<'_>, width: usize, height: usize, data: &mut [u16]) -> Result<()> {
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
    if rows.is_empty() && cols.is_empty() {
        return Ok(());
    }
    let delta = |p: Option<&[u8; 4]>, second: bool| -> i32 {
        let [a, b, c, d] = p.copied().unwrap_or_default();
        i16::from_le_bytes(if second { [c, d] } else { [a, b] }) as i32
    };
    for (y, line) in data.chunks_exact_mut(width).enumerate() {
        for (x, v) in line.iter_mut().enumerate() {
            let offset = delta(rows.get(y), x >= mx) + delta(cols.get(x), y >= my);
            *v = (*v as i32 - offset).clamp(0, 65535) as u16;
        }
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
    Some(Opcode::FixBadPixelsList { bayer_phase: phase, points, rects })
}

// Both matrices operate on balanced RGB (near-unit row sums). Prefer
// 0x226 when it preserves neutrals: it gives closer normalized RGB to
// the embedded Credo chart previews. Older files carry only 0x106.
// Assume linear sRGB primaries and use the D50-adapted RGB to XYZ transform.
fn color(dir: &Directory<'_>) -> ColorData {
    let mut color = ColorData::default();
    let Some(m) = [0x226, 0x106]
        .into_iter()
        .filter_map(|tag| dir.floats::<9>(tag))
        .find(|m| m.as_chunks::<3>().0.iter().all(|r| (0.95..1.05).contains(&r.iter().sum::<f32>())))
    else {
        return color;
    };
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
        color.color_matrix[0] = Some(adj.map(|row| row.map(|v| v / det)));
    }
    color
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
    let tiff = Tiff::parse(bytes)?;
    let format = dir.scalar(0x10e)?;
    let mut samples = pixels(&dir, width, height, format, mode)?;
    // Clip in the same scale as the expanded samples.
    let white = match format {
        3 | 6 => 16383 << 2,
        5 => 255 * 255,
        _ => 65535,
    };
    correct_black(&dir, width, height, &mut samples)?;
    let (black, source) = if dir.entry(0x21d).is_some() { (dir.scalar(0x21d)?, LevelSource::Metadata) } else { (0, LevelSource::Fallback) };
    if black >= white {
        return Err(corrupt());
    }
    let wb_multipliers = dir.floats::<3>(0x107).filter(|v| v.iter().all(|x| (0.01..100.).contains(x))).map(|v| v.map(|x| x / v[1]));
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
        orientation: Orientation::from_exif(match dir.scalar(0x100)? {
            1 => 6,
            2 => 3,
            3 => 8,
            _ => 1,
        }),
        color: color(&dir),
        wb_multipliers,
        linearized: false,
        linearization_table: None,
        pixel_aspect: 1.,
        opcodes,
        camera: tiff.ifds.first().map(Camera::from_ifd0).unwrap_or_default(),
        cinema: Default::default(),
        lens_metadata: Default::default(),
        level_sources: LevelSources { black: source, white: LevelSource::Fallback },
        notices: Default::default(),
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
        for (r, row) in f.iter().enumerate() {
            for (c, _) in m.iter().enumerate() {
                let product = (0..3).map(|i| row[i] * m[i][c]).sum::<f64>();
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
}
