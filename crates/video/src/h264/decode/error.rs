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
        use crate::Unsupported::{Chroma444, Interlaced, Monochrome};
        let Error::Unsupported(message) = self else { return None };
        match message.as_str() {
            INTERLACED => Some(Interlaced),
            m if m == chroma_refused(3) => Some(Chroma444),
            m if m == chroma_refused(0) => Some(Monochrome),
            _ => None,
        }
    }
}

/// The refusal of field coded and field/frame adaptive streams.
pub(crate) const INTERLACED: &str = "interlaced (field / MBAFF) coding";

/// The refusal of a chroma sampling (`chroma_format_idc`) with no decoder.
pub(crate) fn chroma_refused(idc: u32) -> String {
    format!("chroma_format_idc {idc} (only 4:2:0 and 4:2:2 are implemented)")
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
            return Err($crate::h264::decode::error::Error::Invalid(format!($($arg)+)));
        }
    };
}
pub(crate) use ensure;
