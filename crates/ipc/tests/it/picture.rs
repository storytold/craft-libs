//! Pictures from the client to the server, and results back, over the real local transport.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use craft_ipc::client::Client;
use craft_ipc::picture::{Picture, PictureClient, PictureFormat, PictureLayout, Pictures};
use craft_ipc::server::{Activate, Activation, ControlSink, Extensions, FrameOpen, Frames, Limits, Server, ServerConfig};
use craft_ipc::wire::{MAX_PICTURES, REPLY_DEADLINE_SECS};
use craft_ipc::{InstanceRecord, LinkError, RuntimeDir};

/// Only a run that fails waits this long.
const HANG: Duration = Duration::from_secs(REPLY_DEADLINE_SECS);

struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct NoApp;

impl ControlSink for NoApp {
    fn submit(&self, method: String, _params: Value) -> Option<std::sync::mpsc::Receiver<Value>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(json!({"forwarded": method}));
        Some(rx)
    }
}

impl Activate for NoApp {
    fn activate(&self, _token: Option<String>, _from_pid: Option<u32>, _open: Option<Value>) -> Activation {
        Activation::No
    }
}

impl Frames for NoApp {
    fn open(&self, _params: &serde_json::Map<String, Value>) -> Result<FrameOpen, LinkError> {
        Err(LinkError::NotReady("no frames".into()))
    }

    fn render(&self, _ticket: &str, _header: &Value) -> Result<(Value, Vec<u8>), LinkError> {
        Err(LinkError::NotReady("no frames".into()))
    }

    fn close_ticket(&self, _ticket: &str) {}
}

/// Keeps the pictures. Its result `alpha` is the alpha channel, and `wide` has the wrong size.
#[derive(Default)]
struct Album {
    held: Mutex<HashMap<String, Picture>>,
    closed: Mutex<Vec<String>>,
    closing: Condvar,
    /// Refuse the pictures that arrive.
    full: AtomicBool,
    /// Set when a whole picture has arrived, before the client is told.
    arrived: AtomicBool,
}

impl Pictures for Album {
    fn open(&self, _ticket: &str, layout: &PictureLayout) -> Result<(), LinkError> {
        if layout.format() == PictureFormat::Rgba8Premul { Ok(()) } else { Err(LinkError::BadParams("only color pictures".into())) }
    }

