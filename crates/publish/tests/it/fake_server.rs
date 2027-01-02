//! The real HTTP transport (ureq) against a local fake YouTube upload server: a whole upload in
//! chunks, a connection cut in the middle of a chunk, a 503 with `Retry-After`, an upload
//! resumed by a new uploader from the saved session (as after an app restart), and progress and
//! cancel while a chunk goes out.

use craft_publish::youtube::{CHUNK_UNIT, UploadSession, Uploader, VideoMetadata};
use craft_publish::{Control, PublishError, http::UreqTransport};
use craft_testkit::port::ReservedPort;
use log::{LevelFilter, Log, Metadata, Record};
use std::cell::Cell;
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

const TOKEN: &str = "ya29.fake";
const VIDEO_ID: &str = "fakeVideo_1";

/// What the fake server has and what it should do wrong.
#[derive(Default)]
struct Server {
    total: usize,
    received: Vec<u8>,
    /// One line per request: `POST`, `PUT */<total> len=0`, `PUT <first>-<last>/<total>`.
    log: Vec<String>,
    chunks: usize,
    /// Read only half of this chunk (1-based) and close the connection without an answer.
    cut_chunk: Option<usize>,
    /// Answer this chunk (1-based) with `503 Retry-After: 1`.
    busy_chunk: Option<usize>,
    authorized: bool,
    /// The `User-Agent` of the last request.
    user_agent: Option<String>,
}

struct Fake {
    url: String,
    state: Arc<Mutex<Server>>,
}

