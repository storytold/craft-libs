//! Local GGUF inference on candle (pure Rust — keeps the no-C++ rule and
//! the door open for wasm later). CPU only for now; GPU comes from the
//! app's wgpu adapter in a later milestone.
//!
//! Both supported architectures speak ChatML — one prompt template covers
//! Qwen2.5 and SmolLM2.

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
    fn clear_kv_cache(&mut self) {
        match self {
            Self::Qwen2(w) => w.clear_kv_cache(),
            Self::Qwen3(w) => w.clear_kv_cache(),
            Self::Llama(w) => w.clear_kv_cache(),
        }
    }

    fn forward(&mut self, ids: &Tensor, pos: usize) -> Result<Tensor, candle_core::Error> {
        match self {
            Self::Qwen2(w) => w.forward(ids, pos),
            Self::Qwen3(w) => w.forward(ids, pos),
            Self::Llama(w) => w.forward(ids, pos),
        }
    }
}

/// Choose the fastest available compute device (CUDA -> Metal -> CPU fallback).
pub fn select_device() -> Device {
    if candle_core::utils::cuda_is_available()
        && let Ok(dev) = Device::new_cuda(0)
    {
        return dev;
    }
    if candle_core::utils::metal_is_available()
        && let Ok(dev) = Device::new_metal(0)
    {
        return dev;
    }
    Device::Cpu
}

/// Strip an optional leading Qwen3 `<think>...</think>` reasoning block so structured JSON
/// callers receive the final answer cleanly without altering literal tags inside answer text.
pub fn strip_think_blocks(raw: &str) -> String {
    let trimmed = raw.trim_start();
    if let Some(after_open) = trimmed.strip_prefix("<think>") {
        if let Some(end) = after_open.find("</think>") {
            return after_open[end + 8..].trim().to_string();
        }
        return String::new();
    }
    raw.trim().to_string()
}

/// Finalize a decoded Qwen3 completion: strips a leading `<think>...</think>` block and returns a
/// typed [`AiError::Inference`] error if non-empty output contained only reasoning (or an
/// unterminated `<think>` block) with no final answer.
fn finalize_qwen3_output(decoded: &str) -> Result<String, AiError> {
    let cleaned = strip_think_blocks(decoded);
    if !decoded.trim().is_empty() && cleaned.is_empty() {
        return Err(AiError::Inference("model produced only a reasoning block without a final answer".into()));
    }
    Ok(cleaned)
}

/// A downloaded GGUF loaded and ready. Construction is the expensive
/// part; `complete` is then just a forward loop.
pub struct LocalGguf {
    weights: Weights,
    tokenizer: Tokenizer,
    device: Device,
    eos: u32,
    entry: &'static ModelEntry,
}

const SEED: u64 = 0xC0FFEE;
const DEFAULT_SYSTEM: &str = "You are a precise translation engine. Follow the instructions exactly.";

impl LocalGguf {
    /// Load the GGUF + tokenizer.json of `entry` from the model cache onto the best available
    /// device (CUDA / Metal when enabled, automatic CPU fallback if GPU device init or model
    /// allocation fails).
    pub fn load(entry: &'static ModelEntry, gguf_path: &Path, tokenizer_path: &Path) -> Result<Self, AiError> {
        let device = select_device();
        let tried_gpu = !device.is_cpu();
        match Self::load_on_device(entry, gguf_path, tokenizer_path, device) {
            Ok(loaded) => Ok(loaded),
            Err(err) if tried_gpu && !matches!(err, AiError::Io(_)) => Self::load_on_device(entry, gguf_path, tokenizer_path, Device::Cpu),
            Err(err) => Err(err),
        }
    }

    /// Load the GGUF + tokenizer.json of `entry` onto a specific `candle_core::Device`.
    pub fn load_on_device(entry: &'static ModelEntry, gguf_path: &Path, tokenizer_path: &Path, device: Device) -> Result<Self, AiError> {
        let mut file = File::open(gguf_path).map_err(AiError::Io)?;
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
        let eos = tokenizer
            .token_to_id("<|im_end|>")
            .or_else(|| tokenizer.token_to_id("<|endoftext|>"))
            .ok_or_else(|| AiError::Inference("tokenizer has no EOS token".into()))?;
        Ok(Self { weights, tokenizer, device, eos, entry })
    }

