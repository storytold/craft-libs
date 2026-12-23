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

// A panic that repeats the reported one is reported once in a minute and once in each day's crash log, and a different
// one at once; the times are the test's.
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
        assert!(report_now("the frame failed", noon + 60, 60.0).is_some(), "and so is the first one after it");
        let midnight = 86_400 * 101;
        assert!(report_now("the frame failed", midnight - 1, 200.0).is_some());
        assert!(report_now("the frame failed", midnight, 201.0).is_some(), "the next day's crash log has the panic too");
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

// A write that fails after a later report of the same panic makes no repeat write that report again: a stalled write can
// end after the minute of its report. The later report's own failed write does.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_late_failed_write_leaves_a_later_report_alone() {
    alone("a_late_failed_write_leaves_a_later_report_alone", || {
        let noon = 86_400 * 100 + 43_200;
        let stalled = report_now("the frame failed", noon, 0.0).expect("the first report");
        let later = report_now("the frame failed", noon + 60, 60.0).expect("a report a minute later");
        retry_later(stalled, 61.0);
        assert_eq!(take_retry("the frame failed", 70.0), None, "the later report is not written twice");
        retry_later(later, 61.0);
        assert_eq!(take_retry("the frame failed", 61.0), None, "the retry is not due yet");
        assert_eq!(take_retry("the frame failed", 62.0), Some(later), "the later report's own retry");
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
        *lock(&REPORTED) = Some(Report { number: 0, summary, day: unix_secs() / 86_400, at: monotonic_secs(), retry_at: None });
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
            let Some(last) = reported.as_mut() else { return false };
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
