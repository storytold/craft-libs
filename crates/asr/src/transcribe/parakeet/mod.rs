//! NVIDIA Parakeet TDT speech recognition in pure Rust (candle, CPU).
//!
//! Parakeet TDT 0.6B v3 is a FastConformer encoder with a Token-and-Duration Transducer decoder:
//! every step predicts a token *and* how many 80 ms encoder frames it covers, so each emitted
//! token comes with its own frame index. Word times therefore come straight from the decoder (no
//! attention alignment), which is what makes it a good fit for word-by-word captions. It writes
//! punctuation and capitals itself and recognises 25 European languages without being told which.
//!
//! Transcription:
//!
//! 1. Clips of up to 120 s are encoded whole. Longer ones are cut into chunks of at most
//!    [`MAX_CHUNK_S`] seconds at the quietest 10 ms frame of the last
//!    [`CUT_SEARCH_S`] seconds of each chunk, so cuts land in pauses. Attention is global within a
//!    chunk (memory grows with the square of its length).
//! 2. Each chunk's 128-band log-mel features are encoded by the FastConformer encoder.
//! 3. **Greedy TDT decoding**: at frame `t` the joint network scores tokens and durations; a
//!    non-blank token is emitted at `t` and fed to the LSTM prediction network; `t` advances by the
//!    predicted duration (at least one frame after a blank, and after
//!    `max_symbols_per_step` tokens on one frame). Each chunk starts from a fresh prediction
//!    network.
//! 4. SentencePiece pieces are joined into words at `▁`; a word spans its first token's frame to
//!    its last token's frame plus that token's duration. A word that starts on the same frame as
//!    the one before it (duration-0 steps) starts halfway through its own span instead, so every
//!    word keeps a length.
//! 5. Word bounds are tightened past silent frames ([`crate::transcribe::vad`]), and speakers
//!    labelled ([`crate::transcribe::diarize`]) when asked.

mod features;
mod model;

use std::path::Path;

use candle_core::Tensor;

use crate::manifest::ModelManifest;
use crate::transcribe::safetensors::{self, LoadError};
use crate::transcribe::{Options, ProgressFn, SpeechError, Transcriber, Transcript, Word, sample_tick};
use model::{Config, Model};

/// Longest chunk of a clip that is split, seconds. Only clips over 120 s are split; a shorter one
/// is encoded whole, so up to 120 s can be encoded at once.
pub const MAX_CHUNK_S: usize = 90;
/// A chunk is cut at the quietest point of its last this-many seconds.
pub const CUT_SEARCH_S: usize = 30;
/// Clips up to this long are encoded whole.
const WHOLE_S: usize = 120;
/// Audio samples per encoder frame (8 × 10 ms); a config with another stride is refused.
const SAMPLES_PER_FRAME: usize = model::SUBSAMPLING_FACTOR * features::HOP;
/// Decoding steps between two looks at the progress callback (at most 64 encoder frames, 5 s of audio,
/// unless a step skips several).
const DECODE_POLL: usize = 64;
/// The language is guessed from the words that start in the first this-many seconds.
const LANGUAGE_WINDOW_S: i64 = 30;

fn merr(e: candle_core::Error) -> SpeechError {
    SpeechError::Model(e.to_string())
}

/// SentencePiece vocabulary: id → piece.
struct Vocab {
    pieces: Vec<String>,
    /// special tokens (`<unk>`, `<|…|>`) that are never text
    special: Vec<bool>,
}

