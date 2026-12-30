//! Whisper speech recognition in pure Rust (candle, CPU).
//!
//! Transcription follows the procedure described with the model (sequential 30-second windows):
//!
//! 1. The whole clip's log-mel spectrogram is computed once ([`crate::transcribe::mel`]), padded with 30 s of
//!    silence. A window of 3000 frames starting at `seek` is encoded.
//! 2. **Language**: unless given, the first window's decoder logits after `<|startoftranscript|>`
//!    are compared over the language tokens and the most likely language is used.
//! 3. **Decoding** is greedy with timestamp tokens: the first token must be a timestamp (≤ 1 s),
//!    timestamps come in pairs and never go backwards, timestamps win whenever their summed
//!    probability beats the best text token, and special tokens are suppressed. Windows whose
//!    `<|nospeech|>` probability exceeds 0.6 while the text is improbable are skipped. A loop
//!    guard stops a window that keeps repeating itself.
//! 4. `seek` advances to the last complete timestamp pair (or the whole window).
//! 5. **Word timestamps**: the window's text tokens are run once more through the decoder
//!    (`<|notimestamps|>` prompt) and the cross-attention logits of the model's alignment heads
//!    (`generation_config.json`; default: every head of the second half of the decoder) are
//!    softmaxed over the window's audio frames, standardised per token, median-filtered (width 7)
//!    and averaged; dynamic time warping through the negated matrix gives each token's start frame
//!    (20 ms resolution). Tokens are grouped into words at spaces, punctuation joins its word.
//!
//! 6. Word bounds are tightened against the audio ([`crate::transcribe::vad`]): a pause inside a word's span
//!    ends the word (the alignment puts a start after a pause late, so the span holds the pause
//!    and the next word's beginning), then silence at the edges is trimmed. Pauses stay pauses.
//!
//! Optional speaker labelling runs afterwards ([`crate::transcribe::diarize`]).

mod align;
pub(crate) mod model;
pub mod tokenizer;

use std::path::Path;
use std::sync::Mutex;

use crate::transcribe::{Transcript, Word};
use candle_core::Tensor;

use crate::transcribe::{Options, ProgressFn, SpeechError, Transcriber, sample_tick};
use model::{Config, Model};
use tokenizer::Tokenizer;

/// Mel frames per window (30 s).
const N_FRAMES: usize = 3000;
/// Mel frames per timestamp step (0.02 s).
const FRAMES_PER_TS: usize = 2;
const SAMPLES_PER_FRAME: usize = crate::transcribe::mel::HOP;
const SAMPLE_RATE_USIZE: usize = crate::transcribe::SAMPLE_RATE as usize;
const MAX_TOKENS: usize = 224;
/// More than the total alignment heads in any published Whisper architecture.
const MAX_ALIGNMENT_HEADS: usize = 4_096;

fn reserve_audio_buffer(samples: usize, padding: usize) -> Result<Vec<f32>, SpeechError> {
    let capacity = samples.checked_add(padding).ok_or_else(|| SpeechError::Model("audio is too large to analyse".into()))?;
    let mut audio = Vec::new();
    audio
        .try_reserve_exact(capacity)
        .map_err(|error| SpeechError::Model(format!("not enough memory to analyse {} min of audio: {error}", samples / SAMPLE_RATE_USIZE / 60)))?;
    Ok(audio)
}

fn merr(e: candle_core::Error) -> SpeechError {
    SpeechError::Model(e.to_string())
}

/// Maximum BPE prompt tokens prepended via `<|startofprev|>`.
const MAX_PROMPT_TOKENS: usize = 180;
/// Poll cancellation every N decoded tokens so Cancel responds well under 50 ms.
const CANCEL_POLL_TOKENS: usize = 4;
/// Disfluency-priming prompt that keeps Whisper in verbatim mode so spoken fillers survive
/// decoding instead of being silently cleaned up.
const DISFLUENCY_PROMPT: &str = "Umm, uh, ah, er, erm, hmm, like, you know, I mean.";

pub struct Whisper {
    id: String,
    model: Mutex<Model>,
    tok: Tokenizer,
    alignment_heads: Vec<(usize, usize)>,
    suppress: Vec<u32>,
    begin_suppress: Vec<u32>,
    filler_tokens: Vec<u32>,
    compute_status: crate::ComputeStatus,
}

impl Whisper {
    /// Load catalogue model `id` from its directory using automatic GPU/CPU selection.
    pub fn load(dir: &Path, id: &str) -> Result<Self, SpeechError> {
        Self::load_on_device(dir, id, crate::ComputeDevice::Auto)
    }

