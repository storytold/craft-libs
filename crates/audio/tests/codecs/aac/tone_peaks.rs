//! Short high tones (a beep, a click track) come out as loud as they went in.

use craft_audio::aac::{Decoder, Encoder, EncoderConfig};

/// The highest sample decoded from a 20 ms tone of `hz` at full scale 0.707, coded as a movie's
/// stereo track is (160 kbit/s a channel).
fn decoded_peak(rate: u32, hz: f64, offset: usize, tns: bool) -> f32 {
    let burst = rate as usize / 50;
    let tone: Vec<f32> = (0..rate as usize / 2)
        .map(|i| {
            let at = i.wrapping_sub(rate as usize / 5 + offset);
            if at < burst { (0.707 * (std::f64::consts::TAU * hz * at as f64 / f64::from(rate)).sin()) as f32 } else { 0.0 }
        })
        .collect();
    let mut encoder = Encoder::new(EncoderConfig::cbr(rate, 2, 320_000).with_tns(tns)).expect("encoder");
    let mut units = encoder.encode(&[&tone, &tone]);
    units.extend(encoder.flush());
    let mut decoder = Decoder::new(&encoder.audio_specific_config()).expect("decoder");
    units.iter().flat_map(|unit| decoder.decode(unit).expect("decode")).flatten().fold(0.0, |peak, v| peak.max(v.abs()))
}

#[test]
fn a_short_high_tone_keeps_its_level() {
    let mut off = Vec::new();
    for rate in [44_100, 48_000, 96_000] {
        for hz in [2_000.0, 3_000.0, 5_000.0] {
            // wherever the tone starts in the encoder's frames
            for offset in (0..1024).step_by(64) {
                let peak = decoded_peak(rate, hz, offset, true);
                // within 1 dB of the source
                let db = 20.0 * (peak / 0.707).log10();
                if db.abs() > 1.0 {
                    let plain = decoded_peak(rate, hz, offset, false);
                    off.push(format!("{hz} Hz at {rate}+{offset}: peak {peak:.3} ({db:+.1} dB), without noise shaping {plain:.3}"));
                }
            }
        }
    }
    assert!(off.is_empty(), "{off:#?}");
}

/// Uniform noise of at most `level`, the same each time for the same `seed`.
fn noise(len: usize, level: f32, seed: u32) -> Vec<f32> {
    let mut x = seed;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((x >> 8) as f32 / (1u32 << 23) as f32 - 1.0) * level
        })
        .collect()
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |peak, v| peak.max(v.abs()))
}

/// How many dB each channel comes out louder (or, below zero, quieter) than its source, at
/// 160 kbit/s a channel.
fn level_changes(rate: u32, source: &[Vec<f32>]) -> Vec<f32> {
    let channels = source.len();
    let mut encoder = Encoder::new(EncoderConfig::cbr(rate, channels, 160_000 * channels as u32)).expect("encoder");
    let mut units = encoder.encode(&source.iter().map(Vec::as_slice).collect::<Vec<_>>());
    units.extend(encoder.flush());
    let mut decoder = Decoder::new(&encoder.audio_specific_config()).expect("decoder");
    let mut out = vec![0f32; channels];
    for unit in units {
        for (loudest, channel) in out.iter_mut().zip(decoder.decode(&unit).expect("decode")) {
            *loudest = loudest.max(peak(&channel));
        }
    }
    out.iter().zip(source).map(|(out, source)| 20.0 * (out / peak(source)).log10()).collect()
}

/// A tone of `hz` for `length` samples from `from`, in half a second of silence, with `fade`
/// samples in and out.
fn tone(rate: u32, hz: f64, from: usize, length: usize, fade: usize) -> Vec<f32> {
    (0..rate as usize / 2)
        .map(|i| match i.checked_sub(from).filter(|at| *at < length) {
            Some(at) => {
                let gain = if fade == 0 { 1.0 } else { (at.min(length - at) as f64 / fade as f64).min(1.0) };
                (0.5 * gain * (std::f64::consts::TAU * hz * at as f64 / f64::from(rate)).sin()) as f32
            }
            None => 0.0,
        })
        .collect()
}

/// The same holds for a mono track, over noise that differs between left and right, and for
/// two different tones, short and long. The limit is 2 dB, not 1: up to 1.6 dB stays with the
/// noise shaping off altogether, from the quantiser.
#[test]
fn a_short_tone_keeps_its_level_in_mono_and_when_left_and_right_differ() {
    let mut off = Vec::new();
    for rate in [44_100, 48_000] {
        for (ms, fade_ms) in [(20, 5), (50, 0), (100, 0), (300, 0)] {
            let (length, fade) = (rate as usize * ms / 1000, rate as usize * fade_ms / 1000);
            for hz in [2_000.0, 3_000.0, 5_000.0] {
                for offset in (0..1024).step_by(128) {
                    let from = rate as usize / 10 + offset;
                    let left = tone(rate, hz, from, length, fade);
                    let right = tone(rate, hz * 1.37, from, length, fade);
                    let under = |seed| left.iter().zip(noise(left.len(), 0.05, seed)).map(|(tone, noise)| tone + noise).collect::<Vec<_>>();
                    for (what, source) in
                        [("mono", vec![left.clone()]), ("over noise", vec![under(1), under(2)]), ("two tones", vec![left.clone(), right])]
                    {
                        // every channel, too loud or too quiet
                        for (channel, db) in level_changes(rate, &source).into_iter().enumerate() {
                            if db.abs() > 2.0 {
                                off.push(format!("{what}, channel {channel}, {ms} ms, {hz} Hz at {rate}+{offset}: {db:+.1} dB"));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(off.is_empty(), "{} off their level, among them: {:#?}", off.len(), &off[..off.len().min(40)]);
}

/// A steady low note has quiet moments between its peaks, but it neither starts nor stops: its
/// noise stays 25 dB below it.
#[test]
fn a_steady_low_note_keeps_its_quality() {
    let rate = 48_000;
    for hz in [46.2_f64, 55.0, 65.4] {
        let at =
            |i: usize| (1..200).map(|h| (std::f64::consts::TAU * hz * f64::from(h) * i as f64 / f64::from(rate)).sin() / f64::from(h)).sum::<f64>();
        let source: Vec<f32> = (0..rate as usize).map(|i| (0.35 * at(i)) as f32).collect();
        let mut encoder = Encoder::new(EncoderConfig::cbr(rate, 2, 128_000)).expect("encoder");
        let mut units = encoder.encode(&[&source, &source]);
        units.extend(encoder.flush());
        let mut decoder = Decoder::new(&encoder.audio_specific_config()).expect("decoder");
        let out: Vec<f32> = units.iter().flat_map(|unit| decoder.decode(unit).expect("decode").swap_remove(0)).collect();
        // the decoder's output is 1024 samples late
        let (mut sound, mut noise) = (0.0, 0.0);
        for i in 10_000..40_000 {
            sound += source[i] * source[i];
            noise += (out[i + 1024] - source[i]).powi(2);
        }
        let db = 10.0 * (sound / noise).log10();
        assert!(db > 25.0, "{hz} Hz: the noise is only {db:.1} dB below the note");
    }
}
