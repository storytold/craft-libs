//! The streaming decode of [`super::WhisperEngine`], on the Whisper network and tokenizer the
//! whole-file transcriber uses (`transcribe::whisper`), beside the current engine so a parity test
//! can run both on the same audio before the switch.
//!
//! Loading, the 30-second window, the prompt, suppression, the timestamp mask, the silence test
//! and greedy decoding are the same as [`super::WhisperEngine`]'s; only the network, the tokenizer
//! and the mel front end change.

use std::path::Path;

use candle_core::{IndexOp, Tensor};

use super::{LANGUAGE_CODES, NO_SPEECH_THRESHOLD, argmax, asset, no_speech_probability, tensor_error, validate_config, verified_assets, window};
use crate::manifest::ModelManifest;
use crate::provider::AsrError;
use crate::transcribe::whisper::model::{Config, Model};
use crate::transcribe::whisper::tokenizer::Tokenizer;

/// Mel frames in the encoder's 30-second window.
const N_FRAMES: usize = 3_000;

/// The no-speech tokens, as candle-transformers' Whisper lists them.
const NO_SPEECH_TOKENS: [&str; 2] = ["<|nocaptions|>", "<|nospeech|>"];

/// Which log-mel front end feeds the encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrontEnd {
    /// `transcribe::mel`: OpenAI's recipe (centred frames, reflect padding), as the transcriber uses.
    Reference,
    /// candle-transformers' `pcm_to_mel` (whisper.cpp's framing), as the streaming engine uses.
    CandleTransformers,
}

pub(crate) struct SharedEngine {
    front_end: FrontEnd,
    model: Model,
    tokenizer: Tokenizer,
    sot: u32,
    transcribe: u32,
    no_ts: u32,
    eot: u32,
    no_speech: Vec<u32>,
    suppress: Vec<u32>,
    timestamp_begin: u32,
    languages: Vec<(String, u32)>,
}

impl SharedEngine {
    pub(crate) fn load(dir: &Path, manifest: &ModelManifest, front_end: FrontEnd) -> Result<Self, AsrError> {
        manifest.validate().map_err(|error| AsrError::provider(format!("the model manifest is damaged: {error}")))?;
        let mut assets = verified_assets(dir, manifest)?;
        let config_bytes = asset(&mut assets, "config.json")?;
        let checked: candle_transformers::models::whisper::Config =
            serde_json::from_slice(&config_bytes).map_err(|error| AsrError::provider(format!("the model config is damaged: {error}")))?;
        validate_config(&checked)?;
        let config: Config =
            serde_json::from_slice(&config_bytes).map_err(|error| AsrError::provider(format!("the model config is damaged: {error}")))?;
        let tokenizer_bytes = asset(&mut assets, "tokenizer.json")?;
        let tokenizer = Tokenizer::from_json(&String::from_utf8_lossy(&tokenizer_bytes))
            .map_err(|error| AsrError::provider(format!("cannot read the tokenizer: {error}")))?;
        let weights = asset(&mut assets, "model.safetensors")?;
        if weights.is_empty() {
            return Err(AsrError::provider("the weights file is empty"));
        }
        let special = |name: &str| tokenizer.special_id(name).ok_or_else(|| AsrError::provider(format!("the tokenizer has no {name}")));
        let sot = special("<|startoftranscript|>")?;
        let transcribe = special("<|transcribe|>")?;
        let no_ts = special("<|notimestamps|>")?;
        let eot = special("<|endoftext|>")?;
        let no_speech = NO_SPEECH_TOKENS.iter().filter_map(|token| tokenizer.special_id(token)).collect();
        let timestamp_begin = tokenizer.special_id("<|0.00|>").unwrap_or(u32::MAX);
        let languages =
            LANGUAGE_CODES.iter().filter_map(|code| tokenizer.special_id(&format!("<|{code}|>")).map(|id| ((*code).to_string(), id))).collect();
        let suppress = checked.suppress_tokens.clone();
        let model = Model::load(config, weights).map_err(|error| AsrError::provider(format!("the model could not be built: {error}")))?;
        Ok(SharedEngine { front_end, model, tokenizer, sot, transcribe, no_ts, eot, no_speech, suppress, timestamp_begin, languages })
    }

