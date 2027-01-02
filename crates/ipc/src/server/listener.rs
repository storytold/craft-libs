//! Local socket accept loop, auth, and the per-connection threads.
//!
//! A connection past the 16th authenticated one receives one refusal line and does not take a slot.
//! Bulk connections count toward the same cap.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use craft_control_protocol::connections::{Refused, Seat, discard_received};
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

use super::dispatch::{self, BulkKind, Outcome};
use super::events::{self, Subscription};
use super::pictures::picture_loop;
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
                accept_local(stream, &hub, std::convert::identity);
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
            accept_tcp(stream, &hub, std::convert::identity);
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

pub(super) fn idle_accept(err: &std::io::Error) -> bool {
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

/// One connection slot: a share of the small unauthenticated pool until the peer sends the right
/// token, then one of the slots for authenticated peers. When the pool is full, a new connection
/// closes the one that has waited longest, so silent peers cannot keep a peer with the token out.
struct Slot {
    seat: Seat,
    /// Set when the connection was closed for a newer one. Its reads then fail ([`Closable`]).
    closed: Arc<AtomicBool>,
}

/// What a peer that gets no slot is told.
fn refusal_text(refused: Refused) -> &'static str {
    match refused {
        Refused::Full => wire::TOO_MANY_CONNECTIONS,
        _ => wire::TOO_MANY_UNAUTHENTICATED,
    }
}

impl Slot {
    fn admit(hub: &Hub) -> Result<Self, Refused> {
        let closed = Arc::new(AtomicBool::new(false));
        let close = Arc::clone(&closed);
        let seat = hub.connections.admit(move || close.store(true, Ordering::SeqCst))?;
        Ok(Slot { seat, closed })
    }

    /// What a peer that did not authenticate is told: that it made place for a newer one, or that
    /// authentication is required.
    fn not_authenticated(&self) -> Value {
        if self.closed.load(Ordering::SeqCst) { refusal_line(Refused::Closed) } else { wire::auth_failure() }
    }
}

/// The read half of a connection.
type Reader = Box<dyn Read + Send>;

/// The read half of a connection whose reads fail once `closed` is set. A read that is waiting then
/// ends at its read poll.
struct Closable {
    inner: Reader,
    closed: Arc<AtomicBool>,
}

impl Read for Closable {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(std::io::ErrorKind::ConnectionAborted.into());
        }
        self.inner.read(out)
    }
}

/// Admit and serve one local connection. `wrap` gets the read half before the connection thread does.
fn accept_local(stream: Stream, hub: &Arc<Hub>, wrap: impl FnOnce(Reader) -> Reader) {
    #[cfg(unix)]
    let mut stream = stream;
    #[cfg(unix)]
    let _ = stream.set_send_timeout(Some(REFUSE_WRITE));
    // Checked before admission, so another user's connection closes none.
    // Windows uses the owner/SYSTEM pipe ACL and the same token handshake.
    #[cfg(unix)]
    if crate::ensure_peer_user(&stream).is_err() {
        let _ = wire::write_line(&mut stream, &wire::auth_failure());
        return;
    }
    let slot = match Slot::admit(hub) {
        Ok(slot) => slot,
        Err(refusal) => {
            // Raw pipe flush waits for the peer. Keep refusal writes bounded
            // even when an unauthenticated peer never reads its reply.
            #[cfg(windows)]
            let Ok(mut stream) = crate::client::PipeTransport::new(stream) else { return };
            #[cfg(windows)]
            stream.set_timeouts(READ_POLL, REFUSE_WRITE);
            refuse(&mut stream, refusal);
            return;
        }
    };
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
        (Box::new(stream), Box::new(Stoppable { inner: writer_stream, stop: HubStop(Arc::clone(hub)), deadline: None }));
    spawn(slot, Arc::clone(hub), wrap(reader), Arc::new(std::sync::Mutex::new(writer)), || {});
}

