//! One-click audio cleanup building blocks: mains de-hum, a soft noise gate, a de-esser,
//! sidechain auto-ducking, and multi-microphone phase/level matching.
//!
//! Everything here is plain per-sample DSP over [`AudioBuffer`]s (no allocation surprises beyond
//! the output buffer, no panics on silent/empty input): biquad notch filters for hum,
//! envelope-follower gain control for the gate/ducking, a high-frequency sidechain for the
//! de-esser, Pearson correlation for phase, and RMS gains for level matching. Processors are
//! per-channel state machines (one instance per channel), with whole-buffer helpers that build
//! them for you.

use crate::AudioBuffer;
use std::f64::consts::TAU;

// --------------------------------------------------------------------------- biquad notch

/// A biquad section in transposed direct-form II, as used for the hum notches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    /// RBJ notch at `freq_hz` with quality `q` for `sample_rate`. A frequency at or past
    /// Nyquist (or a non-positive rate) yields the identity section, never NaNs.
    pub fn notch(sample_rate: u32, freq_hz: f64, q: f64) -> Self {
        let identity = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z1: 0.0, z2: 0.0 };
        if sample_rate == 0 || !positive(freq_hz) || !positive(q) {
            return identity;
        }
        let fs = f64::from(sample_rate);
        if freq_hz >= fs / 2.0 {
            return identity;
        }
        let w0 = TAU * freq_hz / fs;
        let alpha = w0.sin() / (2.0 * q);
        let cos = w0.cos();
        let a0 = 1.0 + alpha;
        Self { b0: 1.0 / a0, b1: -2.0 * cos / a0, b2: 1.0 / a0, a1: -2.0 * cos / a0, a2: (1.0 - alpha) / a0, z1: 0.0, z2: 0.0 }
    }

    /// Run one sample through the section.
    pub fn process(&mut self, x: f32) -> f32 {
        let x = if x.is_finite() { f64::from(x) } else { 0.0 };
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y as f32
    }
}

/// De-hum settings: which mains frequency to hunt and how many harmonics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeHumConfig {
    /// Mains frequency, 50 or 60 Hz in practice.
    pub mains_hz: f64,
    /// Number of harmonics to notch, fundamental included (50, 100, 150, 200 for 4).
    pub harmonics: usize,
    /// Notch quality factor; higher is narrower (and rings longer).
    pub q: f64,
}

impl Default for DeHumConfig {
    fn default() -> Self {
        Self { mains_hz: 50.0, harmonics: 4, q: 30.0 }
    }
}

/// A chain of hum notches for one channel.
#[derive(Clone, Debug)]
pub struct DeHum {
    filters: Vec<Biquad>,
}

impl DeHum {
    /// A chain for `config` at `sample_rate` (harmonics at/above Nyquist are skipped).
    pub fn new(sample_rate: u32, config: DeHumConfig) -> Self {
        let mut filters = Vec::new();
        if sample_rate > 0 {
            for k in 1..=config.harmonics.max(1) {
                let f = config.mains_hz * k as f64;
                if f < f64::from(sample_rate) / 2.0 {
                    filters.push(Biquad::notch(sample_rate, f, config.q));
                }
            }
        }
        Self { filters }
    }

    /// Process one channel in place.
    pub fn process_channel(&mut self, samples: &mut [f32]) {
        for s in samples.iter_mut() {
            let mut x = *s;
            for f in &mut self.filters {
                x = f.process(x);
            }
            *s = x;
        }
    }
}

/// Remove mains hum (and its first harmonics) from every channel of `buffer`.
pub fn dehum_buffer(buffer: &AudioBuffer, config: DeHumConfig) -> AudioBuffer {
    let mut out = buffer.clone();
    for ch in &mut out.channels {
        DeHum::new(buffer.sample_rate, config).process_channel(ch);
    }
    out
}

// --------------------------------------------------------------------------- envelope/gate

