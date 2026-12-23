//! Panics: a panic anywhere (UI pass, frame workers, background jobs) is logged with its thread
//! and location, written to a crash log with a backtrace, and kept for the app's error window.
//!
//! Code returns errors and never panics; this is the net for one that escapes anyway. Without it
//! a panic on the UI thread closes a desktop launch silently, and one in a worker leaves a view
//! blank with no trace. [`catch`] turns a panic inside an import, an export or a command into an
//! error the app shows, so the open documents stay in place.
//!
//! The crash log is `<dir>/crash-<days since 1970>.log`, appended to, one entry per panic:
//! `=== <App> <version> (unix <secs>)`, the summary, the backtrace. On the web there is no file;
//! the previous hook still prints to the browser console. Text a panic message quotes between
//! backticks is left out everywhere the message goes: it can be the user's writing.
//!
//! ```ignore
//! crash::install("PhotoCraft", env!("CARGO_PKG_VERSION"), Some(log_dir));
//! let opened = crash::catch(|| import(path))
//!     .unwrap_or_else(|_| Err(t("Open failed with an internal error (logged); your open documents are unchanged")));
//! if let Some(summary) = crash::take_last() { error_window.show(summary); }
//! ```

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

/// The app name, version and crash log directory the hook reads.
#[cfg_attr(target_arch = "wasm32", allow(dead_code, reason = "the file side is native only"))]
struct State {
    app: &'static str,
    version: &'static str,
    dir: Option<PathBuf>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// The most recent panic summary.
static LAST: Mutex<Option<String>> = Mutex::new(None);
/// What the hook reported last.
static REPORTED: Mutex<Option<Report>> = Mutex::new(None);
/// The number of the next report.
static NEXT_REPORT: AtomicU64 = AtomicU64::new(0);
/// The seconds after a report in which the hook does not report the same panic again.
const REPEAT_SECS: f64 = 60.0;
/// The seconds after a failed write of a report in which no repeat tries the crash log again.
#[cfg(not(target_arch = "wasm32"))]
const RETRY_SECS: f64 = 1.0;

/// The panic the hook reported last and when.
struct Report {
    /// Its number in the process: a write that fails after a later report of the same panic leaves that one alone.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code, reason = "the file side is native only"))]
    number: u64,
    summary: String,
    /// The Unix day of the crash log the report is in.
    day: u64,
    /// The monotonic time of the report in seconds: a change of the system clock moves no repeat's minute.
    at: f64,
    /// The crash log could not take the report: the monotonic time in seconds from which a repeat writes it.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code, reason = "the file side is native only"))]
    retry_at: Option<f64>,
}

/// A poisoned lock is taken over: the hook runs while panicking and must not panic itself.
fn lock<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| payload.downcast_ref::<String>().cloned()).unwrap_or_else(|| "panic".into())
}

fn unix_secs() -> u64 {
    (crate::clock::unix_ms() / 1000.0) as u64
}

fn monotonic_secs() -> f64 {
    crate::clock::monotonic_ms() / 1000.0
}

/// The number of the report the hook makes of the panic `summary` at the Unix time `unix` and the monotonic time `now`,
/// in seconds: none while it repeats the panic of the last report, except once in [`REPEAT_SECS`] and on another day,
/// whose crash log has no report of it.
fn report_now(summary: &str, unix: u64, now: f64) -> Option<u64> {
    let day = unix / 86_400;
    let mut reported = lock(&REPORTED);
    if reported.as_ref().is_some_and(|last| last.summary == summary && last.day == day && now - last.at < REPEAT_SECS) {
        return None;
    }
    let number = NEXT_REPORT.fetch_add(1, Ordering::Relaxed);
    *reported = Some(Report { number, summary: summary.to_owned(), day, at: now, retry_at: None });
    Some(number)
}

/// The number of the report the crash log could not take, when a repeat of the panic `summary` at the monotonic time
/// `now` in seconds writes it; one repeat gets the answer.
#[cfg(not(target_arch = "wasm32"))]
fn take_retry(summary: &str, now: f64) -> Option<u64> {
    let mut reported = lock(&REPORTED);
    let last = reported.as_mut().filter(|last| last.summary == summary)?;
    last.retry_at.take_if(|at| *at <= now).map(|_| last.number)
}

/// Lets a repeat write the report `number` again, [`RETRY_SECS`] after the write that failed at the monotonic time `now`
/// in seconds. A report the hook made since then has its own write.
#[cfg(not(target_arch = "wasm32"))]
fn retry_later(number: u64, now: f64) {
    if let Some(last) = lock(&REPORTED).as_mut().filter(|last| last.number == number) {
        last.retry_at = Some(now + RETRY_SECS);
    }
}

/// Writes the report `number` of the panic `summary` to the crash log. When the log cannot take it, a repeat tries again
/// after [`RETRY_SECS`].
#[cfg(not(target_arch = "wasm32"))]
fn write_report(summary: &str, number: u64) {
    if write_log(summary).is_err() {
        retry_later(number, monotonic_secs());
    }
}

/// Appends `summary` with a backtrace to today's crash log; without a directory there is nothing to write.
#[cfg(not(target_arch = "wasm32"))]
fn write_log(summary: &str) -> std::io::Result<()> {
    use std::io::Write;
    let Some(path) = log_path() else { return Ok(()) };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    let (app, version) = lock(&STATE).as_ref().map_or(("app", ""), |s| (s.app, s.version));
    let backtrace = std::backtrace::Backtrace::force_capture();
    // One write: a log that takes no more bytes gets no start of an entry for each try.
    f.write_all(format!("=== {app} {version} (unix {})\n{summary}\n{backtrace}\n\n", unix_secs()).as_bytes())
}