/// Admit and serve one TCP connection, like [`accept_local`].
fn accept_tcp(mut stream: std::net::TcpStream, hub: &Arc<Hub>, wrap: impl FnOnce(Reader) -> Reader) {
    let _ = stream.set_write_timeout(Some(REFUSE_WRITE));
    // The listener is bound to 127.0.0.1. Refuse anything else anyway.
    if !stream.peer_addr().is_ok_and(|addr| addr.ip().is_loopback()) {
        let _ = wire::write_line(&mut stream, &wire::auth_failure());
        discard_received(&stream);
        return;
    }
    let slot = match Slot::admit(hub) {
        Ok(slot) => slot,
        Err(refusal) => {
            refuse(&mut stream, refusal);
            discard_received(&stream);
            return;
        }
    };
    let _ = stream.set_read_timeout(Some(READ_POLL));
    // The reader and the writer share the accepted socket. A `try_clone` would be a second handle,
    // inheritable on Windows (rust-lang/rust#70719): every child process the app started while the
    // connection was open would hold it open after the server closed it.
    let socket = Arc::new(stream);
    let reader: Box<dyn Read + Send> = Box::new(SharedTcp(Arc::clone(&socket)));
    let writer: Box<dyn Write + Send> = Box::new(Stoppable { inner: SharedTcp(Arc::clone(&socket)), stop: HubStop(Arc::clone(hub)), deadline: None });
    // Runs after the last reply, so input left unread does not reset the connection before the peer reads it.
    spawn(slot, Arc::clone(hub), wrap(reader), Arc::new(std::sync::Mutex::new(writer)), move || {
        discard_received(&socket);
        let _ = socket.shutdown(std::net::Shutdown::Both);
    });
}

fn refusal_line(refused: Refused) -> Value {
    serde_json::json!({"ok": false, "error": refusal_text(refused)})
}

/// An accepted TCP socket, read by its connection's thread and written under the writer's lock,
/// both through `&TcpStream`.
struct SharedTcp(Arc<std::net::TcpStream>);

impl Read for SharedTcp {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Write for SharedTcp {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        (&*self.0).write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        (&*self.0).flush()
    }
}

fn refuse(stream: &mut impl Write, refused: Refused) {
    let _ = wire::write_line(stream, &refusal_line(refused));
}