fn env_coeff(sample_rate: u32, ms: f64) -> f64 {
    if sample_rate == 0 || !positive(ms) {
        return 0.0;
    }
    (-1.0 / (f64::from(sample_rate) * ms / 1000.0)).exp()
}

/// A peak envelope follower with separate attack/release times.
#[derive(Clone, Copy, Debug)]
pub struct EnvelopeFollower {
    attack: f64,
    release: f64,
    state: f64,
}

impl EnvelopeFollower {
    /// A follower for `sample_rate` with the given attack/release in milliseconds.
    pub fn new(sample_rate: u32, attack_ms: f64, release_ms: f64) -> Self {
        Self { attack: env_coeff(sample_rate, attack_ms), release: env_coeff(sample_rate, release_ms), state: 0.0 }
    }

    /// Feed one sample; returns the envelope after it.
    pub fn process(&mut self, x: f32) -> f64 {
        let level = if x.is_finite() { f64::from(x.abs()) } else { 0.0 };
        let coeff = if level > self.state { self.attack } else { self.release };
        self.state = coeff * self.state + (1.0 - coeff) * level;
        self.state
    }
}

/// Soft noise gate/expander settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseGateConfig {
    /// Envelope level (dBFS) above which the gate is open.
    pub threshold_dbfs: f64,
    /// Gain reduction applied when fully closed, in dB (positive number, e.g. 40).
    pub closed_reduction_db: f64,
    /// Attack time in ms (closing is the release; opening uses attack).
    pub attack_ms: f64,
    /// Release time in ms (how fast the gate closes), as an envelope time constant.
    pub release_ms: f64,
    /// Hold time in ms: how long the gate stays open after the level drops below threshold.
    pub hold_ms: f64,
}

impl Default for NoiseGateConfig {
    fn default() -> Self {
        Self { threshold_dbfs: -45.0, closed_reduction_db: 40.0, attack_ms: 5.0, release_ms: 35.0, hold_ms: 60.0 }
    }
}

/// A soft downward gate for one channel: loud passages pass untouched, quiet ones are pushed
/// toward the closed reduction with smoothed gain (no click edges).
#[derive(Clone, Debug)]
pub struct NoiseGate {
    cfg: NoiseGateConfig,
    env: EnvelopeFollower,
    gain_db: f64,
    hold_left: u32,
    sample_rate: u32,
}

impl NoiseGate {
    /// A gate for `sample_rate` with `config`.
    pub fn new(sample_rate: u32, config: NoiseGateConfig) -> Self {
        Self {
            cfg: config,
            env: EnvelopeFollower::new(sample_rate, 1.0, config.release_ms),
            gain_db: -config.closed_reduction_db.max(0.0),
            hold_left: 0,
            sample_rate,
        }
    }

    /// Gate one channel, returning the processed samples.
    pub fn process_channel(&mut self, samples: &[f32]) -> Vec<f32> {
        let open_coeff = env_coeff(self.sample_rate, self.cfg.attack_ms);
        let close_coeff = env_coeff(self.sample_rate, self.cfg.release_ms);
        let hold_frames = (self.cfg.hold_ms.max(0.0) / 1000.0 * f64::from(self.sample_rate)) as u32;
        let mut out = Vec::with_capacity(samples.len());
        for &x in samples {
            let level = self.env.process(x);
            let level_db = if level > 0.0 { 20.0 * level.log10() } else { f64::NEG_INFINITY };
            if level_db >= self.cfg.threshold_dbfs {
                self.hold_left = hold_frames;
            }
            let target = if self.hold_left > 0 {
                if level_db < self.cfg.threshold_dbfs {
                    self.hold_left = self.hold_left.saturating_sub(1);
                }
                0.0
            } else {
                -self.cfg.closed_reduction_db.max(0.0)
            };
            let coeff = if target > self.gain_db { open_coeff } else { close_coeff };
            self.gain_db = coeff * self.gain_db + (1.0 - coeff) * target;
            let gain = db_to_linear(self.gain_db);
            out.push(if x.is_finite() { x * gain as f32 } else { x });
        }
        out
    }
}

