//! Effects for a live voice: a pitch shifter with 10 ms of latency and a formant shifter with
//! 10.7 ms of latency (at 48 kHz).
//!
//! The pitch shifter (`voice_pitch`) has two read taps that sweep through a short delay line and
//! crossfade (sin² and cos² gains), so the output moves by the pitch ratio with a latency of 10 ms.
//!
//! The taps sit half a sweep apart and are centered on the latency, so the delay of each one
//! stays within `latency ± spacing`. A pitch tracker (YIN, on a copy of the input low-passed and
//! decimated to about 12 kHz, over the last 42.7 ms of history) sets the spacing to a whole number
//! of periods whenever one tap passes the center, so the two taps read the same point of a
//! period and a voiced sound crossfades without beating. A period longer than the room inside the
//! latency (below about 100 Hz), and unvoiced input, use the widest spacing that fits; below
//! 100 Hz each crossfade then steps the phase of the voice, which can move its pitch by a few
//! hertz (5 Hz for 85 Hz shifted up 5 semitones).
//!
//! A tap that raises the pitch reads the line faster than the input comes in, and the top of the
//! band would fold back from the Nyquist frequency. So each tap reads through a low-pass, a
//! windowed sinc whose limit falls as the pitch rises: from 2 semitones up it is nine tenths of the
//! Nyquist frequency over the pitch ratio. The limit glides to a new ratio over 20 ms, and until it
//! arrives the taps read no faster than it allows.
//!
//! At a shift of 0 the output is the input delayed by the latency. A shift starts with one tap at
//! that delay and at full gain. Once the shift is 0 again, the tap nearer that delay moves there
//! within 20 ms, so a voiced sound keeps its level all the way.
//!
//! The formant shifter (`voice_formant`) moves the spectral envelope of the voice up or down while
//! its harmonics stay where they are. It runs a short STFT (512 points at up to 50 kHz, hop 128).
//! For each frame it fits a linear predictor (one coefficient per kHz plus 2, at most 96) to the
//! last two frame lengths of input (1,024 samples at 48 kHz), which end with the frame and add no
//! latency, and takes the
//! envelope from the predictor. It then multiplies every bin by the envelope read at
//! `bin / ratio` over the envelope at the bin, with at most 24 dB of boost. Its latency is the
//! STFT size. `voice_pitch` uses the same stage for Keep Formants: the stage moves the shifted
//! voice's envelope back by the inverse of the pitch ratio, which it follows while the pitch
//! glides. So the pitch changes and the formants stay, and the latency grows by the STFT size.

use super::stft::{Spectral, StftChannel, fft_size};
use crate::biquad::{Biquad, Coeffs, FilterType};
use crate::fft::Fft;
use crate::offline::SincTable;
use crate::{AudioEffect, ParamSpec, ParamValues, Smoothed, Unit, block_len, flush32, param_plumbing};
use std::collections::VecDeque;
use std::f64::consts::PI;

/// Latency, and the most a tap may read either side of it.
const LATENCY_MS: f32 = 10.0;
/// Lowest and highest fundamental the tracker reports.
const MIN_HZ: f32 = 70.0;
const MAX_HZ: f32 = 1000.0;
/// Rate the tracker analyzes at, before rounding to a whole decimation factor.
const TRACK_RATE: f32 = 12_000.0;
/// YIN's threshold on the cumulative mean normalized difference.
const THRESHOLD: f32 = 0.15;
/// Length of each glide: the taps coming to rest on the plain delay once the shift is 0, their
/// low-pass following a new ratio, and Keep Formants fading in or out.
const BYPASS_MS: f32 = 20.0;
/// Samples a tap stays away from either end of the history it reads, so its kernel has samples on
/// both sides.
const MARGIN: f64 = 2.0;
/// Zero crossings of the taps' windowed-sinc kernel either side of its center, and the shape of its
/// Kaiser window. It loses 0.2 dB at 0.8 of the limit, and lets nothing above -70 dB through from
/// 1.3 times the limit up.
const READ_CROSSINGS: f64 = 8.0;
const READ_BETA: f64 = 7.0;
/// Limit of the taps' low-pass for a raised pitch, as a share of the Nyquist frequency in the
/// output. A partial that lands on the Nyquist frequency comes out 17 dB down, and one that lands at
/// 1.15 times that 70 dB down. Below 2 semitones the share is higher (see [`limit_for`]).
const RAISED_LIMIT: f64 = 0.9;
/// Largest step of the sweep phase per sample; one step never crosses two tap boundaries.
const MAX_STEP: f64 = 0.45;
/// Analysis input is clipped to this level, so a huge sample cannot overflow the tracker.
const TRACK_CLIP: f64 = 1.0e4;
/// Fewest and most predictor coefficients of the formant envelope (one per kHz plus 2 between).
const MIN_ORDER: usize = 8;
const MAX_ORDER: usize = 96;
/// Width of the Gaussian lag window, which widens each envelope peak to about this many hertz.
const LAG_HZ: f64 = 40.0;
/// White noise added to the autocorrelation (60 dB down), so a pure tone still gives a stable
/// predictor.
const WHITE: f64 = 1.0e-6;
/// Largest boost the envelope warp gives one bin: ln 16, about 24 dB.
const MAX_BOOST: f64 = 2.772_588_722_239_781;

/// STFT size of the formant stage: 512 at up to 50 kHz (10.7 ms at 48 kHz), 1024 up to 100 kHz,
/// 2048 above.
fn formant_size(sample_rate: f32) -> usize {
    fft_size(sample_rate) / 4
}

/// Fundamental period of the recent input, from YIN (de Cheveigné and Kawahara, 2002) run on a
/// low-passed, decimated copy. Every buffer is sized at creation.
///
/// It keeps two copies: the mean of the channels, and one channel alone. A frame whose mean holds
/// less than a quarter of that channel's energy (channels of opposite polarity cancel in the
/// mean) is analyzed on that channel. The channel is the first one until another channel holds
/// over four times its energy through one hop; the tracker then moves to the loudest channel, and
/// analyzes that channel's copy only once a whole frame of it has come in.
#[derive(Clone, Debug)]
struct Tracker {
    /// Input samples per analysis sample.
    factor: usize,
    count: usize,
    coeffs: [Coeffs; 2],
    feeds: [Feed; 2],
    at: usize,
    hop: usize,
    since: usize,
    frame: Vec<f32>,
    diff: Vec<f32>,
    min_tau: usize,
    max_tau: usize,
    /// Period in input samples, or `None` when the last frame was unvoiced.
    period: Option<f64>,
    /// Channel the second copy holds.
    channel: usize,
    /// Energy of each channel's clipped input since the last analysis.
    energy: Vec<f64>,
    /// Analysis samples of `channel` in the second copy, up to the frame length.
    filled: usize,
}

impl Tracker {
    fn new(sample_rate: f32, channels: usize) -> Self {
        let factor = (sample_rate / TRACK_RATE).round().max(1.0) as usize;
        let rate = sample_rate / factor as f32;
        let max_hz = MAX_HZ.min(rate / 4.0);
        let min_tau = ((rate / max_hz).floor() as usize).max(2);
        let max_tau = (rate / MIN_HZ).ceil() as usize + 1;
        let len = (2 * max_tau + 2).next_power_of_two();
        // Fourth-order Butterworth low-pass at a quarter of the analysis rate.
        let (sr, fc) = (sample_rate as f64, rate as f64 / 4.0);
        let coeffs = [0.541_196_1, 1.306_563].map(|q| Coeffs::design(FilterType::LowPass, sr, fc, q, 0.0));
        Tracker {
            factor,
            count: 0,
            coeffs,
            feeds: [Feed::new(len), Feed::new(len)],
            at: 0,
            hop: len / 4,
            since: 0,
            frame: vec![0.0; len],
            diff: vec![0.0; max_tau + 2],
            min_tau,
            max_tau,
            period: None,
            channel: 0,
            energy: vec![0.0; channels.max(1)],
            // The zeros the copy starts with are the first channel's silence.
            filled: len,
        }
    }

    fn reset(&mut self) {
        self.count = 0;
        self.feeds.iter_mut().for_each(Feed::reset);
        self.at = 0;
        self.since = 0;
        self.period = None;
        self.channel = 0;
        self.energy.fill(0.0);
        self.filled = self.frame.len();
    }

    /// Adds one input sample of channel `c` to that channel's energy.
    fn measure(&mut self, c: usize, x: f32) {
        if let Some(e) = self.energy.get_mut(c) {
            let x = (x as f64).clamp(-TRACK_CLIP, TRACK_CLIP);
            *e += x * x;
        }
    }

    /// Takes one input sample, as the mean of the channels and the sample of the channel in
    /// `self.channel`; runs an analysis every `hop` analysis samples.
    fn push(&mut self, mean: f32, single: f32) {
        let clipped = [mean, single].map(|x| (x as f64).clamp(-TRACK_CLIP, TRACK_CLIP));
        for (feed, x) in self.feeds.iter_mut().zip(clipped) {
            feed.filter(&self.coeffs, x);
        }
        self.count += 1;
        if self.count < self.factor {
            return;
        }
        self.count = 0;
        let mask = self.frame.len() - 1;
        for feed in &mut self.feeds {
            feed.ring[self.at] = feed.last as f32;
        }
        self.at = (self.at + 1) & mask;
        self.filled = (self.filled + 1).min(self.frame.len());
        self.since += 1;
        if self.since >= self.hop {
            self.since = 0;
            self.analyze();
            self.choose_channel();
        }
    }

    /// Moves the second copy to the loudest channel when that channel held over four times the
    /// energy of the one in use since the last analysis. The first of equally loud channels wins.
    fn choose_channel(&mut self) {
        let loudest = (0..self.energy.len()).fold(0, |b, c| if self.energy[c] > self.energy[b] { c } else { b });
        if self.energy[self.channel] < 0.25 * self.energy[loudest] {
            self.channel = loudest;
            self.feeds[1].reset();
            self.filled = 0;
        }
        self.energy.fill(0.0);
    }

