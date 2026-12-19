//! What a cancellable conversion tells its caller. Built on every target, so the same code compiles
//! where DWG is not supported and the conversion there is an error.

/// Why a cancellable decode did not return a drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecodeError {
    /// The caller's cancel check said stop; the worker was stopped.
    Cancelled,
    /// The conversion failed, with the message `worker::decode` gives.
    Failed(String),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("DWG: reading was cancelled"),
            Self::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for DecodeError {}

/// The stages of a conversion, in order; a stage only moves forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum DecodeStage {
    /// The worker is starting.
    Starting,
    /// The DWG's objects are being decoded; [`DecodeProgress::per_mille`] says how far.
    Reading,
    /// Application objects, proxies and the whole-drawing passes.
    Converting,
    /// The DXF text is being written.
    Writing,
}

/// Where a conversion is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DecodeProgress {
    /// The stage reached.
    pub stage: DecodeStage,
    /// Thousandths of [`DecodeStage::Reading`] done; `None` in the other stages.
    pub per_mille: Option<u16>,
}
