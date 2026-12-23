//! The IPP client against a fake CUPS server (a unix socket or a loopback port): discovery,
//! Print-Job, and the malformed replies it must refuse without a panic.

use super::*;
use crate as spool;
use crate::cups::{self as ipp, Server};
use crate::submission::{Failure, JobId, NativeStatus, Receipt};
use craft_ui::testing::trial;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(2);

/// A fake CUPS server: each connection carries one request; the next canned reply goes back
/// (nothing, when the list is out — the client then sees a hang-up). Every request is recorded
/// for the assertions.
struct FakeCups {
    server: Server,
    requests: Receiver<Vec<u8>>,
    stopping: Arc<AtomicBool>,
    listener: JoinHandle<()>,
}

impl FakeCups {
    fn on_unix(replies: Vec<Vec<u8>>) -> std::io::Result<Self> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("cups.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path)?;
        // The socket must outlive this function; the folder is left for the process to reap.
        std::mem::forget(dir);
        let stopping = Arc::new(AtomicBool::new(false));
        let (requests, listener) = listen_unix(listener, replies, stopping.clone());
        Ok(FakeCups { server: Server::Unix(path), requests, stopping, listener })
    }

    fn on_tcp(replies: Vec<Vec<u8>>) -> std::io::Result<Self> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let server = Server::Tcp(listener.local_addr()?);
        let stopping = Arc::new(AtomicBool::new(false));
        let (requests, listener) = listen_tcp(listener, replies, stopping.clone());
        Ok(FakeCups { server, requests, stopping, listener })
    }

    fn request(&self) -> Result<Vec<u8>, mpsc::RecvTimeoutError> {
        self.requests.recv_timeout(Duration::from_secs(5))
    }

    /// The server as the one-endpoint list the client functions take.
    fn endpoint(&self) -> &[Server] {
        std::slice::from_ref(&self.server)
    }

    /// Stops the server once it has served every connection made before this call, and returns
    /// the requests it recorded: the channel is closed after the last of them.
    fn stop(self) -> Receiver<Vec<u8>> {
        self.stopping.store(true, Ordering::SeqCst);
        // A connection of its own wakes the listener; it carries no request.
        let _ = super::connect(&self.server);
        self.listener.join().unwrap();
        self.requests
    }
}

fn listen_unix(listener: std::os::unix::net::UnixListener, replies: Vec<Vec<u8>>, stopping: Arc<AtomicBool>) -> (Receiver<Vec<u8>>, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let replies = Mutex::new(VecDeque::from(replies));
    let listening = std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            serve(stream, &replies, &tx);
            if stopping.load(Ordering::SeqCst) {
                break;
            }
        }
    });
    (rx, listening)
}

fn listen_tcp(listener: std::net::TcpListener, replies: Vec<Vec<u8>>, stopping: Arc<AtomicBool>) -> (Receiver<Vec<u8>>, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let replies = Mutex::new(VecDeque::from(replies));
    let listening = std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            serve(stream, &replies, &tx);
            if stopping.load(Ordering::SeqCst) {
                break;
            }
        }
    });
    (rx, listening)
}

fn serve(mut stream: impl Read + Write, replies: &Mutex<VecDeque<Vec<u8>>>, requests: &mpsc::Sender<Vec<u8>>) {
    let Some(request) = read_request(&mut stream) else { return };
    let Some(body) = ipp_body(&request) else { return };
    let request_id = body.get(4..8).map(|id| id.to_vec());
    let _ = requests.send(request);
    // A list out of replies is a server that hangs up before answering.
    let Ok(mut replies) = replies.lock() else { return };
    if let Some(mut reply) = replies.pop_front() {
        if let Some(body) = reply.windows(4).position(|w| w == b"\r\n\r\n").map(|at| at + 4)
            && reply.get(body..body + 2) == Some(&[1, 1])
            && let Some(id) = request_id
            && let Some(destination) = reply.get_mut(body + 4..body + 8)
        {
            destination.copy_from_slice(&id);
        }
        let _ = stream.write_all(&reply);
        let _ = stream.flush();
    }
}

/// One HTTP request: the headers (bounded), then the `Content-Length` body it announces.
fn read_request(stream: &mut impl Read) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) | Err(_) => return None,
            Ok(_) => buf.push(byte[0]),
        }
        if buf.ends_with(b"\r\n\r\n") {
            break;
        }
        if buf.len() > 1 << 16 {
            return None;
        }
    }
    let head = String::from_utf8_lossy(&buf);
    let len: usize = head.lines().find_map(|l| l.strip_prefix("Content-Length:")).and_then(|v| v.trim().parse().ok())?;
    let head_len = buf.len();
    buf.resize(head_len + len, 0);
    stream.read_exact(&mut buf[head_len..]).ok()?;
    Some(buf)
}

/// An HTTP reply carrying `body`, as CUPS would send it.
fn http_reply(body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend(body);
    out
}

/// An IPP reply body: `status`, then the attribute groups as raw bytes, then end of attributes.
fn ipp_reply(status: u16, groups: &[&[u8]]) -> Vec<u8> {
    let mut out = vec![1, 1];
    out.extend(status.to_be_bytes());
    out.extend(1u32.to_be_bytes());
    for &group in groups {
        out.extend(group);
    }
    out.push(0x03);
    out
}

fn group(tag: u8) -> Vec<u8> {
    vec![tag]
}

