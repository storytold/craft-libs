//! Questions to the Wayland compositor that a Copy, a Paste or the paste probe waits for. A compositor can accept a
//! connection and never answer on it, so each question runs on a worker and the caller waits a bounded time.

use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

/// How long a caller waits for the compositor's answer: as long as a client that tracks offers waits when it starts.
pub(super) const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// The process's questions. Every clipboard shares them, so a compositor that stops answering holds one worker and one
/// connection at most, however often the user pastes.
static QUESTIONS: Questions = Questions::new();

/// Questions asked one at a time.
struct Questions {
    /// The worker of the last question that got no answer in time. Until it ends, no other question is asked.
    waiting: Mutex<Option<JoinHandle<()>>>,
}

impl Questions {
    const fn new() -> Self {
        Self { waiting: Mutex::new(None) }
    }

    fn lock(&self) -> MutexGuard<'_, Option<JoinHandle<()>>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What `question` gives on a worker within `limit`; `None` when it gives nothing by then, and at once, without
    /// asking, while the worker of an earlier question still waits.
    fn ask<T: Send + 'static>(&self, limit: Duration, question: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        // Held while this waits, so that questions asked at the same time can't leave a waiting worker each.
        let mut waiting = self.lock();
        if waiting.as_ref().is_some_and(|worker| !worker.is_finished()) {
            return None;
        }
        *waiting = None;
        let (send, receive) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("craft-clipboard-question".into())
            .spawn(move || {
                let _ = send.send(question());
            })
            .ok()?;
        let answer = receive.recv_timeout(limit).ok();
        if answer.is_none() {
            *waiting = Some(worker);
        }
        answer
    }
}

/// Asks the compositor `question`, which opens a connection of its own, and waits up to `limit` for the answer. `None`
/// when none came, and at once while an earlier question still waits for its answer ([`silent`]).
pub(super) fn ask<T: Send + 'static>(limit: Duration, question: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    QUESTIONS.ask(limit, question)
}

/// Whether a question that got no answer in time still waits for one.
pub(super) fn silent() -> bool {
    QUESTIONS.lock().as_ref().is_some_and(|worker| !worker.is_finished())
}

#[cfg(test)]
#[test]
fn a_question_without_an_answer_holds_one_worker() {
    let questions = Questions::new();
    let (release, held) = mpsc::channel::<()>();
    assert_eq!(questions.ask(Duration::ZERO, move || held.recv().is_ok()), None);
    let (asked, asks) = mpsc::channel();
    for _ in 0..3 {
        let asked = asked.clone();
        assert_eq!(questions.ask(Duration::MAX, move || asked.send(()).is_ok()), None, "the first question still waits");
    }
    drop(asked);
    assert_eq!(asks.recv(), Err(mpsc::RecvError), "no other question was asked");
    // The answer comes after all: its worker ends, and the next questions are asked.
    release.send(()).unwrap();
    while !questions.lock().as_ref().unwrap().is_finished() {
        std::thread::yield_now();
    }
    assert_eq!(questions.ask(Duration::MAX, || 7), Some(7));
    assert_eq!(questions.ask(Duration::MAX, || 8), Some(8), "an answered question holds nothing");
}
