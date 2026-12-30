//! Bounded HTTP/1.1 request/response framing, loopback Host validation, and constant-time bearer
//! token helpers for local and authenticated Craft services.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// Default maximum HTTP request header block size (8 KiB).
pub const DEFAULT_MAX_HEAD_BYTES: usize = 8 * 1024;

/// Maximum number of HTTP request headers parsed per request.
pub const MAX_HEADERS: usize = 64;

/// Failure while reading or validating an HTTP/1.1 request.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RequestError {
    #[error("the request took too long")]
    Timeout,
    #[error("incomplete HTTP request")]
    Incomplete,
    #[error("malformed HTTP request")]
    Malformed,
    #[error("request headers are too large")]
    HeadersTooLarge,
    #[error("too many request headers")]
    TooManyHeaders,
    #[error("repeated HTTP header")]
    RepeatedHeader,
    #[error("Transfer-Encoding is not supported; send Content-Length")]
    TransferEncodingUnsupported,
    #[error("invalid Content-Length header")]
    InvalidContentLength,
    #[error("request body exceeds {limit}-byte limit")]
    BodyTooLarge { limit: usize },
}

impl RequestError {
    /// Appropriate HTTP status code for this request framing failure.
    pub const fn status_code(&self) -> u16 {
        match self {
            Self::Timeout => 408,
            Self::Incomplete | Self::Malformed | Self::RepeatedHeader | Self::TransferEncodingUnsupported | Self::InvalidContentLength => 400,
            Self::HeadersTooLarge | Self::TooManyHeaders => 431,
            Self::BodyTooLarge { .. } => 413,
        }
    }
}

/// Failure while creating or reading a private bearer token file.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TokenError {
    #[error("no random source available for token generation: {0}")]
    Random(String),
    #[error("token file must be a regular file readable only by its owner (chmod 600)")]
    InsecurePermissions,
    /// The access control list of an existing token file can't be removed (macOS).
    #[error("the token file's access control list can't be removed ({0}); remove it with chmod -N")]
    AccessList(#[source] io::Error),
    #[error("token file must hold one line of 32 to 512 printable ASCII characters")]
    InvalidFormat,
    #[error("private token file permissions are not supported on this platform")]
    UnsupportedPlatform,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Parsed HTTP/1.1 request line and headers.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Head {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, Vec<u8>)>,
}

impl Head {
    /// Return the single value for `name` (case-insensitive), failing with
    /// [`RequestError::RepeatedHeader`] if more than one header matches.
    pub fn header(&self, name: &str) -> Result<Option<&[u8]>, RequestError> {
        let mut found = self.headers.iter().filter(|(header_name, _)| header_name.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_slice());
        let first = found.next();
        if found.next().is_some() { Err(RequestError::RepeatedHeader) } else { Ok(first) }
    }

    /// Return the single UTF-8 header value for `name`, or `Ok(None)` if absent or invalid UTF-8.
    pub fn header_str(&self, name: &str) -> Result<Option<&str>, RequestError> {
        Ok(self.header(name)?.and_then(|bytes| std::str::from_utf8(bytes).ok()))
    }

    /// Extract the bearer token from the `Authorization` header (RFC 9110 §11.1, case-insensitive).
    pub fn bearer_token(&self) -> Result<Option<&[u8]>, RequestError> {
        Ok(self.header("authorization")?.and_then(bearer_token))
    }

    /// Validate that `Transfer-Encoding` is absent and parse `Content-Length` up to `max_body`.
    pub fn content_length(&self, max_body: usize) -> Result<usize, RequestError> {
        if self.header("transfer-encoding")?.is_some() {
            return Err(RequestError::TransferEncodingUnsupported);
        }
        let length = match self.header("content-length")? {
            None => 0,
            Some(value) => std::str::from_utf8(value)
                .ok()
                .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|text| text.parse::<usize>().ok())
                .ok_or(RequestError::InvalidContentLength)?,
        };
        if length > max_body { Err(RequestError::BodyTooLarge { limit: max_body }) } else { Ok(length) }
    }

    /// Return true when `Content-Type` starts with `application/json` (case-insensitive).
    pub fn is_json_content_type(&self) -> Result<bool, RequestError> {
        Ok(self.header("content-type")?.is_some_and(|value| value.to_ascii_lowercase().starts_with(b"application/json")))
    }
}

