//! No secret in the log, in `Debug` output, in an error or in a panic.
use crate::fake::{APPROVAL, DEVICE, Fake, SESSION, created, cut_off, link, status};
use crate::stores::{RefusingStore, TestStore};
use craft_artcraft_account::{CancelToken, ErrorKind, Session, SignInStore};
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::cell::{Cell, RefCell};
use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;

thread_local! {
    /// What the log records for the test on this thread. Requests are sent on its thread too.
    static LEVEL: Cell<LevelFilter> = const { Cell::new(LevelFilter::Off) };
    static LINES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct Recorder;

impl Log for Recorder {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= LEVEL.get()
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            let line = format!("{} {}", record.target(), record.args());
            LINES.with_borrow_mut(|lines| lines.push(line));
        }
    }

    fn flush(&self) {}
}

/// Runs `work` with a log that records everything up to `level`, and returns what it recorded.
fn logged(level: LevelFilter, work: impl FnOnce()) -> Vec<String> {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        log::set_logger(&Recorder).unwrap();
        log::set_max_level(LevelFilter::Trace);
    });
    LEVEL.set(level);
    work();
    LEVEL.set(LevelFilter::Off);
    LINES.take()
}

fn assert_clean(what: &str, text: &str) {
    for secret in [SESSION, DEVICE, APPROVAL, "needle"] {
        assert!(!text.contains(secret), "{what} shows a secret");
    }
}

/// What a panic says when a value is unwrapped.
fn panic_text<T: Debug, E: Debug>(value: Result<T, E>) -> String {
    let panic = catch_unwind(AssertUnwindSafe(|| drop(value.unwrap()))).unwrap_err();
    panic.downcast_ref::<String>().unwrap().clone()
}

/// Uses every route, with a success and a failure of each kind.
fn whole_journey() {
    let store = TestStore::default();
    let fake = Fake::new().poll(|| status(500)).poll(cut_off);
    fake.sign_in().unwrap().confirm(&store).unwrap();
    let session = Session::load(&store).unwrap().unwrap();
    fake.account.credits(&session).unwrap();
    fake.account.check_session(&session).unwrap();
    fake.account.sign_out(&store).unwrap();
    let wrong = Fake::new().create(|| created(&format!("{}&x", link(APPROVAL))));
    wrong.account.start_sign_in().unwrap_err();
}

#[test]
fn the_log_shows_no_secret() {
    let lines = logged(LevelFilter::Debug, whole_journey);
    assert!(lines.iter().any(|l| l.contains("POST http")), "recorded");
    for line in lines {
        assert_clean("the log", &line);
    }
}

#[test]
fn nothing_is_sent_while_the_log_records_raw_bytes() {
    let fake = Fake::new();
    let store = TestStore::default();
    fake.sign_in().unwrap().confirm(&store).unwrap();
    let session = Session::load(&store).unwrap().unwrap();
    let before = fake.server.count();
    let lines = logged(LevelFilter::Trace, || {
        let started = fake.account.start_sign_in().unwrap_err();
        assert_eq!(started.kind, ErrorKind::Internal);
        assert!(fake.account.credits(&session).is_err());
        assert!(fake.account.sign_out(&store).is_err());
    });
    assert_eq!(fake.server.count(), before);
    // The client writes these lines at trace level only.
    assert!(!lines.iter().any(|l| l.starts_with("ureq_proto::util")));
    assert!(log::STATIC_MAX_LEVEL >= Level::Trace);
}

#[test]
fn raw_logging_turned_on_during_a_sign_in_stops_the_questions() {
    let fake = Fake::new();
    let raw = logged(LevelFilter::Debug, || {
        let mut raise = |_| LEVEL.set(LevelFilter::Trace);
        let interrupted = Fake::new().poll(|| status(500));
        let ended = interrupted.sign_in_with(&CancelToken::new(), &mut raise).unwrap_err();
        assert_eq!(interrupted.polled(), 1, "the next question is refused");
        assert!(ended.maybe_open);
        // The client still writes them under the target this crate looks at.
        let _ = ureq::get(&fake.server.url).call();
    });
    assert!(raw.iter().any(|l| l.starts_with("ureq_proto::util")));
}

#[test]
fn debug_output_and_panics_show_no_secret() {
    let store = TestStore::default();
    let fake = Fake::new();
    let request = fake.account.start_sign_in().unwrap();
    assert_clean("a request", &format!("{request:?} {:?}", request.link()));
    assert_clean("an account", &format!("{:?}", fake.account));
    let found = request.wait(&CancelToken::new(), &mut |_| {}).unwrap();
    assert_clean("a found account", &format!("{found:?}"));
    let found = panic_text(Err::<(), _>(found));
    assert_clean("a panic with a found account", &found);

    let fake = Fake::new().without_sign_out();
    let failed = fake.sign_in().unwrap().confirm(&RefusingStore);
    assert_clean("a panic with a failed save", &panic_text(failed));

    let fake = Fake::new();
    fake.sign_in().unwrap().confirm(&store).unwrap();
    assert_clean("a saved sign-in", &format!("{:?}", store.get()));
    let session = Session::load(&store).unwrap().unwrap();
    assert_clean("a session", &format!("{session:?}"));
    assert_clean("a panic with a session", &panic_text(Err::<(), _>(session)));
}
