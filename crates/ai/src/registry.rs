//! The curated model registry — a hand-maintained table, compiled in.
//! Runtime-fetching this list would make our supply chain un-auditable.
//!
//! Curation rule: **permissive licenses only** (the suite is MIT OR
//! Apache-2.0 and commercial users run it). CC-BY-NC models like NLLB-200
//! are excluded by policy; their absence is deliberate.
//!
//! `sha256` may be `None`: Hugging Face serves the LFS digest in the
//! `X-Linked-ETag` header of the resolve redirect, which [`crate::fetch`]
//! uses as the expected checksum. We only hard-code a hash when we've
//! verified it ourselves — never a guessed one.

use crate::probe::MachineCaps;

/// Model quality tier — higher is better output, bigger download.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    Tiny,
    Small,
    Medium,
    Large,
}

/// Which candle architecture loads the GGUF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    Qwen2,
    Qwen3,
    Llama,
}

/// One downloadable model.
#[derive(Clone, Copy, Debug)]
pub struct ModelEntry {
    /// Stable identifier stored in settings (`"qwen2.5-1.5b-q4km"`).
    pub id: &'static str,
    /// Display name for the picker.
    pub name: &'static str,
    /// Canonical download URL (Hugging Face `resolve` endpoint).
    pub url: &'static str,
    /// Filename inside the model cache.
    pub file: &'static str,
    /// Companion tokenizer (needed by local inference; the GGUF ships
    /// vocab only, not the chat-time tokenizer.json).
    pub tokenizer_url: &'static str,
    /// Verified SHA-256 of the GGUF, when we have one.
    pub sha256: Option<&'static str>,
    /// Download size, MiB — shown to the user before they commit.
    pub size_mb: u64,
    /// Below this RAM the model is refused outright.
    pub min_ram_gb: f32,
    /// Recommended RAM for comfortable use.
    pub rec_ram_gb: f32,
    /// SPDX license id, displayed in the UI.
    pub license: &'static str,
    pub quality: Quality,
    pub arch: Arch,
    /// Human-readable language coverage for the picker.
    pub langs: &'static str,
}

