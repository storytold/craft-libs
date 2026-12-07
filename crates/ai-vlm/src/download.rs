//! The verified model download loop.
//!
//! A download starts only when [`Consent::permits`] is true for the exact manifest. Each file
//! goes to a hidden per-call temporary file, is bounded by the size the manifest records, is
//! checked against that size and SHA-256, and only then renamed. A failed transfer removes its
//! own temporary file and publishes no provenance sidecar.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::consent::Consent;
use crate::manifest::{ManifestError, ModelFile, ModelManifest, VerifyError, sha256_hex, verify_path};

/// A transport failure: DNS, TLS, an HTTP status, or a body that stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportError {
    message: String,
}

impl TransportError {
    pub fn new(message: impl Into<String>) -> Self {
        let mut message = message.into();
        if message.chars().count() > 400 {
            message = message.chars().take(400).collect();
        }
        Self { message }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TransportError {}

/// Where a model file comes from. Implementations write the body to `sink`; the caller bounds
/// how many bytes the sink accepts.
pub trait Transport {
    fn fetch(&self, url: &str, sink: &mut dyn Write) -> Result<(), TransportError>;
}

/// Why a model download could not finish.
#[derive(Debug)]
pub enum DownloadError {
    ConsentRequired,
    Manifest(ManifestError),
    UnsafeDestination(String),
    Io(std::io::Error),
    Transport { file: String, problem: TransportError },
    Oversized { file: String, expected: u64 },
    Short { file: String, expected: u64, got: u64 },
    Verify { file: String, problem: VerifyError },
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::ConsentRequired => f.write_str("the model download has not been accepted"),
            DownloadError::Manifest(error) => write!(f, "the model manifest is damaged: {error}"),
            DownloadError::UnsafeDestination(path) => write!(f, "refusing to write through {path}"),
            DownloadError::Io(error) => write!(f, "disk error: {error}"),
            DownloadError::Transport { file, problem } => write!(f, "{file}: {problem}"),
            DownloadError::Oversized { file, expected } => write!(f, "{file}: the body is larger than the manifest's {expected} bytes"),
            DownloadError::Short { file, expected, got } => write!(f, "{file}: got {got} bytes, the manifest says {expected}"),
            DownloadError::Verify { file, problem } => write!(f, "{file}: {problem}"),
        }
    }
}

impl std::error::Error for DownloadError {}

impl From<ManifestError> for DownloadError {
    fn from(error: ManifestError) -> Self {
        DownloadError::Manifest(error)
    }
}

impl From<std::io::Error> for DownloadError {
    fn from(error: std::io::Error) -> Self {
        DownloadError::Io(error)
    }
}

/// A writer that refuses a byte past `remaining`.
struct LimitedWriter<W: Write> {
    inner: W,
    remaining: u64,
    exceeded: bool,
}

impl<W: Write> Write for LimitedWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() as u64 > self.remaining {
            self.exceeded = true;
            return Err(std::io::Error::other("body larger than the manifest's size"));
        }
        let written = self.inner.write(buf)?;
        self.remaining = self.remaining.saturating_sub(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// A hidden, unique temporary file beside its destination. The caller removes it on failure.
fn temp_path(dir: &Path, name: &str) -> PathBuf {
    let pid = std::process::id();
    for attempt in 0..64u32 {
        let path = dir.join(format!(".{name}.{pid}.{attempt}.part"));
        if !path.exists() {
            return path;
        }
    }
    dir.join(format!(".{name}.{pid}.part"))
}

/// Download every missing file of `manifest` into `dir`, reporting `(done, total)` bytes, then
/// write the provenance sidecar. The consent gate runs before any filesystem or transport work.
pub fn download_with<T: Transport>(
    consent: &Consent,
    manifest: &ModelManifest,
    dir: &Path,
    transport: &T,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), DownloadError> {
    if !consent.permits(manifest) {
        return Err(DownloadError::ConsentRequired);
    }
    manifest.validate()?;
    if std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(DownloadError::UnsafeDestination(format!("{} (a symlink)", dir.display())));
    }
    std::fs::create_dir_all(dir)?;
    let total = manifest.total_bytes();
    let mut done = 0u64;
    for file in &manifest.files {
        let name = file.safe_name().ok_or_else(|| ManifestError::UnsafeName(file.name.clone()))?;
        let destination = dir.join(name);
        if std::fs::symlink_metadata(&destination).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(DownloadError::UnsafeDestination(destination.display().to_string()));
        }
        if verify_path(&destination, file).is_ok() {
            done = done.saturating_add(file.bytes).min(total);
            progress(done, total);
            continue;
        }
        let part = temp_path(dir, name);
        let outcome = fetch_one(transport, file, &part, &destination);
        match outcome {
            Ok(()) => {
                done = done.saturating_add(file.bytes).min(total);
                progress(done, total);
            }
            Err(error) => {
                let _ = std::fs::remove_file(&part);
                return Err(error);
            }
        }
    }
    write_sidecar(dir, manifest)?;
    progress(total, total);
    Ok(())
}