    fn receive(&self, ticket: &str, picture: Picture) -> Result<(), LinkError> {
        if self.full.load(Ordering::SeqCst) {
            return Err(LinkError::NotReady("no memory".into()));
        }
        self.held.lock().unwrap().insert(ticket.to_string(), picture);
        self.arrived.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn result(&self, ticket: &str, id: &str) -> Result<Picture, LinkError> {
        let held = self.held.lock().unwrap();
        let picture = held.get(ticket).ok_or_else(|| LinkError::NotReady("no picture yet".into()))?;
        let (w, h) = (picture.layout().w(), picture.layout().h());
        match id {
            "alpha" => {
                let alpha = picture.pixels().iter().skip(3).step_by(4).copied().collect();
                Picture::new(PictureLayout::packed(w, h, PictureFormat::Gray8)?, alpha)
            }
            "wide" => Picture::new(PictureLayout::packed(w + 1, h, PictureFormat::Gray8)?, vec![0; ((w + 1) * h) as usize]),
            other => Err(LinkError::BadParams(format!("no result {other}"))),
        }
    }

    fn close(&self, ticket: &str) {
        self.held.lock().unwrap().remove(ticket);
        self.closed.lock().unwrap().push(ticket.to_string());
        self.closing.notify_all();
    }
}

impl Album {
    fn wait_closed(&self, ticket: &str) {
        let closed = self.closed.lock().unwrap();
        let (_closed, waited) = self.closing.wait_timeout_while(closed, HANG, |closed| !closed.iter().any(|name| name == ticket)).unwrap();
        assert!(!waited.timed_out(), "the picture was never closed");
    }
}

struct Rig {
    server: Server,
    record: InstanceRecord,
    album: Arc<Album>,
    _tmp: Tmp,
}

fn boot(takes_pictures: bool) -> Rig {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("cl-pic-{}-{serial}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let config = ServerConfig {
        // On Windows the pipe is named after the app and the process, so each server has its own name.
        app: format!("pic-{serial}"),
        app_version: "0.0.1".into(),
        instance: None,
        runtime: Some(RuntimeDir::at(&path).unwrap()),
        tcp_port: None,
        sink: Arc::new(NoApp),
        activate: Arc::new(NoApp),
        frames: Arc::new(NoApp),
    };
    let album = Arc::new(Album::default());
    let server = if takes_pictures {
        Server::start_with_pictures(config, Extensions::default(), Limits::default(), Arc::clone(&album) as Arc<dyn Pictures>).unwrap()
    } else {
        Server::start(config).unwrap()
    };
    let record = server.record().clone();
    Rig { server, record, album, _tmp: Tmp(path) }
}

fn color(w: u32, h: u32) -> Picture {
    let layout = PictureLayout::packed(w, h, PictureFormat::Rgba8Premul).unwrap();
    let pixels = (0..layout.byte_len()).map(|at| (at % 251) as u8).collect();
    Picture::new(layout, pixels).unwrap()
}

fn go() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn a_picture_arrives_whole_and_its_results_come_back() {
    let rig = boot(true);
    assert!(rig.record.caps().contains(&"pictures".to_string()));
    let mut control = Client::connect(&rig.record).unwrap();
    // Larger than a socket buffer, so it crosses in many pieces.
    let picture = color(700, 500);
    let ticket = control.picture_open(&picture.layout(), HANG).unwrap().unwrap();
    let mut bulk = PictureClient::attach(&rig.record, &ticket, HANG).unwrap();
    let mask = PictureLayout::packed(700, 500, PictureFormat::Gray8).unwrap();
    assert!(bulk.result("alpha", &mask, &go()).unwrap().is_err(), "there is no result before the picture");
    bulk.send(&picture, &go()).unwrap().unwrap();
    assert!(rig.album.held.lock().unwrap()[&ticket] == picture);
    let alpha = bulk.result("alpha", &mask, &go()).unwrap().unwrap();
    assert!(alpha.pixels().iter().eq(picture.pixels().iter().skip(3).step_by(4)));
    // A refused result leaves the connection usable, and a second connection can use the ticket too.
    assert!(bulk.result("nothing", &mask, &go()).unwrap().is_err());
    assert!(bulk.result("alpha", &mask, &go()).unwrap().is_ok());
    let mut second = PictureClient::attach(&rig.record, &ticket, HANG).unwrap();
    assert!(matches!(second.result("wide", &mask, &go()), Err(LinkError::PayloadInvalid(_))));

    control.picture_close(&ticket, HANG).unwrap().unwrap();
    assert_eq!(*rig.album.closed.lock().unwrap(), std::slice::from_ref(&ticket));
    // The server closes this connection, or answers one last time before it does.
    assert!(!matches!(bulk.result("alpha", &mask, &go()), Ok(Ok(_))), "a closed picture has no results");
    assert!(PictureClient::attach(&rig.record, &ticket, HANG).is_err());
    rig.server.shutdown().unwrap();
}

#[test]
fn pictures_end_with_the_connection_that_opened_them() {
    let rig = boot(true);
    let mut control = Client::connect(&rig.record).unwrap();
    let mut other = Client::connect(&rig.record).unwrap();
    let layout = color(2, 2).layout();
    let ticket = control.picture_open(&layout, HANG).unwrap().unwrap();
    assert!(other.picture_close(&ticket, HANG).unwrap().is_err(), "another connection cannot close it");
    drop(control);
    rig.album.wait_closed(&ticket);
    rig.server.shutdown().unwrap();
}

#[test]
fn an_announcement_is_checked_and_the_number_of_pictures_is_limited() {
    let rig = boot(true);
    let mut control = Client::connect(&rig.record).unwrap();
    for (params, code) in [
        (json!({"w": 2, "h": 2, "stride": 8, "format": "rgba8_premul", "len": 17}), "payload_invalid"),
        (json!({"w": 2, "h": 2, "stride": 7, "format": "rgba8_premul", "len": 14}), "payload_invalid"),
        (json!({"w": 2, "h": 2, "stride": 8, "format": "rgba8_premul"}), "bad_params"),
        (json!({"w": 2, "h": 2, "stride": 8, "format": "cmyk8", "len": 16}), "bad_params"),
        (json!({"w": 2, "h": 2, "stride": 2, "format": "gray8", "len": 4}), "bad_params"),
        (json!({"w": 9000, "h": 9000, "stride": 36000, "format": "rgba8_premul", "len": 324_000_000}), "payload_too_large"),
    ] {
        let refusal = control.call_reply("picture.open", params.clone(), HANG).unwrap().unwrap_err();
        assert_eq!(refusal.code, code, "{params}");
    }
    let layout = color(2, 2).layout();
    let tickets: Vec<_> = (0..MAX_PICTURES).map(|_| control.picture_open(&layout, HANG).unwrap().unwrap()).collect();
    assert_eq!(control.picture_open(&layout, HANG).unwrap().unwrap_err().code, "busy");
    control.picture_close(&tickets[0], HANG).unwrap().unwrap();
    assert!(control.picture_open(&layout, HANG).unwrap().is_ok());
    rig.server.shutdown().unwrap();
}

#[test]
fn a_stopped_transfer_leaves_nothing_with_the_app() {
    let rig = boot(true);
    let mut control = Client::connect(&rig.record).unwrap();
    let picture = color(700, 500);
    let ticket = control.picture_open(&picture.layout(), HANG).unwrap().unwrap();
    let mut bulk = PictureClient::attach(&rig.record, &ticket, HANG).unwrap();
    assert!(bulk.send(&picture, &AtomicBool::new(true)).is_err());
    assert!(rig.album.held.lock().unwrap().is_empty());
    rig.server.shutdown().unwrap();
}

#[test]
fn a_transfer_stopped_before_the_answer_is_released_with_its_ticket() {
    let rig = boot(true);
    let mut control = Client::connect(&rig.record).unwrap();
    let picture = color(2, 2);
    let ticket = control.picture_open(&picture.layout(), HANG).unwrap().unwrap();
    let mut bulk = PictureClient::attach(&rig.record, &ticket, HANG).unwrap();
    // The app has the whole picture when this stops the client.
    assert!(bulk.send(&picture, &rig.album.arrived).is_err());
    assert!(rig.album.held.lock().unwrap().contains_key(&ticket));
    control.picture_close(&ticket, HANG).unwrap().unwrap();
    assert!(rig.album.held.lock().unwrap().is_empty());
    rig.server.shutdown().unwrap();
}

#[test]
fn a_picture_that_the_app_refused_can_be_sent_again_on_the_same_connection() {
    let rig = boot(true);
    let mut control = Client::connect(&rig.record).unwrap();
    let picture = color(2, 2);
    let ticket = control.picture_open(&picture.layout(), HANG).unwrap().unwrap();
    let mut bulk = PictureClient::attach(&rig.record, &ticket, HANG).unwrap();
    rig.album.full.store(true, Ordering::SeqCst);
    assert!(bulk.send(&picture, &go()).unwrap().is_err());
    rig.album.full.store(false, Ordering::SeqCst);
    bulk.send(&picture, &go()).unwrap().unwrap();
    assert!(rig.album.held.lock().unwrap()[&ticket] == picture);
    assert!(!matches!(bulk.send(&picture, &go()), Ok(Ok(()))), "a ticket takes one picture");
    rig.server.shutdown().unwrap();
}

#[test]
fn a_server_without_pictures_forwards_the_methods_to_its_app() {
    let rig = boot(false);
    assert!(rig.record.caps().is_empty());
    let mut control = Client::connect(&rig.record).unwrap();
    for method in ["picture.open", "picture.close"] {
        assert_eq!(control.call(method, json!({})).unwrap(), json!({"forwarded": method}));
    }
    rig.server.shutdown().unwrap();
}

/// These speak bytes themselves, so the server is checked against the protocol and not against the
/// client in this crate.
#[cfg(unix)]
mod bytes {
    use std::io::{Read, Write};
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;