impl Vocab {
    fn from_json(s: &str, size: usize) -> Result<Self, SpeechError> {
        let v: serde_json::Value = serde_json::from_str(s).map_err(|e| SpeechError::Model(format!("tokenizer.json: {e}")))?;
        let mut pieces = vec![String::new(); size];
        let mut special = vec![false; size];
        let vocab = v["model"]["vocab"].as_object().ok_or_else(|| SpeechError::Model("tokenizer.json: no model.vocab".into()))?;
        for (p, id) in vocab {
            if let Some(slot) = id.as_u64().and_then(|i| pieces.get_mut(i as usize)) {
                *slot = p.clone();
            }
        }
        for a in v["added_tokens"].as_array().into_iter().flatten() {
            if let Some(i) = a["id"].as_u64().map(|i| i as usize)
                && let Some(slot) = special.get_mut(i)
            {
                *slot = a["special"].as_bool().unwrap_or(true);
            }
        }
        for (p, s) in pieces.iter().zip(special.iter_mut()) {
            // the blank (not in the tokenizer) and control tokens are never text
            if p.is_empty() || p.starts_with("<|") || p == "<unk>" || p == "<pad>" {
                *s = true;
            }
        }
        Ok(Self { pieces, special })
    }

    /// `(starts a word, text)` of a token; `None` for special tokens. Byte-fallback pieces
    /// (`<0x41>`) come back as `Err(byte)`.
    fn piece(&self, id: u32) -> Option<(bool, Result<String, u8>)> {
        let i = id as usize;
        if self.special.get(i).copied().unwrap_or(true) {
            return None;
        }
        let p = self.pieces.get(i)?;
        if let Some(hex) = p.strip_prefix("<0x").and_then(|h| h.strip_suffix('>')) {
            return u8::from_str_radix(hex, 16).ok().map(|b| (false, Err(b)));
        }
        let start = p.starts_with('\u{2581}');
        Some((start, Ok(p.replace('\u{2581}', " ").trim_start().to_string())))
    }
}

/// An emitted token: id, global encoder frame, duration in frames.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Emit {
    id: u32,
    frame: usize,
    dur: usize,
}

pub struct Parakeet {
    id: String,
    model: Model,
    vocab: Vocab,
}

impl Parakeet {
    /// Load catalogue model `id` from its directory (`config.json`, `tokenizer.json`,
    /// `model.safetensors`).
    ///
    /// Each file is verified against the catalogue entry as it is read (`model.safetensors` is
    /// streamed tensor-by-tensor in one pass while hashing every byte, so the 2.5 GB weights are
    /// never held in RAM twice). Dimensions in `config.json` are checked before allocating the
    /// vocabulary or network. A missing or mismatched file is [`SpeechError::NotInstalled`].
    pub fn load(dir: &Path, id: &str) -> Result<Self, SpeechError> {
        let info = super::models::find(id).ok_or_else(|| SpeechError::UnknownModel(id.into()))?;
        if info.engine() != super::models::Engine::Parakeet {
            return Err(SpeechError::Model(format!("`{id}` is not a Parakeet model")));
        }
        Self::load_manifest(dir, &info.manifest())
    }

    /// Load the Parakeet model `manifest` describes from `dir`, verifying every file against the
    /// manifest as it is read. The manifest must list `config.json`, `tokenizer.json` and
    /// `model.safetensors`.
    pub fn load_manifest(dir: &Path, manifest: &ModelManifest) -> Result<Self, SpeechError> {
        manifest.validate().map_err(|e| SpeechError::Model(format!("manifest: {e}")))?;
        let entry = |name: &str| manifest.file(name).ok_or_else(|| SpeechError::Model(format!("the model manifest has no {name}")));
        let config_file = entry("config.json")?;
        let tokenizer_file = entry("tokenizer.json")?;
        let weights_file = entry("model.safetensors")?;

        let config_bytes = crate::candle_backend::verified_file(dir, config_file).map_err(|_| SpeechError::NotInstalled(manifest.id.clone()))?;
        let cfg: Config = serde_json::from_slice(&config_bytes).map_err(|e| SpeechError::Model(format!("config.json: {e}")))?;
        // Check every dimension before sizing the vocabulary or streaming weights.
        model::validate_config(&cfg).map_err(SpeechError::Model)?;

        let tokenizer_bytes =
            crate::candle_backend::verified_file(dir, tokenizer_file).map_err(|_| SpeechError::NotInstalled(manifest.id.clone()))?;
        let vocab = Vocab::from_json(&String::from_utf8_lossy(&tokenizer_bytes), cfg.vocab_size)?;

        let weights_name = weights_file.safe_name().ok_or_else(|| SpeechError::Model("unsafe weights file name".into()))?;
        let tensors = safetensors::load_f32_verified(&dir.join(weights_name), weights_file, &candle_core::Device::Cpu).map_err(|e| match e {
            LoadError::Verify(_) => SpeechError::NotInstalled(manifest.id.clone()),
            LoadError::Model(e) => e,
        })?;
        let model = Model::load(cfg, tensors).map_err(merr)?;
        Ok(Self { id: manifest.id.clone(), model, vocab })
    }

