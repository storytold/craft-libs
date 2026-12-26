//! The model manifest and its verification.
//!
//! Weights are never committed or shipped. The crate records what a model *is* — id, revision,
//! files, sizes, SHA-256 digests, licence and source — and the user either accepts a download
//! after [`crate::consent`]'s disclosure or places verified files by hand in the model folder.
//!
//! Every field is hostile until checked: names are one portable path component, sizes are
//! positive and bounded, digests are SHA-256, and URLs are HTTPS on the model host this crate
//! names. Verification checks the size before hashing, so a truncated or replaced file is costed
//! once and refused.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Provenance sidecar written after a complete install.
pub const SIDECAR: &str = "manifest.json";
/// The id of the local vision model this crate describes.
pub const QWEN3_VL_2B_ID: &str = "qwen3-vl-2b-instruct-q4-k-m";
/// The `Qwen/Qwen3-VL-2B-Instruct-GGUF` revision the sizes and hashes belong to.
pub const QWEN3_VL_2B_REVISION: &str = "52d6c8ffea26cc873ac5ad116f8631268d7eb503";
/// The largest file a manifest entry may claim (8 GiB).
pub const MAX_FILE_BYTES: u64 = 8 << 30;
/// The most files one model may list.
pub const MAX_FILES: usize = 32;
/// The longest id, name, repo, revision or licence string a manifest may carry.
pub const MAX_FIELD_CHARS: usize = 256;
/// The longest model id a manifest may carry: the id is one directory name, and common
/// filesystems cap a single name at 255 bytes. The id is ASCII-only, so bytes equal characters.
pub const MAX_ID_BYTES: usize = 255;
/// The hosts a model file may come from.
pub const ALLOWED_MODEL_HOSTS: &[&str] = &["huggingface.co", "hf.co"];

const RESERVED_DEVICE_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5",
    "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Whether `url` is an `https://` URL on an allowlisted model host.
pub fn model_url_allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    if rest.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host).trim_end_matches('.').to_ascii_lowercase();
    !host.is_empty() && ALLOWED_MODEL_HOSTS.iter().any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
}

/// Why a manifest cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    InvalidId(String),
    EmptyField { field: &'static str },
    FieldTooLong { field: &'static str, max: usize },
    NoFiles,
    TooManyFiles { count: usize, max: usize },
    UnsafeName(String),
    ReservedName { name: String },
    BadHash { name: String },
    BadSize { name: String, bytes: u64, max: u64 },
    BadUrl { field: String },
    Duplicate { name: String },
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ManifestError::InvalidId(id) => write!(f, "`{id}` is not a model id"),
            ManifestError::EmptyField { field } => write!(f, "the manifest's {field} is empty"),
            ManifestError::FieldTooLong { field, max } => write!(f, "the manifest's {field} is longer than {max} characters"),
            ManifestError::NoFiles => f.write_str("the manifest lists no files"),
            ManifestError::TooManyFiles { count, max } => write!(f, "the manifest lists {count} files, above {max}"),
            ManifestError::UnsafeName(name) => write!(f, "unsafe model file name `{name}`"),
            ManifestError::ReservedName { name } => write!(f, "`{name}` is reserved for the provenance sidecar"),
            ManifestError::BadHash { name } => write!(f, "`{name}` has no SHA-256"),
            ManifestError::BadSize { name, bytes, max } => write!(f, "`{name}` has an implausible size of {bytes} bytes (max {max})"),
            ManifestError::BadUrl { field } => write!(f, "the manifest's {field} is not HTTPS on an allowlisted host"),
            ManifestError::Duplicate { name } => write!(f, "`{name}` is listed twice"),
        }
    }
}

impl std::error::Error for ManifestError {}

/// One file of a model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFile {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    pub url: String,
}

impl ModelFile {
    /// The name when it is one portable, safe path component; `None` otherwise.
    pub fn safe_name(&self) -> Option<&str> {
        let name = self.name.as_str();
        let ok = !name.is_empty()
            && name.chars().count() <= 128
            && name.is_ascii()
            && !name.starts_with('.')
            && !name.contains(['/', '\\', ':', '?', '*', '"', '<', '>', '|'])
            && !name.ends_with(['.', ' '])
            && !name.chars().any(|c| c.is_control())
            && !RESERVED_DEVICE_NAMES.iter().any(|device| name.split('.').next().unwrap_or(name).eq_ignore_ascii_case(device));
        ok.then_some(name)
    }

