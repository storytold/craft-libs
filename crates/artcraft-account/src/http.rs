//! Calls to the account service. No cookies, no redirects, and no server text in an error.
use crate::{
    config::AccountConfig,
    error::{Error, ErrorKind},
    session::Session,
};
use serde_json::Value;
use std::io::Read;
use ureq::{
    Agent, Body, Proxy, Timeout,
    config::Config,
    http::Response,
    tls::{RootCerts, TlsConfig},
};

/// More than any account answer needs.
const MAX_REPLY: u64 = 64 * 1024;
/// Where the HTTP client writes the raw bytes of every request and answer at trace level.
const RAW_LOG: &str = "ureq_proto::util";

/// A call that gave no usable answer.
pub(crate) struct Fail {
    pub error: Error,
    /// The status the server answered with, when it answered.
    pub status: Option<u16>,
    /// Asking the same thing again may work.
    pub again: bool,
    /// The server may have acted on the request and its answer did not arrive.
    pub lost: bool,
}

impl Fail {
    fn no_answer(message: &str, lost: bool) -> Self {
        Self { error: Error::new(ErrorKind::Network, message), status: None, again: true, lost }
    }

    /// Not JSON. A page from a proxy in between looks like this, so asking again is allowed.
    fn unreadable() -> Self {
        Self { again: true, lost: true, ..Self::unexpected() }
    }

    /// A whole answer without the expected fields. The next one would be the same.
    pub fn unexpected() -> Self {
        let error = Error::new(ErrorKind::Provider, "ArtCraft sent an answer that could not be read");
        Self { error, status: None, again: false, lost: false }
    }

    /// `ours` is an answer with ArtCraft's own error body. A firewall or a proxy in between can send
    /// 401 and 403 too, and that says nothing about the session.
    fn refused(status: u16, ours: bool, retry_after: Option<u64>) -> Self {
        let (kind, message) = match status {
            401 if ours => (ErrorKind::Auth, "ArtCraft did not accept the sign-in"),
            401 | 403 => (ErrorKind::Provider, "ArtCraft or this network refused the request"),
            429 => (ErrorKind::RateLimited, "ArtCraft received too many requests from this network"),
            400 | 404 | 405 | 413 | 422 => (ErrorKind::InvalidRequest, "ArtCraft did not accept the request"),
            _ => (ErrorKind::Provider, "ArtCraft is not responding right now"),
        };
        let mut error = Error::new(kind, message);
        error.retry_after_secs = retry_after;
        Self { error, status: Some(status), again: matches!(status, 408 | 429 | 500..=599), lost: matches!(status, 408 | 500..=599) }
    }
}

pub(crate) struct Reply {
    pub body: Value,
    /// The server's own time, from the `Date` header.
    pub date: Option<String>,
}

pub(crate) struct Http {
    base: String,
    settings: Config,
}

impl Http {
    /// `local` is a service on this computer, which no proxy is asked for.
    pub fn new(config: &AccountConfig, local: bool) -> Self {
        let settings = Agent::config_builder()
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .proxy(if local { None } else { Proxy::try_from_env() })
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_resolve(Some(config.connect_timeout))
            .timeout_connect(Some(config.connect_timeout))
            .timeout_global(Some(config.request_timeout))
            .build();
        Self { base: config.base.clone(), settings }
    }

    /// A new agent for every call. The server also sends the session as a cookie, and an agent
    /// would send it again when another crate turns on the client's cookie feature.
    fn agent(&self) -> Agent {
        Agent::new_with_config(self.settings.clone())
    }

    pub fn get(&self, path: &str, session: &Session) -> Result<Reply, Fail> {
        log_is_safe()?;
        decode(self.agent().get(format!("{}{path}", self.base)).header("session", session.expose()).call())
    }

    pub fn post(&self, path: &str, body: &Value, session: Option<&Session>) -> Result<Reply, Fail> {
        log_is_safe()?;
        let mut request = self.agent().post(format!("{}{path}", self.base)).content_type("application/json");
        if let Some(session) = session {
            request = request.header("session", session.expose());
        }
        decode(request.send(body.to_string().as_bytes()))
    }
}

