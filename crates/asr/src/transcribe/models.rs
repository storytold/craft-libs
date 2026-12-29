//! The speech model catalogue and the model store.
//!
//! An app downloads a model on first use, after the user confirms (size, source URL and licence),
//! into `<models dir>/<id>/`. Models are never bundled or committed. Every file is pinned to a
//! verified Hugging Face revision and checked against its SHA-256 before it is used.
//! [`ModelInfo::manifest`] hands an entry to craft-asr's consent and download path.
//!
//! All curated models carry permissive, commercially usable open-weight licences (`MIT` or
//! `Apache-2.0`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The role a downloadable speech-pipeline model serves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelRole {
    /// Automatic speech recognition (Whisper / Distil-Whisper).
    #[default]
    Asr,
    /// Neural voice activity detection (Silero VAD).
    Vad,
    /// Neural forced word alignment (Qwen3-ForcedAligner).
    Aligner,
    /// Neural speaker embedding extraction for diarization (ECAPA-TDNN).
    Diarizer,
}

/// Hardware footprint and speed estimates shown in the model selector UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelResources {
    /// Approximate parameter count in millions (`0` for sub-million models such as Silero VAD).
    pub params_m: u32,
    /// Estimated peak system RAM (MiB) during CPU inference.
    pub ram_mb: u32,
    /// Estimated peak VRAM (MiB) during FP16/BF16 GPU inference.
    pub vram_mb: u32,
    /// Mel spectrogram bin count (`80` or `128` for ASR/aligner, `0` if raw waveform).
    pub mel_bins: usize,
    /// Concise human-readable relative speed indicator for the UI.
    pub speed_hint: &'static str,
}

/// One file of a model.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ModelFile {
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

/// A downloadable speech model.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ModelInfo {
    pub id: &'static str,
    pub name: &'static str,
    /// Recognises languages other than English (and detects the language).
    pub multilingual: bool,
    pub description: &'static str,
    pub license: &'static str,
    pub license_url: &'static str,
    /// Single SPDX licence identifier recorded in [`crate::ModelManifest`].
    pub spdx_license: &'static str,
    pub author: &'static str,
    /// Human-readable source page.
    pub source: &'static str,
    /// The Hugging Face repository (`owner/name`) every file comes from.
    pub repo: &'static str,
    /// The revision every file URL is pinned to.
    pub revision: &'static str,
    /// Which pipeline stage uses this model.
    pub role: ModelRole,
    /// Estimated parameter count, RAM/VRAM footprint, and speed hint.
    pub resources: ModelResources,
    pub files: &'static [ModelFile],
}

impl ModelInfo {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The entry as a [`crate::ModelManifest`], so [`crate::Consent`] and
    /// [`crate::download_with`] can install it. The manifest lists the same files, sizes, digests
    /// and URLs, and records the model's SPDX licence identifier.
    pub fn manifest(&self) -> crate::ModelManifest {
        crate::ModelManifest {
            id: self.id.to_string(),
            name: self.name.to_string(),
            repo: self.repo.to_string(),
            revision: self.revision.to_string(),
            license: self.spdx_license.to_string(),
            source_url: self.source.to_string(),
            files: self
                .files
                .iter()
                .map(|f| crate::ModelFile { name: f.name.to_string(), bytes: f.size, sha256: f.sha256.to_string(), url: f.url.to_string() })
                .collect(),
        }
    }
}

const WHISPER_LICENSE: &str = "MIT (OpenAI Whisper weights); Hugging Face conversion: Apache-2.0";
const WHISPER_MIT_LICENSE: &str = "MIT (OpenAI Whisper weights)";
const WHISPER_LICENSE_URL: &str = "https://github.com/openai/whisper/blob/main/LICENSE";
const OPENAI_AUTHOR: &str = "OpenAI";
const APACHE_2_URL: &str = "https://www.apache.org/licenses/LICENSE-2.0";

macro_rules! hf_repo {
    ($repo:literal, $rev:literal, $name:literal, $sha:literal, $size:expr) => {
        ModelFile { name: $name, url: concat!("https://huggingface.co/", $repo, "/resolve/", $rev, "/", $name), sha256: $sha, size: $size }
    };
}

const TOKENIZER_MULTI: &str = "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566";

/// Well-known auxiliary model IDs used by optional neural pipeline stages.
pub const SILERO_VAD_ID: &str = "silero-vad-v5";
pub const QWEN3_ALIGNER_ID: &str = "qwen3-forced-aligner-0-6b";
pub const ECAPA_DIARIZER_ID: &str = "ecapa-tdnn-voxceleb";

