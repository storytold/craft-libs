//! The disclosure shown before a model download and the state machine behind an explicit
//! accept. Consent is pinned to the exact manifest: changing one file, URL, size, digest,
//! revision or licence invalidates it, so an edited manifest cannot inherit an old promise.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::download::{DownloadError, Transport, download_with};
use crate::manifest::{ManifestError, ModelManifest};

/// What the user decided about one manifest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Decision {
    #[default]
    Pending,
    Accepted,
    Declined,
}

/// The manifest a consent was granted for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Acceptance {
    pub id: String,
    pub revision: String,
    pub fingerprint: String,
}

/// One file as the disclosure shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDisclosure {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    pub url: String,
}

/// Everything the user must see before a download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disclosure {
    pub id: String,
    pub name: String,
    pub repo: String,
    pub revision: String,
    pub license: String,
    pub source_url: String,
    pub total_bytes: u64,
    pub files: Vec<FileDisclosure>,
}

impl Disclosure {
    pub fn from_manifest(manifest: &ModelManifest) -> Result<Self, ManifestError> {
        manifest.validate()?;
        Ok(Self {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            repo: manifest.repo.clone(),
            revision: manifest.revision.clone(),
            license: manifest.license.clone(),
            source_url: manifest.source_url.clone(),
            total_bytes: manifest.total_bytes(),
            files: manifest
                .files
                .iter()
                .map(|file| FileDisclosure { name: file.name.clone(), bytes: file.bytes, sha256: file.sha256.clone(), url: file.url.clone() })
                .collect(),
        })
    }
}

/// A digest over everything a user was shown. Length-prefixed fields keep two different
/// manifests from hashing to the same bytes.
pub fn fingerprint(manifest: &ModelManifest) -> Result<String, ManifestError> {
    manifest.validate()?;
    let mut hasher = Sha256::new();
    for field in [&manifest.id, &manifest.revision, &manifest.name, &manifest.repo, &manifest.license, &manifest.source_url] {
        hasher.update((field.len() as u64).to_le_bytes());
        hasher.update(field.as_bytes());
    }
    for file in &manifest.files {
        for field in [&file.name, &file.sha256, &file.url] {
            hasher.update((field.len() as u64).to_le_bytes());
            hasher.update(field.as_bytes());
        }
        hasher.update(file.bytes.to_le_bytes());
    }
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        out.push_str(&format!("{byte:02x}"));
    }
    Ok(out)
}

/// The consent state for one model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Consent {
    decision: Decision,
    acceptance: Option<Acceptance>,
}

impl Consent {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn decision(&self) -> Decision {
        self.decision
    }

    pub fn acceptance(&self) -> Option<&Acceptance> {
        self.acceptance.as_ref()
    }

    /// Record an explicit accept for `manifest`.
    pub fn accept(&mut self, manifest: &ModelManifest) -> Result<Acceptance, ManifestError> {
        let fingerprint = fingerprint(manifest)?;
        let acceptance = Acceptance { id: manifest.id.clone(), revision: manifest.revision.clone(), fingerprint };
        self.acceptance = Some(acceptance.clone());
        self.decision = Decision::Accepted;
        Ok(acceptance)
    }

    pub fn decline(&mut self) {
        self.decision = Decision::Declined;
        self.acceptance = None;
    }

    pub fn revoke(&mut self) {
        self.decision = Decision::Pending;
        self.acceptance = None;
    }

    /// True only for the exact manifest that was accepted.
    pub fn permits(&self, manifest: &ModelManifest) -> bool {
        let Some(acceptance) = &self.acceptance else { return false };
        self.decision == Decision::Accepted
            && acceptance.id == manifest.id
            && acceptance.revision == manifest.revision
            && fingerprint(manifest).is_ok_and(|current| current == acceptance.fingerprint)
    }

    /// Download `manifest` after the consent gate. A refused consent never creates a directory
    /// or opens a connection.
    pub fn download<T: Transport>(
        &self,
        manifest: &ModelManifest,
        dir: &std::path::Path,
        transport: &T,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), DownloadError> {
        download_with(self, manifest, dir, transport, progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{ModelFile, sha256_hex};

    fn manifest() -> ModelManifest {
        ModelManifest {
            id: "m".into(),
            name: "M".into(),
            repo: "o/m".into(),
            revision: "r1".into(),
            license: "Apache-2.0".into(),
            source_url: "https://huggingface.co/o/m".into(),
            files: vec![ModelFile {
                name: "m.gguf".into(),
                bytes: 1,
                sha256: sha256_hex(b"x"),
                url: "https://huggingface.co/o/m/resolve/r1/m.gguf".into(),
            }],
        }
    }

    #[test]
    fn pending_and_declined_do_not_permit() {
        let manifest = manifest();
        let mut consent = Consent::new();
        assert!(!consent.permits(&manifest));
        consent.accept(&manifest).expect("accept");
        assert!(consent.permits(&manifest));
        consent.decline();
        assert!(!consent.permits(&manifest));
    }

    #[test]
    fn editing_a_file_invalidates_consent() {
        let manifest = manifest();
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        let mut changed = manifest.clone();
        changed.files[0].bytes = 2;
        assert!(!consent.permits(&changed));
    }

    #[test]
    fn a_damaged_manifest_cannot_be_accepted() {
        let mut manifest = manifest();
        manifest.files.clear();
        let mut consent = Consent::new();
        assert!(consent.accept(&manifest).is_err());
        assert!(!consent.permits(&manifest));
    }
}
