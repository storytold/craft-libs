//! Whisper inference through candle: on the CPU, or on a Mac's GPU for a user's own model folder.
//!
//! The model files are the user's: [`WhisperEngine::load`] reads each file once into a buffer
//! bounded by its manifest size, verifies that exact buffer against [`crate::whisper_tiny`], and
//! parses only those bytes; the dimensions in `config.json` are checked before they reach an
//! allocation or a tensor shape.
//!
//! The encoder always takes a 30-second window of 16 kHz mono audio, so a decode keeps the last
//! 30 seconds of the stream. The capture device and the worker thread stay with the app; this
//! module only turns samples into text, following Radford et al.
//! ([arXiv:2212.04356](https://arxiv.org/abs/2212.04356)).
//!
//! The network, the tokenizer and the log-mel front end are the whole-file transcriber's
//! ([`crate::transcribe::whisper`], [`crate::transcribe::mel`]), so streaming and whole-file
//! transcription run one Whisper engine. That network also returns the decoder's
//! cross-attention, which word timings need.

use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};

use candle_core::{DType, Device, IndexOp, Module, Tensor};
use candle_nn::LayerNorm;

use crate::audio::{AudioBuffer, AudioError, Limits, MAX_SAMPLES, StreamResampler, TARGET_RATE};
use crate::manifest::{ModelManifest, sha256_hex};
use crate::provider::{AsrError, Recognizer, Segment, State, Status};
use crate::transcribe::mel::{HOP, N_BINS};
use crate::transcribe::whisper::model::{Config, Model};
use crate::transcribe::whisper::repeated_tail;
use crate::transcribe::whisper::tokenizer::Tokenizer;

/// Samples in the encoder's 30-second window.
const N_SAMPLES: usize = 30 * TARGET_RATE as usize;
/// Mel frames in that window.
const N_FRAMES: usize = N_SAMPLES / HOP;

/// Largest `config.json` or `tokenizer.json` read from a user's folder (Whisper's tokenizers are
/// under 4 MB).
const MAX_JSON_BYTES: u64 = 32 << 20;
/// Largest weights file read from a user's folder. The largest Whisper model is 3.1 GB in half
/// precision, and one saved in single precision is twice that.
const MAX_WEIGHTS_BYTES: u64 = 7 << 30;

/// The tokens Whisper uses to say a window holds no speech (older and newer tokenizers).
const NO_SPEECH_TOKENS: [&str; 2] = ["<|nocaptions|>", "<|nospeech|>"];

/// The language tokens Whisper recognises. The tokenizer also knows special tokens that are not
/// languages; only these become a detection candidate or a prompt token.
const LANGUAGE_CODES: &[&str] = &[
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it", "id", "hi", "fi", "vi", "he", "uk", "el", "ms",
    "cs", "ro", "da", "hu", "ta", "no", "th", "ur", "hr", "bg", "lt", "la", "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn",
    "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw", "gl", "mr", "pa", "si", "km", "sn", "yo", "so", "af", "oc", "ka", "be",
    "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo", "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln", "ha",
    "ba", "jw", "su",
];

/// Whisper's own silence test: when the no-speech token's probability at the first decoder
/// position is above this, the window holds no speech. (The reference implementation's
/// `no_speech_threshold`.)
const NO_SPEECH_THRESHOLD: f64 = 0.6;

/// Whisper's multilingual vocabularies have at least this many tokens; the English-only models
/// (`whisper-small.en`) have one fewer. Their tokenizers name the language tokens all the same.
const MULTILINGUAL_VOCABULARY: usize = 51_865;

/// A loaded Whisper model.
pub struct WhisperEngine {
    model: Model,
    tokenizer: Tokenizer,
    sot: u32,
    transcribe: u32,
    no_ts: u32,
    eot: u32,
    no_speech: Vec<u32>,
    suppress: Vec<u32>,
    /// The first timestamp token (`<|0.00|>`). Every id from here up is a timestamp, not text.
    timestamp_begin: u32,
    languages: Vec<(String, u32)>,
}

impl WhisperEngine {
    /// Load the [`crate::whisper_tiny`] model from `dir`.
    ///
    /// The directory may be one the user picked, so each manifest file is read once into a
    /// buffer bounded by the recorded size, that buffer's exact size and SHA-256 are checked
    /// against the manifest, and the same verified bytes are parsed. A file replaced between
    /// the read and the parse therefore cannot substitute unverified bytes.
    pub fn load(dir: &Path) -> Result<Self, AsrError> {
        Self::load_manifest(dir, &crate::whisper_tiny())
    }

    /// Load the Whisper model `manifest` describes from `dir`, with the same checks as
    /// [`WhisperEngine::load`]. The manifest must list `config.json`, `tokenizer.json` and
    /// `model.safetensors`; any catalogue model ([`crate::transcribe::models::ModelInfo::manifest`])
    /// does. The tokenizer must have Whisper's timestamp tokens (`<|0.00|>` and up), as every
    /// published Whisper model's does.
    pub fn load_manifest(dir: &Path, manifest: &ModelManifest) -> Result<Self, AsrError> {
        manifest.validate().map_err(|error| AsrError::provider(format!("the model manifest is damaged: {error}")))?;
        let mut assets = verified_assets(dir, manifest)?;
        let (config, tokenizer) = (asset(&mut assets, "config.json")?, asset(&mut assets, "tokenizer.json")?);
        Self::build(&config, &tokenizer, || asset(&mut assets, "model.safetensors"), Device::Cpu)
    }

    /// Load any Whisper model from a folder the user chose: `config.json`, `tokenizer.json` and
    /// `model.safetensors` as Hugging Face publishes them (`openai/whisper-large-v3-turbo`, a
    /// fine-tuned model). It runs on the GPU when the app builds `candle-nn` with its `metal`
    /// feature and the Mac has one, else on the CPU. A model that the GPU then can't hold is an error:
    /// it is not tried again on the CPU, which shares the Mac's memory.
    ///
    /// There is no manifest to check such a folder against, so nothing here vouches for what the
    /// model writes. The files are still untrusted input: their sizes are bounded and
    /// `config.json` is checked as in [`WhisperEngine::load_manifest`].
    pub fn load_folder(dir: &Path) -> Result<Self, AsrError> {
        let read = |name: &str, limit| bounded_read(&dir.join(name), limit);
        let (config, tokenizer) = (read("config.json", MAX_JSON_BYTES)?, read("tokenizer.json", MAX_JSON_BYTES)?);
        Self::build(&config, &tokenizer, || read("model.safetensors", MAX_WEIGHTS_BYTES), best_device())
    }

