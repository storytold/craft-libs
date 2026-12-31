//! The checks against a stand-in host on this computer.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use craft_http_server::{MAX_HEADERS, read_head};
use serde_json::{Value, json};

use super::*;
use crate::list::{MAX_LIST_BYTES, ModelList};

const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
const FILE: &str = "huggingface.co/maker/model/resolve/0123456789abcdef0123456789abcdef01234567/weights.safetensors";
const STORE: &str = "cdn.hf.co/weights?signature=secret";
const PAGE: &str = "huggingface.co/maker/model";
const LICENSE: &str = "example.org/LICENSE";
const LICENSE_TEXT: &[u8] = b"Do what you like.\n";

/// One answer of the stand-in host.
#[derive(Clone, Default)]
struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
    /// Bytes at the end of the body that are announced and never sent.
    held_back: usize,
    /// Keeps the connection open after the last byte until the other side closes it.
    stalls: bool,
    /// Does not say how long the body is, and answers a request for a part with everything.
    hides_size: bool,
}

impl Reply {
    fn ok(body: &[u8]) -> Self {
        Self { status: 200, body: body.to_vec(), ..Self::default() }
    }

    fn status(status: u16) -> Self {
        Self { status, ..Self::default() }
    }

    fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
}

/// The host that every request of a test goes to. A path starts with the name of the real host.
struct StandIn {
    port: u16,
    stop: Arc<AtomicBool>,
    asked: Arc<Mutex<Vec<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl StandIn {
    /// `answer` gets the address without its scheme, and how often it was asked for before.
    fn start(answer: impl Fn(&str, usize) -> Reply + Send + 'static) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (stop, asked) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Vec::new())));
        let (stopped, log) = (Arc::clone(&stop), Arc::clone(&asked));
        let serve = move || {
            for stream in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                serve_one(stream.unwrap(), &log, &answer);
            }
        };
        let thread = std::thread::Builder::new().spawn(serve).unwrap();
        Self { port, stop, asked, thread: Some(thread) }
    }

    fn asked(&self, address: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|asked| *asked == address).count()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the thread, which waits for a connection.
        drop(TcpStream::connect(("127.0.0.1", self.port)));
        let ended = self.thread.take().unwrap().join();
        assert!(ended.is_ok() || std::thread::panicking(), "the stand-in host panicked");
    }
}

fn serve_one(mut stream: TcpStream, log: &Mutex<Vec<String>>, answer: &impl Fn(&str, usize) -> Reply) {
    let deadline = Instant::now() + Duration::from_secs(60);
    let Ok((head, _)) = read_head(&mut stream, &mut Vec::new(), 16 << 10, MAX_HEADERS, deadline) else { return };
    let address = head.path.trim_start_matches('/').to_owned();
    let before = {
        let mut log = log.lock().unwrap();
        let before = log.iter().filter(|asked| **asked == address).count();
        log.push(address.clone());
        before
    };
    let mut reply = answer(&address, before);
    let whole = reply.body.len() + reply.held_back;
    let range = head.header_str("range").unwrap().and_then(|range| range.strip_prefix("bytes=0-")?.parse::<usize>().ok());
    let mut announced = whole;
    if let Some(last) = range.filter(|last| reply.status == 200 && !reply.hides_size && last + 1 < whole) {
        reply = reply.with("Content-Range", format!("bytes 0-{last}/{whole}"));
        reply.status = 206;
        reply.body.truncate(last + 1);
        announced = last + 1;
    }
    let mut text = format!("HTTP/1.1 {} Status\r\nConnection: close\r\n", reply.status);
    if !reply.hides_size {
        text += &format!("Content-Length: {announced}\r\n");
    }
    for (name, value) in &reply.headers {
        text += &format!("{name}: {value}\r\n");
    }
    // The other side can have gone away, when it has read enough.
    let _ = stream.write_all(format!("{text}\r\n").as_bytes()).and_then(|()| stream.write_all(&reply.body));
    if reply.stalls {
        let _ = stream.read(&mut [0]);
    }
}

fn weights() -> Vec<u8> {
    let header = br#"{"a":{"dtype":"U8","shape":[4000],"data_offsets":[0,4000]}}"#;
    let mut file = (header.len() as u64).to_le_bytes().to_vec();
    file.extend_from_slice(header);
    file.extend((0..4000_u32).map(|n| (n % 251) as u8));
    file
}

