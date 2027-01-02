//! A JSON-lines client for integration tests and CLIs.

use std::io::{BufRead, BufReader, BufWriter, ErrorKind, Write};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::protocol::REPLY_DEADLINE;
use crate::security::{AUTH_METHOD, CHALLENGE_METHOD, IO_TIMEOUT, ProofRole, generate_nonce, handshake_proof, proof_matches};

/// How long a call waits for its reply: the server's [`REPLY_DEADLINE`] plus a margin, so the
/// server's own timeout error arrives before the client gives up.
pub const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(REPLY_DEADLINE.as_secs() + 5);

/// How long [`ControlClient::connect`] waits for the connection: 800 ms, as the server is on loopback only.
pub const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(800);

/// The longest reply line a client reads: 256 MiB. A longer one is an error and closes the connection.
pub const MAX_REPLY_BYTES: u64 = 256 << 20;

/// How often a wait asks whether the caller cancelled it.
const CANCEL_POLL: Duration = Duration::from_millis(100);
/// The most bytes of a request that are encoded ahead of the socket, and the most handed to it at once.
const SEND_CHUNK: usize = 64 << 10;
/// The pauses while the socket takes no more bytes: the first one, and the longest one they double to.
const SEND_PAUSE: (Duration, Duration) = (Duration::from_millis(1), Duration::from_millis(16));
/// How long a client reads for the reason after the server closed the connection on a request.
const REFUSAL_WAIT: Duration = Duration::from_secs(1);
/// The error of a wait that the caller cancelled.
const CANCELLED: &str = "cancelled";
/// The error of a reply that did not arrive in time.
const REPLY_LATE: &str = "timed out waiting for the reply";

