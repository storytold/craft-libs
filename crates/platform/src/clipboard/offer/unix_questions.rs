//! Questions to the Wayland compositor that a Copy, a Paste or the paste probe waits for, and the copies and clears that
//! wait for the display server. A compositor can accept a connection and never answer on it, so each runs on a worker
//! and the caller waits a bounded time.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a caller waits for the compositor's answer: as long as a client that tracks offers waits when it starts.
pub(super) const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// The process's questions. Every clipboard shares them, so a compositor that stops answering holds one worker and one
/// connection at most, however often the user pastes.
static QUESTIONS: Questions = Questions::new();

/// Questions asked one at a time, so that callers on several threads can't leave a waiting worker each.
struct Questions {
    turn: Mutex<Turn>,
    /// Told when [`Turn::asking`] ends.
    ended: Condvar,
}

/// Why a question gave nothing.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Missed {
    /// It was not asked: an earlier one took the time or still waits, or no worker started.
    NotStarted,
    /// It was asked and had no answer in time.
    GivenUp,
}

/// Who asks now. Locked only to read or change it, never while a caller waits for an answer.
struct Turn {
    /// A caller waits for the answer to its question and still has time left.
    asking: bool,
    /// The worker of the last question that got no answer in time. Until it ends, no other question is asked.
    waiting: Option<JoinHandle<()>>,
    /// The question of `waiting` puts something on the clipboard or clears it.
    writes: bool,
    /// How often a caller found another one asking.
    #[cfg(test)]
    queued: usize,
}

impl Turn {
    fn silent(&self) -> bool {
        self.waiting.as_ref().is_some_and(|worker| !worker.is_finished())
    }
}

impl Questions {
    const fn new() -> Self {
        let turn = Turn {
            asking: false,
            waiting: None,
            writes: false,
            #[cfg(test)]
            queued: 0,
        };
        Self { turn: Mutex::new(turn), ended: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, Turn> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The turn once no other caller asks, and what is left of `limit` then; `None` when the wait for it used that up.
    fn turn(&self, limit: Duration) -> Option<(MutexGuard<'_, Turn>, Duration)> {
        let turn = self.lock();
        if !turn.asking {
            return Some((turn, limit));
        }
        let called = Instant::now();
        let others_ask = |turn: &mut Turn| {
            #[cfg(test)]
            {
                turn.queued += 1;
            }
            turn.asking
        };
        let (turn, _) = self.ended.wait_timeout_while(turn, limit, others_ask).unwrap_or_else(PoisonError::into_inner);
        let left = limit.saturating_sub(called.elapsed());
        (!left.is_zero()).then_some((turn, left))
    }

    /// What `question` gives on a worker within `limit`; `None` when it gives nothing by then, and at once, without
    /// asking, while the worker of an earlier question still waits. The time another caller's question takes first counts
    /// toward `limit`.
    fn ask<T: Send + 'static>(&self, limit: Duration, question: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        self.run(limit, false, question).ok()
    }

    /// [`Questions::ask`] for a `write` to the clipboard, which can still reach it after `limit`
    /// ([`Questions::unfinished`]).
    fn publish<T: Send + 'static>(&self, limit: Duration, write: impl FnOnce() -> T + Send + 'static) -> Result<T, Missed> {
        self.run(limit, true, write)
    }

    fn run<T: Send + 'static>(&self, limit: Duration, writes: bool, question: impl FnOnce() -> T + Send + 'static) -> Result<T, Missed> {
        let (mut turn, left) = self.turn(limit).ok_or(Missed::NotStarted)?;
        if turn.silent() {
            return Err(Missed::NotStarted);
        }
        turn.asking = true;
        turn.waiting = None;
        drop(turn);
        let (answer, waiting) = answer_of(left, question);
        let answer = answer.ok_or(if waiting.is_some() { Missed::GivenUp } else { Missed::NotStarted });
        let mut turn = self.lock();
        turn.asking = false;
        turn.waiting = waiting;
        turn.writes = writes;
        drop(turn);
        self.ended.notify_all();
        answer
    }

    /// Whether a question that got no answer in time still waits for one, or another caller's still has none after `limit`.
    fn silent(&self, limit: Duration) -> bool {
        self.turn(limit).is_none_or(|(turn, _)| turn.silent())
    }

    /// Whether a write that did not end in time still runs.
    fn unfinished(&self) -> bool {
        let turn = self.lock();
        turn.writes && turn.silent()
    }
}

