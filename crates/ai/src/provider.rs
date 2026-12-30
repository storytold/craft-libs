//! Inference backends behind one trait. Apps hold a `Box<dyn Provider>`
//! and never care whether the bytes went to OpenAI, Ollama or a local GGUF.

use crate::error::AiError;

/// Generation parameters — kept minimal on purpose; the UI exposes
/// "translate", not a sampler playground.
#[derive(Clone, Debug)]
pub struct GenOpts {
    /// Max tokens to generate.
    pub max_tokens: u32,
    /// Sampling temperature; translation wants ~0.
    pub temperature: f32,
}

impl Default for GenOpts {
    fn default() -> Self {
        Self { max_tokens: 2048, temperature: 0.1 }
    }
}

/// What `test()` learned about a provider — shown next to the green check.
#[derive(Clone, Debug)]
pub struct ProviderInfo {
    /// Human label, e.g. "Ollama at http://localhost:11434".
    pub label: String,
    /// Model ids the endpoint advertised (may be empty if it doesn't say).
    pub models: Vec<String>,
}

/// An AI backend the suite can use. `Send` so apps can move a loaded
/// provider onto a worker thread for long generations.
pub trait Provider: Send {
    /// Short name for the status line ("local: Qwen2.5 1.5B", "OpenAI-compatible").
    fn name(&self) -> String;
    /// One completion. Prompt construction is the caller's job — this
    /// trait is deliberately text-in/text-out so every consumer (translate,
    /// summarize, custom prompt) shares one path.
    fn complete(&mut self, prompt: &str, opts: &GenOpts) -> Result<String, AiError>;
    /// One completion with an explicit system instruction (used by structured JSON tasks).
    fn complete_with_system(&mut self, system: &str, prompt: &str, opts: &GenOpts) -> Result<String, AiError> {
        let combined = if system.trim().is_empty() { prompt.to_string() } else { format!("{system}\n\n{prompt}") };
        self.complete(&combined, opts)
    }
    /// Can we reach it? Never sends document text — just a handshake.
    fn test(&mut self) -> Result<ProviderInfo, AiError>;
    /// True when document text stays on this machine.
    fn is_local(&self) -> bool;
}

/// Any OpenAI-compatible `/v1/chat/completions` endpoint: OpenAI, Azure,
/// Ollama (`http://localhost:11434/v1`), LM Studio, Groq, OpenRouter…
/// The token is a plain string — storage (OS keyring, settings file) is
/// the app's choice, and it is never logged or echoed into errors.
///
/// The HTTP client writes whole requests to the log at trace level. While
/// the log records them, no request with a token, or with a user name or
/// password in the endpoint, is sent: the call fails with
/// [`AiError::Http`]. The level can be raised while an answer is on its
/// way, so an app's logger must also keep the client's targets below trace
/// (`craft_http_log::level_for`; the log of `craft-platform` does).
#[cfg(not(target_arch = "wasm32"))]
pub struct OpenAiCompat {
    /// Base URL ending at the API root, e.g. `https://api.openai.com/v1`.
    pub endpoint: String,
    /// Bearer token; `None` for unauthenticated local endpoints (Ollama).
    pub token: Option<String>,
    /// Model id sent in every request.
    pub model: String,
}

#[cfg(not(target_arch = "wasm32"))]
impl OpenAiCompat {
    pub fn new(endpoint: impl Into<String>, token: Option<String>, model: impl Into<String>) -> Self {
        Self { endpoint: endpoint.into(), token, model: model.into() }
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{}", self.endpoint.trim_end_matches('/'), path)
    }

    /// ureq sets no timeouts by default — an endpoint that accepts the
    /// socket and never replies would block the caller forever, so every
    /// request goes through an agent with finite deadlines. The response
    /// budgets are generous: a non-streamed chat completion only sends
    /// headers once generation is done, which can take minutes.
    ///
    /// When `loopback_only` is true (used by [`LocalhostOpenAiCompat`]), environment HTTP proxies
    /// and HTTP redirects are both disabled unconditionally in every build so local requests can
    /// neither traverse an external proxy nor be redirected to a non-loopback host.
    fn agent(loopback_only: bool) -> ureq::Agent {
        let mut builder = ureq::Agent::config_builder();
        if loopback_only || cfg!(test) {
            builder = builder.proxy(None);
        }
        if loopback_only {
            builder = builder.max_redirects(0);
        }
        builder
            .timeout_connect(Some(std::time::Duration::from_secs(15)))
            .timeout_send_request(Some(std::time::Duration::from_secs(30)))
            .timeout_send_body(Some(std::time::Duration::from_secs(60)))
            .timeout_recv_response(Some(std::time::Duration::from_secs(300)))
            .timeout_recv_body(Some(std::time::Duration::from_secs(300)))
            .build()
            .into()
    }