    pub fn has_valid_hash(&self) -> bool {
        self.sha256.len() == 64 && self.sha256.chars().all(|c| c.is_ascii_hexdigit())
    }
}

/// Everything needed to recognise, verify and fetch a model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelManifest {
    pub id: String,
    pub name: String,
    pub repo: String,
    pub revision: String,
    pub license: String,
    pub source_url: String,
    pub files: Vec<ModelFile>,
}

impl ModelManifest {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.bytes.min(MAX_FILE_BYTES)).fold(0, u64::saturating_add)
    }

    pub fn file(&self, name: &str) -> Option<&ModelFile> {
        self.files.iter().find(|file| file.name == name)
    }

    /// Every field is usable: the id is plain, strings are bounded, each entry names one safe
    /// file with a plausible size and digest, URLs stay on the model host, and no name repeats.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.id.is_empty() || !self.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(ManifestError::InvalidId(self.id.clone()));
        }
        if self.id.len() > MAX_ID_BYTES {
            return Err(ManifestError::FieldTooLong { field: "id", max: MAX_ID_BYTES });
        }
        // The id becomes a directory name, so a reserved Windows device name would fail there.
        if RESERVED_DEVICE_NAMES.iter().any(|device| self.id.eq_ignore_ascii_case(device)) {
            return Err(ManifestError::ReservedName { name: self.id.clone() });
        }
        for (field, value) in
            [("name", self.name.as_str()), ("repo", self.repo.as_str()), ("revision", self.revision.as_str()), ("license", self.license.as_str())]
        {
            if value.trim().is_empty() {
                return Err(ManifestError::EmptyField { field });
            }
            if value.chars().count() > MAX_FIELD_CHARS || value.chars().any(char::is_control) {
                return Err(ManifestError::FieldTooLong { field, max: MAX_FIELD_CHARS });
            }
        }
        if !model_url_allowed(&self.source_url) {
            return Err(ManifestError::BadUrl { field: "source URL".into() });
        }
        if self.files.is_empty() {
            return Err(ManifestError::NoFiles);
        }
        if self.files.len() > MAX_FILES {
            return Err(ManifestError::TooManyFiles { count: self.files.len(), max: MAX_FILES });
        }
        for (index, file) in self.files.iter().enumerate() {
            if file.safe_name().is_none() {
                return Err(ManifestError::UnsafeName(file.name.clone()));
            }
            if file.name.eq_ignore_ascii_case(SIDECAR) {
                return Err(ManifestError::ReservedName { name: file.name.clone() });
            }
            if !file.has_valid_hash() {
                return Err(ManifestError::BadHash { name: file.name.clone() });
            }
            if file.bytes == 0 || file.bytes > MAX_FILE_BYTES {
                return Err(ManifestError::BadSize { name: file.name.clone(), bytes: file.bytes, max: MAX_FILE_BYTES });
            }
            if !model_url_allowed(&file.url) {
                return Err(ManifestError::BadUrl { field: format!("URL of {}", file.name) });
            }
            if self.files[..index].iter().any(|other| other.name.eq_ignore_ascii_case(&file.name)) {
                return Err(ManifestError::Duplicate { name: file.name.clone() });
            }
        }
        Ok(())
    }
}

/// `Qwen/Qwen3-VL-2B-Instruct-GGUF` at a pinned revision: a 1.03 GiB Q4_K_M language model and
/// its 424 MiB Q8_0 vision projector, Apache-2.0. Both digests were measured from the pinned
/// revision. llama.cpp's server loads the pair; the app owns that process.
pub fn qwen3_vl_2b() -> ModelManifest {
    let base = format!("https://huggingface.co/Qwen/Qwen3-VL-2B-Instruct-GGUF/resolve/{QWEN3_VL_2B_REVISION}");
    let file =
        |name: &str, bytes: u64, sha256: &str| ModelFile { name: name.to_string(), bytes, sha256: sha256.to_string(), url: format!("{base}/{name}") };
    ModelManifest {
        id: QWEN3_VL_2B_ID.to_string(),
        name: "Qwen3-VL 2B Instruct (Q4_K_M)".to_string(),
        repo: "Qwen/Qwen3-VL-2B-Instruct-GGUF".to_string(),
        revision: QWEN3_VL_2B_REVISION.to_string(),
        license: "Apache-2.0".to_string(),
        source_url: "https://huggingface.co/Qwen/Qwen3-VL-2B-Instruct-GGUF".to_string(),
        files: vec![
            file("Qwen3VL-2B-Instruct-Q4_K_M.gguf", 1_107_409_952, "089d75c52f4b7ffc56ba998ffc50aae89fcafc755f9e7208aacca281dca6c2ae"),
            file("mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf", 445_053_216, "f9a68fabba69c3b81e153367b2c7521030b0fa8bb0de400c9599c8e6725f9c82"),
        ],
    }
}

