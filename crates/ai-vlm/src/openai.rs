//! An OpenAI-compatible vision endpoint: OpenAI, Azure OpenAI, Ollama, LM Studio, llama.cpp's
//! server and any proxy that speaks the same chat-completions shape.
//!
//! The image travels as a `data:` URL inside the message, never as a path the remote side would
//! have to read. The endpoint and token are the caller's; nothing is discovered or fetched at
//! startup. A remote endpoint must be `https://` (the request carries the token and image);
//! plain `http://` is accepted only on loopback.

use std::sync::Arc;

use serde_json::{Value as Json, json};

use crate::error::VlmError;
use crate::http::{HttpClient, HttpError};
use crate::provider::Recognizer;
use crate::request::{MAX_ANSWER_CHARS, VisionRequest, clean_text};

/// The most bytes a chat-completions reply may contain (4 MiB): enough for a large table, far
/// short of a response that would exhaust the caller.
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// The most tokens one answer may generate.
pub const DEFAULT_MAX_TOKENS: u32 = 4096;

/// A vision recognizer backed by an OpenAI-compatible `/chat/completions` endpoint.
pub struct OpenAiVision {
    endpoint: String,
    token: Option<String>,
    model: String,
    client: Arc<dyn HttpClient>,
    max_tokens: u32,
}

impl OpenAiVision {
    /// Build an adapter with the default ureq transport.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(endpoint: impl Into<String>, token: Option<String>, model: impl Into<String>) -> Self {
        Self::with_client(endpoint, token, model, Arc::new(crate::http::UreqClient))
    }

    /// Build an adapter with a caller-supplied transport (tests, a proxy, an app's own client).
    pub fn with_client(endpoint: impl Into<String>, token: Option<String>, model: impl Into<String>, client: Arc<dyn HttpClient>) -> Self {
        Self { endpoint: endpoint.into(), token, model: model.into(), client, max_tokens: DEFAULT_MAX_TOKENS }
    }

    /// Cap the generated answer (1..=32768 tokens).
    pub fn with_max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = max_tokens.clamp(1, 32_768);
        self
    }

    fn url(&self) -> Result<String, VlmError> {
        let endpoint = self.endpoint.trim();
        if endpoint.is_empty() {
            return Err(VlmError::Unavailable("no vision endpoint is configured".into()));
        }
        if endpoint.chars().any(char::is_control) {
            return Err(VlmError::InvalidRequest("the endpoint contains control characters".into()));
        }
        let lower = endpoint.to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) {
            return Err(VlmError::InvalidRequest("the endpoint must start with http:// or https://".into()));
        }
        // The request carries the bearer token and the image bytes: a remote endpoint must be
        // encrypted, and plain HTTP is only for a server on this machine.
        if lower.starts_with("http://") && !is_loopback(endpoint) {
            return Err(VlmError::InvalidRequest("a remote endpoint must use https://; http:// is only allowed on loopback".into()));
        }
        // Append the route to the path, before any query string: an Azure endpoint carries
        // `?api-version=…` and the route has to sit in front of it.
        let (base, query) = match endpoint.split_once('?') {
            Some((base, query)) => (base, Some(query)),
            None => (endpoint, None),
        };
        let base = base.trim_end_matches('/');
        Ok(match query {
            Some(query) => format!("{base}/chat/completions?{query}"),
            None => format!("{base}/chat/completions"),
        })
    }

    fn body(&self, request: &crate::request::ValidatedImage<'_>) -> Result<Vec<u8>, VlmError> {
        let data_url = data_url(request.media_type.as_str(), request.bytes);
        let body = json!({
            "model": self.model,
            "messages": [{
                "role": "user",
                "content": [
                    {"type": "text", "text": request.prompt},
                    {"type": "image_url", "image_url": {"url": data_url}},
                ],
            }],
            "temperature": 0.0,
            "max_tokens": self.max_tokens,
        });
        serde_json::to_vec(&body).map_err(|error| VlmError::InvalidRequest(format!("the request could not be encoded: {error}")))
    }
}

impl Recognizer for OpenAiVision {
    fn name(&self) -> String {
        format!("{} ({})", self.model, self.endpoint)
    }

    fn is_local(&self) -> bool {
        is_loopback(&self.endpoint)
    }

