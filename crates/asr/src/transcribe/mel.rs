//! Log-mel spectrogram front end (Whisper's), computed from the published recipe:
//! 16 kHz audio, 400-sample periodic Hann window, hop 160 (100 frames/s), reflect padding of
//! 200 samples at both ends (centred frames), power spectrum, Slaney-style mel filterbank with
//! Slaney area normalisation (0–8 kHz), `log10(max(x, 1e-10))`, floor at `max − 8`, then
//! `(x + 4) / 4`. The last STFT frame is dropped, so `n` samples give `n / 160` frames.
//!
//! The filterbank is computed here, not loaded from a file.

use std::sync::OnceLock;

/// FFT size (25 ms).
pub const N_FFT: usize = 400;
/// Hop length (10 ms).
pub const HOP: usize = 160;
/// Frequency bins of the one-sided spectrum.
pub const N_BINS: usize = N_FFT / 2 + 1;

fn hz_to_mel(f: f64) -> f64 {
    // Slaney: linear below 1 kHz, logarithmic above
    let f_sp = 200.0 / 3.0;
    let min_log_hz = 1000.0;
    let min_log_mel = min_log_hz / f_sp;
    let logstep = (6.4f64).ln() / 27.0;
    if f >= min_log_hz { min_log_mel + (f / min_log_hz).ln() / logstep } else { f / f_sp }
}

fn mel_to_hz(m: f64) -> f64 {
    let f_sp = 200.0 / 3.0;
    let min_log_hz = 1000.0;
    let min_log_mel = min_log_hz / f_sp;
    let logstep = (6.4f64).ln() / 27.0;
    if m >= min_log_mel { min_log_hz * (logstep * (m - min_log_mel)).exp() } else { f_sp * m }
}

/// Mel filterbank, `n_mels × N_BINS` row-major, for 16 kHz audio and a 400-point FFT.
pub fn mel_filters(n_mels: usize) -> Vec<f32> {
    let sr = 16_000.0;
    let fftfreqs: Vec<f64> = (0..N_BINS).map(|i| i as f64 * sr / N_FFT as f64).collect();
    let (lo, hi) = (hz_to_mel(0.0), hz_to_mel(sr / 2.0));
    let mel_f: Vec<f64> = (0..n_mels + 2).map(|i| mel_to_hz(lo + (hi - lo) * i as f64 / (n_mels + 1) as f64)).collect();
    let mut w = vec![0f32; n_mels * N_BINS];
    for m in 0..n_mels {
        let enorm = 2.0 / (mel_f[m + 2] - mel_f[m]);
        for (k, &f) in fftfreqs.iter().enumerate() {
            let lower = (f - mel_f[m]) / (mel_f[m + 1] - mel_f[m]);
            let upper = (mel_f[m + 2] - f) / (mel_f[m + 2] - mel_f[m + 1]);
            w[m * N_BINS + k] = (lower.min(upper).max(0.0) * enorm) as f32;
        }
    }
    w
}

/// Allocate a zeroed feature buffer without aborting the host on memory exhaustion.
pub(crate) fn zeroed(n: usize, what: &str) -> Result<Vec<f32>, String> {
    let mut values = Vec::new();
    values.try_reserve_exact(n).map_err(|error| format!("not enough memory for the {what} ({} MB): {error}", n.saturating_mul(4) / 1_000_000))?;
    values.resize(n, 0.0);
    Ok(values)
}

fn cells(rows: usize, cols: usize, what: &str) -> Result<usize, String> {
    rows.checked_mul(cols).ok_or_else(|| format!("the {what} is too large ({rows} x {cols})"))
}

/// Power spectrum frames (`frames × N_BINS`) of `audio`, Whisper framing (see module docs).
pub fn power_spectrum(audio: &[f32]) -> Result<(usize, Vec<f32>), String> {
    let pad = N_FFT / 2;
    let n = audio.len();
    // reflect padding (numpy "reflect": the edge sample is not repeated)
    let at = |i: isize| -> f32 {
        if n == 0 {
            return 0.0;
        }
        if n == 1 {
            return audio[0];
        }
        let p = 2 * (n as isize - 1);
        let mut j = i.rem_euclid(p);
        if j >= n as isize {
            j = p - j;
        }
        audio[j as usize]
    };
    let frames = n / HOP; // the last centred frame (n / HOP + 1) is dropped
    let window = hann_window();
    let (cos, sin) = twiddles();
    let mut out = zeroed(cells(frames, N_BINS, "power spectrum")?, "power spectrum")?;
    let work = |f: usize, row: &mut [f32]| {
        let mut x = [0f32; N_FFT];
        let base = (f * HOP) as isize - pad as isize;
        for (i, v) in x.iter_mut().enumerate() {
            *v = at(base + i as isize) * window[i];
        }
        for (k, r) in row.iter_mut().enumerate() {
            let (mut re, mut im) = (0f32, 0f32);
            let (c, s) = (&cos[k * N_FFT..(k + 1) * N_FFT], &sin[k * N_FFT..(k + 1) * N_FFT]);
            for i in 0..N_FFT {
                re += x[i] * c[i];
                im += x[i] * s[i];
            }
            *r = re * re + im * im;
        }
    };
    {
        use rayon::prelude::*;
        out.par_chunks_mut(N_BINS).enumerate().for_each(|(f, row)| work(f, row));
    }
    Ok((frames, out))
}

fn hann_window() -> &'static [f32] {
    static WINDOW: OnceLock<Vec<f32>> = OnceLock::new();
    WINDOW.get_or_init(|| (0..N_FFT).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / N_FFT as f64).cos()) as f32).collect())
}

