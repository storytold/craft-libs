//! A small, bounded, blocking HTTP/1.1 server for local APIs.
//!
//! One thread per connection, one request per connection (`Connection: close`), no async runtime
//! and no TLS. The server reads the head within [`Limits::max_head`] bytes and
//! [`Limits::max_headers`] headers, asks the handler to [`admit`](Handler::admit) it, refuses
//! `Transfer-Encoding` and a `Content-Length` over [`Limits::max_body`], reads the body, and then
//! asks the handler to [`respond`](Handler::respond). Receiving the whole request has one deadline,
//! [`Limits::timeout`], so a client that trickles bytes cannot hold a connection longer. Routing,
//! the Host and Origin policy and what the token guards stay with the caller.
//!
//! Every refusal the server makes itself is `{"error": "..."}` as `application/json`:
//!
//! | Status | Message |
//! | --- | --- |
//! | 400 | `Malformed request`, `Incomplete request`, `Repeated header`, `Send the body with Content-Length`, `Invalid Content-Length` |
//! | 408 | `The request took too long` |
//! | 417 | `Unsupported expectation` |
//! | 413 | `The request body is too large` |
//! | 431 | `Request headers are too large`, `Too many request headers` |
//! | 503 | `Too many connections` |

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

mod request;
mod response;

pub use request::{Head, Request, token_matches};
pub use response::{InvalidHeader, Response};

/// How much one connection may send, and for how long.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Limits {
    /// The most bytes of request line and headers. Default 8 KiB; more is refused with 431.
    pub max_head: usize,
    /// The most headers. Default 32; more is refused with 431.
    pub max_headers: usize,
    /// The largest `Content-Length`. Default 64 KiB; more is refused with 413 before any of the
    /// body is read.
    pub max_body: usize,
    /// How long the whole request may take to arrive, and how long writing the reply may take.
    /// Default 10 s; a request that is not in by then is refused with 408.
    pub timeout: Duration,
    /// The most connections served at once. Default 16; another one gets 503 unread.
    pub max_connections: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_head: 8 * 1024, max_headers: 32, max_body: 64 * 1024, timeout: Duration::from_secs(10), max_connections: 16 }
    }
}

/// What the server calls for each request. A closure `Fn(&Request) -> Response` is a handler that
/// admits every head.
pub trait Handler: Send + Sync + 'static {
    /// Decide from the head alone whether to go on, before the server checks the body framing and
    /// before it reads any of the body. Return a refusal to answer with it.
    ///
    /// # Errors
    ///
    /// The refusal to send instead of reading on.
    fn admit(&self, head: &Head) -> Result<(), Response> {
        let _ = head;
        Ok(())
    }

    /// Answer a whole request.
    fn respond(&self, request: &Request) -> Response;

    /// Called before writing a reply, with the head when one was parsed. For an access log;
    /// request text is untrusted. Overload refusals are reported asynchronously and may
    /// be dropped if the logging worker is unavailable or falls behind.
    fn finished(&self, head: Option<&Head>, status: u16) {
        let _ = (head, status);
    }
}

impl<F> Handler for F
where
    F: Fn(&Request) -> Response + Send + Sync + 'static,
{
    fn respond(&self, request: &Request) -> Response {
        self(request)
    }
}

/// Serve `listener` with `handler` until the listener stops accepting, which for a bound socket
/// is never. Binding, and so which addresses are reachable, is the caller's choice.
pub fn serve<H: Handler>(listener: &TcpListener, limits: &Limits, handler: H) {
    let handler = Arc::new(handler);
    let open = Arc::new(AtomicUsize::new(0));
    // Keep one bounded queue for overload notices. Refusing a connection must not wait
    // for the handler or create another worker per refused connection.
    let (overload, notices) = std::sync::mpsc::sync_channel::<()>(64);
    let logger = Arc::clone(&handler);
    let _ = std::thread::Builder::new().name("http-overload".into()).spawn(move || {
        while notices.recv().is_ok() {
            // An unwinding callback loses this notice only. No server state or
            // connection slot is held across the call.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| logger.finished(None, 503)));
        }
    });
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            // Out of descriptors, say: wait a moment instead of spinning on the error.
            std::thread::sleep(Duration::from_millis(10));
            continue;
        };
        let Some(slot) = Slot::take(&open, limits.max_connections) else {
            let _ = overload.try_send(());
            // Never wait for a refused client to finish uploading on the accept thread.
            if stream.set_nonblocking(true).is_ok() {
                let refusal = Response::error(503, "Too many connections");
                let _ = stream.write_all(&refusal.head_bytes()).and_then(|()| stream.write_all(refusal.body()));
                let _ = stream.shutdown(Shutdown::Write);
            }
            continue;
        };
        let (handler, limits) = (handler.clone(), limits.clone());
        // A thread that cannot start drops the connection with it.
        let _ = std::thread::Builder::new().name("craft-http-server".into()).spawn(move || {
            connection(stream, &limits, &*handler);
            drop(slot);
        });
    }
}

/// One of [`Limits::max_connections`], given back when dropped.
struct Slot(Arc<AtomicUsize>);

