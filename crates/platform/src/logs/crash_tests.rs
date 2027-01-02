//! Behaviour tests of `logs::crash`.
#![allow(clippy::expect_used, reason = "tests fail by panicking")]
use super::*;

/// Runs `body` in a child process of this test binary that runs only the trial `trial`, and
/// fails when the child fails or did not run it.
///
/// The hook, its crash log directory and the last-panic slot are process-wide, and `cargo test`
/// runs a binary's tests on parallel threads, so a panic in any other test of the binary would
/// land in the trial's report.
#[cfg(not(target_arch = "wasm32"))]
fn alone(trial: &str, body: fn()) {
    const DONE: &str = "CRAFT_CRASH_TRIAL_DONE";
    if let Some(done) = std::env::var_os(DONE) {
        body();
        std::fs::write(done, trial).expect("mark the trial done");
        return;
    }
    let module = module_path!().split_once("::").map_or(module_path!(), |(_, path)| path);
    let name = format!("{module}::{trial}");
    let done = std::env::temp_dir().join(format!("craft-crash-done-{trial}-{}", std::process::id()));
    let _ = std::fs::remove_file(&done);
    let out = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", &name, "--test-threads=1", "--nocapture"])
        .env(DONE, &done)
        .output()
        .expect("run the trial");
    let report = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{name} failed in its own process:\n{report}");
    assert_eq!(std::fs::read_to_string(&done).ok().as_deref(), Some(trial), "the child ran {name}:\n{report}");
    let _ = std::fs::remove_file(&done);
}

#[cfg(all(feature = "clipboard", unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
#[test]
fn a_clipboard_read_panic_is_reported_as_a_failed_read() {
    use crate::clipboard::{ClipboardError, bounded::Bounded};
    use std::time::Duration;

    alone("a_clipboard_read_panic_is_reported_as_a_failed_read", || {
        install("CrashTest", "1.2.3", None);
        let result = Bounded::default().run::<()>(Duration::MAX, || panic!("the clipboard decoder failed"));
        assert_eq!(result, Err(ClipboardError::Undecodable));
        assert!(take_last().is_none());
    });
}

// A panic on a named worker thread is kept for take_last with its message and thread, and appended to the crash log.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_worker_panic_is_kept_and_written_to_the_crash_log() {
    alone("a_worker_panic_is_kept_and_written_to_the_crash_log", || {
        let dir = std::env::temp_dir().join(format!("craft-crash-{}", std::process::id()));
        install("CrashTest", "1.2.3", Some(dir.clone()));
        let _ = take_last();
        let joined = std::thread::Builder::new().name("crash-test-worker".into()).spawn(|| panic!("boom in a worker")).expect("spawn").join();
        assert!(joined.is_err());
        let last = take_last().expect("the hook kept the panic");
        assert!(last.contains("boom in a worker") && last.contains("thread crash-test-worker"), "{last}");
        assert!(take_last().is_none(), "take_last empties the slot");
        let path = log_path().expect("crash log path");
        assert_eq!(path.parent(), Some(dir.as_path()));
        let log = std::fs::read_to_string(&path).expect("crash log");
        assert!(log.contains("=== CrashTest 1.2.3 (unix ") && log.contains("boom in a worker"), "{log}");
        record("window could not be created");
        assert!(std::fs::read_to_string(&path).expect("crash log").contains("window could not be created"));
        let _ = std::fs::remove_dir_all(dir);
    });
}

// A panic that repeats a reported one is reported once in a minute and once in each day's crash log, also when others
// come between, and a different one at once; the times are the test's.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_panic_that_repeats_is_reported_once_a_minute() {
    alone("a_panic_that_repeats_is_reported_once_a_minute", || {
        let noon = 86_400 * 100 + 43_200;
        assert!(report_now("the frame failed", noon, 0.0).is_some());
        assert!(report_now("the frame failed", noon, 0.0).is_none());
        assert!(report_now("the frame failed", noon + 59, 59.0).is_none());
        assert!(report_now("the frame failed", noon + 60, 60.0).is_some(), "a repeat after a minute is reported");
        assert!(report_now("the job failed", noon + 60, 60.0).is_some(), "a different panic is reported");
        assert!(report_now("the frame failed", noon + 61, 61.0).is_none(), "the two take turns");
        assert!(report_now("the job failed", noon + 62, 62.0).is_none(), "the two take turns");
        assert!(report_now("the frame failed", noon + 120, 120.0).is_some(), "each has a minute of its own");
        let midnight = 86_400 * 101;
        assert!(report_now("the frame failed", midnight - 1, 200.0).is_some());
        assert!(report_now("the frame failed", midnight, 201.0).is_some(), "the next day's crash log has the panic too");
    });
}

