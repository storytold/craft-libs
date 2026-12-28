//! The HTTP requests an uploader makes, behind a trait so the protocol is tested without a network.

use crate::PublishError;

/// The response bodies an uploader reads are small JSON documents; anything larger is refused.
pub const MAX_RESPONSE_BYTES: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Method {
    Post,
    Put,
}

/// One request. Not `Debug`: its headers carry the access token.
#[non_exhaustive]
pub struct Request<'a> {
    pub method: Method,
    pub url: &'a str,
    pub headers: Vec<(&'static str, String)>,
    pub body: &'a [u8],
}

impl Request<'_> {
    /// The value of header `name` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Not `Debug` by derive: a token endpoint's body holds the access and refresh tokens, and an
/// upload's `Location` header is the upload session, so Debug shows header names and the body's
/// length only. A [`Transport`] outside this crate builds one with [`Response::new`].
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl std::fmt::Debug for Response {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("headers", &self.headers.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .field("body", &format_args!("<{} bytes>", self.body.len()))
            .finish()
    }
}

impl Response {
    /// A response with status `status`, header pairs `headers` (name, value) and body `body`.
    pub fn new(status: u16, headers: Vec<(String, String)>, body: Vec<u8>) -> Self {
        Self { status, headers, body }
    }

    /// The value of header `name` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// The request never got an HTTP answer (no connection, a dropped connection, a timeout).
/// Uploaders treat it like a server error: wait, ask how much arrived, and go on. The one exception is
/// `UreqTransport`'s refusal to send while the log records requests, which ends the step at once with
/// [`PublishError::LogRecordsRequests`].
/// A [`Transport`] outside this crate builds one with [`TransportError::new`].
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
#[non_exhaustive]
pub struct TransportError(pub String, bool);

impl TransportError {
    /// The error `message` says what happened; it must not quote credentials.
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into(), false)
    }

    /// The request was not sent because the log records requests.
    #[cfg(any(feature = "net", test))]
    pub(crate) fn log_records_requests() -> Self {
        Self(PublishError::LogRecordsRequests.to_string(), true)
    }

    /// Whether asking again gives the same error until the app changes its log.
    pub(crate) fn is_final(&self) -> bool {
        self.1
    }
}

impl From<TransportError> for PublishError {
    fn from(e: TransportError) -> Self {
        if e.is_final() { Self::LogRecordsRequests } else { Self::Network(e.0) }
    }
}