    /// Load catalogue model `id` from its directory (`config.json`, `generation_config.json`,
    /// `tokenizer.json`, `model.safetensors`) onto `requested` compute device (falling back to CPU
    /// automatically when GPU is unavailable).
    ///
    /// Each file is read once, its size and SHA-256 are checked against the catalogue entry, and
    /// those same bytes are parsed, so a file replaced after the check cannot be loaded unchecked.
    /// The dimensions in `config.json` are checked before they size the network, as the streaming
    /// engine checks them. A missing or mismatched file is [`SpeechError::NotInstalled`].
    pub fn load_on_device(dir: &Path, id: &str, requested: crate::ComputeDevice) -> Result<Self, SpeechError> {
        let info = super::models::find(id).ok_or_else(|| SpeechError::UnknownModel(id.into()))?;
        let mut files = crate::candle_backend::verified_assets(dir, &info.manifest()).map_err(|_| SpeechError::NotInstalled(id.into()))?;
        let mut read = |n: &str| crate::candle_backend::asset(&mut files, n).map_err(|e| SpeechError::Model(e.to_string()));
        let cfg: Config = serde_json::from_slice(&read("config.json")?).map_err(|e| SpeechError::Model(format!("config.json: {e}")))?;
        crate::candle_backend::validate_config(&cfg).map_err(|e| SpeechError::Model(e.to_string()))?;
        let gen_cfg: serde_json::Value = serde_json::from_slice(&read("generation_config.json")?).unwrap_or_default();
        let tok = Tokenizer::from_json(&String::from_utf8_lossy(&read("tokenizer.json")?))?;
        check_vocab(&tok, cfg.vocab_size)?;
        let weights = read("model.safetensors")?;
        let alignment_heads = alignment_heads(&cfg, &gen_cfg)?;
        let mut suppress: Vec<u32> =
            gen_cfg["suppress_tokens"].as_array().map(|a| a.iter().filter_map(|x| x.as_u64().map(|v| v as u32)).collect()).unwrap_or_default();
        suppress.extend(tok.non_text_specials());
        suppress.sort_unstable();
        suppress.dedup();
        let begin_suppress = gen_cfg["begin_suppress_tokens"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_u64().map(|v| v as u32)).collect())
            .unwrap_or_else(|| vec![220, tok.eot]);
        let filler_tokens = tok.filler_token_ids();
        let (device, mut compute_status) = crate::compute::resolve_device(requested);
        let dtype = crate::compute::preferred_dtype(&device);
        let tried_gpu = !device.is_cpu();
        let model = match Model::load_on_device(cfg.clone(), weights, device, dtype) {
            Ok(model) => model,
            Err(gpu_err) if requested == crate::ComputeDevice::Auto && tried_gpu => {
                // Re-read verified weights after partial GPU allocations are dropped, avoiding a
                // second full-size RAM copy on the normal success path.
                let mut retry_files =
                    crate::candle_backend::verified_assets(dir, &info.manifest()).map_err(|_| SpeechError::NotInstalled(id.into()))?;
                let retry_weights =
                    crate::candle_backend::asset(&mut retry_files, "model.safetensors").map_err(|e| SpeechError::Model(e.to_string()))?;
                compute_status.active = crate::ComputeBackend::Cpu;
                compute_status.device_label = "CPU".into();
                compute_status.fallback_reason = Some(format!("GPU model load failed: {gpu_err}"));
                Model::load_on_device(cfg, retry_weights, candle_core::Device::Cpu, candle_core::DType::F32).map_err(merr)?
            }
            Err(err) => return Err(merr(err)),
        };
        Ok(Self { id: id.to_string(), model: Mutex::new(model), tok, alignment_heads, suppress, begin_suppress, filler_tokens, compute_status })
    }

    /// Which compute backend (CPU, CUDA GPU, Metal GPU) this loaded model is executing on.
    pub fn compute_status(&self) -> &crate::ComputeStatus {
        &self.compute_status
    }

    pub fn languages(&self) -> Vec<String> {
        self.tok.languages.iter().map(|l| l.0.clone()).collect()
    }

    fn window(mel: &[f32], n_mels: usize, frames: usize, seek: usize, range_end: usize, pad_value: f32) -> Vec<f32> {
        let mut w = vec![pad_value; n_mels * N_FRAMES];
        let end = (seek + N_FRAMES).min(range_end).min(frames);
        if seek < end {
            for m in 0..n_mels {
                w[m * N_FRAMES..m * N_FRAMES + end - seek].copy_from_slice(&mel[m * frames + seek..m * frames + end]);
            }
        }
        w
    }

    fn detect_language(&self, m: &mut Model, xa: &Tensor) -> Result<String, SpeechError> {
        m.decoder.reset();
        let (logits, _) = m.decoder.forward(&[self.tok.sot], xa, false, None).map_err(merr)?;
        let l = Model::last_logits(&logits).map_err(merr)?;
        let best = self.tok.languages.iter().max_by(|a, b| l[a.1 as usize].total_cmp(&l[b.1 as usize])).map(|x| x.0.clone());
        Ok(best.unwrap_or_else(|| "en".into()))
    }

    /// Build the decoder prompt tokens for a window, including optional `<|startofprev|>` custom
    /// vocabulary / filler-preservation conditioning, and return `(prompt, sot_index)`.
    fn build_prompt(&self, language: Option<&str>, opts: &Options) -> (Vec<u32>, usize) {
        let mut prompt = Vec::new();
        let text_prompt = compose_initial_prompt(opts.initial_prompt.as_deref(), opts.preserve_fillers);
        if !text_prompt.is_empty()
            && let Some(sop) = self.tok.start_of_prev
        {
            let encoded = self.tok.encode(&text_prompt, MAX_PROMPT_TOKENS);
            if !encoded.is_empty() {
                prompt.push(sop);
                prompt.extend(encoded);
            }
        }
        let sot_index = prompt.len();
        prompt.push(self.tok.sot);
        if self.tok.multilingual() {
            let lang = language.unwrap_or("en");
            prompt.push(self.tok.language_token(lang).unwrap_or(self.tok.sot + 1));
            prompt.push(self.tok.transcribe);
        }
        (prompt, sot_index)
    }

    /// Apply the timestamp rules and suppression to `logits` for the next token after `seq`
    /// (sampled tokens of this window, prompt excluded).
    fn constrain(&self, logits: &mut [f32], seq: &[u32], max_ts: Option<u32>, preserve_fillers: bool) {
        let tb = self.tok.timestamp_begin as usize;
        let ninf = f32::NEG_INFINITY;
        for &s in &self.suppress {
            if preserve_fillers && self.filler_tokens.binary_search(&s).is_ok() {
                continue;
            }
            if let Some(v) = logits.get_mut(s as usize) {
                *v = ninf;
            }
        }
        if seq.is_empty() {
            for &s in &self.begin_suppress {
                if preserve_fillers && self.filler_tokens.binary_search(&s).is_ok() {
                    continue;
                }
                if let Some(v) = logits.get_mut(s as usize) {
                    *v = ninf;
                }
            }
        }
        let last_ts = seq.last().is_some_and(|&t| self.tok.is_timestamp(t));
        let penult_ts = seq.len() < 2 || self.tok.is_timestamp(seq[seq.len() - 2]);
        if last_ts {
            if penult_ts {
                logits[tb..].iter_mut().for_each(|v| *v = ninf);
            } else {
                logits[..self.tok.eot as usize].iter_mut().for_each(|v| *v = ninf);
            }
        }
        if let Some(&last) = seq.iter().rev().find(|&&t| self.tok.is_timestamp(t)) {
            let lim = (if last_ts && !penult_ts { last } else { last + 1 } as usize).min(logits.len());
            logits[tb..lim].iter_mut().for_each(|v| *v = ninf);
        }
        if seq.is_empty() {
            logits[..tb].iter_mut().for_each(|v| *v = ninf);
            if let Some(m) = max_ts {
                let cut = (tb + m as usize + 1).min(logits.len());
                logits[cut..].iter_mut().for_each(|v| *v = ninf);
            }
        }
        // timestamps win when their total probability beats every text token
        let max = logits.iter().copied().fold(ninf, f32::max);
        if max.is_finite() {
            let lse = |s: &[f32]| -> f32 {
                let m = s.iter().copied().fold(ninf, f32::max);
                if !m.is_finite() {
                    return ninf;
                }
                m + s.iter().map(|v| (v - m).exp()).sum::<f32>().ln()
            };
            let ts = lse(&logits[tb..]);
            let best_text = logits[..tb].iter().copied().fold(ninf, f32::max);
            if ts > best_text {
                logits[..tb].iter_mut().for_each(|v| *v = ninf);
            }
        }
    }

    /// Greedy decode of one window. Returns sampled tokens (no prompt, no end-of-text), the mean
    /// log-probability and the no-speech probability. Polls `progress` every
    /// [`CANCEL_POLL_TOKENS`] tokens so cancellation responds promptly.
    fn decode_window(
        &self,
        m: &mut Model,
        xa: &Tensor,
        params: &DecodeWindowParams<'_>,
        progress: ProgressFn,
    ) -> Result<(Vec<u32>, f32, f32), SpeechError> {
        m.decoder.reset();
        let mut seq: Vec<u32> = Vec::new();
        let (logits, _) = m.decoder.forward(params.prompt, xa, true, None).map_err(merr)?;
        // no-speech probability from the `<|startoftranscript|>` position
        let first = logits
            .get(0)
            .and_then(|l| l.get(params.sot_index))
            .and_then(|l| l.to_dtype(candle_core::DType::F32))
            .and_then(|l| l.to_vec1::<f32>())
            .map_err(merr)?;
        let no_speech = self.tok.no_speech.map(|ns| softmax_at(&first, ns as usize)).unwrap_or(0.0);
        let mut cur = Model::last_logits(&logits).map_err(merr)?;
        let mut sum_lp = 0f32;
        let max_steps = MAX_TOKENS.min(m.cfg.max_target_positions.saturating_sub(params.prompt.len()));
        for step in 0..max_steps {
            if step % CANCEL_POLL_TOKENS == 0 && !progress(params.frac, &format!("Transcribing {:.0}%", params.frac * 100.0)) {
                return Err(SpeechError::Cancelled);
            }
            let lp = log_softmax(&cur);
            self.constrain(&mut cur, &seq, Some(50), params.preserve_fillers);
            let next = argmax(&cur);
            sum_lp += lp[next as usize];
            if next == self.tok.eot {
                break;
            }
            seq.push(next);
            if repeating(&seq, self.tok.timestamp_begin) {
                break;
            }
            let (logits, _) = m.decoder.forward(&[next], xa, true, None).map_err(merr)?;
            cur = Model::last_logits(&logits).map_err(merr)?;
        }
        let avg = sum_lp / (seq.len() + 1) as f32;
        Ok((seq, avg, no_speech))
    }
}

