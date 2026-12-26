//! Local socket accept loop, auth, and the per-connection threads.
//!
//! The 17th connection receives one refusal line and does not take a slot.
//! Bulk connections count toward the same cap.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use interprocess::TryClone;
#[cfg(unix)]
use interprocess::local_socket::GenericFilePath;
#[cfg(unix)]
use interprocess::local_socket::prelude::*;
#[cfg(unix)]
use interprocess::local_socket::{Listener, ListenerNonblockingMode, ListenerOptions, Stream};
#[cfg(windows)]
use interprocess::os::windows::named_pipe::{DuplexPipeStream, PipeListener, PipeListenerOptions, pipe_mode::Bytes};

use serde_json::Value;

use super::dispatch::{self, Outcome};
use super::events::{self, Subscription};
use super::tcp::BoundTcp;
use super::{Hub, lock};
use crate::discovery::{Endpoint, RuntimeDir};
use crate::error::LinkError;
use crate::wire::{self, LineReader, MAX_LINE};

const READ_POLL: Duration = Duration::from_millis(250);
const REFUSE_WRITE: Duration = Duration::from_secs(2);
/// The most bytes one write call hands to a connection's socket. The server checks its stop flag
/// before each chunk.
const WRITE_CHUNK: usize = 64 * 1024;

#[cfg(windows)]
pub(super) type Listener = PipeListener<Bytes, Bytes>;
#[cfg(windows)]
type Stream = DuplexPipeStream<Bytes>;

pub(super) fn bind(runtime: &RuntimeDir, app: &str, pid: u32) -> Result<Listener, LinkError> {
    #[cfg(unix)]
    {
        bind_unix(runtime, app, pid)
    }
    #[cfg(windows)]
    {
        let _ = runtime;
        bind_pipe(app, pid)
    }
}

pub(super) fn endpoint(runtime: &RuntimeDir, app: &str, pid: u32) -> Result<Endpoint, LinkError> {
    #[cfg(unix)]
    {
        runtime.unix_endpoint(app, pid)
    }
    #[cfg(windows)]
    {
        let _ = runtime;
        Ok(Endpoint::Pipe { name: pipe_name(app, pid) })
    }
}

#[cfg(unix)]
fn bind_unix(runtime: &RuntimeDir, app: &str, pid: u32) -> Result<Listener, LinkError> {
    let path = runtime.socket_file(app, pid);
    let name = path.to_fs_name::<GenericFilePath>()?;
    let listener = ListenerOptions::new().name(name).nonblocking(ListenerNonblockingMode::Accept).reclaim_name(false).create_sync()?;
    Ok(listener)
}

/// Owner and SYSTEM only. A peer pid is not an allow; Windows `PeerCreds` has no user id.
#[cfg(windows)]
fn bind_pipe(app: &str, pid: u32) -> Result<Listener, LinkError> {
    use interprocess::os::windows::security_descriptor::SecurityDescriptor;
    use widestring::U16CString;

    let wide = U16CString::from_str("D:P(A;;GA;;;OW)(A;;GA;;;SY)").map_err(LinkError::io)?;
    let descriptor = SecurityDescriptor::deserialize(wide.as_ucstr())?;
    // The local socket builder fixes the outbound buffer at 512 bytes. A
    // full-HD reply then needs over sixteen thousand handoffs to the reader.
    // Keep local-only byte mode and the same ACL, but buffer a bounded burst.
    let path = U16CString::from_str(format!(r"\\.\pipe\{}", pipe_name(app, pid))).map_err(LinkError::io)?;
    let mut options = PipeListenerOptions::new();
    options.path = std::borrow::Cow::Owned(path);
    options.nonblocking = true;
    options.accept_remote = false;
    // Clients still send 512-byte chunks for older servers. Buffer a burst so
    // a large control request can finish within the partial-line deadline.
    options.input_buffer_size_hint = 64 * 1024;
    options.output_buffer_size_hint = 256 * 1024;
    options.security_descriptor = Some(descriptor);
    Ok(options.create_duplex::<Bytes>()?)
}