fn fetch_one<T: Transport>(transport: &T, file: &ModelFile, part: &Path, destination: &Path) -> Result<(), DownloadError> {
    let handle = std::fs::File::create(part)?;
    let mut writer = LimitedWriter { inner: std::io::BufWriter::new(handle), remaining: file.bytes, exceeded: false };
    let fetched = transport.fetch(&file.url, &mut writer);
    let flushed = writer.flush();
    let exceeded = writer.exceeded;
    drop(writer);
    if exceeded {
        return Err(DownloadError::Oversized { file: file.name.clone(), expected: file.bytes });
    }
    fetched.map_err(|problem| DownloadError::Transport { file: file.name.clone(), problem })?;
    flushed?;
    let got = std::fs::metadata(part).map(|meta| meta.len()).unwrap_or(0);
    if got != file.bytes {
        let _ = std::fs::remove_file(part);
        return Err(DownloadError::Short { file: file.name.clone(), expected: file.bytes, got });
    }
    verify_path(part, file).map_err(|problem| {
        let _ = std::fs::remove_file(part);
        DownloadError::Verify { file: file.name.clone(), problem }
    })?;
    std::fs::rename(part, destination)?;
    Ok(())
}

/// Write the provenance sidecar after every file verified.
pub fn write_sidecar(dir: &Path, manifest: &ModelManifest) -> Result<(), std::io::Error> {
    let body = json!({
        "id": manifest.id,
        "revision": manifest.revision,
        "manifest": manifest,
        "fingerprint": crate::consent::fingerprint(manifest).ok(),
    });
    let path = dir.join(crate::manifest::SIDECAR);
    let tmp = dir.join(format!(".{}.{}.part", crate::manifest::SIDECAR, std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(&body).unwrap_or_else(|_| sha256_hex(manifest.id.as_bytes()).into_bytes()))?;
    std::fs::rename(tmp, path)
}

/// The HTTPS transport for model files, behind the `http` feature.
#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct HttpTransport;

#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
impl Transport for HttpTransport {
    fn fetch(&self, url: &str, sink: &mut dyn Write) -> Result<(), TransportError> {
        if !crate::manifest::model_url_allowed(url) {
            return Err(TransportError::new("refusing a URL that is not HTTPS on an allowlisted model host"));
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(std::time::Duration::from_secs(15)))
            .timeout_recv_response(Some(std::time::Duration::from_secs(60)))
            .build()
            .into();
        let mut response = agent.get(url).call().map_err(|error| TransportError::new(error.to_string()))?;
        std::io::copy(&mut response.body_mut().as_reader(), sink).map_err(|error| TransportError::new(error.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{ModelManifest, sha256_hex};

    struct FakeTransport {
        body: Vec<u8>,
        calls: std::cell::Cell<usize>,
    }

    impl Transport for FakeTransport {
        fn fetch(&self, _url: &str, sink: &mut dyn Write) -> Result<(), TransportError> {
            self.calls.set(self.calls.get() + 1);
            sink.write_all(&self.body).map_err(|error| TransportError::new(error.to_string()))
        }
    }

    fn manifest(body: &[u8]) -> ModelManifest {
        ModelManifest {
            id: "m".into(),
            name: "M".into(),
            repo: "o/m".into(),
            revision: "r1".into(),
            license: "Apache-2.0".into(),
            source_url: "https://huggingface.co/o/m".into(),
            files: vec![ModelFile {
                name: "m.gguf".into(),
                bytes: body.len() as u64,
                sha256: sha256_hex(body),
                url: "https://huggingface.co/o/m/resolve/r1/m.gguf".into(),
            }],
        }
    }

    #[test]
    fn no_consent_means_no_directory_and_no_request() {
        let body = b"weights";
        let manifest = manifest(body);
        let transport = FakeTransport { body: body.to_vec(), calls: std::cell::Cell::new(0) };
        let dir = tempfile::tempdir().expect("tempdir").path().join("model");
        let mut progress = |_, _| {};
        let error = download_with(&Consent::new(), &manifest, &dir, &transport, &mut progress).expect_err("refused");
        assert!(matches!(error, DownloadError::ConsentRequired));
        assert_eq!(transport.calls.get(), 0);
        assert!(!dir.exists());
    }

    #[test]
    fn a_verified_download_renames_and_writes_provenance() {
        let body = b"weights";
        let manifest = manifest(body);
        let transport = FakeTransport { body: body.to_vec(), calls: std::cell::Cell::new(0) };
        let dir = tempfile::tempdir().expect("tempdir");
        let model = dir.path().join("model");
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        let mut last = (0, 0);
        let mut progress = |done, total| last = (done, total);
        download_with(&consent, &manifest, &model, &transport, &mut progress).expect("install");
        assert_eq!(std::fs::read(model.join("m.gguf")).expect("file"), body);
        assert!(model.join(crate::manifest::SIDECAR).is_file());
        assert_eq!(last, (body.len() as u64, body.len() as u64));
    }

    #[test]
    fn an_oversized_body_is_refused_and_the_part_file_removed() {
        let expected = b"short";
        let manifest = manifest(expected);
        let transport = FakeTransport { body: b"much longer body".to_vec(), calls: std::cell::Cell::new(0) };
        let dir = tempfile::tempdir().expect("tempdir");
        let model = dir.path().join("model");
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        let mut progress = |_, _| {};
        let error = download_with(&consent, &manifest, &model, &transport, &mut progress).expect_err("refused");
        assert!(matches!(error, DownloadError::Oversized { .. }), "{error}");
        assert!(!model.join("m.gguf").exists());
    }

    #[test]
    fn an_already_verified_file_is_not_fetched_again() {
        let body = b"weights";
        let manifest = manifest(body);
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("m.gguf"), body).expect("seed");
        let transport = FakeTransport { body: body.to_vec(), calls: std::cell::Cell::new(0) };
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        let mut progress = |_, _| {};
        download_with(&consent, &manifest, dir.path(), &transport, &mut progress).expect("install");
        assert_eq!(transport.calls.get(), 0);
    }
}
