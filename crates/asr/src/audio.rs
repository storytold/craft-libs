//! Bounded microphone audio: interleaved `f32` buffers, a channel downmix and resampling to the
//! 16 kHz mono speech models take.
//!
//! A capture device reports whatever it likes — 44.1 kHz stereo, 48 kHz mono, a buffer of
//! non-finite samples — so every conversion clamps to a range and every length is capped. The
//! limits below are checked by [`AudioBuffer::validate`] before a recognizer converts anything:
//! a hostile sample rate, channel count or buffer length is an error, not an allocation.

/// The sample rate speech models expect.
pub const TARGET_RATE: u32 = 16_000;

/// The highest input rate accepted. Rates above this are refused rather than resampled: no
/// consumer device records there, and the interpolation would carry no more speech.
pub const MAX_SAMPLE_RATE: u32 = 384_000;

/// The most channels accepted in one buffer.
pub const MAX_CHANNELS: u16 = 32;

/// The longest mono result a conversion keeps: one hour at [`TARGET_RATE`]. Longer input is
/// truncated rather than allocated.
pub const MAX_SAMPLES: usize = TARGET_RATE as usize * 60 * 60;

/// The most frames a buffer may hold: one hour at [`TARGET_RATE`], the same span as
/// [`MAX_SAMPLES`] for mono.
pub const MAX_AUDIO_SECONDS: u64 = 60 * 60;

/// The largest buffer in bytes (interleaved `f32`): the one-hour mono cap in [`MAX_SAMPLES`].
pub const MAX_AUDIO_BYTES: u64 = MAX_SAMPLES as u64 * 4;

/// The caps a recognizer applies to the audio it accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The longest buffer in seconds.
    pub max_audio_seconds: u64,
    /// The most interleaved samples in one buffer.
    pub max_samples: usize,
    /// The most bytes in one buffer (four per sample).
    pub max_bytes: u64,
    /// The most segments one session may report.
    pub max_segments: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_audio_seconds: MAX_AUDIO_SECONDS, max_samples: MAX_SAMPLES, max_bytes: MAX_AUDIO_BYTES, max_segments: 100_000 }
    }
}

impl Limits {
    /// A limit set with one second of audio and one segment, for tests of the boundaries.
    pub fn tiny() -> Self {
        Limits { max_audio_seconds: 1, max_samples: TARGET_RATE as usize, max_bytes: u64::from(TARGET_RATE) * 4, max_segments: 1 }
    }
}

/// Why a buffer cannot be used as microphone audio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioError {
    /// A sample rate of zero has no duration and nothing to resample from.
    ZeroSampleRate,
    /// The rate is above [`MAX_SAMPLE_RATE`].
    SampleRateTooHigh { rate: u32, max: u32 },
    /// A channel count of zero has no frames.
    ZeroChannels,
    /// The channel count is above [`MAX_CHANNELS`].
    TooManyChannels { channels: u16, max: u16 },
    /// The sample count is not a whole number of frames.
    PartialFrame { samples: usize, channels: u16 },
    /// The buffer holds more samples than the configured limit.
    TooManySamples { samples: usize, max: usize },
    /// The buffer holds more bytes than the configured limit.
    TooManyBytes { bytes: u64, max: u64 },
    /// The buffer spans more time than the configured limit.
    TooLong { frames: usize, rate: u32, max_seconds: u64 },
}

impl std::fmt::Display for AudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AudioError::ZeroSampleRate => f.write_str("the sample rate is zero"),
            AudioError::SampleRateTooHigh { rate, max } => write!(f, "the sample rate {rate} Hz is above {max} Hz"),
            AudioError::ZeroChannels => f.write_str("the channel count is zero"),
            AudioError::TooManyChannels { channels, max } => write!(f, "the channel count {channels} is above {max}"),
            AudioError::PartialFrame { samples, channels } => {
                write!(f, "{samples} samples are not a whole number of {channels}-channel frames")
            }
            AudioError::TooManySamples { samples, max } => write!(f, "{samples} samples are above the limit of {max}"),
            AudioError::TooManyBytes { bytes, max } => write!(f, "{bytes} bytes are above the limit of {max}"),
            AudioError::TooLong { frames, rate, max_seconds } => {
                write!(f, "{frames} frames at {rate} Hz are longer than {max_seconds} s")
            }
        }
    }
}