    use craft_ipc::{Endpoint, wire};

    use super::*;

    /// A `CFPT` record of 2 by 1 pixels.
    fn record(header: &str, payload_len: u64, payload: &[u8]) -> Vec<u8> {
        let mut out = b"CFPT".to_vec();
        out.extend(u32::try_from(header.len()).unwrap().to_le_bytes());
        out.extend(payload_len.to_le_bytes());
        out.extend(header.as_bytes());
        out.extend(payload);
        out
    }

    const HEADER: &str = r#"{"req":7,"w":2,"h":1,"stride":8,"format":"rgba8_premul"}"#;

    fn read_line(stream: &mut UnixStream) -> Value {
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        while stream.read_exact(&mut byte).is_ok() && byte[0] != b'\n' {
            line.push(byte[0]);
        }
        serde_json::from_slice(&line).unwrap()
    }

    fn attach(record: &InstanceRecord, ticket: &str) -> UnixStream {
        let Endpoint::Unix { path } = &record.endpoint else { panic!("a Unix socket") };
        let mut stream = UnixStream::connect(path).unwrap();
        stream.set_read_timeout(Some(HANG)).unwrap();
        for line in [
            json!({"id": 0, "method": "auth", "params": {"token": record.token}}),
            json!({"id": 1, "method": "bulk.attach", "params": {"ticket": ticket}}),
        ] {
            writeln!(stream, "{line}").unwrap();
            assert_eq!(read_line(&mut stream)["ok"], json!(true));
        }
        stream
    }