fn printer_name(name: &str) -> Vec<u8> {
    attr(0x42, "printer-name", name.as_bytes())
}

#[trial]
fn printer_media_comes_from_one_driverless_queue() {
    let mut printer = group(GROUP_PRINTER);
    for (name, value) in [
        ("media-supported", "iso_a4_210x297mm"),
        ("", "na_letter_8.5x11in"),
        ("", "custom_min_50x75mm"),
        ("", "custom_max_600x1200mm"),
        ("", "custom_card_63x90mm"),
        ("", "vendor_unknown"),
        ("media-default", "na_letter_8.5x11in"),
    ] {
        printer.extend(attr(TAG_KEYWORD, name, value.as_bytes()));
    }
    let fake = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0, &[&printer]))]).unwrap();
    let queue = Destination { name: "Label+Office".into(), is_class: false };
    let result = ipp::media_catalog_at(fake.endpoint(), &queue);
    let request = fake.request().unwrap();
    fake.stop();
    let catalog = result.unwrap();
    assert!(request.starts_with(b"POST /printers/Label%2BOffice HTTP/1.1\r\n"));
    let payload = ipp_body(&request).unwrap();
    assert_eq!(&payload[2..4], &[0, 0x0B]);
    assert!(has(payload, &attr(TAG_KEYWORD, "requested-attributes", b"media-supported")));
    assert!(has(payload, &attr(TAG_KEYWORD, "", b"media-default")));
    assert_eq!(catalog.default.as_deref(), Some("na_letter_8.5x11in"));
    assert!(has(payload, &attr(TAG_KEYWORD, "", b"media-size-supported")));
    let [a4, letter, card] = catalog.sizes.as_slice() else { panic!("expected both standards and the named card") };
    assert!(a4.width < letter.width && card.width < a4.width);
    assert!(catalog.custom_media(card.width, card.height).is_some());
}

#[trial]
fn driverless_rolls_keep_the_width_and_length_limits_for_each_roll() {
    let mut printer = group(GROUP_PRINTER);
    // The old min/max keywords encompass both rolls. The actual supported sizes are disjoint.
    printer.extend(attr(TAG_KEYWORD, "media-supported", b"custom_min_50x75mm"));
    printer.extend(attr(TAG_KEYWORD, "", b"custom_max_200x500mm"));
    for (name, width, lo, hi) in [("media-size-supported", 5_000_i32, 7_500_i32, 12_000_i32), ("", 20_000, 30_000, 50_000)] {
        printer.extend(attr(0x34, name, &[]));
        printer.extend(attr(0x4a, "", b"x-dimension"));
        printer.extend(attr(0x21, "", &width.to_be_bytes()));
        printer.extend(attr(0x4a, "", b"y-dimension"));
        printer.extend(attr(0x33, "", &[lo.to_be_bytes(), hi.to_be_bytes()].concat()));
        printer.extend(attr(0x37, "", &[]));
    }
    let fake = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0, &[&printer]))]).unwrap();
    let catalog = ipp::media_catalog_at(fake.endpoint(), &Destination { name: "Rolls".into(), is_class: false }).unwrap();
    fake.stop();
    assert_eq!(catalog.custom_ranges.len(), 2);
    let pt = |hundredths_mm: i32| (f64::from(hundredths_mm) / 100.0) * 72.0 / 25.4;
    for (width, length, accepted) in [(5000, 9000, true), (20000, 38000, true), (5000, 38000, false), (10000, 9000, false)] {
        assert_eq!(catalog.custom_media(pt(width), pt(length)).is_some(), accepted);
    }
}

/// One attribute, framed the way the client frames them, so `has` finds it in a request.
fn attr(tag: u8, name: &str, value: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend((name.len() as u16).to_be_bytes());
    out.extend(name.as_bytes());
    out.extend((value.len() as u16).to_be_bytes());
    out.extend(value);
    out
}

fn has(bytes: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && bytes.windows(needle.len()).any(|w| w == needle)
}

/// The IPP part of a recorded request: everything after the HTTP head.
fn ipp_body(request: &[u8]) -> Option<&[u8]> {
    let at = request.windows(4).position(|w| w == b"\r\n\r\n")?;
    request.get(at + 4..)
}

fn entry(name: &str, default: bool) -> spool::Printer {
    spool::Printer { description: String::new(), name: name.into(), default, two_sided: None }
}

#[trial]
fn discovery_finds_queues_and_the_default_over_a_unix_socket() {
    let fake = FakeCups::on_unix(vec![
        http_reply(&ipp_reply(
            0x0000,
            &[
                &group(0x01),
                &printer_name("Office_Laser"),
                &group(0x04),
                &printer_name("Office_Laser"),
                &group(0x04),
                &printer_name("Label_Writer"),
                &group(0x04),
                &printer_name("Office_Laser"),
            ],
        )),
        http_reply(&ipp_reply(0x0000, &[&group(0x01), &group(0x04), &printer_name("Office_Laser")])),
    ])
    .unwrap();
    let printers = ipp::printers_at(fake.endpoint()).unwrap();
    assert_eq!(printers, [entry("Office_Laser", true), entry("Label_Writer", false)], "each queue once, the default marked");
    let taken = fake.request().unwrap();
    let queues = ipp_body(&taken).unwrap();
    assert_eq!(&queues[..4], &[1, 1, 0x40, 0x02], "IPP 1.1, CUPS-Get-Printers");
    assert!(has(queues, b"ipp://localhost/"));
    assert!(has(queues, &attr(0x44, "requested-attributes", b"printer-name")));
    assert!(has(queues, b"printer-is-accepting-jobs"), "only the attributes the dialog needs are asked for");
    let taken = fake.request().unwrap();
    let default = ipp_body(&taken).unwrap();
    assert_eq!(&default[..4], &[1, 1, 0x40, 0x01], "CUPS-Get-Default");
}