fn read_some(stream: &mut TcpStream, buffer: &mut Vec<u8>, deadline: Instant) -> Result<(), RequestError> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
        return Err(RequestError::Timeout);
    }
    let mut chunk = [0u8; 1024];
    match stream.read(&mut chunk) {
        Ok(0) => Err(RequestError::Incomplete),
        Ok(count) => {
            buffer.extend_from_slice(&chunk[..count]);
            Ok(())
        }
        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Err(RequestError::Timeout),
        Err(_) => Err(RequestError::Incomplete),
    }
}

/// Read and parse an HTTP/1.1 request head from `stream` into `buffer`, returning
/// `(head, head_end_offset)` while leaving any already-buffered body bytes in `buffer[head_end_offset..]`.
pub fn read_head(
    stream: &mut TcpStream,
    buffer: &mut Vec<u8>,
    max_head: usize,
    max_headers: usize,
    deadline: Instant,
) -> Result<(Head, usize), RequestError> {
    let cap = max_headers.clamp(1, MAX_HEADERS);
    loop {
        let mut raw_headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
        let mut request = httparse::Request::new(&mut raw_headers[..cap]);
        match request.parse(buffer) {
            Ok(httparse::Status::Complete(head_end)) => {
                if head_end > max_head {
                    return Err(RequestError::HeadersTooLarge);
                }
                let method = request.method.unwrap_or_default().to_owned();
                let path = request.path.unwrap_or_default().to_owned();
                let headers = request.headers.iter().map(|h| (h.name.to_owned(), h.value.to_vec())).collect();
                return Ok((Head { method, path, headers }, head_end));
            }
            Ok(httparse::Status::Partial) if buffer.len() >= max_head => return Err(RequestError::HeadersTooLarge),
            Ok(httparse::Status::Partial) => read_some(stream, buffer, deadline)?,
            Err(httparse::Error::TooManyHeaders) => return Err(RequestError::TooManyHeaders),
            Err(_) => return Err(RequestError::Malformed),
        }
    }
}

/// Read the remaining bytes of an HTTP/1.1 body of `length` bytes starting at `head_end` in `buffer`.
pub fn read_body(stream: &mut TcpStream, buffer: &mut Vec<u8>, head_end: usize, length: usize, deadline: Instant) -> Result<Vec<u8>, RequestError> {
    let target = head_end.checked_add(length).ok_or(RequestError::InvalidContentLength)?;
    while buffer.len() < target {
        read_some(stream, buffer, deadline)?;
    }
    Ok(buffer[head_end..target].to_vec())
}

/// An HTTP/1.1 response ready to serialize over a single-request (`Connection: close`) socket.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub cache_control: String,
    pub extra_headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// Construct a response with `Cache-Control: no-store`.
    pub fn new(status: u16, content_type: impl Into<String>, body: impl Into<Vec<u8>>) -> Self {
        Self { status, content_type: content_type.into(), cache_control: "no-store".to_owned(), extra_headers: Vec::new(), body: body.into() }
    }

    /// Construct an `application/json` response with `Cache-Control: no-store`.
    pub fn json(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self::new(status, "application/json", body)
    }

    /// Override the `Cache-Control` header value.
    pub fn with_cache_control(mut self, value: impl Into<String>) -> Self {
        self.cache_control = value.into();
        self
    }

    /// Append a custom HTTP header line (`name: value`).
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_headers.push((name.into(), value.into()));
        self
    }
}

/// Standard HTTP reason phrase for common status codes.
pub const fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        _ => "Service Unavailable",
    }
}

fn is_valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~')
        })
}

fn is_valid_header_value(value: &str) -> bool {
    value.bytes().all(|b| b == b'\t' || (0x20..=0x7e).contains(&b))
}

fn validate_response_headers(response: &Response) -> io::Result<()> {
    if !is_valid_header_value(&response.content_type) || !is_valid_header_value(&response.cache_control) {
        return Err(io::Error::new(ErrorKind::InvalidInput, "HTTP response header contains forbidden characters"));
    }
    for (name, value) in &response.extra_headers {
        if !is_valid_header_name(name)
            || !is_valid_header_value(value)
            || name.eq_ignore_ascii_case("content-length")
            || name.eq_ignore_ascii_case("transfer-encoding")
        {
            return Err(io::Error::new(ErrorKind::InvalidInput, "HTTP response header contains forbidden characters or conflicts with framing"));
        }
    }
    Ok(())
}