/// Serve a connection on a thread of its own, and run `ended` there before the connection closes.
fn spawn(slot: Slot, hub: Arc<Hub>, reader: Reader, writer: Arc<std::sync::Mutex<Box<dyn Write + Send>>>, ended: impl FnOnce() + Send + 'static) {
    let thread_hub = Arc::clone(&hub);
    let reader: Reader = Box::new(Closable { inner: reader, closed: Arc::clone(&slot.closed) });
    let started = std::thread::Builder::new().name("craft-ipc-conn".into()).spawn(move || {
        let mut slot = slot;
        connection(thread_hub, BufReader::new(reader), writer, &mut slot);
        ended();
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

fn connection(hub: Arc<Hub>, mut reader: BufReader<Reader>, writer: Arc<std::sync::Mutex<Box<dyn Write + Send>>>, slot: &mut Slot) {
    let mut lines = LineReader::new(MAX_LINE).with_patience(hub.limits.partial_line.min(hub.limits.auth_deadline));
    if authenticate(&hub, &mut reader, &mut lines, &writer, slot, Instant::now).is_err() {
        return;
    }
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
        last_input = Instant::now();
        let req = match wire::parse_request(&line) {
            Ok(None) => continue,
            Ok(Some(req)) => req,
            Err(text) => {
                let _ = write_value(&writer, &wire::reply_err_text(&Value::Null, &text));
                break;
            }
        };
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
            Outcome::Bulk { reply, ticket, kind } => {
                events::close_sub(&sub);
                if let Some(handle) = cleanup.writer.take() {
                    let _ = handle.join();
                }
                if write_value(&writer, &reply).is_err() {
                    break;
                }
                match kind {
                    BulkKind::Picture => {
                        if let Some(desk) = &hub.pictures {
                            picture_loop(&mut reader, &writer, &hub, desk, &ticket);
                        }
                    }
                    BulkKind::Frame => bulk_loop(&mut reader, &writer, &hub, &ticket),
                }
                break;
            }
        }
    }
    drop(cleanup);
}

/// Read lines until one authenticates the peer, which moves `slot` out of the unauthenticated pool.
/// `now` is the clock of the auth deadline.
fn authenticate(
    hub: &Hub,
    reader: &mut BufReader<Reader>,
    lines: &mut LineReader,
    writer: &Arc<std::sync::Mutex<Box<dyn Write + Send>>>,
    slot: &mut Slot,
    now: impl Fn() -> Instant,
) -> Result<(), ()> {
    let deadline = now() + hub.limits.auth_deadline;
    loop {
        if hub.stop.load(Ordering::SeqCst) {
            return Err(());
        }
        let line = match next_line(hub, reader, lines) {
            Incoming::Again if now() >= deadline || lines.partial_age().is_some_and(|age| age >= hub.limits.partial_line) => {
                let _ = write_value(writer, &slot.not_authenticated());
                return Err(());
            }
            Incoming::Again => continue,
            Incoming::Stop | Incoming::TooLarge => {
                let _ = write_value(writer, &slot.not_authenticated());
                return Err(());
            }
            // A line that completes after the deadline is too late, even when the read poll has not run since.
            Incoming::Line(_) if now() >= deadline => {
                let _ = write_value(writer, &slot.not_authenticated());
                return Err(());
            }
            Incoming::Line(bytes) => bytes,
        };
        match wire::parse_request(&line) {
            Ok(None) if now() < deadline => continue,
            Ok(None) => {
                let _ = write_value(writer, &slot.not_authenticated());
                return Err(());
            }
            Ok(Some(req)) if req.method == "auth" && token_ok(&req.params, &hub.record.token) => {
                // Taken before the reply, so a peer that reads it holds its slot.
                if let Err(refused) = slot.seat.sign_in() {
                    let _ = write_value(writer, &refusal_line(refused));
                    return Err(());
                }
                return write_value(writer, &wire::auth_success(&req.id)).map_err(|_| ());
            }
            Ok(Some(_)) | Err(_) => {
                let _ = write_value(writer, &slot.not_authenticated());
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

/// Write in chunks of up to [`WRITE_CHUNK`] bytes, checking for shutdown and an optional deadline
/// before each chunk.
///
/// The send timeout bounds each wait for buffer space, not a whole reply. A peer that keeps reading
/// a little of a large reply or frame would otherwise hold the connection thread, and with it
/// [`super::Server::shutdown`], until the last byte. For Windows pipes, `PipeTransport` bounds a
/// whole frame write itself. Picture results use this wrapper on every transport.
struct Stoppable<W, S> {
    inner: W,
    stop: S,
    deadline: Option<Instant>,
}

impl<W: Write, S: std::ops::Deref<Target = AtomicBool>> Write for Stoppable<W, S> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "server is stopping"));
        }
        if self.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.inner.write(&buf[..buf.len().min(WRITE_CHUNK)])
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Retries reads that time out, retaining a split record while enforcing its completion deadline.
pub(super) struct Patient<'a, R> {
    pub(super) inner: R,
    pub(super) deadline: Instant,
    pub(super) stop: &'a std::sync::atomic::AtomicBool,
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

fn send_frame(writer: &Arc<std::sync::Mutex<Box<dyn Write + Send>>>, request: &Value, header: &Value, payload: &[u8]) -> Result<(), LinkError> {
    send_cfrm(request, header, payload, |header, payload| write_frame(writer, header, payload))
}

/// Send a picture result in bounded chunks until the deadline or server shutdown.
pub(super) fn send_picture_result(
    writer: &Arc<std::sync::Mutex<Box<dyn Write + Send>>>,
    request: &Value,
    header: &Value,
    payload: &[u8],
    deadline: Instant,
    stop: &AtomicBool,
) -> Result<(), LinkError> {
    send_cfrm(request, header, payload, |header, payload| {
        let mut guard = lock(writer);
        wire::write_cfrm(&mut Stoppable { inner: &mut *guard, stop, deadline: Some(deadline) }, header, payload)
    })
}

/// Send an error record if validation fails. After writing begins, return any write error alone
/// so the caller closes the connection without sending a second record.
fn send_cfrm(request: &Value, header: &Value, payload: &[u8], write: impl FnOnce(&Value, &[u8]) -> Result<(), LinkError>) -> Result<(), LinkError> {
    if let Err(err) = wire::check_cfrm(header, payload) {
        let fail = error_header(request, &err.to_string());
        write(&fail, &[])?;
        return Err(err);
    }
    write(header, payload)
}

pub(super) fn error_header(request: &Value, message: &str) -> Value {
    let req = request.get("req").cloned().unwrap_or(Value::Null);
    serde_json::json!({"req": req, "error": message})
}

pub(super) fn write_frame(writer: &Arc<std::sync::Mutex<Box<dyn Write + Send>>>, header: &Value, payload: &[u8]) -> Result<(), LinkError> {
    let mut guard = lock(writer);
    wire::write_cfrm(&mut *guard, header, payload)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use std::sync::Mutex;

    use serde_json::json;

    use super::super::{Activate, Activation, ControlSink, Extensions, FrameOpen, Frames, Limits, Server, ServerConfig};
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

    #[test]
    fn a_picture_result_with_an_expired_write_deadline_times_out() {
        let (writer, seen) = rig(1024);
        let request = json!({"req": 7, "id": "mask"});
        let header = json!({"req": 7, "w": 1, "h": 1, "stride": 1, "format": "gray8"});
        let stop = AtomicBool::new(false);
        let deadline = Instant::now() - Duration::from_nanos(1);
        let result = send_picture_result(&writer, &request, &header, &[255], deadline, &stop);
        assert!(matches!(result, Err(LinkError::Timeout)));
        assert!(seen.lock().unwrap().is_empty());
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

    /// An app with nothing to offer. The connections in these tests stop at `link.hello`.
    struct NoApp;

    impl ControlSink for NoApp {
        fn submit(&self, _method: String, _params: Value) -> Option<std::sync::mpsc::Receiver<Value>> {
            None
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

    /// A running server in a runtime directory of its own, removed at the end.
    struct Host {
        server: Option<Server>,
        dir: std::path::PathBuf,
    }

    impl Host {
        /// `app` names the socket or pipe, so each test passes its own.
        fn start(app: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("cl-{app}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let config = ServerConfig {
                app: app.into(),
                app_version: "0.0.1".into(),
                instance: None,
                runtime: Some(RuntimeDir::at(&dir).unwrap()),
                tcp_port: None,
                sink: Arc::new(NoApp),
                activate: Arc::new(NoApp),
                frames: Arc::new(NoApp),
            };
            let limits = Limits { auth_deadline: FAR_OFF, partial_line: FAR_OFF, ..Limits::default() };
            let server = Server::start_with_limits(config, Extensions::default(), limits).unwrap();
            Self { server: Some(server), dir }
        }

        fn hub(&self) -> &Arc<Hub> {
            &self.server.as_ref().unwrap().hub
        }

        fn auth_line(&self) -> String {
            auth_line(&self.hub().record.token)
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            drop(self.server.take());
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// The auth and partial-line limits of a [`Host`]. No test waits this long.
    const FAR_OFF: Duration = Duration::from_secs(3600);

    fn hello_line(id: u32) -> String {
        format!("{{\"id\":{id},\"method\":\"link.hello\",\"params\":{{\"protocol\":{{\"min\":1,\"max\":1}}}}}}\n")
    }

    fn auth_line(token: &str) -> String {
        format!("{{\"id\":0,\"method\":\"auth\",\"params\":{{\"token\":\"{token}\"}}}}\n")
    }

    /// Reports each read poll that ends with no data, with the number of bytes read before it.
    struct Polled {
        inner: Reader,
        read: usize,
        quiet: std::sync::mpsc::Sender<usize>,
    }

    impl Read for Polled {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let result = self.inner.read(out);
            match &result {
                Ok(count) => self.read += count,
                // An interrupted read is not a poll that ended: `LineReader` repeats it.
                Err(err) if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    let _ = self.quiet.send(self.read);
                }
                Err(_) => {}
            }
            result
        }
    }

    #[cfg(unix)]
    type PeerStream = std::os::unix::net::UnixStream;
    #[cfg(windows)]
    type PeerStream = std::net::TcpStream;

    /// Longest a test waits for a read poll or a reply before it gives up. It only stops a broken
    /// build from hanging.
    const HANG_GUARD: Duration = Duration::from_secs(20);

    /// The client end of a connection that `Host` serves, which can wait for the server's read polls.
    struct Peer {
        stream: PeerStream,
        sent: usize,
        quiet: std::sync::mpsc::Receiver<usize>,
    }

    impl Peer {
        /// Connect through the server's own accept functions: a local socket on Unix, TCP on Windows.
        fn connect(host: &Host) -> Self {
            let (report, quiet) = std::sync::mpsc::channel();
            let wrap = |inner: Reader| -> Reader { Box::new(Polled { inner, read: 0, quiet: report }) };
            #[cfg(unix)]
            let stream = {
                let runtime = RuntimeDir::at(&host.dir).unwrap();
                let listener = bind(&runtime, "peer", 1).unwrap();
                let path = runtime.socket_file("peer", 1);
                let stream = PeerStream::connect(&path).unwrap();
                accept_local(accept_stream(&listener).unwrap(), host.hub(), wrap);
                std::fs::remove_file(&path).unwrap();
                stream
            };
            #[cfg(windows)]
            let stream = {
                let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
                let stream = PeerStream::connect(listener.local_addr().unwrap()).unwrap();
                accept_tcp(listener.accept().unwrap().0, host.hub(), wrap);
                stream
            };
            stream.set_read_timeout(Some(HANG_GUARD)).unwrap();
            Self { stream, sent: 0, quiet }
        }

        fn send(&mut self, text: &str) {
            self.stream.write_all(text.as_bytes()).unwrap();
            self.sent += text.len();
        }

        /// Wait for one more read poll that found nothing after the server had read everything sent so
        /// far. Reports with a smaller count are skipped. `false` when the server closed the connection instead.
        fn polled_after_reading_all(&self) -> bool {
            use std::sync::mpsc::RecvTimeoutError;

            let give_up = Instant::now() + HANG_GUARD;
            let mut last = 0;
            while last != self.sent {
                last = match self.quiet.recv_timeout(give_up.saturating_duration_since(Instant::now())) {
                    Ok(read) => read,
                    Err(RecvTimeoutError::Disconnected) => return false,
                    Err(RecvTimeoutError::Timeout) => panic!("the server read {last} of {} bytes and then stalled", self.sent),
                };
            }
            true
        }

        fn wait_for_a_quiet_poll(&self) {
            assert!(self.polled_after_reading_all(), "the server closed the connection");
        }

        /// Read `N` lines while the client can still send, then end the client's side and check that
        /// the server wrote nothing more.
        fn replies<const N: usize>(self) -> [String; N] {
            let mut reader = BufReader::new(self.stream);
            let lines = std::array::from_fn(|_| {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                line
            });
            reader.get_ref().shutdown(std::net::Shutdown::Write).unwrap();
            let mut rest = String::new();
            reader.read_to_string(&mut rest).unwrap();
            assert_eq!(rest, "", "the server wrote more than {N} lines");
            lines
        }

        /// Return everything the server wrote before it closed the connection, while the client could
        /// still send. A server that reads everything sent and then polls for more has not closed it.
        fn closed_by_the_server(mut self) -> String {
            assert!(!self.polled_after_reading_all(), "the server kept the connection open");
            let mut text = String::new();
            self.stream.read_to_string(&mut text).unwrap();
            text
        }
    }

    fn assert_authenticated(line: &str) {
        let reply: Value = serde_json::from_str(line).unwrap();
        assert_eq!(reply, wire::auth_success(&json!(0)));
    }

    fn assert_hello_reply(line: &str, id: u32) {
        let reply: Value = serde_json::from_str(line).unwrap();
        assert_eq!((&reply["id"], &reply["ok"]), (&json!(id), &json!(true)), "{reply}");
    }

    /// A request in two pieces, with a read poll that finds nothing between them, is served.
    #[test]
    fn a_line_split_across_a_read_poll_is_kept() {
        let host = Host::start("polla");
        let line = hello_line(1);
        for cut in [1, 23, line.len() - 2, line.len() - 1] {
            let mut peer = Peer::connect(&host);
            peer.send(&host.auth_line());
            peer.send(&line[..cut]);
            peer.wait_for_a_quiet_poll();
            peer.send(&line[cut..]);
            let [auth, hello] = peer.replies();
            assert_authenticated(&auth);
            assert_hello_reply(&hello, 1);
        }
    }

    /// The auth line itself may arrive in pieces.
    #[test]
    fn an_auth_line_split_across_a_read_poll_is_kept() {
        let host = Host::start("pollb");
        let mut peer = Peer::connect(&host);
        let line = host.auth_line();
        peer.send(&line[..20]);
        peer.wait_for_a_quiet_poll();
        peer.send(&line[20..]);
        let [auth] = peer.replies();
        assert_authenticated(&auth);
    }

    /// An auth line that arrives in pieces must still carry the right token.
    #[test]
    fn a_split_auth_line_with_the_wrong_token_is_refused() {
        let host = Host::start("pollc");
        let mut peer = Peer::connect(&host);
        let line = auth_line("wrong-token");
        peer.send(&line[..20]);
        peer.wait_for_a_quiet_poll();
        peer.send(&line[20..]);
        assert_eq!(peer.closed_by_the_server(), format!("{}\n", wire::auth_failure()));
    }

    /// A read poll that finds nothing means "idle, keep waiting". On Linux it surfaces as
    /// `WouldBlock` ("Resource temporarily unavailable"), elsewhere as `TimedOut`.
    #[test]
    fn a_connection_idle_across_read_polls_still_answers() {
        let host = Host::start("polld");
        let mut peer = Peer::connect(&host);
        peer.send(&host.auth_line());
        peer.send(&hello_line(1));
        for _ in 0..3 {
            peer.wait_for_a_quiet_poll();
        }
        peer.send(&hello_line(2));
        let [auth, before, after] = peer.replies();
        assert_authenticated(&auth);
        assert_hello_reply(&before, 1);
        assert_hello_reply(&after, 2);
    }

    /// Hands out `text` in one read, which takes `takes` on `clock`.
    struct SlowRead {
        text: std::io::Cursor<String>,
        takes: Duration,
        clock: Arc<Mutex<Instant>>,
    }

    impl Read for SlowRead {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            *self.clock.lock().unwrap() += self.takes;
            self.text.read(out)
        }
    }

    /// An auth line that completes after the deadline does not authenticate, even when no read poll
    /// has ended since the deadline passed.
    #[test]
    fn an_auth_line_that_completes_after_the_deadline_is_refused() {
        let host = Host::start("polle");
        let second = Duration::from_secs(1);
        for (takes, in_time) in [(FAR_OFF - second, true), (FAR_OFF, false), (FAR_OFF + second, false)] {
            let (writer, seen) = rig(usize::MAX);
            let clock = Arc::new(Mutex::new(Instant::now()));
            let read = SlowRead { text: std::io::Cursor::new(host.auth_line()), takes, clock: Arc::clone(&clock) };
            let line: Box<dyn Read + Send> = Box::new(read);
            let now = || *clock.lock().unwrap();
            let mut slot = Slot::admit(host.hub()).ok().unwrap();
            let result = authenticate(host.hub(), &mut BufReader::new(line), &mut LineReader::new(MAX_LINE), &writer, &mut slot, now);
            assert_eq!(result.is_ok(), in_time, "a line that takes {takes:?}");
            let answer = if in_time { wire::auth_success(&json!(0)) } else { wire::auth_failure() };
            assert_eq!(String::from_utf8(seen.lock().unwrap().clone()).unwrap(), format!("{answer}\n"));
        }
    }

    #[test]
    fn a_peer_closed_during_a_read_is_told_why_when_the_auth_deadline_expires() {
        struct EvictingRead {
            hub: Arc<Hub>,
            clock: Arc<Mutex<Instant>>,
        }

        impl Read for EvictingRead {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                let _newer: Vec<Slot> = (0..wire::MAX_UNAUTHENTICATED).map(|_| Slot::admit(&self.hub).unwrap()).collect();
                *self.clock.lock().unwrap() += self.hub.limits.auth_deadline;
                Err(std::io::ErrorKind::TimedOut.into())
            }
        }

        let host = Host::start("pollf");
        let hub = host.hub();
        let mut slot = Slot::admit(hub).unwrap();
        let clock = Arc::new(Mutex::new(Instant::now()));
        let read: Reader = Box::new(Closable {
            inner: Box::new(EvictingRead { hub: Arc::clone(hub), clock: Arc::clone(&clock) }),
            closed: Arc::clone(&slot.closed),
        });
        let (writer, seen) = rig(usize::MAX);
        let result = authenticate(hub, &mut BufReader::new(read), &mut LineReader::new(MAX_LINE), &writer, &mut slot, || *clock.lock().unwrap());
        assert!(result.is_err());
        assert_eq!(*seen.lock().unwrap(), format!("{}\n", refusal_line(Refused::Closed)).into_bytes());
    }

    /// A connection closed for a newer one ends at its next read, also when it keeps sending. It and
    /// a peer that sends the token when every slot for one is taken are told why.
    #[test]
    fn a_peer_that_gets_no_slot_is_told_why() {
        let host = Host::start("noslot");
        let answer = |slot: &mut Slot, text: String| {
            let (writer, seen) = rig(usize::MAX);
            let line: Reader = Box::new(Closable { inner: Box::new(std::io::Cursor::new(text)), closed: Arc::clone(&slot.closed) });
            let result = authenticate(host.hub(), &mut BufReader::new(line), &mut LineReader::new(MAX_LINE), &writer, slot, Instant::now);
            assert!(result.is_err());
            String::from_utf8(seen.lock().unwrap().clone()).unwrap()
        };
        let mut oldest = Slot::admit(host.hub()).ok().unwrap();
        let _newer: Vec<Slot> = (0..wire::MAX_UNAUTHENTICATED).map(|_| Slot::admit(host.hub()).ok().unwrap()).collect();
        assert_eq!(answer(&mut oldest, host.auth_line()), format!("{}\n", refusal_line(Refused::Closed)));

        let mut late = Slot::admit(host.hub()).ok().unwrap();
        let _signed_in: Vec<Slot> = (0..wire::MAX_CONNECTIONS)
            .map(|_| {
                let mut slot = Slot::admit(host.hub()).ok().unwrap();
                slot.seat.sign_in().unwrap();
                slot
            })
            .collect();
        assert_eq!(answer(&mut late, host.auth_line()), format!("{}\n", refusal_line(Refused::Full)));
    }

    #[test]
    fn a_tcp_peer_that_sends_auth_to_a_full_hub_reads_the_refusal_and_eof() {
        let host = Host::start("tcpfull");
        let hub = host.hub();
        let _signed_in: Vec<Slot> = (0..wire::MAX_CONNECTIONS)
            .map(|_| {
                let mut slot = Slot::admit(hub).unwrap();
                slot.seat.sign_in().unwrap();
                slot
            })
            .collect();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client.set_read_timeout(Some(HANG_GUARD)).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        accepted.set_read_timeout(Some(HANG_GUARD)).unwrap();
        client.write_all(host.auth_line().as_bytes()).unwrap();
        assert_eq!(accepted.peek(&mut [0; 1]).unwrap(), 1);
        accept_tcp(accepted, hub, |reader| reader);

        let mut reader = BufReader::new(client);
        let mut reply = String::new();
        reader.read_line(&mut reply).unwrap();
        assert_eq!(reply, format!("{}\n", refusal_line(Refused::Full)));
        assert_eq!(reader.read_line(&mut String::new()).unwrap(), 0);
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
        let mut writer = Stoppable { inner, stop: Arc::clone(&stop), deadline: None };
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
        let mut writer = Stoppable { inner: accepted, stop: Arc::clone(&stop), deadline: None };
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