    /// ChatML wrap — Qwen2.5, Qwen3, and SmolLM2 all speak ChatML. For Qwen3, appends an empty
    /// `<think>\n\n</think>\n` prefix so structured tasks return immediately without wasting
    /// token budget on chain-of-thought.
    fn chat(&self, system: &str, prompt: &str) -> String {
        let assistant_prefix = if self.entry.arch == Arch::Qwen3 { "<think>\n\n</think>\n" } else { "" };
        format!("<|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n{prompt}<|im_end|>\n<|im_start|>assistant\n{assistant_prefix}")
    }

    /// Generate with an optional custom system prompt and cooperative cancellation callback
    /// polled every 4 tokens (`cancel()` returning `false` stops with [`AiError::Cancelled`]).
    pub fn generate_cancellable(&mut self, system: &str, prompt: &str, opts: &GenOpts, cancel: &mut dyn FnMut() -> bool) -> Result<String, AiError> {
        self.weights.clear_kv_cache();
        let text = self.chat(system, prompt);
        let encoding = self.tokenizer.encode(text, true).map_err(|e| AiError::Inference(format!("encode failed: {e}")))?;
        let mut tokens: Vec<u32> = encoding.get_ids().to_vec();

        let temp = if opts.temperature <= 0.02 { None } else { Some(f64::from(opts.temperature)) };
        let mut sampler = LogitsProcessor::new(SEED, temp, None);

        let mut pos = 0usize;
        let mut generated: Vec<u32> = Vec::with_capacity(opts.max_tokens.min(4096) as usize);
        let mut hit_eos = false;
        for step in 0..opts.max_tokens {
            if step % 4 == 0 && !cancel() {
                return Err(AiError::Cancelled);
            }
            let input_len = tokens.len() - pos;
            let input =
                Tensor::new(&tokens[pos..], &self.device).and_then(|t| t.reshape((1, t.dims1()?))).map_err(|e| AiError::Inference(e.to_string()))?;
            let logits = self.weights.forward(&input, pos).map_err(|e| AiError::Inference(e.to_string()))?;
            pos += input_len;
            let logits = logits.i(0).map_err(|e| AiError::Inference(e.to_string()))?;
            let next = sampler.sample(&logits).map_err(|e| AiError::Inference(e.to_string()))?;
            if next == self.eos {
                hit_eos = true;
                break;
            }
            tokens.push(next);
            generated.push(next);
        }
        if !hit_eos {
            return Err(AiError::Inference(format!("generation hit max_tokens ({}) without EOS", opts.max_tokens)));
        }
        let decoded = self.tokenizer.decode(&generated, true).map_err(|e| AiError::Inference(format!("decode failed: {e}")))?;
        if self.entry.arch == Arch::Qwen3 { finalize_qwen3_output(&decoded) } else { Ok(decoded) }
    }
}

impl Provider for LocalGguf {
    fn name(&self) -> String {
        format!("local: {}", self.entry.name)
    }

    fn complete(&mut self, prompt: &str, opts: &GenOpts) -> Result<String, AiError> {
        self.generate_cancellable(DEFAULT_SYSTEM, prompt, opts, &mut || true)
    }

    fn complete_with_system(&mut self, system: &str, prompt: &str, opts: &GenOpts) -> Result<String, AiError> {
        let sys = if system.trim().is_empty() { DEFAULT_SYSTEM } else { system };
        self.generate_cancellable(sys, prompt, opts, &mut || true)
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
    use super::{finalize_qwen3_output, strip_think_blocks};
    use crate::error::AiError;

    #[test]
    fn strip_think_blocks_removes_reasoning_tags() {
        assert_eq!(strip_think_blocks("<think>step 1\nstep 2</think>\n{\"ok\":true}"), "{\"ok\":true}");
        assert_eq!(strip_think_blocks("  <think>hidden</think> final"), "final");
        assert_eq!(strip_think_blocks("plain text"), "plain text");
        // Literal `<think>` tags inside JSON or body text must be preserved untouched.
        assert_eq!(strip_think_blocks("{\"tag\":\"<think>literal</think>\"}"), "{\"tag\":\"<think>literal</think>\"}");
        assert_eq!(strip_think_blocks("before <think>unclosed"), "before <think>unclosed");
    }

    #[test]
    fn finalize_qwen3_output_rejects_reasoning_only_completions() {
        assert_eq!(finalize_qwen3_output("<think>thoughts</think>\n{\"ok\":true}").unwrap(), "{\"ok\":true}");
        assert!(matches!(finalize_qwen3_output("<think>unclosed"), Err(AiError::Inference(_))));
        assert!(matches!(finalize_qwen3_output("<think>only reasoning</think>   "), Err(AiError::Inference(_))));
    }
}
