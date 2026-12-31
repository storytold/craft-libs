//! Panics: a panic anywhere (UI pass, frame workers, background jobs) is logged with its thread
//! and location, written to a crash log with a backtrace, and, unless [`catch`] returns it, kept for
//! the app's error window.
//!
//! Code returns errors and never panics; this is the net for one that escapes anyway. Without it
//! a panic on the UI thread closes a desktop launch silently, and one in a worker leaves a view
//! blank with no trace. [`catch`] turns a panic inside an import, an export or a command into an
//! error the app shows, so the open documents stay in place.
//!
//! The crash log is `<dir>/crash-<days since 1970>.log`, appended to, one entry per panic:
//! `=== <App> <version> (unix <secs>)`, the summary on one line, the backtrace. On the web there is
//! no file; the previous hook still prints to the browser console. Text a panic message quotes
//! between backticks and the paths in it are left out everywhere the message goes: they can be the
//! user's writing and names. The app can install `craft-native-crash` itself with the same directory
//! to add native crash entries to this log.
//!
//! A panic whose entry would take the file past 512 KiB first renames it to
//! `crash-<days since 1970>.1.log`, in place of the one before it, so a day keeps its latest entries
//! in at most two files. Several instances that write at once, and native crashes, can take a file a
//! few entries over that. An entry whose file others replaced during the write is written again.
//! Cleanup runs in [`install`] and with the first entry in a day's file.
//! It removes files more than a week away and cuts longer files down to their latest entries.
//! The files of the nearest other day with an entry stay at any age.
//! [`log_paths`] lists the files.
//!
//! ```ignore
//! crash::install("PhotoCraft", env!("CARGO_PKG_VERSION"), Some(log_dir));
//! let opened = crash::catch(|| import(path))
//!     .unwrap_or_else(|_| Err(t("Open failed with an internal error (logged); your open documents are unchanged")));
//! if let Some(summary) = crash::take_last() { error_window.show(summary); }
//! ```

#[cfg(not(target_arch = "wasm32"))]
mod files;
mod redact;

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread::ThreadId;

/// The app name, version and crash log directory the hook reads.
#[cfg_attr(target_arch = "wasm32", allow(dead_code, reason = "the file side is native only"))]
struct State {
    app: &'static str,
    version: &'static str,
    dir: Option<PathBuf>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static KEPT: Mutex<Panics> = Mutex::new(Panics { kept: Vec::new(), gone: Vec::new(), running: Vec::new() });
/// The number of panics [`Panics::kept`] has before older ones give way to a newer one of the same [`catch`], or of none:
/// code can recover from any number of panics itself.
const MAX_KEPT: usize = 16;
/// The number of panics [`Panics::gone`] has before the oldest gives way: more than a pool has workers.
const MAX_GONE: usize = 1024;
/// The number of the next panic or [`catch`], in the order they start.
static NEXT_NUMBER: AtomicU64 = AtomicU64::new(0);
/// The panics the hook reported in the last [`REPEAT_SECS`], each once, the latest report last.
static REPORTED: Mutex<Vec<Report>> = Mutex::new(Vec::new());
/// The number of panics [`REPORTED`] has before the oldest report gives way.
const MAX_REPORTED: usize = 32;
/// The number of the next report.
static NEXT_REPORT: AtomicU64 = AtomicU64::new(0);
/// The seconds after a report in which the hook does not report the same panic again.
const REPEAT_SECS: f64 = 60.0;
/// The seconds after a failed write of a report in which no repeat tries the crash log again.
#[cfg(not(target_arch = "wasm32"))]
const RETRY_SECS: f64 = 1.0;

thread_local! {
    /// The number of the innermost [`catch`] this thread runs.
    static RUNNING: Cell<Option<u64>> = const { Cell::new(None) };
}

/// The panics of the process and the [`catch`] calls that can return one of them.
struct Panics {
    /// The panics no [`catch`] returned and [`take_last`] has not shown, oldest first.
    kept: Vec<Kept>,
    /// The panics [`take_last`] no longer has, without their summaries, while a [`catch`] from before them runs: when it
    /// returns one, it still takes back those of the other workers. One for each address of a text.
    gone: Vec<Kept>,
    /// The numbers of the [`catch`] calls that run, on any thread.
    running: Vec<u64>,
}

/// A panic for [`take_last`].
struct Kept {
    number: u64,
    /// The thread it started on.
    thread: ThreadId,
    /// The number of the [`catch`] running there: until it returns, it may be about to return this panic.
    catch: Option<u64>,
    /// The text of its payload.
    text: Text,
    /// The redacted message, as in [`Panicked`].
    message: String,
    summary: String,
    /// [`take_last`] returned a newer one while this one waited for its `catch`.
    superseded: bool,
}

/// Where the text of a panic's payload is, which tells the panic from others with the same message: std moves the text
/// from the hook to the payload a `catch_unwind` returns, and `resume_unwind` passes that payload on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Text {
    /// The address of a `String`'s buffer. No later panic has it while the payload lives; an earlier one can have had it.
    Owned(usize),
    /// The address of a literal, the same in each of its panics.
    Literal(usize),
    /// The payload has no text.
    None,
}