    fn recognize(&self, request: &VisionRequest<'_>) -> Result<String, VlmError> {
        let image = request.validate()?;
        let url = self.url()?;
        let body = self.body(&image)?;
        let bytes = self
            .client
            .post_json(&url, self.token.as_deref(), &body, MAX_RESPONSE_BYTES)
            .map_err(|error: HttpError| VlmError::Http(error.message().to_string()))?;
        let value: Json = serde_json::from_slice(&bytes).map_err(|error| VlmError::BadResponse(format!("the reply is not JSON: {error}")))?;
        parse_completion(&value)
    }
}

/// Read `choices[0].message.content` from a chat-completions reply. A reply cut off at
/// `max_tokens` is refused rather than silently returned short.
pub fn parse_completion(value: &Json) -> Result<String, VlmError> {
    match value.pointer("/choices/0/finish_reason").and_then(Json::as_str) {
        Some("stop") | Some("tool_calls") | None => {}
        Some(reason) => return Err(VlmError::BadResponse(format!("incomplete completion (finish_reason={reason})"))),
    }
    let content = value.pointer("/choices/0/message/content").ok_or_else(|| VlmError::BadResponse("no choices[0].message.content".into()))?;
    let text = match content {
        Json::String(text) => text.clone(),
        // Some compatible servers answer with an array of typed parts.
        Json::Array(parts) => parts.iter().filter_map(|part| part.get("text").and_then(Json::as_str)).collect::<Vec<_>>().join("\n"),
        _ => return Err(VlmError::BadResponse("message.content is not text".into())),
    };
    // A completed answer that is longer than the limit is refused, not truncated: cutting a JSON
    // answer in half would hand the caller text that parses as nothing.
    if text.chars().count() > MAX_ANSWER_CHARS {
        return Err(VlmError::BadResponse(format!("the answer is longer than {MAX_ANSWER_CHARS} characters")));
    }
    let text = clean_text(&text, MAX_ANSWER_CHARS);
    if text.is_empty() {
        return Err(VlmError::BadResponse("the model returned an empty answer".into()));
    }
    Ok(text)
}

/// A `data:` URL for an image. The caller has already checked length and magic.
pub fn data_url(media_type: &str, bytes: &[u8]) -> String {
    let encoded = base64(bytes);
    let mut url = String::with_capacity(media_type.len() + 8 + encoded.len());
    url.push_str("data:");
    url.push_str(media_type);
    url.push_str(";base64,");
    url.push_str(&encoded);
    url
}

