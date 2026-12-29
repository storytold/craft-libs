//! Signing in with Google: OAuth 2.0 for installed apps
//! (<https://developers.google.com/identity/protocols/oauth2/native-app>) with PKCE (RFC 7636) and
//! a loopback redirect (RFC 8252 §7.3).
//!
//! The app opens [`SignIn::url`] in the user's browser. After the user allows access, Google sends
//! the browser to `http://127.0.0.1:<port>` with a one-time code; [`SignIn::code_from_callback`]
//! checks it belongs to this sign-in and [`SignIn::exchange`] trades it for [`Tokens`]. The
//! refresh token lasts until the user revokes it (7 days while the consent screen is in Testing);
//! [`refresh`] turns it into a new access token, which lasts about an hour.
//!
//! [`Pkce`], [`random_text`], [`form`], [`parse_query`] and [`Loopback::receive`] name no provider, so a
//! sign-in with another service can use them.

use crate::PublishError;
use crate::http::{Method, Request, Response, Transport};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;

pub const GOOGLE_AUTH_URI: &str = "https://accounts.google.com/o/oauth2/auth";
pub const GOOGLE_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

const AUTH_URIS: &[&str] = &[GOOGLE_AUTH_URI, "https://accounts.google.com/o/oauth2/v2/auth"];
const TOKEN_URIS: &[&str] = &[GOOGLE_TOKEN_URI, "https://www.googleapis.com/oauth2/v4/token"];
const CLIENT_ID_SUFFIX: &str = ".apps.googleusercontent.com";
const MAX_FIELD: usize = 4096;
const DEFAULT_EXPIRY: Duration = Duration::from_secs(3600);

/// A Desktop app OAuth client: the file Google's console downloads (`{"installed": {…}}`).
/// Google treats a desktop client's secret as public, but it still stays out of `Debug` output.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ClientConfig {
    pub client_id: String,
    pub client_secret: String,
    pub auth_uri: String,
    pub token_uri: String,
}

impl std::fmt::Debug for ClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientConfig")
            .field("client_id", &self.client_id)
            .field("auth_uri", &self.auth_uri)
            .field("token_uri", &self.token_uri)
            .finish_non_exhaustive()
    }
}

impl ClientConfig {
    /// Read the client file. Only a Desktop app client with Google's own endpoints is accepted.
    pub fn from_google_json(bytes: &[u8]) -> Result<Self, PublishError> {
        let config = |message: &str| PublishError::Config(message.into());
        let value: Value = serde_json::from_slice(bytes).map_err(|_| config("the client file isn't the JSON file Google Cloud downloads"))?;
        if value.get("web").is_some() {
            return Err(config("this is a Web application client: create a Desktop app client instead"));
        }
        let installed = value.get("installed").ok_or_else(|| config("the client file has no Desktop app client"))?;
        let field = |name: &str| {
            installed
                .get(name)
                .and_then(Value::as_str)
                .filter(|s| token_text(s))
                .map(str::to_string)
                .ok_or_else(|| config(&format!("the client file has no valid {name}")))
        };
        let client = Self {
            client_id: field("client_id")?,
            client_secret: field("client_secret")?,
            auth_uri: field("auth_uri")?,
            token_uri: field("token_uri")?,
        };
        if !client.client_id.ends_with(CLIENT_ID_SUFFIX) {
            return Err(config("the client id isn't a Google OAuth client id"));
        }
        if !AUTH_URIS.contains(&client.auth_uri.as_str()) || !TOKEN_URIS.contains(&client.token_uri.as_str()) {
            return Err(config("the client file points to sign-in addresses that aren't Google's"));
        }
        Ok(client)
    }
}

/// The PKCE secret of one sign-in (RFC 7636): only its SHA-256 goes to the browser.
#[derive(Clone, PartialEq, Eq)]
pub struct Pkce {
    verifier: String,
}

impl std::fmt::Debug for Pkce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pkce { .. }")
    }
}

impl Pkce {
    /// A verifier of 43–128 unreserved characters (`A–Z a–z 0–9 - . _ ~`).
    pub fn from_verifier(verifier: &str) -> Option<Self> {
        ((43..=128).contains(&verifier.len()) && verifier.bytes().all(unreserved)).then(|| Self { verifier: verifier.into() })
    }