fn twiddles() -> &'static (Vec<f32>, Vec<f32>) {
    static TWIDDLES: OnceLock<(Vec<f32>, Vec<f32>)> = OnceLock::new();
    TWIDDLES.get_or_init(|| {
        let mut c = vec![0f32; N_BINS * N_FFT];
        let mut s = vec![0f32; N_BINS * N_FFT];
        for k in 0..N_BINS {
            for i in 0..N_FFT {
                // index the angle table by (k·i mod N) so the f64 argument stays small and exact
                let a = 2.0 * std::f64::consts::PI * ((k * i) % N_FFT) as f64 / N_FFT as f64;
                c[k * N_FFT + i] = a.cos() as f32;
                s[k * N_FFT + i] = -a.sin() as f32;
            }
        }
        (c, s)
    })
}

fn mel_filters_cached(n_mels: usize) -> std::borrow::Cow<'static, [f32]> {
    match n_mels {
        40 => {
            static F40: OnceLock<Vec<f32>> = OnceLock::new();
            std::borrow::Cow::Borrowed(F40.get_or_init(|| mel_filters(40)))
        }
        80 => {
            static F80: OnceLock<Vec<f32>> = OnceLock::new();
            std::borrow::Cow::Borrowed(F80.get_or_init(|| mel_filters(80)))
        }
        128 => {
            static F128: OnceLock<Vec<f32>> = OnceLock::new();
            std::borrow::Cow::Borrowed(F128.get_or_init(|| mel_filters(128)))
        }
        _ => std::borrow::Cow::Owned(mel_filters(n_mels)),
    }
}

/// Mel energies `n_mels × frames` (row-major by mel band, like Whisper's input) before the log.
pub fn mel_energies(audio: &[f32], n_mels: usize) -> Result<(usize, Vec<f32>), String> {
    let (frames, pow) = power_spectrum(audio)?;
    let filters = mel_filters_cached(n_mels);
    let mut out = zeroed(cells(n_mels, frames, "mel spectrogram")?, "mel spectrogram")?;
    for f in 0..frames {
        let p = &pow[f * N_BINS..(f + 1) * N_BINS];
        for m in 0..n_mels {
            let w = &filters[m * N_BINS..(m + 1) * N_BINS];
            out[m * frames + f] = w.iter().zip(p).map(|(a, b)| a * b).sum();
        }
    }
    Ok((frames, out))
}

/// Whisper's normalised log-mel spectrogram, `n_mels × frames` row-major.
pub fn log_mel(audio: &[f32], n_mels: usize) -> Result<(usize, Vec<f32>), String> {
    let (frames, mut m) = mel_energies(audio, n_mels)?;
    for v in &mut m {
        *v = v.max(1e-10).log10();
    }
    let max = m.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    for v in &mut m {
        *v = (v.max(max - 8.0) + 4.0) / 4.0;
    }
    Ok((frames, m))
}

/// SpeechBrain-style log-mel filterbank energies in decibels (`10 * log10(max(x, 1e-10))`,
/// floored at `max_db - 80.0`, i.e. `top_db = 80`), `n_mels × frames` row-major.
///
/// Used by ECAPA-TDNN speaker embedding extraction (`diarize_neural`), keeping Whisper's
/// `log_mel` scaling separate.
pub fn fbank_db(audio: &[f32], n_mels: usize) -> Result<(usize, Vec<f32>), String> {
    let (frames, mut m) = mel_energies(audio, n_mels)?;
    for v in &mut m {
        *v = 10.0 * v.max(1e-10).log10();
    }
    let max = m.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if max.is_finite() {
        let floor = max - 80.0;
        for v in &mut m {
            *v = v.max(floor);
        }
    }
    Ok((frames, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filterbank_shape_and_coverage() {
        let w = mel_filters(80);
        assert_eq!(w.len(), 80 * N_BINS);
        // every band has weight, nothing is negative
        for m in 0..80 {
            let row = &w[m * N_BINS..(m + 1) * N_BINS];
            assert!(row.iter().all(|v| *v >= 0.0));
            assert!(row.iter().sum::<f32>() > 0.0, "band {m}");
        }
        // Slaney scale is linear below 1 kHz
        assert!((hz_to_mel(500.0) - 7.5).abs() < 1e-9);
        assert!((mel_to_hz(hz_to_mel(3000.0)) - 3000.0).abs() < 1e-6);
    }

    #[test]
    fn a_tone_lands_in_its_band() {
        let audio: Vec<f32> = (0..16_000).map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 16_000.0).sin()).collect();
        let (frames, m) = log_mel(&audio, 80).unwrap();
        assert_eq!(frames, 100);
        let f = 50;
        let col: Vec<f32> = (0..80).map(|b| m[b * frames + f]).collect();
        let peak = col.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
        let w = mel_filters(80);
        let k = 1000 * N_FFT / 16_000; // bin 25
        let best = (0..80).max_by(|a, b| w[a * N_BINS + k].total_cmp(&w[b * N_BINS + k])).unwrap();
        assert_eq!(peak, best);
    }

    #[test]
    fn impossible_feature_buffer_returns_an_error() {
        let error = zeroed(usize::MAX / 2, "power spectrum").unwrap_err();
        assert!(error.contains("not enough memory for the power spectrum"), "{error}");
        assert!(cells(usize::MAX, N_BINS, "power spectrum").is_err());
    }

    #[test]
    fn fbank_db_uses_10_log10_scale_and_80db_floor() {
        let audio: Vec<f32> = (0..16_000).map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 16_000.0).sin()).collect();
        let (frames, db) = fbank_db(&audio, 80).unwrap();
        assert_eq!(frames, 100);
        let max_db = db.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let min_db = db.iter().copied().fold(f32::INFINITY, f32::min);
        assert!((max_db - min_db - 80.0).abs() < 1e-3, "expected 80 dB dynamic range floor, got max={max_db} min={min_db}");
    }
}