#[cfg(windows)]
fn pipe_name(app: &str, pid: u32) -> String {
    match windows_user() {
        Some(user) => format!("craft-{user}-{app}-{pid}"),
        None => format!("craft-{app}-{pid}"),
    }
}

/// `USERNAME` with non-alphanumeric bytes replaced. Reading the env is enough;
/// there is no dependency-free Windows user API in this crate.
#[cfg(windows)]
fn windows_user() -> Option<String> {
    let raw = std::env::var("USERNAME").ok()?;
    if raw.is_empty() {
        return None;
    }
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            cleaned.push(ch);
        } else {
            cleaned.push('_');
        }
    }
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() { None } else { Some(trimmed.to_string()) }
}

pub(super) fn accept_loop(listener: Listener, tcp: Option<BoundTcp>, hub: Arc<Hub>) {
    while !hub.stop.load(Ordering::SeqCst) {
        reap(&hub);
        let mut busy = false;
        match accept_stream(&listener) {
            Ok(stream) => {
                busy = true;
                accept_local(stream, &hub);
            }
            Err(err) if idle_accept(&err) => {}
            Err(_) => {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
        }
        if let Some(bound) = tcp.as_ref()
            && let Ok(Some(stream)) = super::tcp::poll_accept(&bound.listener)
        {
            busy = true;
            accept_tcp(stream, &hub);
        }
        if !busy {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Accept one local connection. On Unix its reads and writes block up to the stream's timeouts.
///
/// macOS and the BSDs give an accepted socket the listener's `O_NONBLOCK`. Linux does not. Left
/// nonblocking, a write stops with `WouldBlock` when the socket buffer is full and cuts the reply
/// off, and an idle read returns at once instead of waiting for the read poll.
/// Windows pipes stay nonblocking: `PipeTransport` polls them against its own timeouts.
fn accept_stream(listener: &Listener) -> std::io::Result<Stream> {
    let stream = listener.accept()?;
    #[cfg(unix)]
    stream.set_nonblocking(false)?;
    Ok(stream)
}

fn idle_accept(err: &std::io::Error) -> bool {
    matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted)
}

fn reap(hub: &Hub) {
    let mut threads = lock(&hub.threads);
    let pending = std::mem::take(&mut *threads);
    for handle in pending {
        if handle.is_finished() {
            let _ = handle.join();
        } else {
            threads.push(handle);
        }
    }
}

/// One connection slot. A connection that has to authenticate also holds a share of the small
/// unauthenticated pool until it does. The slots outside that pool are only for peers that proved
/// the token, so silent peers cannot fill the server.
struct Slot {
    hub: Arc<Hub>,
    pending: bool,
}

/// Why [`Slot::admit`] said no.
enum Refusal {
    Full,
    Unauthenticated,
}

impl Refusal {
    fn text(&self) -> &'static str {
        match self {
            Self::Full => "too many control connections",
            Self::Unauthenticated => "too many unauthenticated connections",
        }
    }
}

/// Add one to `counter` unless it is at `cap`.
fn take_one(counter: &AtomicUsize, cap: usize) -> bool {
    loop {
        let cur = counter.load(Ordering::SeqCst);
        if cur >= cap {
            return false;
        }
        if counter.compare_exchange(cur, cur + 1, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
            return true;
        }
    }
}

impl Slot {
    fn admit(hub: &Arc<Hub>, needs_auth: bool) -> Result<Self, Refusal> {
        if !take_one(&hub.open, wire::MAX_CONNECTIONS) {
            return Err(Refusal::Full);
        }
        if needs_auth && !take_one(&hub.pending, hub.limits.max_unauthenticated.min(wire::MAX_CONNECTIONS)) {
            hub.open.fetch_sub(1, Ordering::SeqCst);
            return Err(Refusal::Unauthenticated);
        }
        Ok(Slot { hub: Arc::clone(hub), pending: needs_auth })
    }

    /// The peer sent the right token. It leaves the unauthenticated pool and keeps its slot.
    fn authenticated(&mut self) {
        if self.pending {
            self.pending = false;
            self.hub.pending.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.authenticated();
        self.hub.open.fetch_sub(1, Ordering::SeqCst);
    }
}

fn accept_local(stream: Stream, hub: &Arc<Hub>) {
    #[cfg(unix)]
    let mut stream = stream;
    #[cfg(unix)]
    let _ = stream.set_send_timeout(Some(REFUSE_WRITE));
    let slot = match Slot::admit(hub, true) {
        Ok(slot) => slot,
        Err(refusal) => {
            // Raw pipe flush waits for the peer. Keep refusal writes bounded
            // even when an unauthenticated peer never reads its reply.
            #[cfg(windows)]
            let Ok(mut stream) = crate::client::PipeTransport::new(stream) else { return };
            #[cfg(windows)]
            stream.set_timeouts(READ_POLL, REFUSE_WRITE);
            refuse(&mut stream, &refusal);
            return;
        }
    };
    // Windows uses the owner/SYSTEM pipe ACL and the same token handshake.
    #[cfg(unix)]
    if crate::ensure_peer_user(&stream).is_err() {
        let _ = wire::write_line(&mut stream, &wire::auth_failure());
        drop(slot);
        return;
    }
    #[cfg(unix)]
    let _ = stream.set_recv_timeout(Some(READ_POLL));
    let Ok(writer_stream) = stream.try_clone() else {
        return;
    };
    #[cfg(windows)]
    let (reader, writer): (Box<dyn Read + Send>, Box<dyn Write + Send>) = {
        let (Ok(reader), Ok(writer)) = (crate::client::PipeTransport::new(stream), crate::client::PipeTransport::new(writer_stream)) else {
            return;
        };
        reader.set_timeouts(READ_POLL, REFUSE_WRITE);
        writer.set_timeouts(READ_POLL, REFUSE_WRITE);
        (Box::new(reader), Box::new(writer))
    };
    #[cfg(not(windows))]
    let (reader, writer): (Box<dyn Read + Send>, Box<dyn Write + Send>) =
        (Box::new(stream), Box::new(Stoppable { inner: writer_stream, stop: HubStop(Arc::clone(hub)) }));
    spawn(slot, Arc::clone(hub), BufReader::new(reader), Arc::new(std::sync::Mutex::new(writer)), true);
}

fn accept_tcp(mut stream: std::net::TcpStream, hub: &Arc<Hub>) {
    let _ = stream.set_write_timeout(Some(REFUSE_WRITE));
    let slot = match Slot::admit(hub, true) {
        Ok(slot) => slot,
        Err(refusal) => {
            refuse(&mut stream, &refusal);
            return;
        }
    };
    // The listener is bound to 127.0.0.1. Refuse anything else anyway.
    if !stream.peer_addr().is_ok_and(|addr| addr.ip().is_loopback()) {
        let _ = wire::write_line(&mut stream, &wire::auth_failure());
        return;
    }
    let _ = stream.set_read_timeout(Some(READ_POLL));
    let Ok(writer_stream) = stream.try_clone() else {
        return;
    };
    let reader: Box<dyn Read + Send> = Box::new(stream);
    let writer: Box<dyn Write + Send> = Box::new(Stoppable { inner: writer_stream, stop: HubStop(Arc::clone(hub)) });
    spawn(slot, Arc::clone(hub), BufReader::new(reader), Arc::new(std::sync::Mutex::new(writer)), true);
}

fn refuse(stream: &mut impl Write, refusal: &Refusal) {
    let line = serde_json::json!({"ok": false, "error": refusal.text()});
    let _ = wire::write_line(stream, &line);
}

fn spawn(slot: Slot, hub: Arc<Hub>, reader: BufReader<Box<dyn Read + Send>>, writer: Arc<std::sync::Mutex<Box<dyn Write + Send>>>, auth: bool) {
    let thread_hub = Arc::clone(&hub);
    let started = std::thread::Builder::new().name("craft-ipc-conn".into()).spawn(move || {
        let mut slot = slot;
        connection(thread_hub, reader, writer, auth, &mut slot);
    });
    if let Ok(handle) = started {
        lock(&hub.threads).push(handle);
    }
}

struct Cleanup {
    hub: Arc<Hub>,
    conn_id: u64,
    sub: Arc<Subscription>,
    writer: Option<JoinHandle<()>>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        events::close_sub(&self.sub);
        if let Some(handle) = self.writer.take() {
            let _ = handle.join();
        }
        events::remove_sub(&self.hub, self.conn_id);
        dispatch::release_tickets(&self.hub, self.conn_id);
    }
}

fn connection(
    hub: Arc<Hub>,
    mut reader: BufReader<Box<dyn Read + Send>>,
    writer: Arc<std::sync::Mutex<Box<dyn Write + Send>>>,
    auth: bool,
    slot: &mut Slot,
) {
    let first_patience = if auth { hub.limits.partial_line.min(hub.limits.auth_deadline) } else { hub.limits.partial_line };
    let mut lines = LineReader::new(MAX_LINE).with_patience(first_patience);
    if auth && authenticate(&hub, &mut reader, &mut lines, &writer).is_err() {
        return;
    }
    slot.authenticated();
    lines.set_patience(hub.limits.partial_line);
    let conn_id = hub.next_id.fetch_add(1, Ordering::SeqCst);
    let sub = Subscription::new(conn_id);
    lock(&hub.subs).push(Arc::clone(&sub));
    let write_sub = Arc::clone(&sub);
    let write_io = Arc::clone(&writer);
    let write_stop = Arc::clone(&hub);
    let writer_thread = std::thread::Builder::new().name("craft-ipc-write".into()).spawn(move || {
        events::write_loop(write_sub, write_io, &write_stop.stop);
    });
    let Ok(writer_thread) = writer_thread else {
        events::remove_sub(&hub, conn_id);
        return;
    };
    let mut cleanup = Cleanup { hub: Arc::clone(&hub), conn_id, sub: Arc::clone(&sub), writer: Some(writer_thread) };
    let mut first = true;
    let mut last_input = Instant::now();
    loop {
        if hub.stop.load(Ordering::SeqCst) {
            break;
        }
        let line = match next_line(&hub, &mut reader, &mut lines) {
            Incoming::Again => {
                if lines.partial_age().is_some_and(|age| age >= hub.limits.partial_line) {
                    let _ = write_value(&writer, &wire::reply_err_text(&Value::Null, "request line not finished in time; closing the connection"));
                    break;
                }
                if lines.partial_age().is_none() && last_input.elapsed() >= hub.limits.idle && !events::is_subscribed(&sub) {
                    let _ = write_value(&writer, &wire::reply_err_text(&Value::Null, "idle connection closed"));
                    break;
                }
                continue;
            }
            Incoming::Stop => break,
            Incoming::TooLarge => {
                let _ = write_value(&writer, &wire::reply_err_text(&Value::Null, &overlong()));
                break;
            }
            Incoming::Line(bytes) => bytes,
        };
        let req = match wire::parse_request(&line) {
            // A blank line is not activity: a client's liveness probe is one, and a quiet
            // connection must still reach the idle close. Blank lines can arrive faster than the
            // read poll, so the idle limit is checked here too.
            Ok(None) => {
                if last_input.elapsed() >= hub.limits.idle && !events::is_subscribed(&sub) {
                    let _ = write_value(&writer, &wire::reply_err_text(&Value::Null, "idle connection closed"));
                    break;
                }
                continue;
            }
            Ok(Some(req)) => req,
            Err(text) => {
                let _ = write_value(&writer, &wire::reply_err_text(&Value::Null, &text));
                break;
            }
        };
        last_input = Instant::now();
        let outcome = dispatch::dispatch(&hub, conn_id, &sub, first, &req);
        first = false;
        match outcome {
            Outcome::Continue(reply) => {
                if write_value(&writer, &reply).is_err() {
                    break;
                }
            }
            Outcome::Close(reply) => {
                if let Some(reply) = reply {
                    let _ = write_value(&writer, &reply);
                }
                break;
            }
            Outcome::Bulk { reply, ticket } => {
                events::close_sub(&sub);
                if let Some(handle) = cleanup.writer.take() {
                    let _ = handle.join();
                }
                if write_value(&writer, &reply).is_err() {
                    break;
                }
                bulk_loop(&mut reader, &writer, &hub, &ticket);
                break;
            }
        }
    }
    drop(cleanup);
}

fn authenticate(
    hub: &Hub,
    reader: &mut BufReader<Box<dyn Read + Send>>,
    lines: &mut LineReader,
    writer: &Arc<std::sync::Mutex<Box<dyn Write + Send>>>,
) -> Result<(), ()> {
    let deadline = Instant::now() + hub.limits.auth_deadline;
    loop {
        if hub.stop.load(Ordering::SeqCst) {
            return Err(());
        }
        let line = match next_line(hub, reader, lines) {
            Incoming::Again if Instant::now() >= deadline || lines.partial_age().is_some_and(|age| age >= hub.limits.partial_line) => {
                let _ = write_value(writer, &wire::auth_failure());
                return Err(());
            }
            Incoming::Again => continue,
            Incoming::Stop | Incoming::TooLarge => {
                let _ = write_value(writer, &wire::auth_failure());
                return Err(());
            }
            // A line that completes after the deadline is too late, even when the read poll has not run since.
            Incoming::Line(_) if Instant::now() >= deadline => {
                let _ = write_value(writer, &wire::auth_failure());
                return Err(());
            }
            Incoming::Line(bytes) => bytes,
        };
        match wire::parse_request(&line) {
            Ok(None) if Instant::now() < deadline => continue,
            Ok(None) => {
                let _ = write_value(writer, &wire::auth_failure());
                return Err(());
            }
            Ok(Some(req)) if req.method == "auth" && token_ok(&req.params, &hub.record.token) => {
                return write_value(writer, &wire::auth_success(&req.id)).map_err(|_| ());
            }
            Ok(Some(_)) | Err(_) => {
                let _ = write_value(writer, &wire::auth_failure());
                return Err(());
            }
        }
    }
}

fn token_ok(params: &Value, expected: &str) -> bool {
    params.get("token").and_then(Value::as_str).is_some_and(|token| crate::tokens_equal(expected, token))
}

enum Incoming {
    Line(Vec<u8>),
    Again,
    TooLarge,
    Stop,
}

fn next_line(hub: &Hub, reader: &mut BufReader<Box<dyn Read + Send>>, lines: &mut LineReader) -> Incoming {
    match lines.read(reader) {
        Ok(Some(bytes)) => Incoming::Line(bytes),
        Ok(None) => Incoming::Stop,
        Err(LinkError::TooLarge) => Incoming::TooLarge,
        Err(err) if is_timeout(&err) => {
            if hub.stop.load(Ordering::SeqCst) {
                Incoming::Stop
            } else {
                Incoming::Again
            }
        }
        Err(_) => Incoming::Stop,
    }
}

fn is_timeout(err: &LinkError) -> bool {
    if matches!(err, LinkError::Timeout) {
        return true;
    }
    let LinkError::Io(msg) = err else {
        return false;
    };
    let lower = msg.to_ascii_lowercase();
    lower.contains("timed out") || lower.contains("timeout")
}

fn overlong() -> String {
    format!("request line longer than {MAX_LINE} bytes; closing the connection")
}

fn write_value(writer: &Arc<std::sync::Mutex<Box<dyn Write + Send>>>, value: &Value) -> Result<(), LinkError> {
    let mut guard = lock(writer);
    wire::write_reply_line(&mut *guard, value)
}

/// The server's stop flag, read through the hub a connection already holds.
struct HubStop(Arc<Hub>);

impl std::ops::Deref for HubStop {
    type Target = AtomicBool;

    fn deref(&self) -> &AtomicBool {
        &self.0.stop
    }
}

/// The write half of a socket or TCP connection. Each call hands the stream at most
/// [`WRITE_CHUNK`] bytes and fails with `ConnectionAborted` once the server is stopping.
///
/// The send timeout bounds each wait for buffer space, not a whole reply. A peer that keeps reading
/// a little of a large reply or frame would otherwise hold the connection thread, and with it
/// [`super::Server::shutdown`], until the last byte. Windows pipes are not wrapped: `PipeTransport`
/// bounds a whole write itself.
struct Stoppable<W, S> {
    inner: W,
    stop: S,
}

impl<W: Write, S: std::ops::Deref<Target = AtomicBool>> Write for Stoppable<W, S> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "server is stopping"));
        }
        self.inner.write(&buf[..buf.len().min(WRITE_CHUNK)])
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Retries reads that time out, retaining a split record while enforcing its completion deadline.
struct Patient<'a, R> {
    inner: &'a mut R,
    deadline: Instant,
    stop: &'a std::sync::atomic::AtomicBool,
}

