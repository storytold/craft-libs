//! Tests for the install queue.

use craft_ui::testing::trial;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use super::*;

fn os(s: &str) -> OsString {
    OsString::from(s)
}

fn line(parts: &[&str]) -> Vec<OsString> {
    parts.iter().map(|p| os(p)).collect()
}

fn install() -> Vec<OsString> {
    line(&["apt-get", "install", "-y"])
}

fn remove() -> Vec<OsString> {
    line(&["apt-get", "remove", "-y"])
}

/// Every call made, as `command + targets` with the targets sorted.
#[derive(Default)]
struct Calls(Mutex<Vec<Vec<OsString>>>);

impl Calls {
    fn record(&self, command: &[OsString], targets: &[OsString]) {
        let mut targets = targets.to_vec();
        targets.sort();
        self.0.lock().unwrap().push(command.iter().cloned().chain(targets).collect());
    }

    fn taken(&self) -> Vec<Vec<OsString>> {
        let mut calls = std::mem::take(&mut *self.0.lock().unwrap());
        calls.sort();
        calls
    }
}

/// Starts `jobs` (command, target) while an install is running, so they all wait; lets that
/// install finish once every one of them has said it is waiting. Returns their outcomes.
fn behind_a_running_install(
    queue: &Queue,
    jobs: &[(Vec<OsString>, &str)],
    exec: &(dyn Fn(&[OsString], &[OsString]) -> TypedOutcome + Sync),
) -> Vec<Option<TypedOutcome>> {
    let (started, has_started) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let (turned, turns) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            queue.alone(&|| false, &mut |_| {}, || {
                started.send(()).unwrap();
                released.recv().unwrap();
            });
        });
        has_started.recv().unwrap();
        let handles: Vec<_> = jobs
            .iter()
            .map(|(command, target)| {
                let turned = turned.clone();
                scope.spawn(move || {
                    let mut turn = |waiting: bool| {
                        if waiting {
                            turned.send(()).unwrap();
                        }
                    };
                    queue.batched_reason(command.clone(), os(target), &|| false, &mut turn, exec)
                })
            })
            .collect();
        for _ in jobs {
            turns.recv().unwrap();
        }
        release.send(()).unwrap();
        handles.into_iter().map(|h| h.join().ok()).collect()
    })
}

/// What a job of `installers_never_run_at_the_same_time` tells the test first.
enum Heard {
    /// The queue made it wait.
    Waiting,
    /// Its installer is running, and stays running until the test sends on this channel.
    Running(mpsc::Sender<()>),
}

