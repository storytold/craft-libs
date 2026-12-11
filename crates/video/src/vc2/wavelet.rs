//! Integer lifting Discrete Wavelet Transform (DWT) and Inverse DWT (IDWT) for all 7 SMPTE ST 2042-1
//! wavelet filter families (§15.4).

/// Wavelet filter family (`wavelet_index` in SMPTE ST 2042-1 Table 12.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WaveletFilter {
    /// `wavelet_index == 0`: Deslauriers-Dubuc (9,7).
    #[default]
    DeslauriersDubuc9_7 = 0,
    /// `wavelet_index == 1`: LeGall (5,3).
    LeGall5_3 = 1,
    /// `wavelet_index == 2`: Deslauriers-Dubuc (13,7).
    DeslauriersDubuc13_7 = 2,
    /// `wavelet_index == 3`: Haar with no shift.
    HaarNoShift = 3,
    /// `wavelet_index == 4`: Haar with single shift per level.
    HaarWithShift = 4,
    /// `wavelet_index == 5`: Fidelity filter.
    Fidelity = 5,
    /// `wavelet_index == 6`: Daubechies (9,7) integer approximation.
    Daubechies9_7 = 6,
}

impl WaveletFilter {
    pub fn from_index(idx: u32) -> Option<Self> {
        match idx {
            0 => Some(Self::DeslauriersDubuc9_7),
            1 => Some(Self::LeGall5_3),
            2 => Some(Self::DeslauriersDubuc13_7),
            3 => Some(Self::HaarNoShift),
            4 => Some(Self::HaarWithShift),
            5 => Some(Self::Fidelity),
            6 => Some(Self::Daubechies9_7),
            _ => None,
        }
    }

    pub fn index(self) -> u32 {
        self as u32
    }

    /// Filter bit shift (`filter_bit_shift`, Table 15.1) applied per transform level.
    pub fn filter_bit_shift(self) -> u32 {
        match self {
            Self::HaarNoShift | Self::Fidelity => 0,
            Self::DeslauriersDubuc9_7 | Self::LeGall5_3 | Self::DeslauriersDubuc13_7 | Self::HaarWithShift | Self::Daubechies9_7 => 1,
        }
    }
}

#[derive(Clone, Copy)]
struct LiftingStep {
    /// Step type (`1..=4` in SMPTE ST 2042-1 §15.4.4):
    /// - `1`: `A[2n]   += (sum + (1 << (s - 1))) >> s`
    /// - `2`: `A[2n]   -= (sum + (1 << (s - 1))) >> s`
    /// - `3`: `A[2n+1] += (sum + (1 << (s - 1))) >> s`
    /// - `4`: `A[2n+1] -= (sum + (1 << (s - 1))) >> s`
    step_type: u8,
    s: u32,
    d: isize,
    taps: &'static [i64],
}

impl LiftingStep {
    /// Inverse of this lifting step (used for forward analysis transform).
    fn inverted(self) -> Self {
        let inv_type = match self.step_type {
            1 => 2,
            2 => 1,
            3 => 4,
            _ => 3,
        };
        Self { step_type: inv_type, ..self }
    }
}

const DD97_STEPS: [LiftingStep; 2] =
    [LiftingStep { step_type: 2, s: 2, d: 0, taps: &[1, 1] }, LiftingStep { step_type: 3, s: 4, d: -1, taps: &[-1, 9, 9, -1] }];

const LEGALL53_STEPS: [LiftingStep; 2] =
    [LiftingStep { step_type: 2, s: 2, d: 0, taps: &[1, 1] }, LiftingStep { step_type: 3, s: 1, d: 0, taps: &[1, 1] }];

const DD137_STEPS: [LiftingStep; 2] =
    [LiftingStep { step_type: 2, s: 5, d: -1, taps: &[-1, 9, 9, -1] }, LiftingStep { step_type: 3, s: 4, d: -1, taps: &[-1, 9, 9, -1] }];

const HAAR_STEPS: [LiftingStep; 2] = [LiftingStep { step_type: 2, s: 1, d: 1, taps: &[1] }, LiftingStep { step_type: 3, s: 0, d: 0, taps: &[1] }];

const FIDELITY_STEPS: [LiftingStep; 2] = [
    LiftingStep { step_type: 3, s: 8, d: -3, taps: &[-2, 10, -25, 81, 81, -25, 10, -2] },
    LiftingStep { step_type: 2, s: 8, d: -3, taps: &[-8, 21, -46, 161, 161, -46, 21, -8] },
];

