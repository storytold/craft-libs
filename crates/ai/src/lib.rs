//! craft-ai — AI provider abstraction for the Craft suite.
//!
//! See `README.md` for the design: BYO API provider (OpenAI-compatible) +
//! one-click local models with capability detection.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod embed;
mod error;
mod provider;
mod registry;
mod translate;

#[cfg(not(target_arch = "wasm32"))]
pub mod fetch;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(feature = "local")]
pub mod local;
// `MachineCaps` is portable data the registry needs on every target; only
// the OS probe itself is native-only.
pub mod probe;

pub use embed::{Embedder, HashingEmbedder};
pub use error::AiError;
pub use provider::{GenOpts, Provider, ProviderInfo, is_loopback_url};
#[cfg(not(target_arch = "wasm32"))]
pub use provider::{LocalhostOpenAiCompat, OpenAiCompat};
pub use registry::{Arch, EMBEDDING_MODELS, EmbeddingFile, EmbeddingModelEntry, MODELS, ModelEntry, Quality, by_id, embedding_by_id, fits, suggest};
pub use translate::{PdfGrammar, Segment, TranslateGrammar, is_protected_token, segment, translate_segments};
