//! A JSON-lines client for integration tests and CLIs.

use std::io::{BufRead, BufReader, Write};
use std::net::SocketAddr;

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
    /// The most one call may take to be answered, however its reply arrives ([`CALL_TIMEOUT`]).
    call_timeout: std::time::Duration,
}

impl ControlClient {
    /// True after a transport failure closed the connection; an error reply leaves it false. A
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

    /// Connect (read timeout [`CALL_TIMEOUT`]), send
    /// `{"id": 1, "method": "auth", "params": {"token": token}}` and read one reply line; `Err` with
    /// the reply's `error` text as `Refused` when it isn't `ok`, or the I/O error's message as `Transport`.
    /// A line the server wrote before the request (a refusal at accept) is the reply, and nothing is sent.
    pub fn connect(addr: SocketAddr, token: &str) -> Result<Self, ConnectError> {
        let io = |e: std::io::Error| ConnectError::Transport(e.to_string());
        let stream = std::net::TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(io)?;
        Self::over(stream).map_err(io)?.sign_in(token)
    }

    /// [`Self::connect`] with the challenge handshake ([`crate::security::ServerHandshake`]): sends
    /// `auth.challenge {clientNonce}`, checks that the answer's `serverProof` was made with `token`, and only then sends
    /// `auth {proof}`. Neither the token nor anything derived from it reaches a listener that doesn't hold the token,
    /// such as another program that took the port of an app that quit. A server that doesn't prove it holds the token
    /// is `Refused`, and the connection is closed before the client's proof is sent.
    pub fn connect_challenged(addr: SocketAddr, token: &str) -> Result<Self, ConnectError> {
        let io = |e: std::io::Error| ConnectError::Transport(e.to_string());
        let stream = std::net::TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(io)?;
        Self::over(stream).map_err(io)?.sign_in_challenged(token)
    }