/// The model folder for `manifest` below `root`.
pub fn model_dir(root: &Path, manifest: &ModelManifest) -> PathBuf {
    root.join(&manifest.id)
}

/// The model's state after looking at a directory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelState {
    Ready,
    #[default]
    Absent,
    Incomplete,
    Corrupt,
}

impl ModelState {
    pub fn as_str(self) -> &'static str {
        match self {
            ModelState::Ready => "ready",
            ModelState::Absent => "absent",
            ModelState::Incomplete => "incomplete",
            ModelState::Corrupt => "corrupt",
        }
    }
}

/// What was found, and why when it is not [`ModelState::Ready`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelStatus {
    pub state: ModelState,
    pub dir: Option<PathBuf>,
    pub problem: Option<String>,
}

impl ModelStatus {
    pub fn summary(&self) -> String {
        match (&self.state, &self.problem) {
            (ModelState::Ready, _) => "Model installed".to_string(),
            (ModelState::Absent, _) => "Model not installed".to_string(),
            (state, Some(problem)) => format!("Model {}: {problem}", state.as_str()),
            (state, None) => format!("Model {}", state.as_str()),
        }
    }

    /// A message naming the model folder, suitable for a command error or a panel.
    pub fn actionable(&self) -> String {
        match (&self.dir, &self.problem) {
            (Some(dir), Some(problem)) => {
                format!("The vision model in '{}' is not ready: {problem}. Open the model panel to repair or download it.", dir.display())
            }
            (Some(dir), None) => format!("The vision model is not installed in '{}'. Open the model panel to download it.", dir.display()),
            (None, Some(problem)) => format!("The vision model is not ready: {problem}. Open the model panel."),
            (None, None) => "The vision model is not installed. Open the model panel to download it.".to_string(),
        }
    }
}

/// Why a file or directory does not match its manifest entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerifyError {
    UnsafeName(String),
    Missing { name: String },
    NotAFile { name: String },
    Size { name: String, expected: u64, got: u64 },
    Changed { name: String },
    Hash { name: String },
    Io { name: String, problem: String },
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VerifyError::UnsafeName(name) => write!(f, "unsafe model file name `{name}`"),
            VerifyError::Missing { name } => write!(f, "{name} is missing"),
            VerifyError::NotAFile { name } => write!(f, "{name} is not a file"),
            VerifyError::Size { name, expected, got } => write!(f, "{name} is {got} bytes, the manifest says {expected}"),
            VerifyError::Changed { name } => write!(f, "{name} changed while it was read"),
            VerifyError::Hash { name } => write!(f, "{name} does not match its SHA-256"),
            VerifyError::Io { name, problem } => write!(f, "{name}: {problem}"),
        }
    }
}

impl std::error::Error for VerifyError {}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub fn sha256_file(path: &Path) -> std::io::Result<(u64, String)> {
    sha256_reader(std::fs::File::open(path)?)
}

fn sha256_reader(mut reader: impl Read) -> std::io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut len = 0u64;
    loop {
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        len = len.saturating_add(read as u64);
        hasher.update(buf.get(..read).unwrap_or_default());
    }
    Ok((len, hex(&hasher.finalize())))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Check one file against `file`: length first, then SHA-256.