static CATALOGUE: &[ModelInfo] = &[
    ModelInfo {
        id: "whisper-tiny",
        name: "Whisper tiny (multilingual)",
        multilingual: true,
        description: "39 M parameters. Fastest; fine for clear speech, rough on noisy audio.",
        license: WHISPER_LICENSE,
        license_url: WHISPER_LICENSE_URL,
        spdx_license: "Apache-2.0",
        author: OPENAI_AUTHOR,
        source: "https://huggingface.co/openai/whisper-tiny",
        repo: "openai/whisper-tiny",
        revision: "169d4a4341b33bc18d8881c4b69c2e104e1cc0af",
        role: ModelRole::Asr,
        resources: ModelResources { params_m: 39, ram_mb: 250, vram_mb: 200, mel_bins: 80, speed_hint: "Fastest (~10x RT CPU, >100x GPU)" },
        files: &[
            hf_repo!(
                "openai/whisper-tiny",
                "169d4a4341b33bc18d8881c4b69c2e104e1cc0af",
                "config.json",
                "ffdccec4f3211f4c63310f2b7098f309fe70f3952cedc5e4d11e43f5b2379b98",
                1983
            ),
            hf_repo!(
                "openai/whisper-tiny",
                "169d4a4341b33bc18d8881c4b69c2e104e1cc0af",
                "generation_config.json",
                "a5d5325911f16e74001a72fa13d6e208eee51548f994646de1f4b4cc8b35b512",
                3747
            ),
            hf_repo!(
                "openai/whisper-tiny",
                "169d4a4341b33bc18d8881c4b69c2e104e1cc0af",
                "tokenizer.json",
                "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566",
                2480466
            ),
            hf_repo!(
                "openai/whisper-tiny",
                "169d4a4341b33bc18d8881c4b69c2e104e1cc0af",
                "model.safetensors",
                "7ebd0e69e78190ffe1438491fa05cc1f5c1aa3a4c4db3bc1723adbb551ea2395",
                151061672
            ),
        ],
    },
    ModelInfo {
        id: "whisper-base",
        name: "Whisper base (multilingual)",
        multilingual: true,
        description: "74 M parameters. Good CPU balance of speed and accuracy.",
        license: WHISPER_LICENSE,
        license_url: WHISPER_LICENSE_URL,
        spdx_license: "Apache-2.0",
        author: OPENAI_AUTHOR,
        source: "https://huggingface.co/openai/whisper-base",
        repo: "openai/whisper-base",
        revision: "e37978b90ca9030d5170a5c07aadb050351a65bb",
        role: ModelRole::Asr,
        resources: ModelResources { params_m: 74, ram_mb: 450, vram_mb: 320, mel_bins: 80, speed_hint: "Fast (~5x RT CPU, >80x GPU)" },
        files: &[
            hf_repo!(
                "openai/whisper-base",
                "e37978b90ca9030d5170a5c07aadb050351a65bb",
                "config.json",
                "a153c53883a6799b6f056b4a8d1a515c9926d03994682ba88a7616618d7da0c1",
                1983
            ),
            hf_repo!(
                "openai/whisper-base",
                "e37978b90ca9030d5170a5c07aadb050351a65bb",
                "generation_config.json",
                "444b3f636d2fff89dd9ecf549e2a085b61f7ff0fa0246d4628bac6a3b8cc9ba4",
                3807
            ),
            hf_repo!(
                "openai/whisper-base",
                "e37978b90ca9030d5170a5c07aadb050351a65bb",
                "tokenizer.json",
                "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566",
                2480466
            ),
            hf_repo!(
                "openai/whisper-base",
                "e37978b90ca9030d5170a5c07aadb050351a65bb",
                "model.safetensors",
                "07cadb9f25677c8d50df603e66a98fbd842cce45047139baeb16e6219a1e807b",
                290403936
            ),
        ],
    },
    ModelInfo {
        id: "whisper-small",
        name: "Whisper small (multilingual)",
        multilingual: true,
        description: "244 M parameters. Accurate on CPU; about 4x slower than base.",
        license: WHISPER_LICENSE,
        license_url: WHISPER_LICENSE_URL,
        spdx_license: "Apache-2.0",
        author: OPENAI_AUTHOR,
        source: "https://huggingface.co/openai/whisper-small",
        repo: "openai/whisper-small",
        revision: "973afd24965f72e36ca33b3055d56a652f456b4d",
        role: ModelRole::Asr,
        resources: ModelResources { params_m: 244, ram_mb: 1300, vram_mb: 750, mel_bins: 80, speed_hint: "Balanced (~1.5x RT CPU, ~50x GPU)" },
        files: &[
            hf_repo!(
                "openai/whisper-small",
                "973afd24965f72e36ca33b3055d56a652f456b4d",
                "config.json",
                "e6a2b489da1b5aed65a8eb8d1e7466fa867ad5643a8bc138ba708bd56b2875c4",
                1967
            ),
            hf_repo!(
                "openai/whisper-small",
                "973afd24965f72e36ca33b3055d56a652f456b4d",
                "generation_config.json",
                "71565b8ef50d0bf7a1193ed4bbed195b94e70c18894d81bba2f1233dcec3ab53",
                3868
            ),
            hf_repo!(
                "openai/whisper-small",
                "973afd24965f72e36ca33b3055d56a652f456b4d",
                "tokenizer.json",
                "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566",
                2480466
            ),
            hf_repo!(
                "openai/whisper-small",
                "973afd24965f72e36ca33b3055d56a652f456b4d",
                "model.safetensors",
                "1d7734884874f1a1513ed9aa760a4f8e97aaa02fd6d93a3a85d27b2ae9ca596b",
                966995080
            ),
        ],
    },
    ModelInfo {
        id: "whisper-large-v3-turbo",
        name: "Whisper Large v3 Turbo (multilingual)",
        multilingual: true,
        description: "809 M parameters (128-mel, 4 decoder layers). Flagship accuracy & fast GPU inference across 99 languages.",
        license: WHISPER_MIT_LICENSE,
        license_url: WHISPER_LICENSE_URL,
        spdx_license: "MIT",
        author: OPENAI_AUTHOR,
        source: "https://huggingface.co/openai/whisper-large-v3-turbo",
        repo: "openai/whisper-large-v3-turbo",
        revision: "41f01f3fe87f28c78e2fbf8b568835947dd65ed9",
        role: ModelRole::Asr,
        resources: ModelResources { params_m: 809, ram_mb: 3600, vram_mb: 2100, mel_bins: 128, speed_hint: "Flagship (~0.5x RT CPU, ~35x GPU)" },
        files: &[
            hf_repo!(
                "openai/whisper-large-v3-turbo",
                "41f01f3fe87f28c78e2fbf8b568835947dd65ed9",
                "config.json",
                "c5b526b3e3cd64cd8940dabb45e8ba726629e22d8ed389c29b552f9140daf04a",
                1256
            ),
            hf_repo!(
                "openai/whisper-large-v3-turbo",
                "41f01f3fe87f28c78e2fbf8b568835947dd65ed9",
                "generation_config.json",
                "cce11bfe3aaa6ae9e072ea2637caaec8795e68d9b67e655a5af16ee509681a4c",
                3772
            ),
            hf_repo!(
                "openai/whisper-large-v3-turbo",
                "41f01f3fe87f28c78e2fbf8b568835947dd65ed9",
                "tokenizer.json",
                "297b13372ac43916285644fb9687add3cc62ee2a1adb60da3dc25cc94c1871fd",
                2710337
            ),
            hf_repo!(
                "openai/whisper-large-v3-turbo",
                "41f01f3fe87f28c78e2fbf8b568835947dd65ed9",
                "model.safetensors",
                "542566a422ae4f3fd23f1ba11add198fca01bbf82e66e6a2857b3f608b1eb9d1",
                1617824864
            ),
        ],
    },
    ModelInfo {
        id: "distil-whisper-large-v3-5",
        name: "Distil-Whisper Large v3.5 (English-fast)",
        multilingual: false,
        description: "756 M parameters (128-mel, 2 decoder layers). Distilled from Large v3 for high-speed English dialogue.",
        license: "MIT (Hugging Face Distil-Whisper)",
        license_url: "https://github.com/huggingface/distil-whisper/blob/main/LICENSE",
        spdx_license: "MIT",
        author: "Hugging Face (Distil-Whisper)",
        source: "https://huggingface.co/distil-whisper/distil-large-v3.5",
        repo: "distil-whisper/distil-large-v3.5",
        revision: "728a7691f3ff1d3d971528d3203a6e9559165d41",
        role: ModelRole::Asr,
        resources: ModelResources { params_m: 756, ram_mb: 3500, vram_mb: 2000, mel_bins: 128, speed_hint: "Fast English (~0.7x RT CPU, ~50x GPU)" },
        files: &[
            hf_repo!(
                "distil-whisper/distil-large-v3.5",
                "728a7691f3ff1d3d971528d3203a6e9559165d41",
                "config.json",
                "515a10a9979258d3fc71cf79b2cd055c189f07d78879a15bd9bc282673308b85",
                1249
            ),
            hf_repo!(
                "distil-whisper/distil-large-v3.5",
                "728a7691f3ff1d3d971528d3203a6e9559165d41",
                "generation_config.json",
                "b521c66612bd95be36c154f2d3904f6e4ea3be481a18a48f293d66791f60cf98",
                4249
            ),
            hf_repo!(
                "distil-whisper/distil-large-v3.5",
                "728a7691f3ff1d3d971528d3203a6e9559165d41",
                "tokenizer.json",
                "b3c8202bbf06d8ee4232c5984baa563784ac4737e2e7fdc42fa180200d3cfcdb",
                2480645
            ),
            hf_repo!(
                "distil-whisper/distil-large-v3.5",
                "728a7691f3ff1d3d971528d3203a6e9559165d41",
                "model.safetensors",
                "76ec9f754fc4b4810845dc36b71d1897c1342e702810c179e1569690084cfb0c",
                3025686376
            ),
        ],
    },
];