    /// Chunk boundaries (sample indices) for `audio`.
    fn chunks(audio: &[f32]) -> Vec<(usize, usize)> {
        let sr = crate::transcribe::SAMPLE_RATE as usize;
        if audio.len() <= WHOLE_S * sr {
            return vec![(0, audio.len())];
        }
        let db = crate::transcribe::vad::frame_db(audio);
        let fs = sr / 100; // samples per 10 ms level frame
        let mut out = Vec::new();
        let mut start = 0;
        while audio.len() - start > MAX_CHUNK_S * sr {
            let (lo, hi) = ((start + (MAX_CHUNK_S - CUT_SEARCH_S) * sr) / fs, (start + MAX_CHUNK_S * sr) / fs);
            let quiet = (lo..hi.min(db.len())).min_by(|a, b| db[*a].total_cmp(&db[*b])).unwrap_or(hi);
            // cut on an encoder-frame boundary so frame times stay exact
            let cut = ((quiet * fs + fs / 2) / SAMPLES_PER_FRAME * SAMPLES_PER_FRAME).max(start + SAMPLES_PER_FRAME);
            out.push((start, cut));
            start = cut;
        }
        out.push((start, audio.len()));
        out
    }

    /// Greedy TDT decoding of one chunk's encoder frames (`t × j`, row-major), starting from a
    /// fresh prediction network. `progress` gets the fraction of the chunk done every
    /// [`DECODE_POLL`] steps; when it returns `false`, decoding stops and so does this.
    fn decode(&self, enc: &[f32], j: usize, frame0: usize, out: &mut Vec<Emit>, progress: &mut dyn FnMut(f32) -> bool) -> bool {
        let state = &mut self.model.decoder.initial_state();
        let mut g = self.model.decoder.step(self.model.cfg.blank_token_id, state);
        let cfg = &self.model.cfg;
        let (vocab, blank) = (cfg.vocab_size, cfg.blank_token_id);
        let frames = enc.len() / j.max(1);
        let (mut t, mut on_frame, mut steps) = (0usize, 0usize, 0usize);
        while t < frames {
            steps += 1;
            if steps.is_multiple_of(DECODE_POLL) && !progress(t as f32 / frames as f32) {
                return false;
            }
            let Some(e) = enc.get(t * j..(t + 1) * j) else { break };
            let logits = self.model.decoder.joint(e, &g);
            let tok = model::argmax(logits.get(..vocab).unwrap_or_default()) as u32;
            let mut dur = cfg.durations.get(model::argmax(logits.get(vocab..).unwrap_or_default())).copied().unwrap_or(1);
            if tok != blank {
                out.push(Emit { id: tok, frame: frame0.saturating_add(t), dur });
                g = self.model.decoder.step(tok, state);
                on_frame += 1;
            } else if dur == 0 {
                dur = 1;
            }
            if dur == 0 && on_frame >= cfg.max_symbols_per_step {
                dur = 1;
            }
            if dur > 0 {
                on_frame = 0;
            }
            t = t.saturating_add(dur);
        }
        true
    }
}

