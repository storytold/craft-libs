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

impl Grid {
    fn parse(bytes: &[u8], h: &Header, rows: usize, cols: usize) -> Result<Self> {
        let (ih, iw) = pair(h, 0x121).ok_or_else(corrupt)?;
        let (top, left) = pair(h, CROP_TOP_LEFT).ok_or_else(corrupt)?;
        let (ch, cw) = pair(h, CROPPED_SIZE).ok_or_else(corrupt)?;
        let fits = |w, h| iw <= w && ih * 2 <= h;
        let (layout, width, height, scale) = match record(h, 0x130) {
            // Both orders start with a red site, as measured against the preview.
            Some([8, 9, 11, 10] | [10, 11, 9, 8]) => (Layout::Bayer, cols, rows, 1),
            Some([0x80, 0x81, 0x82, 0x83] | [0x83, 0x82, 0x81, 0x80]) => (Layout::Rows, 2 * cols, rows, 2),
            Some([0, 1, 2, 1] | [1, 2, 1, 0]) if fits(cols, 2 * rows) => (Layout::Lines, cols, 2 * rows, 2),
            Some([0, 1, 2, 1]) if fits(2 * rows, cols) => {
                // The original header ends at 108. Extended headers give the
                // stride and band size in bytes (GX680: 1376 and 5305856).
                let band_width = if be32(bytes, 84).is_some_and(|j| j >= 120) {
                    let stride = be32(bytes, 112).ok_or_else(corrupt)?;
                    if stride == 0 || !stride.is_multiple_of(2) || !(2 * cols).is_multiple_of(stride) || stride.checked_mul(rows) != be32(bytes, 116)
                    {
                        return Err(corrupt());
                    }
                    stride / 2
                } else {
                    cols
                };
                (Layout::Columns { band_width }, 2 * rows, cols, 2)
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

pub(super) fn decode(bytes: &[u8], h: &Header, raw: &[u8], mode: Mode, limits: &Limits) -> Result<RawImage> {
    let (rows, cols) = pair(h, 0x100).ok_or_else(corrupt)?;
    let n = rows * cols;
    if n.checked_mul(2) != Some(raw.len()) || be32(bytes, 104) != Some(raw.len()) {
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
    let (white, white_source) = crate::shared::white_from_data_sourced(&samples, bits);
    let data = if bayer || mode != Mode::Full { samples } else { grid.interpolate(&samples) };
    let wb = four(h, 0x2ff0).and_then(|[g, r, _, b]| (g > 0. && r > 0. && b > 0.).then(|| [r / g, 1., b / g]));
    let (black, black_source) = match four(h, 0x4000) {
        Some([g, r, g2, b]) if g.max(r).max(g2).max(b) < white => {
            let levels = if bayer {
                let phase = 2 * (active.y % 2) + active.x % 2;
                BlackLevel { repeat_rows: 2, repeat_cols: 2, values: (0..4).map(|i| [r, g, g2, b][i ^ phase]).collect(), ..Default::default() }
            } else {
                BlackLevel { values: vec![r, (g + g2) * 0.5, b], ..Default::default() }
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

    fn interpolate(&self, src: &[u16]) -> Vec<u16> {
        let w = self.width;
        let h = self.height;
        let reversed = usize::from(matches!(self.layout, Layout::Columns { .. }));
        let mut out = vec![0u16; w * h * 3];
        out.par_chunks_exact_mut(w * 3).enumerate().for_each(|(y, row)| {
            for x in ((y ^ reversed) & 1..w).step_by(2) {
                let value = src[self.index(x, y)];
                let mean = |neighbors: &[(isize, isize)]| {
                    let (mut sum, mut count) = (0u32, 0u32);
                    for &(dx, dy) in neighbors {
                        let (u, v) = (x.wrapping_add_signed(dx), y.wrapping_add_signed(dy));
                        if u < w && v < h {
                            sum += u32::from(src[self.index(u, v)]);
                            count += 1;
                        }
                    }
                    // At a green corner one diagonal may lie entirely outside.
                    // Step three along the inward diagonal's horizontal axis
                    // instead of one to reach the missing colour (period four).
                    if count == 0 {
                        let u = if x == 0 { 3 } else { w - 4 };
                        let v = if y == 0 { 1 } else { h - 2 };
                        return src[self.index(u, v)];
                    }
                    ((sum + count / 2) / count) as u16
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
                let mut sum = [0u32; 3];
                let mut count = 0;
                for (dx, dy) in NEAREST {
                    let (u, v) = (x.wrapping_add_signed(dx), y.wrapping_add_signed(dy));
                    if u < w && v < h {
                        let at = 3 * (v * w + u);
                        for c in 0..3 {
                            sum[c] += u32::from(out[at + c]);
                        }
                        count += 1;
                    }
                }
                let at = 3 * (y * w + x);
                out[at..at + 3].copy_from_slice(&sum.map(|s| ((s + count / 2) / count) as u16));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic header and records. No camera name, JPEG or raw IFD.
    fn file(rows: u16, cols: u16, image: [u16; 2], layout: [u8; 4], samples: Vec<u8>) -> Vec<u8> {
        let mut b = vec![0; 148];
        b[..15].copy_from_slice(b"FUJIFILMCCD-RAW");
        let words = |v: &[u16]| v.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<_>>();
        let records = [
            (0x100u16, words(&[rows, cols])),
            (0x110, words(&[1, 2])),
            (0x111, words(&[image[0] - 2, image[1] - 4])),
            (0x121, words(&image)),
            (0x130, layout.to_vec()),
            (0x4000, words(&[30, 10, 30, 20])),
            (0x2ff0, words(&[100, 200, 100, 150])),
        ];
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

    // Independent forward readout of three distinct affine colour planes.
    // Linear interpolation must reproduce all three at every interior point,
    // including between bands. A one-pixel shift changes even the green plane.
    fn plane(x: u16, y: u16, c: u16) -> u16 {
        300 + 800 * c + 4 * x + 16 * y
    }

    fn columns(band: u16) -> Vec<u8> {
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
        let mut b = file(8, 12, [6, 16], [0, 1, 2, 1], samples);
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
}