    /// `weights` is called once the config and the tokenizer are accepted, so a folder that isn't a
    /// usable model is refused before gigabytes are read.
    fn build(config: &[u8], tokenizer: &[u8], weights: impl FnOnce() -> Result<Vec<u8>, AsrError>, device: Device) -> Result<Self, AsrError> {
        let config: Config = serde_json::from_slice(config).map_err(|error| AsrError::provider(format!("the model config is damaged: {error}")))?;
        validate_config(&config)?;
        let tokenizer = Tokenizer::from_json(&String::from_utf8_lossy(tokenizer))
            .map_err(|error| AsrError::provider(format!("cannot read the tokenizer: {error}")))?;
        let special = |name: &str| tokenizer.special_id(name).ok_or_else(|| AsrError::provider(format!("the tokenizer has no {name}")));
        let (sot, transcribe, no_ts, eot) =
            (special("<|startoftranscript|>")?, special("<|transcribe|>")?, special("<|notimestamps|>")?, special("<|endoftext|>")?);
        let no_speech = NO_SPEECH_TOKENS.iter().filter_map(|token| tokenizer.special_id(token)).collect();
        let timestamp_begin = tokenizer.timestamp_begin;
        let languages: Vec<(String, u32)> =
            LANGUAGE_CODES.iter().filter_map(|code| tokenizer.special_id(&format!("<|{code}|>")).map(|id| ((*code).to_string(), id))).collect();
        // Every id the decoder indexes a logit row with must be inside the vocabulary.
        let vocabulary = u32::try_from(config.vocab_size).unwrap_or(u32::MAX);
        if [sot, transcribe, no_ts, eot].into_iter().chain(languages.iter().map(|(_, id)| *id)).any(|id| id >= vocabulary) {
            return Err(AsrError::provider("the tokenizer names a token the model's vocabulary does not have"));
        }
        let suppress = config.suppress_tokens.clone();
        let weights = weights()?;
        if weights.is_empty() {
            return Err(AsrError::provider("the weights file is empty"));
        }
        let model = Model::load_on(config, weights, device).map_err(|error| AsrError::provider(format!("the model could not be built: {error}")))?;
        Ok(WhisperEngine { model, tokenizer, sot, transcribe, no_ts, eot, no_speech, suppress, timestamp_begin, languages })
    }

    /// The model's vocabulary size (for diagnostics).
    pub fn vocab_size(&self) -> usize {
        self.model.cfg.vocab_size
    }

    /// Transcribe up to 30 seconds of 16 kHz mono audio. `language` is a Whisper language token
    /// (`"en"`, `"es"`); `None` detects it from the audio. An English-only model refuses any other
    /// language than `"en"`.
    pub fn transcribe(&mut self, audio: &[f32], language: Option<&str>) -> Result<String, AsrError> {
        let pcm = window(audio);
        let features = self.encode(&pcm)?;
        let prompt = self.prompt(&features, language)?;
        let mut ids: Vec<u32> = Vec::new();
        // The prompt and every decoded token take a position in the decoder's table.
        let max = self.model.cfg.max_target_positions.saturating_sub(prompt.len()).min(224);
        self.model.decoder.reset();
        let (logits, _) = self.model.decoder.forward(&prompt, &features, true, None).map_err(tensor_error)?;
        if self.window_is_silent(&logits)? {
            return Ok(String::new());
        }
        let mut row = Model::last_logits(&logits).map_err(tensor_error)?;
        for _ in 0..max {
            // The prompt and the tokens so far are in the decoder's cache: feed only the newest.
            if let Some(&last) = ids.last() {
                let (logits, _) = self.model.decoder.forward(&[last], &features, true, None).map_err(tensor_error)?;
                row = Model::last_logits(&logits).map_err(tensor_error)?;
            }
            for id in &self.suppress {
                if let Some(slot) = row.get_mut(*id as usize) {
                    *slot = f32::NEG_INFINITY;
                }
            }
            // The prompt asks for text-only output, but the model can still win a timestamp
            // token's logit; every id from `<|0.00|>` up is masked so none can be decoded.
            if let Some(timestamps) = row.get_mut(self.timestamp_begin as usize..) {
                timestamps.fill(f32::NEG_INFINITY);
            }
            let Some(next) = argmax(&row) else { break };
            if next == self.eot || self.no_speech.contains(&next) {
                break;
            }
            ids.push(next);
            if let Some(extra) = repeated_tail(&ids) {
                // The model is looping: keep what it said once.
                ids.truncate(ids.len() - extra);
                break;
            }
        }
        Ok(self.tokenizer.decode(&ids).trim().to_string())
    }

    /// The tokens that ask for plain text in `language`, or in the one the audio is in.
    fn prompt(&mut self, features: &Tensor, language: Option<&str>) -> Result<Vec<u32>, AsrError> {
        let tag = language.map(str::trim).filter(|tag| !tag.is_empty());
        if self.vocab_size() < MULTILINGUAL_VOCABULARY {
            // These models were trained without a language or a task in the prompt.
            return match tag {
                None | Some("en") => Ok(vec![self.sot, self.no_ts]),
                Some(tag) => Err(AsrError::provider(format!("this Whisper model knows only English, not `{tag}`"))),
            };
        }
        let language = match tag {
            Some(tag) => self.language_token(tag)?,
            None => self.detect_language(features)?,
        };
        Ok(vec![self.sot, language, self.transcribe, self.no_ts])
    }