/// Write an HTTP/1.1 response with `X-Content-Type-Options: nosniff` and `Connection: close`,
/// shutting down the write half and optionally draining unread request bytes (up to 64 KiB within
/// 200 ms) so clients still uploading a rejected body receive the response cleanly.
///
/// Rejects response header names or values containing CR/LF or non-printable control characters
/// with [`ErrorKind::InvalidInput`] before writing anything to `stream`.
pub fn write_response(stream: &mut TcpStream, response: &Response, timeout: Duration, drain_unread: bool) -> io::Result<()> {
    validate_response_headers(response)?;
    let reason = reason_phrase(response.status);
    let mut head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: {}\r\nX-Content-Type-Options: nosniff\r\n",
        response.status,
        response.content_type,
        response.body.len(),
        response.cache_control,
    );
    let has_www_auth = response.extra_headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("www-authenticate"));
    if response.status == 401 && !has_www_auth {
        head.push_str("WWW-Authenticate: Bearer\r\n");
    }
    for (name, value) in &response.extra_headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("Connection: close\r\n\r\n");

    let _ = stream.set_write_timeout(Some(timeout));
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    if stream.shutdown(Shutdown::Write).is_ok() && drain_unread {
        const MAX_DRAIN: usize = 64 * 1024;
        let deadline = Instant::now() + Duration::from_millis(200);
        let mut drained = 0usize;
        let mut buf = [0u8; 4096];
        while drained < MAX_DRAIN {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
                break;
            }
            let want = (MAX_DRAIN - drained).min(buf.len());
            match stream.read(&mut buf[..want]) {
                Ok(0) | Err(_) => break,
                Ok(count) => drained += count,
            }
        }
    }
    Ok(())
}

/// Extract the token slice from an HTTP `Bearer` authorization value (case-insensitive scheme per
/// RFC 9110 §11.1).
pub fn bearer_token(value: &[u8]) -> Option<&[u8]> {
    let (scheme, token) = value.split_at_checked(b"Bearer ".len())?;
    scheme.eq_ignore_ascii_case(b"Bearer ").then_some(token)
}

/// Constant-time comparison of a presented bearer token against an expected secret.
pub fn token_matches(presented: &[u8], expected: &[u8]) -> bool {
    bool::from(presented.ct_eq(expected))
}

const MAX_TOKEN_FILE_BYTES: usize = 1024;

fn validate_token_text(text: &str) -> Result<Zeroizing<String>, TokenError> {
    let token = text.trim();
    if !(32..=512).contains(&token.len()) || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(TokenError::InvalidFormat);
    }
    Ok(Zeroizing::new(token.to_owned()))
}

#[cfg(unix)]
fn load_existing_token(path: &Path) -> Result<Zeroizing<String>, TokenError> {
    let file = fs::File::open(path)?;
    let metadata = file.metadata()?;
    let private = std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o077 == 0;
    if !metadata.is_file() || !private {
        return Err(TokenError::InsecurePermissions);
    }
    let mut text = Zeroizing::new(String::new());
    (&file).take((MAX_TOKEN_FILE_BYTES + 1) as u64).read_to_string(&mut text)?;
    if text.len() > MAX_TOKEN_FILE_BYTES {
        return Err(TokenError::InvalidFormat);
    }
    let token = validate_token_text(&text)?;
    // An earlier version could leave the file with the access control list of its folder.
    #[cfg(target_os = "macos")]
    craft_owner_only::remove_access_list_opened_at(path, &file).map_err(TokenError::AccessList)?;
    Ok(token)
}

#[cfg(windows)]
fn load_existing_token(path: &Path) -> Result<Zeroizing<String>, TokenError> {
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Err(TokenError::InsecurePermissions);
    }
    let me = craft_platform::owner_only::current_user_sid()?;
    let (sddl, bytes) = craft_platform::owner_only::read_with_sddl(path, MAX_TOKEN_FILE_BYTES as u64)?;
    if craft_platform::owner_only::foreign_access(&sddl, &me).is_some() {
        return Err(TokenError::InsecurePermissions);
    }
    if bytes.len() > MAX_TOKEN_FILE_BYTES {
        return Err(TokenError::InvalidFormat);
    }
    let text = Zeroizing::new(String::from_utf8(bytes).map_err(|_| TokenError::InvalidFormat)?);
    validate_token_text(&text)
}