struct DecodeWindowParams<'a> {
    prompt: &'a [u32],
    sot_index: usize,
    preserve_fillers: bool,
    frac: f32,
}

/// Combine optional user custom-vocabulary/initial prompt with the disfluency-preservation hint.
pub(crate) fn compose_initial_prompt(user_prompt: Option<&str>, preserve_fillers: bool) -> String {
    let custom = user_prompt.map(str::trim).filter(|s| !s.is_empty());
    match (preserve_fillers, custom) {
        (true, Some(u)) => format!("{DISFLUENCY_PROMPT} {u}"),
        (true, None) => DISFLUENCY_PROMPT.to_string(),
        (false, Some(u)) => u.to_string(),
        (false, None) => String::new(),
    }
}

fn alignment_heads(cfg: &Config, generation: &serde_json::Value) -> Result<Vec<(usize, usize)>, SpeechError> {
    let bad = |message: &str| SpeechError::Model(format!("generation_config.json: {message}"));
    if let Some(values) = generation["alignment_heads"].as_array().filter(|values| !values.is_empty()) {
        if values.len() > MAX_ALIGNMENT_HEADS {
            return Err(bad("too many alignment heads"));
        }
        return values
            .iter()
            .map(|pair| {
                let layer = pair
                    .get(0)
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| bad("invalid alignment head"))?;
                let head = pair
                    .get(1)
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| bad("invalid alignment head"))?;
                if layer >= cfg.decoder_layers || head >= cfg.decoder_attention_heads {
                    return Err(bad("alignment head is outside the decoder architecture"));
                }
                Ok((layer, head))
            })
            .collect::<Result<Vec<_>, _>>()
            // Each head counts once: repeats would only multiply the alignment tensor (4,096 copies
            // of one head is gigabytes), and unique heads are bounded by the decoder's size.
            .map(|mut heads| {
                let mut seen = std::collections::HashSet::new();
                heads.retain(|head| seen.insert(*head));
                heads
            });
    }
    let first_layer = cfg.decoder_layers / 2;
    let count = cfg
        .decoder_layers
        .saturating_sub(first_layer)
        .checked_mul(cfg.decoder_attention_heads)
        .ok_or_else(|| bad("alignment-head count overflow"))?;
    if count > MAX_ALIGNMENT_HEADS {
        return Err(bad("alignment-head fallback is too large"));
    }
    Ok((first_layer..cfg.decoder_layers).flat_map(|layer| (0..cfg.decoder_attention_heads).map(move |head| (layer, head))).collect())
}