    /// Whisper's silence test: the no-speech probability from the distribution the start token
    /// predicts, at the first sequence position. The last position predicts the next text token
    /// and is what generation uses; a silent window is classified from the start token alone.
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
        let mel = features(pcm, bins)?;
        let mel = Tensor::from_vec(mel, (1, bins, N_FRAMES), &self.model.device).map_err(tensor_error)?;
        self.model.encoder.forward(&mel).map_err(tensor_error)
    }

    /// Whisper's own language detection: the most likely language token after the start token.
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

/// The encoder's input for one 30-second window: the whole-file transcriber's log-mel front end
/// (OpenAI's recipe: centred 25 ms frames every 10 ms), `bins × N_FRAMES` row-major.
fn features(pcm: &[f32], bins: usize) -> Result<Vec<f32>, AsrError> {
    let (frames, mel) = crate::transcribe::mel::log_mel(pcm, bins).map_err(AsrError::provider)?;
    if frames != N_FRAMES {
        return Err(AsrError::provider("the audio window is not the model's 30 seconds"));
    }
    Ok(mel)
}

/// A [`Recognizer`] over [`WhisperEngine`]: audio accumulates until [`Recognizer::finish`], which
/// decodes the last 30 seconds as one final segment. The worker thread and the microphone stay
/// with the app.
pub struct WhisperRecognizer {
    model_dir: PathBuf,
    language: Option<String>,
    limits: Limits,
    engine: Option<WhisperEngine>,
    buffer: Vec<f32>,
    /// Carries the resampling phase across [`Recognizer::feed`] blocks, so the retained audio does
    /// not depend on where the host divides its captures.
    resampler: StreamResampler,
    /// The 16 kHz samples the accepted audio is exactly worth, including fractions of a sample;
    /// a rate change compares it with what has been produced to carry the difference.
    exact_output: f64,
    queue: VecDeque<Segment>,
    status: Status,
    started: bool,
}

impl WhisperRecognizer {
    pub fn new(model_dir: impl Into<PathBuf>, language: Option<String>, limits: Limits) -> Self {
        WhisperRecognizer {
            model_dir: model_dir.into(),
            language,
            limits,
            engine: None,
            buffer: Vec::new(),
            resampler: StreamResampler::new(TARGET_RATE),
            exact_output: 0.0,
            queue: VecDeque::new(),
            status: Status::idle(),
            started: false,
        }
    }

    /// Release the resampler's last samples, then decode them. A flush the audio cap refuses is
    /// reported like any other failure, so `finish` still releases the session.
    fn finish_session(&mut self) -> Result<(), AsrError> {
        if let Err(error) = self.resampler.flush(&mut self.buffer) {
            let error = AsrError::Audio(error);
            self.status = Status::failed(error.to_string());
            return Err(error);
        }
        self.decode_last_window()
    }

    /// Refuse a cumulative length past the session's audio cap: the configured limit, never above
    /// the module's hard [`MAX_SAMPLES`]. A total exactly at the effective cap is valid.
    fn check_samples(&self, samples: usize) -> Result<(), AsrError> {
        let max = self.limits.max_samples.min(MAX_SAMPLES);
        if samples > max {
            return Err(AsrError::Audio(AudioError::TooManySamples { samples, max }));
        }
        Ok(())
    }

    /// Decode the retained audio as one final line. The audio cap and a zero segment cap are
    /// refused before any inference, so a bad limit does not cost a decode.
    fn decode_last_window(&mut self) -> Result<(), AsrError> {
        if !self.started || self.buffer.is_empty() {
            return Ok(());
        }
        // `feed` reserves room for the flush, and this is the final length the decoder sees.
        if let Err(error) = self.check_samples(self.buffer.len()) {
            self.status = Status::failed(error.to_string());
            return Err(error);
        }
        if self.limits.max_segments == 0 {
            self.status = Status::failed("the segment limit is zero");
            return Err(AsrError::SegmentLimit { max: 0 });
        }
        let Some(engine) = self.engine.as_mut() else {
            let error = AsrError::provider("the model is not loaded");
            self.status = Status::failed(error.to_string());
            return Err(error);
        };
        let text = match engine.transcribe(&self.buffer, self.language.as_deref()) {
            Ok(text) => text,
            Err(error) => {
                self.status = Status::failed(error.to_string());
                return Err(error);
            }
        };
        let seconds = self.buffer.len() as f64 / f64::from(TARGET_RATE);
        if let Some(line) = final_line_for(seconds, text) {
            self.queue.push_back(line);
        }
        Ok(())
    }
}

impl Recognizer for WhisperRecognizer {
    fn start(&mut self) -> Result<(), AsrError> {
        self.status = Status::starting(crate::WHISPER_TINY_ID, self.language.clone());
        match WhisperEngine::load(&self.model_dir) {
            Ok(engine) => {
                self.engine = Some(engine);
                self.buffer.clear();
                self.resampler = StreamResampler::new(TARGET_RATE);
                self.exact_output = 0.0;
                self.queue.clear();
                self.started = true;
                self.status = Status::running(crate::WHISPER_TINY_ID, self.language.clone());
                Ok(())
            }
            Err(error) => {
                self.engine = None;
                self.started = false;
                self.status = Status::failed(error.to_string());
                Err(error)
            }
        }
    }

    fn feed(&mut self, audio: &AudioBuffer) -> Result<(), AsrError> {
        if !self.started || self.status.state != State::Running {
            return Err(AsrError::NotRunning);
        }
        audio.validate(&self.limits)?;
        if audio.frames() == 0 {
            // Nothing to resample: an empty block must not end the current rate's stream or drop
            // the output a previous block still owes.
            return Ok(());
        }
        // The resampler keeps its phase across blocks: one stream gives the same 16 kHz samples
        // whether the host sends it in one block or many. Work on a candidate, so a block the
        // cumulative cap refuses leaves the session's resampler where it was.
        let mut resampler = self.resampler.clone();
        let mut mono = Vec::new();
        if resampler.from_rate() != audio.sample_rate {
            // A new rate ends the run: release what it owes, then start the next run past the
            // input its last sample already covered. Carrying that fraction keeps the stream's
            // clock honest when rates change often instead of rounding up on every change.
            resampler.flush(&mut mono)?;
            let produced = (self.buffer.len() + mono.len()) as f64;
            let excess = (produced - self.exact_output).clamp(0.0, 1.0);
            let offset = excess * f64::from(audio.sample_rate) / f64::from(TARGET_RATE);
            resampler = StreamResampler::at(audio.sample_rate, offset);
        }
        resampler.push(&audio.mono(), &mut mono)?;
        // The cap covers what a later flush will append, so an accepted block cannot overflow it.
        let total = self.buffer.len().saturating_add(mono.len()).saturating_add(resampler.pending());
        self.check_samples(total)?;
        self.buffer.append(&mut mono);
        self.resampler = resampler;
        self.exact_output += audio.frames() as f64 / f64::from(audio.sample_rate) * f64::from(TARGET_RATE);
        Ok(())
    }

