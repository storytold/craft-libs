//! A host whose log records the HTTP client's raw bytes or whole addresses (`craft_http_log`)
//! would record tokens or session addresses: nothing is sent then. What that check can't see, a level raised during a call and a logger
//! that writes records it reported as disabled, the host's logger drops itself
//! (`craft_platform::logs`).
//!
//! Its own test binary, apart from `tests/backend.rs`, on purpose: it installs the process's
//! logger, which can be set once, so it can't share a process with other tests. The tests here
//! share that logger and `log`'s max level, so they take turns.

// The crate is empty on wasm, like `tests/backend.rs`.
#![cfg(not(target_arch = "wasm32"))]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError, mpsc};
use std::thread;

use craft_cloud_google_drive::Error;
use craft_cloud_google_drive::http::{Method, Request, Transport, Ureq, wire_traced};
use craft_http_log::{ADDRESS_TARGET, RAW_TARGET};
use craft_platform::logs::{AppLogger, Filter, LogNames};

/// What the process's logger does in the test whose turn it is.
enum Host {
    /// Says it records the targets starting with this prefix, and writes nothing; empty records
    /// nothing.
    Says(&'static str),
    /// The apps' logger.
    App(Arc<AppLogger>),
    /// Answers no in `enabled()`, yet hands every record to the apps' logger in `log()`.
    Liar(Arc<AppLogger>),
}

static HOST: Mutex<Host> = Mutex::new(Host::Says(""));
static TURN: Mutex<()> = Mutex::new(());
/// `TRACE` records of the raw bytes handed to the logger: the wire was traced.
static WIRE_SEEN: AtomicUsize = AtomicUsize::new(0);

fn host() -> MutexGuard<'static, Host> {
    HOST.lock().unwrap_or_else(PoisonError::into_inner)
}

fn is_wire(target: &str) -> bool {
    target.strip_prefix(RAW_TARGET).is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}

struct Dispatch;

impl log::Log for Dispatch {
    fn enabled(&self, m: &log::Metadata) -> bool {
        match &*host() {
            Host::Says(prefix) => !prefix.is_empty() && m.target().starts_with(prefix),
            Host::App(app) => app.enabled(m),
            Host::Liar(_) => false,
        }
    }
    fn log(&self, r: &log::Record) {
        if r.level() == log::Level::Trace && is_wire(r.target()) {
            WIRE_SEEN.fetch_add(1, Ordering::SeqCst);
        }
        let app = match &*host() {
            Host::App(app) | Host::Liar(app) => Arc::clone(app),
            Host::Says(_) => return,
        };
        app.log(r);
    }
    fn flush(&self) {}
}

/// This test's turn with the process's logger, installed by the first test to run.
fn turn(with: Host) -> MutexGuard<'static, ()> {
    static INSTALL: Once = Once::new();
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    INSTALL.call_once(|| {
        assert!(!wire_traced(), "no logger yet");
        log::set_logger(&Dispatch).unwrap();
    });
    *host() = with;
    WIRE_SEEN.store(0, Ordering::SeqCst);
    turn
}

fn refused() {
    // A port nothing listens on: an answer other than the refusal would mean it tried.
    let req = Request::new(Method::Get, "http://127.0.0.1:9/").bearer("secret-token");
    match Ureq::new("test").send(req) {
        Err(Error::Invalid(why)) => assert!(why.contains("TRACE"), "{why}"),
        other => panic!("sent anyway: {other:?}"),
    }
}

#[test]
fn nothing_is_sent_while_the_wire_is_traced() {
    let _turn = turn(Host::Says(""));
    log::set_max_level(log::LevelFilter::Trace);
    assert!(!wire_traced(), "the logger records nothing");

    for target in [RAW_TARGET, ADDRESS_TARGET, "ureq_proto", "ureq"] {
        *host() = Host::Says(target);
        assert!(wire_traced(), "{target}");
        refused();
    }

    *host() = Host::Says("ureq");
    log::set_max_level(log::LevelFilter::Debug);
    assert!(!wire_traced(), "DEBUG is redacted by ureq; nothing is refused");
}

/// The apps' logger at `TRACE` for every target, writing to a log file in `dir`.
fn app_logger(dir: &Path) -> Arc<AppLogger> {
    let app = AppLogger::new(LogNames::new("wiretrace"), Filter::parse("trace"), false);
    app.attach_dir(dir).unwrap();
    Arc::new(app)
}

/// A token endpoint's answer.
const ANSWER: &str = r#"{"access_token":"answered-token"}"#;

/// One call through [`Ureq`] to a server on 127.0.0.1 that holds its answer back until `during`
/// has run, once the request has reached it.
fn transfer(during: impl FnOnce()) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/token?session=secret-session", listener.local_addr().unwrap());
    let (heard, heard_rx) = mpsc::channel();
    let (go, go_rx) = mpsc::channel::<()>();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
            line.clear();
        }
        heard.send(()).unwrap();
        go_rx.recv().unwrap();
        let mut stream = reader.into_inner();
        let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", ANSWER.len());
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(ANSWER.as_bytes()).unwrap();
    });
    let call = thread::spawn(move || Ureq::new("test").send(Request::new(Method::Get, url).bearer("secret-token")));

    heard_rx.recv().unwrap();
    during();
    go.send(()).unwrap();

    let resp = call.join().unwrap().expect("the call goes ahead");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, ANSWER.as_bytes());
    server.join().unwrap();
    assert!(WIRE_SEEN.load(Ordering::SeqCst) > 0, "ureq traced the wire to the logger");
}

/// The log file holds no raw bytes, neither token and no session address, yet still
/// the `TRACE` records of other targets.
fn assert_no_wire_logged(dir: &Path) {
    log::trace!(target: "elsewhere", "still recorded");
    let log = std::fs::read_to_string(dir.join("wiretrace.log")).unwrap();
    for line in log.lines() {
        // `<timestamp> <LEVEL> [<thread>] <target>: <message>`
        let mut words = line.split_whitespace();
        let level = words.nth(1).unwrap_or_default();
        let target = words.nth(1).unwrap_or_default().trim_end_matches(':');
        assert!(!(level == "TRACE" && is_wire(target)), "wire logged: {line}");
    }
    assert!(!log.contains("secret-token") && !log.contains("answered-token") && !log.contains("secret-session"), "{log}");
    assert!(log.contains("elsewhere: still recorded"), "{log}");
}

#[test]
fn a_level_raised_to_trace_during_a_transfer_logs_no_wire() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_logger(dir.path());
    let _turn = turn(Host::App(app));
    // Not traced when the call starts, so it goes ahead.
    log::set_max_level(log::LevelFilter::Debug);
    assert!(!wire_traced());

    transfer(|| log::set_max_level(log::LevelFilter::Trace));

    assert_no_wire_logged(dir.path());
}

#[test]
fn a_logger_that_writes_records_it_reported_as_disabled_logs_no_wire() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_logger(dir.path());
    let _turn = turn(Host::Liar(app));
    log::set_max_level(log::LevelFilter::Trace);
    assert!(!wire_traced(), "it says it records nothing, so the call goes ahead");

    transfer(|| {});

    assert_no_wire_logged(dir.path());
}