#[trial]
fn a_print_job_carries_the_pdf_and_the_options() {
    let pdf: Vec<u8> = b"%PDF-1.7 fake print job\n".iter().copied().cycle().take(1 << 20).collect();
    let job = spool::Job {
        printer: Some("Office".into()),
        copies: 2,
        collate: false,
        duplex: Some(spool::Duplex::LongEdge),
        grayscale: true,
        scaling: spool::Scaling::ShrinkToFit,
        title: "memo.pdf".into(),
        ..Job::default()
    };
    let fake = FakeCups::on_tcp(vec![http_reply(&ipp_reply(
        0x0000,
        &[&group(0x01), &group(0x02), &attr(0x21, "job-id", &12u32.to_be_bytes()), &attr(0x23, "job-state", &[3u8])],
    ))])
    .unwrap();
    let message = ipp::print_job_at(fake.endpoint(), &pdf, &job).unwrap();
    assert_eq!(message, "request id is Office-12", "the same message lp prints");
    let taken = fake.request().unwrap();
    let request = ipp_body(&taken).unwrap();
    assert_eq!(&request[..4], &[1, 1, 0x00, 0x02], "IPP 1.1, Print-Job");
    assert!(has(request, b"ipp://localhost/printers/Office"));
    let mut copies = group(0x02);
    copies.extend(attr(0x21, "copies", &2u32.to_be_bytes()));
    assert!(has(request, &copies), "copies are a job attribute");
    assert!(has(request, &attr(0x22, "collate", &[0])));
    assert!(has(request, &attr(0x44, "sides", b"two-sided-long-edge")));
    assert!(has(request, &attr(0x44, "print-color-mode", b"monochrome")));
    assert!(has(request, &attr(0x44, "print-scaling", b"auto-fit")));
    assert!(has(request, &attr(0x49, "document-format", b"application/pdf")));
    assert!(has(request, &attr(0x42, "job-name", b"memo.pdf")));
    assert!(request.ends_with(&pdf), "the whole job is the document data");
}

#[trial]
fn the_default_printer_is_used_when_the_job_has_none() {
    let fake = FakeCups::on_tcp(vec![
        http_reply(&ipp_reply(0x0000, &[&group(0x01), &group(0x04), &printer_name("Office")])),
        http_reply(&ipp_reply(0x0000, &[&group(0x01), &group(0x02), &attr(0x21, "job-id", &7u32.to_be_bytes())])),
    ])
    .unwrap();
    let message = ipp::print_job_at(fake.endpoint(), b"%PDF-1.7\n", &Job::default()).unwrap();
    assert_eq!(message, "request id is Office-7");
    let default = fake.request().unwrap();
    assert_eq!(&ipp_body(&default).unwrap()[..4], &[1, 1, 0x40, 0x01], "the default comes from CUPS-Get-Default");
    let taken = fake.request().unwrap();
    assert!(has(ipp_body(&taken).unwrap(), b"ipp://localhost/printers/Office"), "the resolved default is the target");
}

#[trial]
fn a_default_outside_the_queue_list_still_gets_its_marker() {
    let fake = FakeCups::on_unix(vec![
        http_reply(&ipp_reply(0x0000, &[&group(0x01), &group(0x04), &printer_name("Office_Laser")])),
        http_reply(&ipp_reply(0x0000, &[&group(0x01), &group(0x04), &printer_name("Label_Writer")])),
    ])
    .unwrap();
    let printers = ipp::printers_at(fake.endpoint()).unwrap();
    assert_eq!(
        printers,
        [entry("Office_Laser", false), entry("Label_Writer", true)],
        "the default joins the list, so the dialog has a selection to restore"
    );
}

#[trial]
fn no_default_printer_is_an_error_when_the_job_names_none() {
    let fake = FakeCups::on_unix(vec![http_reply(&ipp_reply(0x0000, &[&group(0x01)]))]).unwrap();
    let err = ipp::print_job_at(fake.endpoint(), b"%PDF-1.7\n", &Job::default()).unwrap_err();
    assert!(err.to_string().contains("no default printer"), "{err}");
}

#[trial]
fn a_printer_name_that_cannot_be_a_uri_path_is_refused() {
    let fake = FakeCups::on_tcp(vec![]).unwrap();
    let mut long = "x".repeat(257);
    long.push('y');
    for name in ["Office (east)", "../../admin", "", "a b", "Brother/HL", "Копир", long.as_str()] {
        let job = spool::Job { printer: Some(name.into()), ..Job::default() };
        assert_eq!(
            ipp::print_job_at(fake.endpoint(), b"pdf", &job),
            Err(spool::Error::Spool(format!("not a printer name: {name}"))),
            "{name:?} cannot go in the printer URI's path"
        );
    }
}