///
/// The file is opened once and the handle that was inspected is the one hashed, reading at most
/// one byte past the declared size: a file that grows after the metadata check is reported as
/// [`VerifyError::Changed`] without hashing the extra data.
pub fn verify_path(path: &Path, file: &ModelFile) -> Result<(), VerifyError> {
    let name = file.name.clone();
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Opening a FIFO for reading blocks until a writer appears; `O_NONBLOCK` makes the open
        // return at once so the `is_file` check below rejects it instead of hanging the check
        // (and the directory lock it holds). Harmless for a regular file.
        options.custom_flags(libc::O_NONBLOCK);
    }
    let handle = options.open(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            VerifyError::Missing { name: name.clone() }
        } else {
            VerifyError::Io { name: name.clone(), problem: error.to_string() }
        }
    })?;
    let meta = handle.metadata().map_err(|error| VerifyError::Io { name: name.clone(), problem: error.to_string() })?;
    if !meta.is_file() {
        return Err(VerifyError::NotAFile { name });
    }
    if meta.len() != file.bytes {
        return Err(VerifyError::Size { name, expected: file.bytes, got: meta.len() });
    }
    let (len, hash) = sha256_reader(handle.take(file.bytes.saturating_add(1)))
        .map_err(|error| VerifyError::Io { name: name.clone(), problem: error.to_string() })?;
    if len != file.bytes {
        return Err(VerifyError::Changed { name });
    }
    if !hash.eq_ignore_ascii_case(&file.sha256) {
        return Err(VerifyError::Hash { name });
    }
    Ok(())
}

/// Check one file inside `dir` against its manifest entry.
pub fn verify_file(dir: &Path, file: &ModelFile) -> Result<(), VerifyError> {
    let name = file.safe_name().ok_or_else(|| VerifyError::UnsafeName(file.name.clone()))?;
    verify_path(&dir.join(name), file)
}

