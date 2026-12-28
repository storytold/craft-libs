//! The reply the handler returns, and how it goes on the wire.

use std::fmt;

use serde_json::{Value, json};

/// Headers the server writes itself; a handler cannot add them a second time.
const OWN_HEADERS: [&str; 6] = ["content-type", "content-length", "cache-control", "connection", "transfer-encoding", "x-content-type-options"];

/// A reply. Every reply carries `Content-Length`, `Cache-Control` (`no-store` unless changed),
/// `X-Content-Type-Options: nosniff` and `Connection: close`; a 401 also carries
/// `WWW-Authenticate: Bearer` unless the handler set its own.
#[derive(Clone, Debug)]
pub struct Response {
    status: u16,
    content_type: &'static str,
    cache_control: &'static str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

/// A header [`Response::with_header`] refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidHeader {
    name: String,
}

impl fmt::Display for InvalidHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the response header {:?} has an invalid name or value, or is one the server writes itself", self.name)
    }
}

impl std::error::Error for InvalidHeader {}

impl Response {
    /// A reply with these bytes. A `status` outside 100 to 599 is sent as 500.
    pub fn new(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        let status = if (100..=599).contains(&status) { status } else { 500 };
        Self { status, content_type, cache_control: "no-store", headers: Vec::new(), body }
    }

    /// `value` as `application/json`.
    pub fn json(status: u16, value: &Value) -> Self {
        Self::new(status, "application/json", value.to_string().into_bytes())
    }

    /// `{"error": message}` as `application/json`.
    pub fn error(status: u16, message: &str) -> Self {
        Self::json(status, &json!({ "error": message }))
    }

    /// `text` as `text/plain; charset=utf-8`.
    pub fn text(status: u16, text: impl Into<String>) -> Self {
        Self::new(status, "text/plain; charset=utf-8", text.into().into_bytes())
    }

    /// Replace the `Cache-Control` value (`no-store` by default).
    #[must_use]
    pub fn with_cache_control(mut self, value: &'static str) -> Self {
        self.cache_control = value;
        self
    }

    /// Add a header, written after the server's own in the order added.
    ///
    /// # Errors
    ///
    /// A name that is not an HTTP token, a value with a control character or non-ASCII byte, or a
    /// header the server writes itself (`Content-Type`, `Content-Length`, `Cache-Control`,
    /// `Connection`, `Transfer-Encoding`, `X-Content-Type-Options`).
    pub fn with_header(mut self, name: &str, value: &str) -> Result<Self, InvalidHeader> {
        let own = OWN_HEADERS.iter().any(|own| own.eq_ignore_ascii_case(name));
        if own || !is_token(name) || !is_value(value) {
            return Err(InvalidHeader { name: name.chars().take(64).collect() });
        }
        self.headers.push((name.to_owned(), value.to_owned()));
        Ok(self)
    }

    /// The status code.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// The body.
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// The value of a header added with [`Response::with_header`].
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(added, _)| added.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }

    /// The status line and headers, ending with the blank line.
    pub(crate) fn allows_body(&self) -> bool {
        !matches!(self.status, 100..=199 | 204 | 205 | 304)
    }

    pub(crate) fn head_bytes(&self) -> Vec<u8> {
        // The two static fields are the caller's literals; one that would break the framing is replaced.
        let content_type = if is_value(self.content_type) { self.content_type } else { "application/octet-stream" };
        let cache_control = if is_value(self.cache_control) { self.cache_control } else { "no-store" };
        let mut head = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {content_type}\r\nCache-Control: {cache_control}\r\nX-Content-Type-Options: nosniff\r\n",
            self.status,
            reason(self.status),
        );
        if self.allows_body() {
            head.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        }
        if self.status == 401 && self.header("www-authenticate").is_none() {
            head.push_str("WWW-Authenticate: Bearer\r\n");
        }
        for (name, value) in &self.headers {
            head.push_str(name);
            head.push_str(": ");
            head.push_str(value);
            head.push_str("\r\n");
        }
        head.push_str("Connection: close\r\n\r\n");
        head.into_bytes()
    }
}

fn is_token(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

fn is_value(value: &str) -> bool {
    value.bytes().all(|byte| byte == b'\t' || (b' '..=b'~').contains(&byte))
}

/// The RFC 9110 reason phrase.
fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        422 => "Unprocessable Content",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => "Unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::Response;

    #[test]
    fn a_header_cannot_split_the_reply_or_override_the_framing() {
        let reply = || Response::text(200, "ok");
        assert!(reply().with_header("X-Note", "one\r\nSet-Cookie: a=b").is_err());
        assert!(reply().with_header("X-Note\r\n", "one").is_err());
        assert!(reply().with_header("content-length", "0").is_err());
        assert!(reply().with_header("Connection", "keep-alive").is_err());
        let head = String::from_utf8(reply().with_header("Vary", "Origin").unwrap().head_bytes()).unwrap();
        assert!(head.contains("\r\nVary: Origin\r\n"));
        assert_eq!(head.matches("\r\n\r\n").count(), 1);
    }
}
