//! Pre-IFD RAF. Record names from the public ExifTool FujiFilm RAF tag list.
//! Storage, colour phases and shifts measured against embedded JPEGs in
//! CC0 raw.pixls.us files: 1373/1642/1970/2726/3495 (rows), 1964/2634/
//! 3122/4068/5549 (lines), 3562/2574 (columns), 1769/3425 (Bayer).
//! Use the header's primary block only. A second directory and exposure
//! can follow (e.g. 1964, 2634 and 3425); no HDR merge here.
//! 0100 describes storage, 0121 the image, 0110/0111 the crop. For SuperCCD
//! both image rectangles count pairs of picture lines vertically.

use super::{CROP_TOP_LEFT, CROPPED_SIZE, Header, be32, camera_and_orientation, pair, record};
use crate::{BlackLevel, Cfa, ColorData, LevelSource, LevelSources, Limits, Mode, RawData, RawError, RawFormat, RawImage, Rect, Result};
use rayon::prelude::*;

#[derive(Clone, Copy)]
enum Layout {
    Bayer,
    Rows,
    Lines,
    Columns { band_width: usize },
}

fn corrupt() -> RawError {
    RawError::Corrupt("inconsistent legacy RAF geometry".into())
}

struct Grid {
    layout: Layout,
    width: usize,
    height: usize,
    active: Rect,
}

// The shared header reader accepts a prefix for preview extraction. A
// sensor decode needs the complete record directory and disjoint blocks.
// Return the first block offset, which bounds any header extensions even
// in a file whose preview pointer has been cleared.
fn header_end(bytes: &[u8], h: &Header) -> Result<usize> {
    let block = |at| {
        let start = be32(bytes, at)?;
        let size = be32(bytes, at + 4)?;
        let end = start.checked_add(size)?;
        (start >= 108 && end <= bytes.len()).then_some(start..end)
    };
    let dir = block(92).ok_or_else(corrupt)?;
    let raw = block(100).ok_or_else(corrupt)?;
    if dir.end > raw.start && raw.end > dir.start || be32(&bytes[dir.clone()], 0) != Some(h.records.len()) {
        return Err(corrupt());
    }
    let first = dir.start.min(raw.start);
    if be32(bytes, 84) == Some(0) || be32(bytes, 88) == Some(0) {
        return Ok(first);
    }
    let jpeg = block(84).ok_or_else(corrupt)?;
    if jpeg.end > dir.start && dir.end > jpeg.start || jpeg.end > raw.start && raw.end > jpeg.start {
        return Err(corrupt());
    }
    Ok(first.min(jpeg.start))
}

// The original header ends at 108. Extended headers give the stride and
// band size in bytes (GX680: 1376 and 5305856). A cleared pointer may leave
// the original JPEG at 108 or zero padding before the directory. A nonempty
// extension must supply both stride and length, even without a preview.
// One that ends before the band length is truncated, not absent.
fn band_width(bytes: &[u8], header_size: usize, rows: usize, cols: usize) -> Result<usize> {
    let extension = bytes.get(108..header_size.min(120)).unwrap_or_default();
    if extension.starts_with(&[0xff, 0xd8]) || extension.iter().all(|&v| v == 0) {
        return Ok(cols);
    }
    if header_size < 120 {
        return Err(corrupt());
    }
    let stride = be32(bytes, 112).ok_or_else(corrupt)?;
    if stride == 0 || !stride.is_multiple_of(2) || !(2 * cols).is_multiple_of(stride) || stride.checked_mul(rows) != be32(bytes, 116) {
        return Err(corrupt());
    }
    Ok(stride / 2)
}