    fn finish(&mut self) -> Result<(), AsrError> {
        let result = self.finish_session();
        // Release the model and the audio whichever way the session ended: a failed stream keeps
        // its failure, so a second finish neither decodes again nor reports it as stopped.
        self.buffer.clear();
        self.engine = None;
        self.started = false;
        if result.is_ok() && self.status.state != State::Failed {
            self.status = Status::stopped();
        }
        result
    }

    fn poll(&mut self) -> Vec<Segment> {
        self.queue.drain(..).collect()
    }

    fn status(&self) -> Status {
        self.status.clone()
    }
}

/// Copy the last 30 seconds of `audio` into a fixed window, padding the end with silence (the
/// window the encoder always takes) and clamping anything that is not a sample.
fn window(audio: &[f32]) -> Vec<f32> {
    let mut pcm = vec![0.0f32; N_SAMPLES];
    let tail = &audio[audio.len().saturating_sub(N_SAMPLES)..];
    for (slot, sample) in pcm.iter_mut().zip(tail) {
        // A NaN has no amplitude, so it becomes silence; an infinity is clamped like any other
        // out-of-range sample.
        *slot = if sample.is_nan() { 0.0 } else { sample.clamp(-1.0, 1.0) };
    }
    pcm
}

/// The line a decoded window earns, or `None` when there is nothing to show: a window with no
/// samples and an empty transcript are silence, and the protocol reports no line for silence.
/// Only the retained window is decoded, so the line starts where that window does; a stream
/// shorter than the window starts at zero.
fn final_line_for(seconds: f64, text: String) -> Option<Segment> {
    let text = text.trim();
    if seconds <= 0.0 || text.is_empty() {
        return None;
    }
    Some(Segment::final_line(window_start(seconds), seconds, text))
}

/// Where the decoded window starts in the stream: the last [`N_SAMPLES`] of `seconds`, and zero
/// for a stream no longer than one window.
fn window_start(seconds: f64) -> f64 {
    (seconds - N_SAMPLES as f64 / f64::from(TARGET_RATE)).max(0.0)
}

fn tensor_error(error: candle_core::Error) -> AsrError {
    AsrError::provider(format!("the model failed: {error}"))
}

/// The probability the softmax over the finite logits gives `id`, or `None` when the row has no
/// usable values. A non-finite logit is impossible rather than a candidate.
fn logit_probability(logits: &[f32], id: u32) -> Option<f64> {
    let max = logits.iter().copied().filter(|value| value.is_finite()).fold(f64::NEG_INFINITY, |top, value| top.max(f64::from(value)));
    if !max.is_finite() {
        return None;
    }
    let sum: f64 = logits.iter().filter(|value| value.is_finite()).map(|value| (f64::from(*value) - max).exp()).sum();
    if sum <= 0.0 {
        return None;
    }
    let value = logits.get(id as usize)?;
    Some(if value.is_finite() { (f64::from(*value) - max).exp() / sum } else { 0.0 })
}

/// The largest probability among the no-speech tokens: whisper's measure of a silent window.
fn no_speech_probability(logits: &[f32], no_speech: &[u32]) -> f64 {
    no_speech.iter().filter_map(|id| logit_probability(logits, *id)).fold(0.0, f64::max)
}

fn argmax(values: &[f32]) -> Option<u32> {
    let mut best: Option<(f32, u32)> = None;
    for (index, probability) in values.iter().enumerate() {
        if !probability.is_finite() {
            continue;
        }
        if best.is_none_or(|(top, _)| *probability > top) {
            best = Some((*probability, u32::try_from(index).unwrap_or(u32::MAX)));
        }
    }
    best.map(|(_, index)| index)
}

/// Take the verified bytes of `name` out of `assets`, so a file is parsed exactly once.
pub(crate) fn asset(assets: &mut HashMap<String, Vec<u8>>, name: &str) -> Result<Vec<u8>, AsrError> {
    assets.remove(name).ok_or_else(|| AsrError::provider(format!("the model manifest has no {name}")))
}

/// Read every manifest file once into a buffer bounded by its recorded size, then check that
/// buffer's exact length and SHA-256 against the manifest entry. These are the bytes that get
/// parsed, so a file replaced after the read cannot slip unverified contents in.
pub(crate) fn verified_assets(dir: &Path, manifest: &ModelManifest) -> Result<HashMap<String, Vec<u8>>, AsrError> {
    let mut assets = HashMap::with_capacity(manifest.files.len());
    for file in &manifest.files {
        let name = file.safe_name().ok_or_else(|| AsrError::provider(format!("unsafe model file name `{}`", file.name)))?;
        let path = dir.join(name);
        let bytes = bounded_read(&path, file.bytes)?;
        if bytes.len() as u64 != file.bytes {
            return Err(AsrError::provider(format!("{} is not the size the manifest records", path.display())));
        }
        if sha256_hex(&bytes) != file.sha256.to_ascii_lowercase() {
            return Err(AsrError::provider(format!("{} is not the file the manifest records", path.display())));
        }
        assets.insert(file.name.clone(), bytes);
    }
    Ok(assets)
}

/// The GPU when the Mac has one and `candle-nn` was built with its `metal` feature, else the CPU.
pub(crate) fn best_device() -> Device {
    metal_device().unwrap_or(Device::Cpu)
}

