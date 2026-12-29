//! A host that logs `ureq_proto` or `ureq` at `TRACE` would record tokens or session addresses:
//! nothing is sent then.
//!
//! Its own test binary, apart from `tests/backend.rs`, on purpose: it installs the process's
//! logger, which can be set once, so it can't share a process with other tests.

// The crate is empty on wasm, like `tests/backend.rs`.
#![cfg(not(target_arch = "wasm32"))]

use std::sync::Mutex;

use craft_cloud_google_drive::Error;
use craft_cloud_google_drive::http::{Method, Request, Transport, Ureq, wire_traced};

/// The target prefix the logger says it records; empty records nothing.
static RECORDS: Mutex<&str> = Mutex::new("");

struct WireOnly;

impl log::Log for WireOnly {
    fn enabled(&self, m: &log::Metadata) -> bool {
        let prefix = *RECORDS.lock().unwrap();
        !prefix.is_empty() && m.target().starts_with(prefix)
    }
    fn log(&self, _: &log::Record) {}
    fn flush(&self) {}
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
    assert!(!wire_traced(), "no logger yet");
    log::set_logger(&WireOnly).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    assert!(!wire_traced(), "the logger records nothing");

    for target in ["ureq_proto", "ureq"] {
        *RECORDS.lock().unwrap() = target;
        assert!(wire_traced(), "{target}");
        refused();
    }

    *RECORDS.lock().unwrap() = "ureq";
    log::set_max_level(log::LevelFilter::Debug);
    assert!(!wire_traced(), "DEBUG is redacted by ureq; nothing is refused");
}