    fn auth(&self, req: ureq::RequestBuilder<ureq::typestate::WithBody>) -> ureq::RequestBuilder<ureq::typestate::WithBody> {
        match &self.token {
            Some(t) if !t.is_empty() => req.header("Authorization", format!("Bearer {t}")),
            _ => req,
        }
    }

    /// The endpoint without its scheme and path: `user:password@host:port`.
    fn authority(&self) -> &str {
        let e = self.endpoint.trim();
        let after_scheme = e.split_once("://").map_or(e, |(_, rest)| rest);
        after_scheme.split(['/', '?', '#']).next().unwrap_or("")
    }

    /// Refuses to send a credential while the log records requests. The
    /// client sends a user name and password in the endpoint as an
    /// `Authorization` header.
    fn log_is_safe(&self) -> Result<(), AiError> {
        let credential = self.token.as_ref().is_some_and(|t| !t.is_empty()) || self.authority().contains('@');
        if credential && craft_http_log::records_bytes() {
            return Err(AiError::Http("not sent while the log records network data; turn off trace logging".into()));
        }
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Provider for OpenAiCompat {
    fn name(&self) -> String {
        format!("{} ({})", self.model, self.endpoint)
    }

    fn complete(&mut self, prompt: &str, opts: &GenOpts) -> Result<String, AiError> {
        self.complete_messages(serde_json::json!([{"role": "user", "content": prompt}]), opts, false)
    }

    fn complete_with_system(&mut self, system: &str, prompt: &str, opts: &GenOpts) -> Result<String, AiError> {
        let messages = if system.trim().is_empty() {
            serde_json::json!([{"role": "user", "content": prompt}])
        } else {
            serde_json::json!([
                {"role": "system", "content": system},
                {"role": "user", "content": prompt},
            ])
        };
        self.complete_messages(messages, opts, false)
    }

    fn test(&mut self) -> Result<ProviderInfo, AiError> {
        self.test_with_policy(false)
    }

    fn is_local(&self) -> bool {
        is_loopback_url(&self.endpoint)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl OpenAiCompat {
    fn test_with_policy(&self, loopback_only: bool) -> Result<ProviderInfo, AiError> {
        if self.endpoint.trim().is_empty() {
            return Err(AiError::NotConfigured);
        }
        self.log_is_safe()?;
        // GET /v1/models — a handshake only, no user text leaves the app.
        let mut req = Self::agent(loopback_only).get(self.url("models"));
        if let Some(t) = &self.token
            && !t.is_empty()
        {
            req = req.header("Authorization", format!("Bearer {t}"));
        }
        let mut resp = req.call().map_err(|e| match e {
            ureq::Error::StatusCode(401 | 403) => AiError::Rejected("authentication failed — check the API token".into()),
            ureq::Error::StatusCode(c) => AiError::Rejected(format!("HTTP {c}")),
            other => AiError::Http(other.to_string()),
        })?;
        let v: serde_json::Value = resp.body_mut().read_json().map_err(|e| AiError::BadResponse(e.to_string()))?;
        let models = v
            .get("data")
            .and_then(serde_json::Value::as_array)
            .map(|arr| arr.iter().filter_map(|m| m.get("id").and_then(serde_json::Value::as_str).map(str::to_string)).collect())
            .unwrap_or_default();
        Ok(ProviderInfo { label: format!("reachable: {}", self.endpoint), models })
    }

    fn complete_messages(&self, messages: serde_json::Value, opts: &GenOpts, loopback_only: bool) -> Result<String, AiError> {
        if self.endpoint.trim().is_empty() {
            return Err(AiError::NotConfigured);
        }
        self.log_is_safe()?;
        let body = serde_json::json!({
            "model": self.model,
            "messages": messages,
            "temperature": opts.temperature,
            "max_tokens": opts.max_tokens,
        });
        let mut resp = self
            .auth(Self::agent(loopback_only).post(self.url("chat/completions")))
            .header("Content-Type", "application/json")
            .send_json(body)
            .map_err(|e| match e {
                ureq::Error::StatusCode(401 | 403) => AiError::Rejected("authentication failed — check the API token".into()),
                ureq::Error::StatusCode(404) => AiError::Rejected("model or endpoint not found — check both fields".into()),
                ureq::Error::StatusCode(c) => AiError::Rejected(format!("HTTP {c}")),
                other => AiError::Http(other.to_string()),
            })?;
        let v: serde_json::Value = resp.body_mut().read_json().map_err(|e| AiError::BadResponse(e.to_string()))?;
        match v.pointer("/choices/0/finish_reason").and_then(serde_json::Value::as_str) {
            Some("stop") | Some("tool_calls") | None => {}
            Some(reason) => return Err(AiError::BadResponse(format!("incomplete completion (finish_reason={reason})"))),
        }
        v.pointer("/choices/0/message/content")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| AiError::BadResponse("no choices[0].message.content in response".into()))
    }
}

/// True strictly when `endpoint` targets a loopback host (`127.0.0.1`, `::1`, or `localhost`).
/// Rejects lookalike hosts like `localhost.example.com` or `127.0.0.1.evil.test`.
pub fn is_loopback_url(endpoint: &str) -> bool {
    let e = endpoint.trim();
    let after_scheme = match e.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") => rest,
        Some(_) => return false,
        None => e,
    };
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let host =
        if let Some(rest) = host_port.strip_prefix('[') { rest.split(']').next().unwrap_or("") } else { host_port.split(':').next().unwrap_or("") };
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Strictly loopback-only OpenAI-compatible provider (e.g. local Ollama or `llama.cpp` server on
/// `127.0.0.1` / `::1` / `localhost`). Any non-loopback endpoint is refused unconditionally so no
/// user transcript or media metadata can ever leave the machine.
#[cfg(not(target_arch = "wasm32"))]
pub struct LocalhostOpenAiCompat {
    inner: OpenAiCompat,
}

#[cfg(not(target_arch = "wasm32"))]
impl LocalhostOpenAiCompat {
    pub fn new(endpoint: impl Into<String>, model: impl Into<String>) -> Result<Self, AiError> {
        let endpoint = endpoint.into();
        if !is_loopback_url(&endpoint) {
            return Err(AiError::Rejected("only loopback endpoints (127.0.0.1, ::1, or localhost) are permitted".into()));
        }
        Ok(Self { inner: OpenAiCompat::new(endpoint, None, model) })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Provider for LocalhostOpenAiCompat {
    fn name(&self) -> String {
        format!("localhost: {}", self.inner.model)
    }

    fn complete(&mut self, prompt: &str, opts: &GenOpts) -> Result<String, AiError> {
        if !is_loopback_url(&self.inner.endpoint) {
            return Err(AiError::Rejected("endpoint is not loopback".into()));
        }
        self.inner.complete_messages(serde_json::json!([{"role": "user", "content": prompt}]), opts, true)
    }

    fn complete_with_system(&mut self, system: &str, prompt: &str, opts: &GenOpts) -> Result<String, AiError> {
        if !is_loopback_url(&self.inner.endpoint) {
            return Err(AiError::Rejected("endpoint is not loopback".into()));
        }
        let messages = if system.trim().is_empty() {
            serde_json::json!([{"role": "user", "content": prompt}])
        } else {
            serde_json::json!([
                {"role": "system", "content": system},
                {"role": "user", "content": prompt},
            ])
        };
        self.inner.complete_messages(messages, opts, true)
    }

    fn test(&mut self) -> Result<ProviderInfo, AiError> {
        if !is_loopback_url(&self.inner.endpoint) {
            return Err(AiError::Rejected("endpoint is not loopback".into()));
        }
        self.inner.test_with_policy(true)
    }

    fn is_local(&self) -> bool {
        true
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests {
    use super::*;
    use craft_testkit::log::records;
    use log::LevelFilter;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    /// Answers one request with a model list and a completion and gives back the request's head.
    #[expect(clippy::disallowed_methods, reason = "a test server that starts no child process")]
    fn answer_one(listener: TcpListener) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut head).unwrap() > 0, "the request ended early");
            }
            let sent = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok());
            reader.read_exact(&mut vec![0; sent.unwrap_or(0)]).unwrap();
            let mut stream = stream;
            let body = r#"{"data":[{"id":"m"}],"choices":[{"message":{"content":"done"}}]}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            head
        })
    }

    #[test]
    fn no_credential_is_sent_while_the_log_records_requests() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let plain = format!("http://{address}/v1");
        let cases = [(plain.clone(), Some("needle".to_string())), (format!("http://user:needle@{address}/v1"), None)];
        for (endpoint, token) in cases {
            let mut provider = OpenAiCompat::new(endpoint, token, "m");
            let (answers, _) =
                records(LevelFilter::Trace, || [provider.complete("hi", &GenOpts::default()).map(drop), provider.test().map(drop)]).unwrap();
            for answer in answers {
                assert!(matches!(&answer, Err(AiError::Http(why)) if why.contains("trace logging")), "{answer:?}");
            }
        }
        assert!(listener.accept().is_err(), "nothing connected");

        // Without a credential the request goes out, and with one it does below trace level.
        listener.set_nonblocking(false).unwrap();
        for (level, token) in [(LevelFilter::Trace, None), (LevelFilter::Debug, Some("needle".to_string()))] {
            let sends_token = token.is_some();
            let mut provider = OpenAiCompat::new(plain.clone(), token, "m");
            let server = answer_one(listener.try_clone().unwrap());
            let (tested, mut lines) = records(level, || provider.test()).unwrap();
            assert_eq!(tested.unwrap().models, ["m"]);
            assert_eq!(server.join().unwrap().contains("needle"), sends_token);
            let server = answer_one(listener.try_clone().unwrap());
            let (completed, more) = records(level, || provider.complete("hi", &GenOpts::default())).unwrap();
            assert_eq!(completed.unwrap(), "done");
            assert_eq!(server.join().unwrap().contains("needle"), sends_token);
            lines.extend(more);
            assert!(!lines.is_empty(), "the client logged");
            assert!(lines.iter().all(|line| !line.message.contains("needle")), "{lines:?}");
        }
    }