    /// A client over a connected `stream`, not yet signed in.
    fn over(stream: std::net::TcpStream) -> std::io::Result<Self> {
        stream.set_read_timeout(Some(CALL_TIMEOUT))?;
        stream.set_write_timeout(Some(IO_TIMEOUT))?;
        Ok(Self { broken: false, reader: BufReader::new(stream), next_id: 2, call_timeout: CALL_TIMEOUT })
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
    fn sign_in(mut self, token: &str) -> Result<Self, ConnectError> {
        let auth = if self.is_usable() {
            self.round_trip(1, AUTH_METHOD, json!({"token": token}), None)
        } else {
            self.read_reply(1, None).and_then(|_| Err(Failure::Io("reply before the sign-in".into())))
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
    fn sign_in_challenged(mut self, token: &str) -> Result<Self, ConnectError> {
        let refused = |mut client: Self, why: &str| {
            client.close();
            Err(ConnectError::Refused(why.to_owned()))
        };
        let client_nonce = match generate_nonce() {
            Ok(nonce) => nonce,
            Err(e) => return refused(self, &e.to_string()),
        };
        let challenge = if self.is_usable() {
            self.round_trip(0, CHALLENGE_METHOD, json!({"clientNonce": client_nonce}), None)
        } else {
            self.read_reply(0, None).and_then(|_| Err(Failure::Io("reply before the sign-in".into())))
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
        match self.round_trip(1, AUTH_METHOD, json!({"proof": proof}), None) {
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
    /// `"ok": true`, `Err(error)` otherwise. After an I/O error or a timeout the connection is
    /// closed and every later call fails, so a late reply can't answer the wrong call.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.call_with(method, params, None)
    }

    /// As [`ControlClient::call`], but gives up with `Err("cancelled")` and closes the connection when `cancelled()`
    /// turns true while it waits for the reply.
    pub fn call_until(&mut self, method: &str, params: Value, cancelled: &dyn Fn() -> bool) -> Result<Value, String> {
        self.call_with(method, params, Some(cancelled))
    }

    fn call_with(&mut self, method: &str, params: Value, cancelled: Option<&dyn Fn() -> bool>) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.exchange(id, method, params, cancelled)
    }

    fn exchange(&mut self, id: u64, method: &str, params: Value, cancelled: Option<&dyn Fn() -> bool>) -> Result<Value, String> {
        if !self.is_usable() {
            self.close();
            return Err("connection closed".into());
        }
        let result = self.round_trip(id, method, params, cancelled);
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

    fn round_trip(&mut self, id: u64, method: &str, params: Value, cancelled: Option<&dyn Fn() -> bool>) -> Result<Value, Failure> {
        let io = |e: std::io::Error| Failure::Io(e.to_string());
        let mut out = self.socket();
        writeln!(out, "{}", json!({"id": id, "method": method, "params": params})).map_err(io)?;
        out.flush().map_err(io)?;
        self.read_reply(id, cancelled)
    }

    /// Reads reply lines until the one with `id`, or with a null id (the server's answer to an unparseable line or a
    /// refused connection). The whole wait, the lines of other ids it skips and a line sent a byte at a time included,
    /// ends at one deadline of [`CALL_TIMEOUT`] after the call.
    fn read_reply(&mut self, id: u64, cancelled: Option<&dyn Fn() -> bool>) -> Result<Value, Failure> {
        let deadline = std::time::Instant::now() + self.call_timeout;
        loop {
            if let Some(cancelled) = cancelled {
                self.wait_for_reply(cancelled, deadline)?;
            }
            let line = self.read_line(deadline)?;
            let mut reply: Value = serde_json::from_str(&line).map_err(|e| Failure::Io(format!("bad reply: {e}")))?;
            // A reply to an earlier request.
            if reply.get("id").is_some_and(|got| !got.is_null() && got != &json!(id)) {
                continue;
            }
            return if reply.get("ok") == Some(&Value::Bool(true)) {
                Ok(reply.get_mut("result").map(Value::take).unwrap_or(Value::Null))
            } else {
                // An app may answer a refusal as an object (`{error, detail, next}`); it is kept as its JSON text.
                let text = match reply.get("error") {
                    Some(Value::String(text)) => text.clone(),
                    Some(Value::Null) | None => "request failed".to_string(),
                    Some(other) => other.to_string(),
                };
                Err(Failure::Reply(text))
            };
        }
    }

    /// One reply line, with its newline, read before `deadline`: each wait on the socket is cut to the time left, so a
    /// peer that sends a byte at a time cannot keep the call waiting past it.
    fn read_line(&mut self, deadline: std::time::Instant) -> Result<String, Failure> {
        let io = |e: std::io::Error| Failure::Io(e.to_string());
        let mut line: Vec<u8> = Vec::new();
        let outcome = loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break Err(Failure::Io("timed out waiting for the reply".into()));
            }
            if let Err(e) = self.socket().set_read_timeout(Some(left)) {
                break Err(io(e));
            }
            let buffered = match self.reader.fill_buf() {
                Ok(buffered) => buffered,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(io(e)),
            };
            if buffered.is_empty() {
                break Err(Failure::Io(if line.is_empty() { "connection closed" } else { "reply cut off before its end" }.into()));
            }
            let (take, done) = match buffered.iter().position(|b| *b == b'\n') {
                Some(i) => (i + 1, true),
                None => (buffered.len(), false),
            };
            line.extend_from_slice(buffered.get(..take).unwrap_or_default());
            self.reader.consume(take);
            if line.len() as u64 > MAX_REPLY_BYTES {
                break Err(Failure::Io(format!("reply longer than {MAX_REPLY_BYTES} bytes")));
            }
            if done {
                break String::from_utf8(line).map_err(|e| Failure::Io(format!("bad reply: {e}")));
            }
        };
        // Back to the connection's usual wait for the next read.
        let _ = self.socket().set_read_timeout(Some(self.call_timeout));
        outcome
    }

    /// Waits until a reply line starts to arrive, asking `cancelled` between short reads, for at most
    /// `deadline`. A cancel is a transport failure, so the connection closes and a late reply can't answer the
    /// next call.
    fn wait_for_reply(&self, cancelled: &dyn Fn() -> bool, deadline: std::time::Instant) -> Result<(), Failure> {
        const POLL: std::time::Duration = std::time::Duration::from_millis(100);
        if !self.reader.buffer().is_empty() {
            return Ok(());
        }
        let io = |e: std::io::Error| Failure::Io(e.to_string());
        self.socket().set_read_timeout(Some(POLL)).map_err(io)?;
        let outcome = loop {
            match self.socket().peek(&mut [0]) {
                Ok(_) => break Ok(()),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    if cancelled() {
                        break Err(Failure::Io("cancelled".into()));
                    }
                    if std::time::Instant::now() >= deadline {
                        break Err(io(e));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => break Err(io(e)),
            }
        };
        self.socket().set_read_timeout(Some(self.call_timeout)).map_err(io)?;
        outcome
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