/// Where the next window starts, as `(advance, upto)`: the frames to move `seek` by, and how many
/// of the window's tokens hold the text that `advance` covers. An accepted window resumes after its
/// last complete segment (a pair of timestamps), so a segment cut off by the window's end is
/// decoded again from its start; one that ends on a single timestamp has no cut-off segment and is
/// consumed whole. A window rejected as no speech (`rejected`) is consumed whole too: decoding
/// part of it again could emit text from audio the rule just rejected.
fn next_window(tok: &Tokenizer, toks: &[u32], seg_frames: usize, rejected: bool) -> (usize, usize) {
    if rejected {
        return (seg_frames, toks.len());
    }
    let is_ts: Vec<bool> = toks.iter().map(|&t| tok.is_timestamp(t)).collect();
    let single_ending = is_ts.len() >= 2 && !is_ts[is_ts.len() - 2] && is_ts[is_ts.len() - 1];
    match (1..is_ts.len()).rev().find(|&i| is_ts[i] && is_ts[i - 1]) {
        Some(i) if !single_ending => (((toks[i - 1] - tok.timestamp_begin) as usize * FRAMES_PER_TS).clamp(1, seg_frames), i),
        _ => (seg_frames, toks.len()),
    }
}

/// Every control and language token the decoder indexes logits with must be inside the model's
/// vocabulary; a `tokenizer.json` from another model would otherwise panic on the first slice.
fn check_vocab(tok: &Tokenizer, vocab_size: usize) -> Result<(), SpeechError> {
    let controls =
        [Some(tok.eot), Some(tok.sot), Some(tok.transcribe), tok.translate, Some(tok.no_timestamps), tok.no_speech, Some(tok.timestamp_begin)];
    let languages = tok.languages.iter().map(|(_, id)| Some(*id));
    match controls.into_iter().chain(languages).flatten().find(|&id| id as usize >= vocab_size) {
        Some(id) => Err(SpeechError::Model(format!("tokenizer.json: token {id} is outside the model's vocabulary of {vocab_size}"))),
        None => Ok(()),
    }
}