// The hook remembers a bounded number of reports: the oldest gives way, and its panic is reported again.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_bounded_number_of_reports_is_remembered() {
    alone("a_bounded_number_of_reports_is_remembered", || {
        for item in 0..=MAX_REPORTED {
            assert!(report_now(&format!("item {item} failed"), 0, 0.0).is_some());
        }
        assert_eq!(lock(&REPORTED).len(), MAX_REPORTED);
        assert!(report_now("item 1 failed", 0, 1.0).is_none(), "it is among the last ones");
        assert!(report_now("item 0 failed", 0, 1.0).is_some(), "it gave way");
    });
}

// A change of the system clock neither holds back the report of a repeat past its minute nor brings it forward.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_changed_system_clock_moves_no_report_of_a_repeat() {
    alone("a_changed_system_clock_moves_no_report_of_a_repeat", || {
        let (noon, hour) = (86_400 * 100 + 43_200, 3_600);
        assert!(report_now("the frame failed", noon, 0.0).is_some());
        assert!(report_now("the frame failed", noon - hour, 1.0).is_none());
        assert!(report_now("the frame failed", noon - hour + 59, 60.0).is_some(), "the clock went back an hour");
        assert!(report_now("the frame failed", noon + hour, 61.0).is_none(), "the clock went ahead two hours");
    });
}

// A repeat retries its failed report even after another panic is reported.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failed_report_can_be_retried_after_another_panic() {
    alone("a_failed_report_can_be_retried_after_another_panic", || {
        let noon = 86_400 * 100 + 43_200;
        let first = report_now("the frame failed", noon, 0.0).expect("the first report");
        retry_later(first, 1.0);
        assert!(report_now("the job failed", noon + 2, 2.0).is_some());
        assert!(report_now("the frame failed", noon + 3, 3.0).is_none());
        assert_eq!(take_retry("the job failed", 3.0), None);
        assert_eq!(take_retry("the frame failed", 3.0), Some(first));
        assert_eq!(take_retry("the frame failed", 3.0), None);
    });
}

// A late failure of a replaced report gives neither panic a retry.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_late_failed_write_leaves_a_later_report_alone() {
    alone("a_late_failed_write_leaves_a_later_report_alone", || {
        let noon = 86_400 * 100 + 43_200;
        let stalled = report_now("the frame failed", noon, 0.0).expect("the first report");
        assert!(report_now("the job failed", noon + 30, 30.0).is_some());
        let later = report_now("the frame failed", noon + 60, 60.0).expect("a report a minute later");
        retry_later(stalled, 61.0);
        assert_eq!(take_retry("the frame failed", 62.0), None, "the later report is not written twice");
        assert_eq!(take_retry("the job failed", 62.0), None, "the other report is not written twice");
        retry_later(later, 62.0);
        assert_eq!(take_retry("the frame failed", 62.0), None, "the retry is not due yet");
        assert_eq!(take_retry("the frame failed", 63.0), Some(later), "the later report's own retry");
    });
}

// The hook writes no second entry for a panic in the minute after its report, and take_last has it all the same.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_hook_keeps_a_repeat_for_take_last_alone() {
    alone("the_hook_keeps_a_repeat_for_take_last_alone", || {
        let dir = std::env::temp_dir().join(format!("craft-crash-repeat-{}", std::process::id()));
        install("CrashTest", "1.2.3", Some(dir.clone()));
        let fail = || {
            assert!(std::panic::catch_unwind(|| panic!("the frame failed")).is_err());
        };
        fail();
        let summary = take_last().expect("the hook kept the panic");
        let path = log_path().expect("crash log path");
        let log = std::fs::read_to_string(&path).expect("crash log");
        assert!(log.contains(&summary), "{log}");
        // The report is dated now, so the repeat is in its minute however long the report took to write.
        *lock(&REPORTED) = vec![Report { number: 0, summary, day: unix_secs() / 86_400, at: monotonic_secs(), retry_at: None }];
        std::fs::remove_file(&path).expect("remove the crash log");
        fail();
        assert!(take_last().is_some_and(|last| last.starts_with("the frame failed")), "the repeat is kept for take_last");
        assert!(!path.exists(), "the repeat is not written");
        let _ = std::fs::remove_dir_all(dir);
    });
}