impl<R: Read> Read for Patient<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let result = self.inner.read(out);
            if Instant::now() >= self.deadline {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            match result {
                Err(err) if idle_accept(&err) && !self.stop.load(Ordering::SeqCst) => {}
                other => return other,
            }
        }
    }
}

fn bulk_loop(reader: &mut BufReader<Box<dyn Read + Send>>, writer: &Arc<std::sync::Mutex<Box<dyn Write + Send>>>, hub: &Hub, ticket: &str) {
    loop {
        if hub.stop.load(Ordering::SeqCst) {
            return;
        }
        // Wait for the first byte of a request. A timeout here loses nothing.
        match reader.fill_buf() {
            Ok([]) => return,
            Ok(_) => {}
            Err(err) if idle_accept(&err) => continue,
            Err(_) => return,
        }
        // The record has started. A pause inside it is not a new request, so keep
        // reading until it ends, the server stops, or the peer takes too long.
        let mut patient = Patient { inner: &mut *reader, deadline: Instant::now() + hub.limits.partial_line, stop: &hub.stop };
        let header = match wire::read_cfrq(&mut patient) {
            Ok(header) => header,
            Err(_) => return,
        };
        match hub.frames.render(ticket, &header) {
            Ok((hdr, payload)) => {
                if send_frame(writer, &header, &hdr, &payload).is_err() {
                    return;
                }
            }
            Err(err) => {
                let fail = error_header(&header, &err.to_string());
                if write_frame(writer, &fail, &[]).is_err() {
                    return;
                }
            }
        }
    }
}

