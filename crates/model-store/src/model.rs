//! A model and its files, as the store has to know them.

use std::collections::HashSet;

use craft_naming::is_device_name;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::store::{LONGEST_MARKER, MARKER};

/// A model that can be installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Model {
    /// The name of its folder: at most 64 letters, digits, `-`, `_` and single dots inside. Two models of a
    /// store have to differ in more than upper and lower case.
    pub id: String,
    /// Its files, which all go into that folder.
    pub files: Vec<ModelFile>,
}

/// One file of a model, in one exact revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ModelFile {
    /// Its name in the folder of the model, by the rules for [`Model::id`].
    pub name: String,
    /// The address that it comes from.
    pub url: String,
    /// Its exact size.
    pub bytes: u64,
    /// The SHA-256 of the whole file, as 64 hexadecimal digits.
    pub sha256: String,
}

impl ModelFile {
    /// A file with this name, address, size and SHA-256.
    pub fn new(name: impl Into<String>, url: impl Into<String>, bytes: u64, sha256: impl Into<String>) -> Self {
        Self { name: name.into(), url: url.into(), bytes, sha256: sha256.into() }
    }

    /// Whether the name can only be a file in the folder that it is put in, and the SHA-256 can be one.
    pub(crate) fn is_valid(&self) -> bool {
        is_name(&self.name)
            // Windows and macOS do not tell `A` from `a`
            && !self.name.eq_ignore_ascii_case(MARKER)
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|digit| digit.is_ascii_hexdigit())
    }

    /// Whether `sum` over the content of a file is the one of this file.
    pub(crate) fn has_sum(&self, sum: Sha256) -> bool {
        let sum: String = sum.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        sum.eq_ignore_ascii_case(&self.sha256)
    }

    /// Whether `other` has the same name and content. It can come from another address.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        self.name == other.name && self.bytes == other.bytes && self.sha256.eq_ignore_ascii_case(&other.sha256)
    }
}

impl Model {
    /// A model with this id and these files.
    pub fn new(id: impl Into<String>, files: Vec<ModelFile>) -> Self {
        Self { id: id.into(), files }
    }

    /// The size of all files together.
    pub fn bytes(&self) -> u64 {
        self.files.iter().fold(0, |sum, file| sum.saturating_add(file.bytes))
    }

    pub(crate) fn is_valid(&self) -> bool {
        let names: HashSet<String> = self.files.iter().map(|file| file.name.to_ascii_lowercase()).collect();
        is_name(&self.id)
            && !self.files.is_empty()
            && self.files.iter().all(ModelFile::is_valid)
            && names.len() == self.files.len()
            && self.files.iter().try_fold(0u64, |sum, file| sum.checked_add(file.bytes)).is_some()
            && serde_json::to_vec(&self.files).is_ok_and(|marker| marker.len() as u64 <= LONGEST_MARKER)
    }
}

/// Whether `name` is letters, digits, `-`, `_` and single dots inside, so it cannot lead to another folder. A
/// name that Windows takes for a device, such as `nul.bin`, is none.
pub(crate) fn is_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(plain)
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.split('.').next().is_some_and(is_device_name)
}
