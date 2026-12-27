//! One error type for request validation, model state and every backend.

use std::fmt;

/// Why a vision request could not be answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VlmError {
    /// The image or prompt is empty, too large, or not the media type it claims, or a path
    /// handed to the adapter (such as the model root) cannot be used.
    InvalidRequest(String),
    /// No model is installed in the directory the adapter names.
    ModelMissing { dir: String },
    /// A model file is present but does not match its manifest.
    ModelCorrupt { file: String, problem: String },
    /// The model manifest itself is damaged or names unsafe files.
    Manifest(String),
    /// The configured endpoint is not a loopback address, or has no host.
    NotLocal(String),
    /// The endpoint could not be reached or answered with an HTTP error.
    Http(String),
    /// The endpoint answered, but not with the JSON this crate accepts.
    BadResponse(String),
    /// The backend is not available in this build or on this platform.
    Unavailable(String),
    /// The user refused the model download or has not accepted it yet.
    ConsentRequired,
    /// A model download failed.
    Download(String),
}

impl fmt::Display for VlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VlmError::InvalidRequest(message) => write!(f, "invalid vision request: {message}"),
            VlmError::ModelMissing { dir } => {
                write!(f, "the vision model is not installed in '{dir}' — open the model panel to choose or download one")
            }
            VlmError::ModelCorrupt { file, problem } => write!(f, "the vision model file '{file}' is unusable: {problem}"),
            VlmError::Manifest(problem) => write!(f, "the vision model manifest is unusable: {problem}"),
            VlmError::NotLocal(endpoint) => write!(f, "the local vision endpoint '{endpoint}' is not on this machine"),
            VlmError::Http(message) => write!(f, "the vision endpoint failed: {message}"),
            VlmError::BadResponse(message) => write!(f, "the vision endpoint returned an unusable answer: {message}"),
            VlmError::Unavailable(message) => write!(f, "vision recognition is unavailable: {message}"),
            VlmError::ConsentRequired => f.write_str("the vision model download has not been accepted"),
            VlmError::Download(message) => write!(f, "the vision model download failed: {message}"),
        }
    }
}

impl std::error::Error for VlmError {}