fn sha256(bytes: &[u8]) -> String {
    hex(Sha256::new_with_prefix(bytes))
}

fn entry_json() -> Value {
    json!({
        "id": "model", "name": "Model", "jobs": ["segment"], "maker": { "name": "Maker" },
        "source": { "kind": "hugging-face", "repository": "maker/model", "revision": REVISION },
        "files": [{
            "path": "weights.safetensors", "address": format!("https://{FILE}"), "bytes": weights().len(),
            "sha256": sha256(&weights()), "format": "safetensors",
        }],
        "license": {
            "name": "Example", "commercial_use": "yes",
            "text": { "address": format!("https://{LICENSE}"), "sha256": sha256(LICENSE_TEXT) },
        },
        "account_needed": false, "engine": "onnx", "state": "candidate",
    })
}

fn list_text(entry: &Value) -> String {
    json!({ "version": 1, "models": [entry] }).to_string()
}

fn entry(json: &Value) -> Entry {
    let list = ModelList::read(list_text(json).as_bytes()).unwrap();
    assert_eq!(list.left_out, []);
    list.entries[0].clone()
}

/// The first answer of the model host for the file, with everything right.
fn sent_on() -> Reply {
    Reply::status(302)
        .with("Location", format!("https://{STORE}"))
        .with("X-Repo-Commit", REVISION)
        .with("X-Linked-Size", weights().len().to_string())
        .with("X-Linked-ETag", format!("\"{}\"", sha256(&weights())))
}

/// The answers of hosts for which the entry is right.
fn right(address: &str) -> Reply {
    match address {
        PAGE => Reply::ok(b"<html>").with("Content-Type", "text/html"),
        LICENSE => Reply::ok(LICENSE_TEXT),
        FILE => sent_on(),
        STORE => Reply::ok(&weights()),
        _ => Reply::status(404),
    }
}

/// Hosts that are right, except for one address.
fn except(wrong: &'static str, reply: Reply) -> StandIn {
    StandIn::start(move |address, _| if address == wrong { reply.clone() } else { right(address) })
}

fn limits() -> Limits {
    Limits { tries: 3, ..Limits::PATIENT }
}

/// A checker that writes its waits down and does not wait.
fn checker(host: &StandIn, limits: Limits) -> (Checker, Arc<Mutex<Vec<Duration>>>) {
    let waits = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&waits);
    let mut checker = Checker::build(limits, Some(host.port), Box::new(move |wait| log.lock().unwrap().push(wait)));
    // The file of these tests counts as a large one.
    checker.small = 1000;
    (checker, waits)
}

fn fault_of(lines: &[Line], item: &str) -> Option<Fault> {
    match &lines.iter().find(|line| line.item == item).unwrap().outcome {
        Outcome::Failed(fault) => Some(fault.clone()),
        _ => None,
    }
}

const WEIGHTS: &str = "weights.safetensors";

/// The fault that both checks find for the file.
fn both_find(host: &StandIn) -> Fault {
    let (checker, _) = checker(host, limits());
    let entry = entry(&entry_json());
    let links = fault_of(&checker.links(&entry), WEIGHTS);
    assert_eq!(fault_of(&checker.whole_files(&entry), WEIGHTS), links);
    links.unwrap()
}

#[test]
fn an_entry_that_is_right_passes_with_one_line_for_each_thing() {
    let host = StandIn::start(|address, _| right(address));
    let (checker, _) = checker(&host, limits());
    let entry = entry(&entry_json());
    let links = checker.links(&entry);
    let text: Vec<String> = links.iter().map(Line::to_string).collect();
    assert_eq!(text, ["ok           model  page", "ok           model  license text", "ok           model  weights.safetensors"]);
    let files = checker.whole_files(&entry);
    assert_eq!(files.iter().map(|line| (&*line.item, &line.outcome)).collect::<Vec<_>>(), [(WEIGHTS, &Outcome::Right)]);
}

