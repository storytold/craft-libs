//! Whole-file transcription with word timings, from FilmCraft's `crates/speech`.
//!
//! - [`Transcriber`]: the trait every speech recogniser implements. It takes mono 16 kHz samples
//!   and returns a [`Transcript`] whose words carry media-time bounds (`Tick`s; one 16 kHz sample
//!   is exactly 15 876 000 ticks).
//! - [`models`]: the catalogue of downloadable Whisper models (source URL pinned to a revision,
//!   SHA-256, size, licence) and where they live in a models folder. Weights are **never**
//!   bundled or committed.
//! - `whisper` (feature `candle`): Whisper inference in pure Rust on candle, with timestamp
//!   decoding, language detection and word-level timestamps from cross-attention alignment (DTW).
//! - [`diarize`]: speaker labelling by clustering per-chunk MFCC statistics (classical, no model).
//! - [`mel`]: the log-mel front end shared by Whisper and diarization.
//! - [`vad`]: energy-based tightening of word bounds (keeps pauses out of words).
//! - [`transcript`]: the app-neutral [`Transcript`], [`Word`] and [`Speaker`] it returns.

// Kept from FilmCraft, where this code had to pass its never-crash lints: the workspace lints do
// not deny these, and transcription runs on untrusted audio and model files.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

pub mod diarize;
pub mod diarize_neural;
pub mod forced_align;
pub mod mel;
pub mod models;
pub mod transcript;
pub mod vad;
pub mod vad_neural;
#[cfg(feature = "candle")]
pub mod whisper;

use craft_time::{TICKS_PER_SECOND, Tick};
pub use transcript::{Speaker, Transcript, Word, normalize_word};

/// The sample rate every transcriber takes.
pub const SAMPLE_RATE: u32 = 16_000;

/// Ticks per 16 kHz sample (exact).
pub const TICKS_PER_SAMPLE: i64 = TICKS_PER_SECOND / SAMPLE_RATE as i64;

/// Media time of a 16 kHz sample index, saturating at the ends of the tick range.
pub fn sample_tick(n: i64) -> Tick {
    Tick(n.saturating_mul(TICKS_PER_SAMPLE))
}

/// Media time of `s` seconds (rounded to the nearest 16 kHz sample).
pub fn seconds_tick(s: f64) -> Tick {
    sample_tick((s * SAMPLE_RATE as f64).round() as i64)
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SpeechError {
    #[error("stopped")]
    Cancelled,
    #[error("the speech model `{0}` is not downloaded")]
    NotInstalled(String),
    #[error("unknown speech model `{0}`")]
    UnknownModel(String),
    #[error("speech-to-text is not available in this build ({0})")]
    Unavailable(String),
    #[error("model: {0}")]
    Model(String),
    #[error("download: {0}")]
    Download(String),
    #[error("{0}")]
    Io(String),
}

impl From<std::io::Error> for SpeechError {
    fn from(e: std::io::Error) -> Self {
        SpeechError::Io(e.to_string())
    }
}

/// Transcription options.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// ISO 639-1 language code; `None` = detect from the first 30 s.
    pub language: Option<String>,
    /// Label speakers ([`diarize`]); otherwise words carry no speaker (`None`). Applies to the
    /// Whisper transcriber; [`FixedTranscriber`] ignores `Options` and keeps the speakers it was given.
    pub diarize: bool,
    /// Upper bound for the number of speakers found.
    pub max_speakers: usize,
    /// Optional custom vocabulary / initial prompt (names, jargon, domain terms) conditioned via
    /// Whisper's `<|startofprev|>` prompt mechanism.
    pub initial_prompt: Option<String>,
    /// Keep spoken filler words (`um`, `uh`, `ah`, `er`, `like`, `you know`) instead of letting
    /// Whisper clean up disfluencies, so filler detection & removal can find them accurately.
    pub preserve_fillers: bool,
    /// Preferred compute device (automatic CPU fallback when GPU is unavailable).
    pub device: crate::ComputeDevice,
    /// Use neural Silero VAD pre-segmentation when the model is installed in `models_dir`.
    pub use_neural_vad: bool,
    /// Use neural forced word alignment when installed in `models_dir`.
    pub use_forced_aligner: bool,
    /// Use neural ECAPA-TDNN speaker embeddings when installed in `models_dir` (falls back to
    /// classical MFCC diarization automatically when absent).
    pub use_neural_diarizer: bool,
    /// Optional directory containing downloaded auxiliary speech models (VAD, aligner, diarizer).
    pub models_dir: Option<std::path::PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            language: None,
            diarize: true,
            max_speakers: 6,
            initial_prompt: None,
            preserve_fillers: true,
            device: crate::ComputeDevice::Auto,
            use_neural_vad: true,
            use_forced_aligner: true,
            use_neural_diarizer: true,
            models_dir: None,
        }
    }
}