/// The registry, smallest first.
pub static MODELS: &[ModelEntry] = &[
    ModelEntry {
        id: "qwen2.5-0.5b-q4km",
        name: "Qwen2.5 0.5B Instruct (Q4_K_M)",
        url: "https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/main/qwen2.5-0.5b-instruct-q4_k_m.gguf",
        file: "qwen2.5-0.5b-instruct-q4_k_m.gguf",
        tokenizer_url: "https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct/resolve/main/tokenizer.json",
        sha256: None,
        size_mb: 389,
        min_ram_gb: 2.0,
        rec_ram_gb: 4.0,
        license: "Apache-2.0",
        quality: Quality::Tiny,
        arch: Arch::Qwen2,
        langs: "29+ languages incl. EN/ZH/FR/DE/ES/JA/KO/RU",
    },
    ModelEntry {
        id: "smollm2-1.7b-q4km",
        name: "SmolLM2 1.7B Instruct (Q4_K_M)",
        url: "https://huggingface.co/bartowski/SmolLM2-1.7B-Instruct-GGUF/resolve/main/SmolLM2-1.7B-Instruct-Q4_K_M.gguf",
        file: "SmolLM2-1.7B-Instruct-Q4_K_M.gguf",
        tokenizer_url: "https://huggingface.co/HuggingFaceTB/SmolLM2-1.7B-Instruct/resolve/main/tokenizer.json",
        sha256: None,
        size_mb: 1033,
        min_ram_gb: 4.0,
        rec_ram_gb: 8.0,
        license: "Apache-2.0",
        quality: Quality::Small,
        arch: Arch::Llama,
        langs: "primarily EN/FR/DE/ES/IT",
    },
    ModelEntry {
        id: "qwen2.5-1.5b-q4km",
        name: "Qwen2.5 1.5B Instruct (Q4_K_M)",
        url: "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/91cad51170dc346986eccefdc2dd33a9da36ead9/qwen2.5-1.5b-instruct-q4_k_m.gguf",
        file: "qwen2.5-1.5b-instruct-q4_k_m.gguf",
        tokenizer_url: "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct/resolve/989aa7980e4cf806f80c7fef2b1adb7bc71aa306/tokenizer.json",
        sha256: Some("6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e"),
        size_mb: 1066,
        min_ram_gb: 4.0,
        rec_ram_gb: 8.0,
        license: "Apache-2.0",
        quality: Quality::Small,
        arch: Arch::Qwen2,
        langs: "29+ languages incl. EN/ZH/FR/DE/ES/JA/KO/RU",
    },
    ModelEntry {
        id: "qwen3-4b-q4km",
        name: "Qwen3 4B (Q4_K_M)",
        url: "https://huggingface.co/Qwen/Qwen3-4B-GGUF/resolve/bc640142c66e1fdd12af0bd68f40445458f3869b/Qwen3-4B-Q4_K_M.gguf",
        file: "Qwen3-4B-Q4_K_M.gguf",
        tokenizer_url: "https://huggingface.co/Qwen/Qwen3-4B/resolve/1cfa9a7208912126459214e8b04321603b3df60c/tokenizer.json",
        sha256: Some("7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5"),
        size_mb: 2382,
        min_ram_gb: 6.0,
        rec_ram_gb: 12.0,
        license: "Apache-2.0",
        quality: Quality::Medium,
        arch: Arch::Qwen3,
        langs: "100+ languages incl. EN/ZH/FR/DE/ES/JA/KO/RU",
    },
    ModelEntry {
        id: "qwen3-8b-q4km",
        name: "Qwen3 8B (Q4_K_M)",
        url: "https://huggingface.co/Qwen/Qwen3-8B-GGUF/resolve/7c41481f57cb95916b40956ab2f0b139b296d974/Qwen3-8B-Q4_K_M.gguf",
        file: "Qwen3-8B-Q4_K_M.gguf",
        tokenizer_url: "https://huggingface.co/Qwen/Qwen3-8B/resolve/b968826d9c46dd6066d109eabc6255188de91218/tokenizer.json",
        sha256: Some("d98cdcbd03e17ce47681435b5150e34c1417f50b5c0019dd560e4882c5745785"),
        size_mb: 4795,
        min_ram_gb: 12.0,
        rec_ram_gb: 16.0,
        license: "Apache-2.0",
        quality: Quality::Large,
        arch: Arch::Qwen3,
        langs: "100+ languages incl. EN/ZH/FR/DE/ES/JA/KO/RU",
    },
    // NOTE: Qwen2.5-3B was removed — its `qwen-research` license is
    // non-commercial and breaks the permissive-only rule above.
];

/// One downloadable file for a multi-file safetensors embedding model.
#[derive(Clone, Copy, Debug)]
pub struct EmbeddingFile {
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size_bytes: u64,
}

/// Curated local text-embedding model for semantic transcript search.
#[derive(Clone, Copy, Debug)]
pub struct EmbeddingModelEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub repo: &'static str,
    pub revision: &'static str,
    pub dim: usize,
    pub size_mb: u64,
    pub min_ram_gb: f32,
    pub license: &'static str,
    pub langs: &'static str,
    pub files: &'static [EmbeddingFile],
}