    /// 32 random bytes as base64url: 43 characters.
    #[cfg(not(target_family = "wasm"))]
    pub fn generate() -> Result<Self, PublishError> {
        Ok(Self { verifier: random_text()? })
    }

    /// `BASE64URL(SHA256(verifier))`, the `S256` code challenge.
    pub fn challenge(&self) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier.as_bytes()))
    }

    /// The secret itself, for the request that trades the code for tokens. It never goes to the browser.
    pub fn verifier(&self) -> &str {
        &self.verifier
    }
}

/// 32 random bytes from the operating system as base64url, for a state or a nonce.
#[cfg(not(target_family = "wasm"))]
pub fn random_text() -> Result<String, PublishError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| PublishError::SignIn(format!("no random source: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// One sign-in in progress.
pub struct SignIn {
    /// Open this in the user's browser.
    pub url: String,
    pub redirect_uri: String,
    state: String,
    pkce: Pkce,
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignIn").field("redirect_uri", &self.redirect_uri).finish_non_exhaustive()
    }
}

impl SignIn {
    /// The browser address asking for `scope`, with Google's answer going to `redirect_uri`.
    /// `access_type=offline` and `prompt=consent` make Google return a refresh token every time.
    pub fn new(client: &ClientConfig, scope: &str, redirect_uri: &str, state: &str, pkce: Pkce) -> Self {
        let query = form(&[
            ("client_id", &client.client_id),
            ("redirect_uri", redirect_uri),
            ("response_type", "code"),
            ("scope", scope),
            ("code_challenge", &pkce.challenge()),
            ("code_challenge_method", "S256"),
            ("state", state),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ]);
        Self { url: format!("{}?{query}", client.auth_uri), redirect_uri: redirect_uri.into(), state: state.into(), pkce }
    }

    /// A sign-in answered on a new loopback listener, with a random state and PKCE verifier. The
    /// page the browser ends on calls the app `app_name`.
    #[cfg(not(target_family = "wasm"))]
    pub fn start(client: &ClientConfig, scope: &str, app_name: &str) -> Result<(Self, Loopback), PublishError> {
        let loopback = Loopback::bind(app_name)?;
        let sign_in = Self::new(client, scope, &loopback.redirect_uri()?, &random_text()?, Pkce::generate()?);
        Ok((sign_in, loopback))
    }

    /// Whether the browser request for `target` carries this sign-in's state. Anything else on the
    /// loopback port (another program, a stale tab) is not the answer, so it can't end the sign-in.
    pub fn is_own_callback(&self, target: &str) -> bool {
        let query = target.split_once('?').map(|(_, q)| q).unwrap_or_default();
        let query = query.split_once('#').map(|(q, _)| q).unwrap_or(query);
        parse_query(query).is_some_and(|params| params.iter().any(|(k, v)| k == "state" && *v == self.state))
    }

    /// The code in the browser's request to the redirect address (`/?state=…&code=…`), if it
    /// belongs to this sign-in.
    pub fn code_from_callback(&self, target: &str) -> Result<String, PublishError> {
        let query = target.split_once('?').map(|(_, q)| q).unwrap_or_default();
        let query = query.split_once('#').map(|(q, _)| q).unwrap_or(query);
        let params = parse_query(query).ok_or_else(|| PublishError::SignIn("the browser's answer is malformed".into()))?;
        let param = |name: &str| params.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
        if param("state") != Some(self.state.as_str()) {
            return Err(PublishError::SignIn("the browser's answer doesn't belong to this sign-in".into()));
        }
        match (param("error"), param("code")) {
            (Some("access_denied"), _) => Err(PublishError::SignInDenied),
            (Some(error), _) => Err(PublishError::SignIn(format!("Google answered {}", printable(error, 100)))),
            (None, Some(code)) if token_text(code) => Ok(code.into()),
            (None, _) => Err(PublishError::SignIn("the browser's answer has no code".into())),
        }
    }

    /// Trade the code for tokens.
    pub fn exchange(&self, transport: &dyn Transport, client: &ClientConfig, code: &str) -> Result<Tokens, PublishError> {
        let body = form(&[
            ("code", code),
            ("client_id", &client.client_id),
            ("client_secret", &client.client_secret),
            ("redirect_uri", &self.redirect_uri),
            ("grant_type", "authorization_code"),
            ("code_verifier", &self.pkce.verifier),
        ]);
        let tokens = token_request(transport, client, &body)?;
        if tokens.refresh_token.is_none() {
            return Err(PublishError::SignIn("Google sent no refresh token".into()));
        }
        Ok(tokens)
    }
}

/// A new access token for a stored refresh token. A revoked or expired refresh token is
/// [`PublishError::Unauthorized`]: the user signs in again.
pub fn refresh(transport: &dyn Transport, client: &ClientConfig, refresh_token: &str) -> Result<Tokens, PublishError> {
    if !token_text(refresh_token) {
        return Err(PublishError::Unauthorized);
    }
    let body = form(&[
        ("client_id", &client.client_id),
        ("client_secret", &client.client_secret),
        ("refresh_token", refresh_token),
        ("grant_type", "refresh_token"),
    ]);
    token_request(transport, client, &body)
}

/// What the token endpoint gave. `Debug` leaves the tokens out.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Tokens {
    pub access_token: String,
    /// Sent on sign-in; a refresh usually sends none (keep the old one).
    pub refresh_token: Option<String>,
    pub expires_in: Duration,
    /// The scopes the user granted.
    pub scope: Option<String>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens").field("expires_in", &self.expires_in).field("scope", &self.scope).finish_non_exhaustive()
    }
}

