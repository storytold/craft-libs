//! Evidence from one submission attempt. Queue acceptance is distinct from physical output.

/// A queue-assigned identifier, in the transport's own namespace.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum JobId {
    /// A named CUPS request such as `Office-42`.
    Cups(String),
    /// A numeric IPP `job-id` on the selected scheduler.
    Ipp(u32),
    /// A Windows spooler's numeric job identifier.
    Windows(u32),
}

impl std::fmt::Display for JobId {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cups(id) => out.write_str(id),
            Self::Ipp(id) | Self::Windows(id) => write!(out, "{id}"),
        }
    }
}

/// Native diagnostic information from the submission operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum NativeStatus {
    /// The IPP response status code.
    Ipp(u16),
    /// The Win32/XPS HRESULT reported by the Windows print backend.
    WindowsHResult(i32),
    /// The print command or helper's native process exit code.
    ProcessExit(i32),
    /// The signal that ended a Unix print command or helper.
    Signal(i32),
}

impl NativeStatus {
    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn from_exit(status: std::process::ExitStatus) -> Option<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt as _;
            if let Some(signal) = status.signal() {
                return Some(Self::Signal(signal));
            }
        }
        status.code().map(Self::ProcessExit)
    }
}

impl std::fmt::Display for NativeStatus {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::Ipp(code) => write!(out, "IPP status 0x{code:04x}"),
            Self::WindowsHResult(code) => write!(out, "Windows HRESULT 0x{:08x}", code as u32),
            Self::ProcessExit(code) if code < 0 => write!(out, "process exit 0x{:08x}", code as u32),
            Self::ProcessExit(code) => write!(out, "process exit {code}"),
            Self::Signal(signal) => write!(out, "process signal {signal}"),
        }
    }
}

/// A queue acknowledgement. A successful [`Outcome`] confirms acceptance.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Receipt {
    /// The acknowledgement text returned by the backend.
    pub message: String,
    /// The identifier the queue provided, when available to this backend.
    pub job_id: Option<JobId>,
    /// The native response status, when the backend exposes it.
    pub status: Option<NativeStatus>,
}

impl Receipt {
    pub(crate) fn message(message: String) -> Self {
        Self { message, job_id: None, status: None }
    }

    #[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
    pub(crate) fn cups(message: String) -> Self {
        let job_id = message.lines().find_map(|line| line.strip_prefix("request id is ")).and_then(|text| {
            let id = text.split_whitespace().next()?;
            let (queue, number) = id.rsplit_once('-')?;
            (!queue.is_empty() && number.bytes().all(|c| c.is_ascii_digit()) && number.parse::<u32>().is_ok_and(|id| id > 0))
                .then(|| JobId::Cups(id.to_owned()))
        });
        Self { message, job_id, status: None }
    }
}

/// What went wrong during an attempt, together with the strongest available queue evidence.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Failure {
    /// The job failed before submission or the scheduler explicitly refused it.
    NotSubmitted {
        /// Backend diagnostic text.
        message: String,
        /// The native refusal or failure code, if available.
        status: Option<NativeStatus>,
    },
    /// The attempt may have reached the queue, or the queue accepted it but not as asked (its
    /// `receipt` then names the job). Do not retry or fall back automatically.
    OutcomeUnknown {
        /// Backend diagnostic text.
        message: String,
        /// The native failure code, if available.
        status: Option<NativeStatus>,
        /// Any positive acknowledgement received before the failure.
        receipt: Option<Receipt>,
    },
}

impl Failure {
    pub(crate) fn not_submitted(message: impl Into<String>) -> Self {
        Self::NotSubmitted { message: message.into(), status: None }
    }

    pub(crate) fn unknown(message: impl Into<String>) -> Self {
        Self::OutcomeUnknown { message: message.into(), status: None, receipt: None }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn with_status(mut self, code: Option<NativeStatus>) -> Self {
        let (Self::NotSubmitted { status, .. } | Self::OutcomeUnknown { status, .. }) = &mut self;
        *status = code;
        self
    }
}

#[cfg(windows)]
impl From<crate::Error> for Failure {
    fn from(error: crate::Error) -> Self {
        let message = error.message().to_owned();
        if error.may_be_queued() { Self::unknown(message) } else { Self::not_submitted(message) }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotSubmitted { message, status } => {
                out.write_str(message)?;
                if let Some(status) = status {
                    write!(out, " ({status})")?;
                }
                Ok(())
            }
            Self::OutcomeUnknown { message, receipt, status } => {
                out.write_str(message)?;
                if let Some(receipt) = receipt {
                    match &receipt.job_id {
                        Some(id) => write!(out, " (queue job {id})")?,
                        None => write!(out, " (queue receipt: {})", receipt.message)?,
                    }
                    if let Some(acknowledgement) = receipt.status
                        && Some(acknowledgement) != *status
                    {
                        write!(out, " (queue acknowledgement: {acknowledgement})")?;
                    }
                }
                if let Some(status) = status {
                    write!(out, " ({status})")?;
                }
                out.write_str(". The final outcome is unknown. Check the printer's queue before printing again.")
            }
        }
    }
}

impl std::error::Error for Failure {}

/// The result of submitting a job once. A successful receipt confirms queue acceptance.
pub type Outcome = Result<Receipt, Failure>;
