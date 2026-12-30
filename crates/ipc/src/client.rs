//! Craft Link client.
//!
//! Connects to one instance record, authenticates on local sockets and pipes,
//! and exchanges JSON lines. Push events that arrive before a reply are kept
//! until [`Client::next_event`].

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use interprocess::local_socket::Stream;
use interprocess::local_socket::prelude::*;
use serde_json::{Map, Value, json};

use crate::error::{ErrorObject, LinkError};
use crate::wire;
use crate::{Endpoint, InstanceRecord};

/// Identity sent in `link.hello`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloClient {
    pub app: String,
    pub app_version: String,
    pub pid: u32,
    pub instance: String,
    pub protocol_min: u32,
    pub protocol_max: u32,
}

/// One push line: `event`, `seq`, and `data`.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub event: String,
    pub seq: u64,
    pub data: Value,
}

/// A connected Craft Link session.
pub struct Client {
    record: InstanceRecord,
    reader: BufReader<Transport>,
    next_id: u64,
    events: VecDeque<Event>,
    hello: Option<HelloClient>,
    /// How long [`Client::call`] waits.
    reply_timeout: Duration,
    /// Bytes of a reply line read before a timeout, kept so the next read resumes the line.
    partial: Vec<u8>,
}

impl Client {
    /// Connect to `record.endpoint`. Every transport sends auth id 0 with the record token first.
    pub fn connect(record: &InstanceRecord) -> Result<Self, LinkError> {
        Self::connect_within(record, Duration::from_secs(wire::REPLY_DEADLINE_SECS))
    }

    /// Connect to the endpoint and limit the wait for the connection and authentication. Use the same
    /// timeout for replies to [`Client::call`] and methods such as [`Client::hello`]. The timeout is
    /// capped at [`wire::REPLY_DEADLINE_SECS`].
    pub fn connect_within(record: &InstanceRecord, timeout: Duration) -> Result<Self, LinkError> {
        let reply_timeout = timeout.min(Duration::from_secs(wire::REPLY_DEADLINE_SECS));
        let reader = open_reader(record, Instant::now() + reply_timeout)?;
        Ok(Self { record: record.clone(), reader, next_id: 1, events: VecDeque::new(), hello: None, reply_timeout, partial: Vec::new() })
    }

    /// Connect to the loopback TCP control port published in `record` (`record.tcp_port()`),
    /// with the same token handshake. `Err(Invalid)` when the app opened no TCP port.
    pub fn connect_tcp(record: &InstanceRecord) -> Result<Self, LinkError> {
        let Some(port) = record.tcp_port() else {
            return Err(LinkError::Invalid("the instance record has no tcp_port; start the app with --control".into()));
        };
        let mut tcp = record.clone();
        tcp.endpoint = Endpoint::Tcp { port };
        Self::connect(&tcp)
    }