impl Grid {
    fn parse(bytes: &[u8], h: &Header, rows: usize, cols: usize) -> Result<Self> {
        let header_size = header_end(bytes, h)?;
        let (ih, iw) = pair(h, 0x121).ok_or_else(corrupt)?;
        let (top, left) = pair(h, CROP_TOP_LEFT).ok_or_else(corrupt)?;
        let (ch, cw) = pair(h, CROPPED_SIZE).ok_or_else(corrupt)?;
        let fits = |w, h| iw <= w && ih * 2 <= h;
        let lines = fits(cols, 2 * rows);
        let columns = fits(2 * rows, cols);
        let (layout, width, height, scale) = match record(h, 0x130) {
            // Both orders start with a red site, as measured against the preview.
            Some([8, 9, 11, 10] | [10, 11, 9, 8]) => (Layout::Bayer, cols, rows, 1),
            Some([0x80, 0x81, 0x82, 0x83] | [0x83, 0x82, 0x81, 0x80]) => (Layout::Rows, 2 * cols, rows, 2),
            Some([1, 2, 1, 0]) if lines => (Layout::Lines, cols, 2 * rows, 2),
            // The S3 Pro (lines) shares this order with the S2 Pro and GX680
            // (columns). Record 0x0120 holds half the margin around the 0x0121
            // image within the readout frame: S3 Pro 2,32 in 1444 by 4352,
            // S2 Pro 16,48 in 2944 by 4384. Use it when both frames fit.
            Some([0, 1, 2, 1]) if lines || columns => {
                let offset = pair(h, 0x120);
                let centred = |w: usize, h: usize| offset.is_some_and(|(t, l)| 2 * t + ih == h / 2 && 2 * l + iw == w);
                let transposed = match (lines, columns) {
                    (true, true) => match (centred(cols, 2 * rows), centred(2 * rows, cols)) {
                        (true, false) => false,
                        (false, true) => true,
                        _ => return Err(RawError::Unsupported("ambiguous legacy RAF readout".into())),
                    },
                    _ => columns,
                };
                if transposed {
                    (Layout::Columns { band_width: band_width(bytes, header_size, rows, cols)? }, 2 * rows, cols, 2)
                } else {
                    (Layout::Lines, cols, 2 * rows, 2)
                }
            }
            _ => return Err(RawError::Unsupported("unknown legacy RAF layout".into())),
        };
        if width < 4
            || height < 4
            || width % 2 != 0
            || height % 2 != 0
            || cw == 0
            || ch == 0
            || cw > iw
            || ch > ih
            || iw > width
            || ih * scale > height
            || left + cw > width
            || (top + ch) * scale > height
        {
            return Err(corrupt());
        }
        Ok(Self { layout, width, height, active: Rect::new(left, top * scale, cw, ch * scale) })
    }
}

fn four(h: &Header, tag: u16) -> Option<[f32; 4]> {
    let d = record(h, tag)?.get(..8)?;
    Some(std::array::from_fn(|i| u16::from_be_bytes([d[2 * i], d[2 * i + 1]]) as f32))
}

/// At most this many samples reach the shared white histogram unthinned.
const WHITE_SAMPLES: usize = 2_000_000;