// A report the crash log could not take is written by a repeat once the log is due again, in the minute of the report,
// and by no later one.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_repeat_writes_the_report_the_crash_log_could_not_take() {
    alone("a_repeat_writes_the_report_the_crash_log_could_not_take", || {
        let dir = std::env::temp_dir().join(format!("craft-crash-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A file where the log's directory goes: neither the directory nor the log can be created.
        std::fs::write(&dir, "in the way").expect("block the directory");
        install("CrashTest", "1.2.3", Some(dir.clone()));
        let fail = || {
            assert!(std::panic::catch_unwind(|| panic!("the frame failed")).is_err());
        };
        // The next repeat is in the minute of the report, however long the steps before it took, and a waiting retry is
        // due `wait` seconds from now. Returns whether a retry waits.
        let repeat_in = |wait: f64| {
            let mut reported = lock(&REPORTED);
            // No panic here: the hook would wait for the lock this holds.
            let Some(last) = reported.last_mut() else { return false };
            (last.day, last.at) = (unix_secs() / 86_400, monotonic_secs());
            last.retry_at = last.retry_at.map(|_| monotonic_secs() + wait);
            last.retry_at.is_some()
        };
        let path = log_path().expect("crash log path");
        fail();
        let summary = take_last().expect("the hook kept the panic");
        assert!(repeat_in(0.0), "the log could not take the report");
        fail();
        assert!(repeat_in(REPEAT_SECS), "nor the first repeat");
        std::fs::remove_file(&dir).expect("free the directory");
        fail();
        assert!(!path.exists(), "a repeat before the retry is due does not try the log");
        assert!(repeat_in(0.0), "the retry waits still");
        fail();
        let log = std::fs::read_to_string(&path).expect("the repeat wrote the crash log");
        assert_eq!(log.matches(&summary).count(), 1, "{log}");
        assert!(!repeat_in(0.0), "the log has the report");
        fail();
        assert_eq!(std::fs::read_to_string(&path).expect("crash log"), log, "the repeat after it is not written");
        let _ = std::fs::remove_dir_all(dir);
    });
}

/// Runs `f` on a thread of its own and returns how the thread ended.
#[cfg(not(target_arch = "wasm32"))]
fn on_a_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> std::thread::Result<T> {
    std::thread::Builder::new().name("crash-other-thread".into()).spawn(f).expect("spawn").join()
}

/// Runs its function when a panic drops it.
#[cfg(not(target_arch = "wasm32"))]
struct OnDrop<F: FnMut()>(F);
#[cfg(not(target_arch = "wasm32"))]
impl<F: FnMut()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

// A panic inside catch is in the crash log and is never kept for take_last, not even while it unwinds to catch: the drop
// of a value reads the slot between the hook and the return of catch. The panic kept before it stays, and so does one
// with the same message that another thread raises in that gap.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_caught_panic_leaves_the_kept_one_alone() {
    alone("a_caught_panic_leaves_the_kept_one_alone", || {
        let dir = std::env::temp_dir().join(format!("craft-crash-caught-{}", std::process::id()));
        install("CrashTest", "1.2.3", Some(dir.clone()));
        let mut unwinding = None;
        let caught = catch(|| {
            let _read = OnDrop(|| unwinding = Some(take_last()));
            panic!("the import failed")
        });
        assert_eq!(caught, Err::<(), _>(Panicked { message: "the import failed".into() }));
        assert_eq!(unwinding, Some(None), "take_last has nothing while the caught panic unwinds");
        let log = std::fs::read_to_string(log_path().expect("crash log path")).expect("crash log");
        assert!(log.contains("the import failed (at "), "{log}");

        assert!(on_a_thread(|| panic!("the preview failed")).is_err());
        assert!(catch(|| panic!("the import failed")).is_err());
        let last = take_last().expect("the uncaught panic is kept");
        assert!(last.starts_with("the preview failed (at "), "{last}");

        let caught = catch(|| {
            let _other = OnDrop(|| assert!(on_a_thread(|| panic!("the job failed")).is_err()));
            panic!("the job failed")
        });
        assert!(caught.is_err());
        let last = take_last().expect("the other thread's panic is kept");
        assert!(last.starts_with("the job failed (at ") && last.contains("thread crash-other-thread"), "{last}");
        let _ = std::fs::remove_dir_all(dir);
    });
}