    /// Send one request. `id` starts at 1 and increases by one each call.
    /// Lines with `event` and a different id are buffered.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, LinkError> {
        map_reply(&self.exchange(method, params, self.reply_timeout)?)
    }

    /// Like [`Client::call`], with a time limit of the caller's and with the two failures apart. The
    /// outer `Err` is the connection: drop the client, since a reply that arrives late would be read as
    /// the answer to the next request. The inner `Err` is what the peer answered, with its `code` and
    /// `data` as sent. An error that the peer sent as a string has an empty `code`. An error object
    /// without a `code`, or with a field of the wrong type, is `Err(Invalid)`; `message` and `data` may
    /// be absent. A null `data` counts as absent.
    ///
    /// `timeout` limits the wait for the reply, and is at most [`wire::REPLY_DEADLINE_SECS`].
    pub fn call_reply(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Result<Value, ErrorObject>, LinkError> {
        let reply = self.exchange(method, params, timeout.min(Duration::from_secs(wire::REPLY_DEADLINE_SECS)))?;
        split_reply(&reply)
    }

    /// Send one request and read lines until its reply arrives.
    fn exchange(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, LinkError> {
        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).ok_or_else(|| LinkError::Invalid("request id overflow".into()))?;
        let msg = json!({"id": id, "method": method, "params": params});
        write_json(&mut self.reader, &msg)?;
        let deadline = Instant::now() + timeout;
        loop {
            let value = match read_json(&mut self.reader, &mut self.partial, deadline)? {
                Some(value) => value,
                None => return Err(LinkError::Closed),
            };
            if !value.is_object() {
                return Err(LinkError::Invalid("reply is not an object".into()));
            }
            if id_is(&value, id) {
                return Ok(value);
            }
            if value.get("event").is_some() {
                self.events.push_back(parse_event(&value)?);
                continue;
            }
            return Err(LinkError::Invalid("reply id does not match the request".into()));
        }
    }

    /// `link.hello`. Checks `pid` and `instance` against the connected record.
    /// A successful hello is stored and sent again by [`Client::reconnect`].
    pub fn hello(&mut self, identity: &HelloClient) -> Result<Value, LinkError> {
        let result = self.call("link.hello", hello_params(identity))?;
        check_identity(&result, &self.record)?;
        self.hello = Some(identity.clone());
        Ok(result)
    }

    /// `events.subscribe`. Returns `result.seq`.
    pub fn subscribe(&mut self, events: &[&str]) -> Result<u64, LinkError> {
        let result = self.call("events.subscribe", json!({"events": events}))?;
        result.get("seq").and_then(Value::as_u64).ok_or_else(|| LinkError::Invalid("events.subscribe result has no seq".into()))
    }

    /// `events.unsubscribe`.
    pub fn unsubscribe(&mut self) -> Result<(), LinkError> {
        let _result = self.call("events.unsubscribe", json!({}))?;
        Ok(())
    }

    /// The next buffered event, or the next event read before `timeout`.
    /// `None` waits up to [`wire::REPLY_DEADLINE_SECS`]. A zero duration does not read.
    pub fn next_event(&mut self, timeout: Option<Duration>) -> Result<Option<Event>, LinkError> {
        if let Some(event) = self.events.pop_front() {
            return Ok(Some(event));
        }
        if timeout.is_some_and(|wait| wait.is_zero()) {
            return Ok(None);
        }
        let wait = timeout.unwrap_or(Duration::from_secs(wire::REPLY_DEADLINE_SECS));
        let deadline = Instant::now() + wait;
        if Instant::now() >= deadline {
            return Ok(None);
        }
        match read_json(&mut self.reader, &mut self.partial, deadline) {
            Ok(None) => Err(LinkError::Closed),
            Ok(Some(value)) => {
                if value.get("event").is_some() {
                    Ok(Some(parse_event(&value)?))
                } else {
                    Err(LinkError::Invalid("expected an event line".into()))
                }
            }
            Err(LinkError::Timeout) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Connect to the stored record again. Does not scan discovery.
    /// Sends auth again. Sends the stored hello when one succeeded. Each of the two waits as long as
    /// the timeout of [`Client::connect_within`].
    pub fn reconnect(&mut self) -> Result<(), LinkError> {
        let reader = open_reader(&self.record, Instant::now() + self.reply_timeout)?;
        self.reader = reader;
        self.partial.clear();
        self.events.clear();
        self.next_id = 1;
        if let Some(identity) = self.hello.clone() {
            self.hello(&identity)?;
        }
        Ok(())
    }
}

pub(crate) enum Transport {
    Local(Stream),
    Tcp(TcpStream),
    #[cfg(windows)]
    Pipe(PipeTransport),
}

/// Windows frame replies need a total transfer budget as well as a bound
/// on how long a stalled reader can occupy a connection.
#[cfg(any(windows, test))]
struct PipeWriteBudget {
    total: Duration,
    idle: Duration,
}

#[cfg(any(windows, test))]
impl PipeWriteBudget {
    fn new(idle: Duration, server: bool, len: usize) -> Self {
        // MAX_LINE counts content only. A full-size control reply also has
        // a trailing newline. Only a frame payload can be larger.
        let extra = if server && len > wire::MAX_LINE + 1 {
            const BYTES_PER_SECOND: u32 = 64 * 1024 * 1024;
            (Duration::from_secs(len as u64) / BYTES_PER_SECOND).min(Duration::from_secs(4))
        } else {
            Duration::ZERO
        };
        Self { total: idle.saturating_add(extra), idle }
    }

    fn remaining(&self, elapsed: Duration, stalled: Duration) -> Duration {
        self.total.saturating_sub(elapsed).min(self.idle.saturating_sub(stalled))
    }
}

/// Windows named pipes have no socket-style timeouts. Poll their nonblocking I/O so
/// authentication and frame requests retain the same bounded waits as other transports.
#[cfg(windows)]
pub(crate) struct PipeTransport {
    stream: NativePipe,
    recv_timeout: std::cell::Cell<Option<Duration>>,
    send_timeout: std::cell::Cell<Option<Duration>>,
}

#[cfg(windows)]
impl PipeTransport {
    pub(crate) fn new(stream: NativePipe) -> std::io::Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self { stream, recv_timeout: std::cell::Cell::new(None), send_timeout: std::cell::Cell::new(None) })
    }

    pub(crate) fn set_timeouts(&self, recv: Duration, send: Duration) {
        self.recv_timeout.set(Some(recv));
        self.send_timeout.set(Some(send));
    }

    fn poll<T>(timeout: Option<Duration>, mut operation: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
        let start = Instant::now();
        loop {
            match operation() {
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    if timeout.is_some_and(|limit| start.elapsed() >= limit) {
                        return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "named pipe I/O timed out"));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                result => return result,
            }
        }
    }
}

#[cfg(windows)]
impl Read for PipeTransport {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        Self::poll(self.recv_timeout.get(), || match self.stream.read(buf) {
            // interprocess converts Windows ERROR_NO_DATA on an empty nonblocking pipe
            // to EOF. A disconnected pipe has no peer; otherwise retry until the deadline.
            Ok(0) if !buf.is_empty() && self.stream.peer_process_id().is_ok() => Err(std::io::ErrorKind::WouldBlock.into()),
            result => result,
        })
    }
}

#[cfg(windows)]
impl PipeTransport {
    fn write_chunk(&mut self, buf: &[u8], timeout: Option<Duration>) -> std::io::Result<usize> {
        // Only new servers own the enlarged outbound pipe buffer. Clients
        // must still fit requests into older servers' 512-byte input buffers.
        let chunk = if self.stream.is_server() { 64 * 1024 } else { 512 };
        let buf = &buf[..buf.len().min(chunk)];
        Self::poll(timeout, || match self.stream.write(buf) {
            Ok(0) if !buf.is_empty() => Err(std::io::ErrorKind::WouldBlock.into()),
            result => result,
        })
    }
}

#[cfg(windows)]
impl Write for PipeTransport {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.write_chunk(buf, self.send_timeout.get())
    }

    fn write_all(&mut self, mut buf: &[u8]) -> std::io::Result<()> {
        // Progress resets the idle timer only. Interrupted writes reset neither.
        let budget = self.send_timeout.get().map(|limit| PipeWriteBudget::new(limit, self.stream.is_server(), buf.len()));
        let start = Instant::now();
        let mut progress = start;
        while !buf.is_empty() {
            let now = Instant::now();
            let remaining = budget.as_ref().map(|limit| limit.remaining(now - start, now - progress));
            if remaining == Some(Duration::ZERO) {
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "named pipe write timed out"));
            }
            match self.write_chunk(buf, remaining) {
                Ok(n) => {
                    buf = &buf[n..];
                    progress = Instant::now();
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        // Match local_socket's unbuffered writes. A native pipe flush would
        // wait indefinitely for the peer to drain the pipe.
        Ok(())
    }
}

