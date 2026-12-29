//! Calls to the account service and the picture host. No cookies, no redirects, and no server text
//! or picture address in an error.
#[cfg(feature = "generate")]
use crate::last_look::LastLook;
use crate::{
    clock::CancelToken,
    config::AccountConfig,
    craft_id::CraftId,
    error::{Error, ErrorKind},
    session::{Kind, Session},
};
use craft_suite_account::Secret;
use jiff::{Timestamp, fmt::rfc2822::DateTimeParser};
use serde_json::Value;
use std::{io::Read, sync::Arc, time::Duration};
#[cfg(feature = "generate")]
use ureq::unversioned::{
    resolver::DefaultResolver,
    transport::{Connector, DefaultConnector},
};
use ureq::{
    Agent, Body, Proxy, Timeout,
    config::Config,
    http::Response,
    tls::{RootCerts, TlsConfig},
};

/// More than any account answer needs.
const MAX_REPLY: u64 = 64 * 1024;
/// More than a page of pictures or of folders needs.
const MAX_LIST: u64 = 4 * 1024 * 1024;
/// How much of a picture is read between two looks at the cancel token.
const PIECE: u64 = 64 * 1024;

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

    /// This crate did not send it, or the answer is final.
    pub fn refused_here(error: Error) -> Self {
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

/// The time a `Date` header gives.
pub(crate) fn server_time(date: Option<&str>) -> Option<Timestamp> {
    DateTimeParser::new().parse_timestamp(date?).ok()
}

/// An answer of the Craft ID service, which has no field that says whether it succeeded.
pub(crate) struct CraftIdReply {
    pub status: u16,
    /// The answer to a revocation is empty, so this can be an error there.
    pub body: Result<Value, Fail>,
    pub date: Option<String>,
}

pub(crate) struct Http {
    base: String,
    craft_id: Option<CraftId>,
    settings: Config,
    download_timeout: Duration,
    #[cfg(feature = "generate")]
    made_picture_timeout: Duration,
    #[cfg(feature = "generate")]
    generate_timeout: Duration,
}

/// How long the download of a picture may take.
#[derive(Clone, Copy)]
pub(crate) enum Wait {
    /// As long as an ordinary request.
    Request,
    Picture,
    #[cfg(feature = "generate")]
    MadePicture,
}

/// What is known about a request that is sent only once.
#[cfg(feature = "generate")]
pub(crate) enum Once {
    Yes(Reply),
    /// Refused by ArtCraft itself with 400, 401 or 402.
    Refused {
        status: u16,
        message: String,
    },
    /// No connection was opened.
    NotSent(Error),
    /// ArtCraft may have acted on it.
    Unsure,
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
        Self {
            base: config.base.clone(),
            craft_id: config.craft_id.clone().map(|client| CraftId::new(client, Arc::clone(&config.clock))),
            settings,
            download_timeout: config.download_timeout,
            #[cfg(feature = "generate")]
            made_picture_timeout: config.made_picture_timeout,
            #[cfg(feature = "generate")]
            generate_timeout: config.generate_timeout,
        }
    }

    /// A new agent for every call. The server also sends the session as a cookie, and an agent
    /// would send it again when another crate turns on the client's cookie feature.
    fn agent(&self) -> Agent {
        Agent::new_with_config(self.settings.clone())
    }

    /// Craft ID, when the app is registered there.
    pub fn craft_id(&self) -> Result<&CraftId, Fail> {
        let message = "this app is not set up for a sign-in with Craft ID";
        self.craft_id.as_ref().ok_or_else(|| Fail::refused_here(Error::new(ErrorKind::Internal, message)))
    }

    /// The header that shows the session to ArtCraft. Renews the access token of a Craft ID session
    /// that is about to end.
    fn signed_by(&self, session: &Session) -> Result<(&'static str, Secret), Fail> {
        match session.kind() {
            Kind::Website(session) => Ok(("session", session.clone())),
            Kind::CraftId(grant) => {
                let access = self.craft_id()?.access(self, grant)?;
                Ok(("authorization", Secret::new(format!("Bearer {}", access.expose()))))
            }
        }
    }

    /// Asks the Craft ID service, with `form` as a POST. An answer that says to try later is an error.
    pub fn craft_id_request(&self, address: &str, form: Option<&str>) -> Result<CraftIdReply, Fail> {
        log_is_safe()?;
        let reply = match form {
            Some(form) => self.agent().post(address).content_type("application/x-www-form-urlencoded").send(form.as_bytes()),
            None => self.agent().get(address).call(),
        };
        let mut response = reply.map_err(|e| Fail::no_answer("could not reach Craft ID", may_have_arrived(&e)))?;
        let status = response.status().as_u16();
        let header = |name: &str| Some(response.headers().get(name)?.to_str().ok()?.to_owned());
        if matches!(status, 408 | 429 | 500..=599) {
            return Err(Fail::refused(status, false, header("retry-after").and_then(|s| s.parse().ok())));
        }
        let date = header("date");
        Ok(CraftIdReply { status, body: read(&mut response, MAX_REPLY), date })
    }

    pub fn get(&self, path: &str, session: &Session) -> Result<Reply, Fail> {
        self.get_up_to(MAX_REPLY, path, session)
    }

    /// Like [`Self::get`], for an answer with many entries.
    pub fn get_list(&self, path: &str, session: &Session) -> Result<Reply, Fail> {
        self.get_up_to(MAX_LIST, path, session)
    }

    fn get_up_to(&self, limit: u64, path: &str, session: &Session) -> Result<Reply, Fail> {
        log_is_safe()?;
        let (name, value) = self.signed_by(session)?;
        decode(self.agent().get(format!("{}{path}", self.base)).header(name, value.expose()).call(), limit)
    }

    /// Downloads a picture of up to `limit` bytes. The picture host gets no session.
    ///
    /// The caller has checked that `address` is on the picture host.
    pub fn picture(&self, address: &str, limit: u64, wait: Wait, cancel: &CancelToken) -> Result<Vec<u8>, Error> {
        picture_log_is_safe()?;
        let longest = match wait {
            Wait::Request => None,
            Wait::Picture => Some(self.download_timeout),
            #[cfg(feature = "generate")]
            Wait::MadePicture => Some(self.made_picture_timeout),
        };
        let mut request = self.agent().get(address);
        if longest.is_some() {
            request = request.config().timeout_global(longest).build();
        }
        let response = request.call().map_err(|_| Error::new(ErrorKind::Network, "could not reach ArtCraft's pictures"))?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            let retry_after = response.headers().get("retry-after").and_then(|s| s.to_str().ok()?.parse().ok());
            return Err(no_picture(status, retry_after));
        }
        let body = response.into_body();
        if body.content_length().is_some_and(|length| length > limit) {
            return Err(too_large());
        }
        read_picture(body.into_reader(), limit, cancel)
    }

    pub fn post(&self, path: &str, body: &Value, session: Option<&Session>) -> Result<Reply, Fail> {
        log_is_safe()?;
        let mut request = self.agent().post(format!("{}{path}", self.base)).content_type("application/json");
        if let Some(session) = session {
            let (name, value) = self.signed_by(session)?;
            request = request.header(name, value.expose());
        }
        decode(request.send(body.to_string().as_bytes()), MAX_REPLY)
    }

    /// Sends a request that can cost credits. The caller must not send it again after
    /// [`Once::Unsure`].
    ///
    /// `last_look` is asked when the connection is there, right before the request is written. When it
    /// refuses, the request is not sent and its reason is the error. Through a proxy it is asked twice,
    /// as [`LastLook`] says.
    #[cfg(feature = "generate")]
    pub fn post_once<E: std::error::Error + Send + Sync + 'static>(
        &self,
        path: &str,
        body: &Value,
        session: &Session,
        last_look: impl Fn() -> Result<(), E> + Send + Sync + 'static,
    ) -> Result<Once, E> {
        if let Err(error) = picture_log_is_safe() {
            return Ok(Once::NotSent(error));
        }
        let (name, value) = match self.signed_by(session) {
            Ok(header) => header,
            Err(fail) => return Ok(Once::NotSent(fail.error)),
        };
        // An agent of its own, as in `agent`.
        let connector = DefaultConnector::new().chain(LastLook(last_look));
        let agent = Agent::with_parts(self.settings.clone(), connector, DefaultResolver::default());
        let request = agent.post(format!("{}{path}", self.base)).content_type("application/json").header(name, value.expose());
        let request = request.config().timeout_global(Some(self.generate_timeout)).build();
        let mut response = match request.send(body.to_string().as_bytes()) {
            Ok(response) => response,
            Err(ureq::Error::Other(error)) => return error.downcast::<E>().map_or(Ok(Once::Unsure), |refused| Err(*refused)),
            Err(error) if may_have_arrived(&error) => return Ok(Once::Unsure),
            Err(_) => return Ok(Once::NotSent(Error::new(ErrorKind::Network, "could not reach ArtCraft"))),
        };
        let status = response.status().as_u16();
        let date = response.headers().get("date").and_then(|date| Some(date.to_str().ok()?.to_owned()));
        Ok(match (status, read(&mut response, MAX_REPLY)) {
            (200, Ok(body)) if succeeded(&body) == Some(true) => Once::Yes(Reply { body, date }),
            (400..=402, Ok(body)) if succeeded(&body) == Some(false) => {
                let message = body.get("message").and_then(Value::as_str).unwrap_or_default().to_owned();
                Once::Refused { status, message }
            }
            _ => Once::Unsure,
        })
    }
}