// The closure of a catch is still inside it after a nested catch returned, whether that one caught a panic or not, and a
// thread is outside after the outer one returned.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_nested_catch_leaves_its_outer_one_in_place() {
    alone("a_nested_catch_leaves_its_outer_one_in_place", || {
        install("CrashTest", "1.2.3", None);
        let inners: [fn(); 2] = [|| panic!("the inner job failed"), || ()];
        for inner in inners {
            let mut unwinding = None;
            let caught = catch(|| {
                let _ = catch(inner);
                assert!(take_last().is_none());
                let _read = OnDrop(|| unwinding = Some(take_last()));
                panic!("the outer job failed")
            });
            assert_eq!(caught, Err::<(), _>(Panicked { message: "the outer job failed".into() }));
            assert_eq!(unwinding, Some(None), "take_last has nothing while the outer panic unwinds");
            assert!(take_last().is_none(), "the outer catch returned the panic");
        }
        assert!(std::panic::catch_unwind(|| panic!("the frame failed")).is_err());
        assert!(take_last().is_some_and(|last| last.starts_with("the frame failed (at ")), "a panic outside catch is kept");
    });
}

// A panic on a thread the closure of catch starts is kept: no caller has its error. One the closure resumes on its own
// thread is the error catch returns, so it is not kept, while an uncaught one from before with the same message is.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_thread_started_in_catch_reports_its_own_panic() {
    alone("a_thread_started_in_catch_reports_its_own_panic", || {
        install("CrashTest", "1.2.3", None);
        assert_eq!(catch(|| on_a_thread(|| panic!("the worker failed")).is_err()), Ok(true));
        assert!(take_last().is_some_and(|last| last.starts_with("the worker failed (at ")), "nothing else reports it");

        let resumed = || -> () { on_a_thread(|| panic!("the worker failed")).unwrap_or_else(|payload| std::panic::resume_unwind(payload)) };
        assert_eq!(catch(resumed), Err(Panicked { message: "the worker failed".into() }));
        assert!(take_last().is_none(), "the caller of catch reports the resumed panic");

        assert!(on_a_thread(|| panic!("the preview failed")).is_err());
        let payload = on_a_thread::<()>(|| panic!("the worker failed")).expect_err("the worker panicked");
        assert_eq!(catch(|| std::panic::resume_unwind(payload)), Err::<(), _>(Panicked { message: "the worker failed".into() }));
        let last = take_last().expect("the panic kept before the resumed one is there again");
        assert!(last.starts_with("the preview failed (at "), "{last}");

        assert!(on_a_thread(|| panic!("the worker failed")).is_err());
        assert!(catch(resumed).is_err());
        assert!(take_last().is_some_and(|last| last.starts_with("the worker failed (at ")), "the one from before catch stays");
        assert!(take_last().is_none());

        let pool = || -> () {
            assert!(on_a_thread(|| panic!("the worker failed")).is_err());
            resumed()
        };
        assert!(catch(pool).is_err());
        assert!(take_last().is_none(), "both workers had the panic the caller reports");

        let scoped = || {
            std::thread::scope(|scope| {
                scope.spawn(|| panic!("the worker failed"));
            });
        };
        assert!(catch(scoped).is_err_and(|panicked| !panicked.message.contains("the worker failed")));
        assert!(take_last().is_some_and(|last| last.starts_with("the worker failed (at ")), "the caller's error has no cause");
    });
}

