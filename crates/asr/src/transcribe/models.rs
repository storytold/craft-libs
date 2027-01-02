//! The speech model catalogue and the model store.
//!
//! An app downloads a model on first use, after the user confirms (size, source URL and licence),
//! into `<models dir>/<id>/`. Models are never bundled or committed. Every file is pinned to a
//! Hugging Face revision of its publisher's own repository (OpenAI's or NVIDIA's) and checked
//! against its SHA-256 and size before it is used. [`ModelInfo::manifest`] hands an entry to
//! craft-asr's consent and download path.
//!
//! Licence: OpenAI released the Whisper code and model weights under the MIT licence
//! (<https://github.com/openai/whisper/blob/main/LICENSE>); the safetensors conversions OpenAI
//! publishes at `huggingface.co/openai/whisper-*` are labelled Apache-2.0. NVIDIA publishes
//! Parakeet TDT 0.6B v3 at `huggingface.co/nvidia/parakeet-tdt-0.6b-v3` under CC-BY-4.0, which
//! allows use and redistribution with attribution (the catalogue entry carries it). All are
//! permissive.

use std::path::{Path, PathBuf};

use serde::Serialize;

/// One file of a model.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ModelFile {
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

/// The recogniser that runs a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Whisper,
    Parakeet,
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
    pub author: &'static str,
    /// Human-readable source page.
    pub source: &'static str,
    /// The Hugging Face repository (`owner/name`) every file comes from.
    pub repo: &'static str,
    /// The revision every file URL is pinned to.
    pub revision: &'static str,
    pub files: &'static [ModelFile],
}

impl ModelInfo {
    /// The recogniser that runs this model: Parakeet for [`crate::PARAKEET_TDT_V3_ID`], Whisper for
    /// every other entry.
    pub fn engine(&self) -> Engine {
        if self.id == crate::manifest::PARAKEET_TDT_V3_ID { Engine::Parakeet } else { Engine::Whisper }
    }

    /// The SPDX licence identifier of the downloaded files, recorded in [`Self::manifest`].
    pub fn spdx_license(&self) -> &'static str {
        match self.engine() {
            Engine::Whisper => WHISPER_SPDX_LICENSE,
            Engine::Parakeet => PARAKEET_SPDX_LICENSE,
        }
    }

    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The entry as a [`crate::ModelManifest`], so [`crate::Consent`] and
    /// [`crate::download_with`] can install it. The manifest lists the same files, sizes, digests
    /// and URLs. Its `license` is one SPDX identifier matching the downloaded Hugging Face files
    /// ([`ModelInfo::spdx_license`], e.g. `Apache-2.0` for Whisper or `CC-BY-4.0` for Parakeet);
    /// [`ModelInfo::license`] gives the fuller attribution text (see the module docs). A consent
    /// dialog that shows only the manifest shows the licence of the files it downloads.
    pub fn manifest(&self) -> crate::ModelManifest {
        crate::ModelManifest {
            id: self.id.to_string(),
            name: self.name.to_string(),
            repo: self.repo.to_string(),
            revision: self.revision.to_string(),
            license: self.spdx_license().to_string(),
            source_url: self.source.to_string(),
            files: self
                .files
                .iter()
                .map(|f| crate::ModelFile { name: f.name.to_string(), bytes: f.size, sha256: f.sha256.to_string(), url: f.url.to_string() })
                .collect(),
        }
    }
}

const LICENSE: &str = "MIT (OpenAI Whisper weights); Hugging Face conversion: Apache-2.0";
const LICENSE_URL: &str = "https://github.com/openai/whisper/blob/main/LICENSE";
const AUTHOR: &str = "OpenAI";
/// The licence the Hugging Face Whisper conversions carry, as the SPDX identifier a manifest records.
const WHISPER_SPDX_LICENSE: &str = "Apache-2.0";
/// The licence NVIDIA publishes the Parakeet files under.
const PARAKEET_SPDX_LICENSE: &str = "CC-BY-4.0";