/// What a status other than success says about a picture.
fn no_picture(status: u16, retry_after: Option<u64>) -> Error {
    match status {
        300..=399 => Error::new(ErrorKind::UnknownAddress, "ArtCraft sent this picture's request to another address, which was not opened"),
        404 | 410 => Error::new(ErrorKind::Gone, "this picture is no longer available"),
        _ => Fail::refused(status, false, retry_after).error,
    }
}

pub(crate) fn too_large() -> Error {
    Error::new(ErrorKind::TooLarge, "this picture is too large")
}

/// Reads up to `limit` bytes and stops at the first one past it, without waiting for the rest of a
/// piece.
fn read_picture(mut from: impl Read, limit: u64, cancel: &CancelToken) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    let mut left = limit;
    loop {
        cancel.check()?;
        let read = from.by_ref().take(PIECE.min(left.saturating_add(1))).read_to_end(&mut bytes);
        let read = read.map_err(|_| Error::new(ErrorKind::Network, "the download of the picture was interrupted"))?;
        left = u64::try_from(read).ok().and_then(|read| left.checked_sub(read)).ok_or_else(too_large)?;
        if read == 0 {
            return Ok(bytes);
        }
    }
}

/// Refuses to send while the program's log would record a whole address.
pub(crate) fn picture_log_is_safe() -> Result<(), Error> {
    log_is_safe().map_err(|fail| fail.error)?;
    if craft_http_log::records_addresses() {
        let message = "ArtCraft pictures are off while the log records web addresses; turn off trace logging";
        return Err(Error::new(ErrorKind::Internal, message));
    }
    Ok(())
}