    fn analyze(&mut self) {
        let [mean, single] = [0, 1].map(|f| self.feeds[f].ring.iter().map(|v| v * v).sum::<f32>());
        if mean < 0.25 * single && self.filled < self.frame.len() {
            // The channel's copy holds less than a frame since the move: keep the last period.
            return;
        }
        let feed = if mean < 0.25 * single { &self.feeds[1] } else { &self.feeds[0] };
        let mask = self.frame.len() - 1;
        for (i, v) in self.frame.iter_mut().enumerate() {
            *v = feed.ring[(self.at + i) & mask];
        }
        self.period = yin(&self.frame, &mut self.diff, self.min_tau, self.max_tau).map(|t| t * self.factor as f64);
    }

    /// Tap spacing for the current period: the most whole periods that fit in `max`, or `max`
    /// itself for unvoiced input and for a period longer than `max`.
    fn spacing(&self, max: f64) -> f64 {
        match self.period {
            Some(t) if t <= max => (max / t).floor() * t,
            _ => max,
        }
    }
}

/// One low-passed, decimated copy of the input that the tracker can analyze.
#[derive(Clone, Debug)]
struct Feed {
    lowpass: [Biquad; 2],
    /// The newest low-passed sample, kept at every input sample.
    last: f64,
    ring: Vec<f32>,
}

impl Feed {
    fn new(len: usize) -> Self {
        Feed { lowpass: [Biquad::new(), Biquad::new()], last: 0.0, ring: vec![0.0; len] }
    }

    fn reset(&mut self) {
        self.lowpass.iter_mut().for_each(Biquad::reset);
        self.last = 0.0;
        self.ring.iter_mut().for_each(|v| *v = 0.0);
    }

    fn filter(&mut self, coeffs: &[Coeffs; 2], x: f64) {
        let y = self.lowpass[0].tick(&coeffs[0], x);
        self.last = self.lowpass[1].tick(&coeffs[1], y);
    }
}

/// YIN on `frame`: the lag in samples, with parabolic interpolation, or `None` when no lag in
/// `min_tau..max_tau` falls below the threshold. `diff` holds at least `max_tau + 1` values.
fn yin(frame: &[f32], diff: &mut [f32], min_tau: usize, max_tau: usize) -> Option<f64> {
    let w = frame.len().checked_sub(max_tau)?;
    if max_tau <= min_tau + 2 || diff.len() <= max_tau || w == 0 {
        return None;
    }
    difference(frame, &mut diff[..=max_tau], w);
    normalize(&mut diff[..=max_tau]);
    pick(&diff[..=max_tau], min_tau)
}

/// Squared difference of the frame with itself at every lag.
fn difference(frame: &[f32], diff: &mut [f32], w: usize) {
    diff[0] = 0.0;
    for (tau, d) in diff.iter_mut().enumerate().skip(1) {
        *d = frame[..w].iter().zip(&frame[tau..tau + w]).map(|(a, b)| (a - b) * (a - b)).sum();
    }
}

/// Cumulative mean normalized difference, in place.
fn normalize(diff: &mut [f32]) {
    diff[0] = 1.0;
    let mut running = 0.0f32;
    for (tau, d) in diff.iter_mut().enumerate().skip(1) {
        running += *d;
        *d = if running > 0.0 { *d * tau as f32 / running } else { 1.0 };
    }
}

/// The deepest point of the first dip below the threshold, interpolated. A strong upper partial puts
/// ripples on the way down to the period, so the search goes on for a quarter more than the first
/// lag below the threshold.
fn pick(cmnd: &[f32], min_tau: usize) -> Option<f64> {
    let last = cmnd.len() - 1;
    let first = (min_tau..last).find(|&t| cmnd[t] < THRESHOLD)?;
    let end = (first + first / 4 + 1).min(last);
    let mut tau = (first..end).min_by(|&a, &b| cmnd[a].total_cmp(&cmnd[b]))?;
    while tau + 1 < last && cmnd[tau + 1] < cmnd[tau] {
        tau += 1;
    }
    let (a, b, c) = (cmnd[tau - 1] as f64, cmnd[tau] as f64, cmnd[tau + 1] as f64);
    let denom = a - 2.0 * b + c;
    let shift = if denom.abs() > 1e-12 { (0.5 * (a - c) / denom).clamp(-1.0, 1.0) } else { 0.0 };
    Some(tau as f64 + shift)
}

/// Limit of the low-pass, as a fraction of the Nyquist frequency, for taps that read the line `rate`
/// times as fast as the input comes in. It is 1 up to the speed of the input, then falls with the
/// square of the rate, and from `1 / RAISED_LIMIT` up it is `RAISED_LIMIT / rate`.
fn limit_for(rate: f64) -> f64 {
    1.0 / (rate * rate.min(1.0 / RAISED_LIMIT)).max(1.0)
}

/// The highest rate with at least this limit: the inverse of [`limit_for`].
fn rate_for(limit: f64) -> f64 {
    (1.0 / limit).sqrt().max(RAISED_LIMIT / limit)
}

/// How one tap reads a delay line at a fractional delay: the weights of the samples around it, from
/// a windowed-sinc kernel that is also a low-pass. Every channel reads with the same weights.
#[derive(Clone, Debug)]
struct Read {
    /// Delay of the oldest sample the read takes. Each weight after the first is for the next newer
    /// sample.
    oldest: usize,
    len: usize,
    /// Room for the widest kernel.
    weights: Vec<f32>,
    /// Brings the sum of the weights to 1.
    scale: f64,
}

impl Read {
    /// A read whose limit goes down to `lowest`.
    fn new(lowest: f64) -> Self {
        Read { oldest: 0, len: 0, weights: vec![0.0; 2 * (READ_CROSSINGS / lowest).ceil() as usize + 1], scale: 1.0 }
    }

    /// Centers the read `delay` samples behind the newest sample, with a low-pass at `limit`, a
    /// fraction of the Nyquist frequency. It takes no sample older than `span`. The kernel ends at
    /// the newest sample and at `span`, where a tap is silent or nearly so, which leaves the latency
    /// and the tail as they are without a low-pass.
    fn aim(&mut self, kernel: &SincTable, delay: f64, limit: f64, span: usize) {
        let reach = READ_CROSSINGS / limit;
        let newest = (delay - reach).max(0.0).ceil() as usize;
        self.oldest = ((delay + reach) as usize).min(span);
        self.len = (self.oldest + 1).saturating_sub(newest).min(self.weights.len());
        let mut from_center = (self.oldest as f64 - delay) * limit;
        let mut sum = 0.0;
        for w in &mut self.weights[..self.len] {
            *w = kernel.at(from_center);
            sum += f64::from(*w);
            from_center -= limit;
        }
        self.scale = 1.0 / sum;
    }

    /// Reads `line`, whose length is a power of two and whose newest sample is at `pos`.
    fn sample(&self, line: &[f32], pos: usize) -> f64 {
        let start = (pos + line.len() - self.oldest) & (line.len() - 1);
        // The line is a ring: the samples past its end go on at its start.
        let (old, new) = self.weights[..self.len].split_at(self.len.min(line.len() - start));
        self.scale * (weigh(&line[start..], old) + weigh(line, new))
    }
}

/// Sum of the first samples of `x` times `weights`, in four running sums so it vectorizes.
fn weigh(x: &[f32], weights: &[f32]) -> f64 {
    let x = &x[..weights.len()];
    let mut sums = [0.0f64; 4];
    let ((cx, rx), (cw, rw)) = (x.as_chunks::<4>(), weights.as_chunks::<4>());
    for (x, w) in cx.iter().zip(cw) {
        for ((s, x), w) in sums.iter_mut().zip(x).zip(w) {
            *s += *x as f64 * *w as f64;
        }
    }
    let rest: f64 = rx.iter().zip(rw).map(|(x, w)| *x as f64 * *w as f64).sum();
    (sums[0] + sums[1]) + (sums[2] + sums[3]) + rest
}

/// Pitch shifter for a live voice, 10 ms of latency (±24 semitones and ±100 cents). Keep Formants
/// (`formant_follow`) adds the formant stage's latency, 10.7 ms at 48 kHz, and `latency` reports
/// it while the switch is on.
pub struct VoicePitch {
    pv: ParamValues,
    latency: usize,
    /// Formant stage of Keep Formants, and the share of its output against the shifted voice.
    follow: Stage,
    follow_mix: f64,
    follow_on: bool,
    /// Widest tap spacing that keeps both taps inside the line, in samples.
    max_spacing: f64,
    lines: Vec<Vec<f32>>,
    mask: usize,
    pos: usize,
    tracker: Tracker,
    ratio: f64,
    /// Speed at which the taps read the line, as a multiple of the input's: the ratio once the
    /// low-pass allows it, and 1 at rest.
    rate: f64,
    /// The last rates, oldest first, for half a frame of the formant stage. Its length never changes.
    rates: VecDeque<f64>,
    /// Highest frequency the taps pass, as a fraction of the Nyquist frequency. It glides over
    /// `BYPASS_MS` to the limit for the ratio.
    limit: Smoothed,
    kernel: SincTable,
    /// Taps A and B.
    reads: [Read; 2],
    /// Sweep phase in `[0, 1)`: tap A is at the latency when it is 0.5, tap B when it is 0.
    phase: f64,
    spacing: f64,
    /// Samples the taps still take to come to rest once the shift is 0. At rest (0) the output is
    /// the plain delay.
    settle: usize,
    settle_len: usize,
    /// Step per sample of the Keep Formants fade.
    fade_step: f64,
}