fn softmax_at(x: &[f32], i: usize) -> f32 {
    let m = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let s: f32 = x.iter().map(|v| (v - m).exp()).sum();
    x.get(i).map(|v| (v - m).exp() / s).unwrap_or(0.0)
}

fn log_softmax(x: &[f32]) -> Vec<f32> {
    let m = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let lse = m + x.iter().map(|v| (v - m).exp()).sum::<f32>().ln();
    x.iter().map(|v| v - lse).collect()
}

fn argmax(x: &[f32]) -> u32 {
    let mut best = 0;
    for (i, v) in x.iter().enumerate() {
        if *v > x[best] {
            best = i;
        }
    }
    best as u32
}

/// The tail of `seq` (text tokens) repeats a short pattern many times: a decoding loop.
fn repeating(seq: &[u32], tb: u32) -> bool {
    let text: Vec<u32> = seq.iter().copied().filter(|&t| t < tb).collect();
    for n in 1..=8 {
        let reps = if n == 1 { 12 } else { 5 };
        if text.len() < n * reps {
            continue;
        }
        let tail = &text[text.len() - n * reps..];
        if (1..reps).all(|r| tail[r * n..(r + 1) * n] == tail[..n]) {
            return true;
        }
    }
    false
}

struct SegmentDecodeCtx<'a> {
    mel: &'a [f32],
    pad_value: f32,
    n_mels: usize,
    total_frames: usize,
    content_frames: usize,
    opts: &'a Options,
    trace: bool,
    clock: std::time::Instant,
}

/// Merge adjacent Silero VAD frame ranges into contiguous Whisper decode chunks up to `max_frames`
/// (29 s) whenever the silence gap between them is `<= max_gap_frames` (3 s). This avoids running
/// Whisper's 30 s encoder separately on every 3-second utterance while still skipping long silences.
fn pack_speech_ranges(ranges: Vec<std::ops::Range<usize>>, max_frames: usize, max_gap_frames: usize) -> Vec<std::ops::Range<usize>> {
    let mut packed: Vec<std::ops::Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if r.start >= r.end {
            continue;
        }
        if let Some(last) = packed.last_mut() {
            let gap = r.start.saturating_sub(last.end);
            let combined_len = r.end.saturating_sub(last.start);
            if gap <= max_gap_frames && combined_len <= max_frames {
                last.end = last.end.max(r.end);
                continue;
            }
        }
        packed.push(r);
    }
    packed
}