impl Text {
    fn of(payload: &(dyn std::any::Any + Send)) -> Text {
        if let Some(text) = payload.downcast_ref::<String>() {
            Text::Owned(text.as_ptr().addr())
        } else if let Some(text) = payload.downcast_ref::<&str>() {
            Text::Literal(text.as_ptr().addr())
        } else {
            Text::None
        }
    }
}

/// A panic the hook reported and when.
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

impl Panics {
    /// Drops the oldest panics over [`MAX_KEPT`] that a newer one follows. The newest of each running [`catch`] and of
    /// none stay, so there are never more than those.
    fn trim(&mut self) {
        while self.kept.len() > MAX_KEPT {
            let kept = &self.kept;
            let followed = kept.iter().enumerate().position(|(i, old)| kept.iter().skip(i + 1).any(|newer| newer.catch == old.catch));
            let Some(followed) = followed else { return };
            let panic = self.kept.remove(followed);
            self.let_go(panic);
        }
    }

    /// Remembers where a `panic` that left [`Panics::kept`] started, for a [`catch`] from before it that returns it later.
    /// The panics of one literal have one address, so a newer one still kept stands for it.
    fn let_go(&mut self, panic: Kept) {
        if matches!(panic.text, Text::Owned(_)) && self.running.iter().any(|catch| *catch < panic.number) {
            // An older one with the address had it before: its payload is dropped.
            self.gone.retain(|older| older.text != panic.text || older.number > panic.number);
            self.gone.push(Kept { summary: String::new(), ..panic });
            if self.gone.len() > MAX_GONE {
                self.gone.remove(0);
            }
        }
    }

    /// Lets the panics go that are older than one [`take_last`] returned and wait for no [`catch`].
    fn let_go_superseded(&mut self) {
        let superseded: Vec<_> = self.kept.extract_if(.., |panic| panic.superseded && panic.catch.is_none()).collect();
        for panic in superseded {
            self.let_go(panic);
        }
    }

    /// Removes the panic with this text and `message` that the [`catch`] of `number` returns. When it was resumed from
    /// another thread that panicked since the `catch` started, the ones of the same message on other threads since then go
    /// too, also when [`take_last`] no longer has the returned one itself.
    fn take_back(&mut self, number: u64, text: Text, message: &str) {
        let is_it = |panic: &&Kept| panic.text == text && panic.message == message;
        let newest = |catch: Option<u64>| self.kept.iter().rfind(|panic| is_it(panic) && panic.catch == catch);
        let returned = match text {
            // An older one with the address had it before.
            Text::Owned(_) => self.kept.iter().chain(&self.gone).filter(is_it).max_by_key(|panic| panic.number),
            // Any of them can be the one: rather one that started in this `catch`, then one that waits for no other.
            Text::Literal(_) | Text::None => newest(Some(number)).or_else(|| newest(None)).or_else(|| self.kept.iter().rfind(is_it)),
        };
        let Some(returned) = returned else { return };
        let here = std::thread::current().id();
        let meanwhile = |panic: &Kept| panic.catch.is_none() && panic.number > number && panic.thread != here && panic.message == message;
        let (returned, resumed) = (returned.number, meanwhile(returned));
        self.kept.retain(|panic| panic.number != returned && !(resumed && meanwhile(panic)));
    }
}

/// Keeps the panic that starts on this thread for [`take_last`].
fn keep(text: Text, message: String, summary: String) {
    // Where a panic ends the process instead of unwinding, no `catch` returns it.
    let catch = if cfg!(panic = "unwind") { RUNNING.try_with(Cell::get).ok().flatten() } else { None };
    let number = NEXT_NUMBER.fetch_add(1, Ordering::Relaxed);
    let mut panics = lock(&KEPT);
    panics.kept.push(Kept { number, thread: std::thread::current().id(), catch, text, message, summary, superseded: false });
    panics.trim();
}

/// The number of the report the hook makes of the panic `summary` at the Unix time `unix` and the monotonic time `now`,
/// in seconds: none while it repeats one of the last [`MAX_REPORTED`] panics reported, except once in [`REPEAT_SECS`] and
/// on another day, whose crash log has no report of it.
fn report_now(summary: &str, unix: u64, now: f64) -> Option<u64> {
    let day = unix / 86_400;
    let mut reported = lock(&REPORTED);
    reported.retain(|last| now - last.at < REPEAT_SECS);
    if let Some(last) = reported.iter().position(|last| last.summary == summary) {
        if reported.get(last).is_some_and(|last| last.day == day) {
            return None;
        }
        reported.remove(last);
    }
    if reported.len() >= MAX_REPORTED {
        reported.remove(0);
    }
    let number = NEXT_REPORT.fetch_add(1, Ordering::Relaxed);
    reported.push(Report { number, summary: summary.to_owned(), day, at: now, retry_at: None });
    Some(number)
}