/// Send one frame record. A record that cannot be built (bad header, payload over the limit) has
/// written nothing, so an error record takes its place. A failure while writing may leave part of a
/// record on the stream, and a second record would read as its tail: that error is returned alone
/// and the caller closes the connection.
fn send_frame(writer: &Arc<std::sync::Mutex<Box<dyn Write + Send>>>, request: &Value, header: &Value, payload: &[u8]) -> Result<(), LinkError> {
    if let Err(err) = wire::check_cfrm(header, payload) {
        let fail = error_header(request, &err.to_string());
        write_frame(writer, &fail, &[])?;
        return Err(err);
    }
    write_frame(writer, header, payload)
}

fn error_header(request: &Value, message: &str) -> Value {
    let req = request.get("req").cloned().unwrap_or(Value::Null);
    serde_json::json!({"req": req, "error": message})
}

fn write_frame(writer: &Arc<std::sync::Mutex<Box<dyn Write + Send>>>, header: &Value, payload: &[u8]) -> Result<(), LinkError> {
    let mut guard = lock(writer);
    wire::write_cfrm(&mut *guard, header, payload)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use std::sync::Mutex;

    use serde_json::json;

    use super::*;

    /// Takes `room` bytes, fails one write, then takes everything: a socket whose send timeout
    /// fired mid-record and whose peer then drained the buffer.
    struct Choked {
        seen: Arc<Mutex<Vec<u8>>>,
        room: usize,
        failed: bool,
    }

    impl Write for Choked {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.room == 0 && !self.failed {
                self.failed = true;
                self.room = usize::MAX;
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "choked"));
            }
            let take = buf.len().min(self.room);
            self.seen.lock().unwrap().extend_from_slice(&buf[..take]);
            self.room = self.room.saturating_sub(take);
            Ok(take)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    type Writer = Arc<std::sync::Mutex<Box<dyn Write + Send>>>;

    fn rig(room: usize) -> (Writer, Arc<Mutex<Vec<u8>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let writer: Box<dyn Write + Send> = Box::new(Choked { seen: Arc::clone(&seen), room, failed: false });
        (Arc::new(Mutex::new(writer)), seen)
    }

    #[test]
    fn a_failed_write_is_not_followed_by_an_error_record() {
        let (writer, seen) = rig(10);
        let request = json!({"req": 7});
        let header = json!({"req": 7, "w": 1});
        let payload = vec![1u8; 64];
        assert!(send_frame(&writer, &request, &header, &payload).is_err());
        let mut whole = Vec::new();
        wire::write_cfrm(&mut whole, &header, &payload).unwrap();
        assert_eq!(*seen.lock().unwrap(), whole[..10].to_vec(), "only the bytes of the first record, and no error record after them");
    }

    struct DelayedRead {
        until: Instant,
    }

    impl Read for DelayedRead {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(self.until.saturating_duration_since(Instant::now()));
            b"a".as_slice().read(out)
        }
    }

    #[test]
    fn a_bulk_read_that_completes_after_its_deadline_times_out() {
        let deadline = Instant::now() + Duration::from_millis(10);
        let mut inner = DelayedRead { until: deadline };
        let stop = std::sync::atomic::AtomicBool::new(false);
        let mut patient = Patient { inner: &mut inner, deadline, stop: &stop };
        let err = patient.read(&mut [0; 1]).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
    }

    #[test]
    fn a_timely_bulk_read_preserves_data_and_eof() {
        let mut inner = b"a".as_slice();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let mut patient = Patient { inner: &mut inner, deadline: Instant::now() + Duration::from_secs(3600), stop: &stop };
        let mut out = [0; 1];
        assert_eq!(patient.read(&mut out).unwrap(), 1);
        assert_eq!(&out, b"a");
        assert_eq!(patient.read(&mut out).unwrap(), 0);
    }

    #[test]
    fn a_bulk_read_preserves_io_errors_before_its_deadline() {
        struct Fails;
        impl Read for Fails {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::ConnectionReset.into())
            }
        }
        let stop = std::sync::atomic::AtomicBool::new(false);
        let mut patient = Patient { inner: &mut Fails, deadline: Instant::now() + Duration::from_secs(3600), stop: &stop };
        assert_eq!(patient.read(&mut [0; 1]).unwrap_err().kind(), std::io::ErrorKind::ConnectionReset);
    }

    /// Far more than a socket buffer holds, so one write has to wait for the peer to read.
    const BIGGER_THAN_A_BUFFER: usize = 4 * MAX_LINE;

    /// Write one large reply on the accepted end and have the peer read it to the end of the stream.
    fn assert_a_large_write_waits_for_its_reader(mut accepted: impl Write + Send, mut peer: impl Read) {
        let sent: Vec<u8> = (0..BIGGER_THAN_A_BUFFER / 4).flat_map(|n| (n as u32).to_le_bytes()).collect();
        let mut seen = Vec::new();
        let (done, finished) = std::sync::mpsc::channel();
        let wrote = std::thread::scope(|scope| {
            // The writer owns the accepted end, so a failed write ends the stream instead of hanging the reader.
            let writer = scope.spawn(|| {
                let wrote = accepted.write_all(&sent);
                drop(accepted);
                let _ = done.send(());
                wrote
            });
            // Nothing is read yet, so the buffer fills: a nonblocking write fails here, and a
            // blocking one is still waiting when the pause ends.
            let _ = finished.recv_timeout(Duration::from_millis(100));
            peer.read_to_end(&mut seen).unwrap();
            writer.join().unwrap()
        });
        if let Err(err) = wrote {
            panic!("the accepted stream kept the listener's nonblocking mode: the write stopped after {} bytes: {err}", seen.len());
        }
        assert!(seen == sent, "the reply arrived changed: {} of {} bytes", seen.len(), sent.len());
    }

    #[cfg(unix)]
    #[test]
    fn a_large_write_to_an_accepted_local_stream_waits_for_the_reader() {
        let dir = std::env::temp_dir().join(format!("cl-accept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = RuntimeDir::at(&dir).unwrap();
        let listener = bind(&runtime, "ec", 1).unwrap();
        let peer = std::os::unix::net::UnixStream::connect(runtime.socket_file("ec", 1)).unwrap();
        assert_a_large_write_waits_for_its_reader(accept_stream(&listener).unwrap(), peer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_large_write_to_an_accepted_tcp_stream_waits_for_the_reader() {
        use super::super::tcp;

        let bound = tcp::bind_loopback(0).unwrap();
        let peer = std::net::TcpStream::connect(("127.0.0.1", bound.port)).unwrap();
        let accepted = loop {
            if let Some(stream) = tcp::poll_accept(&bound.listener).unwrap() {
                break stream;
            }
            std::thread::yield_now();
        };
        assert_a_large_write_waits_for_its_reader(accepted, peer);
    }

    /// Takes every byte it is handed and sets the stop flag on its `stop_after`th call: a peer that
    /// keeps reading while the server stops.
    struct Draining {
        seen: usize,
        calls: usize,
        stop_after: usize,
        stop: Arc<AtomicBool>,
    }

    impl Write for Draining {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.calls += 1;
            self.seen += buf.len();
            if self.calls == self.stop_after {
                self.stop.store(true, Ordering::SeqCst);
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_large_write_stops_at_the_next_chunk_once_the_server_stops() {
        let stop = Arc::new(AtomicBool::new(false));
        let inner = Draining { seen: 0, calls: 0, stop_after: 2, stop: Arc::clone(&stop) };
        let mut writer = Stoppable { inner, stop: Arc::clone(&stop) };
        let err = writer.write_all(&vec![0u8; 16 * WRITE_CHUNK]).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::ConnectionAborted);
        assert_eq!(writer.inner.calls, 2, "no chunk is handed to the stream after the stop");
        assert_eq!(writer.inner.seen, 2 * WRITE_CHUNK);
    }

    #[test]
    fn a_stopping_server_leaves_a_reply_that_a_peer_still_reads() {
        use super::super::tcp;

        let bound = tcp::bind_loopback(0).unwrap();
        let mut peer = std::net::TcpStream::connect(("127.0.0.1", bound.port)).unwrap();
        let accepted = loop {
            if let Some(stream) = tcp::poll_accept(&bound.listener).unwrap() {
                break stream;
            }
            std::thread::yield_now();
        };
        let stop = Arc::new(AtomicBool::new(false));
        let mut writer = Stoppable { inner: accepted, stop: Arc::clone(&stop) };
        // Far more than the loopback buffers hold, so the write is still running when the peer starts reading.
        let sent = vec![7u8; 32 * 1024 * 1024];
        let mut seen = Vec::new();
        let wrote = std::thread::scope(|scope| {
            let writing = scope.spawn(|| {
                let wrote = writer.write_all(&sent);
                drop(writer);
                wrote
            });
            // The peer reads the first bytes, the server stops, and the peer keeps reading to the end.
            let mut first = [0u8; 1];
            peer.read_exact(&mut first).unwrap();
            stop.store(true, Ordering::SeqCst);
            seen.extend_from_slice(&first);
            peer.read_to_end(&mut seen).unwrap();
            writing.join().unwrap()
        });
        assert_eq!(wrote.unwrap_err().kind(), std::io::ErrorKind::ConnectionAborted, "the write ran to the end after the stop");
        assert!(seen.len() < sent.len(), "the peer read the whole reply: {} bytes", seen.len());
    }

    #[test]
    fn a_record_that_cannot_be_built_gets_an_error_record() {
        let (writer, seen) = rig(usize::MAX);
        let request = json!({"req": 7});
        // A header that is not an object is refused before any byte is written.
        assert!(matches!(send_frame(&writer, &request, &json!("no"), b"x"), Err(LinkError::BadParams(_))));
        let written = seen.lock().unwrap().clone();
        let (header, payload) = wire::read_cfrm(&mut std::io::Cursor::new(written)).unwrap();
        assert_eq!(header["req"], json!(7));
        assert!(header["error"].as_str().is_some_and(|text| text.contains("object")), "{header}");
        assert!(payload.is_empty());
    }
}
