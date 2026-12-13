//! Why a scan or a scanner query failed: a kind a caller can act on, and the English message to show.

use std::fmt;

/// What went wrong, as far as the scanner or its driver said. `Other` when it gave no reason this can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The caller cancelled.
    Cancelled,
    /// The scanner is running another job.
    Busy,
    /// The scanner is resting after a job that did not end cleanly; try again shortly.
    Resting,
    /// The feeder holds no paper.
    FeederEmpty,
    /// The paper jammed.
    PaperJam,
    /// More than one sheet fed at once.
    DoubleFeed,
    /// A cover, door or hatch is open.
    CoverOpen,
    /// The scanner is off, unplugged or out of reach.
    Offline,
    /// The driver or system component this route needs is not installed.
    NotInstalled,
    /// The scanner or driver does not offer the requested setting.
    Unsupported,
    /// The address is not one this crate contacts.
    Address,
    /// The scan reached a page or data limit.
    Limit,
    Other,
}

/// A failed scanner operation.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ScanError {
    kind: ErrorKind,
    message: String,
}

impl ScanError {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    pub(crate) fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "Scan cancelled.")
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// The English message for the user, as the earlier `String` errors gave it.
    pub fn message(&self) -> &str {
        &self.message
    }
}

/// Two messages as one text: `first` gets a closing period only when it does not already end a sentence.
pub(crate) fn joined(first: &str, then: &str) -> String {
    let first = first.trim_end();
    if first.ends_with(['.', '!', '?']) { format!("{first} {then}") } else { format!("{first}. {then}") }
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ScanError {}

impl From<String> for ScanError {
    fn from(message: String) -> Self {
        Self::new(ErrorKind::Other, message)
    }
}

impl From<&str> for ScanError {
    fn from(message: &str) -> Self {
        Self::new(ErrorKind::Other, message)
    }
}

impl From<ScanError> for String {
    fn from(error: ScanError) -> Self {
        error.message
    }
}