impl std::error::Error for AudioError {}

/// A block of captured audio. `samples` are interleaved by [`AudioBuffer::channels`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioBuffer {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub channels: u16,
}

impl AudioBuffer {
    pub fn new(samples: Vec<f32>, sample_rate: u32, channels: u16) -> Self {
        AudioBuffer { samples, sample_rate, channels }
    }

    /// The frames (one sample per channel) the buffer holds. A zero channel count has no frames.
    pub fn frames(&self) -> usize {
        let channels = usize::from(self.channels);
        self.samples.len().checked_div(channels).unwrap_or(0)
    }

    /// The buffer's duration in seconds, zero when the format is unusable.
    pub fn duration_seconds(&self) -> f64 {
        if self.sample_rate == 0 { 0.0 } else { self.frames() as f64 / f64::from(self.sample_rate) }
    }

    /// Check the format and the length against `limits`. This is the only place a hostile
    /// sample rate, channel count or partial frame is noticed; a buffer is never converted
    /// before it passes.
    pub fn validate(&self, limits: &Limits) -> Result<(), AudioError> {
        if self.sample_rate == 0 {
            return Err(AudioError::ZeroSampleRate);
        }
        if self.sample_rate > MAX_SAMPLE_RATE {
            return Err(AudioError::SampleRateTooHigh { rate: self.sample_rate, max: MAX_SAMPLE_RATE });
        }
        if self.channels == 0 {
            return Err(AudioError::ZeroChannels);
        }
        if self.channels > MAX_CHANNELS {
            return Err(AudioError::TooManyChannels { channels: self.channels, max: MAX_CHANNELS });
        }
        if !self.samples.len().is_multiple_of(usize::from(self.channels)) {
            return Err(AudioError::PartialFrame { samples: self.samples.len(), channels: self.channels });
        }
        if self.samples.len() > limits.max_samples {
            return Err(AudioError::TooManySamples { samples: self.samples.len(), max: limits.max_samples });
        }
        let bytes = (self.samples.len() as u64).saturating_mul(4);
        if bytes > limits.max_bytes {
            return Err(AudioError::TooManyBytes { bytes, max: limits.max_bytes });
        }
        let frames = self.frames();
        let allowed = u128::from(self.sample_rate).saturating_mul(u128::from(limits.max_audio_seconds));
        if (frames as u128) > allowed {
            return Err(AudioError::TooLong { frames, rate: self.sample_rate, max_seconds: limits.max_audio_seconds });
        }
        Ok(())
    }

    /// The buffer as mono, averaging the channels (and clamping anything not finite).
    pub fn mono(&self) -> Vec<f32> {
        downmix(&self.samples, self.channels)
    }

    /// The buffer as 16 kHz mono, ready for a [`crate::Recognizer`].
    pub fn mono_16k(&self) -> Vec<f32> {
        resample_linear(&self.mono(), self.sample_rate, TARGET_RATE)
    }
}

/// Average interleaved channels into one. A zero channel count has no samples to average, so
/// it yields nothing; a trailing partial frame contributes the channels it has.
pub fn downmix(samples: &[f32], channels: u16) -> Vec<f32> {
    let channels = usize::from(channels);
    if channels == 0 {
        return Vec::new();
    }
    let take = samples.len().min(MAX_SAMPLES.saturating_mul(channels));
    let samples = &samples[..take];
    match channels {
        1 => samples.iter().map(|sample| clean(*sample)).collect(),
        // Each channel is cleaned before it is summed: one non-finite channel must not turn the
        // whole frame into silence when its neighbours are valid.
        _ => {
            samples.chunks(channels).map(|frame| clean(frame.iter().map(|sample| clean(*sample)).sum::<f32>() / frame.len().max(1) as f32)).collect()
        }
    }
}