// A panic the closure of catch recovers from itself is no error of catch, so it is kept once catch returns: when the
// closure ends well, when catch returns another panic, one resumed from another thread included, and when it started
// while the returned panic unwound. A panic of another thread that came after it stays.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_panic_recovered_inside_catch_is_kept() {
    /// Recovers from a panic of its own when it is dropped.
    struct RecoversInDrop;
    impl Drop for RecoversInDrop {
        fn drop(&mut self) {
            recover();
        }
    }
    fn recover() {
        assert!(std::panic::catch_unwind(|| panic!("the decoder failed")).is_err());
    }
    alone("a_panic_recovered_inside_catch_is_kept", || {
        install("CrashTest", "1.2.3", None);
        let kept = || take_last().is_some_and(|last| last.starts_with("the decoder failed (at "));
        assert_eq!(catch(recover), Ok(()));
        assert!(kept());

        let read = catch(|| {
            recover();
            let elsewhere = on_a_thread(take_last).expect("the other thread read the kept panic");
            (elsewhere, take_last().is_some())
        });
        assert_eq!(read, Ok((None, true)), "the code that recovered has the panic, another thread not yet");
        assert!(!kept(), "it was taken inside catch");
        let read = catch(|| {
            recover();
            catch(take_last)
        });
        assert!(matches!(read, Ok(Ok(Some(_)))), "code in a nested catch has it too");

        let caught = catch(|| -> () {
            let _recovers = RecoversInDrop;
            panic!("the import failed")
        });
        assert_eq!(caught, Err(Panicked { message: "the import failed".into() }));
        assert!(kept());

        let caught = catch(|| {
            recover();
            on_a_thread(|| panic!("the worker failed")).unwrap_or_else(|payload| std::panic::resume_unwind(payload))
        });
        assert_eq!(caught, Err::<(), _>(Panicked { message: "the worker failed".into() }));
        assert!(kept(), "and the resumed one is taken back");

        let caught = catch(|| {
            recover();
            on_a_thread(|| panic!("the job failed")).is_err()
        });
        assert_eq!(caught, Ok(true));
        assert!(take_last().is_some_and(|last| last.starts_with("the job failed (at ")), "the newest panic is kept");
        assert!(take_last().is_none());

        let read = catch(|| {
            recover();
            assert!(on_a_thread(|| panic!("the job failed")).is_err());
            on_a_thread(take_last).expect("the other thread read the kept panic")
        });
        assert!(matches!(read, Ok(Some(last)) if last.starts_with("the job failed (at ")));
        assert!(take_last().is_none(), "no older panic is shown after a newer one");
    });
}

// Two panics can have one message. The one catch returns is taken back, whichever came first: the other was recovered
// while the returned one unwound, or before the returned one was resumed from another thread.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn catch_takes_back_its_own_of_two_equal_messages() {
    fn recover(tile: usize) {
        assert!(std::panic::catch_unwind(|| panic!("tile {tile} failed")).is_err());
    }
    /// Recovers from a panic of the tile when it is dropped.
    struct RecoversInDrop(usize);
    impl Drop for RecoversInDrop {
        fn drop(&mut self) {
            recover(self.0);
        }
    }
    alone("catch_takes_back_its_own_of_two_equal_messages", || {
        install("CrashTest", "1.2.3", None);
        let tile = MAX_KEPT;
        recover(tile);
        let recovered = take_last();
        assert!(recovered.is_some());

        let caught = catch(|| -> () {
            let _recovers = RecoversInDrop(tile);
            panic!("tile {tile} failed")
        });
        assert!(caught.is_err());
        assert_eq!(take_last(), recovered);

        let caught = catch(|| -> () {
            recover(tile);
            on_a_thread(move || panic!("tile {tile} failed")).unwrap_or_else(|payload| std::panic::resume_unwind(payload))
        });
        assert!(caught.is_err());
        assert_eq!(take_last(), recovered);
        assert!(take_last().is_none());
    });
}

// A panic this thread recovered from in a nested catch is no worker's: it stays when the outer catch returns the panic of
// a worker with the same message.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_panic_recovered_in_a_nested_catch_outlives_a_resumed_one() {
    alone("a_panic_recovered_in_a_nested_catch_outlives_a_resumed_one", || {
        install("CrashTest", "1.2.3", None);
        let tile = MAX_KEPT;
        let caught = catch(|| -> () {
            let nested = catch(|| std::panic::catch_unwind(|| panic!("tile {tile} failed")).is_err());
            assert_eq!(nested, Ok(true));
            on_a_thread(move || panic!("tile {tile} failed")).unwrap_or_else(|payload| std::panic::resume_unwind(payload))
        });
        assert!(caught.is_err());
        let last = take_last().expect("the recovered panic is kept");
        assert!(!last.contains("thread crash-other-thread"), "{last}");
        assert!(take_last().is_none(), "the worker's panic is taken back");
    });
}

// The allocator can give the text of a resumed panic the address a recovered one's text had. The newer one has it, so
// that is the one returned.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_reused_text_address_is_of_the_newer_panic() {
    let kept = |number: u64, catch: Option<u64>| Kept {
        number,
        thread: std::thread::current().id(),
        catch,
        text: Text::Owned(8),
        message: "tile 1 failed".into(),
        summary: String::new(),
        superseded: false,
    };
    let mut panics = Panics { kept: vec![kept(2, Some(1)), kept(3, None)], gone: Vec::new(), running: vec![1] };
    panics.take_back(1, Text::Owned(8), "tile 1 failed");
    assert_eq!(panics.kept.iter().map(|panic| panic.number).collect::<Vec<_>>(), [2]);

    let mut panics = Panics { kept: vec![kept(2, Some(1))], gone: vec![kept(3, None)], running: vec![1] };
    panics.take_back(1, Text::Owned(8), "tile 1 failed");
    assert_eq!(panics.kept.iter().map(|panic| panic.number).collect::<Vec<_>>(), [2], "the newer one had already gone");
}