    #[test]
    fn a_record_that_differs_from_the_announcement_is_refused_before_its_payload() {
        let rig = boot(true);
        let mut control = Client::connect(&rig.record).unwrap();
        let ticket = control.picture_open(&color(2, 1).layout(), HANG).unwrap().unwrap();
        for (header, len) in [
            (HEADER, 9),
            (HEADER, 0),
            (r#"{"req":7,"w":1,"h":1,"stride":8,"format":"rgba8_premul"}"#, 8),
            (r#"{"req":7,"w":2,"h":2,"stride":8,"format":"rgba8_premul"}"#, 16),
            (r#"{"req":7,"w":8,"h":1,"stride":8,"format":"gray8"}"#, 8),
        ] {
            let mut stream = attach(&rig.record, &ticket);
            // The payload is not sent: the server answers without waiting for it.
            stream.write_all(&record(header, len, &[])).unwrap();
            let (answer, payload) = wire::read_cfrm(&mut stream).unwrap();
            assert_eq!(answer["req"], json!(7));
            assert!(answer["error"].is_string(), "{header}, {len} bytes: {answer}");
            assert!(payload.is_empty());
            assert_eq!(stream.read(&mut [0; 1]).unwrap(), 0, "the server closes the connection");
        }
        assert!(rig.album.held.lock().unwrap().is_empty());
        // The ticket still takes the picture that was announced.
        let mut stream = attach(&rig.record, &ticket);
        stream.write_all(&record(HEADER, 8, b"abcdefgh")).unwrap();
        assert_eq!(wire::read_cfrm(&mut stream).unwrap(), (json!({"req": 7}), Vec::new()));
        assert_eq!(rig.album.held.lock().unwrap()[&ticket].pixels(), b"abcdefgh");
        // One ticket takes one picture.
        stream.write_all(&record(HEADER, 8, &[])).unwrap();
        assert!(wire::read_cfrm(&mut stream).unwrap().0["error"].is_string());
        rig.server.shutdown().unwrap();
    }

    #[test]
    fn picture_headers_require_an_unsigned_request_id() {
        let rig = boot(true);
        let mut control = Client::connect(&rig.record).unwrap();
        let ticket = control.picture_open(&color(2, 1).layout(), HANG).unwrap().unwrap();
        let invalid = [None, Some(json!("7")), Some(json!(-1)), Some(json!(1.5)), Some(Value::Null)];
        for req in &invalid {
            let mut header = json!({"w": 2, "h": 1, "stride": 8, "format": "rgba8_premul"});
            if let Some(req) = req {
                header["req"] = req.clone();
            }
            let mut stream = attach(&rig.record, &ticket);
            stream.write_all(&record(&header.to_string(), 8, &[])).unwrap();
            let (answer, payload) = wire::read_cfrm(&mut stream).unwrap();
            assert_eq!(answer["req"], header["req"]);
            assert!(answer["error"].as_str().unwrap().contains("req must be an unsigned integer"));
            assert!(payload.is_empty());
            assert_eq!(stream.read(&mut [0; 1]).unwrap(), 0);
        }
        assert!(!rig.album.arrived.load(Ordering::SeqCst));

        let mut stream = attach(&rig.record, &ticket);
        stream.write_all(&record(HEADER, 8, b"abcdefgh")).unwrap();
        assert_eq!(wire::read_cfrm(&mut stream).unwrap(), (json!({"req": 7}), Vec::new()));
        for req in invalid {
            let mut header = json!({"id": "alpha"});
            if let Some(req) = req {
                header["req"] = req;
            }
            wire::write_cfrq(&mut stream, &header).unwrap();
            let (answer, payload) = wire::read_cfrm(&mut stream).unwrap();
            assert_eq!(answer["req"], header["req"]);
            assert!(answer["error"].as_str().unwrap().contains("req must be an unsigned integer"));
            assert!(payload.is_empty());
        }
        wire::write_cfrq(&mut stream, &json!({"req": 8, "id": "alpha"})).unwrap();
        assert_eq!(wire::read_cfrm(&mut stream).unwrap().1, b"dh");
        rig.server.shutdown().unwrap();
    }

    /// A server for one connection. It answers auth and attach, runs `then` and closes.
    fn fake_server(then: impl FnOnce(&mut UnixStream) + Send + 'static) -> (InstanceRecord, std::thread::JoinHandle<()>, Tmp) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("cl-pfk-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let endpoint = Endpoint::Unix { path: path.to_str().unwrap().into() };
        let record = InstanceRecord::new("fake", "0", std::process::id(), endpoint).unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(HANG)).unwrap();
            read_line(&mut stream);
            wire::write_line(&mut stream, &wire::auth_success(&json!(0))).unwrap();
            read_line(&mut stream);
            wire::write_line(&mut stream, &wire::reply_ok(&json!(1), json!({}))).unwrap();
            then(&mut stream);
        });
        (record, handle, Tmp(dir))
    }