/// The number of the report the crash log could not take, when a repeat of the panic `summary` at the monotonic time
/// `now` in seconds writes it; one repeat gets the answer.
#[cfg(not(target_arch = "wasm32"))]
fn take_retry(summary: &str, now: f64) -> Option<u64> {
    let mut reported = lock(&REPORTED);
    let last = reported.iter_mut().find(|last| last.summary == summary)?;
    last.retry_at.take_if(|at| *at <= now).map(|_| last.number)
}

/// Lets a repeat write the report `number` again, [`RETRY_SECS`] after the write that failed at the monotonic time `now`
/// in seconds. A report the hook made of the same panic since then has its own write.
#[cfg(not(target_arch = "wasm32"))]
fn retry_later(number: u64, now: f64) {
    if let Some(last) = lock(&REPORTED).iter_mut().find(|last| last.number == number) {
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
    let Some((app, version, dir)) = lock(&STATE).as_ref().and_then(|s| Some((s.app, s.version, s.dir.clone()?))) else { return Ok(()) };
    let backtrace = std::backtrace::Backtrace::force_capture().to_string();
    let now = unix_secs();
    let entry = files::entry(&format!("=== {app} {version} (unix {now})"), summary, &backtrace);
    files::append(&dir, now / 86_400, &entry, files::MAX_FILE_BYTES)
}

/// A panic caught by [`catch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panicked {
    /// The panic message with its backticked spans replaced by `…` and its paths by `<path>`
    /// (`"panic"` when it carried no text).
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
        Panicked { message: redact::message(&payload_message(payload)) }
    }
}

/// Install the panic hook, once per process; later calls only change `app`, `version` and the
/// crash log directory (`None`: standard error and the log only, as on the web and in tests).
///
/// The hook stores `<message> (at <file>:<line>, thread <name>)` for [`take_last`], with the
/// message's backticked spans replaced by `…` (std quotes the text it was handling there, which
/// can be the user's) and its paths by `<path>`, and appends it with a forced backtrace
/// to the crash log. A relative path in the message stays. [`take_last`] has a panic on a thread that runs a [`catch`] once that has returned
/// something else. The hook reports the summary once as `<app> internal error: …`: through
/// `log::error!` when a logger takes errors (the app's logger also prints it to standard error),
/// otherwise straight to standard error. On the web it logs and then calls the previous hook, so
/// the panic still reaches the browser console.
///
/// A panic that repeats a reported one within a minute is not reported again, only stored: work an app catches and
/// runs again in each frame can panic in each frame, and one report and backtrace say all of it. That holds for each of the
/// last 32 panics reported, so the panics of several jobs that take turns have one report each. When the crash log could
/// not take a report, a repeat tries the log again once a second until it does. [`install`] called again reports the
/// next panic whatever it is, so the new directory's log has it. Each call with a directory removes the old crash logs
/// there.
pub fn install(app: &'static str, version: &'static str, dir: Option<PathBuf>) {
    // filmcraft: crates/ui-egui/src/crash.rs:15 with pc: apps/photocraft/src/crash_guard.rs:11 (log::error!)
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(dir) = &dir {
        files::tidy(dir, unix_secs() / 86_400, files::MAX_FILE_BYTES);
    }
    *lock(&STATE) = Some(State { app, version, dir });
    lock(&REPORTED).clear();
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        #[cfg(target_arch = "wasm32")]
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let message = Panicked::of(info.payload()).message;
            let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
            let thread = std::thread::current().name().unwrap_or("unnamed").to_owned();
            let summary = format!("{message} (at {at}, thread {thread})");
            keep(Text::of(info.payload()), message, summary.clone());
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
                    log::error!("{app} internal error: {}", super::one_line(&summary));
                } else {
                    use std::io::Write as _;
                    // `eprintln!` panics on a closed standard error, and a panic inside the hook aborts.
                    let _ = writeln!(std::io::stderr(), "{app} internal error: {}", super::one_line(&summary));
                }
                write_report(&summary, number);
            }
            #[cfg(target_arch = "wasm32")]
            {
                log::error!("{app} internal error: {}", super::one_line(&summary));
                prev(info);
            }
        }));
    });
}

