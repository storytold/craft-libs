//! One fact of a report, and the worker that reads it within a time limit.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Instant;

use serde::{Serialize, Serializer};

/// What the system answered to one question.
///
/// A known fact serializes as its value. Other facts serialize as the text of [`Fact::reason`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Fact<T> {
    /// The answer.
    Known(T),
    /// The system does not tell this here. On its own, it serializes as `"unknown"`. [`super::SystemFacts`] leaves it out.
    #[default]
    Unknown,
    /// No answer came within the time limit.
    NotAnswered,
    /// Not asked, because an earlier question of the same kind still waits for its answer.
    NotChecked,
}

impl<T> Fact<T> {
    /// The answer, when there is one.
    pub fn known(&self) -> Option<&T> {
        match self {
            Self::Known(value) => Some(value),
            _ => None,
        }
    }

    /// Whether the system does not tell this. Such a fact is left out of a report.
    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }

    /// Why there is no answer, in English for a report; `None` for a known fact.
    pub fn reason(&self) -> Option<&'static str> {
        match self {
            Self::Known(_) => None,
            Self::Unknown => Some("unknown"),
            Self::NotAnswered => Some("did not answer"),
            Self::NotChecked => Some("not checked"),
        }
    }
}

impl<T> From<Option<T>> for Fact<T> {
    fn from(answer: Option<T>) -> Self {
        answer.map_or(Self::Unknown, Self::Known)
    }
}

impl<T: Serialize> Serialize for Fact<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Known(value) => value.serialize(serializer),
            _ => serializer.serialize_str(self.reason().unwrap_or_default()),
        }
    }
}

/// Runs the questions of one kind, one at a time. A question that never gets its answer keeps its one thread, and
/// no further thread is started for that kind.
#[derive(Clone, Debug, Default)]
pub(super) struct Slot(Arc<AtomicBool>);

/// Frees the slot when the question ends, also when it panics.
pub(super) struct Busy(Arc<AtomicBool>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// A question that was asked, or the reason why it was not.
pub(super) enum Asked<T> {
    Waiting(Receiver<Option<T>>),
    Not(Fact<T>),
}

impl Slot {
    /// Takes the slot until the result is dropped; `None` while another question has it.
    pub(super) fn take(&self) -> Option<Busy> {
        (!self.0.swap(true, Ordering::AcqRel)).then(|| Busy(self.0.clone()))
    }

    /// Starts `question` on a thread of its own, unless the one before it still runs.
    pub(super) fn ask<T: Send + 'static>(&self, question: impl FnOnce() -> Option<T> + Send + 'static) -> Asked<T> {
        let Some(busy) = self.take() else { return Asked::Not(Fact::NotChecked) };
        let (tx, rx) = mpsc::channel();
        let run = move || {
            let answer = {
                let _busy = busy;
                question()
            };
            // The caller may have stopped waiting.
            let _ = tx.send(answer);
        };
        match std::thread::Builder::new().name("craft-diagnostics".to_owned()).spawn(run) {
            Ok(_) => Asked::Waiting(rx),
            Err(_) => Asked::Not(Fact::Unknown),
        }
    }
}

impl<T> Asked<T> {
    /// The answer, waited for until `deadline`.
    pub(super) fn wait(self, deadline: Instant) -> Fact<T> {
        match self {
            Self::Not(fact) => fact,
            Self::Waiting(answer) => match answer.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(answer) => answer.into(),
                Err(RecvTimeoutError::Timeout) => Fact::NotAnswered,
                Err(RecvTimeoutError::Disconnected) => Fact::Unknown,
            },
        }
    }
}