/// Resample mono audio by linear interpolation. Same-rate input comes back unchanged; either
/// rate being zero yields nothing, and the result never exceeds [`MAX_SAMPLES`].
pub fn resample_linear(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == 0 || to == 0 || samples.is_empty() {
        return Vec::new();
    }
    if from == to {
        return samples.iter().take(MAX_SAMPLES).map(|sample| clean(*sample)).collect();
    }
    let ratio = f64::from(to) / f64::from(from);
    let out_len = ((samples.len() as f64) * ratio).round();
    let out_len = if out_len.is_finite() { (out_len as usize).min(MAX_SAMPLES) } else { 0 };
    let step = f64::from(from) / f64::from(to);
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * step;
        let i0 = pos.floor().max(0.0) as usize;
        let frac = (pos - i0 as f64) as f32;
        let a = samples.get(i0).copied().map_or(0.0, clean);
        let b = samples.get(i0 + 1).copied().map_or(a, clean);
        out.push(clean(a + (b - a) * frac));
    }
    out
}

fn clean(value: f32) -> f32 {
    if value.is_finite() { value.clamp(-1.0, 1.0) } else { 0.0 }
}

/// A resampler that keeps its position across blocks, so a stream's 16 kHz output does not depend
/// on where the capture blocks divide.
///
/// [`resample_linear`] rounds each block's length on its own: three one-frame blocks at 48 kHz
/// each round to zero samples while the same three frames together give one. This type carries the
/// interpolation phase and the previous block's last sample, so the same stream gives the same
/// samples however it is split. A format change resets the phase, because samples at two rates are
/// not one stream.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamResampler {
    from: u32,
    /// The position of the next output sample, in input samples from the stream's start.
    next: f64,
    /// The input sample immediately before `next`.
    previous: Option<f32>,
    /// Input samples taken so far.
    taken: u64,
}

impl StreamResampler {
    /// A resampler for `from` Hz mono audio into [`TARGET_RATE`].
    pub fn new(from: u32) -> Self {
        StreamResampler { from, next: 0.0, previous: None, taken: 0 }
    }

    /// A resampler that starts `offset` input samples into its first block, at any rate including
    /// [`TARGET_RATE`]. A rate change uses this to carry the fraction of an output sample the
    /// previous run over-produced, so a stream that alternates rates does not gain a sample per
    /// run.
    pub fn at(from: u32, offset: f64) -> Self {
        let mut resampler = StreamResampler::new(from);
        resampler.next = if offset.is_finite() { offset.max(0.0) } else { 0.0 };
        resampler
    }

    /// The input rate this resampler holds the phase for.
    pub fn from_rate(&self) -> u32 {
        self.from
    }