impl Transport {
    pub(crate) fn arm_recv_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        let result = match self {
            Self::Local(stream) => stream.set_recv_timeout(timeout),
            Self::Tcp(stream) => stream.set_read_timeout(timeout),
            #[cfg(windows)]
            Self::Pipe(stream) => {
                stream.recv_timeout.set(timeout);
                Ok(())
            }
        };
        // Darwin rejects socket options after full shutdown (sosetoptlock), even when
        // unread reply bytes remain. Reading those bytes or EOF cannot block, so let
        // the read report the actual protocol result instead of this timeout error.
        #[cfg(target_os = "macos")]
        if result.as_ref().is_err_and(|err| err.raw_os_error() == Some(libc::EINVAL)) {
            return Ok(());
        }
        result
    }

    pub(crate) fn arm_send_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            Self::Local(stream) => stream.set_send_timeout(timeout),
            Self::Tcp(stream) => stream.set_write_timeout(timeout),
            #[cfg(windows)]
            Self::Pipe(stream) => {
                stream.send_timeout.set(timeout);
                Ok(())
            }
        }
    }
}

impl Read for Transport {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Local(stream) => stream.read(buf),
            Self::Tcp(stream) => stream.read(buf),
            #[cfg(windows)]
            Self::Pipe(stream) => stream.read(buf),
        }
    }
}

impl Write for Transport {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Local(stream) => stream.write(buf),
            Self::Tcp(stream) => stream.write(buf),
            #[cfg(windows)]
            Self::Pipe(stream) => stream.write(buf),
        }
    }

    #[cfg(windows)]
    fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
        match self {
            Self::Local(stream) => stream.write_all(buf),
            Self::Tcp(stream) => stream.write_all(buf),
            Self::Pipe(stream) => stream.write_all(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Local(stream) => stream.flush(),
            Self::Tcp(stream) => stream.flush(),
            #[cfg(windows)]
            Self::Pipe(stream) => stream.flush(),
        }
    }
}

/// Open the endpoint and authenticate before the deadline.
pub(crate) fn open_reader(record: &InstanceRecord, deadline: Instant) -> Result<BufReader<Transport>, LinkError> {
    let (transport, needs_auth) = open_transport(&record.endpoint, time_left(deadline)?)?;
    let mut reader = BufReader::new(transport);
    if needs_auth {
        authenticate(&mut reader, &record.token, deadline)?;
    }
    Ok(reader)
}

fn open_transport(endpoint: &Endpoint, wait: Duration) -> Result<(Transport, bool), LinkError> {
    match endpoint {
        Endpoint::Unix { path } => Ok((Transport::Local(connect_unix(path, wait)?), true)),
        Endpoint::Pipe { name } => {
            #[cfg(windows)]
            {
                Ok((Transport::Pipe(PipeTransport::new(connect_pipe(name, wait)?)?), true))
            }
            #[cfg(not(windows))]
            {
                Ok((Transport::Local(connect_pipe(name, wait)?), true))
            }
        }
        Endpoint::Tcp { port } => {
            let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, *port));
            match TcpStream::connect_timeout(&addr, wait) {
                Ok(stream) => Ok((Transport::Tcp(stream), true)),
                Err(err) if is_timeout(&err) => Err(LinkError::Timeout),
                Err(err) => Err(err.into()),
            }
        }
    }
}

/// Connect to a Unix socket. A blocking connect to a server whose queue is full waits on Linux with no
/// limit, so this one does not block and is tried again until `wait` is over.
///
/// `interprocess` has a time limit of its own, but on Linux it returns a socket that is not
/// connected when the queue is full.
#[cfg(unix)]
fn connect_unix(path: &str, wait: Duration) -> Result<Stream, LinkError> {
    use socket2::{Domain, SockAddr, Socket, Type};

    // A path that starts with NUL is a name outside the file system on Linux.
    if path.contains('\0') {
        return Err(LinkError::Invalid("the socket path contains a NUL character".into()));
    }
    let address = SockAddr::unix(path)?;
    let socket = connect_before(Instant::now() + wait, || {
        let socket = Socket::new(Domain::UNIX, Type::STREAM, None)?;
        socket.set_nonblocking(true)?;
        socket.connect(&address)?;
        Ok(socket)
    })?;
    socket.set_nonblocking(false)?;
    let stream = interprocess::os::unix::uds_local_socket::Stream::from(std::os::fd::OwnedFd::from(socket));
    Ok(stream.into())
}

/// Call `connect` until it gives something else than `WouldBlock`, which means that the server's queue
/// is full, or until the deadline.
#[cfg(unix)]
fn connect_before<T>(deadline: Instant, mut connect: impl FnMut() -> std::io::Result<T>) -> Result<T, LinkError> {
    loop {
        match connect() {
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(CONNECT_POLL.min(time_left(deadline)?));
                time_left(deadline)?;
            }
            result => return Ok(result?),
        }
    }
}

/// The pause between two tries of [`connect_before`].
#[cfg(unix)]
const CONNECT_POLL: Duration = Duration::from_millis(5);

#[cfg(not(unix))]
fn connect_unix(path: &str, wait: Duration) -> Result<Stream, LinkError> {
    use interprocess::local_socket::{ConnectOptions, GenericFilePath};

    let name = path.to_fs_name::<GenericFilePath>().map_err(LinkError::io)?;
    Ok(ConnectOptions::new().name(name).wait_mode(interprocess::ConnectWaitMode::Timeout(wait)).connect_sync()?)
}

/// Named pipes are the Windows endpoint. Other platforms cannot open one.
/// This returns [`LinkError::Invalid`] instead of pretending the pipe connected.
#[cfg(not(windows))]
fn connect_pipe(_name: &str, _wait: Duration) -> Result<Stream, LinkError> {
    Err(LinkError::Invalid("named pipes are a Windows endpoint and are not connected on this platform".into()))
}

#[cfg(windows)]
type NativePipe = interprocess::os::windows::named_pipe::DuplexPipeStream<interprocess::os::windows::named_pipe::pipe_mode::Bytes>;

#[cfg(windows)]
fn connect_pipe(name: &str, wait: Duration) -> Result<NativePipe, LinkError> {
    let path = widestring::U16CString::from_str(format!(r"\\.\pipe\{name}")).map_err(LinkError::io)?;
    match NativePipe::connect_by_path_with_wait_mode(path.as_ucstr(), interprocess::ConnectWaitMode::Timeout(wait)) {
        Ok(pipe) => Ok(pipe),
        Err(err) if is_timeout(&err) => Err(LinkError::Timeout),
        Err(err) => Err(err.into()),
    }
}