/// Curated permissive local embedding models (MIT / Apache-2.0 only).
pub static EMBEDDING_MODELS: &[EmbeddingModelEntry] = &[
    EmbeddingModelEntry {
        id: "bge-small-en-v1-5",
        name: "BGE Small EN v1.5 (33M)",
        repo: "BAAI/bge-small-en-v1.5",
        revision: "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a",
        dim: 384,
        size_mb: 128,
        min_ram_gb: 1.0,
        license: "MIT",
        langs: "English",
        files: &[
            EmbeddingFile {
                name: "config.json",
                url: "https://huggingface.co/BAAI/bge-small-en-v1.5/resolve/5c38ec7c405ec4b44b94cc5a9bb96e735b38267a/config.json",
                sha256: "094f8e891b932f2000c92cfc663bac4c62069f5d8af5b5278c4306aef3084750",
                size_bytes: 743,
            },
            EmbeddingFile {
                name: "tokenizer.json",
                url: "https://huggingface.co/BAAI/bge-small-en-v1.5/resolve/5c38ec7c405ec4b44b94cc5a9bb96e735b38267a/tokenizer.json",
                sha256: "d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66",
                size_bytes: 711396,
            },
            EmbeddingFile {
                name: "model.safetensors",
                url: "https://huggingface.co/BAAI/bge-small-en-v1.5/resolve/5c38ec7c405ec4b44b94cc5a9bb96e735b38267a/model.safetensors",
                sha256: "3c9f31665447c8911517620762200d2245a2518d6e7208acc78cd9db317e21ad",
                size_bytes: 133466304,
            },
        ],
    },
    EmbeddingModelEntry {
        id: "snowflake-arctic-embed-m-v2-0",
        name: "Snowflake Arctic Embed M v2.0 (multilingual)",
        repo: "Snowflake/snowflake-arctic-embed-m-v2.0",
        revision: "95c2741480856aa9666782eb4afe11959938017f",
        dim: 768,
        size_mb: 1181,
        min_ram_gb: 3.0,
        license: "Apache-2.0",
        langs: "75+ languages",
        files: &[
            EmbeddingFile {
                name: "config.json",
                url: "https://huggingface.co/Snowflake/snowflake-arctic-embed-m-v2.0/resolve/95c2741480856aa9666782eb4afe11959938017f/config.json",
                sha256: "2e0b386e7a826903b06c301f8d4dde2ac6279f7ccd3ea11f3911019a1ee0bc05",
                size_bytes: 971,
            },
            EmbeddingFile {
                name: "tokenizer.json",
                url: "https://huggingface.co/Snowflake/snowflake-arctic-embed-m-v2.0/resolve/95c2741480856aa9666782eb4afe11959938017f/tokenizer.json",
                sha256: "f1cc44ad7faaeec47241864835473fd5403f2da94673f3f764a77ebcb0a803ec",
                size_bytes: 17083009,
            },
            EmbeddingFile {
                name: "model.safetensors",
                url: "https://huggingface.co/Snowflake/snowflake-arctic-embed-m-v2.0/resolve/95c2741480856aa9666782eb4afe11959938017f/model.safetensors",
                sha256: "3d80d4727ac8759fb8624b690697c053a3d1992120111dc4a71178e608c26604",
                size_bytes: 1221487872,
            },
        ],
    },
];

/// Look up a model by stable id.
pub fn by_id(id: &str) -> Option<&'static ModelEntry> {
    MODELS.iter().find(|m| m.id == id)
}

/// Look up a curated embedding model by stable id.
pub fn embedding_by_id(id: &str) -> Option<&'static EmbeddingModelEntry> {
    EMBEDDING_MODELS.iter().find(|m| m.id == id)
}

/// Whether `entry` can run at all on this machine.
pub fn fits(caps: &MachineCaps, entry: &ModelEntry) -> bool {
    let ram_ok = caps.ram_gb >= entry.min_ram_gb;
    let disk_ok = caps.disk_free_gb >= entry.size_mb as f32 / 1024.0 * 1.3; // file + headroom
    ram_ok && disk_ok
}

/// The default suggestion for `caps`: best quality that fits, preferring
/// 8B on high-VRAM workstations, 4B on mid-high machines, 1.5B mid-range,
/// 0.5B on small ones. Returns `None` when nothing fits — the UI then says
/// so honestly instead of offering a download that can't run.
pub fn suggest(caps: &MachineCaps) -> Option<&'static ModelEntry> {
    let capable: Vec<&ModelEntry> = MODELS.iter().filter(|m| fits(caps, m)).collect();
    let best_allowed = if caps.vram_gb.is_some_and(|v| v >= 10.0) || caps.ram_gb >= 32.0 {
        Quality::Large
    } else if caps.vram_gb.is_some_and(|v| v >= 6.0) || caps.ram_gb >= 16.0 {
        Quality::Medium
    } else if caps.ram_gb >= 8.0 {
        Quality::Small
    } else {
        Quality::Tiny
    };
    capable.into_iter().filter(|m| m.quality <= best_allowed).max_by_key(|m| m.quality)
}