/// Group emitted tokens into timed words, none of which runs past the `samples` of the clip (its last
/// encoder frame can).
fn group_words(vocab: &Vocab, emits: &[Emit], samples: usize) -> Vec<Word> {
    struct Pending {
        bytes: Vec<u8>,
        first: usize,
        last_end: usize,
    }
    // (text, first sample, end sample)
    let mut words: Vec<(String, usize, usize)> = Vec::new();
    let mut cur: Option<Pending> = None;
    let flush = |p: Option<Pending>, words: &mut Vec<(String, usize, usize)>| {
        if let Some(p) = p {
            let text = String::from_utf8_lossy(&p.bytes).trim().to_string();
            if !text.is_empty() {
                let start = p.first.saturating_mul(SAMPLES_PER_FRAME).min(samples.saturating_sub(1));
                let end = p.last_end.max(p.first.saturating_add(1)).saturating_mul(SAMPLES_PER_FRAME).min(samples.max(1));
                words.push((text, start, end));
            }
        }
    };
    for e in emits {
        let Some((starts, text)) = vocab.piece(e.id) else { continue };
        if starts || cur.is_none() {
            flush(cur.take(), &mut words);
            cur = Some(Pending { bytes: Vec::new(), first: e.frame, last_end: e.frame });
        }
        if let Some(p) = cur.as_mut() {
            match text {
                Ok(s) => p.bytes.extend_from_slice(s.as_bytes()),
                Err(b) => p.bytes.push(b),
            }
            p.last_end = p.last_end.max(e.frame.saturating_add(e.dur.max(1)));
        }
    }
    flush(cur.take(), &mut words);
    // TDT can emit several words on one frame (duration 0), so they share a start. The later one
    // starts halfway through its own span instead (never past its end, so nothing is stretched
    // past the audio); one with no room left joins the word before it.
    let mut out: Vec<(String, usize, usize)> = Vec::with_capacity(words.len());
    for (text, start, end) in words {
        let Some(prev) = out.last_mut() else {
            out.push((text, start, end));
            continue;
        };
        if start > prev.1 {
            out.push((text, start, end));
            continue;
        }
        let moved = prev.1 + end.saturating_sub(prev.1) / 2;
        if moved > prev.1 && moved < end {
            out.push((text, moved, end));
        } else {
            prev.0.push(' ');
            prev.0.push_str(&text);
            prev.2 = prev.2.max(end);
        }
    }
    // words never overlap the next one; starts now strictly increase, so every word keeps a length
    for i in 1..out.len() {
        let next = out[i].1;
        if out[i - 1].2 > next {
            out[i - 1].2 = next.max(out[i - 1].1);
        }
    }
    out.into_iter().map(|(text, s, e)| Word::new(text, sample_tick(s as i64), sample_tick(e as i64))).collect()
}

/// A best guess at the language of `text` from common short words (Parakeet v3 does not report
/// the language it heard); English when nothing matches.
fn guess_language(text: &str) -> &'static str {
    const LANGS: &[(&str, &[&str])] = &[
        ("en", &["the", "and", "is", "you", "that", "of", "to", "it", "what", "this", "i"]),
        ("es", &["el", "la", "que", "y", "los", "es", "por", "una", "con", "pero"]),
        ("fr", &["le", "la", "et", "les", "est", "que", "une", "pas", "je", "vous"]),
        ("de", &["der", "die", "und", "das", "ist", "nicht", "ich", "ein", "sie", "zu"]),
        ("it", &["il", "che", "di", "non", "è", "un", "per", "sono", "una", "gli"]),
        ("pt", &["o", "que", "não", "de", "um", "uma", "é", "com", "os", "você"]),
        ("nl", &["de", "het", "een", "en", "niet", "ik", "dat", "is", "van", "je"]),
        ("ru", &["и", "в", "не", "что", "на", "я", "это", "он", "с", "как"]),
        ("pl", &["i", "nie", "się", "to", "że", "w", "jest", "na", "jak", "co"]),
        ("uk", &["і", "не", "що", "це", "в", "на", "я", "як", "та", "з"]),
    ];
    let words: Vec<String> = text.split_whitespace().map(crate::transcribe::normalize_word).collect();
    LANGS
        .iter()
        .map(|(code, common)| (*code, words.iter().filter(|w| common.contains(&w.as_str())).count()))
        .fold(("en", 0), |best, c| if c.1 > best.1 { c } else { best })
        .0
}