#[trial]
fn an_ipp_refusal_is_an_error_that_names_the_problem() {
    let fake = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0x0506, &[&group(0x01)]))]).unwrap();
    let job = spool::Job { printer: Some("Office".into()), ..Job::default() };
    assert_eq!(
        ipp::print_job_at(fake.endpoint(), b"%PDF-1.7\n", &job),
        Err(spool::Error::Spool("the print server refused the request (the printer is not accepting jobs)".into()))
    );
}

#[trial]
fn malformed_replies_are_errors_never_a_panic() {
    let bodies: Vec<(&str, Vec<u8>)> = vec![
        // Shorter than an IPP header.
        ("shorter than an IPP header", vec![1, 1, 0]),
        // A reply that ends inside an attribute: the name is announced, the value never comes.
        ("cut inside an attribute", vec![1, 1, 0, 0, 0, 0, 0, 1, 0x04, 0x42, 0x00, 0x20, b'p']),
        // A value tag the registry does not know.
        ("unknown value tag", vec![1, 1, 0, 0, 0, 0, 0, 1, 0x04, 0xFF, 0x00, 0x00, 0x00, 0x00]),
        // A collection, which the attributes asked for never are.
        ("collection", vec![1, 1, 0, 0, 0, 0, 0, 1, 0x04, 0x34, 0x00, 0x00, 0x00, 0x00]),
        // A group tag that is no delimiter in the registry.
        ("reserved delimiter", vec![1, 1, 0, 0, 0, 0, 0, 1, 0x06]),
        // A length within the cap that runs past the reply, and one past the cap.
        ("length past the reply", vec![1, 1, 0, 0, 0, 0, 0, 1, 0x04, 0x42, 0x00, 0xFE, b'p']),
        ("length past the cap", vec![1, 1, 0, 0, 0, 0, 0, 1, 0x04, 0x42, 0xFF, 0xFF, b'p']),
        // No end of attributes before the body runs out.
        ("no end of attributes", vec![1, 1, 0, 0, 0, 0, 0, 1, 0x04, 0x42, 0x00, 0x01, b'x']),
    ];
    for (why, body) in bodies {
        let fake = FakeCups::on_unix(vec![http_reply(&body)]).unwrap();
        let result = ipp::printers_at(fake.endpoint());
        assert!(result.is_err(), "{why}: the reply must be an error, not a panic or a success");
    }
}

#[trial]
fn http_replies_that_cannot_carry_an_answer_are_refused() {
    let replies: Vec<(&str, Vec<u8>)> = vec![
        ("requires authentication", b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n".to_vec()),
        ("demands a TLS upgrade", b"HTTP/1.1 426 Upgrade Required\r\nContent-Length: 0\r\n\r\n".to_vec()),
        ("chunked", b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n25\r\nthe body is chunked\r\n0\r\n\r\n".to_vec()),
        ("no Content-Length", b"HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\n\r\n".to_vec()),
        ("Content-Length past the cap", b"HTTP/1.1 200 OK\r\nContent-Length: 99999999\r\n\r\n".to_vec()),
        ("unreadable status line", b"not HTTP at all\r\n\r\n".to_vec()),
    ];
    for (why, reply) in replies {
        let fake = FakeCups::on_unix(vec![reply]).unwrap();
        let result = ipp::post(&[fake.server], "/", b"ignored", TIMEOUT, true);
        assert!(result.is_err(), "{why}: the reply must be an error, not a panic or a success");
    }
    // A server that takes the request and hangs up.
    let fake = FakeCups::on_unix(vec![]).unwrap();
    assert!(ipp::post(&[fake.server], "/", b"ignored", TIMEOUT, true).is_err(), "a hang-up is an error");
}

#[trial]
fn a_server_that_answers_is_reachable_and_silence_is_not() {
    let fake = FakeCups::on_unix(vec![]).unwrap();
    assert!(ipp::reachable(&fake.server), "a unix socket that accepts connections is reachable");
    let fake = FakeCups::on_tcp(vec![]).unwrap();
    assert!(ipp::reachable(&fake.server), "a loopback port that accepts connections is reachable");
    let absent = Server::Unix("/nonexistent/craft-print-test.sock".into());
    assert!(!ipp::reachable(&absent), "a socket nothing listens on is not reachable");
    let addr = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };
    assert!(!ipp::reachable(&Server::Tcp(addr)), "a port nothing listens on is not reachable");
}

#[trial]
fn chunked_reply_is_bounded_and_rejects_ambiguous_framing() {
    let good = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
    assert_eq!(super::read_reply(&mut &good[..]).unwrap(), b"abcde");
    for bad in [
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 0\r\n\r\n0\r\n\r\n".as_slice(),
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n100001\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\na",
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nContent-Length: 0\r\n\r\n",
    ] {
        assert!(super::read_reply(&mut &bad[..]).is_err());
    }
}

#[trial]
fn explicit_server_rejects_header_injection_and_malformed_port() {
    for value in ["host\r\nInjected: yes", "host:0", "host:99999", "http://host", "user@host", ""] {
        assert!(Server::parse(value).is_err(), "{value:?}");
    }
    assert_eq!(Server::parse("[::1]:631").unwrap().authority(), "[::1]:631");
    assert_eq!(Server::parse("print.example:8631").unwrap().authority(), "print.example:8631");
}

#[trial]
fn class_submission_preserves_authority_user_and_numeric_job_id() {
    let fake = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0, &[&group(2), &attr(0x21, "job-id", &42u32.to_be_bytes())]))]).unwrap();
    let destination = super::Destination { name: "Studio".into(), is_class: true };
    assert_eq!(super::submit_as_at(fake.endpoint(), &destination, b"pdf", &Job::default(), "artist").unwrap(), 42);
    let request = fake.request().unwrap();
    assert!(has(&request, b"POST /classes/Studio HTTP/1.1"));
    assert!(has(&request, format!("Host: {}", fake.server.authority()).as_bytes()));
    assert!(has(ipp_body(&request).unwrap(), format!("ipp://{}/classes/Studio", fake.server.authority()).as_bytes()));
    assert!(has(ipp_body(&request).unwrap(), &attr(0x42, "requesting-user-name", b"artist")));
}