/// A panic caught by [`catch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panicked {
    /// The panic message with its backticked spans replaced by `…` (`"panic"` when it carried no
    /// text).
    pub message: String,
}

impl std::fmt::Display for Panicked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // new: the message alone; the app words the error the user sees
        f.write_str(&self.message)
    }
}

impl std::error::Error for Panicked {}

impl Panicked {
    /// The panic a caught `payload` carries: its message decoded and redacted as the crash hook does.
    pub fn of(payload: &(dyn std::any::Any + Send)) -> Panicked {
        Panicked { message: redact_quoted(&payload_message(payload)) }
    }
}

/// Install the panic hook, once per process; later calls only change `app`, `version` and the
/// crash log directory (`None`: standard error and the log only, as on the web and in tests).
///
/// The hook stores `<message> (at <file>:<line>, thread <name>)` for [`take_last`], with the
/// message's backticked spans replaced by `…` (std quotes the text it was handling there, which
/// can be the user's), and appends it with a forced backtrace
/// to the crash log. It reports the summary once as `<app> internal error: …`: through
/// `log::error!` when a logger takes errors (the app's logger also prints it to standard error),
/// otherwise straight to standard error. On the web it logs and then calls the previous hook, so
/// the panic still reaches the browser console.
///
/// A panic that repeats the last reported one within a minute is only kept for [`take_last`]: work an app catches and
/// runs again in each frame can panic in each frame, and one report and backtrace say all of it. When the crash log could
/// not take that report, a repeat tries the log again once a second until it does. [`install`] called again reports the
/// next panic whatever it is, so the new directory's log has it.
pub fn install(app: &'static str, version: &'static str, dir: Option<PathBuf>) {
    // filmcraft: crates/ui-egui/src/crash.rs:15 with pc: apps/photocraft/src/crash_guard.rs:11 (log::error!)
    *lock(&STATE) = Some(State { app, version, dir });
    *lock(&REPORTED) = None;
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        #[cfg(target_arch = "wasm32")]
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let message = Panicked::of(info.payload()).message;
            let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
            let thread = std::thread::current().name().unwrap_or("unnamed").to_owned();
            let summary = format!("{message} (at {at}, thread {thread})");
            *lock(&LAST) = Some(summary.clone());
            #[cfg_attr(target_arch = "wasm32", allow(unused_variables, reason = "the file side is native only"))]
            let Some(number) = report_now(&summary, unix_secs(), monotonic_secs()) else {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(number) = take_retry(&summary, monotonic_secs()) {
                    write_report(&summary, number);
                }
                return;
            };
            let app = lock(&STATE).as_ref().map_or("app", |s| s.app);
            #[cfg(not(target_arch = "wasm32"))]
            {
                if log::log_enabled!(log::Level::Error) {
                    log::error!("{app} internal error: {summary}");
                } else {
                    use std::io::Write as _;
                    // `eprintln!` panics on a closed standard error, and a panic inside the hook aborts.
                    let _ = writeln!(std::io::stderr(), "{app} internal error: {summary}");
                }
                write_report(&summary, number);
            }
            #[cfg(target_arch = "wasm32")]
            {
                log::error!("{app} internal error: {summary}");
                prev(info);
            }
        }));
    });
}

/// `message` with each backticked span replaced by `…`, so a panic text carries no quoted user
/// data: std quotes the string it was slicing (``byte index 5 is not a char boundary; … of `<the
/// string>` ``), and that string can be the user's writing. An unpaired backtick leaves the rest
/// of the message out too.
fn redact_quoted(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    for (i, part) in message.split('`').enumerate() {
        if i % 2 == 1 {
            out.push_str("`…");
        } else {
            if i > 0 {
                out.push('`');
            }
            out.push_str(part);
        }
    }
    out
}

/// Write a fatal error that isn't a panic (the window could not be created) to the crash log.
pub fn record(message: &str) {
    // filmcraft: crates/ui-egui/src/crash.rs:45
    #[cfg(not(target_arch = "wasm32"))]
    let _ = write_log(message);
    #[cfg(target_arch = "wasm32")]
    let _ = message;
}

/// Take the last panic summary that [`catch`] did not turn into an error; the app's error window
/// shows it once.
pub fn take_last() -> Option<String> {
    // filmcraft: crates/ui-egui/src/crash.rs:50
    lock(&LAST).take()
}

/// Today's crash log file, when [`install`] was given a directory.
pub fn log_path() -> Option<PathBuf> {
    // filmcraft: crates/ui-egui/src/crash.rs:55
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = lock(&STATE).as_ref()?.dir.clone()?;
        Some(dir.join(format!("crash-{}.log", unix_secs() / 86_400)))
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// Run `f`; a panic inside it is logged by the hook and comes back as [`Panicked`], its message
/// redacted as the hook redacts it. The caller reports that error, so the panic is not kept for
/// [`take_last`] as well.
pub fn catch<T>(f: impl FnOnce() -> T) -> Result<T, Panicked> {
    // pc: apps/photocraft/src/crash_guard.rs:20
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|payload| {
        // The hook stored the redacted message; comparing the raw one would keep a quoted panic.
        let panicked = Panicked::of(&*payload);
        let mut last = lock(&LAST);
        if last.as_deref().is_some_and(|summary| summary.starts_with(&panicked.message)) {
            *last = None;
        }
        panicked
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "crash_tests.rs"]
mod crash_tests;