    /// Resample one block, appending its 16 kHz samples to `out`. Output that still needs the
    /// block's next sample waits for the following block, so a position is written once.
    ///
    /// The block's expansion is counted before anything is appended and refused when `out` would
    /// pass [`MAX_SAMPLES`], so a hostile rate cannot grow the output without limit. A refused
    /// block leaves the resampler where it was.
    pub fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) -> Result<(), AudioError> {
        if self.from == 0 || TARGET_RATE == 0 || samples.is_empty() {
            return Ok(());
        }
        let base = self.taken as f64;
        let step = f64::from(self.from) / f64::from(TARGET_RATE);
        if self.from == TARGET_RATE && self.next == base {
            // Same rate and no pending interpolation: the samples already are the output. The
            // phase still advances, so a later flush owes nothing for this block.
            let needed = out.len().saturating_add(samples.len());
            if needed > MAX_SAMPLES {
                return Err(AudioError::TooManySamples { samples: needed, max: MAX_SAMPLES });
            }
            out.extend(samples.iter().copied().map(clean));
            self.taken = self.taken.saturating_add(samples.len() as u64);
            self.next = self.taken as f64;
            self.previous = samples.last().copied().map(clean);
            return Ok(());
        }
        // The positions this block writes, counted the way the loop below advances `next`.
        let count = self.block_len(base, samples.len());
        let needed = out.len().saturating_add(count);
        if needed > MAX_SAMPLES {
            return Err(AudioError::TooManySamples { samples: needed, max: MAX_SAMPLES });
        }
        self.taken = self.taken.saturating_add(samples.len() as u64);
        for _ in 0..count {
            let local = self.next - base;
            // A negative `local` is the first output of a block that needs the sample carried
            // from the previous one; it interpolates from there into this block's first sample.
            let (a, b, frac) = if local < 0.0 {
                (self.previous.unwrap_or_else(|| clean(samples[0])), clean(samples[0]), (local + 1.0) as f32)
            } else {
                let index = (local.floor() as usize).min(samples.len() - 1);
                let a = clean(samples[index]);
                let b = samples.get(index + 1).copied().map_or(a, clean);
                (a, b, (local - index as f64) as f32)
            };
            out.push(clean(a + (b - a) * frac));
            self.next += step;
        }
        self.previous = samples.last().copied().map(clean);
        Ok(())
    }

    /// Append the last samples a stream of `push`ed blocks still owes: the positions from the
    /// final carried sample to the stream's end. Bounded by [`MAX_SAMPLES`] like [`Self::push`].
    pub fn flush(&mut self, out: &mut Vec<f32>) -> Result<(), AudioError> {
        let count = self.remaining();
        let needed = out.len().saturating_add(count as usize);
        if !count.is_finite() || needed > MAX_SAMPLES {
            return Err(AudioError::TooManySamples { samples: needed, max: MAX_SAMPLES });
        }
        if count <= 0.0 {
            return Ok(());
        }
        let last = self.previous.unwrap_or(0.0);
        out.extend(std::iter::repeat_n(last, count as usize));
        self.next += f64::from(self.from) / f64::from(TARGET_RATE) * count;
        Ok(())
    }

    /// How many samples [`StreamResampler::flush`] would append right now, so a caller can hold
    /// room for them before it accepts another block. It is the count `flush` uses, so the room
    /// reserved is the room needed; a count past [`MAX_SAMPLES`] is reported as the cap.
    pub fn pending(&self) -> usize {
        let count = self.remaining();
        if count.is_finite() { (count as usize).min(MAX_SAMPLES) } else { MAX_SAMPLES }
    }

    /// The output positions a block of `frames` starting at `base` writes, counted with the same
    /// repeated addition the emit loop uses. Dividing the distance by `step` instead can disagree
    /// at an integer boundary, because `step` is not exact in binary (44,100 Hz is one such rate),
    /// and an under-count would let the output pass [`MAX_SAMPLES`] by one. Counting stops at one
    /// more than [`MAX_SAMPLES`], which no output has room for.
    fn block_len(&self, base: f64, frames: usize) -> usize {
        let step = f64::from(self.from) / f64::from(TARGET_RATE);
        let end = base + frames as f64 - 1.0;
        let mut position = self.next;
        for count in 0..=MAX_SAMPLES {
            if position >= end {
                return count;
            }
            position += step;
        }
        MAX_SAMPLES + 1
    }

    /// The samples a finished stream still owes, as a float, so a hostile ratio is refused rather
    /// than truncated into a length to allocate.
    fn remaining(&self) -> f64 {
        if self.from == 0 || self.taken == 0 {
            return 0.0;
        }
        let step = f64::from(self.from) / f64::from(TARGET_RATE);
        let distance = self.taken as f64 - self.next;
        if distance <= 0.0 { 0.0 } else { (distance / step).ceil() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mono_buffer_keeps_its_samples_and_a_stereo_one_averages_them() {
        let mono = AudioBuffer::new(vec![0.5, -0.5], TARGET_RATE, 1);
        assert_eq!(mono.frames(), 2);
        assert_eq!(mono.mono(), vec![0.5, -0.5]);
        let stereo = AudioBuffer::new(vec![1.0, -1.0, 0.5, 0.5], TARGET_RATE, 2);
        assert_eq!(stereo.frames(), 2);
        assert_eq!(stereo.mono(), vec![0.0, 0.5]);
        assert_eq!(downmix(&[1.0, 0.0, 0.0], 2), vec![0.5, 0.0], "a trailing partial frame uses the channels it has");
        assert!(downmix(&[1.0], 0).is_empty());
    }

    #[test]
    fn hostile_formats_are_refused_before_conversion() {
        let limits = Limits::default();
        let cases = [
            AudioBuffer::new(vec![], 0, 1),
            AudioBuffer::new(vec![], MAX_SAMPLE_RATE + 1, 1),
            AudioBuffer::new(vec![], TARGET_RATE, 0),
            AudioBuffer::new(vec![], TARGET_RATE, MAX_CHANNELS + 1),
            AudioBuffer::new(vec![0.0; 3], TARGET_RATE, 2),
        ];
        for buffer in cases {
            assert!(buffer.validate(&limits).is_err(), "{buffer:?}");
        }
        let tight = Limits { max_samples: 100, ..Limits::default() };
        assert!(matches!(AudioBuffer::new(vec![0.0; 101], TARGET_RATE, 1).validate(&tight), Err(AudioError::TooManySamples { .. })));
        let tight_bytes = Limits { max_bytes: 400, ..Limits::default() };
        assert!(matches!(AudioBuffer::new(vec![0.0; 101], TARGET_RATE, 1).validate(&tight_bytes), Err(AudioError::TooManyBytes { .. })));
        assert!(AudioBuffer::new(vec![], TARGET_RATE, 1).validate(&limits).is_ok(), "an empty buffer is valid");
        let one_second = AudioBuffer::new(vec![0.0; TARGET_RATE as usize], TARGET_RATE, 1);
        assert!(one_second.validate(&Limits::tiny()).is_ok());
        let two_seconds = AudioBuffer::new(vec![0.0; TARGET_RATE as usize * 2], TARGET_RATE, 1);
        let one_second_span = Limits { max_audio_seconds: 1, ..Limits::default() };
        assert!(matches!(two_seconds.validate(&one_second_span), Err(AudioError::TooLong { .. })));
        let wide = AudioBuffer::new(vec![0.0; MAX_SAMPLE_RATE as usize], MAX_SAMPLE_RATE, 1);
        assert!(wide.validate(&Limits::default()).is_ok(), "one second at the highest accepted rate is valid");
    }

    #[test]
    fn counting_a_blocks_output_stops_past_the_cap() {
        // At 125 Hz each frame after the first gives 128 samples, a step that is exact in binary.
        let resampler = StreamResampler::new(125);
        assert_eq!(resampler.block_len(0.0, 450_001), MAX_SAMPLES, "a block that fills the cap is counted whole");
        assert_eq!(resampler.block_len(0.0, 4_000_001), MAX_SAMPLES + 1, "not the 512,000,000 samples it would give");
    }

    #[test]
    fn resampling_reaches_sixteen_kilohertz_and_never_exceeds_its_cap() {
        let source: Vec<f32> = (0..4_800).map(|i| (i as f32 / 4_800.0) * 2.0 - 1.0).collect();
        let out = resample_linear(&source, 48_000, TARGET_RATE);
        assert_eq!(out.len(), 1_600);
        assert!(out.iter().all(|sample| sample.is_finite() && (-1.0..=1.0).contains(sample)));
        assert_eq!(resample_linear(&source, 48_000, 48_000), source);
        assert!(resample_linear(&source, 0, TARGET_RATE).is_empty());
        assert!(resample_linear(&[], 48_000, TARGET_RATE).is_empty());
        let hostile = vec![0.0; MAX_SAMPLES];
        assert_eq!(resample_linear(&hostile, 1, MAX_SAMPLE_RATE).len(), MAX_SAMPLES, "a hostile ratio is capped");
        assert_eq!(resample_linear(&[f32::NAN, f32::INFINITY, 4.0], 1, 1), vec![0.0, 0.0, 1.0], "non-finite samples become silence");
    }

    #[test]
    fn a_streaming_resampler_does_not_depend_on_block_boundaries() {
        let source: Vec<f32> = (0..4_800).map(|i| (i as f32 / 4_800.0) * 2.0 - 1.0).collect();
        let mut whole = Vec::new();
        let mut resampler = StreamResampler::new(48_000);
        assert!(resampler.push(&source, &mut whole).is_ok());
        assert!(resampler.flush(&mut whole).is_ok());
        assert_eq!(whole.len(), 1_600);

        let mut split = Vec::new();
        let mut resampler = StreamResampler::new(48_000);
        for block in source.chunks(1) {
            assert!(resampler.push(block, &mut split).is_ok());
        }
        assert!(resampler.flush(&mut split).is_ok());
        assert_eq!(split, whole, "one sample per block resamples to the same stream as one block");

        let mut uneven = Vec::new();
        let mut resampler = StreamResampler::new(48_000);
        for block in source.chunks(700) {
            assert!(resampler.push(block, &mut uneven).is_ok());
        }
        assert!(resampler.flush(&mut uneven).is_ok());
        assert_eq!(uneven, whole, "an uneven split resamples to the same stream");
    }

    #[test]
    fn one_frame_blocks_at_forty_eight_kilohertz_still_reach_a_sample() {
        let mut split = Vec::new();
        let mut resampler = StreamResampler::new(48_000);
        for _ in 0..3 {
            assert!(resampler.push(&[0.5], &mut split).is_ok());
        }
        assert!(resampler.flush(&mut split).is_ok());
        assert_eq!(split, vec![0.5], "three one-frame feeds are one sample, as in a single block");
    }

    #[test]
    fn a_sixteen_kilohertz_stream_is_passed_through_unchanged() {
        let mut out = Vec::new();
        let mut resampler = StreamResampler::new(TARGET_RATE);
        assert!(resampler.push(&[0.25, f32::NAN, 4.0], &mut out).is_ok());
        assert!(resampler.flush(&mut out).is_ok());
        assert_eq!(out, vec![0.25, 0.0, 1.0], "same-rate samples are only cleaned");
        assert_eq!(resampler.pending(), 0, "a same-rate stream owes no samples");
        let mut slow = StreamResampler::new(8_000);
        let mut eight = Vec::new();
        assert!(slow.push(&[0.25], &mut eight).is_ok());
        assert_eq!((eight.len(), slow.pending()), (0, 2), "one 8 kHz sample owes two 16 kHz samples");
        assert!(slow.flush(&mut eight).is_ok());
        assert_eq!((eight, slow.pending()), (vec![0.25, 0.25], 0), "flush releases exactly what pending counted");
    }

    #[test]
    fn a_non_finite_channel_does_not_silence_its_neighbours() {
        assert_eq!(downmix(&[f32::NAN, 1.0], 2), vec![0.5], "the valid channel is still heard");
        assert_eq!(downmix(&[f32::NAN, f32::INFINITY], 2), vec![0.0], "both non-finite channels are silence");
        assert_eq!(downmix(&[-4.0, 0.0], 2), vec![-0.5], "each channel is clamped before averaging");
    }

    #[test]
    fn a_non_finite_neighbour_does_not_erase_a_valid_sample() {
        assert_eq!(
            resample_linear(&[1.0, f32::NAN], 8_000, TARGET_RATE),
            vec![1.0, 0.5, 0.0, 0.0],
            "the valid sample survives its NaN neighbour instead of the pair becoming silence"
        );
    }

    #[test]
    fn a_hostile_expansion_is_refused_instead_of_allocated() {
        let mut out = Vec::new();
        let mut resampler = StreamResampler::new(1);
        let block = vec![0.0; 16_000];
        assert!(matches!(resampler.push(&block, &mut out), Err(AudioError::TooManySamples { .. })), "256 million samples are refused");
        assert!(out.is_empty(), "nothing is appended before the refusal");
        assert_eq!(resampler.pending(), 0, "a refused block leaves no pending output behind");
        let mut hostile = StreamResampler { from: 1, next: 0.0, previous: Some(0.0), taken: 4_000 };
        let mut flushed = Vec::new();
        assert!(matches!(hostile.flush(&mut flushed), Err(AudioError::TooManySamples { .. })), "flush is bounded too");
        assert!(flushed.is_empty(), "a refused flush appends nothing");
    }

    #[test]
    fn the_cap_check_counts_what_the_emit_loop_writes() {
        // 44.1 kHz: `step` is not exact in binary, so at this boundary a divided estimate counts
        // 1,600 where the loop writes 1,601 — and an under-count lets the output pass the cap.
        let mut resampler = StreamResampler::new(44_100);
        let mut warmup = Vec::new();
        for block in vec![0.0f32; 16_318].chunks(997) {
            assert!(resampler.push(block, &mut warmup).is_ok());
        }
        let block = vec![0.0f32; 4_410];
        let base = resampler.taken as f64;
        let step = 44_100f64 / f64::from(TARGET_RATE);
        let distance = base + 4_410.0 - 1.0 - resampler.next;
        let divided = ((distance / step).floor() as usize).saturating_add(1);
        let counted = resampler.block_len(base, block.len());
        assert_eq!(counted, divided.saturating_add(1), "the loop writes one more sample than the divided estimate");

        let mut out = vec![0.0f32; MAX_SAMPLES - divided];
        assert!(
            matches!(resampler.push(&block, &mut out), Err(AudioError::TooManySamples { .. })),
            "the block that would pass the cap by one is refused"
        );
        assert_eq!(out.len(), MAX_SAMPLES - divided, "nothing is appended before the refusal");
        drop(out);
        let mut room = vec![0.0f32; MAX_SAMPLES - divided - 1];
        assert!(resampler.push(&block, &mut room).is_ok(), "the same block fits when there is room");
        assert_eq!(room.len(), MAX_SAMPLES);
    }

    #[test]
    fn a_same_rate_offset_shifts_the_first_output() {
        // A 16 kHz run that starts half a sample in: its first output lies between the samples.
        let mut shifted = StreamResampler::at(TARGET_RATE, 0.5);
        let mut out = Vec::new();
        assert!(shifted.push(&[0.0, 1.0], &mut out).is_ok());
        assert_eq!(out, vec![0.5], "the offset is honored at 16 kHz");
        assert_eq!(shifted.pending(), 1, "the last sample is still owed");
        assert!(shifted.flush(&mut out).is_ok());
        assert_eq!(out, vec![0.5, 1.0]);

        // Split across blocks, the offset still interpolates: a partly consumed block must not
        // take the pass-through path.
        let mut split = StreamResampler::at(TARGET_RATE, 0.5);
        let mut split_out = Vec::new();
        assert!(split.push(&[0.0], &mut split_out).is_ok());
        assert!(split_out.is_empty(), "the first output still needs the next sample");
        assert!(split.push(&[1.0], &mut split_out).is_ok());
        assert!(split.flush(&mut split_out).is_ok());
        assert_eq!(split_out, vec![0.5, 1.0], "a split push matches the single-block push");

        // Without an offset the same input passes through and owes nothing.
        let mut plain = StreamResampler::new(TARGET_RATE);
        let mut passthrough = Vec::new();
        assert!(plain.push(&[0.0, 1.0], &mut passthrough).is_ok());
        assert_eq!(passthrough, vec![0.0, 1.0]);
        assert_eq!(plain.pending(), 0);
    }

    #[test]
    fn a_stereo_buffer_reaches_mono_sixteen_kilohertz() {
        let stereo = AudioBuffer::new(vec![0.0; 48_000 * 2], 48_000, 2);
        let mono = stereo.mono_16k();
        assert!((mono.len() as i64 - TARGET_RATE as i64).abs() <= 1, "one second at 16 kHz: {}", mono.len());
        assert!(mono.iter().all(|sample| sample.is_finite()));
        assert_eq!(stereo.duration_seconds(), 1.0);
    }
}
