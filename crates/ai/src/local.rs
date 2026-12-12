//! Local GGUF inference on candle (pure Rust — keeps the no-C++ rule and
//! the door open for wasm later). CPU only for now; GPU comes from the
//! app's wgpu adapter in a later milestone.
//!
//! The supported architectures speak ChatML. Qwen3 also needs thinking
//! forced off — see [`LocalGguf::chat`].

use std::fs::File;
use std::path::Path;

use candle_core::quantized::gguf_file;
use candle_core::{Device, IndexOp, Tensor};
use candle_transformers::generation::LogitsProcessor;
use candle_transformers::models::{quantized_llama, quantized_qwen2, quantized_qwen3};
use tokenizers::Tokenizer;

use crate::error::AiError;
use crate::provider::{GenOpts, Provider, ProviderInfo};
use crate::registry::{Arch, ModelEntry};

enum Weights {
    Qwen2(quantized_qwen2::ModelWeights),
    Qwen3(quantized_qwen3::ModelWeights),
    Llama(quantized_llama::ModelWeights),
}

impl Weights {
    fn forward(&mut self, ids: &Tensor, pos: usize) -> Result<Tensor, candle_core::Error> {
        match self {
            Self::Qwen2(w) => w.forward(ids, pos),
            Self::Qwen3(w) => w.forward(ids, pos),
            Self::Llama(w) => w.forward(ids, pos),
        }
    }

    /// Qwen3's attention appends to its KV cache instead of overwriting at
    /// `pos`, so a second completion on the same loaded model must start
    /// empty. Qwen2/Llama index the cache by position and need no reset.
    fn reset(&mut self) {
        if let Self::Qwen3(w) = self {
            w.clear_kv_cache();
        }
    }
}

/// A downloaded GGUF loaded and ready. Construction is the expensive
/// part; `complete` is then just a forward loop.
pub struct LocalGguf {
    weights: Weights,
    tokenizer: Tokenizer,
    device: Device,
    /// Token ids that end a reply without being part of it (see [`Self::stop_ids`]).
    stops: Vec<u32>,
    entry: &'static ModelEntry,
}

const SEED: u64 = 0xC0FFEE;

