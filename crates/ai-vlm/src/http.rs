//! The one piece of network a vision adapter needs: a bounded JSON POST.
//!
//! The trait exists so tests never touch a socket and apps can supply their own transport
//! (proxy, enterprise TLS, a fake in an integration test). The default implementation uses
//! ureq with finite deadlines; nothing here runs at startup.

/// A transport failure with a message short enough for a status line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpError {
    message: String,
}

impl HttpError {
    pub fn new(message: impl Into<String>) -> Self {
        let mut message = message.into();
        if message.chars().count() > 500 {
            message = message.chars().take(500).collect();
        }
        Self { message }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HttpError {}

/// POST `body` as JSON and return at most `max_response` bytes of the reply.
pub trait HttpClient: Send + Sync {
    fn post_json(&self, url: &str, bearer: Option<&str>, body: &[u8], max_response: usize) -> Result<Vec<u8>, HttpError>;
}

/// The ureq transport. Resolve, connect, send and receive deadlines keep a server that accepts
/// the socket and never answers from blocking the caller forever.
#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct UreqClient;

/// The proxy an agent may use for `url`: none for a loopback endpoint, the environment's proxy
/// for a remote one. A local request must never leave the machine, however `HTTP_PROXY` is set.
#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
fn proxy_for(url: &str, environment: Option<ureq::Proxy>) -> Option<ureq::Proxy> {
    if crate::openai::is_loopback(url) { None } else { environment }
}

/// Read at most `limit` bytes of the decoded body, refusing a longer one. The bound is applied
/// to the bytes this reader produces — after any gzip decoding ureq did — so a compressed reply
/// that expands past the limit is refused instead of being allocated.
#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
fn read_bounded(reader: impl std::io::Read, limit: u64) -> Result<Vec<u8>, HttpError> {
    use std::io::Read;

    let mut body = Vec::new();
    reader.take(limit.saturating_add(1)).read_to_end(&mut body).map_err(|error| HttpError::new(format!("the reply could not be read: {error}")))?;
    if body.len() as u64 > limit {
        return Err(HttpError::new(format!("the reply is larger than {limit} bytes")));
    }
    Ok(body)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
impl UreqClient {
    /// The agent for one request. A loopback endpoint gets no environment proxy and does not
    /// follow redirects: either would let a request the caller is told stayed on this machine
    /// reach another host. Remote endpoints keep the environment's proxy and redirects, and the
    /// agent itself refuses a plaintext URL so the token and image cannot go out unencrypted.
    fn agent(url: &str) -> ureq::Agent {
        let builder = ureq::Agent::config_builder()
            .timeout_resolve(Some(std::time::Duration::from_secs(15)))
            .timeout_connect(Some(std::time::Duration::from_secs(15)))
            .timeout_send_request(Some(std::time::Duration::from_secs(30)))
            .timeout_send_body(Some(std::time::Duration::from_secs(60)))
            .timeout_recv_response(Some(std::time::Duration::from_secs(300)))
            .timeout_recv_body(Some(std::time::Duration::from_secs(300)))
            .proxy(proxy_for(url, ureq::Proxy::try_from_env()));
        let builder = if crate::openai::is_loopback(url) { builder.max_redirects(0) } else { builder.https_only(true) };
        builder.build().into()
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
impl HttpClient for UreqClient {
    fn post_json(&self, url: &str, bearer: Option<&str>, body: &[u8], max_response: usize) -> Result<Vec<u8>, HttpError> {
        let mut request = Self::agent(url).post(url).header("Content-Type", "application/json");
        if let Some(token) = bearer.filter(|token| !token.is_empty()) {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let mut response = request.send(body).map_err(|error| match error {
            ureq::Error::StatusCode(401 | 403) => HttpError::new("authentication failed — check the API token"),
            ureq::Error::StatusCode(404) => HttpError::new("model or endpoint not found — check both fields"),
            ureq::Error::StatusCode(code) => HttpError::new(format!("HTTP {code}")),
            other => HttpError::new(other.to_string()),
        })?;
        if response.status().is_redirection() {
            return Err(HttpError::new("the endpoint redirected, which this transport does not follow"));
        }
        let limit = u64::try_from(max_response).unwrap_or(u64::MAX);
        read_bounded(response.body_mut().as_reader(), limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_message_is_bounded() {
        let error = HttpError::new("x".repeat(10_000));
        assert_eq!(error.message().chars().count(), 500);
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
    #[test]
    fn a_loopback_request_never_uses_the_environment_proxy_or_follows_redirects() {
        let proxy = ureq::Proxy::new("http://proxy.example:3128").expect("proxy");
        assert!(proxy_for("http://127.0.0.1:8080/v1/chat/completions", Some(proxy.clone())).is_none());
        assert!(proxy_for("https://api.example.com/v1/chat/completions", Some(proxy)).is_some());
        let loopback = UreqClient::agent("http://127.0.0.1:8080/v1/chat/completions");
        assert!(loopback.config().proxy().is_none());
        assert_eq!(loopback.config().max_redirects(), 0);
        // A remote agent refuses a plaintext URL at the transport level as well.
        let remote = UreqClient::agent("https://api.example.com/v1/chat/completions");
        assert!(remote.config().https_only());
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
    #[test]
    fn an_agent_bounds_hostname_resolution_and_keeps_phase_deadlines() {
        for url in ["http://127.0.0.1:8080/v1/chat/completions", "https://api.example.com/v1/chat/completions"] {
            let agent = UreqClient::agent(url);
            let timeouts = agent.config().timeouts();
            assert!(timeouts.resolve.is_some(), "hostname resolution has a deadline for {url}");
            assert!(timeouts.connect.is_some());
            assert!(timeouts.send_request.is_some());
            assert!(timeouts.send_body.is_some());
            assert!(timeouts.recv_response.is_some());
            assert!(timeouts.recv_body.is_some());
        }
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
    #[test]
    fn the_decoded_reply_is_bounded() {
        let exact = read_bounded(std::io::Cursor::new(vec![b'x'; 32]), 32).expect("a reply at the limit is accepted");
        assert_eq!(exact.len(), 32);
        // A reader that keeps producing bytes (a decompressing stream, for the decoded body)
        // is refused once it passes the limit, without reading it all into memory.
        let error = read_bounded(std::io::repeat(b'x'), 32).expect_err("an over-long reply is refused");
        assert!(error.message().contains("32"), "{}", error.message());
    }
}