#[trial]
fn uncertain_submission_never_tries_the_second_endpoint() {
    let first = FakeCups::on_tcp(vec![]).unwrap();
    let second = FakeCups::on_tcp(vec![]).unwrap();
    let destination = super::Destination { name: "Studio".into(), is_class: false };
    let result = super::submit_with_receipt_at(&[first.server.clone(), second.server.clone()], &destination, b"pdf", &Job::default(), "artist");
    assert!(matches!(result, Err(Failure::OutcomeUnknown { receipt: None, .. })));
    let _ = first.request().unwrap();
    // Every connection the client made has been served once the second server stops.
    assert!(matches!(second.stop().try_recv(), Err(mpsc::TryRecvError::Disconnected)), "the second endpoint got no request");
}

#[trial]
fn ipp_keeps_the_job_id_and_native_status_when_the_reply_disagrees() {
    let first = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0x0500, &[&group(2), &attr(0x21, "job-id", &42u32.to_be_bytes())]))]).unwrap();
    let second = FakeCups::on_tcp(vec![]).unwrap();
    let destination = super::Destination { name: "Studio".into(), is_class: false };
    let result = super::submit_with_receipt_at(&[first.server.clone(), second.server.clone()], &destination, b"pdf", &Job::default(), "artist");
    assert!(matches!(
        result,
        Err(Failure::OutcomeUnknown { status: Some(NativeStatus::Ipp(0x0500)), receipt: Some(Receipt { job_id: Some(JobId::Ipp(42)), .. }), .. })
    ));
    let _ = first.request().unwrap();
    assert!(matches!(second.stop().try_recv(), Err(mpsc::TryRecvError::Disconnected)));
}

#[trial]
fn ipp_distinguishes_scheduler_refusal_from_acceptance_without_an_id() {
    let destination = super::Destination { name: "Studio".into(), is_class: false };
    let refused = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0x0406, &[&group(1)]))]).unwrap();
    assert!(matches!(
        super::submit_with_receipt_at(refused.endpoint(), &destination, b"pdf", &Job::default(), "artist"),
        Err(Failure::NotSubmitted { status: Some(NativeStatus::Ipp(0x0406)), .. })
    ));
    let accepted = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0, &[&group(1)]))]).unwrap();
    assert!(matches!(
        super::submit_with_receipt_at(accepted.endpoint(), &destination, b"pdf", &Job::default(), "artist"),
        Ok(Receipt { job_id: None, status: Some(NativeStatus::Ipp(0)), .. })
    ));
}

#[trial]
fn direct_cups_cannot_silently_discard_secure_print_requirements() {
    let server = FakeCups::on_tcp(vec![]).unwrap();
    let destination = super::Destination { name: "Studio".into(), is_class: false };
    for (choice, value) in [
        ("job-password", "private choice"),
        ("job-hold-until", "private choice"),
        ("SecurePrint", "private choice"),
        ("JobPIN", "private choice"),
        ("JobType", "SecurePrint"),
    ] {
        let job = Job { options: vec![(choice.into(), value.into())], ..Job::default() };
        let result = super::submit_with_receipt_at(server.endpoint(), &destination, b"pdf", &job, "artist").unwrap_err();
        assert!(matches!(result, Failure::NotSubmitted { .. }));
        assert!(!result.to_string().contains("private choice"));
    }
    assert!(matches!(server.stop().try_recv(), Err(mpsc::TryRecvError::Disconnected)));
}

#[trial]
fn queue_metadata_stays_with_its_printer_group() {
    let bytes = ipp_reply(
        0,
        &[
            &group(4),
            &attr(0x41, "printer-info", b"Studio printer"),
            &printer_name("First"),
            &attr(0x23, "printer-state", &5u32.to_be_bytes()),
            &attr(0x22, "printer-is-accepting-jobs", &[0]),
            &group(4),
            &printer_name("Second"),
        ],
    );
    let reply = super::parse_reply(&bytes).unwrap();
    assert_eq!(reply.queues.len(), 2);
    assert_eq!(reply.queues[0].info, "Studio printer");
    assert_eq!(reply.queues[0].state, 5);
    assert!(!reply.queues[0].accepting_jobs);
    assert!(reply.queues[1].info.is_empty());
    assert!(reply.queues[1].accepting_jobs);
}

#[trial]
fn reply_identity_and_metadata_request_are_checked() {
    let request = super::discovery_request(0x4002);
    assert!(has(&request, b"printer-info"));
    let mut reply = vec![1, 1, 0, 0];
    reply.extend_from_slice(&request[4..8]);
    reply.push(3);
    assert!(super::validate_reply_identity(&request, &reply).is_ok());
    reply[7] ^= 1;
    assert!(super::validate_reply_identity(&request, &reply).is_err());
    reply[4..8].copy_from_slice(&request[4..8]);
    reply[0] = 9;
    assert!(super::validate_reply_identity(&request, &reply).is_err());
}