/// Gate every channel of `buffer`.
pub fn noise_gate_buffer(buffer: &AudioBuffer, config: NoiseGateConfig) -> AudioBuffer {
    let mut out = buffer.clone();
    for ch in &mut out.channels {
        *ch = NoiseGate::new(buffer.sample_rate, config).process_channel(ch);
    }
    out
}

// --------------------------------------------------------------------------- de-esser

/// De-esser settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeEsserConfig {
    /// High-frequency content above this (Hz) drives the sidechain.
    pub sidechain_hz: f64,
    /// Sidechain envelope (dBFS) above which gain reduction starts.
    pub threshold_dbfs: f64,
    /// Most reduction allowed, in dB (positive number).
    pub max_reduction_db: f64,
    /// Attack time in ms (how fast reduction engages), as an envelope time constant.
    pub attack_ms: f64,
    /// Release time in ms (how fast gain recovers), as an envelope time constant.
    pub release_ms: f64,
}

impl Default for DeEsserConfig {
    fn default() -> Self {
        Self { sidechain_hz: 4000.0, threshold_dbfs: -30.0, max_reduction_db: 12.0, attack_ms: 1.0, release_ms: 60.0 }
    }
}

/// A simple de-esser for one channel: a one-pole high-pass sidechain watches sibilance energy;
/// when it crosses the threshold the signal gain is pulled down (smoothly, capped).
#[derive(Clone, Debug)]
pub struct DeEsser {
    cfg: DeEsserConfig,
    alpha: f64,
    hp_prev_in: f64,
    hp_prev_out: f64,
    env: EnvelopeFollower,
    attack_coeff: f64,
    release_coeff: f64,
    gain_db: f64,
}

impl DeEsser {
    /// A de-esser for `sample_rate` with `config`.
    pub fn new(sample_rate: u32, config: DeEsserConfig) -> Self {
        let alpha = if sample_rate == 0 {
            1.0
        } else {
            let rc = 1.0 / (TAU * config.sidechain_hz.max(1.0));
            let dt = 1.0 / f64::from(sample_rate);
            dt / (rc + dt)
        };
        Self {
            cfg: config,
            alpha,
            hp_prev_in: 0.0,
            hp_prev_out: 0.0,
            env: EnvelopeFollower::new(sample_rate, config.attack_ms, config.release_ms),
            attack_coeff: env_coeff(sample_rate, config.attack_ms),
            release_coeff: env_coeff(sample_rate, config.release_ms),
            gain_db: 0.0,
        }
    }

    /// De-ess one channel, returning the processed samples.
    pub fn process_channel(&mut self, samples: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(samples.len());
        for &x in samples {
            let xf = if x.is_finite() { f64::from(x) } else { 0.0 };
            let hp = self.alpha * (self.hp_prev_out + xf - self.hp_prev_in);
            self.hp_prev_in = xf;
            self.hp_prev_out = hp;
            let level = self.env.process(hp as f32);
            let level_db = if level > 0.0 { 20.0 * level.log10() } else { f64::NEG_INFINITY };
            let target = if level_db > self.cfg.threshold_dbfs {
                -((level_db - self.cfg.threshold_dbfs).min(self.cfg.max_reduction_db.max(0.0)))
            } else {
                0.0
            };
            let coeff = if target < self.gain_db { self.attack_coeff } else { self.release_coeff };
            self.gain_db = coeff * self.gain_db + (1.0 - coeff) * target;
            out.push((xf * db_to_linear(self.gain_db)) as f32);
        }
        out
    }
}

/// De-ess every channel of `buffer`.
pub fn deesse_buffer(buffer: &AudioBuffer, config: DeEsserConfig) -> AudioBuffer {
    let mut out = buffer.clone();
    for ch in &mut out.channels {
        *ch = DeEsser::new(buffer.sample_rate, config).process_channel(ch);
    }
    out
}