#[test]
fn a_conversion_checks_the_page_and_license_text_of_the_original() {
    const ORIGINAL_PAGE: &str = "huggingface.co/maker/original";
    const ORIGINAL_LICENSE: &str = "example.org/original/LICENSE";
    const ORIGINAL_TEXT: &[u8] = b"Give credit to the maker.\n";
    let mut json = entry_json();
    let mut license = json["license"].clone();
    license["text"] = json!({ "address": format!("https://{ORIGINAL_LICENSE}"), "sha256": sha256(ORIGINAL_TEXT) });
    json["converted"] = json!({
        "by": "Converter",
        "original": { "source": { "kind": "hugging-face", "repository": "maker/original", "revision": REVISION }, "license": license },
    });
    let entry = entry(&json);
    let changed = b"The converted files need a separate agreement.\n";
    let host = StandIn::start(move |address, before| match address {
        ORIGINAL_PAGE => Reply::ok(b"<html>").with("Content-Type", "text/html"),
        ORIGINAL_LICENSE => Reply::ok(if before == 0 { ORIGINAL_TEXT } else { changed }),
        _ => right(address),
    });
    let (checker, _) = checker(&host, limits());
    let lines = checker.links(&entry);
    assert_eq!(
        lines.iter().map(|line| line.item.as_str()).collect::<Vec<_>>(),
        ["page", "license text", "page of the original", "license text of the original", WEIGHTS]
    );
    assert!(lines.iter().all(|line| line.outcome == Outcome::Right), "{lines:?}");

    let mut expected = lines;
    expected[3].outcome = Outcome::Failed(Fault::LicenseText { found: sha256(changed) });
    assert_eq!(checker.links(&entry), expected);
}

#[test]
fn a_dead_link_is_found() {
    for status in [404, 410] {
        assert_eq!(both_find(&except(FILE, Reply::status(status))), Fault::Gone { status });
    }
}

#[test]
fn a_redirect_to_another_host_is_not_followed() {
    for location in ["https://example.com/weights", "https://evil-hf.co/weights", "https://hf.co.example.com/weights"] {
        let host = except(FILE, Reply::status(302).with("Location", location));
        let url = craft_http_url::Url::parse(location).unwrap();
        assert_eq!(both_find(&host), Fault::OtherHost { host: url.host.clone() });
        assert_eq!(host.asked(&format!("{}{}", url.host, url.path)), 0, "{location}");
    }
    let circle = except(FILE, Reply::status(302).with("Location", format!("https://{FILE}")));
    assert_eq!(both_find(&circle), Fault::TooManyRedirects);
}

#[test]
fn a_redirect_needs_a_secure_location() {
    let downgrade = Reply::status(302).with("Location", format!("http://{STORE}"));
    for (reply, fault) in [(Reply::status(302), Fault::Status(302)), (downgrade, Fault::Address("redirect from https to http refused".into()))] {
        let host = except(FILE, reply);
        assert_eq!(both_find(&host), fault);
        let asked = host.asked.lock().unwrap();
        assert_eq!(asked.iter().map(String::as_str).collect::<Vec<_>>(), [PAGE, LICENSE, FILE, FILE]);
    }
}

#[test]
fn a_page_for_signing_in_is_not_taken_for_the_file() {
    let page = Reply::ok(b"<html>Sign in").with("Content-Type", "text/html; charset=utf-8");
    assert_eq!(both_find(&except(FILE, page.clone())), Fault::WebPage);
    assert_eq!(both_find(&except(STORE, page)), Fault::WebPage);
    for status in [401, 403] {
        assert_eq!(both_find(&except(FILE, Reply::status(status))), Fault::AccountNeeded { confirmed: false });
    }
}

#[test]
fn a_wrong_size_is_found() {
    let mut longer = weights();
    longer.push(0);
    let size = |found| Fault::Size { listed: weights().len() as u64, found: Some(found) };
    assert_eq!(both_find(&except(STORE, Reply::ok(&longer))), size(longer.len() as u64));
    assert_eq!(both_find(&except(STORE, Reply::ok(&longer[..2000]))), size(2000));
}

#[test]
fn a_wrong_size_is_found_without_a_length_header() {
    let mut longer = weights();
    let listed = longer.len() as u64;
    longer.push(0);
    let shorter = &longer[..longer.len() - 2];
    let entry = entry(&entry_json());
    for body in [longer.as_slice(), shorter] {
        let mut reply = Reply::ok(body).with("X-Repo-Commit", REVISION);
        reply.hides_size = true;
        let host = except(FILE, reply);
        let (checker, _) = checker(&host, limits());
        assert_eq!(fault_of(&checker.whole_files(&entry), WEIGHTS), Some(Fault::Size { listed, found: Some(body.len() as u64) }));
    }
}