fn authenticate(reader: &mut BufReader<Transport>, token: &str, deadline: Instant) -> Result<(), LinkError> {
    let request = json!({"id": 0, "method": "auth", "params": {"token": token}});
    if let Err(err) = write_json_before(reader, &request, deadline) {
        return Err(auth_write_error(reader, err, deadline));
    }
    let expected = wire::auth_success(&json!(0));
    let mut partial = Vec::new();
    loop {
        let line = match pull_line(reader, &mut partial, deadline) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Err(LinkError::Auth),
            Err(LinkError::Timeout) => return Err(LinkError::Timeout),
            Err(LinkError::TooLarge) => return Err(LinkError::TooLarge),
            Err(LinkError::Io(text)) => return Err(LinkError::Io(text)),
            Err(_) => return Err(LinkError::Auth),
        };
        let Ok(text) = std::str::from_utf8(&line) else {
            return Err(LinkError::Auth);
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return Err(LinkError::Auth);
        };
        if value == expected {
            return Ok(());
        }
        return Err(capacity_refusal(&value).unwrap_or(LinkError::Auth));
    }
}

fn auth_write_error(reader: &mut BufReader<Transport>, err: LinkError, deadline: Instant) -> LinkError {
    // The server can send a refusal and close before it receives the auth request.
    let deadline = deadline.min(Instant::now() + Duration::from_millis(250));
    let Ok(Some(line)) = pull_line(reader, &mut Vec::new(), deadline) else {
        return err;
    };
    let Ok(value) = serde_json::from_slice::<Value>(&line) else {
        return err;
    };
    capacity_refusal(&value).unwrap_or(err)
}

fn capacity_refusal(value: &Value) -> Option<LinkError> {
    match value.get("error").and_then(Value::as_str) {
        Some(text @ (wire::TOO_MANY_CONNECTIONS | wire::TOO_MANY_UNAUTHENTICATED)) => Some(LinkError::Busy(text.to_string())),
        _ => None,
    }
}

pub(crate) fn write_json(reader: &mut BufReader<Transport>, value: &Value) -> Result<(), LinkError> {
    write_json_with_timeout(reader, value, Duration::from_secs(wire::REPLY_DEADLINE_SECS))
}

/// Send a JSON line using the time left before the deadline.
pub(crate) fn write_json_before(reader: &mut BufReader<Transport>, value: &Value, deadline: Instant) -> Result<(), LinkError> {
    write_json_with_timeout(reader, value, time_left(deadline)?)
}

fn write_json_with_timeout(reader: &mut BufReader<Transport>, value: &Value, timeout: Duration) -> Result<(), LinkError> {
    reader.get_ref().arm_send_timeout(Some(timeout))?;
    wire::write_line(reader.get_mut(), value)
}

/// Reads one JSON line. `partial` holds the bytes of a line that a timeout cut short, so a caller
/// that keeps the connection after `Err(Timeout)` passes the same buffer again and gets the whole line.
pub(crate) fn read_json(reader: &mut BufReader<Transport>, partial: &mut Vec<u8>, deadline: Instant) -> Result<Option<Value>, LinkError> {
    loop {
        let Some(bytes) = pull_line(reader, partial, deadline)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes).map_err(|err| LinkError::Invalid(err.to_string()))?;
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        return Ok(Some(serde_json::from_str(text)?));
    }
}

/// Same line limit as [`wire::read_line`]. The io error kind is kept so a
/// socket timeout becomes [`LinkError::Timeout`] instead of a generic io string.
///
/// Bytes read before a timeout stay in `partial` and the next call continues that line.
fn pull_line(reader: &mut BufReader<Transport>, partial: &mut Vec<u8>, deadline: Instant) -> Result<Option<Vec<u8>>, LinkError> {
    pull_line_with(reader, partial, |transport| Ok(transport.arm_recv_timeout(Some(time_left(deadline)?))?))
}

fn time_left(deadline: Instant) -> Result<Duration, LinkError> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(LinkError::Timeout);
    }
    // Unix socket timeouts shorter than a microsecond can round down to no timeout.
    Ok(remaining.max(Duration::from_micros(1)))
}

/// [`pull_line`] with `before_read` called before each read, so a line that arrives in many pieces
/// cannot take longer than the caller allows.
fn pull_line_with<R: Read>(
    reader: &mut BufReader<R>,
    partial: &mut Vec<u8>,
    mut before_read: impl FnMut(&R) -> Result<(), LinkError>,
) -> Result<Option<Vec<u8>>, LinkError> {
    let max = wire::MAX_LINE;
    loop {
        before_read(reader.get_ref())?;
        let left = max.saturating_add(1).saturating_sub(partial.len());
        let taken = match reader.fill_buf() {
            Ok([]) if partial.is_empty() => return Ok(None),
            Ok([]) => return finish_line(std::mem::take(partial), max),
            Ok(ready) => {
                let ready = &ready[..ready.len().min(left)];
                let taken = ready.iter().position(|byte| *byte == b'\n').map_or(ready.len(), |at| at + 1);
                partial.extend_from_slice(&ready[..taken]);
                taken
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) if is_timeout(&err) => return Err(LinkError::Timeout),
            Err(err) => return Err(err.into()),
        };
        reader.consume(taken);
        if partial.last() == Some(&b'\n') || partial.len() > max {
            return finish_line(std::mem::take(partial), max);
        }
    }
}

fn finish_line(mut buf: Vec<u8>, max: usize) -> Result<Option<Vec<u8>>, LinkError> {
    if buf.last() == Some(&b'\n') {
        buf.pop();
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
    } else if buf.len() > max {
        return Err(LinkError::TooLarge);
    }
    if buf.len() > max {
        return Err(LinkError::TooLarge);
    }
    Ok(Some(buf))
}

pub(crate) fn is_timeout(err: &std::io::Error) -> bool {
    if matches!(err.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) {
        return true;
    }
    // Linux EAGAIN 11, ETIMEDOUT 110. macOS EAGAIN 35, ETIMEDOUT 60.
    // Windows ERROR_SEM_TIMEOUT 121, WAIT_TIMEOUT 258.
    matches!(err.raw_os_error(), Some(11 | 35 | 60 | 110 | 121 | 258))
}