/// A GPU that can run a model. An app that turned on `metal` for `candle-core` only gets a device,
/// but none of `candle-nn`'s kernels, and every recognition on it would fail.
fn metal_device() -> candle_core::Result<Device> {
    let device = Device::new_metal(0)?;
    let ones = Tensor::ones((1, 1), DType::F32, &device)?;
    // With a bias, as the models have: that is what runs the GPU kernel.
    LayerNorm::new(ones.squeeze(0)?, ones.squeeze(0)?, 1e-5).forward(&ones)?;
    Ok(device)
}

/// Read at most `limit` bytes, refusing a file that claims more before allocating. The limit is
/// the manifest's recorded size, or a constant for a user's own folder; `0` (no manifest entry) reads nothing.
fn bounded_read(path: &Path, limit: u64) -> Result<Vec<u8>, AsrError> {
    if limit == 0 {
        return Err(AsrError::provider(format!("{} is not part of the model manifest", path.display())));
    }
    let meta = std::fs::metadata(path).map_err(|error| AsrError::provider(format!("cannot read {}: {error}", path.display())))?;
    if !meta.is_file() {
        return Err(AsrError::provider(format!("{} is not a file", path.display())));
    }
    if meta.len() > limit {
        return Err(AsrError::provider(format!("{} is larger than {limit} bytes", path.display())));
    }
    let mut file = std::fs::File::open(path).map_err(|error| AsrError::provider(format!("cannot read {}: {error}", path.display())))?;
    let mut out = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    // One byte past the limit, so a file that grew between `metadata` and the read is refused
    // rather than truncated silently.
    file.by_ref()
        .take(limit.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|error| AsrError::provider(format!("cannot read {}: {error}", path.display())))?;
    if out.len() as u64 > limit {
        return Err(AsrError::provider(format!("{} is larger than {limit} bytes", path.display())));
    }
    Ok(out)
}