/// A peer that trickles: each read gives one byte and each write takes one, and each takes 20 ms
/// on the clock `now` holds. It records every timeout it is given.
struct Trickle<'a> {
    now: &'a Cell<Instant>,
    timeouts: RefCell<Vec<Duration>>,
}

impl Trickle<'_> {
    fn step(&self) -> usize {
        self.now.set(self.now.get() + Duration::from_millis(20));
        1
    }
}

impl Read for Trickle<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let Some(first) = buf.first_mut() else { return Ok(0) };
        *first = b'x';
        Ok(self.step())
    }
}

impl Write for Trickle<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.is_empty() { Ok(0) } else { Ok(self.step()) }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl super::Connection for Trickle<'_> {
    fn set_timeouts(&self, timeout: Duration) -> std::io::Result<()> {
        self.timeouts.borrow_mut().push(timeout);
        Ok(())
    }
}

#[trial]
fn slow_reply_cannot_reset_the_absolute_deadline() {
    let start = Instant::now();
    let now = Cell::new(start);
    let mut peer = Trickle { now: &now, timeouts: RefCell::default() };
    let mut reader = super::DeadlineReader { stream: &mut peer, end: start + Duration::from_millis(80), now: &|| now.get() };
    let mut bytes = [0; 20];
    let error = reader.read_exact(&mut bytes).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut, "trickle reads must not extend the absolute deadline");
    assert_eq!(*peer.timeouts.borrow(), [80, 60, 40, 20].map(Duration::from_millis), "each read gets only the time left");
}

#[trial]
fn blocked_upload_obeys_the_same_absolute_deadline() {
    let start = Instant::now();
    let now = Cell::new(start);
    let mut peer = Trickle { now: &now, timeouts: RefCell::default() };
    let mut writer = super::DeadlineReader { stream: &mut peer, end: start + Duration::from_millis(80), now: &|| now.get() };
    let chunk = [0u8; 64 * 1024];
    let mut timed_out = false;
    // A peer that never drains cannot turn each partial write into a fresh timeout budget.
    for _ in 0..512 {
        if writer.write_all(&chunk).is_err() {
            timed_out = true;
            break;
        }
    }
    assert!(timed_out, "blocked upload must terminate without a reader");
    assert_eq!(*peer.timeouts.borrow(), [80, 60, 40, 20].map(Duration::from_millis), "each partial write gets only the time left");
}

#[trial]
fn recorded_request_body_requires_complete_http_headers() {
    assert!(ipp_body(b"POST / HTTP/1.1\r\n").is_none());
    assert_eq!(ipp_body(b"POST / HTTP/1.1\r\n\r\nbody"), Some(b"body".as_slice()));
}

#[trial]
fn named_destinations_encode_one_path_segment_on_both_wire_fields() {
    for is_class in [false, true] {
        let fake = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0, &[&group(2), &attr(0x21, "job-id", &42u32.to_be_bytes())]))]).unwrap();
        let destination = super::Destination { name: "Office café%20?#".into(), is_class };
        assert_eq!(super::submit_as_at(fake.endpoint(), &destination, b"pdf", &Job::default(), "artist").unwrap(), 42);
        let kind = if is_class { "classes" } else { "printers" };
        let path = format!("/{kind}/Office%20caf%C3%A9%2520%3F%23");
        let request = fake.request().unwrap();
        assert!(has(&request, format!("POST {path} HTTP/1.1").as_bytes()));
        assert!(has(ipp_body(&request).unwrap(), format!("ipp://{}{path}", fake.server.authority()).as_bytes()));
    }
}

#[trial]
fn destination_path_rejects_routing_syntax_before_connecting() {
    for name in ["", ".", "..", "../admin", "a/b", "a\\b", "a\r\nb", "a\0b"] {
        let destination = super::Destination { name: name.into(), is_class: false };
        assert!(super::destination_path(&destination).is_err(), "{name:?}");
    }
    let destination = super::Destination { name: "x".repeat(257), is_class: false };
    assert!(super::destination_path(&destination).is_err());
}

#[trial]
fn separate_queue_query_preserves_optional_discovery_errors() {
    let fake = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0x0403, &[&group(1)]))]).unwrap();
    assert!(super::queues_at(fake.endpoint(), true).is_err(), "authorization refusal is not an empty class list");
    let fake = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0x0501, &[&group(1)]))]).unwrap();
    assert!(super::queues_at(fake.endpoint(), true).unwrap().is_empty(), "unsupported class operation is absent");
    let fake = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0, &[&group(1), &group(4), &printer_name("Pool")]))]).unwrap();
    let queues = super::queues_at(fake.endpoint(), true).unwrap();
    assert_eq!(queues.len(), 1);
    assert!(queues[0].is_class);
    assert!(!queues[0].is_default, "default resolution is caller-owned for this API");
    let request = fake.request().unwrap();
    assert_eq!(&ipp_body(&request).unwrap()[..4], &[1, 1, 0x40, 0x05]);
}