// --------------------------------------------------------------------------- ducking

/// Auto-ducking settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DuckConfig {
    /// Sidechain envelope (dBFS) above which ducking engages.
    pub threshold_dbfs: f64,
    /// How far to pull the music down while ducked, in dB (positive number).
    pub duck_db: f64,
    /// Attack time in ms (how fast ducking engages), as an envelope time constant.
    pub attack_ms: f64,
    /// Release time in ms (how fast the music returns), as an envelope time constant.
    pub release_ms: f64,
}

impl Default for DuckConfig {
    fn default() -> Self {
        Self { threshold_dbfs: -35.0, duck_db: 8.0, attack_ms: 10.0, release_ms: 180.0 }
    }
}

/// Duck `music` under `sidechain` (voice): while the sidechain envelope is over threshold the
/// music gain drops by `duck_db`, with attack/release smoothing. Lengths follow the shorter
/// buffer; extra music frames pass at unity gain.
pub fn duck_buffer(music: &AudioBuffer, sidechain: &AudioBuffer, config: DuckConfig) -> AudioBuffer {
    let rate = music.sample_rate;
    let frames = music.frames().min(sidechain.frames());
    let mut env = EnvelopeFollower::new(rate, 2.0, config.release_ms);
    let open_coeff = env_coeff(rate, config.attack_ms);
    let close_coeff = env_coeff(rate, config.release_ms);
    let mut gain_db = 0.0f64;
    let mut gains: Vec<f64> = Vec::with_capacity(frames);
    for i in 0..frames {
        let level = sidechain.channels.iter().map(|c| c.get(i).copied().unwrap_or(0.0)).fold(0.0f32, |a, b| a.max(b.abs()));
        let env_level = env.process(level);
        let env_db = if env_level > 0.0 { 20.0 * env_level.log10() } else { f64::NEG_INFINITY };
        let target = if env_db >= config.threshold_dbfs { -config.duck_db.max(0.0) } else { 0.0 };
        let coeff = if target < gain_db { open_coeff } else { close_coeff };
        gain_db = coeff * gain_db + (1.0 - coeff) * target;
        gains.push(db_to_linear(gain_db));
    }
    let mut out = music.clone();
    for ch in &mut out.channels {
        for (i, s) in ch.iter_mut().enumerate() {
            if let Some(&g) = gains.get(i)
                && s.is_finite()
            {
                *s = (*s as f64 * g) as f32;
            }
        }
    }
    out
}

// --------------------------------------------------------------------------- phase & levels

/// Pearson correlation of two sample slices over their shared finite prefix length.
/// `0.0` when either side is silent/constant — that is "no evidence", not "in phase".
pub fn channel_correlation(a: &[f32], b: &[f32]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let (mut sa, mut sb, mut saa, mut sbb, mut sab, mut count) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0u64);
    for i in 0..n {
        let (x, y) = (a[i], b[i]);
        if x.is_finite() && y.is_finite() {
            let (x, y) = (f64::from(x), f64::from(y));
            sa += x;
            sb += y;
            saa += x * x;
            sbb += y * y;
            sab += x * y;
            count += 1;
        }
    }
    if count == 0 {
        return 0.0;
    }
    let n = count as f64;
    let cov = sab - sa * sb / n;
    let va = saa - sa * sa / n;
    let vb = sbb - sb * sb / n;
    if va <= 0.0 || vb <= 0.0 {
        return 0.0;
    }
    (cov / (va.sqrt() * vb.sqrt())).clamp(-1.0, 1.0)
}

/// Phase relationship between two channels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhaseReport {
    /// Pearson correlation (`-1` opposite polarity, `+1` identical direction).
    pub correlation: f64,
    /// `correlation < -0.3`: the channels fight each other; flipping one fixes it.
    pub inverted: bool,
}

/// Check the phase relationship of two channels.
pub fn phase_check(a: &[f32], b: &[f32]) -> PhaseReport {
    let correlation = channel_correlation(a, b);
    PhaseReport { correlation, inverted: correlation < -0.3 }
}