/// Why [`ControlClient::connect`] failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConnectError {
    /// A socket or read failure: the server was not reached.
    Transport(String),
    /// The server answered the sign-in with an error, or (with [`ControlClient::connect_challenged`]) did not prove it
    /// holds the token.
    Refused(String),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::Transport(why) | ConnectError::Refused(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for ConnectError {}

/// One authenticated connection.
pub struct ControlClient {
    broken: bool,
    /// The connection's one socket, read through this buffer; see [`ControlClient::socket`].
    reader: BufReader<std::net::TcpStream>,
    next_id: u64,
}

impl ControlClient {
    /// True after a transport failure closed the connection; an error reply leaves it false, also when the server
    /// refused a request before all of it was sent and closed the connection (then [`Self::is_usable`] is false). A
    /// caller tells a lost connection from a refused request and never replays a mutation.
    pub fn is_broken(&self) -> bool {
        self.broken
    }

    /// Whether a call can be sent now: false when the connection is broken, the server closed it,
    /// or it holds bytes no call asked for (a server that says why it closes), as no reply to the
    /// next call could be read from it. Every call checks this before it sends and, when false,
    /// closes the connection and fails with nothing sent; a caller reconnects instead.
    pub fn is_usable(&self) -> bool {
        if self.broken || !self.reader.buffer().is_empty() || self.socket().set_nonblocking(true).is_err() {
            return false;
        }
        let probe = self.socket().peek(&mut [0]);
        self.socket().set_nonblocking(false).is_ok() && probe.is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
    }

    /// Connect, send `{"id": 1, "method": "auth", "params": {"token": token}}` and read one reply line, for at most
    /// [`CALL_TIMEOUT`]; `Err` with the reply's `error` text as `Refused` when it isn't `ok`, or the I/O error's
    /// message as `Transport`. A line the server wrote before the request (a refusal at accept) is the reply, and nothing is sent.
    pub fn connect(addr: SocketAddr, token: &str) -> Result<Self, ConnectError> {
        Self::open(addr, Limits::default())?.sign_in(token, Limits::default())
    }

    /// As [`Self::connect`], but gives up at `deadline`, or with `Transport("cancelled")` when `cancelled()` turns
    /// true. It asks before it connects and then about every 100 ms while it waits for the server's answer; the
    /// connection itself takes at most [`CONNECT_TIMEOUT`]. Later calls are not limited by `deadline`.
    pub fn connect_until(addr: SocketAddr, token: &str, deadline: Instant, cancelled: &dyn Fn() -> bool) -> Result<Self, ConnectError> {
        let limits = Limits { deadline: Some(deadline), cancelled: Some(cancelled) };
        Self::open(addr, limits)?.sign_in(token, limits)
    }

    /// [`Self::connect`] with the challenge handshake ([`crate::security::ServerHandshake`]): sends
    /// `auth.challenge {clientNonce}`, checks that the answer's `serverProof` was made with `token`, and only then sends
    /// `auth {proof}`. Neither the token nor anything derived from it reaches a listener that doesn't hold the token,
    /// such as another program that took the port of an app that quit. A server that doesn't prove it holds the token
    /// is `Refused`, and the connection is closed before the client's proof is sent.
    pub fn connect_challenged(addr: SocketAddr, token: &str) -> Result<Self, ConnectError> {
        Self::open(addr, Limits::default())?.sign_in_challenged(token, Limits::default())
    }

    /// [`Self::connect_challenged`] with the `deadline` and `cancelled` of [`Self::connect_until`]. The one deadline
    /// covers both answers of the handshake.
    pub fn connect_challenged_until(addr: SocketAddr, token: &str, deadline: Instant, cancelled: &dyn Fn() -> bool) -> Result<Self, ConnectError> {
        let limits = Limits { deadline: Some(deadline), cancelled: Some(cancelled) };
        Self::open(addr, limits)?.sign_in_challenged(token, limits)
    }

    /// Connects to `addr` within `limits`, without signing in.
    fn open(addr: SocketAddr, limits: Limits<'_>) -> Result<Self, ConnectError> {
        if limits.cancelled.is_some_and(|cancelled| cancelled()) {
            return Err(ConnectError::Transport(CANCELLED.into()));
        }
        let io = |e: std::io::Error| ConnectError::Transport(e.to_string());
        let left = limits.by(CONNECT_TIMEOUT).saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ConnectError::Transport("timed out connecting".into()));
        }
        let stream = std::net::TcpStream::connect_timeout(&addr, left).map_err(io)?;
        Self::over(stream).map_err(io)
    }

    /// A client over a connected `stream`, not yet signed in.
    fn over(stream: std::net::TcpStream) -> std::io::Result<Self> {
        stream.set_read_timeout(Some(CALL_TIMEOUT))?;
        Ok(Self { broken: false, reader: BufReader::new(stream), next_id: 2 })
    }

    /// The socket the reader reads, which requests are written to as well. A `try_clone` of it would be inheritable
    /// on Windows (rust-lang/rust#70719), so a child process started while the client was connected would hold the
    /// connection open after the client was dropped.
    fn socket(&self) -> &std::net::TcpStream {
        self.reader.get_ref()
    }

    /// Sends the sign-in and reads its answer. A server that refuses the connection at once (over its connection
    /// limit) writes why before any request: that line answers the sign-in, which is then not sent, so only its
    /// error counts.
    fn sign_in(mut self, token: &str, limits: Limits<'_>) -> Result<Self, ConnectError> {
        let auth = if self.is_usable() {
            self.round_trip(1, AUTH_METHOD, json!({"token": token}), limits)
        } else {
            self.read_reply(1, limits.patience(CALL_TIMEOUT, REPLY_LATE)).and_then(|_| Err(Failure::Io("reply before the sign-in".into())))
        };
        match auth {
            Ok(_) => Ok(self),
            Err(Failure::Reply(why)) => Err(ConnectError::Refused(why)),
            Err(Failure::Io(why)) => {
                self.close();
                Err(ConnectError::Transport(why))
            }
        }
    }

    /// The challenge handshake of [`Self::connect_challenged`]: request 0 is the challenge, request 1 the proof.
    fn sign_in_challenged(mut self, token: &str, limits: Limits<'_>) -> Result<Self, ConnectError> {
        let refused = |mut client: Self, why: &str| {
            client.close();
            Err(ConnectError::Refused(why.to_owned()))
        };
        let client_nonce = match generate_nonce() {
            Ok(nonce) => nonce,
            Err(e) => return refused(self, &e.to_string()),
        };
        let challenge = if self.is_usable() {
            self.round_trip(0, CHALLENGE_METHOD, json!({"clientNonce": client_nonce}), limits)
        } else {
            self.read_reply(0, limits.patience(CALL_TIMEOUT, REPLY_LATE)).and_then(|_| Err(Failure::Io("reply before the sign-in".into())))
        };
        let challenge = match challenge {
            Ok(challenge) => challenge,
            Err(Failure::Reply(why)) => return refused(self, &why),
            Err(Failure::Io(why)) => {
                self.close();
                return Err(ConnectError::Transport(why));
            }
        };
        let field = |name: &str| challenge.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
        let (server_nonce, server_proof) = (field("serverNonce"), field("serverProof"));
        if !proof_matches(token, ProofRole::Server, &client_nonce, &server_nonce, &server_proof) {
            return refused(self, "the server did not prove it holds the token");
        }
        let proof = match handshake_proof(token, ProofRole::Client, &client_nonce, &server_nonce) {
            Ok(proof) => proof,
            Err(e) => return refused(self, &e.to_string()),
        };
        match self.round_trip(1, AUTH_METHOD, json!({"proof": proof}), limits) {
            Ok(_) => Ok(self),
            Err(Failure::Reply(why)) => Err(ConnectError::Refused(why)),
            Err(Failure::Io(why)) => {
                self.close();
                Err(ConnectError::Transport(why))
            }
        }
    }

    /// Send `{"id": n, "method", "params"}` as one line (ids count up from 2) and read the reply
    /// line with that id (replies to other ids are skipped); `Ok(result)` (`null` when absent) for
    /// `"ok": true`, `Err(error)` otherwise. The reply has [`CALL_TIMEOUT`] to arrive, counted from when the request
    /// has been sent, and a server that reads none of the request for [`IO_TIMEOUT`] ends the call. After an I/O error
    /// or a timeout the connection is closed and every later call fails, so a late reply can't answer the wrong call.
    /// When the server refuses the request before all of it was sent, `Err` has its refusal, if that can still be read:
    /// Windows drops it when the server resets the connection. The connection is closed then.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.call_with(method, params, Limits::default())
    }

    /// As [`ControlClient::call`], but gives up with `Err("cancelled")` and closes the connection when `cancelled()`
    /// is true. It asks before it sends anything, and then about every 100 ms while it sends the request and waits for
    /// the reply.
    pub fn call_until(&mut self, method: &str, params: Value, cancelled: &dyn Fn() -> bool) -> Result<Value, String> {
        self.call_with(method, params, Limits { deadline: None, cancelled: Some(cancelled) })
    }

    fn call_with(&mut self, method: &str, params: Value, limits: Limits<'_>) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.exchange(id, method, params, limits)
    }

    fn exchange(&mut self, id: u64, method: &str, params: Value, limits: Limits<'_>) -> Result<Value, String> {
        if !self.is_usable() {
            self.close();
            return Err("connection closed".into());
        }
        let result = self.round_trip(id, method, params, limits);
        if matches!(result, Err(Failure::Io(_))) {
            self.close();
        }
        result.map_err(|f| match f {
            Failure::Io(e) | Failure::Reply(e) => e,
        })
    }

    fn close(&mut self) {
        self.broken = true;
        let _ = self.socket().shutdown(std::net::Shutdown::Both);
    }

    fn round_trip(&mut self, id: u64, method: &str, params: Value, limits: Limits<'_>) -> Result<Value, Failure> {
        self.send(id, &json!({"id": id, "method": method, "params": params}), limits)?;
        self.read_reply(id, limits.patience(CALL_TIMEOUT, REPLY_LATE))
    }

    /// Sends `request`, which has the id `id`, as one line, and encodes it while it goes out. It fails once the socket
    /// has taken nothing for [`IO_TIMEOUT`] or `limits` end it, and the connection is then unusable, as part of the
    /// line may have been sent. `limits` are asked before the first byte.
    fn send(&mut self, id: u64, request: &Value, limits: Limits<'_>) -> Result<(), Failure> {
        let io = |e: std::io::Error| Failure::Io(e.to_string());
        self.socket().set_nonblocking(true).map_err(io)?;
        let patience = Patience { asked: None, ..limits.patience(IO_TIMEOUT, "timed out sending the request") };
        let sending = Sending { socket: self.socket(), limits, patience, pause: SEND_PAUSE.0, answered: false };
        let mut out = BufWriter::with_capacity(SEND_CHUNK, sending);
        let sent =
            serde_json::to_writer(&mut out, request).map_err(std::io::Error::from).and_then(|()| out.write_all(b"\n")).and_then(|()| out.flush());
        // Dropping the writer would send what a failed request left in its buffer.
        let (Sending { answered, .. }, _) = out.into_parts();
        match sent {
            Ok(()) => self.socket().set_nonblocking(false).map_err(io),
            Err(e) if answered => Err(self.refusal(id, limits, e)),
            Err(e) => Err(io(e)),
        }
    }

    /// Why the request `id` failed after the sending ended with `failed`: the refusal the server sent before it had all
    /// of the request, if one can still be read, which is a line with `"ok": false` and this id or a null one. It ends
    /// the connection, as part of the request was sent, and leaves it unbroken ([`Self::is_broken`]). Otherwise
    /// `failed`, or the cancel that ended the reading.
    fn refusal(&mut self, id: u64, limits: Limits<'_>, failed: std::io::Error) -> Failure {
        let failed = Failure::Io(failed.to_string());
        if self.socket().set_nonblocking(false).is_err() {
            return failed;
        }
        match self.read_answer(id, limits.patience(REFUSAL_WAIT, REPLY_LATE)) {
            Ok(answer) if answer.get("id").is_some() && answer.get("ok") == Some(&Value::Bool(false)) => {
                let _ = self.socket().shutdown(std::net::Shutdown::Both);
                Failure::Reply(error_text(&answer))
            }
            Err(Failure::Io(why)) if why == CANCELLED => Failure::Io(why),
            _ => failed,
        }
    }

    /// The result in the answer to the request `id`, or its error.
    fn read_reply(&mut self, id: u64, patience: Patience<'_>) -> Result<Value, Failure> {
        let mut answer = self.read_answer(id, patience)?;
        if answer.get("ok") == Some(&Value::Bool(true)) {
            Ok(answer.get_mut("result").map(Value::take).unwrap_or(Value::Null))
        } else {
            Err(Failure::Reply(error_text(&answer)))
        }
    }

    /// Reads reply lines until the one with `id`, or with a null id (the server's answer to an unparseable line or a
    /// refused connection). `patience` covers the whole wait, the lines of other ids included.
    fn read_answer(&mut self, id: u64, mut patience: Patience<'_>) -> Result<Value, Failure> {
        loop {
            let line = self.read_line(&mut patience)?;
            let answer: Value = serde_json::from_str(&line).map_err(|e| Failure::Io(format!("bad reply: {e}")))?;
            // Any other id is that of an earlier request.
            if answer.get("id").is_none_or(|got| got.is_null() || got == &json!(id)) {
                return Ok(answer);
            }
        }
    }

    /// One reply line with its newline. Each wait for bytes is one step of `patience`, so a line that arrives in many
    /// small parts ends with it too. The end of the patience is a transport failure: the connection closes, and a late
    /// reply can't answer the next call.
    fn read_line(&mut self, patience: &mut Patience<'_>) -> Result<String, Failure> {
        let io = |e: std::io::Error| Failure::Io(e.to_string());
        let mut line = Vec::new();
        loop {
            let wait = patience.step().map_err(Failure::Io)?;
            if self.reader.buffer().is_empty() {
                // macOS refuses the option once the server has reset the connection, while a line sent before that can
                // still be read. The peek then returns at once.
                let _ = self.socket().set_read_timeout(Some(wait));
                match self.socket().peek(&mut [0]) {
                    Ok(_) => {}
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => continue,
                    Err(e) => return Err(io(e)),
                }
            }
            let arrived = match self.reader.fill_buf() {
                Ok(arrived) => arrived,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(io(e)),
            };
            if arrived.is_empty() {
                let why = if line.is_empty() { "connection closed" } else { "reply cut off before its end" };
                return Err(Failure::Io(why.into()));
            }
            let end = arrived.iter().position(|&byte| byte == b'\n');
            let taken = end.map_or(arrived.len(), |at| at + 1);
            line.extend_from_slice(arrived.get(..taken).unwrap_or(arrived));
            self.reader.consume(taken);
            if line.len() as u64 > MAX_REPLY_BYTES {
                return Err(Failure::Io(format!("reply longer than {MAX_REPLY_BYTES} bytes")));
            }
            if end.is_some() {
                return String::from_utf8(line).map_err(|e| Failure::Io(format!("bad reply: {e}")));
            }
        }
    }
}

