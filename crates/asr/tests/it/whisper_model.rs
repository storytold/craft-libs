//! Whisper and Parakeet end-to-end on real speech, when the weights are on this machine.
//!
//! Never downloads. Looks for the model in `$CRAFT_ASR_MODELS_DIR/<id>/`, then
//! `<repo>/target/models/<id>/` (put a model there by hand, or point `CRAFT_ASR_MODELS_DIR` at
//! the models folder of an app that downloaded one). Speech samples are
//! `<repo>/target/fixtures/speech/<folder>/<name>.f32`, one folder deep (mono 16 kHz
//! little-endian f32), with the
//! reference text in `<name>.txt`. Without either the test skips with a `SKIPPED:` line, or fails
//! when `CRAFT_ASR_SPEECH_REQUIRED=1` (set it on a runner that provides the samples and Whisper
//! tiny); the Parakeet test has its own `CRAFT_ASR_PARAKEET_REQUIRED=1`.
#![cfg(feature = "candle")]

use std::path::{Path, PathBuf};

use craft_asr::transcribe::{Options, Transcriber, WordErrorCounts, models, word_error_counts};
use craft_testkit::skip::skip;

/// Set to `1` where the weights and speech samples are provided, so their absence fails the test.
const REQUIRED_VAR: &str = "CRAFT_ASR_SPEECH_REQUIRED";
/// The same for the 2.5 GB Parakeet weights, so a runner with only Whisper still passes.
const PARAKEET_REQUIRED_VAR: &str = "CRAFT_ASR_PARAKEET_REQUIRED";

fn model_dir(id: &str) -> Option<PathBuf> {
    let m = models::find(id)?;
    let mut roots: Vec<PathBuf> = std::env::var_os("CRAFT_ASR_MODELS_DIR").map(PathBuf::from).into_iter().collect();
    roots.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/models"));
    // worktrees: the main checkout's target
    if let Ok(main) = std::fs::canonicalize(env!("CARGO_MANIFEST_DIR"))
        && let Some(p) = main.ancestors().find(|p| p.join(".git").is_dir())
    {
        roots.push(p.join("target/models"));
    }
    roots.into_iter().find(|r| models::installed(r, m)).map(|r| models::model_dir(&r, m))
}

fn samples() -> Vec<(PathBuf, String)> {
    let mut roots = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/fixtures/speech")];
    if let Ok(main) = std::fs::canonicalize(env!("CARGO_MANIFEST_DIR"))
        && let Some(p) = main.ancestors().find(|p| p.join(".git").is_dir())
    {
        roots.push(p.join("target/fixtures/speech"));
    }
    let mut out = Vec::new();
    for r in roots {
        let Ok(dirs) = std::fs::read_dir(&r) else { continue };
        for d in dirs.flatten() {
            let Ok(files) = std::fs::read_dir(d.path()) else { continue };
            for f in files.flatten() {
                let p = f.path();
                if p.extension().is_some_and(|e| e == "f32")
                    && let Ok(txt) = std::fs::read_to_string(p.with_extension("txt"))
                {
                    out.push((p, txt.trim().to_string()));
                }
            }
        }
        if !out.is_empty() {
            break;
        }
    }
    out.sort();
    out
}