    #[test]
    fn a_connection_ends_when_the_ticket_it_is_attached_to_closes() {
        let rig = boot(true);
        let mut control = Client::connect(&rig.record).unwrap();
        let ticket = control.picture_open(&color(2, 1).layout(), HANG).unwrap().unwrap();
        let mut stream = attach(&rig.record, &ticket);
        control.picture_close(&ticket, HANG).unwrap().unwrap();
        assert_eq!(stream.read(&mut [0; 1]).unwrap(), 0, "the server closes the connection");
        rig.server.shutdown().unwrap();
    }

    #[test]
    fn closing_a_ticket_ends_a_connection_with_an_incomplete_picture() {
        let rig = boot(true);
        let mut control = Client::connect(&rig.record).unwrap();
        let ticket = control.picture_open(&color(2, 1).layout(), HANG).unwrap().unwrap();
        let mut stream = attach(&rig.record, &ticket);
        stream.write_all(&record(HEADER, 8, b"abcd")).unwrap();
        control.picture_close(&ticket, HANG).unwrap().unwrap();
        // A close that races the header check can send a refusal before EOF.
        std::io::copy(&mut stream, &mut std::io::sink()).unwrap();
        assert!(rig.album.held.lock().unwrap().is_empty());
        rig.server.shutdown().unwrap();
    }

    #[test]
    fn an_error_that_is_not_a_text_or_has_a_payload_is_not_a_refusal() {
        for (header, payload) in [(json!({"req": 1, "error": 7}), &b""[..]), (json!({"req": 1, "error": "no"}), b"x")] {
            let name = header.to_string();
            let (record, server, _tmp) = fake_server(move |stream| {
                wire::read_cfrq(stream).unwrap();
                wire::write_cfrm(stream, &header, payload).unwrap();
            });
            let mut bulk = PictureClient::attach(&record, &"a".repeat(32), HANG).unwrap();
            let got = bulk.result("mask", &color(2, 1).layout(), &go());
            assert!(matches!(got, Err(LinkError::Invalid(_))), "{name}: {got:?}");
            server.join().unwrap();
        }
    }

