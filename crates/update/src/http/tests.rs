//! Tests for the update HTTP client.

use super::*;
use craft_testkit::port::ReservedPort;
use craft_ui::testing::trial;

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

#[cfg(unix)]
#[trial]
fn a_named_pipe_has_no_checksum() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("download");
    std::fs::write(&path, "text").unwrap();
    let sum = sha256_file(&path).unwrap();
    assert!(matches_published(&path, &sum));
    std::fs::remove_file(&path).unwrap();
    assert!(!crate::paths::tests::with_pipe(&path, "text", || matches_published(&path, &sum)));
}

/// How the fake server answers one request.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Reply {
    /// The whole file.
    Full,
    /// Promise the whole file, send `n` bytes, hang up.
    DropAfter(usize),
    /// Honour `Range` with a 206.
    Ranged,
    /// The right length, wrong bytes.
    Corrupt,
    /// The whole body, already a gzip stream, announced as `Content-Encoding: gzip`.
    Gzipped,
    /// GitHub's answer when the quota is used up: 403 with no requests remaining.
    RateLimited,
    /// GitHub's answer for a repository that is missing or private: 404.
    NotFound,
}

/// Serves `body` over plain HTTP following `script`, one reply per connection; records the
/// `Range` header each request carried.
#[expect(clippy::disallowed_methods, reason = "a test server that starts no child process")]
pub(crate) fn serve(body: Vec<u8>, script: Vec<Reply>) -> (String, Arc<Mutex<Vec<Option<String>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/file.bin", listener.local_addr().unwrap());
    let ranges = Arc::new(Mutex::new(Vec::new()));
    let seen = ranges.clone();
    std::thread::spawn(move || {
        for reply in script {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let mut range = None;
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                    range = v.trim().trim_end_matches('-').parse::<usize>().ok();
                }
            }
            seen.lock().unwrap().push(range.map(|r| r.to_string()));
            let len = body.len();
            let _ = match reply {
                Reply::Full => {
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n").and_then(|()| stream.write_all(&body))
                }
                Reply::DropAfter(n) => write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n")
                    .and_then(|()| stream.write_all(&body[..n])),
                Reply::Corrupt => write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n")
                    .and_then(|()| stream.write_all(&vec![b'x'; len])),
                Reply::Gzipped => write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nContent-Encoding: gzip\r\nConnection: close\r\n\r\n")
                    .and_then(|()| stream.write_all(&body)),
                Reply::RateLimited => write!(
                    stream,
                    "HTTP/1.1 403 Forbidden\r\nx-ratelimit-remaining: 0\r\nx-ratelimit-reset: 4102444800\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ),
                Reply::NotFound => write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                Reply::Ranged => {
                    let from = range.unwrap_or(0);
                    write!(
                        stream,
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{len}\r\nConnection: close\r\n\r\n",
                        len - from,
                        len - 1
                    )
                    .and_then(|()| stream.write_all(&body[from..]))
                }
            };
        }
    });
    (url, ranges)
}

pub(crate) fn body() -> (Vec<u8>, String) {
    let body: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
    let sha = hex(&Sha256::digest(&body));
    (body, sha)
}

fn run(script: Vec<Reply>) -> (Result<Vec<u8>, String>, Vec<Option<String>>) {
    let (body, sha) = body();
    let (url, ranges) = serve(body.clone(), script);
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("file.bin");
    let http = Http::new(crate::TEST_AGENT).unwrap();
    let mut last = (0, 0);
    let result = http.download(&url, &dest, body.len() as u64, &sha, &Stop::default(), &mut |t| {
        if let Transfer::Bytes { done, total } = t {
            last = (done, total);
        }
    });
    let result = result.map(|()| std::fs::read(&dest).unwrap());
    if result.is_ok() {
        assert_eq!(last, (body.len() as u64, body.len() as u64));
    }
    let seen = ranges.lock().unwrap().clone();
    (result, seen)
}