/// Progress callback: `(fraction 0..1, status)`; return `false` to cancel.
pub type ProgressFn<'a> = &'a mut dyn FnMut(f32, &str) -> bool;

/// A speech recogniser.
pub trait Transcriber: Send + Sync {
    /// Stable id of the model (`"whisper-base"`), stored in the transcript's `source`.
    fn id(&self) -> String;
    /// Transcribe mono 16 kHz `audio`. Word times are relative to the first sample.
    fn transcribe(&self, audio: &[f32], opts: &Options, progress: ProgressFn) -> Result<Transcript, SpeechError>;
}

/// A transcriber that returns a fixed transcript (tests, demos and agents that bring their own
/// transcript); words beyond the audio's length are dropped.
pub struct FixedTranscriber {
    pub transcript: Transcript,
    pub id: String,
}

impl Transcriber for FixedTranscriber {
    fn id(&self) -> String {
        self.id.clone()
    }
    fn transcribe(&self, audio: &[f32], _: &Options, progress: ProgressFn) -> Result<Transcript, SpeechError> {
        if !progress(0.5, "Transcribing") {
            return Err(SpeechError::Cancelled);
        }
        let end = sample_tick(audio.len() as i64);
        let mut t = self.transcript.clone();
        t.words.retain(|w| w.start < end);
        t.source = self.id.clone();
        progress(1.0, "Done");
        Ok(t)
    }
}

/// Load the transcriber for catalogue model `id` from `models_dir` using automatic GPU/CPU
/// selection (feature `candle`).
pub fn load(models_dir: &std::path::Path, id: &str) -> Result<std::sync::Arc<dyn Transcriber>, SpeechError> {
    load_on_device(models_dir, id, crate::ComputeDevice::Auto)
}

/// Load the transcriber for catalogue model `id` from `models_dir` on `device` (feature `candle`),
/// falling back cleanly to CPU when the requested GPU is unavailable.
pub fn load_on_device(models_dir: &std::path::Path, id: &str, device: crate::ComputeDevice) -> Result<std::sync::Arc<dyn Transcriber>, SpeechError> {
    let m = models::find(id).ok_or_else(|| SpeechError::UnknownModel(id.into()))?;
    // `Whisper::load_on_device` checks each file as it reads it, so the files are read once.
    #[cfg(feature = "candle")]
    {
        Ok(std::sync::Arc::new(whisper::Whisper::load_on_device(&models::model_dir(models_dir, m), m.id, device)?))
    }
    #[cfg(not(feature = "candle"))]
    {
        let _ = device;
        if !models::installed(models_dir, m) {
            return Err(SpeechError::NotInstalled(id.into()));
        }
        Err(SpeechError::Unavailable("built without the `candle` feature".into()))
    }
}

/// Whether this build can run speech models.
pub const fn available() -> bool {
    cfg!(feature = "candle")
}

/// Mix a multi-channel buffer down to mono.
pub fn downmix(channels: &[Vec<f32>]) -> Vec<f32> {
    let n = channels.iter().map(Vec::len).min().unwrap_or(0);
    if channels.len() == 1 {
        return channels[0][..n].to_vec();
    }
    let k = 1.0 / channels.len().max(1) as f32;
    (0..n).map(|i| channels.iter().map(|c| c[i]).sum::<f32>() * k).collect()
}

/// Integer totals for a word-error-rate comparison.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordErrorCounts {
    /// Minimum number of substitutions, deletions and insertions.
    pub edits: usize,
    /// Number of words in the normalized reference.
    pub reference_words: usize,
}