/// Standard base64 with padding, written without a dependency.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { ALPHABET[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHABET[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Whether an endpoint's host is loopback. A lookalike (`localhost.example.com`) is not local:
/// promising "nothing leaves this machine" while sending bytes there would be a lie.
pub fn is_loopback(endpoint: &str) -> bool {
    let trimmed = endpoint.trim();
    let Some((_, rest)) = trimmed.split_once("://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let host =
        if let Some(rest) = host_port.strip_prefix('[') { rest.split(']').next().unwrap_or("") } else { host_port.split(':').next().unwrap_or("") };
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpError;
    use std::sync::Mutex;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1];

    #[derive(Default)]
    struct FakeHttp {
        calls: Mutex<Vec<(String, Option<String>, String)>>,
        reply: Vec<u8>,
    }

    impl HttpClient for FakeHttp {
        fn post_json(&self, url: &str, bearer: Option<&str>, body: &[u8], max_response: usize) -> Result<Vec<u8>, HttpError> {
            assert!(body.len() <= max_response + 1_000_000);
            self.calls.lock().map_err(|_| HttpError::new("poisoned"))?.push((
                url.to_string(),
                bearer.map(str::to_string),
                String::from_utf8_lossy(body).to_string(),
            ));
            Ok(self.reply.clone())
        }
    }

    fn reply(content: &str) -> Vec<u8> {
        json!({"choices": [{"message": {"content": content}, "finish_reason": "stop"}]}).to_string().into_bytes()
    }

    fn recognize(client: Arc<FakeHttp>) -> Result<String, VlmError> {
        let adapter = OpenAiVision::with_client("https://api.example.com/v1", Some("secret".into()), "qwen-vl", client);
        adapter.recognize(&VisionRequest { image: PNG, media_type: "image/png", prompt: "read the table" })
    }

    #[test]
    fn the_image_is_a_data_url_and_the_token_is_a_bearer() {
        let client = Arc::new(FakeHttp { reply: reply("{\"rows\": []}"), ..Default::default() });
        let answer = recognize(client.clone()).expect("answer");
        assert_eq!(answer, "{\"rows\": []}");
        let calls = client.calls.lock().expect("calls");
        let (url, bearer, body) = &calls[0];
        assert_eq!(url, "https://api.example.com/v1/chat/completions");
        assert_eq!(bearer.as_deref(), Some("secret"));
        let value: Json = serde_json::from_str(body).expect("body");
        assert_eq!(value["messages"][0]["content"][1]["image_url"]["url"], data_url("image/png", PNG));
        assert_eq!(value["temperature"], 0.0);
    }

    #[test]
    fn a_query_bearing_endpoint_keeps_its_query_after_the_completion_path() {
        let client = Arc::new(FakeHttp { reply: reply("x"), ..Default::default() });
        let adapter = OpenAiVision::with_client(
            "https://resource.openai.azure.com/openai/deployments/qwen-vl?api-version=2024-02-01",
            Some("secret".into()),
            "qwen-vl",
            client.clone(),
        );
        adapter.recognize(&VisionRequest { image: PNG, media_type: "image/png", prompt: "read" }).expect("answer");
        let calls = client.calls.lock().expect("calls");
        assert_eq!(calls[0].0, "https://resource.openai.azure.com/openai/deployments/qwen-vl/chat/completions?api-version=2024-02-01");
    }

    #[test]
    fn a_truncated_completion_is_refused() {
        let client = Arc::new(FakeHttp {
            reply: json!({"choices": [{"message": {"content": "partial"}, "finish_reason": "length"}]}).to_string().into_bytes(),
            ..Default::default()
        });
        assert!(matches!(recognize(client), Err(VlmError::BadResponse(_))));
    }

    #[test]
    fn an_answer_past_the_character_limit_is_refused_not_truncated() {
        let client = Arc::new(FakeHttp { reply: reply(&"x".repeat(MAX_ANSWER_CHARS + 1)), ..Default::default() });
        let error = recognize(client).expect_err("an over-long answer is refused");
        assert!(matches!(error, VlmError::BadResponse(_)), "{error}");
        let client = Arc::new(FakeHttp { reply: reply(&"x".repeat(MAX_ANSWER_CHARS)), ..Default::default() });
        assert_eq!(recognize(client).expect("an answer at the limit is accepted").chars().count(), MAX_ANSWER_CHARS);
    }

    #[test]
    fn an_empty_answer_is_refused() {
        let client = Arc::new(FakeHttp { reply: reply("   "), ..Default::default() });
        assert!(matches!(recognize(client), Err(VlmError::BadResponse(_))));
    }

    #[test]
    fn hostile_image_bytes_never_reach_the_transport() {
        let client = Arc::new(FakeHttp { reply: reply("x"), ..Default::default() });
        let adapter = OpenAiVision::with_client("https://api.example.com/v1", None, "m", client.clone());
        let error = adapter.recognize(&VisionRequest { image: b"<html>", media_type: "image/png", prompt: "read" }).expect_err("refused");
        assert!(matches!(error, VlmError::InvalidRequest(_)));
        assert!(client.calls.lock().expect("calls").is_empty());
    }

    #[test]
    fn a_remote_cleartext_endpoint_is_refused_before_any_request_is_sent() {
        let client = Arc::new(FakeHttp { reply: reply("x"), ..Default::default() });
        let adapter = OpenAiVision::with_client("http://api.example.com/v1", Some("secret".into()), "qwen-vl", client.clone());
        let error = adapter.recognize(&VisionRequest { image: PNG, media_type: "image/png", prompt: "read" }).expect_err("cleartext");
        assert!(matches!(error, VlmError::InvalidRequest(_)), "{error}");
        assert!(client.calls.lock().expect("calls").is_empty(), "no token or image was sent in cleartext");
        // A loopback server may still speak plain HTTP: the bytes never leave this machine.
        let local = OpenAiVision::with_client("http://127.0.0.1:8080/v1", None, "qwen-vl", client);
        assert!(local.is_local());
        local.recognize(&VisionRequest { image: PNG, media_type: "image/png", prompt: "read" }).expect("loopback http works");
    }

    #[test]
    fn loopback_is_exact() {
        assert!(is_loopback("http://localhost:11434/v1"));
        assert!(is_loopback("http://127.0.0.1:8080/v1"));
        assert!(is_loopback("http://[::1]:8080/v1"));
        assert!(!is_loopback("https://localhost.example.com/v1"));
        assert!(!is_loopback("https://api.example.com/localhost"));
    }

    #[test]
    fn base64_matches_the_standard_alphabet_and_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
    }

    #[test]
    fn content_parts_are_joined() {
        let value = json!({"choices": [{"message": {"content": [{"text": "a"}, {"text": "b"}]}}]});
        assert_eq!(parse_completion(&value).expect("text"), "a\nb");
    }
}