fn hello_params(identity: &HelloClient) -> Value {
    json!({
        "client": {
            "app": identity.app,
            "app_version": identity.app_version,
            "pid": identity.pid,
            "instance": identity.instance,
        },
        "protocol": {"min": identity.protocol_min, "max": identity.protocol_max},
    })
}

fn check_identity(result: &Value, record: &InstanceRecord) -> Result<(), LinkError> {
    let got_pid = result.get("pid");
    if got_pid.and_then(Value::as_u64) != Some(u64::from(record.pid)) {
        return Err(LinkError::Mismatch {
            field: "pid".into(),
            expected: record.pid.to_string(),
            got: got_pid.map(json_text).unwrap_or_else(|| "missing".into()),
        });
    }
    let got_instance = result.get("instance");
    if got_instance.and_then(Value::as_str) != Some(record.instance.as_str()) {
        return Err(LinkError::Mismatch {
            field: "instance".into(),
            expected: record.instance.clone(),
            got: got_instance.map(json_text).unwrap_or_else(|| "missing".into()),
        });
    }
    Ok(())
}

fn json_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

fn id_is(value: &Value, id: u64) -> bool {
    value.get("id").and_then(Value::as_u64) == Some(id)
}

fn parse_event(value: &Value) -> Result<Event, LinkError> {
    let event = value.get("event").and_then(Value::as_str).ok_or_else(|| LinkError::Invalid("event line has no event name".into()))?;
    let seq = value.get("seq").and_then(Value::as_u64).ok_or_else(|| LinkError::Invalid("event line has no seq".into()))?;
    let data = value.get("data").cloned().unwrap_or(Value::Null);
    Ok(Event { event: event.to_string(), seq, data })
}

pub(crate) fn map_reply(value: &Value) -> Result<Value, LinkError> {
    let Some(ok) = value.get("ok").and_then(Value::as_bool) else {
        return Err(LinkError::Invalid("reply has no ok flag".into()));
    };
    if ok {
        return value.get("result").cloned().ok_or_else(|| LinkError::Invalid("reply has no result".into()));
    }
    match value.get("error") {
        Some(Value::String(text)) => Err(LinkError::Invalid(text.clone())),
        Some(Value::Object(map)) => map_error_object(map),
        Some(_) => Err(LinkError::Invalid("error is not a string or an object".into())),
        None => Err(LinkError::Invalid("reply has no error".into())),
    }
}

/// The two halves of [`Client::call_reply`].
fn split_reply(value: &Value) -> Result<Result<Value, ErrorObject>, LinkError> {
    if value.get("ok").and_then(Value::as_bool) != Some(false) {
        return map_reply(value).map(Ok);
    }
    let object = |code: &str, message: &str, data: Map<String, Value>| ErrorObject { code: code.to_string(), message: message.to_string(), data };
    match value.get("error") {
        Some(Value::String(text)) => Ok(Err(object("", text, Map::new()))),
        Some(Value::Object(map)) => {
            let not_a_string = |key: &str| LinkError::Invalid(format!("error {key} is not a string"));
            let code = map.get("code").and_then(Value::as_str).ok_or_else(|| not_a_string("code"))?;
            let message = map.get("message").map_or(Ok(""), |text| text.as_str().ok_or_else(|| not_a_string("message")))?;
            let data = match map.get("data") {
                None | Some(Value::Null) => Map::new(),
                Some(Value::Object(data)) => data.clone(),
                Some(_) => return Err(LinkError::Invalid("error data is not an object".into())),
            };
            Ok(Err(object(code, message, data)))
        }
        Some(_) => Err(LinkError::Invalid("error is not a string or an object".into())),
        None => Err(LinkError::Invalid("reply has no error".into())),
    }
}

fn map_error_object(map: &Map<String, Value>) -> Result<Value, LinkError> {
    let code = map.get("code").and_then(Value::as_str).unwrap_or("");
    let message = map.get("message").and_then(Value::as_str).filter(|text| !text.is_empty()).unwrap_or(code).to_string();
    match code {
        "protocol_unsupported" => {
            let data = map.get("data").and_then(Value::as_object);
            let server_min = protocol_bound(data, "server_min")?;
            let server_max = protocol_bound(data, "server_max")?;
            Err(LinkError::Protocol { server_min, server_max })
        }
        "auth_required" => Err(LinkError::Auth),
        "bad_params" => Err(LinkError::BadParams(message)),
        "payload_too_large" => Err(LinkError::TooLarge),
        "payload_invalid" => Err(LinkError::PayloadInvalid(message)),
        "media_missing" => {
            let paths = map
                .get("data")
                .and_then(Value::as_object)
                .and_then(|data| data.get("missing"))
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            Err(LinkError::MediaMissing { paths })
        }
        "not_ready" => Err(LinkError::NotReady(message)),
        "link_unknown" => Err(LinkError::Unknown(message)),
        "busy" => Err(LinkError::Busy(message)),
        _ => Err(LinkError::Invalid(if message.is_empty() { "unknown error".into() } else { message })),
    }
}

fn protocol_bound(data: Option<&Map<String, Value>>, key: &str) -> Result<u32, LinkError> {
    let Some(value) = data.and_then(|map| map.get(key)).and_then(Value::as_u64) else {
        return Err(LinkError::Invalid(format!("protocol_unsupported is missing {key}")));
    };
    u32::try_from(value).map_err(|_| LinkError::Invalid(format!("{key} does not fit in u32")))
}