#[trial]
fn a_dropped_connection_resumes_where_it_stopped() {
    let (result, ranges) = run(vec![Reply::DropAfter(300_000), Reply::Ranged]);
    assert_eq!(result.unwrap(), body().0);
    assert_eq!(ranges, [None, Some("300000".to_string())]);
}

#[trial]
fn a_server_that_ignores_ranges_starts_over() {
    let (result, _) = run(vec![Reply::DropAfter(123_456), Reply::Full]);
    assert_eq!(result.unwrap(), body().0);
}

#[trial]
fn corrupt_data_is_fetched_again_and_never_kept() {
    let (result, _) = run(vec![Reply::Corrupt, Reply::Full]);
    assert_eq!(result.unwrap(), body().0);
    let (result, _) = run(vec![Reply::Corrupt, Reply::Corrupt]);
    assert!(result.unwrap_err().contains("checksum"));
}

#[trial]
fn a_stopped_job_does_not_go_on_with_a_kept_download() {
    let (body, sha) = body();
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("file.bin");
    std::fs::write(&dest, &body).unwrap();
    let http = Http::build(crate::TEST_AGENT, true).unwrap();
    let size = body.len() as u64;
    // The link refuses to connect, so only the kept file can answer.
    let run = |stop: &Stop| {
        let mut seen = Vec::new();
        let result = http.download("http://example.invalid/file.bin", &dest, size, &sha, stop, &mut |t| seen.push(t));
        (result, seen)
    };
    let (paused, canceled) = (Stop::default(), Stop::default());
    paused.pause();
    canceled.cancel();
    assert_eq!(run(&paused), (Err(PAUSED.into()), vec![]));
    assert_eq!(run(&canceled), (Err(CANCELLED.into()), vec![]));
    // The file is still there for the next try.
    assert_eq!(run(&Stop::default()), (Ok(()), vec![Transfer::Bytes { done: size, total: size }]));
    assert_eq!(std::fs::read(&dest).unwrap(), body);
}

#[trial]
fn a_gzip_bomb_answer_is_refused_before_parsing() {
    // A few hundred bytes on the wire that decode to more than MAX_SMALL. ureq's own limit
    // sits below the transparent gzip decoder, so only a cap on the decoded stream (CWE-409)
    // refuses this; a wire-byte limit would hand the parser truncated JSON.
    let big = vec![b'x'; (MAX_SMALL as usize) + 1024];
    let gz = gzip(&big);
    assert!(gz.len() * 4 < MAX_SMALL as usize, "no longer a bomb: {} compressed bytes", gz.len());
    let (url, _) = serve(gz, vec![Reply::Gzipped]);
    let http = Http::new(crate::TEST_AGENT).unwrap();
    let err = http.get_text(&url).unwrap_err();
    assert!(err.contains("larger than"), "{err}");
    // A small gzip answer still decodes intact.
    let (url, _) = serve(gzip(b"{\"ok\":true}"), vec![Reply::Gzipped]);
    assert_eq!(http.get_text(&url).unwrap().unwrap(), "{\"ok\":true}");
}