impl VoicePitch {
    pub const PARAMS: &'static [ParamSpec] = &[
        ParamSpec::new("semitones", "Pitch", -24.0, 24.0, 0.0, Unit::Semitones),
        ParamSpec::new("cents", "Fine Tune (cents)", -100.0, 100.0, 0.0, Unit::None),
        ParamSpec::new("formant_follow", "Keep Formants", 0.0, 1.0, 0.0, Unit::Toggle),
    ];

    pub fn new(sample_rate: f32, channels: usize) -> Self {
        let sample_rate = crate::sane_sample_rate(sample_rate);
        let ch = crate::sane_channels(channels);
        let latency = ((sample_rate * LATENCY_MS / 1000.0).round() as usize).max(4);
        let len = (2 * latency + 8).next_power_of_two();
        let limit = Smoothed::with_ms(1.0, sample_rate, BYPASS_MS);
        let highest = Self::PARAMS[0].max as f64 + Self::PARAMS[1].max as f64 / 100.0;
        let read = Read::new(limit_for(2f64.powf(highest / 12.0)));
        let follow = Stage::new(sample_rate, ch);
        let mut s = VoicePitch {
            pv: ParamValues::new(Self::PARAMS),
            latency,
            rates: vec![1.0; follow.n / 2].into(),
            follow,
            follow_mix: 0.0,
            follow_on: false,
            max_spacing: latency as f64 - MARGIN,
            lines: vec![vec![0.0; len]; ch],
            mask: len - 1,
            pos: 0,
            tracker: Tracker::new(sample_rate, ch),
            ratio: 1.0,
            rate: 1.0,
            limit,
            kernel: SincTable::with_window(1.0, READ_CROSSINGS, READ_BETA),
            reads: [read.clone(), read],
            phase: 0.5,
            spacing: latency as f64 - MARGIN,
            settle: 0,
            settle_len: ((sample_rate * BYPASS_MS / 1000.0).round() as usize).max(1),
            fade_step: 1.0 / (sample_rate * BYPASS_MS / 1000.0).max(1.0) as f64,
        };
        s.apply_params(true);
        s
    }

    fn apply_params(&mut self, snap: bool) {
        let shift = self.pv.v("semitones") as f64 + self.pv.v("cents") as f64 / 100.0;
        self.ratio = 2f64.powf(shift / 12.0);
        self.limit.set(limit_for(self.ratio) as f32);
        self.follow_on = self.pv.v("formant_follow") >= 0.5;
        if snap {
            self.limit.snap();
            self.follow_mix = self.follow_target();
        }
    }

    fn follow_target(&self) -> f64 {
        if self.follow_on { 1.0 } else { 0.0 }
    }

    /// Moves the taps and their low-pass by one sample. Returns the gain of tap A, whose
    /// complement is the gain of tap B, or `None` at rest, where the output is the plain delay.
    fn advance(&mut self) -> Option<f64> {
        let limit = f64::from(self.limit.tick());
        if self.ratio != 1.0 {
            if self.settle == 0 {
                // At rest one tap is at the latency with full gain, and the other is silent, so a
                // new spacing moves nothing that sounds.
                self.spacing = self.tracker.spacing(self.max_spacing);
            }
            self.settle = self.settle_len;
            self.sweep(limit);
        } else if self.settle > 0 {
            self.come_to_rest();
        }
        if self.settle == 0 {
            self.rate = 1.0;
            return None;
        }
        // On the way to rest a tap can read faster than the input while the low-pass opens.
        let limit = limit.min(limit_for(self.rate));
        let phase_b = if self.phase >= 0.5 { self.phase - 0.5 } else { self.phase + 0.5 };
        for (read, phase) in self.reads.iter_mut().zip([self.phase, phase_b]) {
            let delay = self.latency as f64 + (phase - 0.5) * 2.0 * self.spacing;
            read.aim(&self.kernel, delay, limit, 2 * self.latency);
        }
        Some((PI * self.phase).sin().powi(2))
    }

    /// Moves the tap nearer the latency there in the samples left. It sets off and arrives at the
    /// speed of the input, and on the way reads at most three eighths faster or slower. It arrives
    /// at full gain, where it reads the samples of the plain delay, so no fade between two delays is
    /// needed.
    fn come_to_rest(&mut self) {
        let home = (2.0 * self.phase).round() / 2.0;
        // The way left falls along a smoothstep.
        let left = |samples: usize| {
            let u = samples as f64 / self.settle_len as f64;
            u * u * (3.0 - 2.0 * u)
        };
        let phase = home + (self.phase - home) * left(self.settle - 1) / left(self.settle);
        self.rate = 1.0 - 2.0 * self.spacing * (phase - self.phase);
        self.phase = phase;
        self.settle -= 1;
    }

    /// Advances the sweep phase. A tap whose delay changes by `1 - rate` per sample reads the input
    /// `rate` times as fast. While the low-pass glides down to a higher ratio, the taps read no
    /// faster than it allows, so nothing folds back meanwhile.
    fn sweep(&mut self, limit: f64) {
        self.rate = self.ratio.min(rate_for(limit));
        let step = ((1.0 - self.rate) / (2.0 * self.spacing)).clamp(-MAX_STEP, MAX_STEP);
        let raw = self.phase + step;
        let wrapped = !(0.0..1.0).contains(&raw);
        let p = raw - raw.floor();
        if wrapped || (p >= 0.5) != (self.phase >= 0.5) {
            self.regrain(p, wrapped);
        } else {
            self.phase = p;
        }
    }

    /// One tap has just passed the latency and the other is silent at the end of its sweep:
    /// take the tracker's spacing, and scale the centered tap's small offset so its delay does
    /// not jump.
    fn regrain(&mut self, p: f64, wrapped: bool) {
        let new = self.tracker.spacing(self.max_spacing);
        let k = self.spacing / new;
        self.spacing = new;
        let phase = if wrapped {
            // Tap B is centered; its offset from the center is `p` (just past 0) or `p - 1`.
            let u = (if p < 0.5 { p } else { p - 1.0 }) * k;
            let u = u.clamp(-MAX_STEP, MAX_STEP);
            if u < 0.0 { u + 1.0 } else { u }
        } else {
            0.5 + ((p - 0.5) * k).clamp(-MAX_STEP, MAX_STEP)
        };
        self.phase = if phase < 1.0 { phase } else { 0.0 };
    }
}

impl AudioEffect for VoicePitch {
    param_plumbing!("voice_pitch");
    fn latency(&self) -> usize {
        self.latency + if self.follow_on { self.follow.n } else { 0 }
    }
    fn tail_samples(&self) -> usize {
        // A tap reads no sample older than twice the latency. Keep Formants spreads a frame over up
        // to the formant stage's size more. A render drains `latency() + tail_samples()` samples.
        self.latency + if self.follow_on { self.follow.n } else { 0 }
    }
    fn reset(&mut self) {
        self.lines.iter_mut().for_each(|l| l.iter_mut().for_each(|v| *v = 0.0));
        self.pos = 0;
        self.tracker.reset();
        self.limit.snap();
        self.rates.iter_mut().for_each(|r| *r = 1.0);
        self.phase = 0.5;
        self.settle = 0;
        self.follow.reset();
        self.follow_mix = self.follow_target();
    }
    fn process(&mut self, channels: &mut [&mut [f32]]) {
        let len = block_len(channels);
        let ch = self.lines.len();
        let dry_at = self.mask + 1 - self.latency;
        let follow_target = self.follow_target();
        for i in 0..len {
            let mut sum = 0.0f32;
            for (c, line) in self.lines.iter_mut().enumerate() {
                // A non-finite sample is stored as silence, so it never reaches the output. A
                // channel the block leaves out is stored as silence too while its line advances,
                // so after a gap of at least `latency() + tail_samples()` samples it holds none of
                // its earlier audio; after a shorter gap, audio still in the line can sound.
                let x = channels.get(c).map_or(0.0, |io| flush32(io[i]));
                line[self.pos] = x;
                sum += x;
                self.tracker.measure(c, x);
            }
            let single = self.lines[self.tracker.channel][self.pos];
            self.tracker.push(sum / ch as f32, single);
            let gain_a = self.advance();
            // The taps' speed at the middle of the frame that the formant stage reads next.
            let mid_frame = self.rates.pop_front().unwrap_or(1.0);
            self.rates.push_back(self.rate);
            let mix = if self.follow_mix < follow_target {
                (self.follow_mix + self.fade_step).min(follow_target)
            } else {
                (self.follow_mix - self.fade_step).max(follow_target)
            };
            self.follow_mix = mix;
            // The formant stage moves the envelope back by the inverse of the taps' speed. While Keep
            // Formants is off and faded out, the stage's frames copy the shifted voice, so switching
            // it on crossfades from a delayed copy instead of from silence.
            let warp = if mix > 0.0 { (1.0 / mid_frame) as f32 } else { 1.0 };
            // A channel the block leaves out still reads its line into the formant stage, so the
            // audio its line holds reaches the stage on time; only its output is dropped.
            for (c, line) in self.lines.iter().enumerate() {
                let y = match gain_a {
                    Some(g) => g * self.reads[0].sample(line, self.pos) + (1.0 - g) * self.reads[1].sample(line, self.pos),
                    None => line[(self.pos + dry_at) & self.mask] as f64,
                };
                let y = y.clamp(-f32::MAX as f64, f32::MAX as f64);
                let z = self.follow.tick(c, y as f32, warp);
                // The stage's output is `n` samples later than `y`, so a switch fades one out
                // before the other comes in instead of mixing them.
                let out = if mix < 0.5 { (1.0 - 2.0 * mix) * y } else { (2.0 * mix - 1.0) * z as f64 };
                if let Some(io) = channels.get_mut(c) {
                    io[i] = out.clamp(-f32::MAX as f64, f32::MAX as f64) as f32;
                }
            }
            self.pos = (self.pos + 1) & self.mask;
        }
    }
}

/// Spectral envelope of the recent input from linear prediction, and the warp that moves it.
/// Every buffer is sized at creation.
#[derive(Clone, Debug)]
struct Envelope {
    fft: Fft,
    /// Hann window over the analyzed history.
    window: Vec<f64>,
    /// Gaussian lag window, one value per autocorrelation lag (`order + 1`).
    lags: Vec<f64>,
    frame: Vec<f64>,
    r: Vec<f64>,
    /// Predictor coefficients, `a[0] = 1`.
    a: Vec<f64>,
    prev: Vec<f64>,
    re: Vec<f32>,
    im: Vec<f32>,
    /// Natural log of the envelope's magnitude, bins 0..=n/2 of the STFT.
    log: Vec<f32>,
}