impl LocalGguf {
    /// Load the GGUF + tokenizer.json of `entry` from the model cache.
    /// All failures are `Inference` errors — a corrupt file, an OOM, a
    /// wrong-arch GGUF, all land in the status line, never in a panic.
    pub fn load(entry: &'static ModelEntry, gguf_path: &Path, tokenizer_path: &Path) -> Result<Self, AiError> {
        let device = Device::Cpu;
        let mut file = File::open(gguf_path).map_err(AiError::Io)?;
        // Malformed GGUF metadata (e.g. `general.alignment = 0`) makes
        // candle's parser panic on a division — hostile input must come
        // back as an error, not a crash.
        // Malformed GGUF metadata (e.g. `general.alignment = 0`, or a
        // zero `attention.head_count` reaching a division in the weight
        // constructors) makes candle panic — hostile input must come
        // back as an error, not a crash. The guard covers parsing *and*
        // weight construction.
        let weights = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Weights, AiError> {
            let content = gguf_file::Content::read(&mut file).map_err(|e| AiError::Inference(format!("bad GGUF: {e}")))?;
            match entry.arch {
                Arch::Qwen2 => Ok(Weights::Qwen2(
                    quantized_qwen2::ModelWeights::from_gguf(content, &mut file, &device)
                        .map_err(|e| AiError::Inference(format!("cannot load {}: {e}", entry.file)))?,
                )),
                Arch::Qwen3 => Ok(Weights::Qwen3(
                    quantized_qwen3::ModelWeights::from_gguf(content, &mut file, &device)
                        .map_err(|e| AiError::Inference(format!("cannot load {}: {e}", entry.file)))?,
                )),
                Arch::Llama => Ok(Weights::Llama(
                    quantized_llama::ModelWeights::from_gguf(content, &mut file, &device)
                        .map_err(|e| AiError::Inference(format!("cannot load {}: {e}", entry.file)))?,
                )),
            }
        }))
        .map_err(|_| AiError::Inference("GGUF loader panicked on malformed metadata".to_owned()))??;
        let tokenizer = Tokenizer::from_file(tokenizer_path).map_err(|e| AiError::Inference(format!("bad tokenizer.json: {e}")))?;
        let stops = Self::stop_ids(entry.arch, tokenizer.token_to_id("<|im_end|>"), tokenizer.token_to_id("<|endoftext|>"))?;
        Ok(Self { weights, tokenizer, device, stops, entry })
    }

    /// Token ids that end a reply without entering it. `<|im_end|>` closes
    /// the ChatML turn for every curated model and stays required. Qwen3's
    /// pinned generation config also declares `<|endoftext|>` (151643,
    /// beside `<|im_end|>` at 151645): sampling it must end the reply rather
    /// than be appended, or generation runs on and fails on `max_tokens`.
    /// Qwen2 and Llama keep `<|im_end|>` alone, matching their configs.
    fn stop_ids(arch: Arch, im_end: Option<u32>, endoftext: Option<u32>) -> Result<Vec<u32>, AiError> {
        let im_end = im_end.ok_or_else(|| AiError::Inference("tokenizer has no EOS token".into()))?;
        let mut stops = vec![im_end];
        if arch == Arch::Qwen3
            && let Some(endoftext) = endoftext
        {
            stops.push(endoftext);
        }
        Ok(stops)
    }

    /// ChatML wrap. Qwen3 runs in thinking mode by default, which would
    /// put a reasoning trace in front of every translation; its chat
    /// template disables it with `/no_think` in the user turn and an empty
    /// `think` block opening the assistant turn. Both are needed: the
    /// marker alone is only a soft switch.
    fn chat(arch: Arch, prompt: &str) -> String {
        let (user_hint, assistant_prefix) = match arch {
            Arch::Qwen3 => (" /no_think", "<think>\n\n</think>\n\n"),
            Arch::Qwen2 | Arch::Llama => ("", ""),
        };
        format!(
            "<|im_start|>system\nYou are a precise translation engine. Follow the instructions exactly.<|im_end|>\n<|im_start|>user\n{prompt}{user_hint}<|im_end|>\n<|im_start|>assistant\n{assistant_prefix}",
        )
    }

    fn generate(&mut self, prompt: &str, opts: &GenOpts) -> Result<String, AiError> {
        let text = Self::chat(self.entry.arch, prompt);
        let encoding = self.tokenizer.encode(text, true).map_err(|e| AiError::Inference(format!("encode failed: {e}")))?;
        let mut tokens: Vec<u32> = encoding.get_ids().to_vec();
        self.weights.reset();

        let temp = if opts.temperature <= 0.02 { None } else { Some(f64::from(opts.temperature)) };
        let mut sampler = LogitsProcessor::new(SEED, temp, None);

        let mut pos = 0usize;
        let mut generated: Vec<u32> = Vec::with_capacity(opts.max_tokens.min(4096) as usize);
        let mut hit_eos = false;
        for _ in 0..opts.max_tokens {
            let input_len = tokens.len() - pos;
            let input =
                Tensor::new(&tokens[pos..], &self.device).and_then(|t| t.reshape((1, t.dims1()?))).map_err(|e| AiError::Inference(e.to_string()))?;
            let logits = self.weights.forward(&input, pos).map_err(|e| AiError::Inference(e.to_string()))?;
            pos += input_len;
            // `forward` already returns the last sequence position's
            // logits [batch, vocab] — index the batch row only.
            let logits = logits.i(0).map_err(|e| AiError::Inference(e.to_string()))?;
            let next = sampler.sample(&logits).map_err(|e| AiError::Inference(e.to_string()))?;
            if self.stops.contains(&next) {
                hit_eos = true;
                break;
            }
            tokens.push(next);
            generated.push(next);
        }
        // No EOS inside the budget → the reply was cut mid-translation;
        // partial output would silently truncate the document.
        if !hit_eos {
            return Err(AiError::Inference(format!("generation hit max_tokens ({}) without EOS", opts.max_tokens)));
        }
        // Decode the generated ids through the tokenizer: byte-level BPE
        // vocab strings can't be concatenated (spaces/newlines/non-ASCII
        // bytes stay encoded, and UTF-8 can split across tokens).
        self.tokenizer.decode(&generated, true).map_err(|e| AiError::Inference(format!("decode failed: {e}")))
    }
}