impl Tokens {
    /// Whether the user granted `scope` (Google lets them untick scopes on the consent page).
    pub fn grants(&self, scope: &str) -> bool {
        self.scope.as_deref().is_none_or(|granted| granted.split(' ').any(|s| s == scope))
    }
}

fn token_request(transport: &dyn Transport, client: &ClientConfig, body: &str) -> Result<Tokens, PublishError> {
    let headers = vec![("Content-Type", "application/x-www-form-urlencoded".to_string()), ("Accept", "application/json".to_string())];
    let request = Request { method: Method::Post, url: &client.token_uri, headers, body: body.as_bytes() };
    let response = transport.send(&request)?;
    tokens_from(&response)
}

fn tokens_from(response: &Response) -> Result<Tokens, PublishError> {
    #[derive(Deserialize)]
    struct Body {
        access_token: String,
        refresh_token: Option<String>,
        expires_in: Option<u64>,
        scope: Option<String>,
        token_type: Option<String>,
    }
    if response.status != 200 {
        return Err(token_error(response));
    }
    let bad = || PublishError::Protocol("the token answer isn't valid".into());
    let body: Body = serde_json::from_slice(&response.body).map_err(|_| bad())?;
    if !token_text(&body.access_token) || body.refresh_token.as_deref().is_some_and(|t| !token_text(t)) {
        return Err(bad());
    }
    if body.token_type.as_deref().is_some_and(|t| !t.eq_ignore_ascii_case("bearer")) {
        return Err(bad());
    }
    let expires_in = body.expires_in.map_or(DEFAULT_EXPIRY, |s| Duration::from_secs(s.clamp(1, 86_400)));
    let scope = body.scope.map(|s| printable(&s, MAX_FIELD));
    Ok(Tokens { access_token: body.access_token, refresh_token: body.refresh_token, expires_in, scope })
}

fn token_error(response: &Response) -> PublishError {
    let value: Value = serde_json::from_slice(&response.body).unwrap_or_default();
    let text = |name: &str| value.get(name).and_then(Value::as_str).map(|s| printable(s, 200));
    match text("error").as_deref() {
        Some("invalid_grant") => PublishError::Unauthorized,
        Some("invalid_client" | "unauthorized_client") => {
            PublishError::Config("Google doesn't accept this OAuth client: check the client file".into())
        }
        _ if response.status >= 500 => PublishError::Network(format!("the sign-in server answered {}", response.status)),
        error => PublishError::SignIn(
            text("error_description").or(error.map(str::to_string)).unwrap_or_else(|| format!("the sign-in server answered {}", response.status)),
        ),
    }
}