/// What `question` gives on a worker within `limit`, or the worker when it gives nothing by then.
fn answer_of<T: Send + 'static>(limit: Duration, question: impl FnOnce() -> T + Send + 'static) -> (Option<T>, Option<JoinHandle<()>>) {
    let (send, receive) = mpsc::channel();
    let worker = std::thread::Builder::new().name("craft-clipboard-question".into()).spawn(move || {
        let _ = send.send(question());
    });
    let Ok(worker) = worker else { return (None, None) };
    match receive.recv_timeout(limit) {
        Ok(answer) => (Some(answer), None),
        Err(_) => (None, Some(worker)),
    }
}

/// Asks the compositor `question`, which opens a connection of its own, and waits up to `limit` for the answer, after a
/// question another thread asked before it. `None` when none came, and at once while an earlier question that got no
/// answer in time still waits for one ([`silent`]).
pub(super) fn ask<T: Send + 'static>(limit: Duration, question: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    QUESTIONS.ask(limit, question)
}

/// Whether the compositor owes an answer: a question that got none in time still waits, or one another thread asks now
/// still has none after `limit`. A caller that then makes a call without a time limit of its own could wait for good.
pub(super) fn silent(limit: Duration) -> bool {
    QUESTIONS.silent(limit)
}

/// Whether a question that got no answer in time still waits for one. Unlike [`silent`], this does not count one that
/// another thread asks now, and it never waits.
pub(super) fn unanswered() -> bool {
    QUESTIONS.lock().silent()
}

/// Runs `write`, which puts a copy on the clipboard or clears it, as [`ask`] runs a question. After
/// [`Missed::GivenUp`] it may still reach the clipboard while [`unfinished`].
pub(super) fn publish<T: Send + 'static>(limit: Duration, write: impl FnOnce() -> T + Send + 'static) -> Result<T, Missed> {
    QUESTIONS.publish(limit, write)
}

/// Whether a write that did not end in time still runs, so it could replace what a later one puts on the clipboard. The
/// caller holds the process's write lock, so no other write starts meanwhile.
pub(super) fn unfinished() -> bool {
    QUESTIONS.unfinished()
}

#[cfg(test)]
#[test]
fn a_write_that_did_not_end_in_time_is_unfinished_until_it_ends() {
    let questions = Questions::new();
    let (answer, held) = mpsc::channel::<()>();
    assert_eq!(questions.ask(Duration::ZERO, move || held.recv().is_ok()), None);
    assert!(questions.silent(Duration::MAX));
    assert!(!questions.unfinished(), "a question leaves the clipboard as it is");
    answer.send(()).unwrap();
    while questions.silent(Duration::MAX) {
        std::thread::yield_now();
    }

    let (take, held) = mpsc::channel::<()>();
    assert_eq!(questions.publish(Duration::ZERO, move || held.recv().is_ok()), Err(Missed::GivenUp));
    assert!(questions.unfinished());
    assert_eq!(questions.publish(Duration::MAX, || ()), Err(Missed::NotStarted));
    assert!(questions.unfinished(), "the first write still runs");
    take.send(()).unwrap();
    while questions.silent(Duration::MAX) {
        std::thread::yield_now();
    }
    assert!(!questions.unfinished());
    assert_eq!(questions.publish(Duration::MAX, || 7), Ok(7));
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
    while questions.silent(Duration::MAX) {
        std::thread::yield_now();
    }
    assert_eq!(questions.ask(Duration::MAX, || 7), Some(7));
    assert_eq!(questions.ask(Duration::MAX, || 8), Some(8), "an answered question holds nothing");
}

#[cfg(test)]
#[test]
fn a_caller_waits_no_longer_than_its_own_limit_for_another_question() {
    static ASKED: Questions = Questions::new();
    // Asked on the worker of the first question, so its caller waits meanwhile, without a limit.
    let meanwhile = ASKED.ask(Duration::MAX, || (ASKED.silent(Duration::ZERO), ASKED.ask(Duration::ZERO, || ())));
    assert_eq!(meanwhile, Some((true, None)), "the first question has no answer yet, and the others have no time to wait");
    assert!(!ASKED.silent(Duration::ZERO), "the first question got its answer");
}

#[cfg(test)]
#[test]
fn a_question_asked_during_another_is_asked_after_it() {
    static ASKED: Questions = Questions::new();
    let second = ASKED.ask(Duration::MAX, || {
        let second = std::thread::spawn(|| ASKED.ask(Duration::MAX, || 2));
        // Answered once the second caller waits. One that is turned away instead ends its thread.
        while ASKED.lock().queued == 0 && !second.is_finished() {
            std::thread::yield_now();
        }
        second
    });
    assert_eq!(second.unwrap().join().unwrap(), Some(2));
}