impl Envelope {
    /// An envelope for STFT frames of `n` points, read from the last `2 n` samples.
    fn new(n: usize, sample_rate: f32) -> Self {
        let order = ((sample_rate / 1000.0).round() as usize + 2).clamp(MIN_ORDER, MAX_ORDER);
        let w = 2 * n;
        let window = (0..w).map(|i| 0.5 - 0.5 * (2.0 * PI * (i as f64 + 0.5) / w as f64).cos()).collect();
        let lags = (0..=order)
            .map(|i| {
                let x = 2.0 * PI * LAG_HZ * i as f64 / sample_rate as f64;
                (-0.5 * x * x).exp()
            })
            .collect();
        Envelope {
            fft: Fft::new(n),
            window,
            lags,
            frame: vec![0.0; w],
            r: vec![0.0; order + 1],
            a: vec![0.0; order + 1],
            prev: vec![0.0; order + 1],
            re: vec![0.0; n],
            im: vec![0.0; n],
            log: vec![0.0; n / 2 + 1],
        }
    }

    /// Reads the envelope of the newest `2 n` samples of `history`. Returns `false` for silence,
    /// which has no envelope.
    fn measure(&mut self, history: &History) -> bool {
        let mask = history.ring.len() - 1;
        for (i, (v, w)) in self.frame.iter_mut().zip(&self.window).enumerate() {
            *v = history.ring[(history.pos + i) & mask] as f64 * w;
        }
        let len = self.frame.len();
        self.r[0] = dot(&self.frame, &self.frame) * self.lags[0];
        if !(self.r[0] > 0.0 && self.r[0].is_finite()) {
            return false;
        }
        for (lag, (r, w)) in self.r.iter_mut().zip(&self.lags).enumerate().skip(1) {
            *r = dot(&self.frame[..len - lag], &self.frame[lag..]) * w;
        }
        self.r[0] *= 1.0 + WHITE;
        levinson(&self.r, &mut self.a, &mut self.prev);
        // The envelope is 1 / |A| on the bins of the STFT.
        self.re.fill(0.0);
        self.im.fill(0.0);
        for (v, a) in self.re.iter_mut().zip(&self.a) {
            *v = *a as f32;
        }
        self.fft.forward(&mut self.re, &mut self.im);
        for (l, (re, im)) in self.log.iter_mut().zip(self.re.iter().zip(&self.im)) {
            *l = (-0.5 * (*re as f64 * *re as f64 + *im as f64 * *im as f64 + 1e-30).ln()) as f32;
        }
        true
    }

    /// Multiplies the half spectrum `re`/`im` (bins 0..=n/2) by the envelope read at `bin /
    /// ratio` over the envelope at the bin, so the envelope moves up by `ratio` and the
    /// harmonics stay. A frame with a non-finite bin is replaced with silence.
    fn warp(&self, re: &mut [f32], im: &mut [f32], ratio: f32) {
        let half = self.log.len();
        let (re, im) = (&mut re[..half], &mut im[..half]);
        if !re.iter().chain(im.iter()).fold(true, |ok, v| ok & v.is_finite()) {
            re.fill(0.0);
            im.fill(0.0);
            return;
        }
        let last = (half - 1) as f32;
        for k in 0..half {
            let src = (k as f32 / ratio).min(last);
            let i = src as usize;
            let e = match self.log.get(i + 1) {
                Some(next) => self.log[i] + (src - i as f32) * (next - self.log[i]),
                None => self.log[i],
            };
            let g = ((e - self.log[k]) as f64).min(MAX_BOOST).exp() as f32;
            re[k] *= g;
            im[k] *= g;
        }
    }
}

/// Dot product of two slices of the same length, in four running sums so it vectorizes.
fn dot(a: &[f64], b: &[f64]) -> f64 {
    let mut sums = [0.0f64; 4];
    let ((ca, ra), (cb, rb)) = (a.as_chunks::<4>(), b.as_chunks::<4>());
    for (x, y) in ca.iter().zip(cb) {
        for ((s, x), y) in sums.iter_mut().zip(x).zip(y) {
            *s += x * y;
        }
    }
    let rest: f64 = ra.iter().zip(rb).map(|(x, y)| x * y).sum();
    (sums[0] + sums[1]) + (sums[2] + sums[3]) + rest
}

/// Levinson-Durbin recursion: the predictor `a` (`a[0] = 1`) of the autocorrelation `r`. It
/// stops at the first reflection coefficient that would make the predictor unstable.
fn levinson(r: &[f64], a: &mut [f64], prev: &mut [f64]) {
    a.fill(0.0);
    a[0] = 1.0;
    let mut err = r[0];
    for i in 1..a.len() {
        let acc = r[i] + (1..i).map(|j| a[j] * r[i - j]).sum::<f64>();
        let k = -acc / err;
        // NaN (from a zero error) also stops the recursion.
        if k.is_nan() || k.abs() >= 1.0 {
            return;
        }
        prev[..i].copy_from_slice(&a[..i]);
        for j in 1..i {
            a[j] = prev[j] + k * prev[i - j];
        }
        a[i] = k;
        err *= 1.0 - k * k;
    }
}

/// The newest samples of one channel, for the envelope.
#[derive(Clone, Debug)]
struct History {
    ring: Vec<f32>,
    /// Where the next sample goes, which is also the oldest sample.
    pos: usize,
}

impl History {
    fn push(&mut self, x: f32) {
        self.ring[self.pos] = x;
        self.pos = (self.pos + 1) & (self.ring.len() - 1);
    }

    fn reset(&mut self) {
        self.ring.fill(0.0);
        self.pos = 0;
    }
}

/// STFT stage that moves each channel's envelope, fed one sample at a time: the formant
/// shifter, and the formant stage of `voice_pitch`'s Keep Formants.
#[derive(Clone, Debug)]
struct Stage {
    n: usize,
    hop: usize,
    scale: f32,
    spec: Spectral,
    stft: Vec<StftChannel>,
    history: Vec<History>,
    env: Envelope,
}

impl Stage {
    fn new(sample_rate: f32, channels: usize) -> Self {
        let n = formant_size(sample_rate);
        Stage {
            n,
            hop: n / 4,
            // √Hann on both sides is Hann, which sums to 2 at a hop of n/4; the inverse FFT is
            // unscaled.
            scale: 1.0 / (2 * n) as f32,
            spec: Spectral::new(n, true),
            stft: vec![StftChannel::new(n); channels],
            history: vec![History { ring: vec![0.0; 2 * n], pos: 0 }; channels],
            env: Envelope::new(n, sample_rate),
        }
    }

    fn reset(&mut self) {
        self.stft.iter_mut().for_each(StftChannel::reset);
        self.history.iter_mut().for_each(History::reset);
    }

    /// Pushes one sample of a channel and returns the stage's output for it, `n` samples later.
    /// A frame moves the envelope by `ratio`, which can spread a sound over the frame, so the
    /// output can go on for up to `n` samples more (the tail). At a ratio of 1, and for silence, a frame only
    /// windows and adds its input, which needs no FFT.
    fn tick(&mut self, channel: usize, x: f32, ratio: f32) -> f32 {
        let Stage { n, hop, scale, spec, stft, history, env } = self;
        let half = *n / 2 + 1;
        history[channel].push(x);
        let history = &history[channel];
        let z = stft[channel].tick(x, *hop, &mut |input, out| {
            if ratio != 1.0 && env.measure(history) {
                spec.analyze(input);
                env.warp(&mut spec.re[..half], &mut spec.im[..half], ratio);
                spec.synthesize_add(out, *scale);
            } else {
                for ((o, x), w) in out.iter_mut().zip(input).zip(&spec.window) {
                    *o += x * w * w * 0.5;
                }
            }
        });
        // A huge finite input can overflow the inverse FFT.
        flush32(z)
    }
}

/// Formant shifter for a live voice: moves the spectral envelope by -12 to +12 semitones (a ratio
/// of 0.5 to 2) and keeps the harmonics. Its latency is the STFT size, 512 samples (10.7 ms) at
/// 48 kHz.
pub struct VoiceFormant {
    pv: ParamValues,
    stage: Stage,
    ratio: f32,
}

impl VoiceFormant {
    pub const PARAMS: &'static [ParamSpec] = &[ParamSpec::new("semitones", "Formant Shift", -12.0, 12.0, 0.0, Unit::Semitones)];

    pub fn new(sample_rate: f32, channels: usize) -> Self {
        let sample_rate = crate::sane_sample_rate(sample_rate);
        let mut s = VoiceFormant { pv: ParamValues::new(Self::PARAMS), stage: Stage::new(sample_rate, crate::sane_channels(channels)), ratio: 1.0 };
        s.apply_params(true);
        s
    }

    fn apply_params(&mut self, _snap: bool) {
        self.ratio = 2f32.powf(self.pv.v("semitones") / 12.0);
    }
}