#[trial]
fn ipv6_endpoint_keeps_scope_for_resolution_and_escapes_wire_authority() {
    assert_eq!(Server::parse("[::1]").unwrap().authority(), "[::1]:631");
    assert_eq!(Server::parse("::1").unwrap().authority(), "[::1]:631");
    let scoped = Server::parse("[fe80::1%en0]:8631").unwrap();
    assert!(matches!(&scoped, Server::Named(host, 8631) if host == "fe80::1%en0"));
    assert_eq!(scoped.authority(), "[fe80::1%25en0]:8631");
    assert_eq!(Server::parse("fe80::1%en0:8631").unwrap().authority(), scoped.authority());
    assert_eq!(Server::parse("fe80::1%en0").unwrap().authority(), "[fe80::1%25en0]:631");
    assert!(Server::parse("[host]:631").is_err());
    assert_eq!(super::connect(&Server::Named("/invalid".into(), 631)).err().unwrap().kind(), std::io::ErrorKind::InvalidInput);
    for bad in ["[::1]junk", "[::1]:0", "[::1]:abc", "[fe80::1%]:631", "[fe80::1%x%y]:631", "host%zone"] {
        assert!(Server::parse(bad).is_err(), "{bad}");
    }
}

#[trial]
fn long_printer_descriptions_are_not_limited_like_queue_names() {
    let description = "Studio ".repeat(200);
    let body = ipp_reply(0, &[&group(1), &group(4), &printer_name("Studio"), &attr(0x41, "printer-info", description.as_bytes())]);
    let parsed = super::parse_reply(&body).unwrap();
    assert_eq!(parsed.queues[0].info, description);
}

#[trial]
fn destination_limit_is_explicit_and_never_silently_truncates() {
    let mut body = vec![1, 1, 0, 0, 0, 0, 0, 1];
    for index in 0..super::MAX_PRINTERS {
        body.push(4);
        body.extend(printer_name(&format!("Printer{index}")));
    }
    body.push(3);
    assert_eq!(super::parse_reply(&body).unwrap().queues.len(), super::MAX_PRINTERS);
    assert_eq!(body.pop(), Some(3));
    body.push(4);
    body.extend(printer_name("OneTooMany"));
    body.push(3);
    assert!(super::parse_reply(&body).err().unwrap().to_string().contains("too many CUPS destinations"));
}

#[trial]
fn closed_unix_peer_keeps_its_buffered_reply_readable_with_a_deadline() {
    let (client, mut peer) = std::os::unix::net::UnixStream::pair().unwrap();
    let body = ipp_reply(0, &[&group(1), &group(4), &printer_name("Studio")]);
    peer.write_all(&http_reply(&body)).unwrap();
    drop(peer);
    let mut stream = super::Stream::Unix(client);
    let start = Instant::now();
    let mut reader = super::DeadlineReader { stream: &mut stream, end: start + Duration::from_secs(1), now: &|| start };
    assert_eq!(super::read_reply(&mut reader).unwrap(), body);
    let mut byte = [0];
    assert_eq!(reader.read(&mut byte).unwrap(), 0);
    reader.end = start;
    assert_eq!(reader.read(&mut byte).unwrap_err().kind(), std::io::ErrorKind::TimedOut);
}

/// The read waits on the socket for the time left, then fails: the deadline is the socket's
/// timeout, never a blocking read.
#[trial]
fn stalled_unix_peer_still_fails_within_the_absolute_read_deadline() {
    let (client, _peer) = std::os::unix::net::UnixStream::pair().unwrap();
    let start = Instant::now();
    let mut stream = super::Stream::Unix(client);
    let mut reader = super::DeadlineReader { stream: &mut stream, end: start + Duration::from_millis(80), now: &|| start };
    let mut byte = [0];
    let error = reader.read(&mut byte).unwrap_err();
    assert!(matches!(error.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock));
    let super::Stream::Unix(client) = &stream else { panic!("the stream is the unix socket") };
    assert_eq!(client.read_timeout().unwrap(), Some(Duration::from_millis(80)), "the socket waits only for the time left");
}

#[test]
fn fleet_discovery_opt_in_preserves_all_257_queues_and_default_limit() {
    let mut body = vec![1, 1, 0, 0, 0, 0, 0, 1];
    for index in 0..257 {
        body.push(4);
        body.extend(printer_name(&format!("Printer{index}")));
    }
    body.push(3);
    assert!(parse_reply(&body).is_err());
    assert_eq!(parse_reply_with_limit(&body, 257).unwrap().queues.len(), 257);
    assert!(parse_reply_with_limit(&body, 256).is_err());
    for is_class in [false, true] {
        let server = FakeCups::on_tcp(vec![http_reply(&body)]).unwrap();
        let queues = queues_at_with_limit(server.endpoint(), is_class, 257).unwrap();
        assert_eq!(queues.len(), 257);
        assert_eq!(queues[256].name, "Printer256");
        assert!(queues.iter().all(|q| q.is_class == is_class));
        let request = server.request().unwrap();
        assert!(has(&request, b"requested-attributes"));
    }
}

#[test]
fn fleet_discovery_keeps_absolute_resource_limits() {
    for limit in [0, MAX_DISCOVERY_QUEUES + 1, usize::MAX] {
        assert!(queues_at_with_limit(&[], false, limit).is_err());
    }
    assert!(parse_reply_with_limit(&vec![0; MAX_BODY + 1], MAX_DISCOVERY_QUEUES).is_err());
    let mut body = vec![1, 1, 0, 0, 0, 0, 0, 1, 4];
    body.extend(attr(0x42, &"x".repeat(MAX_NAME + 1), b"value"));
    body.push(3);
    assert!(parse_reply_with_limit(&body, MAX_DISCOVERY_QUEUES).is_err());
}