/// The host reports the right facts and sends something else. Only the whole file shows that.
#[test]
fn wrong_bytes_of_the_right_size_are_found_in_the_whole_file() {
    let mut wrong = weights();
    *wrong.last_mut().unwrap() ^= 1;
    let found = sha256(&wrong);
    let host = except(STORE, Reply::ok(&wrong));
    let (checker, _) = checker(&host, limits());
    let entry = entry(&entry_json());
    assert_eq!(fault_of(&checker.links(&entry), WEIGHTS), None);
    assert_eq!(fault_of(&checker.whole_files(&entry), WEIGHTS), Some(Fault::Sha256 { found: Some(found) }));
}

#[test]
fn another_sha256_or_none_at_the_host_is_found() {
    let other = "ab".repeat(32);
    let reply =
        |tag: &str| Reply::status(302).with("Location", format!("https://{STORE}")).with("X-Repo-Commit", REVISION).with("X-Linked-ETag", tag);
    assert_eq!(both_find(&except(FILE, reply(&other))), Fault::Sha256 { found: Some(other) });

    let host = except(FILE, reply("\"0123\""));
    let (checker, _) = checker(&host, limits());
    assert_eq!(fault_of(&checker.links(&entry(&entry_json())), WEIGHTS), Some(Fault::Sha256 { found: None }));
}

#[test]
fn a_revision_that_moved_is_found() {
    let moved = "f".repeat(40);
    let mut reply = sent_on();
    reply.headers[1].1.clone_from(&moved);
    assert_eq!(both_find(&except(FILE, reply.clone())), Fault::Revision { found: Some(moved) });
    // A part of the address that is no revision.
    reply.headers[1].1 = "resolve".into();
    assert_eq!(both_find(&except(FILE, reply.clone())), Fault::Revision { found: Some("resolve".into()) });
    reply.headers.remove(1);
    assert_eq!(both_find(&except(FILE, reply)), Fault::Revision { found: None });
}

#[test]
fn a_file_of_another_format_is_found() {
    let mut json = entry_json();
    json["files"][0]["format"] = "onnx".into();
    let host = StandIn::start(|address, _| right(address));
    let (checker, _) = checker(&host, limits());
    let entry = entry(&json);
    for lines in [checker.links(&entry), checker.whole_files(&entry)] {
        assert!(matches!(fault_of(&lines, WEIGHTS), Some(Fault::Format(_))), "{lines:?}");
    }
}

#[test]
fn a_changed_or_missing_license_text_is_found() {
    let check = |reply| {
        let host = except(LICENSE, reply);
        let (checker, _) = checker(&host, limits());
        fault_of(&checker.links(&entry(&entry_json())), "license text")
    };
    let changed = b"Do not use this for money.\n";
    assert_eq!(check(Reply::ok(changed)), Some(Fault::LicenseText { found: sha256(changed) }));
    assert_eq!(check(Reply::status(404)), Some(Fault::Gone { status: 404 }));
    // The part that is read could be the text of before.
    let long = vec![b' '; usize::try_from(MAX_LICENSE_BYTES).unwrap() + 1];
    assert!(matches!(check(Reply::ok(&long)), Some(Fault::Format(_))));
}

#[test]
fn an_answer_that_is_cut_off_is_tried_again_and_named() {
    let cut = Reply { body: weights()[..3000].to_vec(), held_back: weights().len() - 3000, ..Reply::ok(b"") };
    let host = except(STORE, cut.clone());
    let (checker_of_cut, waits) = checker(&host, limits());
    let entry = entry(&entry_json());
    let fault = fault_of(&checker_of_cut.whole_files(&entry), WEIGHTS).unwrap();
    assert_eq!(fault, Fault::CutOff { got: 3000 });
    assert!(fault.is_host_trouble());
    assert_eq!(host.asked(STORE), 3);
    assert!(!waits.lock().unwrap().is_empty());

    let once = StandIn::start(move |address, before| if address == STORE && before == 0 { cut.clone() } else { right(address) });
    let (checker, _) = checker(&once, limits());
    assert_eq!(fault_of(&checker.whole_files(&entry), WEIGHTS), None);
}

#[test]
fn a_host_that_is_too_slow_does_not_hold_up_the_check() {
    let half = Reply { body: weights()[..2000].to_vec(), held_back: weights().len() - 2000, stalls: true, ..Reply::ok(b"") };
    let host = except(STORE, half);
    let short = Limits { body: Duration::from_millis(200), ..limits() };
    let (checker, _) = checker(&host, short);
    let fault = fault_of(&checker.whole_files(&entry(&entry_json())), WEIGHTS).unwrap();
    assert!(matches!(fault, Fault::NoAnswer(_)), "{fault:?}");
    assert_eq!(host.asked(STORE), 3);
}

