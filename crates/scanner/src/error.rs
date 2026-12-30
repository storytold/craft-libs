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
    /// A previous job may still be running. Inspect the scanner before retrying.
    CheckRequired,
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
    /// A TWAIN driver was loaded when the app last stopped without closing it. Load TWAIN again only once the person
    /// has been told why and agreed (`twain::DriverMarker` on Windows).
    ConfirmReload,
    Other,
}

/// A single scanner job whose end could not be confirmed: an eSCL submission, the job of a Linux
/// scanner driver that was killed while it ran or whose end was not seen, or a TWAIN driver whose
/// job may still be running or that did not close. Every copy identifies only this job, so a late
/// acknowledgement cannot clear a later one.
#[derive(Clone, Debug)]
pub struct DeviceCheck(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl DeviceCheck {
    pub(crate) fn pending() -> Self {
        Self(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)))
    }

    pub(crate) fn required(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Acknowledge an independent check that this scanner is idle. This sends no
    /// request, never retries the job and does not shorten the normal cooldown.
    pub fn confirm_idle(&self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

impl PartialEq for DeviceCheck {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for DeviceCheck {}

/// What the backend reported after a stop request. A terminal job status
/// describes the operation, not the position of the paper or scan head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StopOutcome {
    /// The backend acknowledged cancellation.
    Cancelled,
    /// The operation completed despite the request.
    Completed,
    /// The operation ended in error instead of reporting cancellation.
    Failed,
    /// The operation may still be running.
    Unconfirmed,
}

/// A failed scanner operation.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ScanError {
    kind: ErrorKind,
    message: String,
    check: Option<DeviceCheck>,
    stop: Option<(crate::Source, StopOutcome)>,
    windows_code: Option<i32>,
}

impl ScanError {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), check: None, stop: None, windows_code: None }
    }

    /// Windows' own error code (an HRESULT) when Windows reported the failure, such as `0x80004005` for an unspecified
    /// error. It is kept as Windows gave it, beside the kind this crate chose, so an app can show it, log it or decide
    /// to retry: Windows can report a failure as an unspecified error with nothing scanned.
    pub fn windows_code(&self) -> Option<i32> {
        self.windows_code
    }

    #[cfg(any(windows, test))]
    pub(crate) fn with_windows_code(mut self, code: Option<i32>) -> Self {
        self.windows_code = code;
        self
    }

    /// Say which step of a scan a busy refusal came from, as `stage` names it (`while configuring the scanner`), so a
    /// hardware report shows where Windows refused. Only a busy refusal is changed; its kind and Windows code stay.
    #[cfg(any(windows, test))]
    pub(crate) fn at_stage(mut self, stage: &str) -> Self {
        if self.kind == ErrorKind::Busy {
            self.append_detail(&format!("It was refused {stage}."));
        }
        self
    }

    /// Actual source and stop outcome when a Windows scan ended without usable files.
    /// Absence of a report is not evidence that a device stopped.
    pub fn stop_outcome(&self) -> Option<(crate::Source, StopOutcome)> {
        self.stop
    }

    #[cfg(windows)]
    pub(crate) fn with_stop(mut self, source: crate::Source, outcome: Option<StopOutcome>) -> Self {
        self.stop = outcome.map(|state| (source, state));
        self
    }

    #[cfg(any(windows, target_os = "linux", test))]
    pub(crate) fn append_detail(&mut self, note: &str) {
        self.message = joined(&self.message, note);
    }

    pub(crate) fn with_check(mut self, check: &DeviceCheck) -> Self {
        self.check = check.required().then(|| check.clone());
        self
    }

    /// If present, verify that the scanner is idle before attempting another job.
    pub fn check_before_retry(&self) -> Option<&DeviceCheck> {
        self.check.as_ref().filter(|check| check.required())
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