fn read_f32(p: &Path) -> Vec<f32> {
    std::fs::read(p).unwrap().as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

#[test]
fn tiny_model_transcribes_public_domain_speech() {
    let Some(dir) = model_dir("whisper-tiny") else {
        skip("whisper-tiny weights not found (see the test's module docs)", REQUIRED_VAR);
        return;
    };
    let samples = samples();
    if samples.is_empty() {
        skip("no speech samples in target/fixtures/speech", REQUIRED_VAR);
        return;
    }
    let w = craft_asr::transcribe::whisper::Whisper::load(&dir, "whisper-tiny").unwrap();
    let opts = Options { language: Some("en".into()), diarize: false, ..Default::default() };
    let mut total = WordErrorCounts::default();
    for (p, reference) in samples.iter().take(8) {
        let audio = read_f32(p);
        let t = w.transcribe(&audio, &opts, &mut |_, _| true).unwrap();
        let hyp = t.text();
        let counts = word_error_counts(reference, &hyp);
        total.edits += counts.edits;
        total.reference_words += counts.reference_words;
        // word times: in order, inside the audio
        let end = craft_asr::transcribe::sample_tick(audio.len() as i64);
        t.check().unwrap();
        assert!(t.words.iter().all(|x| x.end <= end), "{}", p.display());
    }
    let words = total.reference_words;
    assert!(words > 0, "the speech samples' reference texts have no words, so the WER would read 0%");
    let wer = total.rate();
    eprintln!("whisper-tiny WER {:.1}% over {words} words", wer * 100.0);
    assert!(wer < 0.25, "WER {wer}");
}

/// One engine: the streaming recognizer's [`craft_asr::WhisperEngine`] and whole-file
/// transcription load the same directory and the same network, and hear the same words in a
/// clip that fits one 30-second window. The streaming decode is text-only and the whole-file one
/// places timestamps, so a clip may differ by a word or a split compound ("Soundcheck" against
/// "Sound check" is two edits); across the samples they agree.
#[test]
fn streaming_and_whole_file_transcription_agree() {
    let Some(dir) = model_dir("whisper-tiny") else {
        skip("whisper-tiny weights not found (see the test's module docs)", REQUIRED_VAR);
        return;
    };
    let samples: Vec<_> = samples().into_iter().filter(|(p, _)| read_f32(p).len() <= 30 * craft_asr::TARGET_RATE as usize).collect();
    if samples.is_empty() {
        skip("no speech samples of 30 seconds or less in target/fixtures/speech", REQUIRED_VAR);
        return;
    }
    let mut streaming = craft_asr::WhisperEngine::load(&dir).unwrap();
    let whole_file = craft_asr::transcribe::whisper::Whisper::load(&dir, "whisper-tiny").unwrap();
    let opts = Options { language: Some("en".into()), diarize: false, ..Default::default() };
    let (mut apart, mut words, mut edits) = (WordErrorCounts::default(), 0, 0);
    for (p, reference) in &samples {
        let audio = read_f32(p);
        let live = streaming.transcribe(&audio, Some("en")).unwrap();
        let file = whole_file.transcribe(&audio, &opts, &mut |_, _| true).unwrap().text();
        eprintln!("{}\n  streaming:  {live}\n  whole file: {file}", p.display());
        let between = word_error_counts(&file, &live);
        assert!(between.edits <= 2, "{}: the two uses heard different words:\n  {live}\n  {file}", p.display());
        apart.edits += between.edits;
        apart.reference_words += between.reference_words;
        let counts = word_error_counts(reference, &live);
        words += counts.reference_words;
        edits += counts.edits;
    }
    eprintln!(
        "streaming vs whole file: {} edits over {} words; streaming WER {:.1}%",
        apart.edits,
        apart.reference_words,
        edits as f64 * 100.0 / words.max(1) as f64
    );
    assert!(apart.rate() < 0.05, "streaming and whole-file transcripts differ by {:.1}%", apart.rate() * 100.0);
    assert!((edits as f64) < 0.25 * words as f64, "streaming WER {edits}/{words}");
}

#[test]
fn parakeet_transcribes_speech_with_word_times() {
    let Some(dir) = model_dir(craft_asr::PARAKEET_TDT_V3_ID) else {
        skip("parakeet-tdt-0.6b-v3 weights not found (see the test's module docs)", PARAKEET_REQUIRED_VAR);
        return;
    };
    let samples = samples();
    if samples.is_empty() {
        skip("no speech samples in target/fixtures/speech", PARAKEET_REQUIRED_VAR);
        return;
    }
    let m = craft_asr::transcribe::parakeet::Parakeet::load(&dir, craft_asr::PARAKEET_TDT_V3_ID).unwrap();
    let opts = Options { diarize: false, ..Default::default() };
    let mut total = WordErrorCounts::default();
    for (p, reference) in samples.iter().take(8) {
        let audio = read_f32(p);
        let t = m.transcribe(&audio, &opts, &mut |_, _| true).unwrap();
        let hyp = t.text();
        let counts = word_error_counts(reference, &hyp);
        total.edits += counts.edits;
        total.reference_words += counts.reference_words;
        let end = craft_asr::transcribe::sample_tick(audio.len() as i64);
        t.check().unwrap();
        assert!(t.words.iter().all(|x| x.start < x.end && x.end <= end), "{}", p.display());
    }
    let words = total.reference_words;
    assert!(words > 0, "the speech samples' reference texts have no words, so the WER would read 0%");
    let wer = total.rate();
    eprintln!("parakeet-tdt-0.6b-v3 WER {:.1}% over {words} words", wer * 100.0);
    assert!(wer < 0.15, "WER {wer}");
}