impl Whisper {
    fn decode_frame_range(
        &self,
        m: &mut Model,
        ctx: &SegmentDecodeCtx<'_>,
        range: std::ops::Range<usize>,
        language: &mut Option<String>,
        words: &mut Vec<Word>,
        progress: ProgressFn,
    ) -> Result<(), SpeechError> {
        let mut seek = range.start;
        while seek < range.end {
            let frac = seek as f32 / ctx.content_frames.max(1) as f32;
            if !progress(frac * 0.90, &format!("Transcribing {:.0}%", frac * 100.0)) {
                return Err(SpeechError::Cancelled);
            }
            let seg_frames = N_FRAMES.min(range.end - seek);
            let win = Self::window(ctx.mel, ctx.n_mels, ctx.total_frames, seek, range.end, ctx.pad_value);
            let x = Tensor::from_vec(win, (1, ctx.n_mels, N_FRAMES), &m.device).map_err(merr)?;
            let xa = m.encoder.forward(&x).map_err(merr)?;
            if ctx.trace {
                eprintln!("encode {:.3}s", ctx.clock.elapsed().as_secs_f64());
            }
            if self.tok.multilingual() && language.is_none() {
                *language = Some(self.detect_language(m, &xa)?);
            }
            let (prompt, sot_index) = self.build_prompt(language.as_deref(), ctx.opts);
            let params = DecodeWindowParams { prompt: &prompt, sot_index, preserve_fillers: ctx.opts.preserve_fillers, frac: frac * 0.90 };
            let (toks, avg_lp, no_speech) = self.decode_window(m, &xa, &params, progress)?;
            if ctx.trace {
                eprintln!("decode {} tokens {:.3}s", toks.len(), ctx.clock.elapsed().as_secs_f64());
            }
            let skip = no_speech > 0.6 && avg_lp < -1.0;
            let (advance, upto) = next_window(&self.tok, &toks, seg_frames, skip);
            let text: Vec<u32> = toks.iter().copied().filter(|&t| t < self.tok.eot).collect();
            if !skip && !text.is_empty() {
                let text: Vec<u32> = toks[..upto].iter().copied().filter(|&t| t < self.tok.eot).collect();
                // Alignment uses the `<|startoftranscript|> ... <|notimestamps|>` suffix (without `<|startofprev|>`).
                let mut aprompt = prompt[sot_index..].to_vec();
                aprompt.push(self.tok.no_timestamps);
                let times = align::align(m, &xa, &aprompt, &text, self.tok.eot, &self.alignment_heads, seg_frames).map_err(merr)?;
                let offset = seek * SAMPLES_PER_FRAME;
                let limit = (seek + advance) * SAMPLES_PER_FRAME;
                for (wtext, r) in tokenizer::group_words(&self.tok, &text) {
                    let (s, e) = (times[r.start].0, times[r.end - 1].1);
                    let a = (offset + s * SAMPLES_PER_FRAME).min(limit);
                    let b = (offset + e * SAMPLES_PER_FRAME).min(limit).max(a);
                    words.push(Word::new(wtext, sample_tick(a as i64), sample_tick(b as i64)));
                }
            }
            if ctx.trace {
                eprintln!("align {:.3}s", ctx.clock.elapsed().as_secs_f64());
            }
            seek += advance;
        }
        Ok(())
    }
}

struct SpeechRanges {
    ranges: Vec<std::ops::Range<usize>>,
    vad_probs: Option<Vec<f32>>,
}

/// Optional neural VAD pre-segmentation: returns speech frame ranges and raw chunk probabilities
/// when Silero VAD v5 is enabled and installed, or the full clip range otherwise.
fn detect_speech_ranges(audio: &[f32], content_frames: usize, opts: &Options, progress: ProgressFn) -> Result<SpeechRanges, SpeechError> {
    if opts.use_neural_vad
        && let Some(dir) = opts.models_dir.as_deref()
        && let Ok(vad) = super::vad_neural::SileroVad::load(dir, opts.device)
    {
        let probs = vad.probabilities(audio, progress)?;
        let segs = super::vad_neural::collect_speech_segments(&probs, audio.len(), super::vad_neural::CHUNK_SAMPLES, &Default::default());
        let ranges: Vec<std::ops::Range<usize>> = segs
            .into_iter()
            .filter_map(|s| {
                let a = (s.start / SAMPLES_PER_FRAME).min(content_frames);
                let b = s.end.div_ceil(SAMPLES_PER_FRAME).min(content_frames);
                (b > a).then_some(a..b)
            })
            .collect();
        let ranges = pack_speech_ranges(ranges, 2_900, 300);
        return Ok(SpeechRanges { ranges, vad_probs: Some(probs) });
    }
    let mut ranges = Vec::new();
    if content_frames > 0 {
        ranges.push(0..content_frames);
    }
    Ok(SpeechRanges { ranges, vad_probs: None })
}

/// Tighten word bounds via optional neural VAD probabilities, classical energy VAD, and forced
/// word alignment (Qwen3-ForcedAligner when installed + language-supported, else 5 ms acoustic
/// onset + zero-crossing aligner).
fn refine_word_bounds(audio: &[f32], vad_probs: Option<&[f32]>, t: &mut Transcript, opts: &Options, progress: ProgressFn) -> Result<(), SpeechError> {
    if let Some(probs) = vad_probs {
        super::vad_neural::tighten_words_with_probs(
            probs,
            super::vad_neural::CHUNK_SAMPLES,
            super::vad_neural::VadParams::default().silence_threshold,
            &mut t.words,
        );
    }
    crate::transcribe::vad::tighten_words(audio, &mut t.words);
    if opts.use_forced_aligner && !t.words.is_empty() {
        use super::forced_align::{AcousticOnsetAligner, ForcedAligner, Qwen3ForcedAligner};
        if let Some(dir) = opts.models_dir.as_deref()
            && let Ok(aligner) = Qwen3ForcedAligner::load(dir, opts.device)
            && aligner.supports_language(&t.language)
        {
            aligner.align(audio, &t.language, &mut t.words, progress)?;
        } else {
            AcousticOnsetAligner::default().align(audio, &t.language, &mut t.words, progress)?;
        }
    }
    Ok(())
}