/// Optional neural pipeline models (VAD, forced alignment, speaker diarization).
static AUXILIARY_CATALOGUE: &[ModelInfo] = &[
    ModelInfo {
        id: SILERO_VAD_ID,
        name: "Silero VAD v5 (neural speech detector)",
        multilingual: true,
        description: "0.6 M parameters (1.2 MB). Filters silence and music before Whisper to prevent hallucinations and tighten pauses.",
        license: "MIT (Silero Team)",
        license_url: "https://github.com/snakers4/silero-vad/blob/master/LICENSE",
        spdx_license: "MIT",
        author: "Silero Team",
        source: "https://huggingface.co/idle-intelligence/silero-vad-v5-safetensors",
        repo: "idle-intelligence/silero-vad-v5-safetensors",
        revision: "d721bc641092d7f6a0215c917c58eb30528abf25",
        role: ModelRole::Vad,
        resources: ModelResources { params_m: 1, ram_mb: 16, vram_mb: 16, mel_bins: 0, speed_hint: ">200x RT CPU" },
        files: &[
            hf_repo!(
                "idle-intelligence/silero-vad-v5-safetensors",
                "d721bc641092d7f6a0215c917c58eb30528abf25",
                "config.json",
                "1bad1ea3b26a310f343c3bd4517fa4ad5271c0b79f3138ee9a65dbf0f020dcce",
                117
            ),
            hf_repo!(
                "idle-intelligence/silero-vad-v5-safetensors",
                "d721bc641092d7f6a0215c917c58eb30528abf25",
                "silero-vad-v5.safetensors",
                "6672fa92efad727b2124df0da8fe9021c589b66416f8d07d4eb07f086d92dcd0",
                1239836
            ),
        ],
    },
    ModelInfo {
        id: QWEN3_ALIGNER_ID,
        name: "Qwen3-ForcedAligner 0.6B (11 languages)",
        multilingual: true,
        description: "0.6 B parameters. Single-pass neural forced aligner for cut-exact word boundaries across 11 languages.",
        license: "Apache-2.0 (Alibaba Qwen)",
        license_url: APACHE_2_URL,
        spdx_license: "Apache-2.0",
        author: "Qwen",
        source: "https://huggingface.co/Qwen/Qwen3-ForcedAligner-0.6B",
        repo: "Qwen/Qwen3-ForcedAligner-0.6B",
        revision: "c7cbfc2048c462b0d63a45797104fc9db3ad62b7",
        role: ModelRole::Aligner,
        resources: ModelResources { params_m: 600, ram_mb: 2400, vram_mb: 1600, mel_bins: 128, speed_hint: "~1x RT CPU, >40x GPU" },
        files: &[
            hf_repo!(
                "Qwen/Qwen3-ForcedAligner-0.6B",
                "c7cbfc2048c462b0d63a45797104fc9db3ad62b7",
                "config.json",
                "d616c65d46c4b90bdc651b0a0963ea932732241140f337f9bb6b0335a9c8ef09",
                5982
            ),
            hf_repo!(
                "Qwen/Qwen3-ForcedAligner-0.6B",
                "c7cbfc2048c462b0d63a45797104fc9db3ad62b7",
                "vocab.json",
                "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
                2776833
            ),
            hf_repo!(
                "Qwen/Qwen3-ForcedAligner-0.6B",
                "c7cbfc2048c462b0d63a45797104fc9db3ad62b7",
                "merges.txt",
                "8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5",
                1671853
            ),
            hf_repo!(
                "Qwen/Qwen3-ForcedAligner-0.6B",
                "c7cbfc2048c462b0d63a45797104fc9db3ad62b7",
                "model.safetensors",
                "47831d0e82f96b20e9034dba01a075ee06436654719f6a68289e49f1b65ce0e7",
                1835544544
            ),
        ],
    },
    ModelInfo {
        id: ECAPA_DIARIZER_ID,
        name: "ECAPA-TDNN VoxCeleb (speaker embeddings)",
        multilingual: true,
        description: "20.8 M parameters (83 MB). Neural 192-d speaker embeddings for accurate multi-speaker diarization and cross-clip matching.",
        license: "Apache-2.0 (SpeechBrain)",
        license_url: APACHE_2_URL,
        spdx_license: "Apache-2.0",
        author: "SpeechBrain",
        source: "https://huggingface.co/Mixpeek/spkrec-ecapa-voxceleb-safetensors",
        repo: "Mixpeek/spkrec-ecapa-voxceleb-safetensors",
        revision: "b52cb3f5133c7f205f1492f5751c9f8a0572af85",
        role: ModelRole::Diarizer,
        resources: ModelResources { params_m: 21, ram_mb: 180, vram_mb: 120, mel_bins: 80, speed_hint: ">30x RT CPU, >150x GPU" },
        files: &[hf_repo!(
            "Mixpeek/spkrec-ecapa-voxceleb-safetensors",
            "b52cb3f5133c7f205f1492f5751c9f8a0572af85",
            "embedding_model.safetensors",
            "bf1c1b3420321f17a099f220cac3adab1f86ae4f6eac845f8e26d18b31d24ecb",
            83249544
        )],
    },
];