impl AudioEffect for VoiceFormant {
    param_plumbing!("voice_formant");
    fn latency(&self) -> usize {
        self.stage.n
    }
    fn tail_samples(&self) -> usize {
        self.stage.n
    }
    fn reset(&mut self) {
        self.stage.reset();
    }
    fn process(&mut self, channels: &mut [&mut [f32]]) {
        let len = block_len(channels);
        for i in 0..len {
            for c in 0..self.stage.stft.len() {
                // A non-finite sample is taken as silence, so it never reaches the output. A
                // channel the block leaves out is fed silence while its state advances, so after
                // a gap of at least `latency() + tail_samples()` samples it holds none of its
                // earlier audio; after a shorter gap, audio still pending can sound.
                match channels.get_mut(c) {
                    Some(io) => io[i] = self.stage.tick(c, flush32(io[i]), self.ratio),
                    None => {
                        self.stage.tick(c, 0.0, self.ratio);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::C;
    use crate::testutil::*;

    const SR: f32 = 48000.0;

    fn shifter(semitones: f32, cents: f32) -> VoicePitch {
        let mut p = VoicePitch::new(SR, 2);
        assert!(p.set_param("semitones", semitones) && p.set_param("cents", cents));
        p.reset();
        p
    }

    fn run(p: &mut VoicePitch, x: &[f32]) -> Vec<f32> {
        let (mut l, mut r) = (x.to_vec(), x.to_vec());
        p.process(&mut [&mut l, &mut r]);
        assert_eq!(l, r, "both channels get the same shift");
        l
    }

    /// One second of output after the first half second.
    fn settled(y: &[f32]) -> &[f32] {
        &y[SR as usize / 2..SR as usize * 3 / 2]
    }

    /// Frequency of the strongest component between `lo` and `hi` Hz, to 0.01 Hz.
    fn peak_hz(x: &[f32], lo: f64, hi: f64) -> f64 {
        let best = |from: f64, to: f64, step: f64| {
            let n = ((to - from) / step) as usize;
            (0..=n)
                .map(|i| from + i as f64 * step)
                .max_by(|a, b| tone_amplitude(x, *a, SR as f64).total_cmp(&tone_amplitude(x, *b, SR as f64)))
                .unwrap_or(from)
        };
        let coarse = best(lo, hi, 0.25);
        best(coarse - 0.25, coarse + 0.25, 0.01)
    }

    fn cents(f: f64, want: f64) -> f64 {
        1200.0 * (f / want).log2()
    }

    /// A voiced tone shifted by an octave either way, or by a fifth with a fine offset, lands on
    /// the shifted frequency within 2 cents.
    #[test]
    fn a_shifted_tone_reads_the_shifted_frequency() {
        for (f_in, semis, fine) in [(220.0, 12.0, 0.0), (220.0, -12.0, 0.0), (180.0, 7.0, 30.0), (110.0, -24.0, 0.0)] {
            let mut p = shifter(semis, fine);
            let y = run(&mut p, &sine(f_in, 0.5, SR as f64, SR as usize * 2, 0.0));
            let want = f_in * 2f64.powf((semis as f64 + fine as f64 / 100.0) / 12.0);
            let got = peak_hz(settled(&y), want * 0.9, want * 1.1);
            assert!(cents(got, want).abs() < 2.0, "{f_in} Hz {semis:+} st {fine:+} ct: {got} Hz, want {want}");
        }
    }

    /// On a voiced tone the taps are spaced by whole periods, so the crossfades do not beat:
    /// almost all the output is the shifted tone.
    #[test]
    fn a_voiced_tone_crossfades_without_beating() {
        for (f_in, semis) in [(220.0, 7.0), (150.0, -5.0), (300.0, 12.0)] {
            let mut p = shifter(semis, 0.0);
            let y = run(&mut p, &sine(f_in, 0.5, SR as f64, SR as usize * 2, 0.0));
            let rest = beside_tone_db(&y, f_in * 2f64.powf(semis as f64 / 12.0));
            assert!(rest < -40.0, "{f_in} Hz {semis:+} st: {rest:.1} dB beside the tone");
        }
    }

    /// With a silent first channel, a voice on the other two channels in opposite polarity is
    /// still tracked from one of them and crossfades without beating.
    #[test]
    fn opposite_polarity_beside_a_silent_first_channel_is_still_tracked() {
        let mut p = VoicePitch::new(SR, 3);
        assert!(p.set_param("semitones", 7.0));
        p.reset();
        let n = SR as usize * 2;
        let mut silent = vec![0.0f32; n];
        let mut l = sine(220.0, 0.5, SR as f64, n, 0.0);
        let mut r: Vec<f32> = l.iter().map(|v| -v).collect();
        p.process(&mut [&mut silent, &mut l, &mut r]);
        assert!(silent.iter().all(|v| *v == 0.0));
        assert!(l.iter().zip(&r).all(|(a, b)| *a == -*b));
        let rest = beside_tone_db(&l, 220.0 * 2f64.powf(7.0 / 12.0));
        assert!(rest < -40.0, "{rest:.1} dB beside the tone");
    }

    /// A voice whose two channels have opposite polarity, which cancel in their mean, is still
    /// tracked and crossfades without beating.
    #[test]
    fn opposite_polarity_channels_are_still_tracked() {
        let mut p = shifter(7.0, 0.0);
        let mut l = sine(220.0, 0.5, SR as f64, SR as usize * 2, 0.0);
        let mut r: Vec<f32> = l.iter().map(|v| -v).collect();
        p.process(&mut [&mut l, &mut r]);
        assert!(l.iter().zip(&r).all(|(a, b)| *a == -*b));
        let rest = beside_tone_db(&l, 220.0 * 2f64.powf(7.0 / 12.0));
        assert!(rest < -40.0, "{rest:.1} dB beside the tone");
    }

    /// Level of everything but the strongest component near `want`, against that component, in
    /// the settled output.
    fn beside_tone_db(y: &[f32], want: f64) -> f64 {
        let tail = settled(y);
        let tone = tone_amplitude(tail, peak_hz(tail, want * 0.98, want * 1.02), SR as f64) / std::f64::consts::SQRT_2;
        db((rms(tail).powi(2) - tone * tone).max(0.0).sqrt() / tone)
    }

    /// The output of `p` for a tone of `f` Hz, against the level of the input. The left channel
    /// carries the cosine and the right one the sine, so each pair of samples gives the level and
    /// the phase of the tone at that moment. `steps` lists each shift with the samples it lasts.
    fn phasor(p: &mut VoicePitch, f: f64, steps: &[(f32, usize)]) -> Vec<C> {
        let n = steps.iter().map(|s| s.1).sum();
        let (mut l, mut r) = (sine(f, 0.5, SR as f64, n, PI / 2.0), sine(f, 0.5, SR as f64, n, 0.0));
        let mut pos = 0;
        for (semis, len) in steps {
            assert!(p.set_param("semitones", *semis));
            p.process(&mut [&mut l[pos..pos + len], &mut r[pos..pos + len]]);
            pos += len;
        }
        l.iter().zip(&r).map(|(a, b)| C::new(2.0 * *a as f64, 2.0 * *b as f64)).collect()
    }

    /// A sustained tone keeps its level and its phase takes no jump when a shift starts, turns into
    /// the opposite one and goes back to 0, wherever in a sweep that happens. From 20 ms after the
    /// return on, the output is the input delayed by the latency, bit for bit.
    #[test]
    fn a_tone_keeps_its_level_when_a_shift_starts_turns_and_ends() {
        // The tracker knows the period before the first shift, and each return gets 500 samples
        // past the 20 ms.
        let (lead, rest) = (4_800, 500);
        let back = (SR * BYPASS_MS / 1000.0) as usize + rest;
        for f in [110.0, 187.0, 251.0, 440.0, 880.0] {
            for semis in [-12.0, -5.0, 0.5, 7.0, 24.0] {
                let mut steps = vec![(0.0, lead)];
                steps.extend((0..4).flat_map(|k| [(semis, 2_400 + 397 * k), (-semis, 1_900 + 211 * k), (0.0, back)]));
                let mut p = shifter(0.0, 0.0);
                let z = phasor(&mut p, f, &steps);
                let (low, high) = z[lead..].iter().map(|v| db(v.abs())).fold((0.0f64, 0.0f64), |(lo, hi), v| (lo.min(v), hi.max(v)));
                assert!(low > -0.1 && high < 0.1, "{f} Hz {semis:+} st: the level went from {low:.2} to {high:.2} dB");
                // On the way back to the plain delay a tap reads up to three eighths faster than the input.
                let fastest = 2f64.powf(f64::from(semis.abs()) / 12.0).max(1.375) * 2.0 * PI * f / SR as f64;
                let step = z[lead - 1..].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
                assert!(step < 1.05 * fastest, "{f} Hz {semis:+} st: a step of {step:.4}, and the tone moves by up to {fastest:.4}");
                let x = sine(f, 0.5, SR as f64, z.len(), PI / 2.0);
                let mut end = 0;
                for (shift, len) in steps {
                    end += len;
                    let plain = (end - rest..end).all(|i| z[i].re == 2.0 * f64::from(x[i - p.latency()]));
                    assert_eq!(plain, shift == 0.0, "{f} Hz {shift:+} st: the plain delay before sample {end}");
                }
            }
        }
    }

    /// With the pitch raised, a partial that lands past the Nyquist frequency is taken out instead
    /// of folding back into the band: 11.5 kHz raised by 24 semitones at 48 kHz would fold to
    /// 2 kHz, and 6.9 kHz to 20.4 kHz. What stays in the band keeps its level, both the fundamental
    /// beside that partial and a partial raised to two thirds of the Nyquist frequency.
    #[test]
    fn a_partial_raised_past_the_nyquist_frequency_does_not_fold_back() {
        // The second half of `x`, shifted.
        let shifted = |sr: f64, semis: f32, fine: f32, x: &[f32]| {
            let mut p = VoicePitch::new(sr as f32, 1);
            assert!(p.set_param("semitones", semis) && p.set_param("cents", fine));
            p.reset();
            let mut y = x.to_vec();
            p.process(&mut [&mut y]);
            y.split_off(x.len() / 2)
        };
        for (sr, semis, fine, high) in [
            (48_000.0, 24.0, 0.0, 11_500.0),
            (48_000.0, 24.0, 0.0, 6_900.0),
            (48_000.0, 24.0, 100.0, 8_000.0),
            (48_000.0, 12.0, 0.0, 16_000.0),
            (44_100.0, 7.0, 0.0, 20_000.0),
            (96_000.0, 24.0, 0.0, 16_000.0),
        ] {
            let ratio = 2f64.powf((f64::from(semis) + f64::from(fine) / 100.0) / 12.0);
            let at = format!("{high} Hz {semis:+} st {fine:+} ct at {sr} Hz");
            assert!(high * ratio > sr / 2.0, "{at} stays in the band");
            let partial = sine(high, 0.2, sr, sr as usize / 2, 0.0);
            let folded = db(rms(&shifted(sr, semis, fine, &partial)) / rms(&partial));
            assert!(folded < -60.0, "{at}: it folded back at {folded:.1} dB");
            let voice: Vec<f32> = sine(250.0, 0.3, sr, partial.len(), 0.0).iter().zip(&partial).map(|(a, b)| a + b).collect();
            let kept = db(tone_amplitude(&shifted(sr, semis, fine, &voice), 250.0 * ratio, sr) / 0.3);
            assert!(kept.abs() < 0.1, "{at}: the level of the fundamental beside it changed by {kept:.2} dB");
        }
        let inside = sine(4_000.0, 0.2, SR as f64, SR as usize / 2, 0.0);
        let kept = db(rms(&shifted(SR as f64, 24.0, 0.0, &inside)) / rms(&inside));
        assert!(kept.abs() < 0.1, "4 kHz raised to 16 kHz changed by {kept:.2} dB");
    }

    /// The low-pass closes before the taps speed up, both while a shift comes in and on the way back
    /// to the plain delay, so a partial that they move past the Nyquist frequency does not fold back
    /// in the meantime either.
    #[test]
    fn nothing_folds_back_while_a_shift_comes_in_or_ends() {
        let level = 0.5;
        // Before and after the change each partial is above the edge, and folded it would be below. The
        // tap that brings the shift down by 0.2 semitones has a longer way back at each later moment.
        for (partial, from, to, edge) in [(11_500.0, 0.0, 24.0, 6_000.0), (23_500.0, -0.2, 0.0, 18_000.0)] {
            let low_pass = Coeffs::design(FilterType::LowPass, SR as f64, edge, std::f64::consts::FRAC_1_SQRT_2, 0.0);
            let peaks = (0..8).map(|k| {
                let at = 6_000 + 1_901 * k;
                let mut y = sine(partial, level, SR as f64, at + 6_000, 0.0);
                let mut p = shifter(from, 0.0);
                p.process(&mut [&mut y[..at]]);
                assert!(p.set_param("semitones", to));
                p.process(&mut [&mut y[at..]]);
                (0..4).for_each(|_| Biquad::new().process(&low_pass, &mut y));
                y[at..].iter().fold(0.0f32, |m, v| m.max(v.abs()))
            });
            let heard = db(f64::from(peaks.fold(0.0, f32::max)) / level);
            assert!(heard < -40.0, "{partial} Hz from {from} to {to} st is heard below {edge} Hz at {heard:.1} dB");
        }
    }

    /// The pitch begins to rise as soon as an upward shift is set, however small it is: after 5 ms a
    /// tone is higher by more than a hundredth.
    #[test]
    fn an_upward_shift_is_heard_from_its_start() {
        let f = 440.0;
        for semis in [1.0, 5.0, 24.0] {
            let z = phasor(&mut shifter(0.0, 0.0), f, &[(0.0, 4_800), (semis, 240)]);
            let turn = z[z.len() - 1] * z[z.len() - 2].conj();
            let speed = turn.im.atan2(turn.re) / (2.0 * PI * f / SR as f64);
            assert!(speed > 1.01, "{semis:+} st: the tone moves {speed:.4} times as fast after 5 ms");
        }
    }

    /// The low-pass glides to the limit of a new ratio: a partial that the new limit takes out
    /// fades away, and one that it lets in again fades in, instead of stopping or starting at once.
    #[test]
    fn a_partial_past_the_new_limit_fades_out_and_in_again() {
        // 8 kHz is below the limit of 12 kHz at +12 semitones and above the one of 6 kHz at +24.
        let steps = [(12.0, 6_000), (24.0, 3_000), (12.0, 3_000), (24.0, 3_000), (0.0, 3_000)];
        let level: Vec<f64> = phasor(&mut shifter(12.0, 0.0), 8_000.0, &steps).iter().map(|v| v.abs()).collect();
        for (i, want) in [(5_999, 1.0), (8_999, 0.0), (11_999, 1.0), (14_999, 0.0), (17_999, 1.0)] {
            assert!((level[i] - want).abs() < 0.05, "sample {i}: the level is {:.3} and not {want}", level[i]);
        }
        let step = level[3_000..].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
        assert!(step < 0.02, "the level jumped by {step:.3}");
    }

    /// A reset starts the shifter afresh at the shift that is set, whatever it did before.
    #[test]
    fn a_reset_forgets_the_sweep_and_the_glide() {
        // At 16 kHz the first sound comes out within half a frame of the formant stage.
        for (sr, keep) in [(SR, 0.0), (16_000.0, 1.0)] {
            let fresh = |semis: f32| {
                let mut p = VoicePitch::new(sr, 2);
                assert!(p.set_param("semitones", semis) && p.set_param("formant_follow", keep));
                p.reset();
                p
            };
            let x = vowel(200.0, 600.0, 1_500.0, sr as f64, 6_000);
            let mut used = fresh(0.0);
            run(&mut used, &x);
            assert!(used.set_param("semitones", 12.0));
            run(&mut used, &x[..300]);
            used.reset();
            let (y, want) = (run(&mut used, &x), run(&mut fresh(12.0), &x));
            assert!(y.iter().any(|v| v.abs() > 0.05), "{sr} Hz: the output is silent");
            assert_eq!(y.iter().zip(&want).position(|(a, b)| a != b), None, "{sr} Hz: the first sample that differs");
        }
    }

    /// The output of a burst, shifted or not, comes from taps within the spacing of the latency:
    /// nothing sounds earlier than `latency - tail` or later than `latency + tail` around it.
    #[test]
    fn a_shifted_burst_stays_within_the_spacing_of_the_latency() {
        for semis in [0.0, -24.0, -3.0, 5.0, 24.0] {
            let mut p = shifter(semis, 0.0);
            let (n, at, len) = (8000, 1777, 1000);
            let mut rng = Rng::new(7);
            let mut x = vec![0.0f32; n];
            x[at..at + len].iter_mut().for_each(|v| *v = 0.5 * rng.uniform());
            let y = run(&mut p, &x);
            let reach = p.tail_samples();
            let (lo, hi) = (at + p.latency() - reach, at + len + p.latency() + reach);
            assert!(y.iter().enumerate().all(|(i, v)| *v == 0.0 || (lo..hi).contains(&i)), "{semis}");
            assert!(y.iter().any(|v| v.abs() > 0.05), "{semis}: the burst is lost");
        }
    }

    /// Over whole sweeps, the oldest sample either tap reads, interpolation included, lies within
    /// the latency plus the tail, so a render that compensates the latency and runs the tail past
    /// the end of the input keeps every sample the taps still hold.
    #[test]
    fn the_tail_covers_the_oldest_sample_a_tap_reads() {
        for semis in [-24.0, -3.0, 5.0, 24.0] {
            let mut p = shifter(semis, 0.0);
            let mut oldest = 0;
            for _ in 0..SR as usize {
                assert!(p.advance().is_some(), "{semis}: the taps are at rest");
                oldest = p.reads.iter().fold(oldest, |o, r| o.max(r.oldest));
            }
            assert!(oldest > p.latency(), "{semis}: the taps never sweep past the latency");
            assert!(oldest <= p.latency() + p.tail_samples(), "{semis}: a tap reads {oldest} samples back");
        }
    }

    /// A gliding voiced tone gives the same output however the stream is cut into blocks, spacing
    /// changes included, while the shift changes, goes back to 0 and starts again on the way there.
    #[test]
    fn output_does_not_depend_on_how_the_stream_is_cut() {
        let n = 40_000;
        let x: Vec<f32> = (0..n)
            .map(|i| (0.4 * (2.0 * std::f64::consts::PI * (120.0 * i as f64 / 48_000.0 + 0.6 * (i as f64 / 48_000.0).powi(2) * 200.0)).sin()) as f32)
            .collect();
        let changes = [(17_321, -9.0), (22_003, 0.0), (22_400, 12.0), (30_011, 0.0), (33_333, 3.0)];
        let run_cut = |sizes: &mut dyn FnMut() -> usize| {
            let mut p = shifter(4.0, 0.0);
            let mut y = x.clone();
            let mut pos = 0;
            while pos < n {
                if let Some((_, semis)) = changes.iter().find(|c| c.0 == pos) {
                    p.set_param("semitones", *semis);
                }
                let next = changes.iter().map(|c| c.0).find(|at| *at > pos).unwrap_or(n);
                let len = sizes().min(next - pos);
                p.process(&mut [&mut y[pos..pos + len]]);
                pos += len;
            }
            y
        };
        let whole = run_cut(&mut || usize::MAX);
        let mut rng = Rng::new(11);
        let cut = run_cut(&mut || (rng.next_u64() % 700) as usize);
        assert!(whole.iter().zip(&cut).all(|(a, b)| a.to_bits() == b.to_bits()));
    }

    /// NaN, infinite and the largest finite samples in a shifted voice give finite output, and
    /// the voice is still shifted afterwards.
    #[test]
    fn non_finite_and_huge_samples_give_finite_output() {
        let mut x = sine(200.0, 0.5, SR as f64, SR as usize * 2, 0.0);
        for (i, bad) in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -f32::MAX].into_iter().enumerate() {
            x[3000 + i * 1500] = bad;
            x[3001 + i * 1500] = bad;
        }
        for semis in [-7.0, 12.0] {
            let y = run(&mut shifter(semis, 0.0), &x);
            assert_eq!(y.iter().position(|v| !v.is_finite()), None, "{semis:+} st: the first sample that is not finite");
            let want = 200.0 * 2f64.powf(f64::from(semis) / 12.0);
            let tail = settled(&y);
            assert!(cents(peak_hz(tail, want * 0.9, want * 1.1), want).abs() < 2.0, "{semis:+} st");
            assert!(db(rms(tail) / (0.5 / std::f64::consts::SQRT_2)).abs() < 1.0, "{semis:+} st: level {}", rms(tail));
        }
    }

    /// Two-pole resonance magnitude at `f`, 1 at `center`.
    fn resonance(f: f64, center: f64, bandwidth: f64) -> f64 {
        center * bandwidth / ((center * center - f * f).powi(2) + (f * bandwidth).powi(2)).sqrt()
    }

    /// A vowel: harmonics of `f0` up to 6 kHz shaped by two formants (`f1` with an 80 Hz
    /// bandwidth, `f2` with 120 Hz and half the level) over a floor 34 dB down.
    fn vowel(f0: f64, f1: f64, f2: f64, sr: f64, n: usize) -> Vec<f32> {
        let harmonics: Vec<(f64, f64)> = (1..)
            .map(|k| k as f64 * f0)
            .take_while(|f| *f < 6000.0)
            .map(|f| (f, 0.02 + resonance(f, f1, 80.0) + 0.5 * resonance(f, f2, 120.0)))
            .collect();
        (0..n)
            .map(|i| {
                let t = i as f64 / sr;
                (0.08 * harmonics.iter().map(|(f, a)| a * (2.0 * std::f64::consts::PI * f * t).sin()).sum::<f64>()) as f32
            })
            .collect()
    }

    /// The envelope peak of `y` between `lo` and `hi` Hz, read from the amplitudes of the
    /// harmonics of `f0` with a parabola through the strongest one and its neighbors (in dB).
    fn envelope_peak(y: &[f32], f0: f64, lo: f64, hi: f64, sr: f64) -> f64 {
        let amp = |k: usize| tone_amplitude(y, k as f64 * f0, sr).max(1e-12).ln();
        let ks = (lo / f0).ceil() as usize..=(hi / f0).floor() as usize;
        let k = ks.max_by(|a, b| amp(*a).total_cmp(&amp(*b))).unwrap_or(1);
        let (a, b, c) = (amp(k - 1), amp(k), amp(k + 1));
        let denom = a - 2.0 * b + c;
        let shift = if denom.abs() > 1e-12 { (0.5 * (a - c) / denom).clamp(-1.0, 1.0) } else { 0.0 };
        (k as f64 + shift) * f0
    }

    /// The second of `y` after its first half second, at the rate `sr`.
    fn settled_at(y: &[f32], sr: f64) -> &[f32] {
        &y[sr as usize / 2..sr as usize * 3 / 2]
    }

    /// The two formants of the vowel test signal (600 and 2000 Hz) in `y`, each looked for within
    /// a window moved by `ratio`, with `y`'s harmonics at multiples of `f0`.
    fn formants(y: &[f32], f0: f64, ratio: f64, sr: f64) -> (f64, f64) {
        let tail = settled_at(y, sr);
        (envelope_peak(tail, f0, 400.0 * ratio, 1000.0 * ratio, sr), envelope_peak(tail, f0, 1400.0 * ratio, 3000.0 * ratio, sr))
    }

    /// Level of everything off the harmonics of `f0` in `y`'s settled second, against the whole,
    /// in dB.
    fn off_harmonics_db(y: &[f32], f0: f64, sr: f64) -> f64 {
        let tail = settled_at(y, sr);
        let total = rms(tail).powi(2);
        let on: f64 = (1..).map(|k| k as f64 * f0).take_while(|f| *f < sr / 2.0 - f0).map(|f| tone_amplitude(tail, f, sr).powi(2) / 2.0).sum();
        10.0 * ((total - on).max(1e-30) / total).log10()
    }

    /// A formant shift moves both formants of a vowel by the ratio, within a tenth of the move for
    /// the first and 5% for the second, while every partial stays on the harmonics of the
    /// unchanged fundamental. Checked at three voice pitches and three sample rates.
    #[test]
    fn a_formant_shift_moves_the_envelope_and_keeps_the_harmonics() {
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            for f0 in [110.0, 150.0, 220.0] {
                // The analyzed second ends 1.5 seconds into the signal.
                let x = vowel(f0, 600.0, 2000.0, sr, sr as usize * 3 / 2);
                let (p1, p2) = formants(&x, f0, 1.0, sr);
                for semis in [-4.0f32, 4.0] {
                    let mut f = VoiceFormant::new(sr as f32, 1);
                    assert!(f.set_param("semitones", semis));
                    let mut y = x.clone();
                    f.process(&mut [&mut y]);
                    let r = 2f64.powf(semis as f64 / 12.0);
                    let (q1, q2) = formants(&y, f0, r, sr);
                    let at = format!("{sr} Hz, f0 {f0}, {semis:+} st: formants {p1:.0} and {p2:.0} moved to {q1:.0} and {q2:.0}");
                    assert!((q1 / (p1 * r) - 1.0).abs() < 0.12, "{at}");
                    assert!((q2 / (p2 * r) - 1.0).abs() < 0.05, "{at}");
                    let off = off_harmonics_db(&y, f0, sr);
                    assert!(off < -30.0, "{at}: {off:.1} dB off the harmonics");
                }
            }
        }
    }

    /// Keep Formants: the pitch moves up a fourth, and the formants of the vowel stay where they
    /// were (where without it they move with the pitch).
    #[test]
    fn keep_formants_holds_the_envelope_while_the_pitch_moves() {
        let (sr, f0) = (SR as f64, 150.0);
        let x = vowel(f0, 600.0, 2000.0, sr, SR as usize * 2);
        let (p1, p2) = formants(&x, f0, 1.0, sr);
        let r = 2f64.powf(5.0 / 12.0);
        for keep in [false, true] {
            let mut p = shifter(5.0, 0.0);
            assert!(p.set_param("formant_follow", if keep { 1.0 } else { 0.0 }));
            p.reset();
            let y = run(&mut p, &x);
            let want = if keep { 1.0 } else { r };
            let (q1, q2) = formants(&y, f0 * r, want, sr);
            let at = format!("keep {keep}: formants {p1:.0} and {p2:.0} read {q1:.0} and {q2:.0}");
            assert!((q1 / (p1 * want) - 1.0).abs() < 0.12, "{at}");
            assert!((q2 / (p2 * want) - 1.0).abs() < 0.05, "{at}");
            assert!(cents(peak_hz(settled(&y), f0 * r * 0.98, f0 * r * 1.02), f0 * r).abs() < 2.0, "keep {keep}: pitch");
        }
    }

    /// Keep Formants adds the formant shifter's latency to the pitch shifter's while it is on, at
    /// each rate.
    #[test]
    fn the_latency_reports_the_formant_stage() {
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            let n = VoiceFormant::new(sr, 2).latency();
            assert!(n > 0, "{sr}");
            let mut p = VoicePitch::new(sr, 2);
            let base = p.latency();
            assert!(p.set_param("formant_follow", 1.0));
            assert_eq!(p.latency(), base + n, "{sr}");
            assert!(p.set_param("formant_follow", 0.0));
            assert_eq!(p.latency(), base, "{sr}");
        }
    }

    /// After a burst of noise ends, the formant shifter and the pitch shifter with Keep Formants
    /// fall silent within `latency + tail_samples`, so an offline render that drains that long
    /// keeps all of the output.
    #[test]
    fn formant_output_ends_within_the_reported_tail() {
        let (n, at, len) = (12_000, 1_777, 1_000);
        let mut rng = Rng::new(17);
        let mut x = vec![0.0f32; n];
        x[at..at + len].iter_mut().for_each(|v| *v = 0.5 * rng.uniform());
        let mut f = VoiceFormant::new(SR, 1);
        assert!(f.set_param("semitones", 7.0));
        let mut p = shifter(-5.0, 0.0);
        assert!(p.set_param("formant_follow", 1.0));
        p.reset();
        let fxs: [&mut dyn AudioEffect; 2] = [&mut f, &mut p];
        for fx in fxs {
            let mut y = x.clone();
            fx.process(&mut [&mut y]);
            let end = at + len + fx.latency() + fx.tail_samples();
            assert!(y[end..].iter().all(|v| *v == 0.0), "{}: output after {end}", fx.id());
        }
    }

    /// Switching Keep Formants on fades the shifter's own output out over 10 ms and then fades the
    /// formant stage's output, 512 samples later, in over 10 ms: the two never sound together,
    /// so their different delays cannot comb-filter the voice. Checked at a shift of 0, where the
    /// stage passes the voice unchanged.
    #[test]
    fn switching_keep_formants_fades_through_silence() {
        let x = vowel(170.0, 650.0, 1900.0, SR as f64, 12_000);
        let at = 4_000;
        let mut plain = shifter(0.0, 0.0);
        let y = run(&mut plain, &x);
        let mut p = shifter(0.0, 0.0);
        let mut out = x.clone();
        p.process(&mut [&mut out[..at]]);
        assert!(p.set_param("formant_follow", 1.0));
        p.process(&mut [&mut out[at..]]);
        let n = p.follow.n;
        let step = 1.0 / (SR as f64 * BYPASS_MS as f64 / 1000.0);
        for i in at..x.len() {
            let m = ((i - at + 1) as f64 * step).min(1.0);
            let want = if m < 0.5 { (1.0 - 2.0 * m) * y[i] as f64 } else { (2.0 * m - 1.0) * y[i - n] as f64 };
            assert!((out[i] as f64 - want).abs() < 1e-4, "sample {i}: {} against {want}", out[i]);
        }
    }

    /// Keep Formants moves the envelope back by the pitch that the taps gave the middle of its
    /// frame. So the first formant of a vowel keeps its level in the 10 ms after a shift to -12
    /// semitones, when the sound from before still comes out, and 5 to 15 ms after a shift to +24
    /// semitones, when the pitch has begun to rise.
    #[test]
    fn keep_formants_moves_the_envelope_with_the_pitch() {
        // Two periods of the vowel.
        let n = 480;
        let formant = Coeffs::design(FilterType::BandPass, SR as f64, 600.0, 2.0, 0.0);
        for (semis, after) in [(-12.0, 0), (24.0, 240)] {
            for at in [9_600, 9_697, 9_794, 9_891] {
                let mut p = shifter(0.0, 0.0);
                assert!(p.set_param("formant_follow", 1.0));
                p.reset();
                let mut y = vowel(200.0, 600.0, 1_500.0, SR as f64, at + after + n);
                p.process(&mut [&mut y[..at]]);
                assert!(p.set_param("semitones", semis));
                p.process(&mut [&mut y[at..]]);
                Biquad::new().process(&formant, &mut y);
                let level = db(rms(&y[at + after..]) / rms(&y[at - n..at]));
                assert!(level.abs() < 0.5, "{semis:+} st at sample {at}: the formant at 600 Hz changed by {level:.1} dB");
            }
        }
    }

    /// The formant shifter with shift changes part way, and the pitch shifter with Keep Formants
    /// switched on and off part way, give the same output however the stream is cut into blocks.
    #[test]
    fn formant_output_does_not_depend_on_how_the_stream_is_cut() {
        let n = 40_000;
        let x = vowel(130.0, 700.0, 1800.0, SR as f64, n);
        let changes: [(usize, &str, f32); 4] =
            [(9_001, "semitones", 3.0), (17_321, "formant_follow", 1.0), (23_456, "semitones", 7.0), (29_999, "formant_follow", 0.0)];
        let run_cut = |make: &dyn Fn() -> Box<dyn AudioEffect>, sizes: &mut dyn FnMut() -> usize| {
            let mut fx = make();
            let mut y = x.clone();
            let mut pos = 0;
            while pos < n {
                for (at, id, v) in changes {
                    if pos == at {
                        fx.set_param(id, v);
                    }
                }
                let next = changes.iter().map(|c| c.0).find(|at| *at > pos).unwrap_or(n);
                let len = sizes().min(next - pos);
                fx.process(&mut [&mut y[pos..pos + len]]);
                pos += len;
            }
            y
        };
        let makers: [&dyn Fn() -> Box<dyn AudioEffect>; 2] = [
            &|| {
                let mut f = VoiceFormant::new(SR, 1);
                f.set_param("semitones", -5.0);
                Box::new(f)
            },
            &|| Box::new(shifter(-3.0, 0.0)),
        ];
        for make in makers {
            let whole = run_cut(make, &mut || usize::MAX);
            let mut rng = Rng::new(13);
            let cut = run_cut(make, &mut || (rng.next_u64() % 700) as usize);
            assert!(whole.iter().zip(&cut).all(|(a, b)| a.to_bits() == b.to_bits()));
            assert!(whole.iter().any(|v| v.abs() > 0.05));
        }
    }

    /// NaN, infinite and the largest finite samples in a vowel give finite output from the formant
    /// shifter and from Keep Formants, and the formants are still moved afterwards.
    #[test]
    fn formant_stage_output_stays_finite() {
        let (sr, f0) = (SR as f64, 150.0);
        let mut x = vowel(f0, 600.0, 2000.0, sr, SR as usize * 2);
        let (p1, p2) = formants(&x, f0, 1.0, sr);
        for (i, bad) in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -f32::MAX].into_iter().enumerate() {
            x[3000 + i * 1500] = bad;
            x[3001 + i * 1500] = bad;
        }
        let mut f = VoiceFormant::new(SR, 2);
        assert!(f.set_param("semitones", 4.0));
        let (mut l, mut r) = (x.clone(), x.clone());
        f.process(&mut [&mut l, &mut r]);
        assert!(l.iter().chain(&r).all(|v| v.is_finite()));
        let ratio = 2f64.powf(4.0 / 12.0);
        let (q1, _) = formants(&l, f0, ratio, sr);
        assert!((q1 / (p1 * ratio) - 1.0).abs() < 0.12, "{q1}");
        let mut p = shifter(-7.0, 0.0);
        assert!(p.set_param("formant_follow", 1.0));
        let y = run(&mut p, &x);
        assert!(y.iter().all(|v| v.is_finite()));
        assert!(rms(settled(&y)) > 0.01);
        let shifted_f0 = f0 * 2f64.powf(-7.0 / 12.0);
        let (q1, q2) = formants(&y, shifted_f0, 1.0, sr);
        assert!((q1 / p1 - 1.0).abs() < 0.12, "Keep Formants: {p1} read {q1}");
        assert!((q2 / p2 - 1.0).abs() < 0.05, "Keep Formants: {p2} read {q2}");
    }

    /// A block that leaves channels out feeds them silence, so when they come back without a
    /// reset, after a gap at least as long as the latency and the tail, none of their earlier
    /// audio sounds. Checked for the formant shifter and for the pitch shifter with and without
    /// Keep Formants.
    #[test]
    fn channels_left_out_of_a_block_come_back_silent() {
        let mut rng = Rng::new(19);
        let noise: Vec<f32> = (0..4_000).map(|_| 0.5 * rng.uniform()).collect();
        let mut f = VoiceFormant::new(SR, 3);
        assert!(f.set_param("semitones", 4.0));
        let mut plain = VoicePitch::new(SR, 3);
        assert!(plain.set_param("semitones", 5.0));
        plain.reset();
        let mut keep = VoicePitch::new(SR, 3);
        assert!(keep.set_param("semitones", 5.0) && keep.set_param("formant_follow", 1.0));
        keep.reset();
        let fxs: [&mut dyn AudioEffect; 3] = [&mut f, &mut plain, &mut keep];
        for fx in fxs {
            assert!(fx.latency() + fx.tail_samples() <= noise.len(), "{}: the gap is shorter than the latency and the tail", fx.id());
            let (mut a, mut b, mut c) = (noise.clone(), noise.clone(), noise.clone());
            fx.process(&mut [&mut a, &mut b, &mut c]);
            let mut a = noise.clone();
            fx.process(&mut [&mut a]);
            let (mut a, mut b, mut c) = (vec![0.0f32; 4_000], vec![0.0f32; 4_000], vec![0.0f32; 4_000]);
            fx.process(&mut [&mut a, &mut b, &mut c]);
            assert!(b.iter().chain(&c).all(|v| *v == 0.0), "{}: earlier audio came back", fx.id());
        }
    }

    /// With Keep Formants on, a channel left out of a short block while its line still holds an
    /// impulse passes that impulse to the formant stage, so after it comes back its output matches
    /// a channel that was never left out.
    #[test]
    fn a_short_gap_keeps_the_formant_stage_fed() {
        for semitones in [0.0, 5.0] {
            let mut p = VoicePitch::new(SR, 2);
            assert!(p.set_param("semitones", semitones) && p.set_param("formant_follow", 1.0));
            p.reset();
            let (mut a, mut b) = (vec![0.0f32; 480], vec![0.0f32; 480]);
            a[0] = 1.0;
            b[0] = 1.0;
            p.process(&mut [&mut a, &mut b]);
            // The impulse leaves the delay line during samples 480 to 735, while `b` is left out.
            let mut a = vec![0.0f32; 256];
            p.process(&mut [&mut a]);
            let (mut a, mut b) = (vec![0.0f32; 2_000], vec![0.0f32; 2_000]);
            p.process(&mut [&mut a, &mut b]);
            assert!(a.iter().any(|v| v.abs() > 0.01), "{semitones}: the impulse never came out");
            assert_eq!(a, b, "{semitones}: the left-out channel lost the impulse");
        }
    }

    /// A block that leaves a channel out gives the same output, once the channel is back, as a
    /// block that holds silence for it: with Keep Formants on, an impulse just before the block
    /// still sounds afterward.
    #[test]
    fn a_channel_left_out_of_a_block_runs_as_silence() {
        let mut out = Vec::new();
        for omit in [false, true] {
            let mut p = VoicePitch::new(SR, 2);
            assert!(p.set_param("formant_follow", 1.0));
            p.reset();
            let (mut l, mut r) = (vec![0.0f32; 480], vec![0.0f32; 480]);
            r[479] = 1.0;
            p.process(&mut [&mut l, &mut r]);
            let (mut l, mut r) = (vec![0.0f32; 480], vec![0.0f32; 480]);
            if omit {
                p.process(&mut [&mut l]);
            } else {
                p.process(&mut [&mut l, &mut r]);
            }
            let (mut l, mut r) = (vec![0.0f32; 4_000], vec![0.0f32; 4_000]);
            p.process(&mut [&mut l, &mut r]);
            assert!(r.iter().any(|v| *v != 0.0), "omit {omit}: the impulse did not sound");
            out.push((l, r));
        }
        assert!(out[0] == out[1], "leaving the channel out changed the output");
    }

    /// Leaving a silent third channel out of a block does not change the pitch the tracker finds,
    /// so a shifted voice comes out the same on the channels that remain.
    #[test]
    fn a_silent_channel_left_out_keeps_the_tracked_pitch() {
        let n = SR as usize;
        let (low, high) = (sine(187.5, 0.2, SR as f64, n, 0.0), sine(375.0, 0.24, SR as f64, n, 0.0));
        let left: Vec<f32> = low.iter().zip(&high).map(|(a, b)| a + b).collect();
        let right: Vec<f32> = low.iter().zip(&high).map(|(a, b)| -a + b).collect();
        let mut out = Vec::new();
        for omit in [false, true] {
            let mut p = VoicePitch::new(SR, 3);
            assert!(p.set_param("semitones", 5.0));
            p.reset();
            let (mut l, mut r, mut s) = (left.clone(), right.clone(), vec![0.0f32; n]);
            if omit {
                p.process(&mut [&mut l, &mut r]);
            } else {
                p.process(&mut [&mut l, &mut r, &mut s]);
            }
            out.push((l, r));
        }
        assert!(out[0] == out[1], "leaving a silent channel out changed the tracked pitch");
    }

    /// The tracker finds a voice's period down to 70 Hz, also with an upper partial 12 dB below the
    /// fundamental, and reports nothing for silence.
    #[test]
    fn the_tracker_reaches_70_hz() {
        for (f, partial) in [(72.0, 0), (110.0, 0), (440.0, 0), (950.0, 0), (250.0, 12), (220.0, 10), (180.0, 14), (140.0, 17)] {
            let mut t = Tracker::new(SR, 1);
            let upper = sine(f * f64::from(partial), 0.075, SR as f64, SR as usize / 4, 0.0);
            for (v, u) in sine(f, 0.3, SR as f64, upper.len(), 0.0).into_iter().zip(upper) {
                t.push(v + u, v + u);
            }
            let period = t.period.unwrap_or(0.0);
            let read = SR as f64 / period;
            assert!((read / f - 1.0).abs() < 0.005, "{f} Hz with partial {partial} read as {read} Hz");
        }
        let mut t = Tracker::new(SR, 1);
        (0..SR as usize / 4).for_each(|_| t.push(0.0, 0.0));
        assert!(t.period.is_none());
    }
}