impl Transcriber for Whisper {
    fn id(&self) -> String {
        self.id.clone()
    }

    fn transcribe(&self, audio: &[f32], opts: &Options, progress: ProgressFn) -> Result<Transcript, SpeechError> {
        let mut m = self.model.lock().unwrap_or_else(|e| e.into_inner());
        let n_mels = m.cfg.num_mel_bins;
        let content_frames = audio.len() / SAMPLES_PER_FRAME;
        if !progress(0.0, "Analysing audio") {
            return Err(SpeechError::Cancelled);
        }
        let SpeechRanges { ranges, vad_probs } = detect_speech_ranges(audio, content_frames, opts, progress)?;
        let padding = N_FRAMES * SAMPLES_PER_FRAME;
        let mut padded = reserve_audio_buffer(audio.len(), padding)?;
        padded.extend_from_slice(audio);
        padded.extend(std::iter::repeat_n(0.0, padding));
        let trace = std::env::var_os("CRAFT_ASR_TRACE").is_some();
        let clock = std::time::Instant::now();
        let (frames, mel) = crate::transcribe::mel::log_mel(&padded, n_mels).map_err(SpeechError::Model)?;
        drop(padded);
        if trace {
            eprintln!("mel {:.3}s", clock.elapsed().as_secs_f64());
        }
        let mut language = opts.language.clone().filter(|l| !l.is_empty() && l != "auto");
        if language.as_deref().is_some_and(|l| self.tok.multilingual() && self.tok.language_token(l).is_none()) {
            return Err(SpeechError::Model(format!("the model does not know the language `{}`", language.unwrap_or_default())));
        }
        let mut words: Vec<Word> = Vec::new();
        let pad_value = mel.iter().copied().filter(|v| v.is_finite()).fold(f32::INFINITY, f32::min);
        let pad_value = if pad_value.is_finite() { pad_value } else { -1.0 };
        let ctx = SegmentDecodeCtx { mel: &mel, pad_value, n_mels, total_frames: frames, content_frames, opts, trace, clock };
        for range in ranges {
            self.decode_frame_range(&mut m, &ctx, range, &mut language, &mut words, progress)?;
        }
        let mut t = Transcript { language: language.unwrap_or_else(|| "en".into()), source: self.id.clone(), speakers: Vec::new(), words };
        t.normalize();
        refine_word_bounds(audio, vad_probs.as_deref(), &mut t, opts, progress)?;
        if opts.diarize && !t.words.is_empty() {
            if !progress(0.96, "Labelling speakers") {
                return Err(SpeechError::Cancelled);
            }
            let p = crate::transcribe::diarize::Params { max_speakers: opts.max_speakers, ..Default::default() };
            let neural_done = if opts.use_neural_diarizer
                && let Some(dir) = opts.models_dir.as_deref()
                && let Ok(diarizer) = super::diarize_neural::EcapaDiarizer::load(dir, opts.device)
            {
                diarizer.diarize(audio, &mut t, &p, progress)?;
                true
            } else {
                false
            };
            if !neural_done {
                crate::transcribe::diarize::diarize_cancellable(audio, &mut t, &p, progress)?;
            }
        }
        if !progress(1.0, "Done") {
            return Err(SpeechError::Cancelled);
        }
        Ok(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_buffer_allocation_failures_are_reported() {
        assert!(matches!(reserve_audio_buffer(usize::MAX, 1), Err(SpeechError::Model(message)) if message.contains("too large")));
        assert!(
            matches!(reserve_audio_buffer(usize::MAX / 2, 0), Err(SpeechError::Model(message)) if message.contains("not enough memory to analyse"))
        );
    }

    fn config(layers: usize, heads: usize) -> Config {
        Config {
            num_mel_bins: 80,
            d_model: 384,
            encoder_layers: 4,
            encoder_attention_heads: 6,
            decoder_layers: layers,
            decoder_attention_heads: heads,
            max_source_positions: 1_500,
            max_target_positions: 448,
            vocab_size: 51_865,
            suppress_tokens: Vec::new(),
        }
    }

    fn tokenizer(language: u32, timestamp_begin: u32) -> Tokenizer {
        let json = format!(
            r#"{{"model":{{"vocab":{{"a":0}}}},"added_tokens":[
            {{"id":50257,"content":"<|endoftext|>"}},{{"id":50258,"content":"<|startoftranscript|>"}},
            {{"id":{language},"content":"<|en|>"}},{{"id":50359,"content":"<|transcribe|>"}},
            {{"id":50363,"content":"<|notimestamps|>"}},{{"id":{timestamp_begin},"content":"<|0.00|>"}}]}}"#
        );
        Tokenizer::from_json(&json).unwrap()
    }

    #[test]
    fn tokens_outside_the_vocabulary_are_rejected_at_load() {
        let vocab = config(4, 6).vocab_size;
        assert!(check_vocab(&tokenizer(50259, 50364), vocab).is_ok());
        assert!(check_vocab(&tokenizer(50259, 60_000), vocab).is_err(), "timestamp_begin past the vocabulary");
        assert!(check_vocab(&tokenizer(60_000, 50364), vocab).is_err(), "a language past the vocabulary");
    }

    #[test]
    fn files_that_differ_from_the_catalogue_are_refused_before_parsing() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["config.json", "generation_config.json", "tokenizer.json", "model.safetensors"] {
            std::fs::write(dir.path().join(name), b"{}").unwrap();
        }
        assert!(matches!(Whisper::load(dir.path(), "whisper-tiny"), Err(SpeechError::NotInstalled(_))));
        assert!(matches!(Whisper::load(dir.path(), "no-such-model"), Err(SpeechError::UnknownModel(_))));
    }

    #[test]
    fn a_window_rejected_as_no_speech_is_consumed_whole() {
        // text, then a segment closed at 1 s (a pair of timestamps), then text cut off by the end
        let tok = tokenizer(50259, 50364);
        let ts = |frames: u32| tok.timestamp_begin + frames / FRAMES_PER_TS as u32;
        let toks = [ts(0), 0, ts(100), ts(100), 0];
        let seg_frames = N_FRAMES;
        let (accepted, upto) = next_window(&tok, &toks, seg_frames, false);
        assert!(accepted < seg_frames, "an accepted window resumes after its last complete segment");
        assert!(upto < toks.len(), "and keeps only the text before it");
        assert_eq!(next_window(&tok, &toks, seg_frames, true).0, seg_frames, "a rejected window is skipped whole");
    }

    #[test]
    fn repeated_alignment_heads_count_once() {
        let repeated = serde_json::json!({ "alignment_heads": vec![[1, 2]; 4_096] });
        assert_eq!(alignment_heads(&config(4, 6), &repeated).unwrap(), vec![(1, 2)]);
        let distinct = serde_json::json!({ "alignment_heads": [[3, 0], [2, 5], [3, 0]] });
        assert_eq!(alignment_heads(&config(4, 6), &distinct).unwrap(), vec![(3, 0), (2, 5)]);
    }

    #[test]
    fn fallback_alignment_heads_are_bounded_before_collection() {
        let error = alignment_heads(&config(usize::MAX, usize::MAX), &serde_json::Value::Null).unwrap_err();
        assert!(error.to_string().contains("alignment-head"));
        assert_eq!(alignment_heads(&config(4, 6), &serde_json::Value::Null).unwrap().len(), 12);
    }

    #[test]
    fn repetition_guard() {
        let tb = 1000;
        assert!(repeating(&[5; 12], tb));
        assert!(!repeating(&[5, 5, 5, 6, 7, 8], tb));
        let mut s = Vec::new();
        for _ in 0..5 {
            s.extend([1, 2, 3]);
        }
        assert!(repeating(&s, tb));
        assert!(!repeating(&[1, 2, 3, 4, 5, 6, 7], tb));
    }

    #[test]
    fn window_clamps_to_range_end_and_fills_silence_floor() {
        let n_mels = 2;
        let frames = 10;
        let mel: Vec<f32> = (0..n_mels * frames).map(|i| i as f32).collect();
        let w = Whisper::window(&mel, n_mels, frames, 2, 5, -1.0);
        assert_eq!(w.len(), n_mels * N_FRAMES);
        assert_eq!(&w[0..3], &[2.0, 3.0, 4.0]);
        assert_eq!(w[3], -1.0);
        assert_eq!(w[N_FRAMES - 1], -1.0);
        assert_eq!(&w[N_FRAMES..N_FRAMES + 3], &[12.0, 13.0, 14.0]);
        assert_eq!(w[N_FRAMES + 3], -1.0);
    }

    #[test]
    fn pack_speech_ranges_merges_short_pauses_and_keeps_long_gaps_split() {
        let packed = pack_speech_ranges(vec![0..400, 450..900, 960..1400, 2000..2500, 2600..3100], 2_900, 300);
        assert_eq!(packed, vec![0..1400, 2000..3100]);
        let capped = pack_speech_ranges(vec![0..2000, 2050..3200], 2_900, 300);
        assert_eq!(capped, vec![0..2000, 2050..3200]);
    }
}