/// The default ASR model.
pub const DEFAULT_MODEL: &str = "whisper-base";

/// All downloadable ASR models.
pub fn catalogue() -> &'static [ModelInfo] {
    CATALOGUE
}

/// Optional auxiliary speech models (neural VAD, forced aligner, speaker diarizer).
pub fn auxiliary_catalogue() -> &'static [ModelInfo] {
    AUXILIARY_CATALOGUE
}

/// Every curated speech-pipeline model across ASR, VAD, forced alignment, and diarization.
pub fn all_models() -> Vec<&'static ModelInfo> {
    CATALOGUE.iter().chain(AUXILIARY_CATALOGUE.iter()).collect()
}

/// All curated models matching `role`.
pub fn by_role(role: ModelRole) -> Vec<&'static ModelInfo> {
    all_models().into_iter().filter(|m| m.role == role).collect()
}

/// Look up an ASR model by id.
pub fn find(id: &str) -> Option<&'static ModelInfo> {
    CATALOGUE.iter().find(|m| m.id == id)
}

/// Look up any curated speech-pipeline model (ASR or auxiliary) by id.
pub fn find_any(id: &str) -> Option<&'static ModelInfo> {
    CATALOGUE.iter().chain(AUXILIARY_CATALOGUE.iter()).find(|m| m.id == id)
}