pub(super) fn decode(bytes: &[u8], h: &Header, raw: &[u8], mode: Mode, limits: &Limits) -> Result<RawImage> {
    let (rows, cols) = pair(h, 0x100).ok_or_else(corrupt)?;
    let n = rows * cols;
    if n.checked_mul(2) != Some(raw.len()) {
        return Err(corrupt());
    }
    let grid = Grid::parse(bytes, h, rows, cols)?;
    let Grid { width, height, active, layout } = grid;
    let bayer = matches!(layout, Layout::Bayer);
    let cpp = if bayer { 1 } else { 3 };
    if n > limits.samples() || width.checked_mul(height).and_then(|p| p.checked_mul(cpp)).is_none_or(|p| p > limits.samples()) {
        return Err(RawError::Limit("legacy RAF too large"));
    }
    // The transposed readouts use 12-bit big-endian words. All other
    // arrangements use 14-bit little-endian words, with occasional 0xffff
    // padding outside the crop. A maximum-value endian test fails on these.
    let (bits, order) = if matches!(layout, Layout::Columns { .. }) { (12, craft_tiff::ByteOrder::Big) } else { (14, craft_tiff::ByteOrder::Little) };
    let mut samples = Vec::new();
    if mode == Mode::Full {
        samples.resize(n, 0);
        crate::unpack::read_u16s(raw, order, &mut samples);
    }
    // Sample measured sites only, with the odd row step used by active_rows.
    // The shared histogram would keep every second sample of a larger set,
    // the same column phase in every row. Thin each row by an odd number of
    // sites instead, so Bayer columns and diagonal red and blue alternate.
    let mut measured = Vec::new();
    if mode == Mode::Full {
        let phase = usize::from(matches!(layout, Layout::Columns { .. }));
        let row_step = (active.height / 512).max(1) | 1;
        let site_step = if bayer { 1 } else { 2 };
        let budget = active.height.div_ceil(row_step) * active.width.div_ceil(site_step);
        let thin = budget.div_ceil(WHITE_SAMPLES).max(1) | 1;
        for y in (active.y..active.y + active.height).step_by(row_step) {
            let first = active.x + if bayer { 0 } else { (active.x ^ y ^ phase) & 1 };
            for x in (first..active.x + active.width).step_by(site_step * thin) {
                measured.push(samples[grid.index(x, y)]);
            }
        }
    }
    let (white, white_source) = crate::shared::white_from_data_sourced(&measured, bits);
    drop(measured);
    let offsets = four(h, 0x4000).filter(|o| o.iter().all(|&v| v < white));
    if !bayer
        && mode == Mode::Full
        && let Some([g, _, g2, _]) = offsets
        && g != g2
    {
        grid.align_greens(&mut samples, g < g2, (g - g2).abs() as u16, white as u16);
    }
    let data = if bayer || mode != Mode::Full { samples } else { grid.interpolate(&samples) };
    let wb = four(h, 0x2ff0).and_then(|[g, r, _, b]| (g > 0. && r > 0. && b > 0.).then(|| [r / g, 1., b / g]));
    let (black, black_source) = match offsets {
        Some([g, r, g2, b]) => {
            let levels = if bayer {
                let phase = 2 * (active.y % 2) + active.x % 2;
                BlackLevel { repeat_rows: 2, repeat_cols: 2, values: (0..4).map(|i| [r, g, g2, b][i ^ phase]).collect(), ..Default::default() }
            } else {
                // Both green phases now sit on the higher pedestal.
                BlackLevel { values: vec![r, g.max(g2), b], ..Default::default() }
            };
            (levels, LevelSource::Metadata)
        }
        _ => (BlackLevel::uniform(0.), LevelSource::Fallback),
    };
    let (camera, orientation) = camera_and_orientation(bytes, h);
    let image = RawImage {
        format: RawFormat::Raf,
        width,
        height,
        cpp,
        data: RawData::U16(data),
        bits,
        cfa: bayer.then(|| Cfa::bayer_static("RGGB")),
        black,
        white: vec![white],
        active_area: active,
        crop: Rect::new(0, 0, active.width, active.height),
        orientation,
        camera,
        color: ColorData { baseline_exposure: super::baseline_exposure(h), ..Default::default() },
        wb_multipliers: wb,
        linearized: false,
        linearization_table: None,
        pixel_aspect: 1.,
        opcodes: Default::default(),
        cinema: Default::default(),
        lens_metadata: Default::default(),
        notices: Default::default(),
        level_sources: LevelSources { black: black_source, white: white_source },
    };
    image.validate_for(mode)?;
    Ok(image)
}

