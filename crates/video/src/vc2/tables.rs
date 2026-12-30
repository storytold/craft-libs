//! Tables and quantisation helpers for SMPTE ST 2042-1 (VC-2): base video formats (Annex B),
//! preset frame rates, pixel aspect ratios, colour specifications, default quantisation matrices
//! (Annex D), and quantisation factors/offsets (§13.3).

use super::{ChromaFormat, ColorSpec, SignalRange, WaveletFilter};

/// Largest quantisation index supported in VC-2 slice headers (`0..=127`).
pub const MAX_QUANT_INDEX: u8 = 127;

/// Base video format default parameters (SMPTE ST 2042-1 Table 11.1 / Annex B).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BaseVideoFormat {
    pub width: u32,
    pub height: u32,
    pub chroma: ChromaFormat,
    pub interlaced: bool,
    pub top_field_first: bool,
    pub fps_num: u32,
    pub fps_den: u32,
    pub par_num: u32,
    pub par_den: u32,
    /// Clean area: width, height, left offset, top offset.
    pub clean: (u32, u32, u32, u32),
    pub signal_range_preset: u32,
    pub color_spec_preset: u32,
}

/// Look up one of the 23 predefined base video formats (`0..=22`, SMPTE ST 2042-1 Table 11.1).
pub fn base_video_format(index: u32) -> Option<BaseVideoFormat> {
    use ChromaFormat::{Yuv420, Yuv422, Yuv444};
    let fmt = match index {
        0 => BaseVideoFormat {
            width: 640,
            height: 480,
            chroma: Yuv420,
            interlaced: false,
            top_field_first: false,
            fps_num: 24000,
            fps_den: 1001,
            par_num: 1,
            par_den: 1,
            clean: (640, 480, 0, 0),
            signal_range_preset: 1,
            color_spec_preset: 0,
        },
        1 => BaseVideoFormat {
            width: 176,
            height: 120,
            chroma: Yuv420,
            interlaced: false,
            top_field_first: false,
            fps_num: 15000,
            fps_den: 1001,
            par_num: 10,
            par_den: 11,
            clean: (176, 120, 0, 0),
            signal_range_preset: 1,
            color_spec_preset: 1,
        },
        2 => BaseVideoFormat {
            width: 176,
            height: 144,
            chroma: Yuv420,
            interlaced: false,
            top_field_first: true,
            fps_num: 25,
            fps_den: 2,
            par_num: 12,
            par_den: 11,
            clean: (176, 144, 0, 0),
            signal_range_preset: 1,
            color_spec_preset: 2,
        },
        3 => BaseVideoFormat {
            width: 352,
            height: 240,
            chroma: Yuv420,
            interlaced: false,
            top_field_first: false,
            fps_num: 15000,
            fps_den: 1001,
            par_num: 10,
            par_den: 11,
            clean: (352, 240, 0, 0),
            signal_range_preset: 1,
            color_spec_preset: 1,
        },
        4 => BaseVideoFormat {
            width: 352,
            height: 288,
            chroma: Yuv420,
            interlaced: false,
            top_field_first: true,
            fps_num: 25,
            fps_den: 2,
            par_num: 12,
            par_den: 11,
            clean: (352, 288, 0, 0),
            signal_range_preset: 1,
            color_spec_preset: 2,
        },
        5 => BaseVideoFormat {
            width: 704,
            height: 480,
            chroma: Yuv420,
            interlaced: false,
            top_field_first: false,
            fps_num: 15000,
            fps_den: 1001,
            par_num: 10,
            par_den: 11,
            clean: (704, 480, 0, 0),
            signal_range_preset: 1,
            color_spec_preset: 1,
        },
        6 => BaseVideoFormat {
            width: 704,
            height: 576,
            chroma: Yuv420,
            interlaced: false,
            top_field_first: true,
            fps_num: 25,
            fps_den: 2,
            par_num: 12,
            par_den: 11,
            clean: (704, 576, 0, 0),
            signal_range_preset: 1,
            color_spec_preset: 2,
        },
        7 => BaseVideoFormat {
            width: 720,
            height: 480,
            chroma: Yuv422,
            interlaced: true,
            top_field_first: false,
            fps_num: 30000,
            fps_den: 1001,
            par_num: 10,
            par_den: 11,
            clean: (704, 480, 8, 0),
            signal_range_preset: 3,
            color_spec_preset: 1,
        },
        8 => BaseVideoFormat {
            width: 720,
            height: 576,
            chroma: Yuv422,
            interlaced: true,
            top_field_first: true,
            fps_num: 25,
            fps_den: 1,
            par_num: 12,
            par_den: 11,
            clean: (704, 576, 8, 0),
            signal_range_preset: 3,
            color_spec_preset: 2,
        },
        9 => BaseVideoFormat {
            width: 1280,
            height: 720,
            chroma: Yuv422,
            interlaced: false,
            top_field_first: true,
            fps_num: 60000,
            fps_den: 1001,
            par_num: 1,
            par_den: 1,
            clean: (1280, 720, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 3,
        },
        10 => BaseVideoFormat {
            width: 1280,
            height: 720,
            chroma: Yuv422,
            interlaced: false,
            top_field_first: true,
            fps_num: 50,
            fps_den: 1,
            par_num: 1,
            par_den: 1,
            clean: (1280, 720, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 3,
        },
        11 => BaseVideoFormat {
            width: 1920,
            height: 1080,
            chroma: Yuv422,
            interlaced: true,
            top_field_first: true,
            fps_num: 30000,
            fps_den: 1001,
            par_num: 1,
            par_den: 1,
            clean: (1920, 1080, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 3,
        },
        12 => BaseVideoFormat {
            width: 1920,
            height: 1080,
            chroma: Yuv422,
            interlaced: true,
            top_field_first: true,
            fps_num: 25,
            fps_den: 1,
            par_num: 1,
            par_den: 1,
            clean: (1920, 1080, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 3,
        },
        13 => BaseVideoFormat {
            width: 1920,
            height: 1080,
            chroma: Yuv422,
            interlaced: false,
            top_field_first: true,
            fps_num: 60000,
            fps_den: 1001,
            par_num: 1,
            par_den: 1,
            clean: (1920, 1080, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 3,
        },
        14 => BaseVideoFormat {
            width: 1920,
            height: 1080,
            chroma: Yuv422,
            interlaced: false,
            top_field_first: true,
            fps_num: 50,
            fps_den: 1,
            par_num: 1,
            par_den: 1,
            clean: (1920, 1080, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 3,
        },
        15 => BaseVideoFormat {
            width: 2048,
            height: 1080,
            chroma: Yuv444,
            interlaced: false,
            top_field_first: true,
            fps_num: 24,
            fps_den: 1,
            par_num: 1,
            par_den: 1,
            clean: (2048, 1080, 0, 0),
            signal_range_preset: 4,
            color_spec_preset: 4,
        },
        16 => BaseVideoFormat {
            width: 4096,
            height: 2160,
            chroma: Yuv444,
            interlaced: false,
            top_field_first: true,
            fps_num: 24,
            fps_den: 1,
            par_num: 1,
            par_den: 1,
            clean: (4096, 2160, 0, 0),
            signal_range_preset: 4,
            color_spec_preset: 4,
        },
        17 => BaseVideoFormat {
            width: 3840,
            height: 2160,
            chroma: Yuv422,
            interlaced: false,
            top_field_first: true,
            fps_num: 60000,
            fps_den: 1001,
            par_num: 1,
            par_den: 1,
            clean: (3840, 2160, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 5,
        },
        18 => BaseVideoFormat {
            width: 3840,
            height: 2160,
            chroma: Yuv422,
            interlaced: false,
            top_field_first: true,
            fps_num: 50,
            fps_den: 1,
            par_num: 1,
            par_den: 1,
            clean: (3840, 2160, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 5,
        },
        19 => BaseVideoFormat {
            width: 7680,
            height: 4320,
            chroma: Yuv422,
            interlaced: false,
            top_field_first: true,
            fps_num: 60000,
            fps_den: 1001,
            par_num: 1,
            par_den: 1,
            clean: (7680, 4320, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 5,
        },
        20 => BaseVideoFormat {
            width: 7680,
            height: 4320,
            chroma: Yuv422,
            interlaced: false,
            top_field_first: true,
            fps_num: 50,
            fps_den: 1,
            par_num: 1,
            par_den: 1,
            clean: (7680, 4320, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 5,
        },
        21 => BaseVideoFormat {
            width: 1920,
            height: 1080,
            chroma: Yuv422,
            interlaced: false,
            top_field_first: true,
            fps_num: 24000,
            fps_den: 1001,
            par_num: 1,
            par_den: 1,
            clean: (1920, 1080, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 3,
        },
        22 => BaseVideoFormat {
            width: 720,
            height: 486,
            chroma: Yuv422,
            interlaced: true,
            top_field_first: false,
            fps_num: 30000,
            fps_den: 1001,
            par_num: 10,
            par_den: 11,
            clean: (720, 486, 0, 0),
            signal_range_preset: 3,
            color_spec_preset: 3,
        },
        _ => return None,
    };
    Some(fmt)
}

/// Preset frame rate table (`1..=16`, SMPTE ST 2042-1 Table 11.3).
pub fn preset_frame_rate(index: u32) -> Option<(u32, u32)> {
    match index {
        1 => Some((24000, 1001)),
        2 => Some((24, 1)),
        3 => Some((25, 1)),
        4 => Some((30000, 1001)),
        5 => Some((30, 1)),
        6 => Some((50, 1)),
        7 => Some((60000, 1001)),
        8 => Some((60, 1)),
        9 => Some((15000, 1001)),
        10 => Some((25, 2)),
        11 => Some((48, 1)),
        12 => Some((48000, 1001)),
        13 => Some((96, 1)),
        14 => Some((100, 1)),
        15 => Some((120_000, 1001)),
        16 => Some((120, 1)),
        _ => None,
    }
}

/// Preset pixel aspect ratio table (`1..=6`, SMPTE ST 2042-1 Table 11.4).
pub fn preset_pixel_aspect_ratio(index: u32) -> Option<(u32, u32)> {
    match index {
        1 => Some((1, 1)),
        2 => Some((10, 11)),
        3 => Some((12, 11)),
        4 => Some((40, 33)),
        5 => Some((16, 11)),
        6 => Some((4, 3)),
        _ => None,
    }
}

/// Preset colour specification table (`0..=7`, SMPTE ST 2042-1 Table 11.6), mapped to ITU-T H.273
/// code points.
pub fn preset_color_spec(index: u32, full_range: bool) -> Option<ColorSpec> {
    match index {
        // 0 = Custom / HDTV (BT.709)
        0 | 3 => Some(ColorSpec { primaries: 1, transfer: 1, matrix: 1, full_range }),
        // 1 = SDTV 525 (SMPTE 170M primaries, BT.601 matrix, BT.709 transfer)
        1 => Some(ColorSpec { primaries: 6, transfer: 1, matrix: 5, full_range }),
        // 2 = SDTV 625 (BT.470BG primaries, BT.601 matrix, BT.709 transfer)
        2 => Some(ColorSpec { primaries: 5, transfer: 1, matrix: 5, full_range }),
        // 4 = D-Cinema (D-Cinema primaries, reversible matrix, D-Cinema transfer: ST 428-1 XYZ primaries,
        // YCgCo, ST 428-1 transfer)
        4 => Some(ColorSpec { primaries: 10, transfer: 17, matrix: 8, full_range }),
        // 5 = UHDTV (BT.2020), 6 = HDR-TV PQ, 7 = HDR-TV HLG
        5 => Some(ColorSpec { primaries: 9, transfer: 1, matrix: 9, full_range }),
        6 => Some(ColorSpec { primaries: 9, transfer: 16, matrix: 9, full_range }),
        7 => Some(ColorSpec { primaries: 9, transfer: 18, matrix: 9, full_range }),
        _ => None,
    }
}

/// Map VC-2 `color_primaries_index` (Table 11.7) to ITU-T H.273 `ColourPrimaries`.
pub fn primaries_to_h273(index: u32) -> Option<u8> {
    match index {
        0 => Some(1),  // HDTV (ITU-R BT.709)
        1 => Some(6),  // SDTV 525 (SMPTE 170M)
        2 => Some(5),  // SDTV 625 (ITU-R BT.470 System B, G)
        3 => Some(10), // D-Cinema (SMPTE ST 428-1 CIE 1931 XYZ)
        4 => Some(9),  // UHDTV (ITU-R BT.2020)
        _ => None,
    }
}

/// Map ITU-T H.273 `ColourPrimaries` to a VC-2 `color_primaries_index`.
pub fn primaries_from_h273(code: u8) -> Option<u32> {
    match code {
        1 => Some(0),
        6 => Some(1),
        5 => Some(2),
        9 => Some(4),
        10 => Some(3),
        _ => None,
    }
}

/// Map VC-2 `color_matrix_index` (Table 11.8) to ITU-T H.273 `MatrixCoefficients`.
pub fn matrix_to_h273(index: u32) -> Option<u8> {
    match index {
        0 => Some(1), // HDTV (ITU-R BT.709)
        1 => Some(5), // SDTV (ITU-R BT.601)
        2 => Some(8), // Reversible (YCgCo)
        3 => Some(0), // RGB (Identity)
        4 => Some(9), // UHDTV (ITU-R BT.2020 non-constant luminance)
        _ => None,
    }
}

/// Map ITU-T H.273 `MatrixCoefficients` to a VC-2 `color_matrix_index`.
pub fn matrix_from_h273(code: u8) -> Option<u32> {
    match code {
        1 => Some(0),
        5 => Some(1),
        8 => Some(2),
        0 => Some(3),
        9 => Some(4),
        _ => None,
    }
}

/// Map VC-2 `transfer_function_index` (Table 11.9) to ITU-T H.273 `TransferCharacteristics`.
pub fn transfer_to_h273(index: u32) -> Option<u8> {
    match index {
        0 => Some(1),  // TV gamma (ITU-R BT.709 / BT.601 / BT.2020)
        1 => Some(12), // Extended gamut (ITU-R BT.1361)
        2 => Some(8),  // Linear
        3 => Some(17), // D-Cinema (SMPTE ST 428-1)
        4 => Some(16), // PQ (SMPTE ST 2084)
        5 => Some(18), // HLG (ITU-R BT.2100)
        _ => None,
    }
}

/// Map ITU-T H.273 `TransferCharacteristics` to a VC-2 `transfer_function_index`.
pub fn transfer_from_h273(code: u8) -> Option<u32> {
    match code {
        1 | 6 | 14 | 15 => Some(0),
        12 => Some(1),
        8 => Some(2),
        17 => Some(3),
        16 => Some(4),
        18 => Some(5),
        _ => None,
    }
}

/// Default quantisation matrix for `(wavelet, depth)` in subband order
/// `[LL_0, HL_1, LH_1, HH_1, ..., HL_d, LH_d, HH_d]` (SMPTE ST 2042-1 Annex D).
pub fn default_quant_matrix(wavelet: WaveletFilter, depth: usize) -> Option<Vec<u8>> {
    if depth == 0 || depth > 5 {
        return None;
    }
    let mat = match wavelet {
        WaveletFilter::DeslauriersDubuc9_7 | WaveletFilter::DeslauriersDubuc13_7 => {
            let mut v = vec![5, 3, 3, 0];
            for level in 2..=depth {
                let b = (level as u8) + 2;
                v.extend_from_slice(&[b, b, b - 3]);
            }
            v
        }
        WaveletFilter::LeGall5_3 => {
            const LEGALL: [&[u8]; 5] = [
                &[4, 2, 2, 0],
                &[4, 2, 2, 0, 4, 4, 2],
                &[4, 2, 2, 0, 4, 4, 2, 5, 5, 3],
                &[4, 2, 2, 0, 4, 4, 2, 5, 5, 3, 7, 7, 5],
                &[4, 2, 2, 0, 4, 4, 2, 5, 5, 3, 7, 7, 5, 9, 9, 7],
            ];
            LEGALL[depth - 1].to_vec()
        }
        WaveletFilter::HaarNoShift => {
            let mut v = Vec::with_capacity(3 * depth + 1);
            let top = (4 * (depth + 1)) as u8;
            v.push(top);
            for level in 1..=depth {
                let h = (4 * (depth - level + 1)) as u8;
                v.extend_from_slice(&[h, h, h - 4]);
            }
            v
        }
        WaveletFilter::HaarWithShift => {
            let mut v = vec![8, 4, 4, 0];
            for _ in 2..=depth {
                v.extend_from_slice(&[4, 4, 0]);
            }
            v
        }
        WaveletFilter::Fidelity => {
            const FID: [&[u8]; 5] = [
                &[0, 4, 4, 8],
                &[0, 4, 4, 8, 8, 8, 12],
                &[0, 4, 4, 8, 8, 8, 12, 13, 13, 17],
                &[0, 4, 4, 8, 8, 8, 12, 13, 13, 17, 17, 17, 21],
                &[0, 4, 4, 8, 8, 8, 12, 13, 13, 17, 17, 17, 21, 21, 21, 25],
            ];
            FID[depth - 1].to_vec()
        }
        WaveletFilter::Daubechies9_7 => {
            const DAUB: [&[u8]; 5] = [
                &[3, 1, 1, 0],
                &[3, 1, 1, 0, 4, 4, 2],
                &[3, 1, 1, 0, 4, 4, 2, 6, 6, 5],
                &[3, 1, 1, 0, 4, 4, 2, 6, 6, 5, 9, 9, 7],
                &[3, 1, 1, 0, 4, 4, 2, 6, 6, 5, 9, 9, 7, 11, 11, 9],
            ];
            DAUB[depth - 1].to_vec()
        }
    };
    Some(mat)
}

/// Colour-preserving custom quantisation matrix used by broadcast VC-2 encoders (`-qm color`).
pub fn color_quant_matrix(depth: usize) -> Vec<u8> {
    const TABLE: [[u8; 3]; 5] = [[9, 15, 4], [6, 6, 4], [3, 3, 5], [3, 5, 6], [5, 6, 6]];
    let mut out = Vec::with_capacity(3 * depth + 1);
    out.push(20);
    for row in TABLE.iter().take(depth.min(5)) {
        out.extend_from_slice(row);
    }
    out
}

/// Compute `quant_factor(index)` per SMPTE ST 2042-1 §13.3.2.
#[inline]
pub fn quant_factor(index: u8) -> i64 {
    let idx = u32::from(index.min(MAX_QUANT_INDEX));
    let base = 1i64 << (idx / 4);
    match idx % 4 {
        0 => 4 * base,
        1 => (503_829 * base + 52_958) / 105_917,
        2 => (665_857 * base + 58_854) / 117_708,
        _ => (440_253 * base + 32_722) / 65_444,
    }
}

/// Compute `quant_offset(index)` for intra pictures per SMPTE ST 2042-1 §13.3.2.
#[inline]
pub fn quant_offset(index: u8) -> i64 {
    match index {
        0 => 1,
        1 => 2,
        _ => (quant_factor(index) + 1) >> 1,
    }
}

/// Inverse-quantise a subband coefficient `coeff` at effective quantisation index `qindex`
/// (SMPTE ST 2042-1 §13.3.1).
#[inline]
pub fn dequantize(coeff: i32, qindex: u8) -> i32 {
    if coeff == 0 {
        return 0;
    }
    let qf = quant_factor(qindex);
    let qo = quant_offset(qindex);
    let mag = ((i128::from(coeff.unsigned_abs()) * i128::from(qf)) + i128::from(qo) + 2) >> 2;
    let limit = if coeff < 0 { i128::from(i32::MAX) + 1 } else { i128::from(i32::MAX) };
    let clamped = mag.min(limit);
    if coeff < 0 { i32::try_from(-clamped).unwrap_or(i32::MIN) } else { clamped as i32 }
}

/// Forward-quantise a wavelet subband coefficient `coeff` at effective quantisation index `qindex`.
#[inline]
pub fn quantize(coeff: i32, qindex: u8) -> i32 {
    if coeff == 0 {
        return 0;
    }
    if qindex == 0 {
        return coeff;
    }
    let qf = quant_factor(qindex);
    let mag = (i64::from(coeff.unsigned_abs()) << 2) / qf;
    let clamped = mag.min(i64::from(i32::MAX)) as i32;
    if coeff < 0 { -clamped } else { clamped }
}

/// Level-shift offset (`2^(bit_depth - 1)`) subtracted from unsigned samples before the forward
/// wavelet transform and added back after the inverse wavelet transform (SMPTE ST 2042-1 §15.5).
#[inline]
pub fn midpoint_offset(signal_range: &SignalRange) -> i32 {
    1i32 << (signal_range.bit_depth.clamp(8, 16) - 1)
}

/// Padded wavelet transform dimensions `(padded_width, padded_height)` rounded up to a multiple
/// of `2^depth` (SMPTE ST 2042-1 §13.2.3).
#[inline]
pub(super) fn padded_dims(width: usize, height: usize, depth: usize) -> (usize, usize) {
    let align = 1usize << depth;
    (width.div_ceil(align) * align, height.div_ceil(align) * align)
}

/// Subband slice bounds `(x0, x1, y0, y1)` for slice `(sx, sy)` inside a subband of size `(sw, sh)`
/// across a `(slices_x, slices_y)` grid (SMPTE ST 2042-1 §13.5.2).
#[inline]
pub(super) fn slice_subband_bounds(sw: usize, sh: usize, sx: usize, sy: usize, slices_x: usize, slices_y: usize) -> (usize, usize, usize, usize) {
    let x0 = (sw * sx) / slices_x;
    let x1 = (sw * (sx + 1)) / slices_x;
    let y0 = (sh * sy) / slices_y;
    let y1 = (sh * (sy + 1)) / slices_y;
    (x0, x1, y0, y1)
}

/// Number of bits of `slice_y_length` in a Low Delay slice of `slice_bytes` bytes:
/// `intlog2(8 * slice_bytes - 7)` (SMPTE ST 2042-1 §13.5.3).
#[inline]
pub(super) fn ld_length_bits(slice_bytes: usize) -> u32 {
    ceil_log2((8 * slice_bytes as u64).saturating_sub(7))
}

/// `intlog2(n)` (SMPTE ST 2042-1 §5): the smallest `m` with `n <= 2^m`.
#[inline]
pub(super) fn ceil_log2(n: u64) -> u32 {
    n.max(1).next_power_of_two().trailing_zeros()
}

/// 2D intra DC prediction for Low Delay `LL_0` coefficients (SMPTE ST 2042-1 §13.5.5).
#[inline]
pub(super) fn dc_predict(grid: &[i32], stride: usize, x: usize, y: usize) -> i32 {
    match (x, y) {
        (0, 0) => 0,
        (x, 0) => grid[x - 1],
        (0, y) => grid[(y - 1) * stride],
        (x, y) => {
            let sum = i64::from(grid[y * stride + (x - 1)]) + i64::from(grid[(y - 1) * stride + x]) + i64::from(grid[(y - 1) * stride + (x - 1)]);
            ((sum + sum.signum()) / 3) as i32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ColorSpec, dequantize, matrix_from_h273, matrix_to_h273, preset_color_spec, primaries_from_h273, primaries_to_h273, transfer_from_h273,
        transfer_to_h273,
    };

    #[test]
    fn reversible_matrix_uses_ycgco_code() {
        assert_eq!(matrix_to_h273(2), Some(8));
        assert_eq!(matrix_from_h273(8), Some(2));
        assert_eq!(matrix_from_h273(10), None);
    }

    #[test]
    fn dcinema_preset_uses_xyz_primaries_and_reversible_matrix() {
        assert_eq!(primaries_to_h273(3), Some(10));
        assert_eq!(primaries_from_h273(10), Some(3));
        assert_eq!(preset_color_spec(4, false), Some(ColorSpec { primaries: 10, transfer: 17, matrix: 8, full_range: false }));
    }

    #[test]
    fn transfer_mappings_use_standard_h273_codes() {
        assert_eq!(transfer_to_h273(0), Some(1));
        assert_eq!(transfer_to_h273(1), Some(12));
        assert_eq!(transfer_to_h273(3), Some(17));
        assert_eq!(transfer_from_h273(1), Some(0));
        assert_eq!(transfer_from_h273(14), Some(0));
        assert_eq!(transfer_from_h273(12), Some(1));
        assert_eq!(transfer_from_h273(17), Some(3));
        assert_eq!(transfer_from_h273(2), None);
    }

    #[test]
    fn dequantize_saturates_without_integer_overflow() {
        assert_eq!(dequantize(i32::MAX, 127), i32::MAX);
        assert_eq!(dequantize(i32::MIN, 127), i32::MIN);
    }
}