/// Where model `m` lives under `models_dir`.
pub fn model_dir(models_dir: &Path, m: &ModelInfo) -> PathBuf {
    models_dir.join(m.id)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['/', '\\'])
        && !matches!(name, "." | "..")
        && Path::new(name).components().count() == 1
        && Path::new(name).file_name().is_some_and(|part| part == name)
}

fn valid_file(path: &Path, file: &ModelFile) -> bool {
    if !valid_name(file.name) || !std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() == file.size) {
        return false;
    }
    crate::manifest::sha256_file(path).is_ok_and(|(len, sha)| len == file.size && sha.eq_ignore_ascii_case(file.sha256))
}

/// All files present and matching their pinned size and SHA-256.
pub fn installed(models_dir: &Path, m: &ModelInfo) -> bool {
    let d = model_dir(models_dir, m);
    m.files.iter().all(|f| valid_file(&d.join(f.name), f))
}

/// Bytes still to download for `m` (files already present are skipped).
pub fn missing_bytes(models_dir: &Path, m: &ModelInfo) -> u64 {
    let d = model_dir(models_dir, m);
    m.files.iter().filter(|f| !valid_file(&d.join(f.name), f)).map(|f| f.size).sum()
}

/// The tokenizer shared by the multilingual Whisper v1/v2 models (`tiny`, `base`, `small`).
pub fn shared_tokenizer_sha() -> &'static str {
    TOKENIZER_MULTI
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_is_pinned_and_checksummed() {
        assert!(find(DEFAULT_MODEL).is_some());
        assert!(find("whisper-large-v3-turbo").is_some());
        assert!(find("distil-whisper-large-v3-5").is_some());
        assert!(find_any(SILERO_VAD_ID).is_some());
        assert!(find_any(QWEN3_ALIGNER_ID).is_some());
        assert!(find_any(ECAPA_DIARIZER_ID).is_some());
        for m in all_models() {
            assert!(m.size() > 1_000_000, "{}", m.id);
            assert!(matches!(m.spdx_license, "MIT" | "Apache-2.0"), "{} must use permissive license, got {}", m.id, m.spdx_license);
            for f in m.files {
                assert!(crate::model_url_allowed(f.url), "{}", f.url);
                assert!(f.url.contains("/resolve/") && f.url.ends_with(f.name), "{}", f.url);
                assert_eq!(f.sha256.len(), 64, "{}", f.name);
                assert!(f.sha256.bytes().all(|b| b.is_ascii_hexdigit()), "{}", f.name);
                if matches!(m.id, "whisper-tiny" | "whisper-base" | "whisper-small") && f.name == "tokenizer.json" {
                    assert_eq!(f.sha256, shared_tokenizer_sha());
                }
            }
        }
    }

    #[test]
    fn catalogue_manifests_install_what_the_catalogue_checks() {
        for m in all_models() {
            let manifest = m.manifest();
            assert_eq!(manifest.validate(), Ok(()), "{}", m.id);
            assert_eq!(manifest.total_bytes(), m.size(), "{}", m.id);
            for f in m.files {
                assert!(f.url.contains(&format!("/{}/resolve/{}/", m.repo, m.revision)), "{} is not pinned to {}", f.url, m.revision);
            }
        }
        // craft-asr's streaming manifest and the catalogue name the same tiny model: every file
        // the streaming manifest lists must be the catalogue's, so one directory serves both.
        let streaming = crate::whisper_tiny();
        let catalogue = find(&streaming.id).map(ModelInfo::manifest);
        assert_eq!(catalogue.as_ref().map(|c| c.revision.as_str()), Some(streaming.revision.as_str()));
        for file in &streaming.files {
            assert_eq!(catalogue.as_ref().and_then(|c| c.file(&file.name)), Some(file), "{}", file.name);
        }
    }

    #[test]
    fn installed_checks_sizes() {
        let dir = std::env::temp_dir().join(format!("craft-asr-transcribe-models-{}", std::process::id()));
        let m = find("whisper-tiny").unwrap();
        assert!(!installed(&dir, m));
        assert_eq!(missing_bytes(&dir, m), m.size());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn artifact_names_stay_inside_the_model_directory() {
        for name in ["../escape", "/tmp/escape", r"..\escape", r"C:\escape", "", ".", ".."] {
            assert!(!valid_name(name), "accepted {name:?}");
        }
        assert!(valid_name("model.safetensors"));
    }

    #[test]
    fn same_length_corruption_is_not_installed() {
        static FILES: &[ModelFile] = &[ModelFile {
            name: "tiny.bin",
            url: "https://example.invalid/tiny.bin",
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            size: 3,
        }];
        let model = ModelInfo {
            id: "integrity-test",
            name: "integrity test",
            multilingual: false,
            description: "",
            license: "",
            license_url: "",
            spdx_license: "MIT",
            author: "",
            source: "",
            repo: "",
            revision: "",
            role: ModelRole::Asr,
            resources: ModelResources::default(),
            files: FILES,
        };
        let root = tempfile::tempdir().unwrap();
        let directory = model_dir(root.path(), &model);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("tiny.bin"), b"bad").unwrap();
        assert!(!installed(root.path(), &model));
        assert_eq!(missing_bytes(root.path(), &model), 3);
        std::fs::write(directory.join("tiny.bin"), b"abc").unwrap();
        assert!(installed(root.path(), &model));
    }
}