    pub(crate) fn transcribe(&mut self, audio: &[f32], language: Option<&str>) -> Result<String, AsrError> {
        let pcm = window(audio);
        let features = self.encode(&pcm)?;
        let language = match language.map(str::trim).filter(|tag| !tag.is_empty()) {
            Some(tag) => self.language_token(tag)?,
            None => self.detect_language(&features)?,
        };
        let prompt = [self.sot, language, self.transcribe, self.no_ts];
        let mut ids: Vec<u32> = Vec::new();
        let max = self.model.cfg.max_target_positions.min(224);
        self.model.decoder.reset();
        let (logits, _) = self.model.decoder.forward(&prompt, &features, true, None).map_err(tensor_error)?;
        if self.window_is_silent(&logits)? {
            return Ok(String::new());
        }
        let mut row = Model::last_logits(&logits).map_err(tensor_error)?;
        for _ in 0..max {
            for id in &self.suppress {
                if let Some(slot) = row.get_mut(*id as usize) {
                    *slot = f32::NEG_INFINITY;
                }
            }
            if let Some(timestamps) = row.get_mut(self.timestamp_begin as usize..) {
                timestamps.fill(f32::NEG_INFINITY);
            }
            let Some(next) = argmax(&row) else { break };
            if next == self.eot || self.no_speech.contains(&next) {
                break;
            }
            ids.push(next);
            let (logits, _) = self.model.decoder.forward(&[next], &features, true, None).map_err(tensor_error)?;
            row = Model::last_logits(&logits).map_err(tensor_error)?;
        }
        Ok(self.tokenizer.decode(&ids).trim().to_string())
    }

    fn window_is_silent(&self, logits: &Tensor) -> Result<bool, AsrError> {
        if self.no_speech.is_empty() {
            return Ok(false);
        }
        let row = logits.i((0, 0)).map_err(tensor_error)?.to_vec1::<f32>().map_err(tensor_error)?;
        Ok(no_speech_probability(&row, &self.no_speech) > NO_SPEECH_THRESHOLD)
    }

    fn language_token(&self, tag: &str) -> Result<u32, AsrError> {
        self.languages
            .iter()
            .find(|(code, _)| code == tag)
            .map(|(_, id)| *id)
            .ok_or_else(|| AsrError::provider(format!("`{tag}` is not a Whisper language")))
    }

    fn encode(&mut self, pcm: &[f32]) -> Result<Tensor, AsrError> {
        let bins = self.model.cfg.num_mel_bins;
        let (frames, mel) = match self.front_end {
            FrontEnd::Reference => crate::transcribe::mel::log_mel(pcm, bins).map_err(AsrError::provider)?,
            FrontEnd::CandleTransformers => {
                let filters = super::mel::mel_filters(bins);
                let mel = candle_transformers::models::whisper::audio::pcm_to_mel(&self.candle_config(), pcm, &filters);
                (mel.len().checked_div(bins).unwrap_or(0), mel)
            }
        };
        if frames < N_FRAMES {
            return Err(AsrError::provider("the audio window is too short for the model"));
        }
        let mel = Tensor::from_vec(mel, (1, bins, frames), &self.model.device).map_err(tensor_error)?;
        let mel = mel.narrow(2, 0, N_FRAMES).map_err(tensor_error)?;
        self.model.encoder.forward(&mel).map_err(tensor_error)
    }

    /// The candle-transformers config `pcm_to_mel` reads (only its mel bin count).
    fn candle_config(&self) -> candle_transformers::models::whisper::Config {
        let cfg = &self.model.cfg;
        candle_transformers::models::whisper::Config {
            num_mel_bins: cfg.num_mel_bins,
            max_source_positions: cfg.max_source_positions,
            d_model: cfg.d_model,
            encoder_attention_heads: cfg.encoder_attention_heads,
            encoder_layers: cfg.encoder_layers,
            vocab_size: cfg.vocab_size,
            max_target_positions: cfg.max_target_positions,
            decoder_attention_heads: cfg.decoder_attention_heads,
            decoder_layers: cfg.decoder_layers,
            suppress_tokens: self.suppress.clone(),
        }
    }

    fn detect_language(&mut self, features: &Tensor) -> Result<u32, AsrError> {
        self.model.decoder.reset();
        let (logits, _) = self.model.decoder.forward(&[self.sot], features, false, None).map_err(tensor_error)?;
        let row = Model::last_logits(&logits).map_err(tensor_error)?;
        let mut best: Option<(f32, u32)> = None;
        for (_, id) in &self.languages {
            let Some(probability) = row.get(*id as usize).copied().filter(|probability| probability.is_finite()) else { continue };
            if best.is_none_or(|(top, _)| probability > top) {
                best = Some((probability, *id));
            }
        }
        best.map(|(_, id)| id).ok_or_else(|| AsrError::provider("the model recognized no language"))
    }
}

/// The guard for the switch: the same audio through the current streaming engine (candle-transformers'
/// network and the `tokenizers` crate) and through [`SharedEngine`] gives the same transcript.
/// Uses local weights and speech only; see `tests/it/whisper_model.rs` for where they are looked up.
#[cfg(test)]
mod parity {
    use std::path::{Path, PathBuf};

    use super::{FrontEnd, SharedEngine};
    use crate::candle_backend::WhisperEngine;
    use crate::transcribe::word_error_counts;
    use craft_testkit::skip::skip;

    const REQUIRED_VAR: &str = "CRAFT_ASR_SPEECH_REQUIRED";

    fn roots(tail: &str) -> Vec<PathBuf> {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut roots: Vec<PathBuf> = Vec::new();
        if tail == "target/models" {
            roots.extend(std::env::var_os("CRAFT_ASR_MODELS_DIR").map(PathBuf::from));
        }
        roots.push(repo.join(tail));
        roots
    }