/// [`guess_language`] of the words that start in the first [`LANGUAGE_WINDOW_S`] seconds, or of all
/// of them when the clip opens with no speech.
fn opening_language(words: &[Word]) -> &'static str {
    let window = sample_tick(LANGUAGE_WINDOW_S * i64::from(crate::transcribe::SAMPLE_RATE));
    let opening: Vec<&str> = words.iter().take_while(|w| w.start < window).map(|w| w.text.as_str()).collect();
    if opening.is_empty() {
        let all: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        return guess_language(&all.join(" "));
    }
    guess_language(&opening.join(" "))
}

impl Transcriber for Parakeet {
    fn id(&self) -> String {
        self.id.clone()
    }

    fn transcribe(&self, audio: &[f32], opts: &Options, progress: ProgressFn) -> Result<Transcript, SpeechError> {
        if !progress(0.0, "Analysing audio") {
            return Err(SpeechError::Cancelled);
        }
        let trace = std::env::var_os("CRAFT_ASR_TRACE").is_some();
        let clock = std::time::Instant::now();
        let chunks = Self::chunks(audio);
        let total = audio.len().max(1) as f32;
        let mut emits = Vec::new();
        for (a, b) in chunks {
            let Some(chunk) = audio.get(a..b) else { continue };
            let (frames, feats) = features::features(chunk, self.model.n_mels()).map_err(SpeechError::Model)?;
            // the encoder needs at least a few frames to survive 8× subsampling
            if frames < 9 {
                continue;
            }
            let x = Tensor::from_vec(feats, (1, frames, self.model.n_mels()), &self.model.device).map_err(merr)?;
            let (f0, span) = (a as f32 / total, (b - a) as f32 / total);
            let mut cancelled = false;
            let enc = self
                .model
                .encoder
                .forward(&x, &mut |f| {
                    let p = f0 + span * f * 0.9;
                    cancelled = !progress(p * 0.95, &format!("Transcribing {:.0}%", p * 100.0));
                    !cancelled
                })
                .map_err(merr)?;
            let Some(enc) = enc else { return Err(SpeechError::Cancelled) };
            let (t, j) = enc.dims2().map_err(merr)?;
            let enc: Vec<f32> = enc.flatten_all().and_then(|e| e.to_vec1()).map_err(merr)?;
            if trace {
                eprintln!("chunk {:.1}s–{:.1}s: {t} frames encoded at {:.2}s", a as f64 / 16e3, b as f64 / 16e3, clock.elapsed().as_secs_f64());
            }
            // a fresh prediction network per chunk: carried across a cut, its state can leave the
            // decoder emitting blanks for seconds
            let done = self.decode(&enc, j, a / SAMPLES_PER_FRAME, &mut emits, &mut |f| {
                let p = f0 + span * (0.9 + f * 0.1);
                progress(p * 0.95, &format!("Transcribing {:.0}%", p * 100.0))
            });
            if !done {
                return Err(SpeechError::Cancelled);
            }
            if trace {
                eprintln!("  decoded at {:.2}s", clock.elapsed().as_secs_f64());
            }
            if !progress((f0 + span) * 0.95, "Transcribing") {
                return Err(SpeechError::Cancelled);
            }
        }
        let mut t = Transcript { source: self.id.clone(), words: group_words(&self.vocab, &emits, audio.len()), ..Default::default() };
        t.language = opts.language.clone().filter(|l| !l.is_empty() && l != "auto").unwrap_or_else(|| opening_language(&t.words).to_string());
        t.normalize();
        crate::transcribe::vad::tighten_words(audio, &mut t.words);
        let clip_end = sample_tick(audio.len() as i64);
        for w in &mut t.words {
            w.end = w.end.min(clip_end);
        }
        if opts.diarize && !t.words.is_empty() {
            if !progress(0.96, "Labelling speakers") {
                return Err(SpeechError::Cancelled);
            }
            let p = crate::transcribe::diarize::Params { max_speakers: opts.max_speakers, ..Default::default() };
            crate::transcribe::diarize::diarize_cancellable(audio, &mut t, &p, progress)?;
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
    use crate::manifest::{ModelFile, sha256_hex};
    use model::{MAX_DURATION, MAX_VOCAB};

    fn vocab() -> Vocab {
        let json = r#"{"model":{"vocab":{"<unk>":0,"<|pnc|>":1,"▁Hel":2,"lo":3,",":4,"▁wor":5,"ld":6,".":7,"<0xC3>":8,"<0xA9>":9,"▁caf":10}},
            "added_tokens":[{"id":0,"content":"<unk>","special":true},{"id":1,"content":"<|pnc|>","special":true}]}"#;
        Vocab::from_json(json, 12).unwrap()
    }

    fn model_dir(files: &[(&str, &[u8])]) -> (tempfile::TempDir, ModelManifest) {
        let dir = tempfile::tempdir().unwrap();
        let manifest = ModelManifest {
            id: "test-parakeet".into(),
            name: "Test Parakeet".into(),
            repo: "owner/test-parakeet".into(),
            revision: "1".into(),
            license: "CC-BY-4.0".into(),
            source_url: "https://huggingface.co/owner/test-parakeet".into(),
            files: files
                .iter()
                .map(|(name, body)| {
                    std::fs::write(dir.path().join(name), body).unwrap();
                    ModelFile {
                        name: (*name).into(),
                        bytes: body.len() as u64,
                        sha256: sha256_hex(body),
                        url: format!("https://huggingface.co/owner/test-parakeet/{name}"),
                    }
                })
                .collect(),
        };
        (dir, manifest)
    }

    /// A `config.json` with configurable vocabulary, durations, encoder hidden size and decoder
    /// hidden size.
    fn test_config(vocab: u64, durations: &str, hidden_size: usize, decoder_hidden_size: usize) -> String {
        format!(
            r#"{{"encoder_config":{{"hidden_size":{hidden_size},"intermediate_size":8,"num_attention_heads":1,"num_hidden_layers":1,"num_mel_bins":8,
            "conv_kernel_size":3,"subsampling_conv_channels":8,"subsampling_factor":8}},"decoder_hidden_size":{decoder_hidden_size},"num_decoder_layers":1,
            "vocab_size":{vocab},"blank_token_id":0,"durations":{durations}}}"#
        )
    }

    #[test]
    fn pieces_join_into_timed_words() {
        let v = vocab();
        assert!(v.piece(1).is_none());
        assert!(v.piece(11).is_none(), "the blank is not text");
        let e = |id, frame, dur| Emit { id, frame, dur };
        let emits = [e(1, 0, 0), e(2, 2, 1), e(3, 3, 2), e(4, 5, 0), e(5, 7, 1), e(6, 8, 1), e(7, 9, 1), e(10, 12, 1), e(8, 13, 0), e(9, 13, 1)];
        let words = group_words(&v, &emits, 100 * SAMPLES_PER_FRAME);
        let text: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(text, ["Hello,", "world.", "café"]);
        let f = |n: i64| sample_tick(n * SAMPLES_PER_FRAME as i64);
        assert_eq!((words[0].start, words[0].end), (f(2), f(6)));
        assert_eq!((words[1].start, words[1].end), (f(7), f(10)));
        assert_eq!((words[2].start, words[2].end), (f(12), f(14)));
    }

    #[test]
    fn words_on_one_frame_keep_a_length() {
        let v = vocab();
        let e = |id, frame, dur| Emit { id, frame, dur };
        let f = |n: i64| sample_tick(n * SAMPLES_PER_FRAME as i64);
        // TDT emits "▁Hel" and "▁wor" on frame 2 (duration 0, then 2): both words start there
        let words = group_words(&v, &[e(2, 2, 0), e(5, 2, 2), e(10, 6, 1)], 100 * SAMPLES_PER_FRAME);
        let text: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(text, ["Hel", "wor", "caf"]);
        assert!(words.iter().all(|w| w.end > w.start), "{words:?}");
        assert!(words.windows(2).all(|w| w[0].end <= w[1].start), "{words:?}");
        assert_eq!((words[0].start, words[2].end), (f(2), f(7)));
        // three words on the last frame of the audio: each keeps a length, none runs past the end
        let words = group_words(&v, &[e(2, 9, 0), e(5, 9, 0), e(10, 9, 1)], 10 * SAMPLES_PER_FRAME);
        assert_eq!(words.len(), 3);
        assert!(words.iter().all(|w| w.end > w.start && w.end <= f(10)), "{words:?}");
        assert!(words.windows(2).all(|w| w[0].end <= w[1].start), "{words:?}");
    }

    #[test]
    fn files_that_differ_from_the_catalogue_are_refused_before_parsing() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["config.json", "tokenizer.json", "model.safetensors"] {
            std::fs::write(dir.path().join(name), b"{}").unwrap();
        }
        assert!(matches!(Parakeet::load(dir.path(), crate::PARAKEET_TDT_V3_ID), Err(SpeechError::NotInstalled(_))));
        assert!(matches!(Parakeet::load(dir.path(), "no-such-model"), Err(SpeechError::UnknownModel(_))));
        assert!(matches!(Parakeet::load(dir.path(), "whisper-tiny"), Err(SpeechError::Model(_))));
    }

    #[test]
    fn hostile_vocab_size_is_an_error_before_allocation() {
        let tokenizer = r#"{"model":{"vocab":{"▁a":1}},"added_tokens":[]}"#.as_bytes();
        for vocab in [0, MAX_VOCAB as u64 + 1, u64::MAX / 2] {
            let cfg = test_config(vocab, "[0,1,2]", 8, 8);
            let (dir, manifest) = model_dir(&[("config.json", cfg.as_bytes()), ("tokenizer.json", tokenizer), ("model.safetensors", b"x")]);
            let err = Parakeet::load_manifest(dir.path(), &manifest).err().expect("hostile config accepted");
            assert!(err.to_string().contains("vocab_size"), "{err}");
        }
    }

    #[test]
    fn hostile_duration_is_an_error_at_load() {
        // a huge duration would overflow the decoder's frame position (`t + dur`) and word ends
        let tokenizer = r#"{"model":{"vocab":{"▁a":1}},"added_tokens":[]}"#.as_bytes();
        for durations in [format!("[0,1,{}]", MAX_DURATION + 1), format!("[0,{}]", u64::MAX)] {
            let cfg = test_config(16, &durations, 8, 8);
            let (dir, manifest) = model_dir(&[("config.json", cfg.as_bytes()), ("tokenizer.json", tokenizer), ("model.safetensors", b"x")]);
            let err = Parakeet::load_manifest(dir.path(), &manifest).err().expect("hostile config accepted");
            assert!(err.to_string().contains("duration"), "{durations}: {err}");
        }
    }

    #[test]
    fn zero_hidden_dimensions_are_errors_at_load() {
        // Zero `hidden_size` or `decoder_hidden_size` would panic in `chunks_mut(0)` /
        // `chunks_exact(0)` during `Encoder::positions` or `Mat::mul_add`.
        let tokenizer = r#"{"model":{"vocab":{"▁a":1}},"added_tokens":[]}"#.as_bytes();
        let zero_enc = test_config(16, "[0,1,2]", 0, 8);
        let (dir, manifest) = model_dir(&[("config.json", zero_enc.as_bytes()), ("tokenizer.json", tokenizer), ("model.safetensors", b"x")]);
        let err = Parakeet::load_manifest(dir.path(), &manifest).err().expect("zero hidden_size accepted");
        assert!(err.to_string().contains("hidden_size"), "{err}");

        let zero_dec = test_config(16, "[0,1,2]", 8, 0);
        let (dir, manifest) = model_dir(&[("config.json", zero_dec.as_bytes()), ("tokenizer.json", tokenizer), ("model.safetensors", b"x")]);
        let err = Parakeet::load_manifest(dir.path(), &manifest).err().expect("zero decoder_hidden_size accepted");
        assert!(err.to_string().contains("decoder_hidden_size"), "{err}");
    }

    #[test]
    fn long_clips_are_cut_in_pauses() {
        let sr = 16_000usize;
        // 200 s of tone with a silent gap at 75 s
        let mut a: Vec<f32> = (0..200 * sr).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        for v in &mut a[75 * sr..75 * sr + sr / 2] {
            *v = 0.0;
        }
        let c = Parakeet::chunks(&a);
        assert_eq!(c.first().map(|c| c.0), Some(0));
        assert_eq!(c.last().map(|c| c.1), Some(a.len()));
        assert!(c.windows(2).all(|w| w[0].1 == w[1].0));
        assert!(c.iter().all(|(s, e)| e - s <= MAX_CHUNK_S * sr && s % SAMPLES_PER_FRAME == 0));
        let cut = c[0].1 as f32 / sr as f32;
        assert!((74.9..75.5).contains(&cut), "cut at {cut}");
        assert_eq!(Parakeet::chunks(&a[..60 * sr]), vec![(0, 60 * sr)]);
        assert_eq!(Parakeet::chunks(&[]), vec![(0, 0)]);
    }

    #[test]
    fn language_guess() {
        assert_eq!(guess_language("So what is the plan for this one?"), "en");
        assert_eq!(guess_language("Je ne sais pas, mais vous et les autres"), "fr");
        assert_eq!(guess_language("Ich weiß nicht, und das ist gut"), "de");
        assert_eq!(guess_language(""), "en");
        assert_eq!(guess_language("I am fine."), "en", "one letter is not Polish");
        assert_eq!(guess_language("Hyvää päivää, mitä kuuluu"), "en", "a language it doesn't know");
    }

    #[test]
    fn the_language_comes_from_the_opening() {
        let word = |text: &str, s: i64| Word::new(text.into(), sample_tick(s * 16_000), sample_tick(s * 16_000 + 8_000));
        let french = ["je", "ne", "sais", "pas", "et", "vous", "les", "une"];
        let mut words = vec![word("what", 1), word("is", 2), word("this", 29)];
        words.extend(french.iter().zip(30..).map(|(w, s)| word(w, s)));
        assert_eq!(opening_language(&words), "en");
        assert_eq!(opening_language(&words[3..]), "fr", "no speech in the opening: all of it");
        assert_eq!(opening_language(&[]), "en");
    }

    #[test]
    fn the_last_word_ends_with_the_clip() {
        // 0.97 s: the encoder's 13th frame reaches past it
        let v = vocab();
        let e = |id, frame, dur| Emit { id, frame, dur };
        let words = group_words(&v, &[e(2, 5, 1), e(5, 12, 1)], 15_520);
        let f = |n: i64| sample_tick(n * SAMPLES_PER_FRAME as i64);
        assert_eq!((words[0].start, words[0].end), (f(5), f(6)));
        assert_eq!((words[1].start, words[1].end), (f(12), sample_tick(15_520)));
        // a frame that starts at the very end of the clip still gives a word inside it
        let words = group_words(&v, &[e(2, 5, 1), e(5, 12, 1)], 12 * SAMPLES_PER_FRAME);
        assert!(words.iter().all(|w| w.start < w.end && w.end <= f(12)), "{words:?}");
    }

    #[test]
    fn decoding_stops_when_cancelled() {
        let cfg: Config = serde_json::from_str(&test_config(16, "[0,1,2]", 8, 8)).unwrap();
        // zero weights: every frame is a blank, one step each
        let p = Parakeet { id: "test".into(), model: Model::zeros(cfg).unwrap(), vocab: vocab() };
        let enc = vec![0f32; 8 * 1000];
        let mut seen = Vec::new();
        assert!(p.decode(&enc, 8, 0, &mut Vec::new(), &mut |f| {
            seen.push(f);
            true
        }));
        assert_eq!(seen.len(), 1000 / DECODE_POLL);
        assert!(seen.windows(2).all(|w| w[0] < w[1]) && seen.iter().all(|f| (0.0..1.0).contains(f)), "{seen:?}");
        let mut calls = 0;
        assert!(!p.decode(&enc, 8, 0, &mut Vec::new(), &mut |_| {
            calls += 1;
            false
        }));
        assert_eq!(calls, 1);
    }
}