/// Each kind of job in turn holds the installer while jobs of every kind are started, and each of
/// those must wait. Each later call also stays running until the test has checked that it runs alone.
#[trial]
fn installers_never_run_at_the_same_time() {
    let queue = Queue::new();
    let (inside, most, handled) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    // The kinds of job: 0 an install, 1 a removal, 2 a lone installer.
    for first in 0..3 {
        std::thread::scope(|scope| {
            let (said, hears) = mpsc::channel();
            let job = |i: usize| {
                let said = said.clone();
                let (queue, inside, most, handled) = (&queue, &inside, &most, &handled);
                scope.spawn(move || {
                    let run = |targets: usize| {
                        most.fetch_max(inside.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                        let (go, held) = mpsc::channel();
                        said.send(Heard::Running(go)).unwrap();
                        held.recv().unwrap();
                        inside.fetch_sub(1, Ordering::SeqCst);
                        handled.fetch_add(targets, Ordering::SeqCst);
                    };
                    let mut turn = |waiting: bool| {
                        if waiting {
                            said.send(Heard::Waiting).unwrap();
                        }
                    };
                    let exec = |_: &[OsString], targets: &[OsString]| {
                        run(targets.len());
                        Ok(())
                    };
                    match (first + i) % 3 {
                        0 => queue.batched(install(), os(&format!("{first}-{i}.deb")), &|| false, &mut turn, &exec).unwrap(),
                        1 => queue.batched(remove(), os(&format!("app{first}-{i}")), &|| false, &mut turn, &exec).unwrap(),
                        _ => queue.alone(&|| false, &mut turn, || run(1)).unwrap(),
                    }
                });
            };
            job(0);
            let Heard::Running(holder) = hears.recv().unwrap() else {
                panic!("the first job waited with no other installer running");
            };
            for i in 1..8 {
                job(i);
                assert!(matches!(hears.recv().unwrap(), Heard::Waiting), "job {i} started while job 0 of round {first} was running");
            }
            drop(said);
            holder.send(()).unwrap();
            // Every job has said it waits; from here on each call says it is running.
            for heard in hears.iter() {
                let Heard::Running(go) = heard else {
                    panic!("a job said twice that it waits");
                };
                assert_eq!(inside.load(Ordering::SeqCst), 1);
                go.send(()).unwrap();
            }
        });
    }
    assert_eq!(most.load(Ordering::SeqCst), 1);
    assert_eq!(handled.load(Ordering::SeqCst), 24);
}

#[trial]
fn a_waiting_job_can_be_cancelled_and_is_left_out_of_the_call() {
    let queue = Queue::new();
    let calls = Calls::default();
    let cancel = AtomicBool::new(false);
    let (started, has_started) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let (turned, turns) = mpsc::channel();
    std::thread::scope(|scope| {
        let (queue, calls, cancel) = (&queue, &calls, &cancel);
        scope.spawn(move || {
            queue.alone(&|| false, &mut |_| {}, || {
                started.send(()).unwrap();
                released.recv().unwrap();
            });
        });
        has_started.recv().unwrap();
        let exec = |command: &[OsString], targets: &[OsString]| {
            calls.record(command, targets);
            Ok(())
        };
        let turned_too = turned.clone();
        let leaving = scope.spawn(move || {
            queue.batched(install(), os("a.deb"), &|| cancel.load(Ordering::SeqCst), &mut |waiting| turned.send(waiting).unwrap(), &exec)
        });
        let staying = scope.spawn(move || queue.batched(install(), os("b.deb"), &|| false, &mut |waiting| turned_too.send(waiting).unwrap(), &exec));
        assert!(turns.recv().unwrap() && turns.recv().unwrap());
        cancel.store(true, Ordering::SeqCst);
        // It leaves while the other install is still running, without waiting for its turn.
        assert_eq!(leaving.join().unwrap(), Err("cancelled".to_string()));
        assert!(calls.0.lock().unwrap().is_empty());
        release.send(()).unwrap();
        assert_eq!(staying.join().unwrap(), Ok(()));
    });
    assert_eq!(calls.taken(), [line(&["apt-get", "install", "-y", "b.deb"])]);
}

#[trial]
fn an_installer_that_dies_frees_the_queue_and_fails_its_jobs() {
    let queue = Queue::new();
    let jobs = [(install(), "a.deb"), (install(), "b.deb")];
    let results = behind_a_running_install(&queue, &jobs, &|_, targets| {
        assert_eq!(targets.len(), 2);
        panic!("the installer died")
    });
    // The job that made the call unwound; the other was told.
    assert!(results.contains(&None), "{results:?}");
    assert!(
        results.iter().any(|result| matches!(result, Some(Err(why)) if why.to_string() == "the system installer was interrupted")),
        "{results:?}"
    );
    assert_eq!(queue.batched(install(), os("c.deb"), &|| false, &mut |_| {}, &|_, _| Ok(())), Ok(()));
}

#[trial]
fn every_job_in_a_failed_batch_keeps_the_reason_for_later_translation() {
    let queue = Queue::new();
    let jobs = [(install(), "a.deb"), (install(), "b.deb")];
    let calls = AtomicUsize::new(0);
    let raw = "拒否 {reason}";
    let failure = Reason::data(raw).context("couldn't install: {reason}", &[]);
    let results = behind_a_running_install(&queue, &jobs, &|_, targets| {
        calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(targets.len(), jobs.len());
        Err(failure.clone())
    });
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    fn translated(text: &str, args: &[(&str, &str)]) -> String {
        assert_eq!(text, "couldn't install: {reason}");
        crate::translate::fill("installation refused: {reason}", args)
    }
    for result in results {
        let why = result.expect("job returned").expect_err("shared call failed");
        assert_eq!(why, failure);
        assert!(why.translated(translated).contains(raw));
        assert_ne!(why.translated(translated), why.to_string());
    }
}