fn stapled_job() -> Job {
    Job { finishing: crate::finishing::Finishing { staple: Some(crate::finishing::Staple::TopLeft), ..Default::default() }, ..Job::default() }
}

#[trial]
fn an_accepted_job_with_substituted_finishing_is_not_success_and_is_not_resent() {
    let destination = super::Destination { name: "Studio".into(), is_class: false };
    for status in [0x0001u16, 0x0002] {
        let server =
            FakeCups::on_tcp(vec![http_reply(&ipp_reply(status, &[&group(1), &group(2), &attr(0x21, "job-id", &9u32.to_be_bytes())]))]).unwrap();
        let result = super::submit_with_receipt_at(server.endpoint(), &destination, b"pdf", &stapled_job(), "artist");
        assert!(
            matches!(
                result,
                Err(Failure::OutcomeUnknown { status: Some(NativeStatus::Ipp(s)), receipt: Some(Receipt { job_id: Some(JobId::Ipp(9)), .. }), .. }) if s == status
            ),
            "accepted-but-changed is not NotSubmitted and carries the job id"
        );
        let _ = server.request().unwrap();
    }
    // The same status for a job that asked for no finishing stays a success.
    let server = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0x0001, &[&group(1), &group(2), &attr(0x21, "job-id", &9u32.to_be_bytes())]))]).unwrap();
    assert!(super::submit_with_receipt_at(server.endpoint(), &destination, b"pdf", &Job::default(), "artist").is_ok());
}

#[trial]
fn a_server_that_refuses_unsupported_finishing_leaves_the_job_not_submitted() {
    let destination = super::Destination { name: "Studio".into(), is_class: false };
    let server = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0x040B, &[&group(1)]))]).unwrap();
    let result = super::submit_with_receipt_at(server.endpoint(), &destination, b"pdf", &stapled_job(), "artist");
    assert!(matches!(result, Err(Failure::NotSubmitted { status: Some(NativeStatus::Ipp(0x040B)), .. })));
}

#[trial]
fn the_simple_print_path_does_not_report_substituted_finishing_as_success() {
    let server = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0x0001, &[&group(1), &group(2), &attr(0x21, "job-id", &4u32.to_be_bytes())]))]).unwrap();
    let job = Job { printer: Some("Office".into()), ..stapled_job() };
    let error = ipp::print_job_at(server.endpoint(), b"pdf", &job).unwrap_err();
    assert!(error.may_be_queued(), "accepted but not as asked is not an unsent job: {error:?}");
    let message = error.to_string();
    assert!(message.contains("Office-4") && message.contains("do not send it again"), "{message}");
}

#[trial]
fn a_refusal_stays_unqueued_so_the_caller_may_correct_and_retry() {
    let server = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0x040B, &[&group(1)]))]).unwrap();
    let job = Job { printer: Some("Office".into()), ..stapled_job() };
    assert!(!ipp::print_job_at(server.endpoint(), b"pdf", &job).unwrap_err().may_be_queued());
}

#[trial]
fn the_destination_api_keeps_substituted_finishing_distinct_from_not_submitted() {
    let destination = super::Destination { name: "Studio".into(), is_class: false };
    let server = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0x0001, &[&group(1), &group(2), &attr(0x21, "job-id", &9u32.to_be_bytes())]))]).unwrap();
    let error = super::submit_as_at(server.endpoint(), &destination, b"pdf", &stapled_job(), "artist").unwrap_err();
    assert!(matches!(error, spool::Error::Queued(_)), "{error:?}");
}

#[trial]
fn the_simple_print_path_never_sends_twice_after_an_accepted_but_unreadable_reply() {
    let job = Job { printer: Some("Office".into()), ..Job::default() };
    // The server takes the request, then hangs up with no reply.
    let hangup = FakeCups::on_tcp(vec![]).unwrap();
    let error = ipp::print_job_at(hangup.endpoint(), b"pdf", &job).unwrap_err();
    assert!(error.may_be_queued(), "a hang-up after the request was sent may have queued it: {error:?}");
    let _ = hangup.request().unwrap();
    assert!(hangup.stop().try_recv().is_err(), "exactly one submission reached the server");
    // The server takes the request, then answers with something that is not an IPP reply.
    let garbage = FakeCups::on_tcp(vec![http_reply(b"not ipp")]).unwrap();
    let error = ipp::print_job_at(garbage.endpoint(), b"pdf", &job).unwrap_err();
    assert!(error.may_be_queued(), "an unparsable reply may follow an accepted job: {error:?}");
    let _ = garbage.request().unwrap();
    assert!(garbage.stop().try_recv().is_err(), "exactly one submission reached the server");
}

#[trial]
fn the_simple_print_path_treats_a_declined_reply_naming_a_job_as_queued() {
    let server = FakeCups::on_tcp(vec![http_reply(&ipp_reply(0x0400, &[&group(1), &group(2), &attr(0x21, "job-id", &5u32.to_be_bytes())]))]).unwrap();
    let job = Job { printer: Some("Office".into()), ..Job::default() };
    assert!(ipp::print_job_at(server.endpoint(), b"pdf", &job).unwrap_err().may_be_queued());
}