/// Create the token file `path`, which must not exist yet. On Unix, without hard links, an empty file
/// can be at the path before the token is complete. If the volume also refuses the rename, the file
/// can hold part of the token while it is copied.
#[cfg(any(unix, windows))]
fn create_private_token(path: &Path, generated: &str) -> io::Result<()> {
    let mut payload = Zeroizing::new(String::with_capacity(generated.len() + 1));
    payload.push_str(generated);
    payload.push('\n');
    #[cfg(windows)]
    {
        craft_platform::owner_only::create_private_file_for_current_user(path, payload.as_bytes())
    }
    #[cfg(unix)]
    {
        craft_atomic::WriteOptions::default()
            .with_new_file_permissions(craft_atomic::NewFilePermissions::Private)
            .write_new_no_follow(path, payload.as_bytes())
            .or_else(|e| if craft_atomic::written_but_not_flushed(&e) { Ok(()) } else { Err(e) })
    }
}

/// Create a private (`0600` on Unix, without an inherited access control list on macOS, owner-only
/// ACL on Windows) token file with 32 random hex-encoded bytes, or load an existing token file.
/// On Unix, the reader requires a regular file with no group or other permission bits.
/// On macOS, it removes the access control list of a file that holds a valid token, and returns
/// [`TokenError::AccessList`] instead of the token when that fails. The token stays the same, so an account that the
/// list let read the file can still have it. Delete the file to get a new token.
/// After trimming surrounding whitespace, the token must contain 32 to 512 ASCII graphic characters without spaces.
pub fn load_or_create_token(path: &Path) -> Result<Zeroizing<String>, TokenError> {
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        return Err(TokenError::UnsupportedPlatform);
    }

    #[cfg(any(unix, windows))]
    match load_existing_token(path) {
        Ok(token) => Ok(token),
        Err(TokenError::Io(err)) if err.kind() == ErrorKind::NotFound => {
            let mut bytes = Zeroizing::new([0u8; 32]);
            getrandom::fill(&mut *bytes).map_err(|error| TokenError::Random(error.to_string()))?;
            let generated = Zeroizing::new(bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>());
            match create_private_token(path, &generated) {
                Ok(()) => Ok(generated),
                // Another process created the file first.
                Err(error) if error.kind() == ErrorKind::AlreadyExists && path.exists() => load_existing_token(path),
                Err(error) => Err(TokenError::Io(error)),
            }
        }
        Err(error) => Err(error),
    }
}

/// Return true when an HTTP `Host` header value refers to a loopback address (`localhost`, an IPv4
/// loopback literal, or a bracketed IPv6 loopback literal) with an optional `:{port}` suffix.
pub fn host_matches_loopback(host: &str, port: u16) -> bool {
    let lower = host.to_ascii_lowercase();
    let suffix = format!(":{port}");
    let stripped = lower.strip_suffix(&suffix).unwrap_or(&lower);
    let v6 = stripped.strip_prefix('[').and_then(|rest| rest.strip_suffix(']'));
    stripped == "localhost"
        || stripped.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
        || v6.is_some_and(|ip| ip.parse::<Ipv6Addr>().is_ok_and(|ip| ip.is_loopback()))
}

/// Sanitize untrusted HTTP method and path text for single-line logging.
pub fn sanitize_log_line(method: &str, path: &str, max_chars: usize) -> String {
    format!("{method} {path}").chars().take(max_chars).map(|c| if c.is_ascii_alphanumeric() || " /-_.".contains(c) { c } else { '?' }).collect()
}