/// A token, code or id: 1–4096 visible ASCII characters.
fn token_text(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_FIELD && s.bytes().all(|b| b.is_ascii_graphic())
}

/// `s` without control characters, at most `max` characters.
fn printable(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

fn unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

/// Percent-encoding for a query or form value: everything but unreserved characters.
pub(crate) fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if unreserved(b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `k=v&…`, each part percent-encoded: a query or the body of a form.
pub fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect::<Vec<_>>().join("&")
}

/// The inverse of [`encode`], with `+` as a space; `None` for a bad escape or invalid UTF-8.
pub(crate) fn decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok())?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 2;
            }
            _ => out.push(b),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Decodes `k=v&…` and skips empty parts. A part without `=` is a key with an empty value.
/// Returns `None` when a part is malformed or there are more than 32 parameters.
pub fn parse_query(query: &str) -> Option<Vec<(String, String)>> {
    let params: Vec<_> = query.split('&').filter(|p| !p.is_empty()).collect();
    if params.len() > 32 {
        return None;
    }
    params.into_iter().map(|p| p.split_once('=').map_or_else(|| Some((decode(p)?, String::new())), |(k, v)| Some((decode(k)?, decode(v)?)))).collect()
}

#[cfg(not(target_family = "wasm"))]
pub use loopback::{Loopback, Received};

#[cfg(not(target_family = "wasm"))]
mod loopback {
    use super::SignIn;
    use crate::PublishError;
    use std::io::{ErrorKind, Read, Write};
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    /// The most of a request head that is kept (the request line is in it).
    const HEAD_MAX: usize = 8192;
    /// The most of a request head that is read before the rest is left unread.
    const DRAIN_MAX: usize = 1 << 20;
    /// How long one connection may take to send its request head, in all.
    const HEAD_TIME: Duration = Duration::from_secs(5);
    /// Up to 16 connections stay open while their request heads are read side by side. If more
    /// than 16 are still unfinished, the oldest is answered with what it has sent, or closed if
    /// its request line hasn't arrived in full.
    const OPEN_MAX: usize = 16;
    /// How long the wait sleeps when nothing arrived, before it looks again at the connections, the
    /// deadline and the Cancel button.
    const POLL: Duration = Duration::from_millis(50);

    /// The local address the browser is sent back to.
    pub struct Loopback {
        listener: TcpListener,
        /// The app's name, the title of the page.
        app: String,
        redirect_path: String,
    }

    /// What a request on the redirect address is. The page is plain text, which the listener escapes.
    pub enum Received<T> {
        /// It does not belong to this sign-in. The browser gets an error page with this text, and the
        /// wait goes on.
        NotOurs {
            /// The text shown in the browser.
            page: String,
        },
        /// The answer the wait is for.
        Answer {
            /// The text shown in the browser.
            page: String,
            /// The value returned to the caller.
            value: T,
        },
    }

    impl Loopback {
        /// Listen on `127.0.0.1` on a free port, for the app called `app_name`. The redirect address
        /// ends at the port, and requests come in on `/`.
        pub fn bind(app_name: &str) -> Result<Self, PublishError> {
            Self::listen(app_name, "")
        }

        /// Like [`Self::bind`], for a client registered with a redirect address that has a `path`,
        /// such as `/callback`: a `/` and then letters, digits, `/`, `-`, `.`, `_` or `~`. No part is
        /// `.` or `..`, which a browser takes out of the address. The redirect address includes
        /// the whole path, even when it is just `/`.
        pub fn bind_at(app_name: &str, path: &str) -> Result<Self, PublishError> {
            let plain = path.bytes().all(|b| b == b'/' || super::unreserved(b));
            if !path.starts_with('/') || !plain || path.split('/').any(|part| matches!(part, "." | "..")) {
                return Err(PublishError::Config("the path of the redirect address isn't valid".into()));
            }
            Self::listen(app_name, path)
        }

        fn listen(app_name: &str, redirect_path: &str) -> Result<Self, PublishError> {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
            listener.set_nonblocking(true)?;
            Ok(Self { listener, app: app_name.into(), redirect_path: redirect_path.into() })
        }