impl Fake {
    fn start(server: Server) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(server));
        let shared = state.clone();
        let session = format!("{base}/upload/youtube/v3/videos?uploadType=resumable&upload_id=fake");
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut server = shared.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = handle(stream, &mut server, &session);
            }
        });
        Self { url: format!("{base}/upload/youtube/v3/videos"), state }
    }

    fn with<T>(&self, f: impl FnOnce(&Server) -> T) -> T {
        f(&self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[expect(clippy::disallowed_methods, reason = "a test server that starts no child process")]
fn handle(stream: TcpStream, server: &mut Server, session: &str) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let method = line.split(' ').next().unwrap_or_default().to_string();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        reader.read_line(&mut h)?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let header = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    server.authorized = header("authorization").as_deref() == Some("Bearer ya29.fake");
    server.user_agent = header("user-agent");
    let len: usize = header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut out = stream;
    if method == "POST" {
        let mut body = vec![0; len];
        reader.read_exact(&mut body)?;
        server.total = header("x-upload-content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
        server.log.push("POST".into());
        return answer(&mut out, "200 OK", &[("Location", session)], "");
    }
    let range = header("content-range").unwrap_or_default();
    if range.starts_with("bytes */") {
        server.log.push(format!("PUT {} len={}", range.trim_start_matches("bytes "), header("content-length").unwrap_or_default()));
        return resume_incomplete(&mut out, server);
    }
    server.log.push(format!("PUT {}", range.trim_start_matches("bytes ")));
    server.chunks += 1;
    let first: usize = range.trim_start_matches("bytes ").split('-').next().and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
    if server.cut_chunk == Some(server.chunks) {
        let mut half = vec![0; len / 2];
        reader.read_exact(&mut half)?;
        if first == server.received.len() {
            server.received.extend_from_slice(&half);
        }
        return Ok(()); // the connection drops with no answer
    }
    let mut body = vec![0; len];
    reader.read_exact(&mut body)?;
    if server.busy_chunk == Some(server.chunks) {
        return answer(&mut out, "503 Service Unavailable", &[("Retry-After", "1")], "");
    }
    if first == server.received.len() {
        server.received.extend_from_slice(&body);
    }
    if server.received.len() == server.total {
        return answer(&mut out, "201 Created", &[("Content-Type", "application/json")], &format!(r#"{{"kind":"youtube#video","id":"{VIDEO_ID}"}}"#));
    }
    resume_incomplete(&mut out, server)
}

fn resume_incomplete(out: &mut TcpStream, server: &Server) -> std::io::Result<()> {
    match server.received.len() {
        0 => answer(out, "308 Resume Incomplete", &[], ""),
        n => answer(out, "308 Resume Incomplete", &[("Range", &format!("bytes=0-{}", n - 1))], ""),
    }
}

fn answer(out: &mut TcpStream, status: &str, headers: &[(&str, &str)], body: &str) -> std::io::Result<()> {
    let mut text = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
    for (k, v) in headers {
        text.push_str(&format!("{k}: {v}\r\n"));
    }
    text.push_str("\r\n");
    text.push_str(body);
    out.write_all(text.as_bytes())?;
    out.flush()
}

#[derive(Default)]
struct Recorder {
    waits: Vec<Duration>,
    progress: Vec<u64>,
    /// Cancel once this many bytes are reported.
    stop_at: Option<u64>,
}

impl Control for Recorder {
    fn progress(&mut self, sent: u64, _total: u64) -> bool {
        self.progress.push(sent);
        self.stop_at.is_none_or(|n| sent < n)
    }

    fn wait(&mut self, delay: Duration) -> bool {
        self.waits.push(delay);
        true
    }
}

fn video_file() -> Vec<u8> {
    (0..3 * CHUNK_UNIT as usize + 777).map(|i| (i * 7 % 256) as u8).collect()
}

fn meta() -> VideoMetadata {
    VideoMetadata::new("Fake upload")
}

#[test]
fn uploads_in_chunks_through_a_cut_connection_and_a_busy_server() {
    let fake = Fake::start(Server { cut_chunk: Some(2), busy_chunk: Some(4), ..Default::default() });
    let transport = UreqTransport::new("TestApp/1.0");
    let up = Uploader::new(&transport, TOKEN).with_upload_url(&fake.url).with_chunk_size(CHUNK_UNIT);
    let data = video_file();
    let total = data.len() as u64;
    let mut control = Recorder::default();
    let session = up.start(&meta(), total, "video/mp4", &mut control).unwrap();
    let video = up.upload(&session, &mut Cursor::new(data.clone()), &mut control).unwrap();
    assert_eq!(video.id, VIDEO_ID);
    fake.with(|s| {
        assert!(s.authorized);
        assert_eq!(s.received, data, "the server ends up with the exact file");
        let c = CHUNK_UNIT;
        let half = c + c / 2;
        assert_eq!(
            s.log,
            [
                "POST".to_string(),
                format!("PUT */{total} len=0"),
                format!("PUT 0-{}/{total}", c - 1),
                format!("PUT {c}-{}/{total}", 2 * c - 1),
                // cut after half the chunk: ask, then go on from what arrived
                format!("PUT */{total} len=0"),
                format!("PUT {half}-{}/{total}", half + c - 1),
                format!("PUT {}-{}/{total}", half + c, total - 1),
                // 503 Retry-After: 1, ask again, send the same bytes
                format!("PUT */{total} len=0"),
                format!("PUT {}-{}/{total}", half + c, total - 1),
            ]
        );
    });
    assert_eq!(control.waits, [Duration::from_secs(1), Duration::from_secs(1)], "backoff after the cut, Retry-After after the 503");
}

#[test]
fn a_saved_session_resumes_in_a_new_uploader() {
    let fake = Fake::start(Server::default());
    let transport = UreqTransport::new("TestApp/1.0");
    let data = video_file();
    let total = data.len() as u64;
    let up = Uploader::new(&transport, TOKEN).with_upload_url(&fake.url).with_chunk_size(CHUNK_UNIT);
    // The app quits after the first chunk: the cancel comes before the second.
    let mut first_run = Recorder { stop_at: Some(CHUNK_UNIT), ..Default::default() };
    let session = up.start(&meta(), total, "video/mp4", &mut first_run).unwrap();
    let saved = serde_json::to_string(&session).unwrap();
    assert!(matches!(up.upload(&session, &mut Cursor::new(data.clone()), &mut first_run), Err(PublishError::Cancelled)));
    assert_eq!(fake.with(|s| s.received.len() as u64), CHUNK_UNIT);

    let session: UploadSession = serde_json::from_str(&saved).unwrap();
    let transport = UreqTransport::new("TestApp/1.0");
    let up = Uploader::new(&transport, TOKEN).with_upload_url(&fake.url).with_chunk_size(CHUNK_UNIT);
    let mut second_run = Recorder::default();
    assert_eq!(up.upload(&session, &mut Cursor::new(data.clone()), &mut second_run).unwrap().id, VIDEO_ID);
    assert_eq!(second_run.progress.first(), Some(&CHUNK_UNIT), "starts after the chunk the server has");
    fake.with(|s| assert_eq!(s.received, data));
}

#[test]
fn progress_moves_while_one_chunk_goes_out() {
    let fake = Fake::start(Server::default());
    let transport = UreqTransport::new("TestApp/1.0");
    let up = Uploader::new(&transport, TOKEN).with_upload_url(&fake.url).with_chunk_size(4 * CHUNK_UNIT);
    let data = video_file();
    let total = data.len() as u64;
    let mut control = Recorder::default();
    let session = up.start(&meta(), total, "video/mp4", &mut control).unwrap();
    assert_eq!(up.upload(&session, &mut Cursor::new(data.clone()), &mut control).unwrap().id, VIDEO_ID);
    fake.with(|s| {
        assert_eq!(s.received, data);
        assert_eq!(s.chunks, 1, "the whole file in one chunk");
    });
    let p = &control.progress;
    assert_eq!((p.first(), p.last()), (Some(&0), Some(&total)));
    assert!(p.len() > 3, "reports in the middle of the chunk: {p:?}");
    assert!(p.windows(2).all(|w| w[0] < w[1]), "only goes up: {p:?}");
}

#[test]
fn cancel_stops_a_chunk_on_its_way() {
    let fake = Fake::start(Server::default());
    let transport = UreqTransport::new("TestApp/1.0");
    let up = Uploader::new(&transport, TOKEN).with_upload_url(&fake.url).with_chunk_size(4 * CHUNK_UNIT);
    let data = video_file();
    let total = data.len() as u64;
    let mut control = Recorder { stop_at: Some(1), ..Default::default() };
    let session = up.start(&meta(), total, "video/mp4", &mut control).unwrap();
    let e = up.upload(&session, &mut Cursor::new(data), &mut control).unwrap_err();
    assert!(matches!(e, PublishError::Cancelled), "{e:?}");
    assert!(control.progress.last().is_some_and(|&p| p > 0 && p < total), "{:?}", control.progress);
    assert!(control.waits.is_empty(), "a cancel is not retried");
    // The cancel can come before the server has even read the request line, so the chunk may or
    // may not be in its log; what matters is that no byte of it was kept and nothing followed it.
    fake.with(|s| {
        assert!(s.received.is_empty(), "the server never got the whole chunk");
        assert!(s.chunks <= 1, "{:?}", s.log);
    });
}

/// A `User-Agent` with characters no header can carry is sent without them instead of making the
/// HTTP client panic.
#[test]
fn an_app_name_no_header_can_carry_is_cleaned() {
    let fake = Fake::start(Server::default());
    let transport = UreqTransport::new("Test\r\nX-Injected: 1\u{7f}App/1.0 (é)");
    let up = Uploader::new(&transport, TOKEN).with_upload_url(&fake.url);
    let session = up.start(&meta(), 10, "video/mp4", &mut Recorder::default()).unwrap();
    assert!(session.uri.starts_with("http://127.0.0.1"));
    let sent = fake.with(|s| s.user_agent.clone()).unwrap();
    assert!(sent.starts_with("Test") && sent.contains("App/1.0"), "{sent}");
    assert!(sent.chars().all(|c| c.is_ascii_graphic() || c == ' '), "{sent:?}");
}

thread_local! {
    /// The one target the log records at every level for the test on this thread.
    static TRACED: Cell<Option<&'static str>> = const { Cell::new(None) };
}

struct OneTarget;

impl Log for OneTarget {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        TRACED.get() == Some(metadata.target())
    }

    fn log(&self, _: &Record<'_>) {}

    fn flush(&self) {}
}

/// An upload under way stops at once, with no waits and no request, and goes on when the log is
/// quiet again.
#[test]
fn nothing_is_sent_while_the_log_records_requests_or_addresses() {
    log::set_logger(&OneTarget).unwrap();
    log::set_max_level(LevelFilter::Trace);
    let fake = Fake::start(Server::default());
    let transport = UreqTransport::new("TestApp/1.0");
    let up = Uploader::new(&transport, TOKEN).with_upload_url(&fake.url).with_chunk_size(4 * CHUNK_UNIT);
    let data = video_file();
    let mut control = Recorder::default();
    let session = up.start(&meta(), data.len() as u64, "video/mp4", &mut control).unwrap();
    for target in ["ureq_proto::util", "ureq::util"] {
        TRACED.set(Some(target));
        let opened = up.start(&meta(), 10, "video/mp4", &mut control).unwrap_err();
        assert!(matches!(opened, PublishError::LogRecordsRequests), "{target}: {opened:?}");
        let sent = up.upload(&session, &mut Cursor::new(data.clone()), &mut control).unwrap_err();
        assert!(matches!(sent, PublishError::LogRecordsRequests), "{target}: {sent:?}");
    }
    // The log is turned up between the status query and the chunk.
    struct RaiseLog;
    impl Control for RaiseLog {
        fn progress(&mut self, _: u64, _: u64) -> bool {
            TRACED.set(Some("ureq_proto::util"));
            true
        }

        fn wait(&mut self, _: Duration) -> bool {
            panic!("a refusal is not retried");
        }
    }
    TRACED.set(None);
    let before = fake.with(|s| s.log.len());
    assert_eq!(before, 1, "only the first session was opened");
    let chunk = up.upload(&session, &mut Cursor::new(data.clone()), &mut RaiseLog).unwrap_err();
    assert!(matches!(chunk, PublishError::LogRecordsRequests), "{chunk:?}");
    assert_eq!(fake.with(|s| (s.log.len(), s.chunks)), (before + 1, 0), "the query and no chunk");
    assert!(control.waits.is_empty());

    TRACED.set(None);
    assert_eq!(up.upload(&session, &mut Cursor::new(data), &mut control).unwrap().id, VIDEO_ID);
}

#[test]
fn a_server_that_is_gone_is_a_network_error() {
    let closed = ReservedPort::new().unwrap();
    let url = format!("http://127.0.0.1:{}/upload/youtube/v3/videos", closed.port());
    let transport = UreqTransport::new("TestApp/1.0");
    let mut control = Recorder::default();
    let e = Uploader::new(&transport, TOKEN).with_upload_url(&url).with_max_failures(2).start(&meta(), 10, "video/mp4", &mut control).unwrap_err();
    assert!(matches!(e, PublishError::Network(_)), "{e:?}");
    assert_eq!(control.waits.len(), 2);
}