#[cfg(test)]
#[test]
fn pipe_write_budget_extends_only_large_replies_and_bounds_stalls() {
    let base = Duration::from_secs(2);
    let zero = Duration::ZERO;
    let cap = wire::FRAME_PAYLOAD_MAX as usize;
    for (server, len) in [(false, cap), (true, wire::MAX_LINE), (true, wire::MAX_LINE + 1)] {
        assert_eq!(PipeWriteBudget::new(base, server, len).remaining(base, zero), zero);
    }

    let half = PipeWriteBudget::new(base, true, 32 * 1024 * 1024);
    assert_eq!(half.remaining(base, zero), Duration::from_millis(500));

    let full = PipeWriteBudget::new(base, true, cap);
    assert_eq!(full.remaining(zero, zero), base);
    assert_eq!(full.remaining(base, base), zero);
    assert_eq!(full.remaining(base, zero), base);
    assert_eq!(full.remaining(Duration::from_secs(5), zero), Duration::from_secs(1));
    assert_eq!(full.remaining(Duration::from_secs(6), zero), zero);
    assert_eq!(PipeWriteBudget::new(base, true, cap * 2).remaining(Duration::from_secs(6), zero), zero);
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use std::io::{BufReader, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};

    use super::*;

    /// Gives one byte for each read.
    struct Drip(&'static [u8]);

    impl std::io::Read for Drip {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let (Some((first, rest)), Some(to)) = (self.0.split_first(), buf.first_mut()) else { return Ok(0) };
            *to = *first;
            self.0 = rest;
            Ok(1)
        }
    }

    #[test]
    fn the_time_limit_is_checked_between_the_pieces_of_a_line() {
        let mut reader = BufReader::new(Drip(b"{}\r\nx"));
        let mut partial = Vec::new();
        let mut reads = 0;
        let stopped = pull_line_with(&mut reader, &mut partial, |_| {
            reads += 1;
            if reads > 2 { Err(LinkError::Timeout) } else { Ok(()) }
        });
        assert!(matches!(stopped, Err(LinkError::Timeout)), "{stopped:?}");
        assert_eq!(partial, b"{}", "the next call continues the line");
        assert_eq!(pull_line_with(&mut reader, &mut partial, |_| Ok(())).unwrap().unwrap(), b"{}");
        assert_eq!(pull_line_with(&mut reader, &mut partial, |_| Ok(())).unwrap().unwrap(), b"x");
        assert!(pull_line_with(&mut reader, &mut partial, |_| Ok(())).unwrap().is_none());
    }

    #[test]
    fn a_connect_is_tried_again_while_the_queue_is_full_and_until_the_deadline() {
        let full = || std::io::Error::from(std::io::ErrorKind::WouldBlock);
        let mut tries = 0;
        let connected = connect_before(Instant::now() + Duration::from_secs(3600), || {
            tries += 1;
            if tries < 3 { Err(full()) } else { Ok(tries) }
        });
        assert_eq!(connected, Ok(3));
        assert_eq!(connect_before(Instant::now(), || Err::<(), _>(full())), Err(LinkError::Timeout));

        let mut tries = 0;
        let refused = connect_before(Instant::now() + Duration::from_secs(3600), || {
            tries += 1;
            Err::<(), _>(std::io::ErrorKind::ConnectionRefused.into())
        });
        assert!(matches!(refused, Err(LinkError::Io(_))), "{refused:?}");
        assert_eq!(tries, 1, "only a full queue is worth another try");
    }

    #[test]
    fn a_socket_path_with_a_nul_character_is_refused() {
        for path in ["\0name", "/tmp/a\0b"] {
            assert!(matches!(connect_unix(path, Duration::from_secs(5)), Err(LinkError::Invalid(_))), "{path:?}");
        }
    }

    // Other systems refuse a connection to a full queue at once.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_connect_to_a_full_queue_ends_with_the_time_limit() {
        use socket2::{Domain, SockAddr, Socket, Type};

        let path = sock_path("full");
        let listener = Socket::new(Domain::UNIX, Type::STREAM, None).unwrap();
        listener.bind(&SockAddr::unix(&path).unwrap()).unwrap();
        // The queue has room for one connection.
        listener.listen(0).unwrap();
        let text = path.to_str().unwrap();
        let _first = connect_unix(text, Duration::from_secs(5)).unwrap();
        let second = connect_unix(text, Duration::from_millis(20));
        assert!(matches!(second, Err(LinkError::Timeout)), "{second:?}");
        let _accepted = listener.accept().unwrap();
        assert!(connect_unix(text, Duration::from_secs(5)).is_ok(), "there is room again");
        std::fs::remove_file(&path).unwrap();
    }

    struct Peer {
        path: PathBuf,
        record: InstanceRecord,
        join: Option<JoinHandle<()>>,
    }

    impl Drop for Peer {
        fn drop(&mut self) {
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn sock_path(label: &str) -> PathBuf {
        let mut bytes = [0u8; 4];
        getrandom::getrandom(&mut bytes).unwrap();
        std::env::temp_dir().join(format!("cl-{label}-{}", crate::auth::encode_hex(&bytes)))
    }

    fn peer<F>(label: &str, script: F) -> Peer
    where
        F: FnOnce(UnixStream, InstanceRecord) + Send + 'static,
    {
        let path = sock_path(label);
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let endpoint = Endpoint::Unix { path: path.to_str().unwrap().to_string() };
        let record = InstanceRecord::new("effectcraft", "0.8.3", 4242, endpoint).unwrap();
        let moved = record.clone();
        let join = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            stream.set_write_timeout(Some(Duration::from_secs(10))).unwrap();
            script(stream, moved);
        });
        Peer { path, record, join: Some(join) }
    }

    fn read_req(reader: &mut BufReader<UnixStream>) -> Value {
        let bytes = crate::wire::read_line(reader, crate::wire::MAX_LINE).unwrap().expect("peer eof");
        serde_json::from_slice(&bytes).unwrap()
    }

    fn write_val(reader: &mut BufReader<UnixStream>, value: &Value) {
        crate::wire::write_line(reader.get_mut(), value).unwrap();
    }

    fn accept_auth(reader: &mut BufReader<UnixStream>, token: &str) {
        let req = read_req(reader);
        assert_eq!(req["method"], "auth");
        assert_eq!(req["id"], json!(0));
        assert_eq!(req["params"]["token"], token);
        // Key order differs from serde_json's BTreeMap on purpose.
        reader.get_mut().write_all(b"{\"result\":{\"authenticated\":true},\"ok\":true,\"id\":0}\n").unwrap();
        reader.get_mut().flush().unwrap();
    }

    #[test]
    fn auth_then_call_parses_the_result() {
        let server = peer("call", |stream, record| {
            let mut reader = BufReader::new(stream);
            accept_auth(&mut reader, &record.token);
            let req = read_req(&mut reader);
            assert_eq!(req["method"], "engine.execute");
            assert_eq!(req["id"], json!(1));
            assert_eq!(req["params"]["command"], "ping");
            let id = req["id"].clone();
            write_val(&mut reader, &crate::wire::reply_ok(&id, json!({"pong": true})));
        });
        let mut client = Client::connect(&server.record).unwrap();
        let result = client.call("engine.execute", json!({"command": "ping"})).unwrap();
        assert_eq!(result, json!({"pong": true}));
    }

    #[test]
    fn auth_write_error_reports_a_capacity_refusal_queued_before_close() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        for refusal in [wire::TOO_MANY_CONNECTIONS, wire::TOO_MANY_UNAUTHENTICATED] {
            let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (mut peer, _) = listener.accept().unwrap();
            wire::write_line(&mut peer, &json!({"ok": false, "error": refusal})).unwrap();
            drop(peer);
            // Makes the write of the auth line fail.
            client.shutdown(std::net::Shutdown::Write).unwrap();

            let mut reader = BufReader::new(Transport::Tcp(client));
            let err = authenticate(&mut reader, "token", Instant::now() + Duration::from_secs(wire::REPLY_DEADLINE_SECS)).unwrap_err();
            assert!(matches!(&err, LinkError::Busy(text) if text == refusal), "{err:?}");
        }
        // Without a refusal the write's own error is returned.
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        drop(listener.accept().unwrap());
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let err = authenticate(&mut BufReader::new(Transport::Tcp(client)), "token", Instant::now() + Duration::from_secs(wire::REPLY_DEADLINE_SECS))
            .unwrap_err();
        assert!(matches!(err, LinkError::Io(_)), "{err:?}");
    }

    #[test]
    fn event_line_before_the_reply_is_returned_by_next_event() {
        let server = peer("ev", |stream, record| {
            let mut reader = BufReader::new(stream);
            accept_auth(&mut reader, &record.token);
            let req = read_req(&mut reader);
            let id = req["id"].clone();
            write_val(&mut reader, &json!({"event": "doc.changed", "seq": 4, "data": {"doc_id": "abc"}}));
            write_val(&mut reader, &crate::wire::reply_ok(&id, json!({"n": 1})));
        });
        let mut client = Client::connect(&server.record).unwrap();
        assert!(client.next_event(Some(Duration::ZERO)).unwrap().is_none());
        let result = client.call("link.focus", json!({})).unwrap();
        assert_eq!(result, json!({"n": 1}));
        let event = client.next_event(Some(Duration::ZERO)).unwrap().expect("buffered event");
        assert_eq!(event.event, "doc.changed");
        assert_eq!(event.seq, 4);
        assert_eq!(event.data, json!({"doc_id": "abc"}));
        assert!(client.next_event(Some(Duration::ZERO)).unwrap().is_none());
    }

    #[test]
    fn queued_events_are_read_after_the_peer_has_closed() {
        let mut server = peer("closed", |stream, record| {
            let mut reader = BufReader::new(stream);
            accept_auth(&mut reader, &record.token);
            for seq in [1, 2] {
                write_val(&mut reader, &json!({"event": "doc.changed", "seq": seq, "data": {}}));
            }
        });
        let mut client = Client::connect(&server.record).unwrap();
        server.join.take().unwrap().join().unwrap();
        for seq in [1, 2] {
            let event = client.next_event(Some(Duration::from_secs(10))).unwrap().expect("queued event after peer close");
            assert_eq!(event.seq, seq);
        }
        assert!(matches!(client.next_event(Some(Duration::from_secs(10))), Err(LinkError::Closed)));
    }

    #[test]
    fn reconnect_sends_auth_again() {
        let path = sock_path("re");
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let endpoint = Endpoint::Unix { path: path.to_str().unwrap().to_string() };
        let record = InstanceRecord::new("effectcraft", "0.8.3", 4242, endpoint).unwrap();
        let token = record.token.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let join = std::thread::spawn(move || {
            for _ in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                let mut reader = BufReader::new(stream);
                let req = read_req(&mut reader);
                tx.send(req).unwrap();
                write_val(&mut reader, &crate::wire::auth_success(&json!(0)));
            }
        });
        let mut client = Client::connect(&record).unwrap();
        client.reconnect().unwrap();
        // The peer takes no third connection, so only the client's own limit ends this one.
        client.reply_timeout = Duration::ZERO;
        assert!(matches!(client.reconnect(), Err(LinkError::Timeout)));
        drop(client);
        let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let second = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(first["method"], "auth");
        assert_eq!(second["method"], "auth");
        assert_eq!(first["params"]["token"], token);
        assert_eq!(second["params"]["token"], token);
        join.join().unwrap();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn failed_auth_reply_is_auth() {
        let server = peer("bad", |stream, _record| {
            let mut reader = BufReader::new(stream);
            let _req = read_req(&mut reader);
            write_val(&mut reader, &crate::wire::auth_failure());
        });
        let err = match Client::connect(&server.record) {
            Err(err) => err,
            Ok(_client) => panic!("connect should fail auth"),
        };
        assert!(matches!(err, LinkError::Auth), "{err}");
    }

    /// A server without a free slot is busy: the token was not looked at.
    #[test]
    fn a_reply_that_no_slot_is_free_is_busy() {
        for (label, text) in [("full", "too many control connections"), ("waiting", "too many unauthenticated connections")] {
            let server = peer(label, move |stream, _record| {
                let mut reader = BufReader::new(stream);
                let _req = read_req(&mut reader);
                write_val(&mut reader, &json!({"ok": false, "error": text}));
            });
            let err = Client::connect(&server.record).err();
            assert!(matches!(&err, Some(LinkError::Busy(why)) if why == text), "{err:?}");
        }
    }

    #[test]
    fn closed_before_auth_reply_is_auth() {
        let server = peer("eof", |stream, _record| {
            let mut reader = BufReader::new(stream);
            let _req = read_req(&mut reader);
            drop(reader);
        });
        let err = match Client::connect(&server.record) {
            Err(err) => err,
            Ok(_client) => panic!("connect should fail when the peer closes"),
        };
        assert!(matches!(err, LinkError::Auth), "{err}");
    }

    #[test]
    fn hello_pid_mismatch_is_mismatch() {
        let server = peer("hi", |stream, record| {
            let mut reader = BufReader::new(stream);
            accept_auth(&mut reader, &record.token);
            let req = read_req(&mut reader);
            assert_eq!(req["method"], "link.hello");
            let id = req["id"].clone();
            let result = json!({
                "app": "effectcraft",
                "app_version": "0.8.3",
                "pid": 4243,
                "instance": record.instance,
                "protocol": 1,
            });
            write_val(&mut reader, &crate::wire::reply_ok(&id, result));
        });
        let mut client = Client::connect(&server.record).unwrap();
        let identity = HelloClient {
            app: "filmcraft".into(),
            app_version: "0.9.1".into(),
            pid: std::process::id(),
            instance: "11111111-1111-4111-8111-111111111111".into(),
            protocol_min: wire::PROTOCOL_MIN,
            protocol_max: wire::PROTOCOL_MAX,
        };
        let err = client.hello(&identity).unwrap_err();
        match err {
            LinkError::Mismatch { field, expected, got } => {
                assert_eq!(field, "pid");
                assert_eq!(expected, "4242");
                assert_eq!(got, "4243");
            }
            other => panic!("expected mismatch, got {other}"),
        }
    }

    #[test]
    fn an_error_with_a_field_of_the_wrong_type_is_not_a_refusal() {
        let split = |error: Value| split_reply(&json!({"id": 1, "ok": false, "error": error}));
        let refusal = split(json!({"code": "busy", "message": "later", "data": {"slots": 2}})).unwrap().unwrap_err();
        assert_eq!((refusal.code.as_str(), refusal.message.as_str(), &refusal.data["slots"]), ("busy", "later", &json!(2)));
        let short = split(json!({"code": "busy", "data": null})).unwrap().unwrap_err();
        assert_eq!((short.code.as_str(), short.message.as_str(), short.data.len()), ("busy", "", 0));
        assert_eq!(split(json!("plain")).unwrap().unwrap_err().message, "plain");
        for error in [
            json!({"message": "no code"}),
            json!({"code": 7, "message": "later"}),
            json!({"code": "busy", "message": 7}),
            json!({"code": "busy", "data": [1]}),
            json!(7),
        ] {
            assert!(matches!(split(error.clone()), Err(LinkError::Invalid(_))), "{error}");
        }
    }

    #[test]
    fn error_object_and_string_map_onto_link_error() {
        let server = peer("err", |stream, record| {
            let mut reader = BufReader::new(stream);
            accept_auth(&mut reader, &record.token);
            for _ in 0..3 {
                let req = read_req(&mut reader);
                let id = req["id"].clone();
                let method = req["method"].as_str().unwrap().to_string();
                let error = match method.as_str() {
                    "proto" => json!({"code": "protocol_unsupported", "message": "no", "data": {"server_min": 2, "server_max": 5}}),
                    "text" => json!("no such method"),
                    "params" => json!({"code": "bad_params", "message": "missing command", "data": {}}),
                    other => panic!("unexpected method {other}"),
                };
                write_val(&mut reader, &json!({"id": id, "ok": false, "error": error}));
            }
        });
        let mut client = Client::connect(&server.record).unwrap();
        match client.call("proto", json!({})).unwrap_err() {
            LinkError::Protocol { server_min, server_max } => {
                assert_eq!(server_min, 2);
                assert_eq!(server_max, 5);
            }
            other => panic!("{other}"),
        }
        match client.call("text", json!({})).unwrap_err() {
            LinkError::Invalid(text) => assert_eq!(text, "no such method"),
            other => panic!("{other}"),
        }
        match client.call("params", json!({})).unwrap_err() {
            LinkError::BadParams(text) => assert_eq!(text, "missing command"),
            other => panic!("{other}"),
        }
    }

    #[test]
    fn next_event_resumes_a_line_cut_short_by_a_timeout() {
        let server = peer("split", |stream, record| {
            let mut reader = BufReader::new(stream);
            accept_auth(&mut reader, &record.token);
            let out = reader.get_mut();
            out.write_all(b"{\"event\":\"doc.changed\",\"seq\":9,").unwrap();
            out.flush().unwrap();
            std::thread::sleep(Duration::from_millis(600));
            out.write_all(b"\"data\":{\"doc_id\":\"abc\"}}\n").unwrap();
            out.flush().unwrap();
            std::thread::sleep(Duration::from_millis(300));
        });
        let mut client = Client::connect(&server.record).unwrap();
        assert!(client.next_event(Some(Duration::from_millis(200))).unwrap().is_none());
        let event = client.next_event(Some(Duration::from_secs(5))).unwrap().expect("the whole event");
        assert_eq!(event.event, "doc.changed");
        assert_eq!(event.seq, 9);
        assert_eq!(event.data, json!({"doc_id": "abc"}));
    }

    #[test]
    fn next_event_times_out_when_the_peer_is_quiet() {
        let server = peer("wait", |stream, record| {
            let mut reader = BufReader::new(stream);
            accept_auth(&mut reader, &record.token);
            std::thread::sleep(Duration::from_millis(800));
        });
        let mut client = Client::connect(&server.record).unwrap();
        let started = Instant::now();
        // The peer closes after 800 ms. A `next_event` that ignores its 300 ms timeout reads until
        // that close and fails with `Closed` instead of returning `None`.
        let got = client.next_event(Some(Duration::from_millis(300)));
        let elapsed = started.elapsed();
        assert!(matches!(got, Ok(None)), "{got:?}");
        assert!(elapsed >= Duration::from_millis(200), "returned too fast: {elapsed:?}");
    }
}