/// The text of an error reply. An app may answer a refusal as an object (`{error, detail, next}`); it is kept as its
/// JSON text.
fn error_text(reply: &Value) -> String {
    match reply.get("error") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => "request failed".to_string(),
        Some(other) => other.to_string(),
    }
}

/// The socket while a request is written to it. The socket does not block meanwhile: a write that times out on
/// Windows does not tell how much of it was sent.
struct Sending<'a> {
    socket: &'a std::net::TcpStream,
    limits: Limits<'a>,
    /// Starts again whenever the socket takes bytes.
    patience: Patience<'a>,
    /// The next pause while the socket takes no bytes.
    pause: Duration,
    /// Whether the writing ended because the server closed the connection or sent a line, which may be a refusal.
    answered: bool,
}

impl Write for Sending<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        loop {
            let wait = self.patience.step().map_err(std::io::Error::other)?;
            match self.socket.write(bytes.get(..SEND_CHUNK).unwrap_or(bytes)) {
                Ok(0) => return Err(std::io::Error::other("connection closed")),
                Ok(sent) => {
                    self.patience.deadline = self.limits.by(IO_TIMEOUT);
                    self.pause = SEND_PAUSE.0;
                    return Ok(sent);
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    // A server that refuses the request may stop reading it and keep the connection open.
                    if self.socket.peek(&mut [0]).is_ok_and(|waiting| waiting > 0) {
                        self.answered = true;
                        return Err(std::io::Error::other("the server answered before the whole request was sent"));
                    }
                    std::thread::sleep(self.pause.min(wait));
                    self.pause = (self.pause * 2).min(SEND_PAUSE.1);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => {
                    self.answered = true;
                    return Err(e);
                }
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What ends a sign-in or a call early, beside the client's own time limits.
#[derive(Clone, Copy, Default)]
struct Limits<'a> {
    deadline: Option<Instant>,
    cancelled: Option<&'a dyn Fn() -> bool>,
}

impl<'a> Limits<'a> {
    /// `time` from now, or the deadline when that is earlier.
    fn by(&self, time: Duration) -> Instant {
        let end = Instant::now() + time;
        self.deadline.map_or(end, |deadline| deadline.min(end))
    }

    /// The patience for one wait of at most `time`, which fails with `late` when it runs out.
    fn patience(&self, time: Duration, late: &'static str) -> Patience<'a> {
        Patience { deadline: self.by(time), late, cancelled: self.cancelled, asked: Some(Instant::now()) }
    }
}

/// How much longer a wait on the socket may go on.
struct Patience<'a> {
    deadline: Instant,
    /// The error when the deadline has passed.
    late: &'static str,
    cancelled: Option<&'a dyn Fn() -> bool>,
    /// When the wait began, or `cancelled` was last asked. Without a time, the first step asks.
    asked: Option<Instant>,
}

impl Patience<'_> {
    /// How long the next step of the wait may take, never zero, or why the wait is over. It asks `cancelled` when
    /// [`CANCEL_POLL`] has passed, also while bytes keep moving.
    fn step(&mut self) -> Result<Duration, String> {
        let mut step = Duration::MAX;
        if let Some(cancelled) = self.cancelled {
            let mut waited = self.asked.map_or(CANCEL_POLL, |asked| asked.elapsed());
            if waited >= CANCEL_POLL {
                if cancelled() {
                    return Err(CANCELLED.into());
                }
                self.asked = Some(Instant::now());
                waited = Duration::ZERO;
            }
            step = CANCEL_POLL.saturating_sub(waited).max(Duration::from_millis(1));
        }
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() { Err(self.late.into()) } else { Ok(left.min(step)) }
    }
}

/// Why a round trip failed: the transport (the connection is then unusable) or an error reply.
enum Failure {
    Io(String),
    Reply(String),
}

#[cfg(all(test, feature = "ui"))]
#[path = "client_tests.rs"]
pub(crate) mod client_tests;
