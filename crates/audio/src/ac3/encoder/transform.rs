//! Long-block analysis transform, ETSI TS 102 366 §7.2.3.
use std::sync::OnceLock;

/// Analysis matrix includes the window and −2/N normalization (N=512).
/// Cached rather than evaluating trigonometric functions for each audio block.
fn matrix() -> &'static Vec<[f32; 512]> {
    static MATRIX: OnceLock<Vec<[f32; 512]>> = OnceLock::new();
    MATRIX.get_or_init(|| {
        let window = super::super::window();
        (0..256)
            .map(|k| {
                std::array::from_fn(|n| {
                    let w = if n < 256 { window[n] } else { window[511 - n] };
                    let phase = std::f64::consts::PI / 1024.0 * ((2 * n + 1) * (2 * k + 1)) as f64 + std::f64::consts::PI / 4.0 * (2 * k + 1) as f64;
                    (-phase.cos() * f64::from(w) / 256.0) as f32
                })
            })
            .collect()
    })
}

pub(super) fn analysis_long(input: &[f32; 512]) -> [f32; 256] {
    std::array::from_fn(|k| matrix()[k].iter().zip(input).map(|(&a, &b)| f64::from(a) * f64::from(b)).sum::<f64>() as f32)
}

/// Six-pole Butterworth low-pass at 120 Hz, before LFE analysis/downsampling.
/// Cascaded second-order sections retain stability and streaming continuity.
pub(super) struct LowPass {
    sections: [Biquad; 3],
}
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}
impl LowPass {
    pub(super) fn new(rate: u32) -> Self {
        let omega = std::f64::consts::TAU * 120.0 / f64::from(rate);
        Self {
            sections: [0.5176380902050415, std::f64::consts::FRAC_1_SQRT_2, 1.9318516525781366].map(|q| {
                let alpha = omega.sin() / (2.0 * q);
                let a0 = 1.0 + alpha;
                let b0 = (1.0 - omega.cos()) * 0.5 / a0;
                Biquad { b: [b0, 2.0 * b0, b0], a: [-2.0 * omega.cos() / a0, (1.0 - alpha) / a0], z: [0.0; 2] }
            }),
        }
    }
    pub(super) fn process(&mut self, input: f32) -> f32 {
        let mut value = f64::from(input);
        for section in &mut self.sections {
            value = section.process(value);
        }
        value as f32
    }
}

impl Biquad {
    /// Transposed direct form II.
    fn process(&mut self, value: f64) -> f64 {
        let output = self.b[0] * value + self.z[0];
        self.z[0] = self.b[1] * value - self.a[0] * output + self.z[1];
        self.z[1] = self.b[2] * value - self.a[1] * output;
        output
    }
}

/// Short transforms use the same 512-sample window but two 256-point
/// cosine transforms with alpha = -1, +1, interleaved in the bitstream.
fn short_matrix() -> &'static Vec<[f32; 256]> {
    static MATRIX: OnceLock<Vec<[f32; 256]>> = OnceLock::new();
    MATRIX.get_or_init(|| {
        let window = super::super::window();
        (0..256)
            .map(|index| {
                let half = index % 2;
                let k = index / 2;
                std::array::from_fn(|n| {
                    let w = if half == 0 { window[n] } else { window[255 - n] };
                    let phase = std::f64::consts::PI / 512.0 * ((2 * n + 1) * (2 * k + 1)) as f64
                        + std::f64::consts::PI / 2.0 * (2 * k + 1) as f64 * half as f64;
                    (-phase.cos() * f64::from(w) / 128.0) as f32
                })
            })
            .collect()
    })
}

pub(super) fn analysis(input: &[f32; 512], short: bool) -> [f32; 256] {
    if !short {
        return analysis_long(input);
    }
    std::array::from_fn(|k| {
        let offset = (k % 2) * 256;
        short_matrix()[k].iter().zip(&input[offset..offset + 256]).map(|(&a, &b)| f64::from(a) * f64::from(b)).sum::<f64>() as f32
    })
}

/// The transient detector of §7.2.2 for one channel: a high-pass filter at 8 kHz, then the peaks
/// of the newest 256 samples at three time scales (256, 128 and 64 samples), each compared with
/// the peak of the segment before it. Only an onset in the second half of a block's 512-sample
/// window switches that block to short transforms; low-frequency waveforms alone never do.
pub(super) struct TransientDetector {
    filter: [Biquad; 2],
    /// The last segment's peak of each level from the previous 256 samples (`P[j][0]`).
    previous: [f64; 3],
}

impl TransientDetector {
    /// Peak ratios beyond these, per level, mark an onset (`T[j]`).
    const THRESHOLDS: [f64; 3] = [0.1, 0.075, 0.05];
    /// Below this high-passed peak a block is treated as silence and stays long.
    const SILENCE: f64 = 100.0 / 32768.0;

    pub(super) fn new(rate: u32) -> Self {
        let omega = std::f64::consts::TAU * 8000.0 / f64::from(rate);
        // Fourth-order Butterworth high-pass as two cascaded sections.
        let filter = [0.541_196_100_146_197, 1.306_562_964_876_376_5].map(|q| {
            let alpha = omega.sin() / (2.0 * q);
            let a0 = 1.0 + alpha;
            let b0 = (1.0 + omega.cos()) * 0.5 / a0;
            Biquad { b: [b0, -2.0 * b0, b0], a: [-2.0 * omega.cos() / a0, (1.0 - alpha) / a0], z: [0.0; 2] }
        });
        Self { filter, previous: [0.0; 3] }
    }

    /// Feed the next 256 samples; true when they hold an onset.
    pub(super) fn process(&mut self, input: &[f32]) -> bool {
        let mut filtered = [0f64; 256];
        for (out, &value) in filtered.iter_mut().zip(input) {
            let mut v = f64::from(value);
            for section in &mut self.filter {
                v = section.process(v);
            }
            *out = v.abs();
        }
        let mut transient = false;
        let silent = filtered.iter().copied().fold(0.0, f64::max) < Self::SILENCE;
        for (level, (&threshold, previous)) in Self::THRESHOLDS.iter().zip(&mut self.previous).enumerate() {
            let length = 256 >> level;
            for segment in filtered.chunks(length) {
                let peak = segment.iter().copied().fold(0.0, f64::max);
                if !silent && peak * threshold > *previous {
                    transient = true;
                }
                *previous = peak;
            }
        }
        transient
    }
}