/// Return `(content_type, cache_control)` appropriate for common static web asset extensions.
pub fn static_content_type(path: &Path) -> (&'static str, &'static str) {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("html") => ("text/html; charset=utf-8", "no-cache"),
        Some("js") => ("text/javascript; charset=utf-8", "public, max-age=31536000, immutable"),
        Some("wasm") => ("application/wasm", "public, max-age=31536000, immutable"),
        Some("css") => ("text/css; charset=utf-8", "public, max-age=31536000, immutable"),
        Some("png") => ("image/png", "public, max-age=86400"),
        Some("svg") => ("image/svg+xml", "public, max-age=86400"),
        Some("ico") => ("image/x-icon", "public, max-age=86400"),
        Some("txt") => ("text/plain; charset=utf-8", "no-cache"),
        Some("json") => ("application/json", "no-cache"),
        _ => ("application/octet-stream", "no-cache"),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_MAX_HEAD_BYTES, RequestError, Response, TokenError, bearer_token, host_matches_loopback, load_or_create_token, read_body, read_head,
        sanitize_log_line, static_content_type, token_matches, write_response,
    };
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::path::Path;
    use std::thread;
    use std::time::{Duration, Instant};

    /// Ends a test of a broken server. No request here comes near it, also on a busy runner.
    const HANG_GUARD: Duration = Duration::from_secs(60);

    #[test]
    fn round_trips_http_request_and_response_over_loopback() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let deadline = Instant::now() + HANG_GUARD;
            let mut buf = Vec::new();
            let (head, head_end) = read_head(&mut stream, &mut buf, DEFAULT_MAX_HEAD_BYTES, 32, deadline).unwrap();
            assert_eq!(head.method, "POST");
            assert_eq!(head.path, "/api/v1/rpc");
            assert!(head.is_json_content_type().unwrap());
            assert_eq!(head.bearer_token().unwrap(), Some(b"secret-token".as_slice()));
            let len = head.content_length(1024).unwrap();
            let body = read_body(&mut stream, &mut buf, head_end, len, deadline).unwrap();
            assert_eq!(body, br#"{"ok":true}"#);
            let reply = Response::json(200, br#"{"reply":1}"#).with_header("X-Test", "yes");
            write_response(&mut stream, &reply, HANG_GUARD, true).unwrap();
        });

        let mut client = TcpStream::connect(addr).unwrap();
        client
            .write_all(
                b"POST /api/v1/rpc HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: bearer secret-token\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"ok\":true}",
            )
            .unwrap();
        let mut raw_reply = String::new();
        client.read_to_string(&mut raw_reply).unwrap();
        server.join().unwrap();
        assert!(raw_reply.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(raw_reply.contains("X-Content-Type-Options: nosniff\r\n"));
        assert!(raw_reply.contains("X-Test: yes\r\n"));
        assert!(raw_reply.ends_with("\r\n\r\n{\"reply\":1}"));
    }

    #[test]
    fn rejects_repeated_headers_transfer_encoding_and_oversized_bodies() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();

        let client = thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            s.write_all(b"POST /x HTTP/1.1\r\nHost: localhost\r\nHost: evil\r\nContent-Length: 99\r\n\r\n").unwrap();
            let _ = s.read(&mut [0u8; 64]);
        });
        let (mut stream, _) = listener.accept().unwrap();
        let deadline = Instant::now() + HANG_GUARD;
        let mut buf = Vec::new();
        let (head, _) = read_head(&mut stream, &mut buf, DEFAULT_MAX_HEAD_BYTES, 32, deadline).unwrap();
        assert!(matches!(head.header("host"), Err(RequestError::RepeatedHeader)));
        assert!(matches!(head.content_length(10), Err(RequestError::BodyTooLarge { limit: 10 })));
        let injected = Response::json(200, b"{}").with_header("X-Bad", "ok\r\nX-Injected: yes");
        assert!(write_response(&mut stream, &injected, Duration::from_secs(1), false).is_err());
        let conflicting_cl = Response::json(200, b"{}").with_header("Content-Length", "0");
        assert!(write_response(&mut stream, &conflicting_cl, Duration::from_secs(1), false).is_err());
        let conflicting_te = Response::json(200, b"{}").with_header("Transfer-Encoding", "chunked");
        assert!(write_response(&mut stream, &conflicting_te, Duration::from_secs(1), false).is_err());
        drop(stream);
        client.join().unwrap();

        // Complete request head exceeding max_head must still be rejected.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let client = thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            s.write_all(b"GET /very-long-request-path HTTP/1.1\r\nHost: localhost\r\nX-Pad: 12345678901234567890\r\n\r\n").unwrap();
        });
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = Vec::new();
        assert!(matches!(read_head(&mut stream, &mut buf, 48, 32, Instant::now() + HANG_GUARD), Err(RequestError::HeadersTooLarge)));
        client.join().unwrap();
    }

    #[test]
    fn validates_tokens_hosts_and_content_types() {
        assert_eq!(bearer_token(b"Bearer abc"), Some(b"abc".as_slice()));
        assert_eq!(bearer_token(b"bEaReR xyz"), Some(b"xyz".as_slice()));
        assert_eq!(bearer_token(b"Basic abc"), None);
        assert!(token_matches(b"abc", b"abc"));
        assert!(!token_matches(b"abc", b"abd"));

        assert!(host_matches_loopback("127.0.0.1:8080", 8080));
        assert!(host_matches_loopback("localhost:8080", 8080));
        assert!(host_matches_loopback("[::1]:8080", 8080));
        assert!(!host_matches_loopback("evil.example:8080", 8080));
        assert!(!host_matches_loopback("127.0.0.1:9999", 8080));

        assert_eq!(sanitize_log_line("GET", "/a\r\nb", 20), "GET /a??b");
        assert_eq!(static_content_type(Path::new("app.wasm")).0, "application/wasm");
        assert_eq!(static_content_type(Path::new("index.html")).0, "text/html; charset=utf-8");

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("token");
        let first = load_or_create_token(&path).unwrap();
        assert_eq!(first.len(), 64);
        let second = load_or_create_token(&path).unwrap();
        assert_eq!(*first, *second);

        let write_private = |p: &Path, content: &[u8]| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::write(p, content).unwrap();
                std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
            }
            #[cfg(windows)]
            craft_platform::owner_only::create_private_file_for_current_user(p, content).unwrap();
        };

        let bad_path = dir.path().join("short");
        write_private(&bad_path, b"too-short\n");
        assert!(matches!(load_or_create_token(&bad_path), Err(TokenError::InvalidFormat)));

        // Oversized token file with padding beyond 1024 bytes must be rejected instead of prefix-trimmed.
        let huge_path = dir.path().join("huge");
        let padded = format!("{}{}trailing", "a".repeat(32), " ".repeat(992));
        write_private(&huge_path, padded.as_bytes());
        assert!(matches!(load_or_create_token(&huge_path), Err(TokenError::InvalidFormat)));
    }

    #[cfg(unix)]
    #[test]
    fn a_new_token_file_is_private_and_not_made_through_a_broken_link() {
        use super::{ErrorKind, create_private_token, fs};
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (path, link, target) = (dir.path().join("token"), dir.path().join("link"), dir.path().join("target"));
        load_or_create_token(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        // As when another process created it first.
        assert_eq!(create_private_token(&path, "other").unwrap_err().kind(), ErrorKind::AlreadyExists);
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(load_or_create_token(&link).is_err());
        assert!(!target.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "no temporary file is left");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_new_token_file_gets_no_access_control_list() {
        let dir = tempfile::tempdir().unwrap();
        craft_testkit::temp::share_new_entries(dir.path()).unwrap();
        let path = dir.path().join("token");
        let created = load_or_create_token(&path).unwrap();
        assert!(!craft_owner_only::has_access_list(&path).unwrap());
        assert_eq!(*load_or_create_token(&path).unwrap(), *created);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_existing_token_file_loses_its_access_control_list_or_is_refused() {
        use super::fs;
        use craft_owner_only::has_access_list;
        use std::os::unix::fs::PermissionsExt;
        let token = "0123456789abcdef0123456789abcdef";
        let dir = tempfile::tempdir().unwrap();
        craft_testkit::temp::share_new_entries(dir.path()).unwrap();
        let [read, locked] = ["read", "locked"].map(|name| dir.path().join(name));
        for path in [&read, &locked] {
            fs::write(path, token).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
            assert!(has_access_list(path).unwrap());
        }
        assert_eq!(*load_or_create_token(&read).unwrap(), token);
        assert!(!has_access_list(&read).unwrap());

        let flag = |flag: &str| std::process::Command::new("/usr/bin/chflags").arg(flag).arg(&locked).status().unwrap().success();
        assert!(flag("uchg"));
        let refused = load_or_create_token(&locked);
        assert!(flag("nouchg"));
        assert!(matches!(refused, Err(TokenError::AccessList(_))));

        // A file that holds no token is left as it is.
        fs::write(&locked, "short").unwrap();
        assert!(matches!(load_or_create_token(&locked), Err(TokenError::InvalidFormat)));
        assert!(has_access_list(&locked).unwrap());
    }
}