impl Slot {
    fn take(open: &Arc<AtomicUsize>, max: usize) -> Option<Self> {
        if open.fetch_add(1, Ordering::AcqRel) >= max {
            open.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(Self(open.clone()))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn connection(mut stream: TcpStream, limits: &Limits, handler: &impl Handler) {
    let deadline = Instant::now() + limits.timeout;
    let (request, response) = match read_head(&mut stream, limits, deadline) {
        Err(refusal) => (None, refusal),
        Ok((head, early)) => {
            let mut request = Request { head, body: Vec::new() };
            let response = match read_body(&mut stream, limits, deadline, handler, &mut request, early) {
                Ok(()) => handler.respond(&request),
                Err(refusal) => refusal,
            };
            (Some(request), response)
        }
    };
    handler.finished(request.as_ref().map(Request::head), response.status());
    let head_only = request.as_ref().is_some_and(|r| r.head().method() == "HEAD");
    write_response(&mut stream, &response, limits.timeout, head_only);
}

/// The head, and the bytes that came after it.
fn read_head(stream: &mut TcpStream, limits: &Limits, deadline: Instant) -> Result<(Head, Vec<u8>), Response> {
    let mut buffer = Vec::new();
    loop {
        let mut headers = vec![httparse::EMPTY_HEADER; limits.max_headers];
        let mut parsed = httparse::Request::new(&mut headers);
        match parsed.parse(&buffer) {
            Ok(httparse::Status::Complete(length)) => {
                let head = Head::from_parsed(&parsed);
                return Ok((head, buffer.split_off(length.min(buffer.len()))));
            }
            Ok(httparse::Status::Partial) if buffer.len() >= limits.max_head => {
                return Err(Response::error(431, "Request headers are too large"));
            }
            Ok(httparse::Status::Partial) => {
                let want = limits.max_head - buffer.len();
                read_some(stream, &mut buffer, deadline, want)?;
            }
            Err(httparse::Error::TooManyHeaders) => return Err(Response::error(431, "Too many request headers")),
            Err(_) => return Err(Response::error(400, "Malformed request")),
        }
    }
}

fn read_body(
    stream: &mut TcpStream,
    limits: &Limits,
    deadline: Instant,
    handler: &impl Handler,
    request: &mut Request,
    mut body: Vec<u8>,
) -> Result<(), Response> {
    handler.admit(&request.head)?;
    if request.head.header("transfer-encoding")?.is_some() {
        return Err(Response::error(400, "Send the body with Content-Length"));
    }
    let length = request.head.content_length()?;
    if length > limits.max_body {
        return Err(Response::error(413, "The request body is too large"));
    }
    if let Some(expect) = request.head.header("expect")? {
        if !expect.eq_ignore_ascii_case(b"100-continue") {
            return Err(Response::error(417, "Unsupported expectation"));
        }
        if body.len() < length && request.head.minor_version() == 1 {
            write_by(stream, b"HTTP/1.1 100 Continue\r\n\r\n", deadline).map_err(|_| Response::error(408, "The request took too long"))?;
        }
    }
    while body.len() < length {
        let want = length - body.len();
        read_some(stream, &mut body, deadline, want)?;
    }
    body.truncate(length);
    request.body = body;
    Ok(())
}

/// Read up to `want` (at most 1 KiB) more bytes before `deadline`.
fn read_some(stream: &mut TcpStream, buffer: &mut Vec<u8>, deadline: Instant, want: usize) -> Result<(), Response> {
    let slow = || Response::error(408, "The request took too long");
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
        return Err(slow());
    }
    let mut chunk = [0u8; 1024];
    let want = want.clamp(1, chunk.len());
    match stream.read(chunk.get_mut(..want).unwrap_or_default()) {
        Ok(0) => Err(Response::error(400, "Incomplete request")),
        Ok(count) => {
            buffer.extend_from_slice(chunk.get(..count).unwrap_or_default());
            Ok(())
        }
        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Err(slow()),
        Err(_) => Err(Response::error(400, "Incomplete request")),
    }
}

/// Write the reply, close our side, then read and discard what the client is still sending for a
/// moment, so a client that is mid-upload reads the reply instead of a connection reset.
fn write_response(stream: &mut TcpStream, response: &Response, timeout: Duration, head_only: bool) {
    let deadline = Instant::now() + timeout;
    if write_by(stream, &response.head_bytes(), deadline).is_err()
        || (!head_only && response.allows_body() && write_by(stream, response.body(), deadline).is_err())
        || stream.shutdown(Shutdown::Write).is_err()
    {
        return;
    }
    let deadline = Instant::now() + Duration::from_millis(200);
    let mut drained = 0usize;
    let mut chunk = [0u8; 4096];
    while drained < 64 * 1024 {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            break;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(count) => drained += count,
        }
    }
}

fn write_by(stream: &mut TcpStream, mut bytes: &[u8], deadline: Instant) -> std::io::Result<()> {
    while !bytes.is_empty() {
        let remaining = deadline.checked_duration_since(Instant::now()).ok_or(ErrorKind::TimedOut)?;
        stream.set_write_timeout(Some(remaining))?;
        match stream.write(bytes) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