// In picture coordinates the Bayer axes are (1,1) and (1,-1).
// At a green site each diagonal supplies one missing colour. At red
// and blue sites the opposite colour lies two picture pixels away.
const RISING: [(isize, isize); 2] = [(1, -1), (-1, 1)];
const FALLING: [(isize, isize); 2] = [(1, 1), (-1, -1)];
const DIAGONAL: [(isize, isize); 4] = [(1, -1), (-1, 1), (1, 1), (-1, -1)];
const OPPOSITE: [(isize, isize); 4] = [(2, 0), (-2, 0), (0, 2), (0, -2)];
const NEAREST: [(isize, isize); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

impl Grid {
    /// Inverse of the sensor readout, evaluated only at occupied points.
    /// Rows stagger horizontally, lines vertically. The column scan runs
    /// right to left and restarts for each successive band of picture rows.
    fn index(&self, x: usize, y: usize) -> usize {
        match self.layout {
            Layout::Rows => y * (self.width / 2) + x / 2,
            Layout::Lines => (y / 2) * self.width + x,
            Layout::Columns { band_width } => {
                let rows = self.width / 2;
                ((y / band_width) * rows + (rows - 1 - x / 2)) * band_width + y % band_width
            }
            Layout::Bayer => y * self.width + x,
        }
    }

    /// Lift one green phase by `lift` codes, up to `white`, onto the other
    /// phase's black pedestal. Interpolation mixes both phases. The first
    /// 0x4000 green belongs to sites that share their rising diagonal with
    /// red. Every sample recorded equal greens, so this pairing is unmeasured.
    fn align_greens(&self, src: &mut [u16], first: bool, lift: u16, white: u16) {
        let reversed = usize::from(matches!(self.layout, Layout::Columns { .. }));
        let phase = if first { 0 } else { 2 };
        for y in (1..self.height).step_by(2) {
            for x in ((y ^ reversed) & 1..self.width).step_by(2) {
                if (x + y + reversed) % 4 == phase
                    && let Some(v) = src.get_mut(self.index(x, y))
                    && *v <= white
                {
                    *v = v.saturating_add(lift).min(white);
                }
            }
        }
    }

    fn interpolate(&self, src: &[u16]) -> Vec<u16> {
        let w = self.width;
        let h = self.height;
        let reversed = usize::from(matches!(self.layout, Layout::Columns { .. }));
        // Keep real margin samples as context. All-ones padding lies
        // outside both sensor domains and must not participate in either pass.
        let site = |x: usize, y: usize| {
            if x >= w || y >= h {
                return None;
            }
            let v = src[self.index(x, y)];
            (v != u16::MAX).then_some(v)
        };
        let colour = |x: usize, y: usize| if y % 2 == 1 { 1 } else { (x.wrapping_add(y).wrapping_add(reversed)) & 2 };
        let mut out = vec![0u16; w * h * 3];
        out.par_chunks_exact_mut(w * 3).enumerate().for_each(|(y, row)| {
            for x in ((y ^ reversed) & 1..w).step_by(2) {
                let Some(value) = site(x, y) else { continue };
                let mean = |neighbors: &[(isize, isize)]| {
                    // The sample twice as far away along each ray has the
                    // centre's colour. Use that gradient to avoid mixing across
                    // an edge. Keep opposite weights equal on linear ramps and
                    // use ordinary interpolation at the boundary.
                    let interior = x >= 4 && y >= 4 && x + 4 < w && y + 4 < h;
                    let mut sum = 0.0f32;
                    let mut weights = 0.0f32;
                    // Regularize by one code plus a fraction of the signal
                    // so near-equal samples share weight even in bright areas.
                    let floor = 1.0 + f32::from(value) / 64.0;
                    for &(dx, dy) in neighbors {
                        let (u, v) = (x.wrapping_add_signed(dx), y.wrapping_add_signed(dy));
                        if let Some(near) = site(u, v) {
                            let weight = if interior {
                                let far = site(u.wrapping_add_signed(dx), v.wrapping_add_signed(dy)).unwrap_or(value);
                                let gradient = f32::from(value.abs_diff(far));
                                1.0 / (floor + gradient)
                            } else {
                                1.0
                            };
                            sum += weight * f32::from(near);
                            weights += weight;
                        }
                    }
                    if weights == 0. {
                        // Padding and corners can remove an entire diagonal.
                        // Search one colour period around the site, keeping
                        // only the requested phase on the occupied lattice.
                        let (dx, dy) = neighbors[0];
                        let target = colour(x.wrapping_add_signed(dx), y.wrapping_add_signed(dy));
                        let mut best = None;
                        for v in y.saturating_sub(4)..=(y + 4).min(h - 1) {
                            for u in x.saturating_sub(4)..=(x + 4).min(w - 1) {
                                if (u ^ v ^ reversed) & 1 == 0
                                    && colour(u, v) == target
                                    && let Some(sample) = site(u, v)
                                {
                                    let distance = u.abs_diff(x).pow(2) + v.abs_diff(y).pow(2);
                                    if best.is_none_or(|(d, _)| distance < d) {
                                        best = Some((distance, sample));
                                    }
                                }
                            }
                        }
                        return best.map_or(value, |(_, sample)| sample);
                    }
                    (sum / weights).round() as u16
                };
                // Green occupies odd picture rows. On the even rows red
                // repeats at x+y = 0 mod 4 (3 for the reversed scan).
                let red = (x + y + reversed) % 4 == 0;
                let (a, g, b) = if y % 2 == 0 { (value, mean(&DIAGONAL), mean(&OPPOSITE)) } else { (mean(&RISING), value, mean(&FALLING)) };
                row[3 * x..3 * x + 3].copy_from_slice(&if red { [a, g, b] } else { [b, g, a] });
            }
        });
        // Only the intervening half-pitch points remain. All four direct
        // neighbours are measured sites, so this pass is order independent.
        for y in 0..h {
            for x in ((y ^ reversed ^ 1) & 1..w).step_by(2) {
                let at = 3 * (y * w + x);
                if NEAREST.iter().all(|&(dx, dy)| site(x.wrapping_add_signed(dx), y.wrapping_add_signed(dy)).is_some()) {
                    // On an empty site prefer the pair running along the
                    // edge. Share the direction across all three channels.
                    let pair = |stride: usize| {
                        let mut sum = [0u32; 3];
                        let mut gradient = 0u32;
                        for (c, s) in sum.iter_mut().enumerate() {
                            let a = out[at + c - stride];
                            let b = out[at + c + stride];
                            *s = u32::from(a) + u32::from(b);
                            gradient += u32::from(a.abs_diff(b));
                        }
                        (sum, gradient)
                    };
                    let (a, dx) = pair(3);
                    let (b, dy) = pair(3 * w);
                    let floor = 1 + a.iter().chain(&b).sum::<u32>() / 256;
                    let horizontal = (dy + floor) as f32 / (dx + dy + 2 * floor) as f32;
                    for c in 0..3 {
                        out[at + c] = ((horizontal * a[c] as f32 + (1.0 - horizontal) * b[c] as f32) * 0.5).round() as u16;
                    }
                    continue;
                }
                let mut sum = [0u32; 3];
                let mut count = 0;
                for (dx, dy) in NEAREST {
                    let (u, v) = (x.wrapping_add_signed(dx), y.wrapping_add_signed(dy));
                    if site(u, v).is_some() {
                        let at = 3 * (v * w + u);
                        for c in 0..3 {
                            sum[c] += u32::from(out[at + c]);
                        }
                        count += 1;
                    }
                }
                // A hole surrounded only by padding stays zero.
                if count != 0 {
                    out[at..at + 3].copy_from_slice(&sum.map(|s| ((s + count / 2) / count) as u16));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic header and records. No camera name, JPEG or raw IFD.
    fn words(v: &[u16]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_be_bytes()).collect()
    }

    fn file(rows: u16, cols: u16, image: [u16; 2], layout: [u8; 4], samples: Vec<u8>) -> Vec<u8> {
        file_with(rows, cols, image, layout, &[], samples)
    }

    // `extra` replaces a default record with the same tag or adds one.
    fn file_with(rows: u16, cols: u16, image: [u16; 2], layout: [u8; 4], extra: &[(u16, Vec<u8>)], samples: Vec<u8>) -> Vec<u8> {
        let mut b = vec![0; 148];
        b[..15].copy_from_slice(b"FUJIFILMCCD-RAW");
        let mut records = vec![
            (0x100u16, words(&[rows, cols])),
            (0x110, words(&[1, 2])),
            (0x111, words(&[image[0] - 2, image[1] - 4])),
            (0x121, words(&image)),
            (0x130, layout.to_vec()),
            (0x4000, words(&[30, 10, 30, 20])),
            (0x2ff0, words(&[100, 200, 100, 150])),
        ];
        for (tag, d) in extra {
            match records.iter_mut().find(|r| r.0 == *tag) {
                Some(r) => r.1 = d.clone(),
                None => records.push((*tag, d.clone())),
            }
        }
        b.extend((records.len() as u32).to_be_bytes());
        for (tag, d) in records {
            b.extend(tag.to_be_bytes());
            b.extend((d.len() as u16).to_be_bytes());
            b.extend(d);
        }
        let at = b.len() as u32;
        for (dst, n) in b[92..108].as_chunks_mut::<4>().0.iter_mut().zip([148, at - 148, at, samples.len() as u32]) {
            dst.copy_from_slice(&n.to_be_bytes());
        }
        b.extend(samples);
        b
    }

    #[test]
    fn bayer_keeps_sensor_words_and_reanchors_black() {
        let values: Vec<u16> = (0..96).map(|v| v * 97).collect();
        let bytes = file(8, 12, [8, 12], [8, 9, 11, 10], values.iter().flat_map(|v| v.to_le_bytes()).collect());
        let raw = crate::decode(&bytes).unwrap();
        assert_eq!(raw.cfa, Some(Cfa::bayer_static("RGGB")));
        assert_eq!(raw.active_area, Rect::new(2, 1, 8, 6));
        assert_eq!(raw.black.values, [30., 20., 10., 30.]);
        assert!(matches!(raw.data,RawData::U16(d) if d==values));
    }

    #[test]
    fn unequal_green_offsets_share_one_pedestal() {
        // A flat field 1000 codes above black. The green sharing a rising
        // diagonal with red has black 30, the other 130.
        let mut rows = vec![];
        for y in 0..12u16 {
            for k in 0..8u16 {
                let x = 2 * k + y % 2;
                let v = match (y % 2, (x + y) % 4) {
                    (1, 0) => 1030u16,
                    (1, _) => 1130,
                    (_, 0) => 1010,
                    _ => 1020,
                };
                rows.extend(v.to_le_bytes());
            }
        }
        let black = (0x4000, words(&[30, 10, 130, 20]));
        let raw = crate::decode(&file_with(12, 8, [6, 16], [0x83, 0x82, 0x81, 0x80], &[black], rows)).unwrap();
        assert_eq!(raw.black.values, [10., 130., 20.]);
        for y in 3..9 {
            for x in 3..13 {
                let at = ((y * 16 + x) * 3) as usize;
                let rgb = [raw.data.get(at), raw.data.get(at + 1), raw.data.get(at + 2)];
                assert_eq!(rgb, [1010., 1130., 1020.], "site {x},{y}");
            }
        }
    }

    #[test]
    fn white_plateau_on_one_bayer_phase_is_found_in_a_large_crop() {
        // A 4096 by 1000 active area starts at (2, 1). Only blue sites,
        // odd in both directions, reach a saturation plateau.
        let (rows, cols) = (1002u16, 4100u16);
        let samples =
            (0..rows).flat_map(|y| (0..cols).flat_map(move |x| (if x % 2 == 1 && y % 2 == 1 { 16000u16 } else { 1000 }).to_le_bytes())).collect();
        let raw = crate::decode(&file(rows, cols, [rows, cols], [8, 9, 11, 10], samples)).unwrap();
        assert_eq!(raw.active_area, Rect::new(2, 1, 4096, 1000));
        assert_eq!(raw.level_sources.white, LevelSource::Inferred);
        assert!(raw.white[0] <= 16000. && raw.white[0] > 15800., "{:?}", raw.white);
    }

    // Independent forward readout of three distinct affine colour planes.
    // Linear interpolation must reproduce all three at every interior point,
    // including between bands. A one-pixel shift changes even the green plane.
    fn plane(x: u16, y: u16, c: u16) -> u16 {
        300 + 800 * c + 4 * x + 16 * y
    }

    fn columns(band: u16) -> Vec<u8> {
        columns_with(band, [6, 16], &[])
    }

    fn columns_with(band: u16, image: [u16; 2], extra: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut samples = vec![];
        for start in (0..12).step_by(band as usize) {
            for r in 0..8 {
                for y in start..start + band {
                    let x = 15 - 2 * r - y % 2;
                    let c = if y % 2 == 1 { 1 } else { 2 * ((r + y / 2) % 2) };
                    samples.extend(plane(x, y, c).to_be_bytes());
                }
            }
        }
        let mut b = file_with(8, 12, image, [0, 1, 2, 1], extra, samples);
        if band < 12 {
            b[84..88].copy_from_slice(&148u32.to_be_bytes());
            b[112..116].copy_from_slice(&(u32::from(band) * 2).to_be_bytes());
            b[116..120].copy_from_slice(&(u32::from(band) * 16).to_be_bytes());
        } else {
            b[84..88].copy_from_slice(&108u32.to_be_bytes());
        }
        b
    }

    #[test]
    fn superccd_recovers_colour_and_position_in_all_readouts() {
        let mut rows = vec![];
        let mut lines = vec![];
        for y in 0..12 {
            for k in 0..8 {
                let c = if y % 2 == 1 { 1 } else { 2 * ((k + y / 2) % 2) };
                rows.extend(plane(2 * k + y % 2, y, c).to_le_bytes());
            }
        }
        for r in 0..6 {
            for x in 0..16 {
                let c = if x % 2 == 1 { 1 } else { 2 * ((r + x / 2) % 2) };
                lines.extend(plane(x, 2 * r + x % 2, c).to_le_bytes());
            }
        }
        for b in [file(12, 8, [6, 16], [0x83, 0x82, 0x81, 0x80], rows), file(6, 16, [6, 16], [1, 2, 1, 0], lines), columns(12), columns(4)] {
            let info = crate::probe_info(&b).unwrap();
            let raw = crate::decode(&b).unwrap();
            assert_eq!((info.width, info.height, info.cpp), (16, 12, 3));
            assert_eq!(info.active_area, raw.active_area);
            assert_eq!(raw.active_area, Rect::new(2, 2, 12, 8));
            assert_eq!(raw.wb_multipliers, Some([2., 1., 1.5]));
            assert_eq!(raw.black.values, [10., 30., 20.]);
            assert!(raw.cfa.is_none());
            for y in 3..9 {
                for x in 3..13 {
                    for c in 0..3 {
                        assert_eq!(raw.data.get(((y * 16 + x) * 3 + c) as usize), f32::from(plane(x, y, c)));
                    }
                }
            }
        }
    }

    #[test]
    fn frame_offset_selects_between_lines_and_columns() {
        // A 12-wide image fits both the 12 by 16 line frame and the
        // 16 by 12 column frame of an 8 by 12 readout.
        let columns = columns_with(4, [6, 12], &[(0x120, words(&[0, 2]))]);
        let raw = crate::decode(&columns).unwrap();
        assert_eq!((raw.width, raw.height), (16, 12));
        assert_eq!(raw.bits, 12);
        for y in 3..9 {
            for x in 3..9 {
                for c in 0..3 {
                    assert_eq!(raw.data.get(((y * 16 + x) * 3 + c) as usize), f32::from(plane(x, y, c)));
                }
            }
        }
        let lines = columns_with(4, [6, 12], &[(0x120, words(&[1, 0]))]);
        let info = crate::probe_info(&lines).unwrap();
        assert_eq!((info.width, info.height), (12, 16));
        for unknown in [columns_with(4, [6, 12], &[]), columns_with(4, [6, 12], &[(0x120, words(&[1, 1]))])] {
            assert!(matches!(crate::probe_info(&unknown), Err(RawError::Unsupported(_))));
            assert!(matches!(crate::decode(&unknown), Err(RawError::Unsupported(_))));
        }
    }

    #[test]
    fn reject_inconsistent_bands_lengths_and_expansion_before_decode() {
        let good = columns(4);
        let mut short = good.clone();
        short.pop();
        let mut bad_stride = good.clone();
        bad_stride[112..116].copy_from_slice(&10u32.to_be_bytes());
        let mut wrong_length = good.clone();
        wrong_length[104..108].copy_from_slice(&194u32.to_be_bytes());
        for b in [short, bad_stride, wrong_length] {
            assert!(crate::probe_info(&b).is_err());
            assert!(crate::decode(&b).is_err());
        }
        let limits = Limits { max_samples: 16 * 12 * 3 - 1, ..Default::default() };
        assert!(matches!(crate::probe_info_with(&good, &limits), Err(RawError::Limit(_))));
        assert!(matches!(crate::decode_with(&good, &limits), Err(RawError::Limit(_))));
    }

    fn rejects(b: &[u8]) {
        assert!(crate::probe_info(b).is_err());
        assert!(crate::decode(b).is_err());
    }

    #[test]
    fn an_extension_without_band_length_is_truncated() {
        // Move the directory and raw block back to byte 116, after the
        // stride but over the band length.
        let mut b = columns(4);
        b.drain(116..148);
        for at in [84, 92, 100] {
            let offset = be32(&b, at).unwrap() as u32 - 32;
            b[at..at + 4].copy_from_slice(&offset.to_be_bytes());
        }
        rejects(&b);
        // Without any extension the header ends at 108: one band.
        let mut single = columns(12);
        single.drain(108..148);
        for at in [92, 100] {
            let offset = be32(&single, at).unwrap() as u32 - 40;
            single[at..at + 4].copy_from_slice(&offset.to_be_bytes());
        }
        single[84..88].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(crate::decode(&single).unwrap().data, crate::decode(&columns(12)).unwrap().data);
    }

    #[test]
    fn raw_cannot_alias_directory_or_header() {
        for offset in [16u32, 148] {
            let mut b = columns(4);
            b[100..104].copy_from_slice(&offset.to_be_bytes());
            rejects(&b);
        }
    }

    #[test]
    fn a_partial_record_directory_is_not_a_layout() {
        let mut b = columns(4);
        // The mandatory layout records survive, but the last WB byte is missing.
        let n = be32(&b, 96).unwrap() as u32;
        b[96..100].copy_from_slice(&(n - 1).to_be_bytes());
        rejects(&b);
    }

    #[test]
    fn absent_preview_does_not_change_column_layout() {
        for good in [columns(4), columns(12)] {
            let expected = crate::decode(&good).unwrap().data;
            for offset in [0u32, 108, 148, u32::MAX] {
                let mut no_jpeg = good.clone();
                no_jpeg[84..88].copy_from_slice(&offset.to_be_bytes());
                crate::probe_info(&no_jpeg).unwrap();
                assert_eq!(expected, crate::decode(&no_jpeg).unwrap().data);
            }
        }
    }

    #[test]
    fn straight_neutral_edges_do_not_zipper() {
        let grid = Grid { layout: Layout::Rows, width: 32, height: 32, active: Rect::new(0, 0, 32, 32) };
        for vertical in [true, false] {
            let plane = |x, y| if (if vertical { x } else { y }) < 16 { 1000u16 } else { 9000 };
            let mut src = vec![0; 512];
            for y in 0..32 {
                for x in (y % 2..32).step_by(2) {
                    src[grid.index(x, y)] = plane(x, y);
                }
            }
            let rgb = grid.interpolate(&src);
            // A straight edge has no modulation along it, even where the
            // sensor alternates measured colours on successive lines.
            for across in 12..20 {
                for c in 0..3 {
                    let mut lo = u16::MAX;
                    let mut hi = 0;
                    for along in 6..26 {
                        let (x, y) = if vertical { (across, along) } else { (along, across) };
                        let v = rgb[(y * 32 + x) * 3 + c];
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                    assert!(hi - lo < (9000 - 1000) / 16, "vertical={vertical}, position {across}, channel {c}: {lo}..{hi}");
                }
            }
        }
    }

    #[test]
    fn masked_rows_do_not_set_white() {
        let samples = (0..12)
            .flat_map(|y| {
                (y % 2..16).step_by(2).flat_map(move |x| {
                    let active = (2..14).contains(&x) && (2..10).contains(&y);
                    (if active { 1000u16 } else { 12000 }).to_le_bytes()
                })
            })
            .collect();
        let raw = crate::decode(&file(12, 8, [6, 16], [0x83, 0x82, 0x81, 0x80], samples)).unwrap();
        assert_eq!(raw.white, [16383.]);
        assert_eq!(raw.level_sources.white, LevelSource::Fallback);
    }

    #[test]
    fn superccd_padding_does_not_enter_the_picture() {
        for layout in [Layout::Rows, Layout::Lines, Layout::Columns { band_width: 4 }] {
            let grid = Grid { layout, width: 16, height: 12, active: Rect::new(2, 2, 12, 8) };
            let mut src = vec![u16::MAX; 96];
            let phase = usize::from(matches!(layout, Layout::Columns { .. }));
            for y in 2..10 {
                for x in 2..14 {
                    if (x + y) % 2 == phase {
                        src[grid.index(x, y)] = if y % 2 == 1 {
                            1000
                        } else if (x + y + phase) % 4 == 0 {
                            700
                        } else {
                            1700
                        };
                    }
                }
            }
            let rgb = grid.interpolate(&src);
            for y in 2..10 {
                for x in 2..14 {
                    let at = 3 * (16 * y + x);
                    assert_eq!(rgb[at..at + 3], [700, 1000, 1700], "site {x},{y}");
                }
            }
        }
    }
}
