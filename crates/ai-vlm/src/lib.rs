//! Vision-language recognition shared by the Craft apps.
//!
//! The crate is platform-free and network-free at rest. It provides:
//!
//! - [`provider`]: the [`Recognizer`] protocol (image bytes + media type + instruction → text),
//!   built-in table-OCR and handwriting-math prompts, and a deterministic [`FakeRecognizer`].
//! - [`request`]: bounded image input. Length, magic, declared media type and the header's
//!   dimensions must agree before any backend encodes or sends a byte.
//! - `openai` (feature `http`, not on wasm32): an OpenAI-compatible vision endpoint (OpenAI,
//!   Azure, Ollama, LM Studio, llama.cpp's server). The image travels as a `data:` URL; nothing
//!   is fetched at startup. A remote endpoint must be `https://`; plain `http://` is only
//!   allowed on loopback.
//! - `local` (feature `local`): the local Qwen3-VL GGUF policy — a pinned manifest, a model
//!   folder, an installed-state check before every request, and a loopback-only server adapter.
//! - [`manifest`], [`consent`], [`download`]: a hostile-input-safe model manifest, the
//!   disclosure and explicit accept a download needs, and a verified download loop. The built-in
//!   HTTPS transport, `download::HttpTransport`, needs feature `download`. Weights are never
//!   committed or shipped.
//!
//! Consumers implement nothing but a prompt parse: table OCR reads the JSON the
//! [`TABLE_PROMPT`] asks for; handwriting math hands the [`MATH_PROMPT`] answer to an equation
//! parser. The app owns the model panel, the file picker and the worker thread.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod consent;
pub mod download;
pub mod error;
pub mod manifest;
pub mod provider;
pub mod request;

#[cfg(not(target_arch = "wasm32"))]
pub mod http;
#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
pub mod openai;

#[cfg(all(not(target_arch = "wasm32"), feature = "local"))]
pub mod local;

pub use consent::{Acceptance, Consent, Decision, Disclosure, FileDisclosure, fingerprint};
pub use download::{DownloadError, Transport, TransportError, download_with};
pub use error::VlmError;
#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
pub use http::{HttpClient, HttpError, UreqClient};
#[cfg(all(not(target_arch = "wasm32"), feature = "local"))]
pub use local::LocalVlm;
pub use manifest::{
    MAX_FIELD_CHARS, MAX_FILE_BYTES, MAX_FILES, MAX_ID_BYTES, ModelFile, ModelManifest, ModelState, ModelStatus, QWEN3_VL_2B_ID,
    QWEN3_VL_2B_REVISION, SIDECAR, VerifyError, check_dir, model_dir, model_url_allowed, qwen3_vl_2b, sha256_file, sha256_hex, verify_file,
    verify_path,
};
#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
pub use openai::{MAX_RESPONSE_BYTES, OpenAiVision, data_url, is_loopback, parse_completion};
pub use provider::{FakeRecognizer, MATH_PROMPT, Recognizer, TABLE_PROMPT};
pub use request::{
    MAX_ANSWER_CHARS, MAX_IMAGE_BYTES, MAX_IMAGE_PIXELS, MAX_IMAGE_SIDE, MAX_PROMPT_CHARS, MediaType, ValidatedImage, VisionRequest, clean_text,
};