/// An error of the host at one try is not a dead link.
#[test]
fn a_host_with_an_error_is_asked_again() {
    let once = StandIn::start(|address, before| if address == FILE && before == 0 { Reply::status(503) } else { right(address) });
    let (checker_of_once, _) = checker(&once, limits());
    let entry = entry(&entry_json());
    assert_eq!(fault_of(&checker_of_once.links(&entry), WEIGHTS), None);
    assert_eq!(once.asked(FILE), 2);

    let always = except(FILE, Reply::status(503));
    let (checker, _) = checker(&always, limits());
    let lines = checker.links(&entry);
    assert_eq!(fault_of(&lines, WEIGHTS), Some(Fault::HostError { status: 503, wait: None }));
    assert_eq!(always.asked(FILE), 3);
    assert!(lines.last().unwrap().to_string().starts_with("NO ANSWER"), "{lines:?}");

    let dead = except(FILE, Reply::status(404));
    let (checker, _) = self::checker(&dead, limits());
    let _ = checker.links(&entry);
    assert_eq!(dead.asked(FILE), 1, "a dead link is not tried again");
}

#[test]
fn the_wait_that_a_busy_host_asks_for_is_kept() {
    for (name, value) in [("Retry-After", "30"), ("RateLimit", "\"resolvers\";r=0;t=30")] {
        let busy = Reply::status(429).with(name, value);
        let host = StandIn::start(move |address, before| if address == FILE && before == 0 { busy.clone() } else { right(address) });
        let (checker, waits) = checker(&host, limits());
        assert_eq!(fault_of(&checker.links(&entry(&entry_json())), WEIGHTS), None);
        assert!(waits.lock().unwrap().iter().any(|wait| *wait > Duration::from_secs(30)), "{name}");
    }
    // A wait past the limit is not started.
    let host = except(FILE, Reply::status(429).with("Retry-After", "86400"));
    let (checker, waits) = checker(&host, limits());
    let fault = fault_of(&checker.links(&entry(&entry_json())), WEIGHTS);
    assert_eq!(fault, Some(Fault::TooManyRequests { wait: Some(Duration::from_secs(86400)) }));
    assert_eq!(host.asked(FILE), 1);
    // The checker does not ask the host again before that time.
    let lines = checker.links(&entry(&entry_json()));
    let again = fault_of(&lines, WEIGHTS);
    assert!(matches!(again, Some(Fault::TooManyRequests { wait: Some(_) })), "{again:?}");
    assert_eq!(host.asked(FILE), 1);
    assert_eq!((fault_of(&lines, "page"), host.asked(PAGE)), (None, 2), "the host's other addresses are still asked");
    assert!(waits.lock().unwrap().iter().all(|wait| *wait < Duration::from_secs(10)));
}