const DAUB97_STEPS: [LiftingStep; 4] = [
    LiftingStep { step_type: 2, s: 12, d: 0, taps: &[1817, 1817] },
    LiftingStep { step_type: 4, s: 12, d: 0, taps: &[3616, 3616] },
    LiftingStep { step_type: 1, s: 12, d: 0, taps: &[217, 217] },
    LiftingStep { step_type: 3, s: 12, d: 0, taps: &[6497, 6497] },
];

fn synthesis_steps(filter: WaveletFilter) -> &'static [LiftingStep] {
    match filter {
        WaveletFilter::DeslauriersDubuc9_7 => &DD97_STEPS,
        WaveletFilter::LeGall5_3 => &LEGALL53_STEPS,
        WaveletFilter::DeslauriersDubuc13_7 => &DD137_STEPS,
        WaveletFilter::HaarNoShift | WaveletFilter::HaarWithShift => &HAAR_STEPS,
        WaveletFilter::Fidelity => &FIDELITY_STEPS,
        WaveletFilter::Daubechies9_7 => &DAUB97_STEPS,
    }
}

/// Parity-preserving boundary extension (`extend()` in SMPTE ST 2042-1 §15.4.3):
/// clamps an even index to `[0, len - 2]` and an odd index to `[1, len - 1]`.
#[inline]
fn get_parity_clamped(buf: &[i32], idx: isize, parity: usize) -> i64 {
    let n = buf.len() as isize;
    if idx < 0 {
        i64::from(buf[parity])
    } else if idx >= n {
        i64::from(buf[buf.len() - 2 + parity])
    } else {
        i64::from(buf[idx as usize])
    }
}

fn apply_lifting_step(buf: &mut [i32], step: LiftingStep) {
    let n = buf.len();
    let even_target = matches!(step.step_type, 1 | 2);
    let src_parity = usize::from(even_target);
    let add = matches!(step.step_type, 1 | 3);
    let start = usize::from(!even_target);
    let round = if step.s > 0 { 1i64 << (step.s - 1) } else { 0 };
    for idx in (start..n).step_by(2) {
        let mut sum = 0i64;
        for (k, &tap) in step.taps.iter().enumerate() {
            let i = step.d + (k as isize);
            let pos = (idx as isize) + 2 * i - 1;
            sum += tap * get_parity_clamped(buf, pos, src_parity);
        }
        let delta = if step.s > 0 { ((sum + round) >> step.s) as i32 } else { sum as i32 };
        if add {
            buf[idx] = buf[idx].saturating_add(delta);
        } else {
            buf[idx] = buf[idx].saturating_sub(delta);
        }
    }
}

/// 1D synthesis (inverse) lifting transform combining `low` (`N`) and `high` (`N`) into `out` (`2N`).
fn synthesize_1d(low: &[i32], high: &[i32], shift: u32, steps: &[LiftingStep], out: &mut [i32]) {
    let half = low.len();
    for i in 0..half {
        out[2 * i] = low[i];
        out[2 * i + 1] = high[i];
    }
    for &step in steps {
        apply_lifting_step(out, step);
    }
    if shift > 0 {
        let round = 1i64 << (shift - 1);
        for v in out.iter_mut() {
            *v = ((i64::from(*v) + round) >> shift) as i32;
        }
    }
}

/// 1D analysis (forward) lifting transform splitting `inp` (`2N`) into `low` (`N`) and `high` (`N`).
fn analyze_1d(inp: &[i32], shift: u32, steps: &[LiftingStep], work: &mut [i32], low: &mut [i32], high: &mut [i32]) {
    let n = inp.len();
    for i in 0..n {
        work[i] = inp[i] << shift;
    }
    for &step in steps.iter().rev() {
        apply_lifting_step(work, step.inverted());
    }
    let half = n / 2;
    for i in 0..half {
        low[i] = work[2 * i];
        high[i] = work[2 * i + 1];
    }
}

