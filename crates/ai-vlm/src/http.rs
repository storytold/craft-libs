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

/// The ureq transport. Connect, send and receive deadlines keep a server that accepts the
/// socket and never answers from blocking the caller forever.
#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct UreqClient;

#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
impl UreqClient {
    fn agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_connect(Some(std::time::Duration::from_secs(15)))
            .timeout_send_request(Some(std::time::Duration::from_secs(30)))
            .timeout_send_body(Some(std::time::Duration::from_secs(60)))
            .timeout_recv_response(Some(std::time::Duration::from_secs(300)))
            .timeout_recv_body(Some(std::time::Duration::from_secs(300)))
            .build()
            .into()
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
impl HttpClient for UreqClient {
    fn post_json(&self, url: &str, bearer: Option<&str>, body: &[u8], max_response: usize) -> Result<Vec<u8>, HttpError> {
        let mut request = Self::agent().post(url).header("Content-Type", "application/json");
        if let Some(token) = bearer.filter(|token| !token.is_empty()) {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let mut response = request.send(body).map_err(|error| match error {
            ureq::Error::StatusCode(401 | 403) => HttpError::new("authentication failed — check the API token"),
            ureq::Error::StatusCode(404) => HttpError::new("model or endpoint not found — check both fields"),
            ureq::Error::StatusCode(code) => HttpError::new(format!("HTTP {code}")),
            other => HttpError::new(other.to_string()),
        })?;
        let limit = u64::try_from(max_response).unwrap_or(u64::MAX);
        response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|error| HttpError::new(format!("the reply could not be read: {error}")))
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
}
