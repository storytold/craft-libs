//! The limits, progress and errors of a DWG read whose DXF is written out instead of returned
//! ([`crate::decode_to`]). Built on every target, so the same code compiles where DWG is not
//! supported and the read is an error.

use crate::Limits;

/// The size limits of [`crate::decode_to`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StreamLimits {
    /// The largest DWG file read at all. One section of the file may unpack to 1 GiB, and to twice
    /// this limit when that is more (in a 32-bit build, to less than 2 GiB).
    pub max_dwg_bytes: u64,
    /// The most DXF written. It bounds what a damaged file can put on the caller's disk; the DXF
    /// is not held in memory.
    pub max_dxf_bytes: u64,
}

impl Default for StreamLimits {
    /// The DWG limit of [`Limits::DEFAULT`], and [`Limits::MAX_DXF_BYTES`] of DXF.
    fn default() -> Self {
        Self { max_dwg_bytes: Limits::DEFAULT.max_dwg_bytes as u64, max_dxf_bytes: Limits::MAX_DXF_BYTES }
    }
}

/// How far [`crate::decode_to`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StreamProgress {
    /// The DWG is being read; this many thousandths are done. A conversion in this process
    /// ([`crate::allow_in_process`]) stays at 0 until it writes.
    Reading(u16),
    /// The DXF is being written; the caller's writer has this many bytes of it.
    Writing(u64),
}

/// Why [`crate::decode_to`] did not write a whole DXF. What it wrote before is not a drawing.
#[derive(Debug)]
#[non_exhaustive]
pub enum StreamError {
    /// The DWG can't be read or converted, or is over a limit; the message says why.
    Failed(String),
    /// The caller's source or writer failed.
    Io(std::io::Error),
    /// The caller's `watch` answered [`std::ops::ControlFlow::Break`].
    Canceled,
}

impl std::fmt::Display for StreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed(why) => f.write_str(why),
            Self::Io(e) => write!(f, "DWG: the file can't be read, or its drawing data can't be written: {e}"),
            Self::Canceled => f.write_str("DWG: the reading was canceled"),
        }
    }
}

impl std::error::Error for StreamError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Failed(_) | Self::Canceled => None,
        }
    }
}

impl From<std::io::Error> for StreamError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