#[test]
fn the_wait_that_a_host_with_an_error_asks_for_is_kept() {
    let entry = entry(&entry_json());
    for status in [408, 425, 503] {
        let reply = Reply::status(status).with("Retry-After", "30");
        let host = StandIn::start(move |address, before| if address == FILE && before == 0 { reply.clone() } else { right(address) });
        let (checker, waits) = checker(&host, limits());
        assert_eq!(fault_of(&checker.links(&entry), WEIGHTS), None, "{status}");
        assert!(waits.lock().unwrap().contains(&Duration::from_secs(31)), "{status}");
    }

    let host = except(FILE, Reply::status(503).with("Retry-After", "86400"));
    let (limited, waits) = checker(&host, limits());
    let fault = fault_of(&limited.links(&entry), WEIGHTS);
    assert_eq!(fault, Some(Fault::HostError { status: 503, wait: Some(Duration::from_secs(86400)) }));
    // The checker does not ask at this address again before that time, and still asks at the host's others.
    const OTHER: &str = "huggingface.co/maker/model/resolve/0123456789abcdef0123456789abcdef01234567/other.safetensors";
    let mut json = entry_json();
    let mut other = json["files"][0].clone();
    other["path"] = "other.safetensors".into();
    other["address"] = format!("https://{OTHER}").into();
    json["files"].as_array_mut().unwrap().push(other);
    let lines = limited.links(&self::entry(&json));
    let again = fault_of(&lines, WEIGHTS);
    assert!(again.as_ref().is_some_and(Fault::is_host_trouble), "{again:?}");
    assert_eq!(host.asked(FILE), 1);
    assert_eq!(fault_of(&lines, "other.safetensors"), Some(Fault::Gone { status: 404 }));
    assert!(waits.lock().unwrap().iter().all(|wait| *wait < Duration::from_secs(10)));

    // An address that two files are sent on to is asked once.
    let host = StandIn::start(|address, _| match address {
        STORE => Reply::status(503).with("Retry-After", "86400"),
        OTHER => right(FILE),
        _ => right(address),
    });
    let (sent_on, _) = checker(&host, limits());
    let lines = sent_on.links(&self::entry(&json));
    for file in [WEIGHTS, "other.safetensors"] {
        assert!(matches!(fault_of(&lines, file), Some(Fault::HostError { status: 503, wait: Some(_) })), "{file}: {:?}", fault_of(&lines, file));
    }
    assert_eq!((host.asked(FILE), host.asked(OTHER), host.asked(STORE)), (1, 1, 1));

    let host = except(FILE, Reply::status(503).with("Retry-After", "Fri, 31 Dec 9999 23:59:59 GMT"));
    let (checker, waits) = checker(&host, limits());
    assert_eq!(fault_of(&checker.links(&entry), WEIGHTS), Some(Fault::HostError { status: 503, wait: None }));
    assert_eq!(host.asked(FILE), 3);
    let waits = waits.lock().unwrap();
    assert!(waits.contains(&Duration::from_secs(2)));
    assert!(waits.contains(&Duration::from_secs(8)));
}

#[test]
fn a_file_that_needs_an_account_must_not_come_without_one() {
    let mut json = entry_json();
    json["account_needed"] = true.into();
    let entry = entry(&json);
    for (reply, fault) in [
        (Reply::status(401).with("X-Error-Code", "GatedRepo"), None),
        // The answer for a repository that is gone.
        (Reply::status(401), Some(Fault::AccountNeeded { confirmed: false })),
        (sent_on(), Some(Fault::NoAccountNeeded)),
        (Reply::status(404), Some(Fault::Gone { status: 404 })),
    ] {
        let host = except(FILE, reply);
        let (checker, _) = checker(&host, limits());
        let links = checker.links(&entry);
        assert_eq!(fault_of(&links, WEIGHTS), fault);
        assert_ne!(links.last().unwrap().outcome, Outcome::Right, "the host does not say that the file is there");
        assert!(matches!(checker.whole_files(&entry)[0].outcome, Outcome::NotChecked(_)));
    }
    let gone = except(PAGE, Reply::status(404));
    let (checker, _) = checker(&gone, limits());
    assert_eq!(fault_of(&checker.links(&entry), "page"), Some(Fault::Gone { status: 404 }));
}

#[test]
fn a_second_address_has_to_give_the_same_file() {
    const SECOND: &str = "example.org/v1/weights.safetensors";
    let mut json = entry_json();
    json["files"][0]["second_address"] = format!("https://{SECOND}").into();
    let entry = entry(&json);
    let item = "weights.safetensors (second address)";
    let mut wrong = weights();
    *wrong.last_mut().unwrap() ^= 1;
    for (file, right_file) in [(weights(), true), (wrong, false)] {
        let host = except(SECOND, Reply::ok(&file));
        let (checker, _) = checker(&host, limits());
        let links = checker.links(&entry);
        assert!(matches!(links.last().unwrap().outcome, Outcome::NotChecked(_)), "{links:?}");
        assert_eq!(fault_of(&checker.whole_files(&entry), item).is_none(), right_file);
    }
    let host = StandIn::start(|address, _| right(address));
    let (checker_of_dead, _) = checker(&host, limits());
    assert_eq!(fault_of(&checker_of_dead.links(&entry), item), Some(Fault::Gone { status: 404 }));

    // A host that does not say the size is no reason against the file, once all of it was read.
    let host = except(SECOND, Reply { hides_size: true, ..Reply::ok(&weights()) });
    let (checker, _) = checker(&host, limits());
    let listed = weights().len() as u64;
    assert_eq!(fault_of(&checker.links(&entry), item), Some(Fault::Size { listed, found: None }));
    assert_eq!(fault_of(&checker.whole_files(&entry), item), None);
}