/// In-place 2D inverse Discrete Wavelet Transform (synthesis) over a `width × height` coefficient
/// grid (`stride == width`), with `depth` decomposition levels (SMPTE ST 2042-1 §15.4).
///
/// Subbands are stored in the standard quadrant layout: at level `level` (`1..=depth`, where `1` is
/// the coarsest level and `depth` is the finest), `sw = width >> (depth - level + 1)` and
/// `sh = height >> (depth - level + 1)`, with `LL` at `(0, 0)`, `HL` at `(sw, 0)`, `LH` at
/// `(0, sh)`, and `HH` at `(sw, sh)`.
pub fn inverse_dwt_2d(grid: &mut [i32], width: usize, height: usize, depth: usize, filter: WaveletFilter) {
    let steps = synthesis_steps(filter);
    let shift = filter.filter_bit_shift();
    let max_dim = width.max(height);
    let mut low = vec![0i32; max_dim];
    let mut high = vec![0i32; max_dim];
    let mut out = vec![0i32; max_dim];

    for level in 1..=depth {
        let sw = width >> (depth - level + 1);
        let sh = height >> (depth - level + 1);
        let w2 = sw * 2;
        let h2 = sh * 2;

        // 1. Vertical synthesis across each of the `2 * sw` columns (no shift after vertical pass).
        for x in 0..w2 {
            for y in 0..sh {
                low[y] = grid[y * width + x];
                high[y] = grid[(sh + y) * width + x];
            }
            synthesize_1d(&low[..sh], &high[..sh], 0, steps, &mut out[..h2]);
            for y in 0..h2 {
                grid[y * width + x] = out[y];
            }
        }

        // 2. Horizontal synthesis across each of the `2 * sh` rows (applying `filter_bit_shift`).
        for y in 0..h2 {
            let row = &mut grid[y * width..y * width + w2];
            low[..sw].copy_from_slice(&row[..sw]);
            high[..sw].copy_from_slice(&row[sw..w2]);
            synthesize_1d(&low[..sw], &high[..sw], shift, steps, &mut out[..w2]);
            row.copy_from_slice(&out[..w2]);
        }
    }
}

/// In-place 2D forward Discrete Wavelet Transform (analysis) over a `width × height` sample grid
/// (`stride == width`), producing `depth` levels of subbands in quadrant layout.
pub fn forward_dwt_2d(grid: &mut [i32], width: usize, height: usize, depth: usize, filter: WaveletFilter) {
    let steps = synthesis_steps(filter);
    let shift = filter.filter_bit_shift();
    let max_dim = width.max(height);
    let mut inp = vec![0i32; max_dim];
    let mut work = vec![0i32; max_dim];
    let mut low = vec![0i32; max_dim];
    let mut high = vec![0i32; max_dim];

    for level in (1..=depth).rev() {
        let sw = width >> (depth - level + 1);
        let sh = height >> (depth - level + 1);
        let w2 = sw * 2;
        let h2 = sh * 2;

        // 1. Horizontal analysis across each of the `2 * sh` rows (applying `filter_bit_shift`).
        for y in 0..h2 {
            let row = &mut grid[y * width..y * width + w2];
            inp[..w2].copy_from_slice(row);
            analyze_1d(&inp[..w2], shift, steps, &mut work[..w2], &mut low[..sw], &mut high[..sw]);
            row[..sw].copy_from_slice(&low[..sw]);
            row[sw..w2].copy_from_slice(&high[..sw]);
        }

        // 2. Vertical analysis across each of the `2 * sw` columns (shift = 0).
        for x in 0..w2 {
            for y in 0..h2 {
                inp[y] = grid[y * width + x];
            }
            analyze_1d(&inp[..h2], 0, steps, &mut work[..h2], &mut low[..sh], &mut high[..sh]);
            for y in 0..sh {
                grid[y * width + x] = low[y];
                grid[(sh + y) * width + x] = high[y];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_and_inverse_dwt_roundtrip_all_filters() {
        let (w, h, depth) = (32usize, 16usize, 3usize);
        for idx in 0..=6 {
            let filter = WaveletFilter::from_index(idx).expect("wavelet");
            // Integer-reversible filters (0..=4) invert exactly on smooth test signals.
            let orig: Vec<i32> = (0..w * h).map(|k| ((k * 17 + 31) % 200) as i32 - 100).collect();
            let mut buf = orig.clone();
            forward_dwt_2d(&mut buf, w, h, depth, filter);
            inverse_dwt_2d(&mut buf, w, h, depth, filter);
            if idx <= 4 {
                assert_eq!(buf, orig, "filter {filter:?} must be bit-exact reversible");
            } else {
                let max_err = buf.iter().zip(&orig).map(|(a, b)| (a - b).abs()).max().unwrap_or(0);
                assert!(max_err <= 8, "filter {filter:?} max roundtrip error {max_err}");
            }
        }
    }

    #[test]
    fn synthesis_shift_rounding_does_not_overflow() {
        let mut out = [0; 2];
        synthesize_1d(&[i32::MAX], &[i32::MAX], 1, &[], &mut out);
        assert_eq!(out, [1_073_741_824, 1_073_741_824]);
    }
}
