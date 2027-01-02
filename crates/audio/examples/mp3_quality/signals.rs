//! Reference inputs, generated here so they need no fixture files and no licence: each one
//! stresses one thing an MP3 encoder can get wrong. The recipes are fixed (a fixed-seed noise
//! generator, fixed frequencies), so two runs on one machine give the same samples. Across
//! platforms the tonal signals may differ in the last bit, because `f64::sin` and `exp` are not
//! guaranteed to round the same everywhere; the report prints a hash of each quantized input so
//! a changed input can be told apart from a changed encoder.

use std::f64::consts::TAU;

/// Seconds per signal.
const SECONDS: f64 = 6.0;

/// One reference input.
pub struct Signal {
    /// Short name, used in file names and the report.
    pub name: &'static str,
    /// What it checks.
    pub about: &'static str,
    /// One `Vec` per channel (1 or 2).
    pub channels: Vec<Vec<f32>>,
    /// Sample indices where a transient starts after digital silence (for the pre-echo metric).
    pub onsets: Vec<usize>,
}

/// A small deterministic generator (64-bit LCG, top bits), uniform in -1..1.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
    }
}

fn len(rate: u32) -> usize {
    (SECONDS * f64::from(rate)) as usize
}

/// Onsets every half second from 0.25 s. After the first, a click follows 0.47 s of silence and a
/// pluck, which sounds for 0.45 s, only 0.05 s.
fn onset_times(rate: u32) -> Vec<usize> {
    (0..11).map(|k| ((0.25 + 0.5 * f64::from(k)) * f64::from(rate)) as usize).collect()
}

/// Every reference input at `rate`.
pub fn all(rate: u32) -> Vec<Signal> {
    vec![clicks(rate), plucks(rate, 1.0, "plucks"), chord(rate), stereo(rate), plucks(rate, 0.001, "quiet"), sweep(rate), pink(rate)]
}

/// Short noise bursts with a sharp attack after silence: the classic pre-echo case.
fn clicks(rate: u32) -> Signal {
    let n = len(rate);
    let mut out = vec![0.0f32; n];
    let mut noise = Noise(1);
    let onsets = onset_times(rate);
    let decay = f64::from(rate) * 0.004; // 4 ms time constant
    for &o in &onsets {
        for i in 0..(f64::from(rate) * 0.03) as usize {
            if let Some(s) = out.get_mut(o + i) {
                *s = (0.7 * noise.next() * (-(i as f64) / decay).exp()) as f32;
            }
        }
    }
    Signal { name: "clicks", about: "noise bursts with a sharp attack after silence (pre-echo)", channels: vec![out], onsets }
}

/// Struck bell-like tones: inharmonic decaying partials after silence (pre-echo on tonal attacks,
/// and tonal masking). `gain` scales it; at 0.001 (-60 dBFS) it is the low-level case.
fn plucks(rate: u32, gain: f64, name: &'static str) -> Signal {
    let n = len(rate);
    let mut out = vec![0.0f32; n];
    let onsets = onset_times(rate);
    let r = f64::from(rate);
    let roots = [523.25, 659.25, 783.99, 1046.5, 392.0, 587.33, 880.0, 698.46, 493.88, 1174.66, 440.0];
    let ratios = [1.0, 2.76, 5.40, 8.93];
    for (k, &o) in onsets.iter().enumerate() {
        let f0 = roots[k % roots.len()];
        for i in 0..(0.45 * r) as usize {
            let t = i as f64 / r;
            let mut v = 0.0;
            for (p, &ratio) in ratios.iter().enumerate() {
                let f = f0 * ratio;
                if f < 0.45 * r {
                    v += (TAU * f * t).sin() * (-t * (6.0 + 6.0 * p as f64)).exp() / (1.0 + p as f64);
                }
            }
            if let Some(s) = out.get_mut(o + i) {
                *s = (0.45 * gain * v) as f32;
            }
        }
    }
    let about = if gain < 0.01 {
        "the plucks at -60 dBFS (noise and dropped bands at low level)"
    } else {
        "bell-like tones after silence (tonal attacks, tonal masking)"
    };
    Signal { name, about, channels: vec![out], onsets }
}

