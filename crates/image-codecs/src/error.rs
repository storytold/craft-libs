use crate::format::Format;

/// Errors produced by this crate. Where panics unwind, decoders never panic on
/// malformed input: a file they cannot read gives an error such as
/// [`CodecError::Malformed`]. Where a panic aborts, as on wasm32, one inside an
/// external decoder ends the program.
#[derive(Debug, Clone, thiserror::Error)]
pub enum CodecError {
    #[error("unrecognized image format")]
    UnknownFormat,
    #[error("{format:?}: {reason}")]
    Unsupported { format: Format, reason: String },
    #[error("{format:?}: malformed data: {message}")]
    Malformed { format: Format, message: String },
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    #[error("{format:?}: encode failed: {message}")]
    Encode { format: Format, message: String },
    #[error("invalid image: {0}")]
    InvalidImage(String),
}

impl CodecError {
    pub(crate) fn malformed(format: Format, e: impl std::fmt::Display) -> Self {
        CodecError::Malformed { format, message: e.to_string() }
    }
    pub(crate) fn encode(format: Format, e: impl std::fmt::Display) -> Self {
        CodecError::Encode { format, message: e.to_string() }
    }
    pub(crate) fn unsupported(format: Format, reason: impl Into<String>) -> Self {
        CodecError::Unsupported { format, reason: reason.into() }
    }
    /// `format`'s codec is behind the Cargo feature `feature`, which this build leaves out.
    pub(crate) fn feature_missing(format: Format, feature: &str) -> Self {
        CodecError::unsupported(format, format!("this build leaves out the {feature} feature"))
    }
}