    fn model_dir() -> Option<PathBuf> {
        let manifest = crate::whisper_tiny();
        roots("target/models")
            .into_iter()
            .map(|root| root.join(crate::WHISPER_TINY_ID))
            .find(|dir| crate::check_dir(dir, &manifest).state == crate::ModelState::Ready)
    }

    fn samples() -> Vec<(PathBuf, String)> {
        let mut out = Vec::new();
        for root in roots("target/fixtures/speech") {
            let Ok(folders) = std::fs::read_dir(root) else { continue };
            for folder in folders.flatten() {
                let Ok(files) = std::fs::read_dir(folder.path()) else { continue };
                for file in files.flatten() {
                    let path = file.path();
                    if path.extension().is_some_and(|ext| ext == "f32")
                        && let Ok(text) = std::fs::read_to_string(path.with_extension("txt"))
                    {
                        out.push((path, text.trim().to_string()));
                    }
                }
            }
        }
        out.sort();
        out
    }

    fn read_f32(path: &Path) -> Vec<f32> {
        std::fs::read(path).unwrap_or_default().as_chunks::<4>().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect()
    }

    fn engines(dir: &Path) -> (WhisperEngine, SharedEngine, SharedEngine) {
        let Ok(current) = WhisperEngine::load(dir) else { panic!("the streaming engine loads") };
        let Ok(same_mel) = SharedEngine::load(dir, &crate::whisper_tiny(), FrontEnd::CandleTransformers) else { panic!("the shared engine loads") };
        let Ok(reference) = SharedEngine::load(dir, &crate::whisper_tiny(), FrontEnd::Reference) else { panic!("the shared engine loads") };
        (current, same_mel, reference)
    }

    fn text(engine: Result<String, crate::AsrError>, path: &Path) -> String {
        engine.unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    /// Same audio, same mel front end: the shared network and tokenizer give exactly the streaming
    /// engine's transcript, with and without a language, and silence stays silent. The reference
    /// front end then changes words on some clips (Whisper-tiny's greedy decode flips on small
    /// feature changes), so its transcripts are held to the real-speech bound instead.
    #[test]
    fn the_shared_network_transcribes_like_the_streaming_engine() {
        let Some(dir) = model_dir() else {
            skip("whisper-tiny weights not found", REQUIRED_VAR);
            return;
        };
        let samples = samples();
        if samples.is_empty() {
            skip("no speech samples in target/fixtures/speech", REQUIRED_VAR);
            return;
        }
        let (mut current, mut same_mel, mut reference) = engines(&dir);
        let (mut before_edits, mut after_edits, mut words) = (0, 0, 0);
        for (path, expected) in &samples {
            let audio = read_f32(path);
            for language in [Some("en"), None] {
                let before = text(current.transcribe(&audio, language), path);
                let network = text(same_mel.transcribe(&audio, language), path);
                let after = text(reference.transcribe(&audio, language), path);
                eprintln!(
                    "{} [{language:?}]\n  expected:  {expected}\n  streaming: {before}\n  shared:    {network}\n  reference: {after}",
                    path.display()
                );
                assert!(!before.is_empty(), "{}: the streaming engine heard nothing", path.display());
                assert_eq!(network, before, "{}: same mel, different transcript", path.display());
                assert!(!after.is_empty(), "{}: the reference front end heard nothing", path.display());
                let (old, new) = (word_error_counts(expected, &before), word_error_counts(expected, &after));
                before_edits += old.edits;
                after_edits += new.edits;
                words += old.reference_words;
            }
        }
        let silence = vec![0.0f32; crate::TARGET_RATE as usize * 5];
        let silent = |engine: Result<String, crate::AsrError>| engine.map(|text| text.is_empty()).unwrap_or(false);
        assert!(silent(current.transcribe(&silence, Some("en"))) && silent(same_mel.transcribe(&silence, Some("en"))));
        assert!(silent(reference.transcribe(&silence, Some("en"))));
        eprintln!(
            "{} samples, {words} reference words: streaming {before_edits} edits, shared with the reference front end {after_edits}",
            samples.len()
        );
        let rate = |edits: usize| edits as f64 / words.max(1) as f64;
        assert!(rate(after_edits) < 0.25, "the reference front end's WER is {}", rate(after_edits));
    }
}

#[cfg(test)]
mod front_end {
    #[test]
    fn the_two_filterbanks_are_the_same_table() {
        for bins in [80, 128] {
            let streaming = super::super::mel::mel_filters(bins);
            let transcriber = crate::transcribe::mel::mel_filters(bins);
            assert_eq!(streaming.len(), transcriber.len());
            let worst = streaming.iter().zip(&transcriber).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
            let exact = streaming.iter().zip(&transcriber).filter(|(a, b)| a.to_bits() == b.to_bits()).count();
            eprintln!("{bins} bins: {exact} of {} identical, worst difference {worst:e}", streaming.len());
            assert!(worst <= f32::EPSILON, "{bins} bins differ by {worst}");
        }
    }
}