/// Look at `dir`: every file present with the recorded size and digest is [`ModelState::Ready`];
/// a missing directory is [`ModelState::Absent`]; missing files are [`ModelState::Incomplete`];
/// a wrong size, wrong digest or damaged manifest is [`ModelState::Corrupt`].
pub fn check_dir(manifest: &ModelManifest, dir: &Path) -> ModelStatus {
    let status = |state, problem| ModelStatus { state, dir: Some(dir.to_path_buf()), problem: Some(problem) };
    if let Err(error) = manifest.validate() {
        return status(ModelState::Corrupt, format!("the manifest is damaged: {error}"));
    }
    match std::fs::metadata(dir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return ModelStatus { state: ModelState::Absent, dir: Some(dir.to_path_buf()), problem: None };
        }
        // Anything else (permission denied, a parent that is not a directory, an I/O error) is
        // not "not installed": keep the error so the panel and the caller can name it.
        Err(error) => return status(ModelState::Incomplete, format!("the model folder cannot be inspected: {error}")),
        Ok(meta) if !meta.is_dir() => return status(ModelState::Corrupt, "the model path is not a directory".into()),
        Ok(_) => {}
    }
    // Serialize with an installer: while it replaces files the folder can hold one new file and
    // one old one, and a check that hashed both would report Ready for a folder matching neither
    // manifest. The lock is shared, so concurrent checks run together; an install holds it
    // exclusively. It stays held until every file is hashed.
    let _lock = match crate::download::DirectoryLock::acquire_shared(dir) {
        Ok(lock) => Some(lock),
        Err(crate::download::DownloadError::Busy(_)) => return status(ModelState::Incomplete, "a model install is in progress".into()),
        Err(crate::download::DownloadError::UnsafeDestination(problem)) => {
            return status(ModelState::Corrupt, format!("the model folder's install lock is unsafe: {problem}"));
        }
        Err(_) if std::fs::symlink_metadata(dir.join(crate::download::LOCK)).is_ok() => {
            // A lock file exists but could not be opened to coordinate with an installer, so the
            // folder may be mid-replacement: it is not ready.
            return status(ModelState::Incomplete, "the model folder's install lock cannot be opened to coordinate with an installer".into());
        }
        // No lock file exists and none can be created (a genuinely read-only folder): no install
        // can run here, so the hashes below decide.
        Err(_) => None,
    };
    let mut missing = 0usize;
    for file in &manifest.files {
        match verify_file(dir, file) {
            Ok(()) => {}
            Err(VerifyError::Missing { .. }) | Err(VerifyError::NotAFile { .. }) => missing += 1,
            Err(error) => return status(ModelState::Corrupt, error.to_string()),
        }
    }
    if missing > 0 {
        return status(ModelState::Incomplete, format!("{missing} of {} model files are missing", manifest.files.len()));
    }
    ModelStatus { state: ModelState::Ready, dir: Some(dir.to_path_buf()), problem: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> ModelManifest {
        let bytes = b"model bytes";
        ModelManifest {
            id: "test-model".into(),
            name: "Test".into(),
            repo: "owner/test".into(),
            revision: "0123456789abcdef".into(),
            license: "Apache-2.0".into(),
            source_url: "https://huggingface.co/owner/test".into(),
            files: vec![ModelFile {
                name: "model.gguf".into(),
                bytes: bytes.len() as u64,
                sha256: sha256_hex(bytes),
                url: "https://huggingface.co/owner/test/resolve/0123/model.gguf".into(),
            }],
        }
    }

    #[test]
    fn the_shipped_manifest_is_usable() {
        let manifest = qwen3_vl_2b();
        manifest.validate().expect("valid");
        assert_eq!(manifest.total_bytes(), 1_107_409_952 + 445_053_216);
        assert_eq!(manifest.files.len(), 2);
    }

    #[test]
    fn an_id_that_cannot_be_a_directory_name_is_refused() {
        let mut manifest = manifest();
        manifest.id = "a".repeat(MAX_ID_BYTES);
        manifest.validate().expect("an id of 255 bytes fits a directory name");
        manifest.id = "a".repeat(MAX_ID_BYTES + 1);
        assert!(matches!(manifest.validate(), Err(ManifestError::FieldTooLong { field: "id", max: MAX_ID_BYTES })));
    }

    #[test]
    fn unsafe_names_and_urls_are_refused() {
        let mut bad = manifest();
        bad.files[0].name = "../escape.gguf".into();
        assert!(matches!(bad.validate(), Err(ManifestError::UnsafeName(_))));
        let mut bad = manifest();
        bad.files[0].url = "http://huggingface.co/x".into();
        assert!(matches!(bad.validate(), Err(ManifestError::BadUrl { .. })));
        let mut bad = manifest();
        bad.files.push(bad.files[0].clone());
        assert!(matches!(bad.validate(), Err(ManifestError::Duplicate { .. })));
    }

    #[test]
    fn verification_reads_stop_one_byte_past_the_declared_size() {
        let source = vec![b'a'; 10];
        let (len, _) = sha256_reader(std::io::Cursor::new(source.clone()).take(5)).expect("reader");
        assert_eq!(len, 5, "the reader is bounded by the take limit");
        let (len, _) = sha256_reader(std::io::Cursor::new(source).take(10u64.saturating_add(1))).expect("reader");
        assert_eq!(len, 10);
    }

    #[test]
    fn a_model_file_longer_than_its_manifest_entry_is_refused_by_verify_path() {
        let manifest = manifest();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("model.gguf");
        let mut longer = b"model bytes".to_vec();
        longer.push(b'!');
        std::fs::write(&path, longer).expect("write");
        assert!(matches!(verify_path(&path, &manifest.files[0]), Err(VerifyError::Size { .. })));
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_at_a_model_path_is_refused_without_blocking() {
        let manifest = manifest();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("model.gguf");
        let made = std::process::Command::new("mkfifo").arg(&path).status().expect("mkfifo runs");
        assert!(made.success());
        assert!(matches!(verify_path(&path, &manifest.files[0]), Err(VerifyError::NotAFile { .. })));
    }

    #[test]
    fn a_reserved_device_name_id_is_refused() {
        let mut manifest = manifest();
        manifest.id = "CON".into();
        assert!(matches!(manifest.validate(), Err(ManifestError::ReservedName { .. })));
        manifest.id = "con".into();
        assert!(matches!(manifest.validate(), Err(ManifestError::ReservedName { .. })));
        manifest.id = "qwen3-vl-2b".into();
        manifest.validate().expect("a plain id is fine");
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_file_a_reader_cannot_open_for_writing_still_coordinates() {
        use std::os::unix::fs::PermissionsExt;

        let manifest = manifest();
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("model.gguf"), b"model bytes").expect("write");
        let lock = dir.path().join(crate::download::LOCK);
        std::fs::write(&lock, b"").expect("lock file");
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o400)).expect("read-only lock");
        // The shared lock only needs read access, so a read-only lock file still coordinates.
        assert_eq!(check_dir(&manifest, dir.path()).state, ModelState::Ready);
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_fifo_at_the_lock_path_is_not_ready_and_does_not_block() {
        use std::os::unix::fs::PermissionsExt;

        let manifest = manifest();
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("model.gguf"), b"model bytes").expect("write");
        let lock = dir.path().join(crate::download::LOCK);
        let made = std::process::Command::new("mkfifo").arg(&lock).status().expect("mkfifo runs");
        assert!(made.success());
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o400)).expect("read-only fifo");
        let state = check_dir(&manifest, dir.path()).state;
        assert!(matches!(state, ModelState::Corrupt | ModelState::Incomplete), "{state:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_at_the_lock_path_is_not_ready() {
        let manifest = manifest();
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("model.gguf"), b"model bytes").expect("write");
        let victim = dir.path().join("victim");
        std::fs::write(&victim, b"unrelated").expect("victim");
        std::os::unix::fs::symlink(&victim, dir.path().join(crate::download::LOCK)).expect("plant a symlink");
        assert_eq!(check_dir(&manifest, dir.path()).state, ModelState::Corrupt);
    }

    #[test]
    fn check_dir_during_an_install_is_not_ready() {
        let manifest = manifest();
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("model.gguf"), b"model bytes").expect("write");
        assert_eq!(check_dir(&manifest, dir.path()).state, ModelState::Ready);
        let held = crate::download::DirectoryLock::acquire(dir.path()).expect("an install takes the lock");
        let status = check_dir(&manifest, dir.path());
        assert_eq!(status.state, ModelState::Incomplete);
        assert!(status.problem.unwrap_or_default().contains("install"), "the status names the install");
        drop(held);
        assert_eq!(check_dir(&manifest, dir.path()).state, ModelState::Ready);
        // A second readiness check is not refused by another: checks share the lock.
        let shared = crate::download::DirectoryLock::acquire_shared(dir.path()).expect("a reader lock");
        assert_eq!(check_dir(&manifest, dir.path()).state, ModelState::Ready, "two readiness checks can run together");
        assert!(matches!(crate::download::DirectoryLock::acquire(dir.path()), Err(crate::download::DownloadError::Busy(_))));
        drop(shared);
    }

    #[test]
    fn a_model_path_under_a_non_directory_reports_the_error_instead_of_absent() {
        let manifest = manifest();
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("not-a-dir");
        std::fs::write(&file, b"x").expect("write");
        let status = check_dir(&manifest, &file.join("model"));
        assert_eq!(status.state, ModelState::Incomplete);
        let problem = status.problem.unwrap_or_default();
        assert!(problem.contains("cannot be inspected"), "{problem}");
    }

    #[cfg(unix)]
    #[test]
    fn a_reader_created_lock_file_is_writable_by_other_identities() {
        use std::os::unix::fs::PermissionsExt;

        let manifest = manifest();
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("model.gguf"), b"model bytes").expect("write");
        assert_eq!(check_dir(&manifest, dir.path()).state, ModelState::Ready);
        let mode = std::fs::metadata(dir.path().join(crate::download::LOCK)).expect("lock").permissions().mode() & 0o777;
        assert_eq!(mode, 0o666, "a reader-created lock must not deny a separate installer write access");
    }

    #[test]
    fn check_dir_distinguishes_absent_incomplete_ready_and_corrupt() {
        let manifest = manifest();
        let dir = tempfile::tempdir().expect("tempdir");
        let model = dir.path().join("model.gguf");
        assert_eq!(check_dir(&manifest, dir.path()).state, ModelState::Incomplete);
        std::fs::write(&model, b"wrong").expect("write");
        assert_eq!(check_dir(&manifest, dir.path()).state, ModelState::Corrupt);
        std::fs::write(&model, b"model bytes").expect("write");
        assert_eq!(check_dir(&manifest, dir.path()).state, ModelState::Ready);
        assert_eq!(check_dir(&manifest, &dir.path().join("nowhere")).state, ModelState::Absent);
    }
}
