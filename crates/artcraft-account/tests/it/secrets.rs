//! No secret in the log, in `Debug` output, in an error or in a panic.
use crate::fake::{APPROVAL, DEVICE, Fake, SESSION, created, cut_off, link, status};
use crate::library::{PATH, file, one_picture, png};
use crate::stores::{RefusingStore, TestStore};
use craft_artcraft_account::{CancelToken, ErrorKind, LibraryView, Session, SignInStore};
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::cell::{Cell, RefCell};
use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, Once};

thread_local! {
    /// What the log records for the test on this thread. A sign-in sends its requests on it too.
    static LEVEL: Cell<LevelFilter> = const { Cell::new(LevelFilter::Off) };
    /// A target that is recorded at every level.
    static TRACED: Cell<Option<&'static str>> = const { Cell::new(None) };
    static LINES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// What the library's own threads log, from every test that runs meanwhile.
static LIBRARY_LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn on_a_library_thread() -> bool {
    std::thread::current().name() == Some("artcraft-library")
}

struct Recorder;

impl Log for Recorder {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        let level = if on_a_library_thread() { LevelFilter::Debug } else { LEVEL.get() };
        metadata.level() <= level || TRACED.get() == Some(metadata.target())
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            let line = format!("{} {}", record.target(), record.args());
            if on_a_library_thread() {
                LIBRARY_LINES.lock().unwrap().push(line);
            } else {
                LINES.with_borrow_mut(|lines| lines.push(line));
            }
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
fn the_library_shows_no_session_and_no_picture_address() {
    let (host, shelf, picture) = one_picture(|request| if request.path.contains("width=") { status(500) } else { file(&png(4, 4)) });
    let page = shelf.first(&LibraryView::AllPictures);
    let whole = shelf.library.download(&picture, &CancelToken::new());
    logged(LevelFilter::Debug, || {
        shelf.library.download(&picture, &CancelToken::new()).unwrap();
        shelf.library.thumbnail(&picture, &CancelToken::new()).unwrap_err();
    });
    let lines = LIBRARY_LINES.lock().unwrap().clone();
    assert!(lines.iter().any(|line| line.contains("GET") && line.contains(&host.url)), "recorded");
    for line in &lines {
        assert_clean("the log", line);
    }

    let small = shelf.library.thumbnail(&picture, &CancelToken::new());
    let refused = small.as_ref().unwrap_err();
    assert_clean("a failed download", &format!("{refused} {refused:?}"));
    assert_clean("a panic with a failed download", &panic_text(small));
    assert_clean("a library", &format!("{:?}", shelf.library));
    assert_clean("a page", &format!("{page:?}"));
    assert_clean("a panic with a page", &panic_text(Err::<(), _>(page)));
    assert_clean("a file", &format!("{whole:?}"));
    assert!(host.recorded().iter().all(|request| request.path.contains(PATH)), "the address was used");
}

#[cfg(feature = "generate")]
#[test]
fn a_made_picture_shows_no_session_no_address_and_no_description() {
    use crate::generate::Studio;
    let studio = Studio::new();
    let mut job = None;
    let mut lines = logged(LevelFilter::Debug, || job = Some(studio.started()));
    assert!(lines.iter().any(|line| line.contains("POST http")), "the paid request was recorded");
    let job = job.unwrap();
    let done = studio.generator.advance(&job.id, &CancelToken::new()).unwrap();
    lines.append(&mut LIBRARY_LINES.lock().unwrap().clone());
    lines.push(format!("{done:?} {:?} {:?} {:?}", studio.generator, studio.records, done.job.web_address()));
    lines.push(panic_text(Err::<(), _>(done)));
    for line in &lines {
        assert_clean("a made picture", line);
        assert!(!line.contains("red fox"), "{line}");
    }

    let studio = Studio::new();
    let id = studio.started().id;
    studio.answer(|request| (!request.path.starts_with("/v1/session")).then(|| status(500)));
    let refused = studio.generator.advance(&id, &CancelToken::new());
    assert_clean("a refused question", &format!("{:?}", refused.as_ref().unwrap_err()));
    assert_clean("a panic with a refused question", &panic_text(refused));
}

#[cfg(feature = "generate")]
#[test]
fn no_picture_is_made_while_the_log_records_addresses() {
    use crate::generate::Studio;
    use craft_artcraft_account::generate::NotSent;
    let studio = Studio::new();
    let (approval, settings) = (studio.approval(), studio.started().settings);
    let id = studio.records.jobs().unwrap().jobs.remove(0).id;
    let before = studio.server.count();
    let cancel = CancelToken::new();
    logged(LevelFilter::Off, || {
        TRACED.set(Some("ureq::util"));
        let generator = &studio.generator;
        let refused = generator.submit(approval, &cancel).unwrap_err();
        assert!(matches!(&refused, NotSent::Unreachable(error) if error.kind == ErrorKind::Internal), "{refused:?}");
        let errors = [
            generator.models(&cancel).unwrap_err(),
            generator.quote(&settings, &cancel).unwrap_err(),
            generator.advance(&id, &cancel).unwrap_err(),
            generator.candidates(&id, &cancel).unwrap_err(),
            generator.make_private(&id, &cancel).unwrap_err(),
            generator.download_again(&id, None, &cancel).unwrap_err(),
        ];
        TRACED.set(None);
        assert!(errors.iter().all(|error| error.kind == ErrorKind::Internal), "{errors:?}");
    });
    assert_eq!(studio.server.count(), before);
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