/// Refuses to send while the program's log would record the raw bytes of a request.
fn log_is_safe() -> Result<(), Fail> {
    if craft_http_log::records_bytes() {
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

fn decode(reply: Result<Response<Body>, ureq::Error>, limit: u64) -> Result<Reply, Fail> {
    let mut response = reply.map_err(|e| Fail::no_answer("could not reach ArtCraft", may_have_arrived(&e)))?;
    let header = |name: &str| Some(response.headers().get(name)?.to_str().ok()?.to_owned());
    let status = response.status();
    if !status.is_success() {
        let retry_after = header("retry-after").and_then(|s| s.parse().ok());
        let ours = status.as_u16() == 401 && read(&mut response, MAX_REPLY).is_ok_and(|body| succeeded(&body) == Some(false));
        return Err(Fail::refused(status.as_u16(), ours, retry_after));
    }
    let date = header("date");
    let body = read(&mut response, limit)?;
    if succeeded(&body) != Some(true) {
        return Err(Fail::unexpected());
    }
    Ok(Reply { body, date })
}

/// Every answer of the service, an error included, has this field.
fn succeeded(body: &Value) -> Option<bool> {
    body.get("success")?.as_bool()
}

fn read(response: &mut Response<Body>, limit: u64) -> Result<Value, Fail> {
    let mut bytes = Vec::new();
    let mut reader = response.body_mut().as_reader().take(limit + 1);
    reader.read_to_end(&mut bytes).map_err(|_| Fail::no_answer("the connection to ArtCraft was interrupted", true))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(Fail::unreadable());
    }
    serde_json::from_slice(&bytes).map_err(|_| Fail::unreadable())
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::{LevelFilter, Log, Metadata, Record};
    use std::cell::Cell;

    thread_local! {
        /// The one target the log records at trace level for the test on this thread.
        static TRACED: Cell<Option<&'static str>> = const { Cell::new(None) };
    }

    struct OneTarget;

    impl Log for OneTarget {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            TRACED.get() == Some(metadata.target())
        }

        fn log(&self, _: &Record<'_>) {}

        fn flush(&self) {}
    }

    #[test]
    fn no_picture_is_asked_for_while_the_log_records_its_address() {
        log::set_logger(&OneTarget).unwrap();
        log::set_max_level(LevelFilter::Trace);
        for target in [craft_http_log::RAW_TARGET, craft_http_log::ADDRESS_TARGET] {
            TRACED.set(Some(target));
            assert_eq!(picture_log_is_safe().unwrap_err().kind, ErrorKind::Internal, "{target}");
        }
        TRACED.set(None);
        picture_log_is_safe().unwrap();
    }

    /// Gives bytes without end and cancels at the first read.
    struct Endless<'a>(&'a CancelToken, usize);

    impl Read for Endless<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.0.cancel();
            self.1 += buffer.len();
            Ok(buffer.len())
        }
    }

    #[test]
    fn a_cancel_stops_a_download_between_two_pieces() {
        let cancel = CancelToken::new();
        let mut endless = Endless(&cancel, 0);
        let stopped = read_picture(&mut endless, 100 * PIECE, &cancel).unwrap_err();
        assert_eq!(stopped.kind, ErrorKind::Cancelled);
        assert!((endless.1 as u64) < 100 * PIECE);
    }

    #[test]
    fn a_download_may_be_as_long_as_the_limit_and_no_longer() {
        let limit = PIECE + 10;
        let read = |length| read_picture(std::io::repeat(7).take(length), limit, &CancelToken::new());
        assert_eq!(read(limit).unwrap().len() as u64, limit);
        assert_eq!(read(limit + 1).unwrap_err().kind, ErrorKind::TooLarge);
    }

    /// Fails every read, as a connection does that brings nothing more until the time is up.
    struct Stalled;

    impl Read for Stalled {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::TimedOut.into())
        }
    }

    #[test]
    fn a_download_past_the_limit_is_too_large_also_when_it_stalls_there() {
        let limit = PIECE + 10;
        let read = |length| read_picture(std::io::repeat(7).take(length).chain(Stalled), limit, &CancelToken::new());
        assert_eq!(read(limit + 1).unwrap_err().kind, ErrorKind::TooLarge);
        assert_eq!(read(limit).unwrap_err().kind, ErrorKind::Network);
    }

    /// A refusal of the last look stands for a cancel that came while the connection was opened.
    #[cfg(feature = "generate")]
    #[test]
    fn a_refusal_after_the_connection_is_opened_sends_nothing() {
        use std::{
            net::TcpListener,
            sync::{Arc, Mutex},
        };
        let service = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let config = AccountConfig::new(format!("http://{}", service.local_addr().unwrap()));
        let opened = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&opened);
        let refuse = move || {
            // This line waits for the client's connection. A build that asks before it connects never gets past this line.
            *seen.lock().unwrap() = service.accept().ok().map(|(connection, _)| connection);
            Err(Error::new(ErrorKind::Cancelled, "not any more"))
        };
        let session = Session::read("session").unwrap();
        let answer = Http::new(&config, true).post_once("/paid", &Value::Null, &session, refuse);
        assert_eq!(answer.err().map(|refused| refused.kind), Some(ErrorKind::Cancelled));
        let mut connection = opened.lock().unwrap().take().expect("the connection was open when it was asked");
        let mut sent = Vec::new();
        connection.read_to_end(&mut sent).unwrap();
        assert!(sent.is_empty(), "{sent:?}");
    }

    #[cfg(feature = "generate")]
    #[test]
    fn the_last_look_is_not_asked_when_the_tls_handshake_fails() {
        use std::{
            net::{TcpListener, TcpStream},
            sync::{
                Arc,
                atomic::{AtomicBool, Ordering},
            },
        };
        let service = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = service.local_addr().unwrap();
        let config = AccountConfig::new(format!("https://{address}"));
        let first_byte = std::thread::spawn(move || {
            let (mut connection, _) = service.accept().unwrap();
            let mut byte = [0];
            connection.read_exact(&mut byte).ok().map(|()| byte[0])
        });
        let asked = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&asked);
        let look = move || {
            seen.store(true, Ordering::Relaxed);
            Err(Error::new(ErrorKind::Cancelled, "not any more"))
        };
        let session = Session::read("session").unwrap();
        let _ = Http::new(&config, true).post_once("/paid", &Value::Null, &session, look);
        drop(TcpStream::connect(address));
        assert_eq!(first_byte.join().unwrap(), Some(22), "the client began a TLS handshake");
        assert!(!asked.load(Ordering::Relaxed));
    }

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