        /// `http://127.0.0.1:<port>` with the path given to [`Self::bind_at`], if any.
        pub fn redirect_uri(&self) -> Result<String, PublishError> {
            Ok(format!("http://127.0.0.1:{}{}", self.listener.local_addr()?.port(), self.redirect_path))
        }

        /// Wait until the browser comes back for `sign_in` and return the code. A request without
        /// this sign-in's state gets an error page. [`Self::receive`] says how requests are read.
        pub fn wait(&self, sign_in: &SignIn, cancel: &AtomicBool, timeout: Duration) -> Result<String, PublishError> {
            let app = &self.app;
            let read = |target: &str| {
                if !sign_in.is_own_callback(target) {
                    let page = format!("This answer doesn't belong to the sign-in {app} is waiting for. {app} is still waiting.");
                    return Received::NotOurs { page };
                }
                let value = sign_in.code_from_callback(target);
                let page = match &value {
                    Ok(_) => format!("Go back to {app} to finish signing in. You can close this tab."),
                    Err(e) => format!("Sign-in didn't finish: {e}. You can close this tab and try again in {app}."),
                };
                Received::Answer { page, value }
            };
            self.receive(&read, &|| cancel.load(Ordering::Relaxed), timeout)?
        }

        /// Wait for the request that `read` takes as the answer. `read` gets the target of each GET
        /// request on the redirect path, such as `/?state=…&code=…`. Other requests
        /// (`/favicon.ico`) get a 404, and the wait goes on after them. `cancelled` is asked several
        /// times a second, and the wait then ends with [`PublishError::Cancelled`].
        ///
        /// Up to 16 connections stay open while their request heads are read side by side. If more
        /// than 16 are still unfinished, the oldest is answered with what it has sent, or closed if
        /// its request line hasn't arrived in full.
        pub fn receive<T>(&self, read: &dyn Fn(&str) -> Received<T>, cancelled: &dyn Fn() -> bool, timeout: Duration) -> Result<T, PublishError> {
            let deadline = Instant::now().checked_add(timeout);
            let answer = |incoming: Incoming| -> Option<Result<T, PublishError>> {
                if cancelled() {
                    return Some(Err(PublishError::Cancelled));
                }
                incoming.answer(self, read).map(Ok)
            };
            // the connections whose heads are being read, oldest first
            let mut open: Vec<Incoming> = Vec::new();
            loop {
                if cancelled() {
                    return Err(PublishError::Cancelled);
                }
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    // an answer whose request line came in time counts without the rest of its head
                    let answer = open.into_iter().find_map(|mut incoming| {
                        incoming.read();
                        answer(incoming)
                    });
                    return answer.unwrap_or_else(|| Err(PublishError::SignIn("the browser didn't come back in time".into())));
                }
                let mut busy = false;
                match self.listener.accept() {
                    Ok((stream, _)) => {
                        busy = true;
                        open.extend(Incoming::new(stream, Instant::now() + HEAD_TIME));
                    }
                    // A connection that was reset or given up before it was accepted is not the
                    // browser's answer, and says nothing about the listener.
                    Err(e)
                        if matches!(
                            e.kind(),
                            ErrorKind::WouldBlock | ErrorKind::Interrupted | ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset
                        ) => {}
                    Err(e) => return Err(e.into()),
                }
                for mut incoming in std::mem::take(&mut open) {
                    match incoming.read() {
                        Progress::Waiting => open.push(incoming),
                        Progress::Read => {
                            busy = true;
                            open.push(incoming);
                        }
                        Progress::Ended => {
                            busy = true;
                            if let Some(result) = answer(incoming) {
                                return result;
                            }
                        }
                    }
                }
                // Drain what has already arrived before answering the oldest connection.
                // Closing a socket with unread bytes can reset it and cost the browser the page.
                if open.len() > OPEN_MAX {
                    let mut oldest = open.remove(0);
                    while let Progress::Read = oldest.read() {}
                    if let Some(result) = answer(oldest) {
                        return result;
                    }
                }
                if !busy {
                    std::thread::sleep(POLL);
                }
            }
        }
    }

    /// What one [`Incoming::read`] found.
    enum Progress {
        /// Nothing has arrived since the last read.
        Waiting,
        /// Part of the head arrived.
        Read,
        /// Nothing more is read: the head is complete or too long, the connection ended, or its
        /// time is up.
        Ended,
    }

    /// A connection whose request head is being read. Only the request line is needed, so the
    /// first `HEAD_MAX` bytes are kept and the rest of a long head (a browser sends every cookie
    /// it has for 127.0.0.1 to any port) is read and dropped, up to `DRAIN_MAX` bytes, so the
    /// answer isn't cut off by unread data.
    struct Incoming {
        stream: TcpStream,
        /// The first bytes of the head.
        head: Vec<u8>,
        /// How many bytes were read in all.
        read: usize,
        /// The last four bytes examined for the end of the head.
        last: u32,
        /// Whether the end of the request head has arrived.
        complete: bool,
        /// When the head must have arrived.
        until: Instant,
    }

    impl Incoming {
        /// `None` when the connection can't be read without blocking.
        fn new(stream: TcpStream, until: Instant) -> Option<Self> {
            stream.set_nonblocking(true).ok()?;
            Some(Self { stream, head: Vec::new(), read: 0, last: 0, complete: false, until })
        }

        /// Read what has arrived, one buffer at most, without waiting for more.
        fn read(&mut self) -> Progress {
            let mut buf = [0u8; 8192];
            let progress = match self.stream.read(&mut buf) {
                Ok(0) => return Progress::Ended,
                Ok(n) => {
                    for &b in buf.iter().take(n) {
                        if self.head.len() < HEAD_MAX {
                            self.head.push(b);
                        }
                        self.last = (self.last << 8) | u32::from(b);
                        if self.last == u32::from_be_bytes(*b"\r\n\r\n") {
                            self.complete = true;
                            break;
                        }
                    }
                    self.read += n;
                    Progress::Read
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Progress::Waiting,
                Err(_) => return Progress::Ended,
            };
            if self.complete || self.read >= DRAIN_MAX || Instant::now() >= self.until { Progress::Ended } else { progress }
        }

        /// The request line, if all of it arrived. Bytes that aren't UTF-8 become U+FFFD, which no
        /// sign-in answer holds.
        fn request_line(&self) -> Option<String> {
            let line_end = self.head.iter().position(|&b| b == b'\n')?;
            Some(String::from_utf8_lossy(self.head.get(..line_end)?).into_owned())
        }

        /// Answer the request with what was read of it and close the connection. Return `None`
        /// when it isn't the answer.
        fn answer<T>(self, loopback: &Loopback, read: &dyn Fn(&str) -> Received<T>) -> Option<T> {
            let line = self.request_line()?;
            let stream = self.stream;
            stream.set_nonblocking(false).ok()?;
            stream.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
            serve(stream, &line, loopback, read)
        }
    }

    /// Answer the browser request that starts with `line`: `None` when it isn't the answer.
    fn serve<T>(mut stream: TcpStream, line: &str, loopback: &Loopback, read: &dyn Fn(&str) -> Received<T>) -> Option<T> {
        let app = &loopback.app;
        let mut words = line.lines().next().unwrap_or_default().split(' ');
        let (method, target) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
        let path = target.split(['?', '#']).next().unwrap_or_default();
        let callback_path = if loopback.redirect_path.is_empty() { "/" } else { loopback.redirect_path.as_str() };
        if method != "GET" || path != callback_path {
            let _ = respond(&mut stream, app, "404 Not Found", "Not found.");
            return None;
        }
        match read(target) {
            Received::NotOurs { page } => {
                let _ = respond(&mut stream, app, "400 Bad Request", &page);
                None
            }
            Received::Answer { page, value } => {
                let _ = respond(&mut stream, app, "200 OK", &page);
                Some(value)
            }
        }
    }

    /// Writes a page. `app` and `text` are plain text.
    fn respond(stream: &mut TcpStream, app: &str, status: &str, text: &str) -> std::io::Result<()> {
        let (app, text) = (escape(app), escape(text));
        let body = format!("<!doctype html><meta charset=\"utf-8\"><title>{app}</title><p style=\"font: 16px system-ui; margin: 3em\">{text}</p>");
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes())?;
        stream.write_all(body.as_bytes())?;
        stream.flush()
    }

    /// For the content of an element, and not for an attribute.
    fn escape(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    }
}