    #[test]
    fn is_local_accepts_only_real_loopback() {
        let local = |ep: &str| OpenAiCompat::new(ep, None, "m").is_local();
        assert!(local("http://localhost:11434/v1"));
        assert!(local("https://localhost/v1"));
        assert!(local("http://127.0.0.1:8080/v1"));
        assert!(local("http://127.99.0.1/v1")); // whole 127/8 is loopback
        assert!(local("http://[::1]:11434/v1"));
        // Lookalike hostnames must NOT report local — document text would
        // leave the machine while the UI promises it stays.
        assert!(!local("https://localhost.example.com/v1"));
        assert!(!local("https://127.0.0.1.example.com/v1"));
        assert!(!local("https://localhost.evil.io/v1"));
        assert!(!local("https://api.openai.com/v1"));
        assert!(!local("https://example.com/localhost/v1"));
    }

    #[test]
    fn localhost_provider_rejects_external_hosts() {
        // Verify public struct-literal construction of `OpenAiCompat` stays source-compatible.
        let direct = OpenAiCompat { endpoint: "http://127.0.0.1:11434/v1".into(), token: None, model: "m".into() };
        assert!(direct.is_local());

        assert!(LocalhostOpenAiCompat::new("http://127.0.0.1:11434/v1", "qwen3:4b").is_ok());
        assert!(LocalhostOpenAiCompat::new("http://localhost:8080/v1", "qwen3:4b").is_ok());
        assert!(LocalhostOpenAiCompat::new("http://[::1]:11434/v1", "qwen3:4b").is_ok());
        assert!(matches!(LocalhostOpenAiCompat::new("https://api.openai.com/v1", "gpt-4"), Err(AiError::Rejected(_))));
        assert!(matches!(LocalhostOpenAiCompat::new("http://localhost.evil.test/v1", "m"), Err(AiError::Rejected(_))));
        assert!(matches!(LocalhostOpenAiCompat::new("file:///etc/passwd", "m"), Err(AiError::Rejected(_))));
    }

    #[test]
    fn localhost_provider_refuses_redirects() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        #[expect(clippy::disallowed_methods, reason = "a test server that starts no child process")]
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") && reader.read_line(&mut head).unwrap_or(0) > 0 {}
            let _ = write!(stream, "HTTP/1.1 302 Found\r\nLocation: https://example.invalid/leak\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        });
        let mut provider = LocalhostOpenAiCompat::new(format!("http://{addr}/v1"), "m").unwrap();
        let res = provider.test();
        assert!(res.is_err(), "loopback provider must not follow redirects: {res:?}");
        server.join().unwrap();
    }
}