impl WordErrorCounts {
    /// Edits per reference word, or 0% when both inputs have no words and 100% when
    /// only the reference has no words.
    pub fn rate(self) -> f64 {
        if self.reference_words > 0 {
            self.edits as f64 / self.reference_words as f64
        } else if self.edits == 0 {
            0.0
        } else {
            1.0
        }
    }
}

/// Count word edits and normalized reference words using the same tokenization for both inputs:
/// compare case-insensitively, remove punctuation, and split hyphenated words.
pub fn word_error_counts(reference: &str, hypothesis: &str) -> WordErrorCounts {
    let norm = |s: &str| -> Vec<String> { s.split(|c: char| c.is_whitespace() || c == '-').map(normalize_word).filter(|w| !w.is_empty()).collect() };
    let (r, h) = (norm(reference), norm(hypothesis));
    if r.is_empty() {
        return WordErrorCounts { edits: h.len(), reference_words: 0 };
    }
    let mut prev: Vec<usize> = (0..=h.len()).collect();
    for i in 1..=r.len() {
        let mut cur = vec![i; h.len() + 1];
        for j in 1..=h.len() {
            let sub = prev[j - 1] + usize::from(r[i - 1] != h[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        prev = cur;
    }
    WordErrorCounts { edits: prev[h.len()], reference_words: r.len() }
}

/// Word error rate between a reference and a hypothesis. See [`word_error_counts`] for tokenization.
pub fn word_error_rate(reference: &str, hypothesis: &str) -> f64 {
    word_error_counts(reference, hypothesis).rate()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_ticks_are_exact() {
        assert_eq!(TICKS_PER_SAMPLE * SAMPLE_RATE as i64, TICKS_PER_SECOND);
        assert_eq!(seconds_tick(1.5), Tick(TICKS_PER_SECOND * 3 / 2));
        // Hostile durations saturate instead of overflowing.
        assert!(seconds_tick(f64::MAX) > seconds_tick(1.0e6));
        assert!(seconds_tick(f64::MIN) < seconds_tick(-1.0e6));
    }

    #[test]
    fn wer_counts_edits() {
        assert_eq!(word_error_rate("the cat sat", "The cat, sat."), 0.0);
        assert!((word_error_rate("the cat sat on the mat", "the cat sat on mat") - 1.0 / 6.0).abs() < 1e-9);
        assert!((word_error_rate("a b", "a x b y") - 1.0).abs() < 1e-9);
    }

    #[test]
    fn wer_counts_follow_normalization_for_corpus_totals() {
        let hyphen = word_error_counts("Well-known,", "well");
        let punct = word_error_counts("The ... end.", "the, end.");
        assert_eq!(hyphen, WordErrorCounts { edits: 1, reference_words: 2 });
        assert_eq!(punct, WordErrorCounts { edits: 0, reference_words: 2 });
        let total = WordErrorCounts { edits: hyphen.edits + punct.edits, reference_words: hyphen.reference_words + punct.reference_words };
        assert_eq!(total.rate(), 0.25);
    }

    #[test]
    fn wer_preserves_empty_reference_rate_but_counts_all_insertions() {
        let counts = word_error_counts("... !", "One, two.");
        assert_eq!(counts, WordErrorCounts { edits: 2, reference_words: 0 });
        assert_eq!(word_error_rate("... !", "One, two."), 1.0);
        assert_eq!(word_error_rate("... !", "..."), 0.0);
    }

    #[test]
    fn fixed_transcriber_trims_and_cancels() {
        let mut t = Transcript::default();
        t.words.push(Word::new("hi", seconds_tick(0.1), seconds_tick(0.3)));
        t.words.push(Word::new("late", seconds_tick(5.0), seconds_tick(5.5)));
        let f = FixedTranscriber { transcript: t, id: "fixed".into() };
        let out = f.transcribe(&vec![0.0; 16_000], &Options::default(), &mut |_, _| true).unwrap();
        assert_eq!(out.words.len(), 1);
        assert_eq!(out.source, "fixed");
        assert_eq!(f.transcribe(&[], &Options::default(), &mut |_, _| false), Err(SpeechError::Cancelled));
    }

    #[test]
    fn downmix_averages() {
        assert_eq!(downmix(&[vec![1.0, 0.0], vec![0.0, 0.0, 9.0]]), vec![0.5, 0.0]);
    }
}