/// Flip every sample's polarity in place.
pub fn flip_polarity(samples: &mut [f32]) {
    for s in samples.iter_mut() {
        if s.is_finite() {
            *s = -*s;
        }
    }
}

/// RMS level of `samples` in dBFS; `-∞` for empty/silent input.
pub fn rms_dbfs(samples: &[f32]) -> f64 {
    let mut sum = 0.0f64;
    let mut count = 0u64;
    for &s in samples {
        if s.is_finite() {
            sum += f64::from(s) * f64::from(s);
            count += 1;
        }
    }
    if count == 0 || sum <= 0.0 { f64::NEG_INFINITY } else { 10.0 * (sum / count as f64).log10() }
}

/// Linear gains that bring each buffer's RMS to `target_dbfs` (`None` targets the loudest
/// buffer's RMS). Silent buffers get unity gain — there is nothing to match.
pub fn level_match_gains(buffers: &[AudioBuffer], target_dbfs: Option<f64>) -> Vec<f64> {
    let levels: Vec<f64> = buffers.iter().map(buffer_rms_dbfs).collect();
    let target = target_dbfs.unwrap_or_else(|| levels.iter().copied().filter(|v| v.is_finite()).fold(f64::NEG_INFINITY, f64::max));
    levels.iter().map(|&level| if level.is_finite() && target.is_finite() { db_to_linear(target - level) } else { 1.0 }).collect()
}

/// Match every buffer's RMS level to `target_dbfs` (or the loudest buffer's level), returning
/// the adjusted copies.
pub fn match_levels(buffers: &[AudioBuffer], target_dbfs: Option<f64>) -> Vec<AudioBuffer> {
    let gains = level_match_gains(buffers, target_dbfs);
    buffers
        .iter()
        .zip(&gains)
        .map(|(b, &g)| {
            let mut out = b.clone();
            if g != 1.0 {
                for ch in &mut out.channels {
                    for s in ch.iter_mut() {
                        if s.is_finite() {
                            *s = (*s as f64 * g) as f32;
                        }
                    }
                }
            }
            out
        })
        .collect()
}

fn buffer_rms_dbfs(buffer: &AudioBuffer) -> f64 {
    let frames = buffer.frames();
    let mut sum = 0.0f64;
    let mut count = 0u64;
    for ch in &buffer.channels {
        for &s in ch.iter().take(frames) {
            if s.is_finite() {
                sum += f64::from(s) * f64::from(s);
                count += 1;
            }
        }
    }
    if count == 0 || sum <= 0.0 { f64::NEG_INFINITY } else { 10.0 * (sum / count as f64).log10() }
}

fn positive(v: f64) -> bool {
    v.partial_cmp(&0.0) == Some(std::cmp::Ordering::Greater)
}