/// Sends one request and returns the server's answer, whatever its status: redirects are not
/// followed (YouTube's `308 Resume Incomplete` is an answer, not a redirect) and 4xx/5xx are
/// responses, not errors.
pub trait Transport {
    fn send(&self, request: &Request<'_>) -> Result<Response, TransportError>;

    /// [`send`](Self::send), calling `watch` with the number of body bytes handed to the network
    /// so far while the body goes out (never with 0 or the whole length); when `watch` returns
    /// false the request stops with an error. A transport that can't tell sends the request and
    /// reports nothing.
    fn send_watched(&self, request: &Request<'_>, watch: &mut dyn FnMut(u64) -> bool) -> Result<Response, TransportError> {
        let _ = watch;
        self.send(request)
    }
}

/// Whether this build has the HTTPS transport (feature `net`).
pub const AVAILABLE: bool = cfg!(feature = "net");

/// The HTTPS transport, when this build has one (feature `net`). `user_agent` names the app, as
/// `Name/1.2.3`.
pub fn default_transport(user_agent: &str) -> Option<Box<dyn Transport>> {
    #[cfg(feature = "net")]
    return Some(Box::new(UreqTransport::new(user_agent)));
    #[cfg(not(feature = "net"))]
    {
        let _ = user_agent;
        None
    }
}

#[cfg(feature = "net")]
pub use net::UreqTransport;

/// `text` with `url` taken out, for an error that may quote it: for an upload session the address
/// is a credential. Besides the whole address, its query and each longer query value (the
/// session's `upload_id`) are replaced, raw and percent-decoded, so a library that prints the
/// address in another shape (decoded, reordered, cut short) doesn't let it through.
pub fn scrub_url(text: &str, url: &str) -> String {
    const HIDDEN: &str = "<upload address>";
    let mut out = text.replace(url, HIDDEN);
    if let Some((_, query)) = url.split_once('?') {
        let query = query.split('#').next().unwrap_or_default();
        let mut secrets: Vec<String> = vec![query.to_string()];
        for value in query.split('&').filter_map(|p| p.split_once('=').map(|(_, v)| v)) {
            secrets.push(value.to_string());
            secrets.push(percent_decode(value));
        }
        secrets.retain(|s| s.len() >= 8);
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        for s in secrets {
            out = out.replace(&s, HIDDEN);
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                i += 1;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(feature = "net")]
mod net {
    use super::{MAX_RESPONSE_BYTES, Method, Request, Response, Transport, TransportError, scrub_url};
    use std::io::Read;
    use std::time::Duration;

    /// HTTPS over ureq with rustls and the ring crypto provider (the process's default provider,
    /// when the app installed one), and the operating system's certificate verifier.
    ///
    /// ureq writes whole requests and addresses to the log at trace level, and each request here
    /// carries a token, a client secret or an upload session's address. While the log records
    /// either, nothing is sent. The level can be raised while an answer is on its way, so an app's
    /// logger must also keep ureq's targets below trace (`craft_http_log::level_for`; the log of
    /// `craft-platform` does).
    pub struct UreqTransport {
        agent: ureq::Agent,
    }

    impl UreqTransport {
        /// `user_agent` names the app, as `Name/1.2.3`. Only visible ASCII characters and spaces go
        /// into the header; anything else (control characters, line breaks, non-ASCII) is left out.
        pub fn new(user_agent: &str) -> Self {
            let agent = ureq::Agent::config_builder()
                .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
                .http_status_as_error(false)
                .max_redirects(0)
                // ureq panics on a header value it can't send, and writes this one as it is to a
                // proxy's CONNECT request.
                .user_agent(header_text(user_agent))
                .timeout_connect(Some(Duration::from_secs(30)))
                // A chunk is at most 64 MiB; a stalled connection must not block forever.
                .timeout_send_body(Some(Duration::from_secs(15 * 60)))
                .timeout_recv_response(Some(Duration::from_secs(5 * 60)))
                .timeout_recv_body(Some(Duration::from_secs(60)))
                .build()
                .into();
            Self { agent }
        }
    }

    /// `text` as a header value any HTTP stack takes: visible ASCII and spaces, trimmed.
    fn header_text(text: &str) -> String {
        let kept: String = text.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').collect();
        kept.trim().to_string()
    }

    impl Transport for UreqTransport {
        fn send(&self, request: &Request<'_>) -> Result<Response, TransportError> {
            self.send_body(request, request.body)
        }

        fn send_watched(&self, request: &Request<'_>, watch: &mut dyn FnMut(u64) -> bool) -> Result<Response, TransportError> {
            let mut body = Watched { rest: request.body, sent: 0, watch };
            self.send_body(request, ureq::SendBody::from_reader(&mut body))
        }
    }

    impl UreqTransport {
        fn send_body(&self, request: &Request<'_>, body: impl ureq::AsSendBody) -> Result<Response, TransportError> {
            if craft_http_log::records_bytes() || craft_http_log::records_addresses() {
                return Err(TransportError::log_records_requests());
            }
            let mut builder = match request.method {
                Method::Post => self.agent.post(request.url),
                Method::Put => self.agent.put(request.url),
            };
            for (name, value) in &request.headers {
                builder = builder.header(*name, value);
            }
            // A body read as it goes has no length of its own; saying it keeps the request
            // length-delimited rather than chunked.
            builder = builder.header("Content-Length", request.body.len().to_string());
            // Error texts may quote the URL, which for an upload session is a credential.
            let fail = |e: ureq::Error| TransportError::new(scrub_url(&e.to_string(), request.url));
            let response = builder.send(body).map_err(fail)?;
            let status = response.status().as_u16();
            let headers = response.headers().iter().filter_map(|(k, v)| v.to_str().ok().map(|v| (k.as_str().to_string(), v.to_string()))).collect();
            let body = response.into_body().with_config().limit(MAX_RESPONSE_BYTES).read_to_vec().map_err(fail)?;
            Ok(Response { status, headers, body })
        }
    }

    /// A request body that tells `watch` how much of it was taken before handing out more.
    struct Watched<'a, 'w> {
        rest: &'a [u8],
        sent: u64,
        watch: &'w mut dyn FnMut(u64) -> bool,
    }

    impl Read for Watched<'_, '_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.rest.is_empty() {
                return Ok(0);
            }
            if self.sent > 0 && !(self.watch)(self.sent) {
                return Err(std::io::Error::other("stopped"));
            }
            let n = self.rest.read(buf)?;
            self.sent = self.sent.saturating_add(n as u64);
            Ok(n)
        }
    }
}

#[cfg(test)]
mod scrub_tests {
    #[test]
    fn a_response_prints_no_tokens_or_header_values() {
        let response = super::Response {
            status: 200,
            headers: vec![("Location".into(), "https://upload.example/?upload_id=SESSION-SECRET".into())],
            body: br#"{"access_token":"ya29.ACCESS-SECRET","refresh_token":"1//REFRESH-SECRET"}"#.to_vec(),
        };
        let shown = format!("{response:?}");
        for secret in ["SESSION-SECRET", "ACCESS-SECRET", "REFRESH-SECRET"] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert!(shown.contains("200") && shown.contains("Location") && shown.contains("73 bytes"), "{shown}");
    }

    use super::scrub_url;

    const URL: &str = "https://www.googleapis.com/upload/youtube/v3/videos?uploadType=resumable&upload_id=AUxyz%2D123_secretSESSION&part=snippet";

    /// The session address is hidden however an error prints it: whole, decoded, with only its
    /// query, or only its upload id.
    #[test]
    fn the_upload_session_is_hidden_in_any_shape() {
        for text in [
            format!("io error on {URL}: reset"),
            "error for https://WWW.googleapis.com/upload/youtube/v3/videos?uploadType=resumable&upload_id=AUxyz%2D123_secretSESSION&part=snippet"
                .to_string(),
            "status 503 for upload_id=AUxyz-123_secretSESSION".to_string(),
            "bad request: AUxyz%2D123_secretSESSION".to_string(),
        ] {
            let out = scrub_url(&text, URL);
            assert!(!out.contains("secretSESSION"), "{out}");
            assert!(out.contains("<upload address>"), "{out}");
        }
        // short parameter values and other text stay readable
        assert_eq!(scrub_url("timed out after 30s (part=snippet)", URL), "timed out after 30s (part=snippet)");
        assert_eq!(scrub_url("no url here", "https://example.com/plain"), "no url here");
    }
}