/// The host reports no SHA-256 for a small file, so the check reads it.
#[test]
fn a_small_file_is_read_whole_with_its_links() {
    let settings = b"{\"size\": 1024}";
    let file = "huggingface.co/maker/model/resolve/0123456789abcdef0123456789abcdef01234567/settings.json";
    let mut json = entry_json();
    json["files"][0] = json!({
        "path": "settings.json", "address": format!("https://{file}"), "bytes": settings.len(),
        "sha256": sha256(settings), "format": "json",
    });
    let entry = entry(&json);
    for (body, fault) in [(settings, None), (b"{\"size\": 2048}", Some(Fault::Sha256 { found: Some(sha256(b"{\"size\": 2048}")) }))] {
        let host = except(file, Reply::ok(body).with("X-Repo-Commit", REVISION).with("X-Linked-ETag", "\"b813a2653a47\""));
        let (checker, _) = checker(&host, limits());
        assert_eq!(fault_of(&checker.links(&entry), "settings.json"), fault);
    }
}

/// The first bytes of large settings can be spaces, which say nothing about the format.
#[test]
fn spaces_at_the_start_of_large_settings_leave_the_format_open() {
    let file = "huggingface.co/maker/model/resolve/0123456789abcdef0123456789abcdef01234567/settings.json";
    let cases = [(" ", "{\"size\": 1024}", true), (" ", "no settings", false), ("{", "}", true), ("\u{c}", "{}", false)];
    for (start, end, is_json) in cases {
        let settings = [start, &" ".repeat(2000), end].concat();
        let sha = sha256(settings.as_bytes());
        let mut json = entry_json();
        json["files"][0] = json!({
            "path": "settings.json", "address": format!("https://{file}"), "bytes": settings.len(), "sha256": sha, "format": "json",
        });
        let entry = entry(&json);
        let reply = Reply::ok(settings.as_bytes()).with("X-Repo-Commit", REVISION).with("X-Linked-ETag", format!("\"{sha}\""));
        let host = except(file, reply);
        let (checker, _) = checker(&host, limits());
        let links = checker.links(&entry);
        let is_open = matches!(&links.last().unwrap().outcome, Outcome::NotChecked(why) if why.contains("starts with spaces"));
        assert_eq!(is_open, start == " ", "{links:?}");
        // JSON has no form feed between its parts.
        assert_eq!(fault_of(&links, "settings.json").is_some(), start == "\u{c}", "{links:?}");
        let fault = fault_of(&checker.whole_files(&entry), "settings.json");
        assert_eq!(fault.is_none(), is_json, "{fault:?}");
    }
}

/// The exit status and the output of the program for a list with one entry.
fn program(host: &StandIn, entry: &Value, args: &[&str]) -> (u8, String) {
    let folder = tempfile::tempdir().unwrap();
    let list = folder.path().join("models.json");
    std::fs::write(&list, list_text(entry)).unwrap();
    let args = ["--list".into(), list.into_os_string()].into_iter().chain(args.iter().map(Into::into));
    let mut out = Vec::new();
    let status = run(args, &checker(host, limits()).0, &mut out).unwrap();
    (status, String::from_utf8(out).unwrap())
}

#[test]
fn help_and_a_missing_list_argument_make_no_requests() {
    let host = StandIn::start(|address, _| right(address));
    let (checker, _) = checker(&host, limits());
    for (arg, expected) in [("help", 0), ("--help", 0), ("-h", 0), ("--list", 2)] {
        let mut out = Vec::new();
        assert_eq!(run([arg.into()], &checker, &mut out).unwrap(), expected, "{arg}");
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("model-list-check [--list FILE]"), "{arg}: {text}");
        assert_eq!(text.contains("--list needs a file"), arg == "--list", "{arg}: {text}");
    }
    assert!(host.asked.lock().unwrap().is_empty());
}

#[test]
fn the_exit_status_tells_a_wrong_entry_from_a_host_without_an_answer() {
    let host = StandIn::start(|address, _| right(address));
    for command in ["links", "files"] {
        let status = |host: &StandIn| program(host, &entry_json(), &[command, "model"]).0;
        assert_eq!(status(&host), 0, "{command}");
        assert_eq!(status(&except(FILE, Reply::status(404))), 1, "{command}");
        assert_eq!(status(&except(FILE, Reply::status(503))), 3, "{command}");
    }
    let both = StandIn::start(|address, _| if address == FILE { Reply::status(503) } else { Reply::status(404) });
    assert_eq!(program(&both, &entry_json(), &["links"]).0, 1);

    for args in [&["links", "other"][..], &["delete"], &["ids", "more"], &["ids", "--changed-from"], &[]] {
        let (status, text) = program(&host, &entry_json(), args);
        assert_eq!(status, 2, "{args:?}: {text}");
    }
}

