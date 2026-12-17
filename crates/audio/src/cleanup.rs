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
        if sample_rate == 0 || !positive(freq_hz) || !positive(q) || !q.is_finite() {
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
        // A tiny (subnormal-scale) positive q can overflow alpha to infinity, which would
        // store NaN coefficients; validate the derived section and fall back to identity.
        if !alpha.is_finite() || !a0.is_finite() {
            return identity;
        }
        let section = Self { b0: 1.0 / a0, b1: -2.0 * cos / a0, b2: 1.0 / a0, a1: -2.0 * cos / a0, a2: (1.0 - alpha) / a0, z1: 0.0, z2: 0.0 };
        if [section.b0, section.b1, section.b2, section.a1, section.a2].iter().all(|v| v.is_finite()) { section } else { identity }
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
            let above = level_db >= self.cfg.threshold_dbfs;
            if above {
                self.hold_left = hold_frames;
            }
            // Hold only delays closing: the gate is open while above threshold even when
            // hold_frames rounded to zero (zero/negative/NaN hold, or a zero sample rate).
            let target = if above || self.hold_left > 0 {
                if !above {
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
            // One-pole high-pass coefficient: y = alpha * (y_prev + x - x_prev) with
            // alpha = RC / (RC + dt). (dt / (RC + dt) is the low-pass coefficient and would
            // push the detector cutoff far above sidechain_hz.)
            let rc = 1.0 / (TAU * config.sidechain_hz.max(1.0));
            let dt = 1.0 / f64::from(sample_rate);
            rc / (rc + dt)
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
/// buffer in time; extra music frames pass at unity gain.
///
/// The buffers may have different sample rates: sidechain frames are time-aligned to the
/// music timeline instead of being indexed sample-for-sample, which would drift. Equal
/// rates keep the direct indexing. Only the sidechain prefix that overlaps the music is
/// prepared. When the sidechain is denser than the music its envelope is followed at the
/// sidechain rate and then sampled at the music frame times (decimating raw peaks first
/// would drop transients shorter than a music frame); at other mixed rates per-frame
/// levels are linearly interpolated and the envelope follows at the music rate. A zero
/// sample rate on either side cannot be aligned, so the music is returned unchanged.
/// Non-finite sidechain samples are discarded before the per-frame channel maximum, so
/// one bad channel cannot suppress a valid one.
pub fn duck_buffer(music: &AudioBuffer, sidechain: &AudioBuffer, config: DuckConfig) -> AudioBuffer {
    let rate = music.sample_rate;
    if rate == 0 || sidechain.sample_rate == 0 {
        return music.clone();
    }
    let equal_rates = sidechain.sample_rate == rate;
    let frames = if equal_rates {
        music.frames().min(sidechain.frames())
    } else {
        let side_at_music = (sidechain.frames() as u128 * u128::from(rate)) / u128::from(sidechain.sample_rate);
        let side_at_music = usize::try_from(side_at_music).unwrap_or(usize::MAX);
        music.frames().min(side_at_music)
    };
    // Only the sidechain prefix that maps onto the music timeline is prepared (plus the
    // neighbour the last interpolation reads): a long sidechain under a short music
    // buffer is never materialized in full.
    let side_needed = if frames == 0 {
        0
    } else {
        let last = (frames - 1) as u128 * u128::from(sidechain.sample_rate) / u128::from(rate);
        usize::try_from(last.saturating_add(2)).unwrap_or(usize::MAX).min(sidechain.frames())
    };
    let position = |i: usize| i as f64 * f64::from(sidechain.sample_rate) / f64::from(rate);
    // A denser sidechain is followed at its own rate and the envelope is sampled at the
    // music frame times: decimating raw peaks first would drop transients that fall
    // between two music frames. Other rates interpolate raw levels and the envelope
    // follows at the music rate.
    let side_env: Vec<f64> = if !equal_rates && sidechain.sample_rate > rate {
        let mut follower = EnvelopeFollower::new(sidechain.sample_rate, 2.0, config.release_ms);
        (0..side_needed).map(|j| follower.process(sidechain_level(sidechain, j))).collect()
    } else {
        Vec::new()
    };
    let side_levels: Vec<f64> =
        if equal_rates || !side_env.is_empty() { Vec::new() } else { (0..side_needed).map(|j| f64::from(sidechain_level(sidechain, j))).collect() };
    let mut env = EnvelopeFollower::new(rate, 2.0, config.release_ms);
    let open_coeff = env_coeff(rate, config.attack_ms);
    let close_coeff = env_coeff(rate, config.release_ms);
    let mut gain_db = 0.0f64;
    let mut gains: Vec<f64> = Vec::with_capacity(frames);
    for i in 0..frames {
        let env_level = if equal_rates {
            env.process(sidechain_level(sidechain, i))
        } else if side_env.is_empty() {
            env.process(sample_linear(&side_levels, position(i)) as f32)
        } else {
            sample_linear(&side_env, position(i))
        };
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

/// Largest finite channel magnitude at `frame` (0.0 when no channel is finite there).
fn sidechain_level(sidechain: &AudioBuffer, frame: usize) -> f32 {
    sidechain.channels.iter().filter_map(|c| c.get(frame).copied()).filter(|s| s.is_finite()).fold(0.0f32, |a, b| a.max(b.abs()))
}

/// Linearly interpolated value of `values` at fractional index `pos`, clamped to its end
/// (0.0 for an empty slice).
fn sample_linear(values: &[f64], pos: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let j = (pos.floor() as usize).min(values.len() - 1);
    let frac = (pos - j as f64).clamp(0.0, 1.0);
    let a = values[j];
    let b = values.get(j + 1).copied().unwrap_or(a);
    a + (b - a) * frac
}

// --------------------------------------------------------------------------- phase & levels

/// Pearson correlation of two sample slices over their shared finite prefix length.
/// `0.0` when either side is silent/constant — that is "no evidence", not "in phase".
pub fn channel_correlation(a: &[f32], b: &[f32]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    // Welford online covariance: centred accumulation avoids the cancellation of the
    // raw-sum form (sum(x*x) - sum(x)^2/n) when both signals carry a large shared offset.
    // A constant slice yields exactly zero variance (every delta after the first is 0).
    let (mut count, mut mean_a, mut mean_b, mut m2a, mut m2b, mut cov) = (0u64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for i in 0..n {
        let (x, y) = (a[i], b[i]);
        if x.is_finite() && y.is_finite() {
            let (x, y) = (f64::from(x), f64::from(y));
            count += 1;
            let n = count as f64;
            let dx = x - mean_a;
            let dy = y - mean_b;
            mean_a += dx / n;
            mean_b += dy / n;
            m2a += dx * (x - mean_a);
            m2b += dy * (y - mean_b);
            cov += dx * (y - mean_b);
        }
    }
    if count == 0 || m2a <= 0.0 || m2b <= 0.0 {
        return 0.0;
    }
    (cov / (m2a.sqrt() * m2b.sqrt())).clamp(-1.0, 1.0)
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
    fn gate_with_zero_hold_still_opens_above_threshold() {
        let signal = sine(440.0, 0.5, 1.0);
        let cfg = NoiseGateConfig { hold_ms: 0.0, ..NoiseGateConfig::default() };
        let out = noise_gate_buffer(&buffer(vec![signal.clone()]), cfg);
        let rate = RATE as usize;
        let before = rms_of(&signal[rate / 10..rate / 5]);
        let after = rms_of(&out.channels[0][rate / 10..rate / 5]);
        assert!(after > before * 0.7, "loud passage passes with zero hold: {before} -> {after}");
    }

    #[test]
    fn deesser_one_khz_sidechain_detects_sibilance() {
        // At a 1 kHz sidechain cutoff a 6 kHz burst sits well inside the detector band;
        // with the low-pass coefficient in its place the detector heard almost none of it.
        let burst = sine(6000.0, 0.2, 1.0);
        let cfg = DeEsserConfig { sidechain_hz: 1000.0, threshold_dbfs: -20.0, ..DeEsserConfig::default() };
        let out = deesse_buffer(&buffer(vec![burst.clone()]), cfg);
        let rate = RATE as usize;
        let before = rms_of(&burst[rate / 2..rate]);
        let after = rms_of(&out.channels[0][rate / 2..rate]);
        assert!(after < before * 0.7, "sibilance pulled down: {before} -> {after}");
    }

    #[test]
    fn ducking_aligns_sidechain_by_time_across_sample_rates() {
        // Music at 48 kHz, voice at 24 kHz sounding from 0.5 s to 1.0 s of its own timeline.
        let music = buffer(vec![sine(220.0, 0.4, 2.0)]);
        let mut voice = vec![0.0f32; 48_000];
        for x in voice.iter_mut().skip(12_000).take(12_000) {
            *x = 0.5;
        }
        let side = AudioBuffer { sample_rate: 24_000, channels: vec![voice] };
        let ducked = duck_buffer(&music, &side, DuckConfig { threshold_dbfs: -20.0, duck_db: 10.0, ..DuckConfig::default() });
        let rate = RATE as usize;
        let head_before = rms_of(&music.channels[0][1000..rate / 4]);
        let head_after = rms_of(&ducked.channels[0][1000..rate / 4]);
        assert!(head_after > head_before * 0.8, "untouched before the voice starts: {head_before} -> {head_after}");
        let during_in = rms_of(&music.channels[0][rate * 3 / 4..rate]);
        let during_out = rms_of(&ducked.channels[0][rate * 3 / 4..rate]);
        assert!(during_out < during_in * 0.45, "ducked at the voice's own time offset: {during_in} -> {during_out}");
    }

    #[test]
    fn ducking_ignores_nonfinite_sidechain_channels() {
        let music = buffer(vec![sine(220.0, 0.4, 2.0)]);
        let mut voice = vec![0.0f32; RATE as usize * 2];
        for x in voice.iter_mut().skip(RATE as usize / 2).take(RATE as usize / 2) {
            *x = 0.5;
        }
        let broken = vec![f32::INFINITY; RATE as usize * 2];
        let side = buffer(vec![broken, voice]);
        let ducked = duck_buffer(&music, &side, DuckConfig { threshold_dbfs: -20.0, duck_db: 10.0, ..DuckConfig::default() });
        let during_in = rms_of(&music.channels[0][RATE as usize * 3 / 4..RATE as usize]);
        let during_out = rms_of(&ducked.channels[0][RATE as usize * 3 / 4..RATE as usize]);
        assert!(during_out < during_in * 0.45, "finite channel still ducks: {during_in} -> {during_out}");
    }

    #[test]
    fn ducking_prepares_only_the_sidechain_prefix_over_the_music() {
        // Music 0.25 s at 48 kHz, sidechain 2 s at 96 kHz. Only the first 0.25 s of the
        // sidechain can align with the music, so a sidechain that keeps going loudly after
        // the overlap must give exactly the same result as one trimmed to the overlap.
        let music = buffer(vec![sine(220.0, 0.4, 0.25)]);
        let mut voice = vec![0.0f32; 96_000 * 2];
        for x in voice.iter_mut().skip(12_000).take(12_000) {
            *x = 0.5;
        }
        let long = AudioBuffer { sample_rate: 96_000, channels: vec![voice.clone()] };
        let overlap = AudioBuffer { sample_rate: 96_000, channels: vec![voice[..24_000].to_vec()] };
        let cfg = DuckConfig { threshold_dbfs: -20.0, duck_db: 10.0, ..DuckConfig::default() };
        assert_eq!(duck_buffer(&music, &long, cfg), duck_buffer(&music, &overlap, cfg), "the sidechain past the overlap must not be used");
    }

    #[test]
    fn ducking_keeps_a_transient_between_music_frames_when_downsampling() {
        // Sidechain 6x denser than the music: one loud sample sits between two music frame
        // times, so sampling raw peaks at the music times never sees it. Following the
        // envelope at the sidechain rate first keeps its release tail visible.
        let music = AudioBuffer { sample_rate: 8_000, channels: vec![vec![0.5f32; 8_000]] };
        let mut voice = vec![0.0f32; 48_000];
        voice[24_003] = 1.0;
        let side = AudioBuffer { sample_rate: 48_000, channels: vec![voice.clone()] };
        let cfg = DuckConfig { threshold_dbfs: -45.0, duck_db: 10.0, ..DuckConfig::default() };
        let ducked = duck_buffer(&music, &side, cfg);
        // The transient is at 0.5 s; the duck engages after it and releases slowly.
        let during_in = rms_of(&music.channels[0][4_300..4_700]);
        let during_out = rms_of(&ducked.channels[0][4_300..4_700]);
        assert!(during_out < during_in * 0.5, "transient still ducks: {during_in} -> {during_out}");
        // Control: without the transient there is no duck at all.
        let mut quiet = voice;
        quiet[24_003] = 0.0;
        let control = duck_buffer(&music, &AudioBuffer { sample_rate: 48_000, channels: vec![quiet] }, cfg);
        assert!(rms_of(&control.channels[0][4_300..4_700]) > during_in * 0.99, "the transient causes the duck");
    }

    #[test]
    fn notch_rejects_unusable_q_without_storing_nonfinite_coefficients() {
        for q in [f64::MIN_POSITIVE / 1.0e10, f64::INFINITY, f64::NAN] {
            let mut notch = Biquad::notch(RATE, 50.0, q);
            let mut finite = true;
            for _ in 0..100 {
                finite &= notch.process(0.5).is_finite();
            }
            assert!(finite, "q={q} must not poison the section");
        }
    }

    #[test]
    fn correlation_survives_a_large_shared_offset() {
        let offset = 10_000.0f32;
        let pattern: Vec<f32> = (0..1000).map(|i| if i % 2 == 0 { 1.0 } else { -1.0 }).collect();
        let a: Vec<f32> = pattern.iter().map(|&p| offset + p).collect();
        let opposite: Vec<f32> = pattern.iter().map(|&p| offset - p).collect();
        assert!(channel_correlation(&a, &opposite) < -0.99, "alternating opposites stay -1 under offset");
        let constant = vec![offset; 1000];
        assert_eq!(channel_correlation(&constant, &a), 0.0, "a constant slice has no variance");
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