// A catch that runs for long can have any number of panics from after it, each with an address of its own: the newest are
// remembered.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_bounded_number_of_gone_panics_is_remembered() {
    let mut panics = Panics { kept: Vec::new(), gone: Vec::new(), running: vec![0] };
    for tile in 1..=MAX_GONE + 1 {
        panics.let_go(Kept {
            number: tile as u64,
            thread: std::thread::current().id(),
            catch: None,
            text: Text::Owned(tile),
            message: "the tile failed".into(),
            summary: String::new(),
            superseded: false,
        });
    }
    assert_eq!(panics.gone.len(), MAX_GONE);
    assert_eq!(panics.gone.first().map(|panic| panic.number), Some(2), "the oldest gave way");
}

// The panic a pool returns can be gone from the kept ones: more of its workers panicked than are kept, on threads of
// their own or inside a catch of a thread, or take_last had it. Those of the other workers are still taken back.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_workers_panics_go_with_a_returned_one_no_longer_kept() {
    type Payload = Box<dyn std::any::Any + Send>;
    fn fail() {
        std::panic::panic_any(String::from("the pool failed"))
    }
    fn worker() -> Payload {
        on_a_thread(fail).expect_err("the worker panicked")
    }
    /// Resumes the first one. The others live until then, so that each has an address of its own.
    fn resume_first(payloads: Vec<Payload>) {
        let mut payloads = payloads.into_iter();
        std::panic::resume_unwind(payloads.next().expect("a payload"))
    }
    alone("the_workers_panics_go_with_a_returned_one_no_longer_kept", || {
        install("CrashTest", "1.2.3", None);
        let workers = || resume_first((0..=MAX_KEPT).map(|_| worker()).collect());
        let in_a_catch = || {
            let recover = || std::panic::catch_unwind(fail).expect_err("the job panicked");
            let job = move || catch(|| (0..=MAX_KEPT).map(|_| recover()).collect::<Vec<_>>());
            resume_first(on_a_thread(job).expect("the worker ended").expect("catch returned no panic"))
        };
        let taken = || {
            let first = worker();
            assert!(take_last().is_some());
            resume_first(vec![first, worker()])
        };
        let pools: [(&str, &dyn Fn()); 3] = [("workers", &workers), ("in a catch", &in_a_catch), ("taken", &taken)];
        for (pool, run) in pools {
            assert_eq!(catch(run), Err(Panicked { message: "the pool failed".into() }), "{pool}");
            assert_eq!(take_last(), None, "{pool}: the caller of catch reports the panic");
            assert!(lock(&KEPT).gone.is_empty(), "{pool}: no catch runs that could return one");
        }
    });
}

// The payload of a caught panic is dropped after catch took the panic back, and its drop can use the crash log.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_payload_drops_after_its_panic_is_taken_back() {
    /// Reads take_last when it is dropped.
    struct ReadsInDrop(std::sync::mpsc::Sender<Option<String>>);
    impl Drop for ReadsInDrop {
        fn drop(&mut self) {
            let _ = self.0.send(take_last());
        }
    }
    alone("a_payload_drops_after_its_panic_is_taken_back", || {
        install("CrashTest", "1.2.3", None);
        let (read, last) = std::sync::mpsc::channel();
        assert!(catch(|| std::panic::panic_any(ReadsInDrop(read))).is_err());
        assert_eq!(last.recv().expect("the payload was dropped"), None);
    });
}

// A pool can run a job of one catch on a thread that is inside another. The panic is taken back by the catch that returns
// it, and the one it started in does not give it to take_last afterwards.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_panic_resumed_in_another_catch_is_taken_back() {
    alone("a_panic_resumed_in_another_catch_is_taken_back", || {
        install("CrashTest", "1.2.3", None);
        let caught = catch(|| {
            let payload = std::panic::catch_unwind::<_, ()>(|| panic!("the stolen job failed")).expect_err("the job panicked");
            on_a_thread(move || catch(|| std::panic::resume_unwind(payload))).expect("the other catch returned")
        });
        assert_eq!(caught, Ok(Err::<(), _>(Panicked { message: "the stolen job failed".into() })));
        assert!(take_last().is_none(), "the other catch returned the panic");
    });
}

