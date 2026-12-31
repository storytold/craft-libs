//! One entry of the list.

use serde::{Deserialize, Serialize};

/// One model at one exact revision.
///
/// The reader ignores a field that it does not know, so a newer list can have more fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Entry {
    /// The name that programs use: lowercase letters, digits, `-` and `.`.
    pub id: String,
    /// The name that a person sees.
    pub name: String,
    /// The job types that the model does, such as `segment`. A name that this crate does not know
    /// stays, so an older app can read a newer list.
    pub jobs: Vec<String>,
    /// Who made the model.
    pub maker: Maker,
    /// Where the files are, and the exact revision.
    pub source: Source,
    /// Every file that the engine needs.
    pub files: Vec<ModelFile>,
    /// The license of the files.
    pub license: License,
    /// Whether the host gives the files only to a person who is signed in.
    pub account_needed: bool,
    /// Set when the files are a conversion by someone else than the maker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub converted: Option<Converted>,
    /// The engine that runs the model.
    pub engine: String,
    /// The memory that the model was measured to need. Empty when nobody measured it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub memory: Vec<MeasuredMemory>,
    /// Whether the entry can be offered.
    pub state: State,
    /// The checks that have passed, each with the revision it was run on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passed: Vec<Passed>,
}

impl Entry {
    /// Whether a person may be offered this model: its state is [`State::Shown`], and every check of
    /// [`Check::ALL`] has passed for exactly the revision of the entry.
    pub fn is_offered(&self) -> bool {
        self.state == State::Shown && self.missing_checks().is_empty()
    }

    /// The checks of [`Check::ALL`] that have not passed for the revision of the entry.
    pub fn missing_checks(&self) -> Vec<Check> {
        let passed = |check: &Check| self.passed.iter().any(|passed| passed.check == *check && passed.revision == self.source.revision());
        Check::ALL.iter().filter(|check| !passed(check)).cloned().collect()
    }

    /// The size of all files together.
    pub fn bytes(&self) -> u64 {
        self.files.iter().fold(0, |sum, file| sum.saturating_add(file.bytes))
    }
}

/// Who made a model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Maker {
    /// The name of the person or organization.
    pub name: String,
}

/// The repository that the files come from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Source {
    /// A model repository of `huggingface.co`.
    #[non_exhaustive]
    HuggingFace {
        /// The owner and the name, as in `owner/name`.
        repository: String,
        /// The full commit id.
        revision: String,
    },
}

impl Source {
    /// The full id of the one revision that the entry is about.
    pub fn revision(&self) -> &str {
        match self {
            Self::HuggingFace { revision, .. } => revision,
        }
    }

    /// The page about the model that a person can open.
    pub fn page(&self) -> String {
        match self {
            Self::HuggingFace { repository, .. } => format!("https://huggingface.co/{repository}"),
        }
    }

    /// The address of the file `path` at the exact revision.
    pub fn address(&self, path: &str) -> String {
        match self {
            Self::HuggingFace { repository, revision } => format!("https://huggingface.co/{repository}/resolve/{revision}/{path}"),
        }
    }
}

/// One file of a model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ModelFile {
    /// Where the file goes in the folder of the model, with `/` between folders. Files that name
    /// each other keep the places that they have in the source.
    pub path: String,
    /// The address of the file. It holds the exact revision.
    pub address: String,
    /// A second address that the maker publishes for the same bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_address: Option<String>,
    /// The exact size.
    pub bytes: u64,
    /// The SHA-256 of the whole file, as 64 lowercase hexadecimal digits.
    pub sha256: String,
    /// What the file holds.
    pub format: Format,
}

/// What a file holds. A list cannot name a format that can hold program code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Format {
    /// Tensors in the safetensors format.
    Safetensors,
    /// A model graph in the ONNX format.
    Onnx,
    /// The tensors that an ONNX file keeps in a file of its own. They have no header.
    OnnxData,
    /// Settings as JSON.
    Json,
}

impl Format {
    /// The name in the list.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Safetensors => "safetensors",
            Self::Onnx => "onnx",
            Self::OnnxData => "onnx-data",
            Self::Json => "json",
        }
    }
}

/// A license that someone read before the entry was added.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct License {
    /// The name, as an SPDX identifier where there is one.
    pub name: String,
    /// The text that was read.
    pub text: LicenseText,
    /// Whether the license allows commercial use.
    pub commercial_use: CommercialUse,
    /// Limits on use that the license names, one sentence each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limits: Vec<String>,
    /// The countries that the license excludes, as two-letter ISO 3166-1 codes.
    /// Only the form of each code is checked, as two capital letters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_countries: Vec<String>,
}

/// The text of a license, or the page of the source that names the license when it has no text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct LicenseText {
    /// Where the current text is. Unlike the address of a file, it can follow a branch: a change of
    /// the text has to be noticed.
    pub address: String,
    /// The SHA-256 of the text that was read.
    pub sha256: String,
}

/// Whether a license allows commercial use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum CommercialUse {
    /// The license allows it.
    Yes,
    /// The license forbids it, or asks for a separate agreement.
    No,
    /// The license does not say, or its statements contradict each other.
    Unclear,
}

/// A conversion that someone else than the maker published.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Converted {
    /// Who converted the files.
    pub by: String,
    /// What was converted.
    pub original: Original,
}

/// The maker's own model that a conversion was made from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Original {
    /// Where the maker publishes it.
    pub source: Source,
    /// The maker's license.
    pub license: License,
}

/// The memory that a model needed in one measurement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MeasuredMemory {
    /// What it ran on, such as the system and the kind of graphics support.
    pub on: String,
    /// The most memory that it used.
    pub bytes: u64,
}

/// Whether an entry can be offered to a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum State {
    /// Nobody is offered the model, whichever checks have passed.
    Candidate,
    /// The model can be offered. [`Entry::is_offered`] also asks for the checks.
    Shown,
}

/// A check that passed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Passed {
    /// The check.
    pub check: Check,
    /// The revision that it was run on.
    pub revision: String,
}

/// A check of an entry that needs more than the entry itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
#[non_exhaustive]
pub enum Check {
    /// The host still reports what the entry says.
    Links,
    /// Every file was downloaded to its end and is right.
    WholeFiles,
    /// A clean installation, a trial and the removal on Windows.
    InstallWindows,
    /// The same on macOS.
    InstallMacos,
    /// The same on Linux.
    InstallLinux,
    /// A check that this version of the crate does not know.
    Other(String),
}

impl Check {
    /// The checks that an entry needs before it can be offered.
    pub const ALL: [Self; 5] = [Self::Links, Self::WholeFiles, Self::InstallWindows, Self::InstallMacos, Self::InstallLinux];

    /// The name in the list.
    pub fn name(&self) -> &str {
        match self {
            Self::Links => "links",
            Self::WholeFiles => "whole-files",
            Self::InstallWindows => "install-windows",
            Self::InstallMacos => "install-macos",
            Self::InstallLinux => "install-linux",
            Self::Other(name) => name,
        }
    }
}

impl From<String> for Check {
    fn from(name: String) -> Self {
        Self::ALL.into_iter().find(|check| check.name() == name).unwrap_or(Self::Other(name))
    }
}

impl From<Check> for String {
    fn from(check: Check) -> Self {
        check.name().to_owned()
    }
}
