//! Whisper end-to-end on real speech, when the weights are on this machine.
//!
//! Never downloads. Looks for the model in `$CRAFT_ASR_MODELS_DIR/<id>/`, then
//! `<repo>/target/models/<id>/` (put a model there by hand, or point `CRAFT_ASR_MODELS_DIR` at
//! the models folder of an app that downloaded one). Speech samples are
//! `<repo>/target/fixtures/speech/<folder>/<name>.f32`, one folder deep (mono 16 kHz
//! little-endian f32), with the
//! reference text in `<name>.txt`. Without either the test skips with a `SKIPPED:` line, or fails
//! when `CRAFT_ASR_SPEECH_REQUIRED=1` (set it on a runner that provides both).
#![cfg(feature = "candle")]

use std::path::{Path, PathBuf};

use craft_asr::transcribe::{Options, Transcriber, WordErrorCounts, models, word_error_counts};
use craft_testkit::skip::skip;

/// Set to `1` where the weights and speech samples are provided, so their absence fails the test.
const REQUIRED_VAR: &str = "CRAFT_ASR_SPEECH_REQUIRED";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn model_dir(id: &str) -> Option<PathBuf> {
    let m = models::find(id)?;
    let mut roots: Vec<PathBuf> = std::env::var_os("CRAFT_ASR_MODELS_DIR").map(PathBuf::from).into_iter().collect();
    roots.push(repo().join("target/models"));
    // worktrees: the main checkout's target
    if let Ok(main) = std::fs::canonicalize(repo())
        && let Some(p) = main.ancestors().find(|p| p.join(".git").is_dir())
    {
        roots.push(p.join("target/models"));
    }
    roots.into_iter().find(|r| models::installed(r, m)).map(|r| models::model_dir(&r, m))
}

fn samples() -> Vec<(PathBuf, String)> {
    let mut roots = vec![repo().join("target/fixtures/speech")];
    if let Ok(main) = std::fs::canonicalize(repo())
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