// Code that recovers from more panics than are kept leaves the newest, the returned panic is still taken back, and
// take_last shows no older one after the newest.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_bounded_number_of_panics_is_kept() {
    alone("a_bounded_number_of_panics_is_kept", || {
        install("CrashTest", "1.2.3", None);
        let caught = catch(|| {
            for tile in 0..=MAX_KEPT {
                assert!(std::panic::catch_unwind(|| panic!("tile {tile} failed")).is_err());
            }
            let kept = lock(&KEPT).kept.len();
            assert_eq!(kept, MAX_KEPT);
            panic!("the import failed")
        });
        assert_eq!(caught, Err::<(), _>(Panicked { message: "the import failed".into() }));
        assert!(take_last().is_some_and(|last| last.starts_with(&format!("tile {MAX_KEPT} failed (at "))));
        assert!(take_last().is_none());

        /// Recovers from a panic in each of `depth` nested catches; the innermost counts the kept panics.
        fn nested(depth: usize) -> usize {
            if depth == 0 {
                return lock(&KEPT).kept.len();
            }
            assert!(std::panic::catch_unwind(|| panic!("job {depth} failed")).is_err());
            catch(|| nested(depth - 1)).expect("no catch returns a panic")
        }
        assert_eq!(catch(|| nested(MAX_KEPT + 1)), Ok(MAX_KEPT + 1), "each running catch has its own");
        let kept = lock(&KEPT).kept.len();
        assert_eq!(kept, MAX_KEPT, "none runs any more");
        assert!(take_last().is_some_and(|last| last.starts_with("job 1 failed (at ")));
    });
}

// Panics that wait for their own catch push no uncaught one out, however many there are.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn waiting_panics_leave_the_uncaught_one() {
    /// Panics in `depth` catches, each inside the drop of a value the last one's panic unwinds, and reads take_last on
    /// another thread in the innermost.
    struct Nested {
        depth: usize,
        read: std::sync::mpsc::Sender<Option<String>>,
    }
    impl Drop for Nested {
        fn drop(&mut self) {
            if self.depth == 0 {
                let _ = self.read.send(on_a_thread(take_last).ok().flatten());
                return;
            }
            let (depth, read) = (self.depth - 1, self.read.clone());
            let _ = catch(|| {
                let _nested = Nested { depth, read };
                panic!("job {depth} failed")
            });
        }
    }
    alone("waiting_panics_leave_the_uncaught_one", || {
        install("CrashTest", "1.2.3", None);
        assert!(on_a_thread(|| panic!("the preview failed")).is_err());
        let (read, last) = std::sync::mpsc::channel();
        drop(Nested { depth: MAX_KEPT + 1, read });
        let last = last.recv().expect("the innermost catch read take_last");
        assert!(last.is_some_and(|last| last.starts_with("the preview failed (at ")), "the uncaught panic is there");
        assert!(take_last().is_none(), "every other one was returned");
    });
}

// Text a panic quotes between backticks (std quotes the string it was slicing, which can be the
// user's writing) reaches neither take_last, the crash log nor the Panicked that catch returns;
// an unpaired backtick hides the rest, a message without backticks is unchanged, and catch still
// leaves a quoted panic out of take_last.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_panic_report_leaves_out_quoted_text() {
    alone("a_panic_report_leaves_out_quoted_text", || {
        let dir = std::env::temp_dir().join(format!("craft-crash-quoted-{}", std::process::id()));
        install("CrashTest", "1.2.3", Some(dir.clone()));
        let _ = take_last();
        let secret = "Dear Ms Smith";
        let joined = std::thread::Builder::new()
            .name("crash-quoted-worker".into())
            .spawn(move || panic!("byte index 5 is not a char boundary; it is inside 'é' (bytes 4..6) of `{secret}`"))
            .expect("spawn")
            .join();
        assert!(joined.is_err());
        let last = take_last().expect("the hook kept the panic");
        assert!(last.starts_with("byte index 5 is not a char boundary") && last.contains("of `…` (at "), "{last}");
        assert!(!last.contains(secret), "{last}");
        let log = std::fs::read_to_string(log_path().expect("crash log path")).expect("crash log");
        assert!(log.contains("of `…` (at ") && !log.contains(secret), "{log}");

        let caught = catch(|| -> u8 { panic!("of `{secret}` and `more`") });
        let message = caught.expect_err("the closure panicked").message;
        assert!(message.starts_with("of `…`") && message.contains(" and "), "the text outside the backticks stays: {message}");
        assert!(!message.contains(secret) && !message.contains("more"), "{message}");
        assert!(take_last().is_none(), "a caught quoted panic is reported once, by the caller");
        let caught = catch(|| -> u8 { panic!("of `half a sentence that {secret} wrote") });
        let message = caught.expect_err("the closure panicked").message;
        assert!(
            message.starts_with("of `") && !message.contains("half a sentence") && !message.contains(secret),
            "an unpaired backtick hides the rest: {message}"
        );
        assert!(take_last().is_none());
        let plain = "index out of bounds: the len is 3 but the index is 5";
        let caught = catch(|| -> u8 { panic!("{plain}") });
        assert_eq!(caught.map_err(|p| p.message), Err(plain.to_owned()), "a message without backticks is unchanged");
        assert!(take_last().is_none());
        let _ = std::fs::remove_dir_all(dir);
    });
}