impl Provider for LocalGguf {
    fn name(&self) -> String {
        format!("local: {}", self.entry.name)
    }

    fn complete(&mut self, prompt: &str, opts: &GenOpts) -> Result<String, AiError> {
        self.generate(prompt, opts).map(|s| s.trim().to_string())
    }

    fn test(&mut self) -> Result<ProviderInfo, AiError> {
        Ok(ProviderInfo { label: format!("loaded: {}", self.entry.name), models: vec![self.entry.id.to_string()] })
    }

    fn is_local(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Quality;

    static QWEN3: ModelEntry = ModelEntry {
        id: "test-qwen3",
        name: "test Qwen3",
        url: "",
        file: "test.gguf",
        tokenizer_url: "",
        sha256: None,
        size_mb: 1,
        min_ram_gb: 0.0,
        rec_ram_gb: 0.0,
        license: "Apache-2.0",
        quality: Quality::Tiny,
        arch: Arch::Qwen3,
        langs: "",
    };

    #[test]
    fn qwen3_stops_on_both_generation_config_eos_ids() {
        // Pinned Qwen3 config: eos = [151645 `<|im_end|>`, 151643 `<|endoftext|>`].
        assert_eq!(LocalGguf::stop_ids(Arch::Qwen3, Some(151645), Some(151643)).unwrap(), vec![151645, 151643]);
        // A tokenizer without `<|endoftext|>` still gets the required turn end.
        assert_eq!(LocalGguf::stop_ids(Arch::Qwen3, Some(151645), None).unwrap(), vec![151645]);
    }

    #[test]
    fn qwen2_and_llama_stop_only_on_the_turn_end() {
        for arch in [Arch::Qwen2, Arch::Llama] {
            assert_eq!(LocalGguf::stop_ids(arch, Some(151645), Some(151643)).unwrap(), vec![151645], "{arch:?}");
        }
    }

    #[test]
    fn a_tokenizer_without_the_turn_end_is_an_error() {
        let Err(err) = LocalGguf::stop_ids(Arch::Qwen3, None, Some(151643)) else { panic!("accepted a tokenizer with no EOS") };
        assert!(matches!(err, AiError::Inference(_)), "{err:?}");
    }

    #[test]
    fn qwen3_prompt_forces_thinking_off() {
        let prompt = LocalGguf::chat(Arch::Qwen3, "translate this");
        assert!(prompt.contains("translate this /no_think<|im_end|>"));
        assert!(prompt.ends_with("<|im_start|>assistant\n<think>\n\n</think>\n\n"));
    }

    #[test]
    fn qwen2_prompt_keeps_the_plain_assistant_turn() {
        for arch in [Arch::Qwen2, Arch::Llama] {
            let prompt = LocalGguf::chat(arch, "translate this");
            assert!(prompt.contains("translate this<|im_end|>"), "{arch:?}");
            assert!(!prompt.contains("/no_think"), "{arch:?}");
            assert!(prompt.ends_with("<|im_start|>assistant\n"), "{arch:?}");
        }
    }

    #[test]
    fn truncated_or_empty_gguf_is_an_error_not_a_panic() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tokenizer = dir.path().join("tokenizer.json");
        for (name, bytes) in [("short.gguf", b"\x08\x07".as_slice()), ("empty.gguf", b"")] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).expect("write fixture");
            let Err(err) = LocalGguf::load(&QWEN3, &path, &tokenizer) else { panic!("{name} loaded") };
            assert!(matches!(err, AiError::Inference(_)), "{name}: {err:?}");
        }
    }
}