fn db_to_linear(db: f64) -> f64 {
    if db.is_finite() {
        10f64.powf(db / 20.0)
    } else if db == f64::NEG_INFINITY {
        0.0
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn sine(freq: f64, amp: f64, secs: f64) -> Vec<f32> {
        let n = (secs * f64::from(RATE)) as usize;
        (0..n).map(|i| (amp * (TAU * freq * i as f64 / f64::from(RATE)).sin()) as f32).collect()
    }

    fn mix(a: &[f32], b: &[f32]) -> Vec<f32> {
        a.iter().zip(b).map(|(x, y)| x + y).collect()
    }

    fn amp_at(samples: &[f32], freq: f64, from: usize) -> f64 {
        // Least-squares amplitude of `freq` over samples[from..] (both quadratures).
        let (mut re, mut im, mut count) = (0.0f64, 0.0f64, 0u64);
        for (k, &x) in samples.iter().skip(from).enumerate() {
            let i = from + k;
            let ph = TAU * freq * i as f64 / f64::from(RATE);
            re += f64::from(x) * ph.cos();
            im += f64::from(x) * ph.sin();
            count += 1;
        }
        if count == 0 {
            return 0.0;
        }
        2.0 * (re * re + im * im).sqrt() / count as f64
    }

    fn rms_of(samples: &[f32]) -> f64 {
        if samples.is_empty() { 0.0 } else { samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum::<f64>() / samples.len() as f64 }
    }

    fn buffer(channels: Vec<Vec<f32>>) -> AudioBuffer {
        AudioBuffer { sample_rate: RATE, channels }
    }

    #[test]
    fn dehum_removes_50_hz_and_keeps_the_program() {
        let hum = sine(50.0, 0.4, 1.0);
        let program = sine(440.0, 0.3, 1.0);
        let input = buffer(vec![mix(&hum, &program)]);
        let settle = RATE as usize / 2;
        let before_hum = amp_at(&input.channels[0], 50.0, settle);
        let out = dehum_buffer(&input, DeHumConfig { mains_hz: 50.0, harmonics: 4, q: 30.0 });
        let after_hum = amp_at(&out.channels[0], 50.0, settle);
        let after_prog = amp_at(&out.channels[0], 440.0, settle);
        assert!(before_hum > 0.35, "hum present before: {before_hum}");
        assert!(after_hum < before_hum * 0.15, "50 Hz {before_hum} -> {after_hum}");
        assert!(after_prog > 0.24, "440 Hz program survives: {after_prog}");
        // 60 Hz mains works the same way.
        let input60 = buffer(vec![mix(&sine(60.0, 0.4, 1.0), &program)]);
        let out60 = dehum_buffer(&input60, DeHumConfig { mains_hz: 60.0, harmonics: 4, q: 30.0 });
        assert!(amp_at(&out60.channels[0], 60.0, settle) < 0.06);
    }

    #[test]
    fn gate_suppresses_the_quiet_between_bursts() {
        let mut signal = sine(440.0, 0.5, 0.4);
        signal.extend((0..RATE as usize / 2).map(|i| (0.001 * (i as f64 * 0.3).sin()) as f32)); // -60 dBFS bed
        signal.extend(sine(440.0, 0.5, 0.4));
        let out = noise_gate_buffer(&buffer(vec![signal.clone()]), NoiseGateConfig::default());
        let rate = RATE as usize;
        let loud_before = rms_of(&signal[rate / 10..rate / 5]);
        let loud_after = rms_of(&out.channels[0][rate / 10..rate / 5]);
        // The bed runs 0.4s..0.9s; measure its later part, after the envelope has decayed
        // through the hold and the gate has closed (the first part is the release tail).
        let bed_before = rms_of(&signal[rate * 4 / 5..rate * 9 / 10]);
        let bed_after = rms_of(&out.channels[0][rate * 4 / 5..rate * 9 / 10]);
        assert!(loud_after > loud_before * 0.7, "loud passes: {loud_before} -> {loud_after}");
        assert!(bed_after < bed_before * 0.05, "quiet gated: {bed_before} -> {bed_after}");
    }

    #[test]
    fn deesser_pulls_down_sibilance_more_than_the_tone() {
        let tone = sine(200.0, 0.4, 1.0);
        let mut signal = tone.clone();
        // Sibilant burst in the middle second-half: loud 6 kHz over the tone.
        let burst = sine(6000.0, 0.6, 0.3);
        for (i, &b) in burst.iter().enumerate() {
            signal[RATE as usize / 2 + i] += b;
        }
        let out = deesse_buffer(&buffer(vec![signal.clone()]), DeEsserConfig::default());
        let mid = RATE as usize / 2 + RATE as usize / 10;
        let hf_before = amp_at(&signal[mid..mid + RATE as usize / 10], 6000.0, 0);
        let hf_after = amp_at(&out.channels[0][mid..mid + RATE as usize / 10], 6000.0, 0);
        // Tone measured only before the burst (the de-esser gain rightly dips during it).
        let lf_before = amp_at(&signal[..RATE as usize / 2], 200.0, RATE as usize / 10);
        let lf_after = amp_at(&out.channels[0][..RATE as usize / 2], 200.0, RATE as usize / 10);
        assert!(hf_after < hf_before * 0.75, "sibilance {hf_before} -> {hf_after}");
        assert!(lf_after > lf_before * 0.85, "tone survives: {lf_before} -> {lf_after}");
    }

    #[test]
    fn ducking_only_dips_under_the_voice() {
        let music = buffer(vec![sine(220.0, 0.4, 2.0)]);
        let mut voice = vec![0.0f32; RATE as usize * 2];
        for x in voice.iter_mut().skip(RATE as usize / 2).take(RATE as usize / 2) {
            *x = 0.5;
        }
        // Voice as a loud constant-level segment (envelope follower sees its level).
        let ducked = duck_buffer(&music, &buffer(vec![voice]), DuckConfig { threshold_dbfs: -20.0, duck_db: 10.0, ..DuckConfig::default() });
        let before = rms_of(&music.channels[0][1000..RATE as usize / 4]);
        let during_out = rms_of(&ducked.channels[0][RATE as usize * 3 / 4..RATE as usize]);
        let during_in = rms_of(&music.channels[0][RATE as usize * 3 / 4..RATE as usize]);
        assert!((during_in - before).abs() < before * 0.1);
        assert!(during_out < during_in * 0.45, "ducked by ~10 dB: {during_in} -> {during_out}");
        let head_out = rms_of(&ducked.channels[0][1000..RATE as usize / 4]);
        assert!(head_out > before * 0.8, "untouched before the voice: {before} -> {head_out}");
    }

    #[test]
    fn inverted_channels_are_detected_and_flippable() {
        let a = sine(440.0, 0.5, 0.5);
        let inverted: Vec<f32> = a.iter().map(|&x| -x).collect();
        let report = phase_check(&a, &inverted);
        assert!(report.correlation < -0.99, "{report:?}");
        assert!(report.inverted);
        let mut fixed = inverted.clone();
        flip_polarity(&mut fixed);
        assert!(phase_check(&a, &fixed).correlation > 0.99);
        assert!(!phase_check(&a, &a).inverted);
        assert_eq!(channel_correlation(&a, &vec![0.0; a.len()]), 0.0, "silence is no evidence");
    }

    #[test]
    fn level_match_equalizes_rms() {
        let quiet = buffer(vec![sine(440.0, 0.1, 1.0)]);
        let loud = buffer(vec![sine(440.0, 0.8, 1.0)]);
        let matched = match_levels(&[quiet.clone(), loud.clone()], None);
        let (r0, r1) = (rms_dbfs(&matched[0].channels[0]), rms_dbfs(&matched[1].channels[0]));
        assert!((r0 - r1).abs() < 0.5, "{r0} vs {r1}");
        // Explicit target lands both on it.
        let matched = match_levels(&[quiet, loud], Some(-20.0));
        for m in &matched {
            assert!((rms_dbfs(&m.channels[0]) + 20.0).abs() < 0.5, "{}", rms_dbfs(&m.channels[0]));
        }
    }

    #[test]
    fn cleanup_tolerates_empty_and_silent_input() {
        let empty = AudioBuffer::default();
        assert!(dehum_buffer(&empty, DeHumConfig::default()).channels.is_empty());
        assert!(noise_gate_buffer(&empty, NoiseGateConfig::default()).channels.is_empty());
        let silent = buffer(vec![vec![0.0; 1000]]);
        assert!(dehum_buffer(&silent, DeHumConfig::default()).channels[0].iter().all(|&x| x == 0.0));
        assert_eq!(match_levels(std::slice::from_ref(&silent), None).len(), 1);
        let _ = Biquad::notch(0, 50.0, 30.0).process(0.5);
        let _ = Biquad::notch(RATE, 99_000.0, 30.0).process(0.5);
    }
}