// The path in a panic's message reaches neither take_last, the crash log nor the Panicked that catch returns, and an
// error that the app records has none either.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_panic_report_leaves_out_paths() {
    alone("a_panic_report_leaves_out_paths", || {
        let dir = std::env::temp_dir().join(format!("craft-crash-path-{}", std::process::id()));
        install("CrashTest", "1.2.3", Some(dir.clone()));
        let fail = || panic!("cannot read /Users/ann/Client X/logo.ai: denied (os error 13)");
        assert!(std::panic::catch_unwind(fail).is_err());
        let last = take_last().expect("the hook kept the panic");
        assert!(last.starts_with("cannot read <path> (os error 13) (at "), "{last}");
        let caught = catch(fail).map_err(|p| p.message);
        assert_eq!(caught, Err("cannot read <path> (os error 13)".to_owned()));
        record(r"no window: C:\Users\Ann\gl.dll");
        let log = std::fs::read_to_string(log_path().expect("crash log path")).expect("crash log");
        assert!(log.contains("\ncannot read <path> (os error 13) (at ") && log.contains("\nno window: <path>\n"), "{log}");
        assert!(!log.contains("Client X") && !log.contains("Ann"), "{log}");
        let _ = std::fs::remove_dir_all(dir);
    });
}

// A message with line breaks takes one line of the crash log, so none of its own lines can pass for the start of an entry.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_message_with_line_breaks_starts_no_entry() {
    alone("a_message_with_line_breaks_starts_no_entry", || {
        let dir = std::env::temp_dir().join(format!("craft-crash-lines-{}", std::process::id()));
        install("CrashTest", "1.2.3", Some(dir.clone()));
        assert!(std::panic::catch_unwind(|| panic!("left\n=== Other 9.9 (unix 1)\r\u{1b}[2J")).is_err());
        let log = std::fs::read_to_string(log_path().expect("crash log path")).expect("crash log");
        assert_eq!(log.lines().filter(|line| line.starts_with("=== ")).count(), 1, "{log}");
        assert!(log.contains("\nleft\\n=== Other 9.9 (unix 1)\\r\\u{1b}[2J (at "), "{log}");
        assert!(take_last().is_some_and(|last| last.starts_with("left\n===")), "the error window has the lines");
        let _ = std::fs::remove_dir_all(dir);
    });
}

// `install` removes crash logs that are too old, and `log_paths` has the others, also those of earlier runs.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn installing_removes_old_crash_logs_and_lists_the_others() {
    alone("installing_removes_old_crash_logs_and_lists_the_others", || {
        assert!(log_paths().is_empty(), "no directory yet");
        let dir = std::env::temp_dir().join(format!("craft-crash-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("make the directory");
        let file = |days: u64| {
            let path = dir.join(files::name(unix_secs() / 86_400 - days));
            std::fs::write(&path, "=== CrashTest 1.2.2 (unix 1)\n").expect("write a crash log");
            path
        };
        let (recent, old) = (file(2), file(30));
        install("CrashTest", "1.2.3", Some(dir.clone()));
        assert!(!old.exists(), "a month old");
        assert_eq!(log_paths(), std::slice::from_ref(&recent));
        record("window could not be created");
        assert_eq!(log_paths(), [log_path().expect("crash log path"), recent]);
        let _ = std::fs::remove_dir_all(dir);
    });
}