/// `data` as a real gzip stream (what `Reply::Gzipped` serves).
fn gzip(data: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

#[trial]
fn the_remote_agents_refuse_plain_http_before_connecting() {
    // ureq checks every hop, redirects included, before it connects; `.invalid` never
    // resolves, so an agent that tried would fail on DNS instead.
    let http = Http::build(crate::TEST_AGENT, true).unwrap();
    let refused = |r: Result<_, String>| r.is_err_and(|e| e.contains("refused plain HTTP to example.invalid") && !e.contains("secret"));
    assert!(refused(http.get_api("http://example.invalid/repos/x/y/releases?secret", None).map(|_| ())));
    assert!(refused(http.get_text("http://example.invalid/SHA256SUMS.txt?secret").map(|_| ())));
    // The scheme is case-insensitive, and an upper-case one isn't a loopback link either.
    assert!(refused(http.get_text("HTTP://example.invalid/SHA256SUMS.txt").map(|_| ())));
    assert!(refused(http.get_bytes("http://example.invalid/icon.png", 100).map(|_| ())));
    assert!(refused(http.redirect_target("http://example.invalid/releases/latest").map(|_| ())));
    assert!(http.get_feed("http://example.invalid/feed.json").is_err_and(|e| e.why.contains("refused plain HTTP")));
    // A download fails at once rather than retrying until it pauses.
    let dir = tempfile::tempdir().unwrap();
    let (_, sha) = body();
    let result = http.download("http://example.invalid/file.bin?secret", &dir.path().join("file.bin"), 10, &sha, &Stop::default(), &mut |_| {});
    assert_eq!(result.unwrap_err(), "the download led to plain HTTP at example.invalid, so it wasn't fetched");
}

#[trial]
fn the_github_token_is_not_sent_while_the_log_records_requests() {
    const API: &str = "https://api.github.com/repos/x/y/releases";
    // Whether each request carried a token. The middleware answers, so nothing reaches the network.
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = sent.clone();
    let mut http = Http::build(crate::TEST_AGENT, true).unwrap();
    http.small = ureq::Agent::config_builder()
        .middleware(move |request: ureq::http::Request<ureq::SendBody>, _: ureq::middleware::MiddlewareNext| {
            seen.lock().unwrap().push(request.headers().contains_key("authorization"));
            Ok(ureq::http::Response::new(ureq::Body::builder().data("[]")))
        })
        .build()
        .new_agent();
    let ask = |http: &Http, level| craft_testkit::log::records(level, || http.get_api(API, None)).unwrap().0;
    assert!(ask(&http, log::LevelFilter::Trace).is_ok(), "a request without a token goes out");
    let http = http.with_github_token(Some("needle".into()));
    let refused = ask(&http, log::LevelFilter::Trace).unwrap_err();
    assert!(refused.contains("trace logging") && !refused.contains("needle"), "{refused}");
    assert!(ask(&http, log::LevelFilter::Debug).is_ok());
    let elsewhere = craft_testkit::log::records(log::LevelFilter::Trace, || http.get_api("https://example.invalid/releases", None)).unwrap().0;
    assert!(elsewhere.is_ok(), "another host gets no token, so its request goes out");
    assert_eq!(*sent.lock().unwrap(), [false, true, false]);
}

#[trial]
fn https_only_still_reaches_a_loopback_link() {
    let (body, _) = body();
    let (url, _) = serve(body.clone(), vec![Reply::Full]);
    let http = Http::build(crate::TEST_AGENT, true).unwrap();
    assert_eq!(http.get_bytes(&url, body.len()).unwrap(), Some(body));
}

#[trial]
fn a_rate_limited_release_check_is_typed_not_english_text() {
    let http = Http::new(crate::TEST_AGENT).unwrap();
    let app = crate::suite::PHOTOCRAFT;
    let (url, _) = serve(Vec::new(), vec![Reply::RateLimited]);
    assert_eq!(crate::check_releases_at(&url, &app, &http, "0.1.0"), Err(crate::CheckError::RateLimited));
    // A normal answer is not mistaken for the limit, and a failure keeps its reason as data.
    let (url, _) = serve(b"[]".to_vec(), vec![Reply::Full]);
    assert_eq!(crate::check_releases_at(&url, &app, &http, "0.1.0"), Ok(None));
    // A port nothing listens on: the connection is refused.
    let closed = ReservedPort::new().unwrap();
    let why = crate::check_releases_at(&format!("http://127.0.0.1:{}/", closed.port()), &app, &http, "0.1.0").unwrap_err();
    assert!(matches!(&why, crate::CheckError::Failed(text) if why.to_string() == *text));
}

#[trial]
fn a_repository_github_does_not_find_is_an_error_not_up_to_date() {
    let http = Http::new(crate::TEST_AGENT).unwrap();
    let app = crate::suite::PHOTOCRAFT;
    let (url, _) = serve(Vec::new(), vec![Reply::NotFound]);
    let why = crate::check_releases_at(&url, &app, &http, "0.1.0").unwrap_err();
    assert!(matches!(&why, crate::CheckError::Failed(text) if text.contains(app.repo)), "the reason names the repository: {why}");
}
