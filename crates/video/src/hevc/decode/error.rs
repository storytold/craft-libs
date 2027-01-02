use craft_media::bitstream::BitError;

/// Errors produced by the decoder.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The bitstream ended early or contained an invalid Exp-Golomb code.
    #[error("bitstream error: {0}")]
    Bitstream(#[from] BitError),
    /// A syntax element had a value outside its legal range.
    #[error("invalid bitstream: {0}")]
    Invalid(String),
    /// A valid feature this decoder does not implement (yet).
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// A slice referenced a parameter set that has not been received.
    #[error("missing parameter set: {0}")]
    MissingParameterSet(String),
}

impl Error {
    /// Which of the codings of [`crate::Unsupported`] this refusal is about.
    pub fn unsupported_cause(&self) -> Option<crate::Unsupported> {
        use crate::Unsupported::{Chroma444, Monochrome};
        let Error::Unsupported(message) = self else { return None };
        match message.as_str() {
            m if m == sampling_refused(MONOCHROME) => Some(Monochrome),
            m if m == sampling_refused(FULL_CHROMA) || m == sampling_refused(SEPARATE_PLANES) => Some(Chroma444),
            _ => None,
        }
    }
}

pub(crate) const MONOCHROME: &str = "monochrome";
pub(crate) const FULL_CHROMA: &str = "4:4:4";
pub(crate) const SEPARATE_PLANES: &str = "4:4:4 with separate colour planes";

/// The refusal of the chroma sampling `what`, with no decoder.
pub(crate) fn sampling_refused(what: &str) -> String {
    format!("{what} (only 4:2:0 and 4:2:2)")
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(msg.into()))
}

pub(crate) fn unsupported<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Unsupported(msg.into()))
}

/// `ensure!(cond, "message")` returns `Error::Invalid` when `cond` is false.
macro_rules! ensure {
    ($cond:expr, $($arg:tt)+) => {
        if !$cond {
            return Err($crate::hevc::decode::error::Error::Invalid(format!($($arg)+)));
        }
    };
}
pub(crate) use ensure;