/// Write a fatal error outside a panic to the crash log. The message takes one line, with paths replaced by `<path>`.
/// This does nothing on the web or without a directory from [`install`]. A failed write is ignored.
/// The app still has to show the error.
pub fn record(message: &str) {
    // filmcraft: crates/ui-egui/src/crash.rs:45
    #[cfg(not(target_arch = "wasm32"))]
    let _ = write_log(&redact::paths(message));
    #[cfg(target_arch = "wasm32")]
    let _ = message;
}

/// Take the last panic summary that [`catch`] did not turn into an error; the app's error window
/// shows it once, and no older one after it.
///
/// A panic on a thread that runs a [`catch`] is left out until that returns; on the thread itself, only
/// until the code in `catch` has recovered from it.
pub fn take_last() -> Option<String> {
    // filmcraft: crates/ui-egui/src/crash.rs:50
    let recovered = (!std::thread::panicking()).then(|| std::thread::current().id());
    let mut panics = lock(&KEPT);
    let newest = panics.kept.iter().rposition(|panic| !panic.superseded && (panic.catch.is_none() || Some(panic.thread) == recovered))?;
    let mut last = panics.kept.remove(newest);
    let summary = std::mem::take(&mut last.summary);
    // An older one whose `catch` still runs stays until that returns: it may be the one returned.
    for older in panics.kept.iter_mut().take(newest) {
        older.superseded = true;
    }
    panics.let_go_superseded();
    panics.let_go(last);
    Some(summary)
}

/// Today's crash log file, when [`install`] was given a directory.
pub fn log_path() -> Option<PathBuf> {
    // filmcraft: crates/ui-egui/src/crash.rs:55
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = lock(&STATE).as_ref()?.dir.clone()?;
        Some(dir.join(files::name(unix_secs() / 86_400)))
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// The crash log files there are in the directory given to [`install`], the one with the latest entries first. Earlier
/// runs wrote to them too. Empty without a directory and on the web.
pub fn log_paths() -> Vec<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = lock(&STATE).as_ref().and_then(|state| state.dir.clone());
        dir.map(|dir| files::all(&dir)).unwrap_or_default()
    }
    #[cfg(target_arch = "wasm32")]
    Vec::new()
}

/// Run `f`; a panic inside it is logged by the hook and comes back as [`Panicked`], its message
/// redacted as the hook redacts it. The caller reports that error, so the panic is not kept for
/// [`take_last`] as well. Every other panic is: one kept before, one on another thread meanwhile, and
/// one `f` recovered from itself, which other threads get from `take_last` when `catch` returns. So a
/// thread that runs jobs wraps each job in `catch`, not its loop.
///
/// That holds for a panic on another thread too, unless `f` resumes it on this one
/// (`std::panic::resume_unwind`): then `catch` returns it and takes it back, with the panics of the
/// same message that other threads had meanwhile, as the workers of a pool do. `std::thread::scope`
/// panics with a message of its own instead, so the thread's panic stays: it names the cause.
///
/// The panics of one literal message (`panic!("no page")`, `None.unwrap()`) cannot be told apart. When `f` recovers from
/// one and resumes another of them, `catch` takes back the one that started on its own thread. Pass `resume_unwind` the
/// payload the panic came with: `catch` does not know the panic by a copy of its text, so the panic stays.
pub fn catch<T>(f: impl FnOnce() -> T) -> Result<T, Panicked> {
    // pc: apps/photocraft/src/crash_guard.rs:20
    let number = NEXT_NUMBER.fetch_add(1, Ordering::Relaxed);
    // Where a panic does not unwind, nothing would end this one.
    if cfg!(panic = "unwind") {
        lock(&KEPT).running.push(number);
    }
    let outer = RUNNING.replace(Some(number));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    RUNNING.set(outer);
    let result = result.map_err(|payload| (Panicked::of(&*payload), payload));
    settle(number, result.as_ref().err().map(|(panicked, payload)| (Text::of(&**payload), panicked.message.as_str())));
    // The payload goes last, with no lock held: its drop is the panicking code's.
    result.map_err(|(panicked, _payload)| panicked)
}

/// Ends the [`catch`] of `number`: the panic it `returned`, by the text of its payload and its redacted message, is taken
/// back, and the others that started in it wait no longer.
fn settle(number: u64, returned: Option<(Text, &str)>) {
    let mut panics = lock(&KEPT);
    if let Some((text, message)) = returned {
        panics.take_back(number, text, message);
    }
    let Panics { kept, gone, running } = &mut *panics;
    running.retain(|catch| *catch != number);
    for panic in kept.iter_mut().chain(&mut *gone).filter(|panic| panic.catch == Some(number)) {
        panic.catch = None;
    }
    gone.retain(|panic| running.iter().any(|catch| *catch < panic.number));
    panics.let_go_superseded();
    panics.trim();
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "crash_tests.rs"]
mod crash_tests;