/// A sustained chord with slow vibrato: stationary tonal material, where noise between the
/// partials is easiest to hear.
fn chord(rate: u32) -> Signal {
    let r = f64::from(rate);
    let freqs = [220.0, 277.18, 329.63, 440.0, 554.37];
    let out = (0..len(rate))
        .map(|i| {
            let t = i as f64 / r;
            let vib = 1.0 + 0.003 * (TAU * 5.0 * t).sin();
            let v: f64 = freqs.iter().enumerate().map(|(k, f)| (TAU * f * vib * t + k as f64).sin() * 0.12 / (1.0 + 0.3 * k as f64)).sum();
            v as f32
        })
        .collect();
    Signal { name: "chord", about: "a sustained chord with vibrato (noise between tonal partials)", channels: vec![out], onsets: Vec::new() }
}

/// Five tones panned from hard left to hard right, a decorrelated noise bed and a component
/// only in the side signal: the stereo image a joint-stereo decision can collapse.
fn stereo(rate: u32) -> Signal {
    let r = f64::from(rate);
    let n = len(rate);
    let mut left = vec![0.0f32; n];
    let mut right = vec![0.0f32; n];
    let (mut nl, mut nr) = (Noise(7), Noise(11));
    let tones = [(330.0, 0.0), (495.0, 0.25), (660.0, 0.5), (880.0, 0.75), (1320.0, 1.0)];
    for i in 0..n {
        let t = i as f64 / r;
        let (mut l, mut rr) = (0.0, 0.0);
        for (k, &(f, pan)) in tones.iter().enumerate() {
            let s = (TAU * f * t + k as f64).sin() * 0.08;
            let a = pan * std::f64::consts::FRAC_PI_2;
            l += s * a.cos();
            rr += s * a.sin();
        }
        let side = (TAU * 2000.0 * t).sin() * 0.03;
        left[i] = (l + 0.02 * nl.next() + side) as f32;
        right[i] = (rr + 0.02 * nr.next() - side) as f32;
    }
    Signal {
        name: "stereo",
        about: "panned tones, a decorrelated bed and a side-only tone (stereo image)",
        channels: vec![left, right],
        onsets: Vec::new(),
    }
}

/// A logarithmic sine sweep 20 Hz - 20 kHz at -12 dBFS.
fn sweep(rate: u32) -> Signal {
    let r = f64::from(rate);
    let n = len(rate);
    let (f1, f2) = (20.0f64, 20_000.0f64.min(0.45 * r));
    let k = (f2 / f1).ln();
    let out = (0..n)
        .map(|i| {
            let t = i as f64 / r;
            let phase = TAU * f1 * SECONDS / k * ((t / SECONDS * k).exp() - 1.0);
            (0.25 * phase.sin()) as f32
        })
        .collect();
    Signal { name: "sweep", about: "a log sine sweep 20 Hz - 20 kHz at -12 dBFS", channels: vec![out], onsets: Vec::new() }
}

/// Pink noise at about -18 dBFS RMS (Paul Kellet's economy filter on white noise): the whole band
/// at once, for the high-frequency cut-off.
fn pink(rate: u32) -> Signal {
    let mut noise = Noise(3);
    let (mut b0, mut b1, mut b2) = (0.0f64, 0.0f64, 0.0f64);
    let out = (0..len(rate))
        .map(|_| {
            let w = noise.next();
            b0 = 0.99765 * b0 + w * 0.099_046;
            b1 = 0.96300 * b1 + w * 0.296_516_4;
            b2 = 0.57000 * b2 + w * 1.052_691_3;
            ((b0 + b1 + b2 + w * 0.1848) * 0.05) as f32
        })
        .collect();
    Signal { name: "pink", about: "pink noise (high-frequency cut-off)", channels: vec![out], onsets: Vec::new() }
}