    #[test]
    fn a_client_whose_server_ends_in_the_middle_of_a_picture_gets_an_error() {
        let (record, server, _tmp) = fake_server(|stream| stream.read_exact(&mut [0; 1000]).unwrap());
        let mut bulk = PictureClient::attach(&record, &"a".repeat(32), HANG).unwrap();
        // Larger than a socket buffer, so the client is still writing when the server ends.
        let sent = bulk.send(&color(2000, 2000), &go());
        assert!(matches!(sent, Err(LinkError::Io(_))), "{sent:?}");
        server.join().unwrap();
    }

    #[test]
    fn a_client_gets_the_header_refusal_when_the_payload_write_fails() {
        let (record, server, _tmp) = fake_server(|stream| {
            let mut head = [0; 16];
            stream.read_exact(&mut head).unwrap();
            assert_eq!(head[..4], *b"CFPT");
            let mut bytes = vec![0; u32::from_le_bytes(head[4..8].try_into().unwrap()) as usize];
            stream.read_exact(&mut bytes).unwrap();
            let header: Value = serde_json::from_slice(&bytes).unwrap();
            wire::write_cfrm(stream, &json!({"req": header["req"], "error": "picture refused"}), &[]).unwrap();
        });
        let mut bulk = PictureClient::attach(&record, &"a".repeat(32), HANG).unwrap();
        assert_eq!(bulk.send(&color(2000, 2000), &go()).unwrap(), Err("picture refused".into()));
        server.join().unwrap();
    }

    #[test]
    fn a_result_of_another_length_is_refused_before_its_payload() {
        for (header, len) in [
            (r#"{"req":1,"w":2,"h":1,"stride":2,"format":"gray8"}"#, 3u64),
            (r#"{"req":1,"w":2,"h":2,"stride":2,"format":"gray8"}"#, 4),
            (r#"{"req":1,"w":2,"h":1,"stride":8,"format":"rgba8_premul"}"#, 8),
        ] {
            let (record, server, _tmp) = fake_server(move |stream| {
                // The length of the request's header, then the header.
                let mut head = [0; 8];
                stream.read_exact(&mut head).unwrap();
                assert_eq!(head[..4], *b"CFRQ");
                let mut request = vec![0; u32::from_le_bytes(head[4..].try_into().unwrap()) as usize];
                stream.read_exact(&mut request).unwrap();
                assert_eq!(serde_json::from_slice::<Value>(&request).unwrap(), json!({"req": 1, "id": "mask"}));
                let mut answer = b"CFRM".to_vec();
                answer.extend(u32::try_from(header.len()).unwrap().to_le_bytes());
                answer.extend(len.to_le_bytes());
                answer.extend(header.as_bytes());
                stream.write_all(&answer).unwrap();
            });
            let mut bulk = PictureClient::attach(&record, &"a".repeat(32), HANG).unwrap();
            let expect = PictureLayout::packed(2, 1, PictureFormat::Gray8).unwrap();
            let got = bulk.result("mask", &expect, &go());
            assert!(matches!(got, Err(LinkError::PayloadInvalid(_))), "{header}: {got:?}");
            server.join().unwrap();
        }
    }

    #[test]
    fn a_connection_lost_in_the_middle_of_a_picture_gives_the_app_nothing() {
        let rig = boot(true);
        let mut control = Client::connect(&rig.record).unwrap();
        let ticket = control.picture_open(&color(2, 1).layout(), HANG).unwrap().unwrap();
        let mut stream = attach(&rig.record, &ticket);
        stream.write_all(&record(HEADER, 8, b"abcd")).unwrap();
        stream.shutdown(Shutdown::Write).unwrap();
        assert_eq!(stream.read(&mut [0; 1]).unwrap(), 0, "there is no answer to half a picture");
        assert!(rig.album.held.lock().unwrap().is_empty());
        // The picture can be sent again.
        let mut bulk = PictureClient::attach(&rig.record, &ticket, HANG).unwrap();
        bulk.send(&color(2, 1), &go()).unwrap().unwrap();
        rig.server.shutdown().unwrap();
    }
}