/// Refuses to send while the program's log would record the raw bytes of a request.
fn log_is_safe() -> Result<(), Fail> {
    if log::log_enabled!(target: RAW_LOG, log::Level::Trace) {
        let message = "the ArtCraft account is off while the log records network data; turn off trace logging";
        return Err(Fail { error: Error::new(ErrorKind::Internal, message), status: None, again: false, lost: false });
    }
    Ok(())
}

/// Whether a failed call may have reached the server. Only a failure that certainly came before a
/// connection counts as not sent. A wrong "maybe" costs a few more questions and a warning about a
/// session that may be open; a wrong "no" leaves one open that nobody hears about.
fn may_have_arrived(error: &ureq::Error) -> bool {
    match error {
        ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::ConnectProxyFailed(_)
        | ureq::Error::Tls(_)
        | ureq::Error::Rustls(_)
        | ureq::Error::Timeout(Timeout::Resolve | Timeout::Connect) => false,
        ureq::Error::Io(e) => e.kind() != std::io::ErrorKind::ConnectionRefused && !is_failed_look_up(e),
        _ => true,
    }
}

/// Whether the host's address was not found. The standard library has no stable error kind for it:
/// Windows gives its own codes, and other systems this message.
fn is_failed_look_up(error: &std::io::Error) -> bool {
    /// `WSAHOST_NOT_FOUND` to `WSANO_DATA`.
    const WINDOWS_CODES: std::ops::RangeInclusive<i32> = 11001..=11004;
    match error.raw_os_error() {
        Some(code) => cfg!(windows) && WINDOWS_CODES.contains(&code),
        None => error.to_string().starts_with("failed to lookup address information"),
    }
}

fn decode(reply: Result<Response<Body>, ureq::Error>) -> Result<Reply, Fail> {
    let mut response = reply.map_err(|e| Fail::no_answer("could not reach ArtCraft", may_have_arrived(&e)))?;
    let header = |name: &str| Some(response.headers().get(name)?.to_str().ok()?.to_owned());
    let status = response.status();
    if !status.is_success() {
        let retry_after = header("retry-after").and_then(|s| s.parse().ok());
        let ours = status.as_u16() == 401 && read(&mut response).is_ok_and(|body| succeeded(&body) == Some(false));
        return Err(Fail::refused(status.as_u16(), ours, retry_after));
    }
    let date = header("date");
    let body = read(&mut response)?;
    if succeeded(&body) != Some(true) {
        return Err(Fail::unexpected());
    }
    Ok(Reply { body, date })
}

/// Every answer of the service, an error included, has this field.
fn succeeded(body: &Value) -> Option<bool> {
    body.get("success")?.as_bool()
}

fn read(response: &mut Response<Body>) -> Result<Value, Fail> {
    let mut bytes = Vec::new();
    let mut reader = response.body_mut().as_reader().take(MAX_REPLY + 1);
    reader.read_to_end(&mut bytes).map_err(|_| Fail::no_answer("the connection to ArtCraft was interrupted", true))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_REPLY {
        return Err(Fail::unreadable());
    }
    serde_json::from_slice(&bytes).map_err(|_| Fail::unreadable())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_call_that_never_connected_counts_as_not_sent() {
        use std::io::{Error, ErrorKind};
        use std::net::ToSocketAddrs;
        // The system refuses a name this long without asking the network.
        let too_long = "a".repeat(300);
        let not_found = (too_long.as_str(), 443).to_socket_addrs().unwrap_err();
        for error in [not_found, Error::from(ErrorKind::ConnectionRefused)] {
            assert!(!may_have_arrived(&ureq::Error::Io(error)));
        }
        // An open connection can give each of these too.
        for kind in [
            ErrorKind::ConnectionReset,
            ErrorKind::NetworkDown,
            ErrorKind::NetworkUnreachable,
            ErrorKind::HostUnreachable,
            ErrorKind::InvalidData,
            ErrorKind::Other,
        ] {
            assert!(may_have_arrived(&ureq::Error::Io(Error::from(kind))), "{kind:?}");
        }
        assert!(may_have_arrived(&ureq::Error::Timeout(Timeout::Global)));
        assert!(!may_have_arrived(&ureq::Error::Timeout(Timeout::Connect)));
    }
}
