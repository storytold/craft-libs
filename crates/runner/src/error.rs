//! Why a job ended without a result.

use craft_ipc::{ErrorObject, LinkError, wire};

use crate::protocol::{JobType, Missing, PromptError, ProtocolRange, ProtocolUnsupported, code};

/// Why a job ended without a result. The texts are in English. An app shows its own, translated text
/// for the cases that a person can do something about.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunnerError {
    /// No runner is running and none is installed. This is the ordinary state of a computer.
    NotInstalled,
    /// A runner is installed and not running, and the app does not start it.
    NotRunning,
    /// The runner is older than this app needs. It speaks these protocol versions.
    TooOld(ProtocolRange),
    /// The runner is newer than this app can talk to. It speaks these protocol versions.
    TooNew(ProtocolRange),
    /// The runner does not have this job type.
    NotOffered(JobType),
    /// The runner cannot do this job before these things are there.
    NotReady {
        /// The job type.
        job: JobType,
        /// What it needs.
        missing: Vec<Missing>,
    },
    /// The clicks or the description cannot be used.
    Prompt(PromptError),
    /// The size of the picture does not fit its pixels, or the picture is too large.
    Picture(String),
    /// The runner refused the request, with this code and text.
    Refused {
        /// The error code, or an empty text.
        code: String,
        /// The text of the runner.
        message: String,
    },
    /// The runner tried and could not do the job.
    Failed(String),
    /// The job was canceled.
    Canceled,
    /// The runner stopped, or the connection to it ended.
    Lost,
    /// The runner did not answer in time.
    TimedOut,
    /// The runner's answer does not follow the protocol.
    Answer(String),
    /// The runner is installed and could not be started.
    Start(String),
}

impl std::fmt::Display for RunnerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInstalled => write!(f, "no runner is installed"),
            Self::NotRunning => write!(f, "the runner is not running"),
            Self::TooOld(range) => write!(f, "the runner is too old for this app (it speaks protocol {} to {})", range.min, range.max),
            Self::TooNew(range) => write!(f, "the runner is too new for this app (it speaks protocol {} to {})", range.min, range.max),
            Self::NotOffered(job) => write!(f, "the runner has no job {}", job.as_str()),
            Self::NotReady { job, .. } => write!(f, "the runner cannot do the job {} yet", job.as_str()),
            Self::Prompt(err) => write!(f, "{err}"),
            Self::Picture(text) | Self::Failed(text) => write!(f, "{text}"),
            Self::Refused { message, .. } => write!(f, "the runner refused the request: {message}"),
            Self::Canceled => write!(f, "the job was canceled"),
            Self::Lost => write!(f, "the runner stopped"),
            Self::TimedOut => write!(f, "the runner did not answer in time"),
            Self::Answer(text) => write!(f, "the runner's answer cannot be used: {text}"),
            Self::Start(text) => write!(f, "the runner could not be started: {text}"),
        }
    }
}

impl std::error::Error for RunnerError {}

impl RunnerError {
    /// The error for a runner that speaks only `runner` while the app speaks `app`. Versions in the wrong
    /// order, or one that the app speaks too, tell nothing about which program must be updated.
    pub(crate) fn other_protocol(runner: ProtocolRange, app: ProtocolRange) -> Self {
        if runner.min > runner.max || runner.newest_common(app).is_some() {
            return Self::Answer(format!("it has no protocol version in common, and it speaks {} to {}", runner.min, runner.max));
        }
        if runner.max < app.min { Self::TooOld(runner) } else { Self::TooNew(runner) }
    }

    /// An error of the connection.
    pub(crate) fn from_link(err: LinkError) -> Self {
        match err {
            LinkError::Timeout => Self::TimedOut,
            LinkError::NotInstalled { .. } => Self::NotInstalled,
            LinkError::Protocol { server_min, server_max } => Self::other_protocol(
                ProtocolRange { min: server_min, max: server_max },
                ProtocolRange { min: wire::PROTOCOL_MIN, max: wire::PROTOCOL_MAX },
            ),
            LinkError::Busy(message) => Self::Refused { code: "busy".into(), message },
            LinkError::Refused { .. } | LinkError::NotReady(_) => Self::Start(err.to_string()),
            LinkError::Io(_) | LinkError::Closed | LinkError::Auth | LinkError::Mismatch { .. } => Self::Lost,
            other => Self::Answer(other.to_string()),
        }
    }

    /// An error that the runner sent.
    pub(crate) fn from_refusal(refusal: ErrorObject) -> Self {
        if refusal.code == code::PROTOCOL_UNSUPPORTED
            && let Ok(range) = serde_json::from_value::<ProtocolUnsupported>(refusal.data.into())
        {
            return Self::other_protocol(ProtocolRange { min: range.server_min, max: range.server_max }, ProtocolRange::SUPPORTED);
        }
        Self::Refused { code: refusal.code, message: refusal.message }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_versions_that_do_not_meet_tell_which_program_is_old() {
        let range = |min, max| ProtocolRange { min, max };
        let app = range(2, 3);
        for (runner, expect) in [
            (range(1, 1), Some(RunnerError::TooOld(range(1, 1)))),
            (range(4, 5), Some(RunnerError::TooNew(range(4, 5)))),
            (range(3, 4), None),
            (range(1, 2), None),
            (range(5, 1), None),
        ] {
            let found = RunnerError::other_protocol(runner, app);
            match expect {
                Some(expect) => assert_eq!(found, expect),
                None => assert!(matches!(found, RunnerError::Answer(_)), "{runner:?}: {found:?}"),
            }
        }
    }
}