/// Check the dimensions `config.json` asks for before they reach an allocation or a tensor shape.
/// The file is user-writable, so every count is bounded and the mel filter table is sized with
/// checked arithmetic.
pub(crate) fn validate_config(config: &Config) -> Result<(), AsrError> {
    let out_of_range = |what: &str, value: usize| AsrError::provider(format!("the model config's {what} ({value}) is out of range"));
    if !matches!(config.num_mel_bins, 80 | 128) {
        return Err(out_of_range("mel bins", config.num_mel_bins));
    }
    if config.num_mel_bins.checked_mul(N_BINS).is_none() {
        return Err(out_of_range("mel bins", config.num_mel_bins));
    }
    if config.vocab_size == 0 || config.vocab_size > 60_000 {
        return Err(out_of_range("vocabulary size", config.vocab_size));
    }
    if config.max_target_positions == 0 || config.max_target_positions > 1_024 {
        return Err(out_of_range("context length", config.max_target_positions));
    }
    if config.max_source_positions == 0 || config.max_source_positions > 3_000 {
        return Err(out_of_range("audio context length", config.max_source_positions));
    }
    if config.d_model == 0 || config.d_model > 2_048 {
        return Err(out_of_range("model width", config.d_model));
    }
    for (what, heads) in [("encoder heads", config.encoder_attention_heads), ("decoder heads", config.decoder_attention_heads)] {
        if heads == 0 || heads > 64 || !config.d_model.is_multiple_of(heads) {
            return Err(out_of_range(what, heads));
        }
    }
    for (what, layers) in [("encoder layers", config.encoder_layers), ("decoder layers", config.decoder_layers)] {
        if layers == 0 || layers > 64 {
            return Err(out_of_range(what, layers));
        }
    }
    if config.suppress_tokens.iter().any(|token| *token as usize >= config.vocab_size) {
        return Err(AsrError::provider("the model config suppresses a token the vocabulary does not have"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_exactly_thirty_seconds_and_hostile_samples_are_clamped() {
        assert_eq!(window(&[0.5; 100]).len(), N_SAMPLES);
        let mut long = vec![0.25f32; N_SAMPLES + 10];
        for sample in &mut long[..10] {
            *sample = -0.25;
        }
        let windowed = window(&long);
        assert_eq!(windowed.len(), N_SAMPLES);
        assert!(windowed.iter().all(|sample| (*sample - 0.25).abs() < 1e-9), "the last 30 seconds are kept, not the discarded first samples");
        let hostile = [f32::NAN, f32::INFINITY, -4.0, 0.5];
        assert_eq!(&window(&hostile)[..4], &[0.0, 1.0, -1.0, 0.5]);
    }

    /// The front end is the one Whisper was trained with: a frame is centred on its time, so a
    /// click at sample `t` peaks in frame `t / HOP`. candle-transformers' `pcm_to_mel` (this
    /// engine's front end before it shared the transcriber's) starts frame `i` at sample
    /// `i · HOP`, which puts the same click a frame and a quarter early.
    #[test]
    fn a_click_peaks_in_the_frame_centred_on_it() {
        let mut pcm = vec![0.0f32; N_SAMPLES];
        let at = 10 * TARGET_RATE as usize + 3 * HOP;
        pcm[at] = 1.0;
        let mel = features(&pcm, 80).expect("a full window has features");
        let energy: Vec<f32> = (0..N_FRAMES).map(|frame| (0..80).map(|band| mel[band * N_FRAMES + frame]).sum()).collect();
        let peak = energy.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(frame, _)| frame);
        assert_eq!(peak, Some(at / HOP));
        assert!(features(&pcm[..N_SAMPLES - 1], 80).is_err(), "a window short of 30 seconds is refused");
    }

    #[test]
    fn argmax_skips_non_finite_logits() {
        assert_eq!(argmax(&[f32::NAN, 0.1, 0.9, f32::NEG_INFINITY]), Some(2));
        assert_eq!(argmax(&[f32::NEG_INFINITY; 4]), None);
        assert_eq!(argmax(&[]), None);
    }

    fn tiny_config() -> Config {
        Config {
            num_mel_bins: 80,
            max_source_positions: 1_500,
            d_model: 384,
            encoder_attention_heads: 6,
            encoder_layers: 4,
            vocab_size: 51_865,
            max_target_positions: 448,
            decoder_attention_heads: 6,
            decoder_layers: 4,
            suppress_tokens: vec![],
        }
    }

    #[test]
    fn hostile_config_dimensions_are_refused_before_allocation() {
        assert!(validate_config(&tiny_config()).is_ok());
        type Change = (&'static str, fn(&mut Config));
        let cases: Vec<Change> = vec![
            ("mel bins", |config| config.num_mel_bins = usize::MAX),
            ("vocabulary size", |config| config.vocab_size = usize::MAX),
            ("context length", |config| config.max_target_positions = usize::MAX),
            ("audio context length", |config| config.max_source_positions = 0),
            ("model width", |config| config.d_model = 0),
            ("encoder heads", |config| config.encoder_attention_heads = 0),
            ("decoder heads", |config| config.decoder_attention_heads = 5),
            ("encoder layers", |config| config.encoder_layers = usize::MAX),
            ("decoder layers", |config| config.decoder_layers = 65),
        ];
        for (what, change) in cases {
            let mut config = tiny_config();
            change(&mut config);
            assert!(validate_config(&config).is_err(), "{what} was accepted");
        }
        let mut config = tiny_config();
        config.suppress_tokens = vec![u32::MAX];
        assert!(validate_config(&config).is_err(), "a suppressed token outside the vocabulary was accepted");
    }

    #[test]
    fn an_english_only_model_is_not_asked_for_a_language_or_a_task() {
        let engine = |vocab_size| {
            let cfg = Config {
                d_model: 2,
                encoder_layers: 1,
                encoder_attention_heads: 1,
                decoder_layers: 1,
                decoder_attention_heads: 1,
                vocab_size,
                ..tiny_config()
            };
            // The published English-only tokenizers name the language and task tokens too.
            let names =
                ["<|endoftext|>", "<|startoftranscript|>", "<|en|>", "<|ru|>", "<|translate|>", "<|transcribe|>", "<|notimestamps|>", "<|0.00|>"];
            let added: Vec<_> = (0u32..).zip(names).map(|(id, content)| serde_json::json!({"id": id, "content": content})).collect();
            let tokenizer = serde_json::json!({"model": {"vocab": {}}, "added_tokens": added}).to_string();
            WhisperEngine {
                model: Model::zeros(cfg).expect("model"),
                tokenizer: Tokenizer::from_json(&tokenizer).expect("tokenizer"),
                eot: 0,
                sot: 1,
                transcribe: 5,
                no_ts: 6,
                no_speech: Vec::new(),
                suppress: Vec::new(),
                timestamp_begin: 7,
                languages: vec![("en".into(), 2), ("ru".into(), 3)],
            }
        };
        let features = Tensor::zeros((1, 4, 2), DType::F32, &Device::Cpu).expect("features");
        let mut english = engine(51_864);
        assert_eq!(english.prompt(&features, None), Ok(vec![1, 6]));
        assert_eq!(english.prompt(&features, Some("en")), Ok(vec![1, 6]));
        assert!(english.prompt(&features, Some("ru")).is_err(), "it would write English nonsense");
        assert_eq!(engine(51_865).prompt(&features, Some("ru")), Ok(vec![1, 3, 5, 6]));
    }

    #[test]
    fn a_damaged_user_folder_is_refused_before_its_weights_are_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        let load = || WhisperEngine::load_folder(dir.path()).err().map(|error| error.to_string()).unwrap_or_default();
        assert!(load().contains("config.json"), "the missing file is named: {}", load());
        for name in ["config.json", "tokenizer.json"] {
            std::fs::write(dir.path().join(name), "{}").expect("write");
        }
        // There are no weights: reading them first would report that instead.
        assert!(load().contains("config is damaged"), "{}", load());
    }

    #[test]
    fn a_read_is_bounded_by_the_manifest_size() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("weights.bin");
        std::fs::write(&file, b"0123456789").expect("write");
        assert_eq!(bounded_read(&file, 10).map(|bytes| bytes.len()), Ok(10));
        assert!(bounded_read(&file, 9).is_err(), "a file past the limit is refused");
        assert!(bounded_read(&file, 0).is_err(), "a file with no manifest entry is refused");
        assert!(bounded_read(&dir.path().join("missing"), 10).is_err());
        assert!(bounded_read(dir.path(), 10).is_err(), "a directory is not a file");
    }

    #[test]
    fn a_decoded_line_starts_where_the_retained_window_does() {
        assert_eq!(window_start(20.0), 0.0, "a stream shorter than the window starts at zero");
        assert_eq!(window_start(30.0), 0.0);
        assert_eq!(window_start(60.0), 30.0);
        assert_eq!(window_start(61.5), 31.5);
        assert_eq!(window_start(f64::NAN), 0.0);
    }

    #[test]
    fn assets_are_verified_from_the_exact_bytes_that_are_parsed() {
        use crate::manifest::ModelFile;
        let dir = tempfile::tempdir().expect("tempdir");
        let body = b"weights";
        let manifest = ModelManifest {
            id: "test-model".into(),
            name: "Test".into(),
            repo: "owner/test".into(),
            revision: "1".into(),
            license: "MIT".into(),
            source_url: "https://huggingface.co/owner/test".into(),
            files: vec![ModelFile {
                name: "model.bin".into(),
                bytes: body.len() as u64,
                sha256: sha256_hex(body),
                url: "https://huggingface.co/owner/test/model.bin".into(),
            }],
        };
        std::fs::write(dir.path().join("model.bin"), body).expect("write");
        let mut assets = verified_assets(dir.path(), &manifest).expect("verified assets");
        assert_eq!(asset(&mut assets, "model.bin"), Ok(body.to_vec()));
        assert!(asset(&mut assets, "model.bin").is_err(), "each asset is handed over once");
        std::fs::write(dir.path().join("model.bin"), b"WEIGHTS").expect("write");
        assert!(verified_assets(dir.path(), &manifest).is_err(), "a replaced file is refused");
        std::fs::remove_file(dir.path().join("model.bin")).expect("remove");
        assert!(verified_assets(dir.path(), &manifest).is_err(), "a missing file is refused");
    }

    /// A model directory whose files verify against a manifest written for them.
    fn model_dir(files: &[(&str, &[u8])]) -> (tempfile::TempDir, ModelManifest) {
        use crate::manifest::ModelFile;
        let dir = tempfile::tempdir().expect("tempdir");
        let manifest = ModelManifest {
            id: "test-model".into(),
            name: "Test".into(),
            repo: "owner/test".into(),
            revision: "1".into(),
            license: "MIT".into(),
            source_url: "https://huggingface.co/owner/test".into(),
            files: files
                .iter()
                .map(|(name, body)| {
                    std::fs::write(dir.path().join(name), body).expect("write");
                    ModelFile {
                        name: (*name).into(),
                        bytes: body.len() as u64,
                        sha256: sha256_hex(body),
                        url: format!("https://huggingface.co/owner/test/{name}"),
                    }
                })
                .collect(),
        };
        (dir, manifest)
    }

    #[test]
    fn a_tokenizer_from_a_bigger_model_is_refused_before_the_weights() {
        let mut config = serde_json::json!({
            "num_mel_bins": 80, "max_source_positions": 1_500, "d_model": 384, "encoder_attention_heads": 6, "encoder_layers": 4,
            "vocab_size": 51_865, "max_target_positions": 448, "decoder_attention_heads": 6, "decoder_layers": 4
        });
        let tokenizer = br#"{"model":{"vocab":{"a":0}},"added_tokens":[
            {"id":50257,"content":"<|endoftext|>"},{"id":50258,"content":"<|startoftranscript|>"},{"id":50259,"content":"<|en|>"},
            {"id":50359,"content":"<|transcribe|>"},{"id":50363,"content":"<|notimestamps|>"},{"id":50364,"content":"<|0.00|>"}]}"#;
        let load = |config: &serde_json::Value| {
            let config = config.to_string();
            let (dir, manifest) =
                model_dir(&[("config.json", config.as_bytes()), ("tokenizer.json", tokenizer), ("model.safetensors", b"not safetensors")]);
            WhisperEngine::load_manifest(dir.path(), &manifest).err().map(|error| error.to_string()).unwrap_or_default()
        };
        assert!(load(&config).contains("could not be built"), "a matching tokenizer gets as far as the weights");
        config["vocab_size"] = 1_000.into();
        assert!(load(&config).contains("vocabulary"), "{}", load(&config));
    }

    #[test]
    fn a_tokenizer_without_timestamps_is_refused() {
        let config = br#"{"num_mel_bins":80,"max_source_positions":1500,"d_model":384,"encoder_attention_heads":6,"encoder_layers":4,
            "vocab_size":51865,"max_target_positions":448,"decoder_attention_heads":6,"decoder_layers":4}"#;
        let tokenizer = br#"{"model":{"vocab":{"a":0}},"added_tokens":[
            {"id":50257,"content":"<|endoftext|>"},{"id":50258,"content":"<|startoftranscript|>"},{"id":50259,"content":"<|en|>"},
            {"id":50359,"content":"<|transcribe|>"},{"id":50363,"content":"<|notimestamps|>"}]}"#;
        let (dir, manifest) = model_dir(&[("config.json", config), ("tokenizer.json", tokenizer), ("model.safetensors", b"not safetensors")]);
        let error = WhisperEngine::load_manifest(dir.path(), &manifest).err().map(|error| error.to_string()).unwrap_or_default();
        assert!(error.contains("cannot read the tokenizer") && error.contains("<|0.00|>"), "{error}");
    }

    fn running(limits: Limits) -> WhisperRecognizer {
        let mut recognizer = WhisperRecognizer::new("nowhere", None, limits);
        recognizer.started = true;
        recognizer.status = Status::running(crate::WHISPER_TINY_ID, None);
        recognizer
    }

    #[test]
    fn an_empty_block_does_not_end_the_streams_rate() {
        let mut recognizer = running(Limits::default());
        recognizer.feed(&AudioBuffer::new(vec![0.25], 8_000, 1)).unwrap_or(());
        let before = recognizer.resampler.clone();
        assert!(recognizer.feed(&AudioBuffer::new(Vec::new(), TARGET_RATE, 1)).is_ok(), "an empty feed is accepted");
        assert_eq!(recognizer.resampler, before, "an empty block keeps the phase and the carried sample");
        assert_eq!(recognizer.resampler.from_rate(), 8_000);
    }

    #[test]
    fn a_rate_change_flushes_the_previous_stream_first() {
        let mut recognizer = running(Limits::default());
        recognizer.feed(&AudioBuffer::new(vec![0.25], 8_000, 1)).expect("the 8 kHz block is accepted");
        recognizer.feed(&AudioBuffer::new(vec![0.5], TARGET_RATE, 1)).expect("the 16 kHz block is accepted");
        assert_eq!(recognizer.resampler.from_rate(), TARGET_RATE);
        assert_eq!(recognizer.buffer, vec![0.25, 0.25, 0.5], "the 8 kHz stream's two samples are kept, then the 16 kHz one");
    }

    #[test]
    fn a_block_past_the_audio_cap_leaves_the_resampler_untouched() {
        let mut recognizer = running(Limits { max_samples: 2, ..Limits::default() });
        recognizer.feed(&AudioBuffer::new(vec![0.25], 8_000, 1)).unwrap_or(());
        let before = recognizer.resampler.clone();
        let too_much = AudioBuffer::new(vec![0.75, 0.75], 8_000, 1);
        assert!(matches!(recognizer.feed(&too_much), Err(AsrError::Audio(AudioError::TooManySamples { .. }))));
        assert_eq!(recognizer.resampler, before, "a rejected block does not move the phase");
        assert!(recognizer.buffer.is_empty(), "and installs none of its samples");
        // A later finish flushes the accepted block, not the rejected one.
        assert!(matches!(recognizer.finish(), Err(AsrError::Provider(_))), "there is no model to decode with");
    }

    #[test]
    fn a_final_buffer_past_the_audio_cap_is_refused_before_inference() {
        let mut recognizer = running(Limits { max_samples: 4, ..Limits::default() });
        recognizer.buffer = vec![0.0; 5];
        assert!(matches!(recognizer.finish(), Err(AsrError::Audio(AudioError::TooManySamples { samples: 5, max: 4 }))));
        assert_eq!(recognizer.status.state, State::Failed);
        assert!(!recognizer.started, "the over-cap session is released");
        assert!(recognizer.buffer.is_empty());
    }

    #[test]
    fn a_stream_that_fills_the_audio_cap_exactly_is_accepted() {
        let mut recognizer = running(Limits { max_samples: 4, ..Limits::default() });
        recognizer.feed(&AudioBuffer::new(vec![0.4, 0.4], 8_000, 1)).expect("four resampled samples fit the cap");
        assert!(matches!(recognizer.finish(), Err(AsrError::Provider(_))), "the cap is not what refuses this stream");
    }

    #[test]
    fn the_audio_cap_never_exceeds_the_module_hard_cap() {
        let recognizer = running(Limits { max_samples: MAX_SAMPLES + 10, ..Limits::default() });
        assert!(recognizer.check_samples(MAX_SAMPLES).is_ok(), "a total exactly at the hard cap is valid");
        assert!(matches!(recognizer.check_samples(MAX_SAMPLES + 1), Err(AsrError::Audio(AudioError::TooManySamples { max: MAX_SAMPLES, .. }))));
    }

    #[test]
    fn the_no_speech_probability_reads_the_unmasked_distribution() {
        let mut row = vec![0.0f32; 8];
        row[3] = 10.0;
        assert!(no_speech_probability(&row, &[3]) > 0.99, "a dominant no-speech logit is near certainty");
        assert!(no_speech_probability(&row, &[4]) < 0.01, "a masked token is near zero");
        assert_eq!(no_speech_probability(&row, &[]), 0.0);
        assert_eq!(no_speech_probability(&[f32::NAN; 4], &[1]), 0.0, "a row with no usable logits has no probability");
    }

    #[test]
    fn a_silent_window_earns_no_final_line() {
        assert_eq!(final_line_for(1.0, "   ".into()), None, "an empty transcript is silence");
        assert_eq!(final_line_for(0.0, "hello".into()), None, "a window with no samples reports nothing");
        assert_eq!(final_line_for(60.0, " hello ".into()), Some(Segment::final_line(30.0, 60.0, "hello")));
        assert_eq!(final_line_for(20.0, "hello".into()), Some(Segment::final_line(0.0, 20.0, "hello")));
    }

    #[test]
    fn alternating_rates_into_sixteen_kilohertz_keep_the_clock() {
        let mut recognizer = running(Limits::default());
        let mut accepted = 0.0;
        for _ in 0..16_000 {
            recognizer.feed(&AudioBuffer::new(vec![0.1], 32_000, 1)).expect("the 32 kHz frame is accepted");
            recognizer.feed(&AudioBuffer::new(vec![0.1], TARGET_RATE, 1)).expect("the 16 kHz frame is accepted");
            accepted += 1.0 / 32_000.0 + 1.0 / f64::from(TARGET_RATE);
        }
        let reported = recognizer.buffer.len() as f64 / f64::from(TARGET_RATE);
        assert!((reported - accepted).abs() < 0.001, "the clock ({reported} s) follows the accepted audio ({accepted} s)");
    }

    #[test]
    fn alternating_rates_keep_the_stream_clock() {
        let mut recognizer = running(Limits::default());
        let mut accepted = 0.0;
        for _ in 0..16_000 {
            recognizer.feed(&AudioBuffer::new(vec![0.1], 48_000, 1)).expect("the 48 kHz frame is accepted");
            recognizer.feed(&AudioBuffer::new(vec![0.1], 32_000, 1)).expect("the 32 kHz frame is accepted");
            accepted += 1.0 / 48_000.0 + 1.0 / 32_000.0;
        }
        let reported = recognizer.buffer.len() as f64 / f64::from(TARGET_RATE);
        assert!((reported - accepted).abs() < 0.001, "the clock ({reported} s) follows the accepted audio ({accepted} s)");
    }

    #[test]
    fn a_zero_segment_cap_is_refused_before_any_inference() {
        let mut recognizer = WhisperRecognizer::new("nowhere", None, Limits { max_segments: 0, ..Limits::default() });
        recognizer.started = true;
        recognizer.buffer = vec![0.0; TARGET_RATE as usize];
        assert_eq!(recognizer.decode_last_window(), Err(AsrError::SegmentLimit { max: 0 }));
        assert_eq!(recognizer.status.state, State::Failed);
        assert!(recognizer.poll().is_empty(), "a refused cap emits nothing");
    }

    #[test]
    fn a_failed_finish_releases_the_session_and_keeps_the_failure() {
        let mut recognizer = WhisperRecognizer::new("nowhere", None, Limits::default());
        recognizer.started = true;
        recognizer.buffer = vec![0.0; TARGET_RATE as usize];
        assert!(recognizer.finish().is_err(), "there is no model to decode with");
        assert!(!recognizer.started, "the session is over");
        assert!(recognizer.buffer.is_empty(), "the audio is released");
        assert!(recognizer.engine.is_none(), "the model is released");
        assert_eq!(recognizer.status.state, State::Failed);
        assert!(recognizer.finish().is_ok(), "a second finish has nothing left to decode");
        assert_eq!(recognizer.status.state, State::Failed, "and does not report the failure as stopped");
    }

    #[test]
    fn a_recognizer_that_never_started_refuses_audio() {
        let mut recognizer = WhisperRecognizer::new("nowhere", None, Limits::default());
        let audio = AudioBuffer::new(vec![0.0; TARGET_RATE as usize], TARGET_RATE, 1);
        assert_eq!(recognizer.feed(&audio), Err(AsrError::NotRunning));
        assert!(recognizer.poll().is_empty());
        assert_eq!(recognizer.status().state, State::Idle);
    }
}