macro_rules! hf {
    ($repo:literal, $rev:literal, $name:literal, $sha:literal, $size:expr) => {
        ModelFile { name: $name, url: concat!("https://huggingface.co/openai/", $repo, "/resolve/", $rev, "/", $name), sha256: $sha, size: $size }
    };
}

macro_rules! nvidia {
    ($name:literal, $sha:literal, $size:expr) => {
        ModelFile {
            name: $name,
            url: concat!("https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3/resolve/", "541d1f99c6b0c3cd0b11a95167540bb8edefd82b", "/", $name),
            sha256: $sha,
            size: $size,
        }
    };
}

const TOKENIZER_MULTI: &str = "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566";

static CATALOGUE: &[ModelInfo] = &[
    ModelInfo {
        id: "whisper-tiny",
        name: "Whisper tiny (multilingual)",
        multilingual: true,
        description: "39 M parameters. Fastest; fine for clear speech, rough on noisy audio.",
        license: LICENSE,
        license_url: LICENSE_URL,
        author: AUTHOR,
        source: "https://huggingface.co/openai/whisper-tiny",
        repo: "openai/whisper-tiny",
        revision: "169d4a4341b33bc18d8881c4b69c2e104e1cc0af",
        files: &[
            hf!(
                "whisper-tiny",
                "169d4a4341b33bc18d8881c4b69c2e104e1cc0af",
                "config.json",
                "ffdccec4f3211f4c63310f2b7098f309fe70f3952cedc5e4d11e43f5b2379b98",
                1983
            ),
            hf!(
                "whisper-tiny",
                "169d4a4341b33bc18d8881c4b69c2e104e1cc0af",
                "generation_config.json",
                "a5d5325911f16e74001a72fa13d6e208eee51548f994646de1f4b4cc8b35b512",
                3747
            ),
            hf!(
                "whisper-tiny",
                "169d4a4341b33bc18d8881c4b69c2e104e1cc0af",
                "tokenizer.json",
                "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566",
                2480466
            ),
            hf!(
                "whisper-tiny",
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
        description: "74 M parameters. The default: a good balance of speed and accuracy.",
        license: LICENSE,
        license_url: LICENSE_URL,
        author: AUTHOR,
        source: "https://huggingface.co/openai/whisper-base",
        repo: "openai/whisper-base",
        revision: "e37978b90ca9030d5170a5c07aadb050351a65bb",
        files: &[
            hf!(
                "whisper-base",
                "e37978b90ca9030d5170a5c07aadb050351a65bb",
                "config.json",
                "a153c53883a6799b6f056b4a8d1a515c9926d03994682ba88a7616618d7da0c1",
                1983
            ),
            hf!(
                "whisper-base",
                "e37978b90ca9030d5170a5c07aadb050351a65bb",
                "generation_config.json",
                "444b3f636d2fff89dd9ecf549e2a085b61f7ff0fa0246d4628bac6a3b8cc9ba4",
                3807
            ),
            hf!(
                "whisper-base",
                "e37978b90ca9030d5170a5c07aadb050351a65bb",
                "tokenizer.json",
                "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566",
                2480466
            ),
            hf!(
                "whisper-base",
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
        description: "244 M parameters. Most accurate here; about 4× slower than base.",
        license: LICENSE,
        license_url: LICENSE_URL,
        author: AUTHOR,
        source: "https://huggingface.co/openai/whisper-small",
        repo: "openai/whisper-small",
        revision: "973afd24965f72e36ca33b3055d56a652f456b4d",
        files: &[
            hf!(
                "whisper-small",
                "973afd24965f72e36ca33b3055d56a652f456b4d",
                "config.json",
                "e6a2b489da1b5aed65a8eb8d1e7466fa867ad5643a8bc138ba708bd56b2875c4",
                1967
            ),
            hf!(
                "whisper-small",
                "973afd24965f72e36ca33b3055d56a652f456b4d",
                "generation_config.json",
                "71565b8ef50d0bf7a1193ed4bbed195b94e70c18894d81bba2f1233dcec3ab53",
                3868
            ),
            hf!(
                "whisper-small",
                "973afd24965f72e36ca33b3055d56a652f456b4d",
                "tokenizer.json",
                "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566",
                2480466
            ),
            hf!(
                "whisper-small",
                "973afd24965f72e36ca33b3055d56a652f456b4d",
                "model.safetensors",
                "1d7734884874f1a1513ed9aa760a4f8e97aaa02fd6d93a3a85d27b2ae9ca596b",
                966995080
            ),
        ],
    },
    ModelInfo {
        id: crate::manifest::PARAKEET_TDT_V3_ID,
        name: "Parakeet TDT 0.6B v3 (25 European languages)",
        multilingual: true,
        description: "600 M parameters (NVIDIA). The most accurate here, with punctuation and precise per-word timing for word-by-word captions. Recognises English and 24 other European languages by itself; the language label is a guess that knows 10 of them and otherwise says English. Needs about 4 GB of memory.",
        license: "CC-BY-4.0 (NVIDIA Parakeet TDT 0.6B v3)",
        license_url: "https://creativecommons.org/licenses/by/4.0/",
        author: "NVIDIA",
        source: "https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3",
        repo: "nvidia/parakeet-tdt-0.6b-v3",
        revision: crate::manifest::PARAKEET_TDT_V3_REVISION,
        files: &[
            nvidia!("config.json", "e747b85e1bdfd300c8b8ac63bac8dd5221f8fe9bc275b48d06c735fcd6971b6e", 1_153),
            nvidia!("tokenizer.json", "bd321b096832a3f270bd3b2a88823957920f1a5c5ada71114a26ea729d0cbe91", 1_159_960),
            nvidia!("model.safetensors", "3a2026366188c8c68598edbbff92f8d11590a08e0ae2e6775544e7b07d6a5e11", 2_508_311_120),
        ],
    },
];

/// The default model.
pub const DEFAULT_MODEL: &str = "whisper-base";

pub fn catalogue() -> &'static [ModelInfo] {
    CATALOGUE
}

pub fn find(id: &str) -> Option<&'static ModelInfo> {
    CATALOGUE.iter().find(|m| m.id == id)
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

/// The tokenizer shared by the multilingual models has one checksum.
pub fn shared_tokenizer_sha() -> &'static str {
    TOKENIZER_MULTI
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_is_pinned_and_checksummed() {
        assert!(find(DEFAULT_MODEL).is_some());
        for m in catalogue() {
            assert!(m.size() > 100_000_000, "{}", m.id);
            for f in m.files {
                match m.engine() {
                    Engine::Whisper => assert!(f.url.starts_with("https://huggingface.co/openai/whisper-"), "{}", f.url),
                    Engine::Parakeet => {
                        assert!(
                            f.url.starts_with("https://huggingface.co/nvidia/parakeet-") && f.url.contains(crate::PARAKEET_TDT_V3_REVISION),
                            "{}",
                            f.url
                        )
                    }
                }
                assert!(f.url.contains("/resolve/") && f.url.ends_with(f.name));
                assert_eq!(f.sha256.len(), 64);
                assert!(f.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
                if f.name == "tokenizer.json" && m.engine() == Engine::Whisper {
                    assert_eq!(f.sha256, shared_tokenizer_sha());
                }
            }
        }
    }

    #[test]
    fn catalogue_manifests_install_what_the_catalogue_checks() {
        for m in catalogue() {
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
        // The shipped Parakeet manifest and the catalogue entry match identically, so consent
        // accepted for either permits the other.
        assert_eq!(find(crate::PARAKEET_TDT_V3_ID).map(ModelInfo::manifest), Some(crate::parakeet_tdt_v3()));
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
            author: "",
            source: "",
            repo: "",
            revision: "",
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