#[test]
fn a_file_that_needs_an_account_is_left_out_of_the_download() {
    let mut entry = entry_json();
    entry["account_needed"] = true.into();
    let host = except(FILE, Reply::status(401).with("X-Error-Code", "GatedRepo"));
    for (command, expected) in [("files", 4), ("links", 0)] {
        let (status, text) = program(&host, &entry, &[command, "model"]);
        assert_eq!(status, expected, "{command}: {text}");
        assert!(text.lines().any(|line| line.starts_with("not checked  model  weights.safetensors:")), "{text}");
    }
}

#[test]
fn an_entry_that_was_left_out_fails_every_command() {
    let host = StandIn::start(|address, _| right(address));
    let mut entry = entry_json();
    entry["files"][0]["address"] = "https://huggingface.co/maker/model/resolve/main/weights.safetensors".into();
    for command in ["ids", "links", "files"] {
        let (status, text) = program(&host, &entry, &[command]);
        assert_eq!(status, 1, "{command}");
        assert!(text.starts_with("WRONG        model  weights.safetensors: "), "{text}");
    }
    for command in ["links", "files"] {
        let (status, text) = program(&host, &entry, &[command, "model"]);
        assert_eq!(status, 1, "{command}: {text}");
        assert_eq!(text, program(&host, &entry, &[command]).1);
        let (status, text) = program(&host, &entry, &[command, "other"]);
        assert_eq!(status, 2, "{command}: {text}");
        assert!(text.contains("`other`"), "{text}");
    }
}

#[test]
fn an_unreadable_list_stops_the_program_before_asking_a_host() {
    let host = StandIn::start(|address, _| right(address));
    let (checker, _) = checker(&host, limits());
    let folder = tempfile::tempdir().unwrap();
    let list = folder.path().join("models.json");
    let missing = folder.path().join("missing.json");
    let check = |list: &std::path::Path, args: &[&str], reason: &str| {
        let args = ["--list".into(), list.as_os_str().to_owned()].into_iter().chain(args.iter().map(Into::into));
        let mut out = Vec::new();
        let status = run(args, &checker, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(status, 2, "{text}");
        assert!(text.contains(reason), "{text}");
    };
    check(&missing, &["links"], "missing.json");
    std::fs::write(&list, "no list").unwrap();
    check(&list, &["links"], "this is not a model list");
    let mut json = list_text(&entry_json()).into_bytes();
    json.resize(MAX_LIST_BYTES + 1, b' ');
    std::fs::write(&list, json).unwrap();
    check(&list, &["links"], &format!("more than {MAX_LIST_BYTES}"));
    std::fs::write(&list, list_text(&entry_json())).unwrap();
    check(&list, &["ids", "--changed-from", missing.to_str().unwrap()], "missing.json");
    assert!(host.asked.lock().unwrap().is_empty());
}

#[test]
fn only_new_and_changed_entries_are_named_as_changed() {
    let host = StandIn::start(|address, _| right(address));
    let folder = tempfile::tempdir().unwrap();
    let old = folder.path().join("old.json");
    let changed = |old_list: &str| {
        std::fs::write(&old, old_list).unwrap();
        program(&host, &entry_json(), &["ids", "--changed-from", old.to_str().unwrap()])
    };
    assert_eq!(changed(&list_text(&entry_json())), (0, "[]\n".into()));
    assert_eq!(changed(r#"{"version":1,"models":[]}"#), (0, "[\"model\"]\n".into()));
    let mut other = entry_json();
    other["files"][0]["bytes"] = 1.into();
    assert_eq!(changed(&list_text(&other)), (0, "[\"model\"]\n".into()));
}

/// The address of a redirect holds a signature, and a line can end up in a public log.
#[test]
fn no_line_has_the_address_of_a_redirect() {
    for reply in [Reply::status(500), Reply::status(403), Reply::ok(b"short"), Reply::status(302).with("Location", "ftp://x/?signature=secret")] {
        let host = except(STORE, reply);
        let (_, text) = program(&host, &entry_json(), &["files"]);
        assert!(text.contains(WEIGHTS) && !text.contains("secret"), "{text}");
    }
}
