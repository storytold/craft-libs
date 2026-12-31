#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
mod bound;
mod clock;

use std::io::Read;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport};
use ureq::{Agent, config::Config, http::Uri};
use url::Url;

use crate::{Capabilities, Deskew, DeviceCheck, ErrorKind, ScanError, Settings, Source, guard};
use clock::Clock;
#[cfg(test)]
pub(crate) use clock::{ManualClock, Wait};

pub(crate) const XML_LIMIT: u64 = 2 * 1024 * 1024;
const PDF_LIMIT: u64 = 128 * 1024 * 1024;
const JOB_LIMIT: u64 = 512 * 1024 * 1024;
const MAX_DOCUMENTS: usize = 512;
/// The longest one status read may take.
const STATUS_READ: Duration = Duration::from_secs(2);

/// The threads a scan starts beside its requests, each named for what it watches.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Worker {
    CreateWatchdog,
    Monitor,
    Status,
    HeaderWatchdog,
}

impl Worker {
    fn thread_name(self) -> &'static str {
        match self {
            Self::CreateWatchdog => "scanner-create-watchdog",
            Self::Monitor => "scanner-cancel-monitor",
            Self::Status => "scanner-status",
            Self::HeaderWatchdog => "scanner-edge-watchdog",
        }
    }
}

#[cfg(test)]
thread_local! {
    // Every spawn of a scan happens on the calling thread, so a test's injected failure stays on that test's thread.
    static FAIL_WORKER_START: std::cell::Cell<Option<Worker>> = const { std::cell::Cell::new(None) };
}

/// Makes the next scan on this thread fail to start `worker`, or, with `None`, stops that.
#[cfg(test)]
pub(crate) fn fail_worker_start(worker: Option<Worker>) {
    FAIL_WORKER_START.with(|fail| fail.set(worker));
}

/// Start a scoped thread for `worker`, or say why it could not start. Nothing runs on a thread that did not start.
fn start_worker<'scope, 'env, T>(
    scope: &'scope std::thread::Scope<'scope, 'env>,
    worker: Worker,
    work: impl FnOnce() -> T + Send + 'scope,
) -> std::io::Result<std::thread::ScopedJoinHandle<'scope, T>>
where
    T: Send + 'scope,
{
    #[cfg(test)]
    {
        if FAIL_WORKER_START.with(|fail| fail.get()) == Some(worker) {
            return Err(std::io::Error::other("injected worker start failure"));
        }
    }
    std::thread::Builder::new().name(worker.thread_name().into()).spawn_scoped(scope, work)
}

/// The retry window's edge while a document request in it runs. ureq gives the name lookup and the connection each
/// their own budget, counted from the end of the phase before, and the edge watchdog cannot interrupt a connect in
/// progress. So the transfer agent's resolver and connector share this one deadline: together they never run past it,
/// and the final status read keeps its reserved time.
#[derive(Clone, Debug, Default)]
struct Edge {
    deadline: std::sync::Arc<std::sync::Mutex<Option<Instant>>>,
    destination: Option<crate::discovery::Destination>,
    // A new job uses a fresh agent. Without an opened connection its POST could not be sent.
    opened: std::sync::Arc<std::sync::atomic::AtomicBool>,
    // Capability reads also pin explicit addresses so the confirmed scanner receives the job.
    peer: std::sync::Arc<std::sync::OnceLock<std::net::SocketAddr>>,
    /// The clock the deadline is an instant of.
    clock: Clock,
}

impl Edge {
    fn independent_deadline(&self) -> Self {
        Self { peer: self.peer.clone(), destination: self.destination, clock: self.clock.clone(), ..Self::default() }
    }

    fn set(&self, edge: Option<Instant>) {
        *self.deadline.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = edge;
    }

    /// `timeout`, cut to what is left before the edge; an error once the edge has passed.
    fn cap(&self, timeout: NextTimeout) -> Result<NextTimeout, ureq::Error> {
        let edge = *self.deadline.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cap_at(timeout, edge, self.clock.now())
    }
}

/// The kind of a request that got no reply: a scanner that cannot be found, or that refuses, drops or never answers the
/// connection, is offline. Any other failure keeps the generic kind; the message keeps the transport's detail.
fn reach_kind(error: &ureq::Error) -> ErrorKind {
    use std::io::ErrorKind as Io;
    match error {
        ureq::Error::ConnectionFailed | ureq::Error::HostNotFound | ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve) => {
            ErrorKind::Offline
        }
        ureq::Error::Io(e)
            if matches!(
                e.kind(),
                Io::ConnectionRefused | Io::ConnectionReset | Io::ConnectionAborted | Io::NotConnected | Io::HostUnreachable | Io::NetworkUnreachable
            ) =>
        {
            ErrorKind::Offline
        }
        _ => ErrorKind::Other,
    }
}

/// The least time ureq's TCP connector waits for a connection, whatever budget it is given.
const LEAST_CONNECT: Duration = Duration::from_millis(10);

/// A connection's budget, cut to what is left before the edge. With less than [`LEAST_CONNECT`] left none is started,
/// as ureq would wait that long anyway and eat into the time kept for the window's final status read.
fn cap_connect_at(timeout: NextTimeout, edge: Option<Instant>, now: Instant) -> Result<NextTimeout, ureq::Error> {
    if edge.is_some_and(|edge| edge.saturating_duration_since(now) < LEAST_CONNECT) {
        return Err(ureq::Error::Timeout(timeout.reason));
    }
    cap_at(timeout, edge, now)
}

fn cap_at(mut timeout: NextTimeout, edge: Option<Instant>, now: Instant) -> Result<NextTimeout, ureq::Error> {
    let Some(edge) = edge else { return Ok(timeout) };
    let left = edge.saturating_duration_since(now);
    if left.is_zero() {
        // ureq would give a zero budget a whole second.
        return Err(ureq::Error::Timeout(timeout.reason));
    }
    if timeout.after.is_not_happening() || left < *timeout.after {
        timeout.after = ureq::unversioned::transport::time::Duration::Exact(left);
    }
    Ok(timeout)
}

/// Whether a discovered connection could be held to the interface `link`: this system must let a socket be bound to
/// it. Where discovered connections are not supported at all, never.
pub(crate) fn holds_link(link: u32) -> bool {
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    {
        bound::holds_link(link)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        let _ = link;
        false
    }
}

/// ureq's own connector, with its connect budget cut to the open [`Edge`].
#[derive(Debug)]
struct EdgeConnector {
    inner: DefaultConnector,
    edge: Edge,
}

impl EdgeConnector {
    fn bound(
        details: &ConnectionDetails,
        destination: crate::discovery::Destination,
        addr: std::net::SocketAddr,
    ) -> Result<Option<Box<dyn Transport>>, ureq::Error> {
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
        {
            let (crate::discovery::Destination::Address(link, _) | crate::discovery::Destination::Link(link)) = destination;
            bound::connect(details, addr, link)
        }
        #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
        {
            let _ = (details, destination, addr);
            Err(ureq::Error::ConnectionFailed)
        }
    }
}

impl Connector<()> for EdgeConnector {
    type Out = Box<dyn Transport>;

    fn connect(&self, details: &ConnectionDetails, chained: Option<()>) -> Result<Option<Self::Out>, ureq::Error> {
        let edge = *self.edge.deadline.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // Try addresses individually even on the initial POST so we know which peer accepted it.
        let edge = edge.map_or_else(|| Instant::now() + Duration::from_secs(5), |edge| self.edge.clock.on_system(edge));
        connect_before(
            &details.addrs,
            details.timeout,
            edge,
            Instant::now,
            |addr, deadline| {
                self.edge.peer.get().is_none_or(|peer| *peer == addr)
                    && self.edge.destination.is_none_or(|destination| destination.verified(addr, deadline))
            },
            |addr, start, timeout| {
                let mut addrs = details.resolver.empty();
                addrs.push(addr);
                let details = ConnectionDetails {
                    uri: details.uri,
                    addrs,
                    config: details.config,
                    request_level: details.request_level,
                    resolver: details.resolver,
                    now: ureq::unversioned::transport::time::Instant::Exact(start),
                    timeout,
                    current_time: details.current_time.clone(),
                    run_connector: details.run_connector.clone(),
                    register_shutdown: details.register_shutdown.clone(),
                };
                let stream = if let Some(destination) = self.edge.destination {
                    Self::bound(&details, destination, addr)?
                } else {
                    self.inner.connect(&details, chained)?
                };
                if stream.is_some() {
                    if *self.edge.peer.get_or_init(|| addr) != addr {
                        return Err(ureq::Error::ConnectionFailed);
                    }
                    self.edge.opened.store(true, Ordering::Release);
                }
                #[cfg(test)]
                let stream = stream.map(|stream| self.edge.clock.timed(stream, details.config));
                Ok(stream)
            },
        )
    }
}

/// The default connector can enforce a minimum wait on each address. Submit
/// one address at a time within the shared connect and retry deadlines.
fn connect_before<T>(
    addresses: &[std::net::SocketAddr],
    timeout: NextTimeout,
    edge: Instant,
    now: impl Fn() -> Instant,
    mut eligible: impl FnMut(std::net::SocketAddr, Instant) -> bool,
    mut connect: impl FnMut(std::net::SocketAddr, Instant, NextTimeout) -> Result<T, ureq::Error>,
) -> Result<T, ureq::Error> {
    use std::io::ErrorKind as Io;
    let end = if timeout.after.is_not_happening() { edge } else { now().checked_add(*timeout.after).unwrap_or(edge).min(edge) };
    // Leave the shortest usable TCP attempt inside the same deadline.
    let verify_by = end.checked_sub(LEAST_CONNECT).unwrap_or(end);
    // The next address that qualifies by `by`, from `next` on. A rejected one is passed over; one still unsettled at
    // `by` is left where it is, for a later check with more time.
    let mut screen = |next: &mut usize, by: Instant| -> Result<Option<std::net::SocketAddr>, ureq::Error> {
        while let Some(&address) = addresses.get(*next) {
            cap_connect_at(timeout, Some(end), now())?;
            if eligible(address, by) {
                *next += 1;
                return Ok(Some(address));
            }
            if now() >= by {
                return Ok(None);
            }
            *next += 1;
        }
        Ok(None)
    };
    let mut next = 0;
    let Some(mut current) = screen(&mut next, verify_by)? else {
        // Expiring the verification window with no address screened reports a timeout, even after the last one.
        return Err(if now() >= verify_by { ureq::Error::Timeout(timeout.reason) } else { ureq::Error::ConnectionFailed });
    };
    let mut last: ureq::Error;
    loop {
        // Before this address connects, the next one is screened within half the time left, so only an alternative
        // that qualifies shares the connection time, and checking it never takes the half this address keeps.
        let checked = now();
        let share = end.saturating_duration_since(checked) / 2;
        let half = checked.checked_add(share).unwrap_or(end).min(verify_by);
        let alternative = screen(&mut next, half)?;
        // Verification consumes the original deadline. TCP and TLS start their
        // remaining budget at the same instant after that check.
        let start = now();
        let mut budget = cap_connect_at(timeout, Some(end), start)?;
        if alternative.is_some() {
            // The share was set before the alternative's check, so the time that check took is not taken from it.
            budget.after = ureq::unversioned::transport::time::Duration::Exact((*budget.after).min(share).max(LEAST_CONNECT));
        }
        match connect(current, start, budget) {
            Err(e @ ureq::Error::Timeout(_)) => last = e,
            Err(ureq::Error::Io(e))
                if matches!(e.kind(), Io::ConnectionRefused | Io::HostUnreachable | Io::NetworkUnreachable | Io::AddrNotAvailable)
                    || (cfg!(windows) && e.raw_os_error() == Some(10013)) =>
            {
                last = ureq::Error::Io(e)
            }
            result => return result,
        }
        current = match alternative {
            Some(address) => address,
            None => match screen(&mut next, verify_by)? {
                Some(address) => address,
                None => return Err(last),
            },
        };
    }
}

/// Closes the [`Edge`] when the request it was opened for returns.
struct EdgeOpen<'a>(&'a Edge);

impl Drop for EdgeOpen<'_> {
    fn drop(&mut self) {
        self.0.set(None);
    }
}

#[cfg(test)]
thread_local! {
    static LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Debug, Default)]
struct LanResolver {
    edge: Edge,
}

impl Resolver for LanResolver {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let timeout = self.edge.cap(timeout)?;
        if let Some(peer) = self.edge.peer.get() {
            let mut addresses = self.empty();
            addresses.push(*peer);
            return Ok(addresses);
        }
        // A route pinned to one advertised address connects to that address: the system's lookup may return only
        // another of the host's addresses, which `select` refuses, and the route would have none. The name still
        // goes to TLS, and the route check and the interface binding still apply to the address.
        if let Some(crate::discovery::Destination::Address(_, ip)) = self.edge.destination {
            let port = port(uri).ok_or(ureq::Error::HostNotFound)?;
            return self.select(&[std::net::SocketAddr::new(ip, port)]);
        }
        #[cfg(test)]
        LOOKUPS.set(LOOKUPS.get() + 1);
        self.select(&DefaultResolver::default().resolve(uri, config, timeout)?)
    }
}

/// The port a connection to `uri` uses: its own, or its scheme's, as ureq's resolver has it.
fn port(uri: &Uri) -> Option<u16> {
    DefaultResolver::host_and_port(uri.scheme()?, uri.authority()?)?.rsplit_once(':')?.1.parse().ok()
}

impl LanResolver {
    fn select(&self, candidates: &[std::net::SocketAddr]) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut addresses = self.empty();
        let permits = self.edge.destination.map(crate::discovery::Destination::filter);
        for addr in candidates {
            let local = match addr.ip().to_canonical() {
                IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
                IpAddr::V6(ip) => ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_loopback(),
            };
            if local && permits.as_ref().is_none_or(|accept| accept(addr.ip())) {
                addresses.push(*addr);
            }
        }
        if addresses.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(addresses) }
    }
}

pub type InspectPdf = fn(Vec<u8>) -> Result<(Vec<u8>, usize), ScanError>;

/// Connection options for [`Scanner::with_options`]; [`Scanner::new`] uses the defaults.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct ScannerOptions {
    /// A PEM certificate that replaces the public trust roots for an `https` scanner address, for a scanner
    /// whose certificate a private CA issued. Ignored for `http` addresses.
    pub ca_certificate_pem: Option<Vec<u8>>,
    /// What the scanner's finished-job image count counts, when the app knows it for this model.
    pub image_count: ImageCount,
}

/// What a scanner's finished-job image count counts. Scanners differ: some count pages, some the PDF documents they
/// delivered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageCount {
    /// Not known: a count confirms a job only when no reading of it leaves a document or page missing.
    #[default]
    Unknown,
    /// Scanned pages.
    Pages,
    /// Delivered documents, checked against the documents received with or without a PDF inspector.
    Documents,
}

#[derive(Clone, Debug)]
pub struct Scanner {
    base: Url,
    agent: Agent,
    inspect_pdf: Option<InspectPdf>,
    device: Option<String>,
    image_count: ImageCount,
    /// The retry window's edge, which the transfer agent's name lookup and connection share.
    edge: Edge,
}

struct JobLocation {
    service: Url,
    endpoint: Url,
    reported: Url,
}

// Match the framing chosen by ureq-proto: only the first field is consulted.
fn chunked_encoding(headers: &ureq::http::HeaderMap) -> bool {
    headers
        .get("Transfer-Encoding")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|value| value.split(',').any(|token| token.trim().eq_ignore_ascii_case("chunked")))
}

pub(super) fn read_pdf(
    mut reader: impl Read,
    limit: u64,
    length: Option<u64>,
    close_delimited: bool,
    transfer: usize,
    cancelled: impl Fn() -> bool,
    progress: impl Fn(ScanEvent),
) -> Result<Vec<u8>, ScanError> {
    let mut buffer = [0; 32 * 1024];
    let mut pdf = Vec::new();
    loop {
        // A final byte count proves completion without another read.
        if length == Some(pdf.len() as u64) {
            break;
        }
        if cancelled() && (close_delimited || length.is_some()) {
            return Err(ScanError::cancelled());
        }
        let n = match reader.read(&mut buffer) {
            Ok(n) => n,
            Err(_) if cancelled() => return Err(ScanError::cancelled()),
            Err(e) => return Err(format!("Could not read the scanned PDF: {e}").into()),
        };
        if n == 0 {
            if length.is_some_and(|expected| expected != pdf.len() as u64) {
                return Err(if cancelled() { ScanError::cancelled() } else { "The scanner sent an incomplete PDF.".into() });
            }
            break;
        }
        if pdf.len() as u64 + n as u64 > limit {
            return Err(ScanError::new(ErrorKind::Limit, "The scanned PDF exceeds the transfer size limit."));
        }
        pdf.extend_from_slice(&buffer[..n]);
        progress(ScanEvent::Receiving { transfer, bytes: pdf.len() as u64, length });
    }
    // Cancellation may close an unknown-length response while read() is
    // blocked. That EOF does not confirm the current PDF was complete.
    if close_delimited && cancelled() {
        return Err(ScanError::cancelled());
    }
    if !pdf.starts_with(b"%PDF-") {
        return Err("The scanner returned a document that is not a PDF.".into());
    }
    if close_delimited && !pdf.trim_ascii_end().ends_with(b"%%EOF") {
        return Err("The scanner closed the connection before delivering a complete PDF.".into());
    }
    Ok(pdf)
}

fn resolve_job_uri(service: &Url, uri: &str) -> Result<Url, url::ParseError> {
    if uri.contains(['/', ':']) { service.join(uri) } else { service.join("ScanJobs/")?.join(uri) }
}

/// A feeder can jam after delivering documents. Keep the complete transfers and explain how the job ended.
#[derive(Debug)]
#[non_exhaustive]
pub struct Acquisition {
    pub documents: Vec<Vec<u8>>,
    pub warning: Option<String>,
    /// eSCL's scan request has no deskew setting, so a feeder scan reports [`Deskew::Unavailable`].
    pub deskew: Deskew,
    /// The source the pages came from: for an automatic source, the feeder (one side or both) or the glass it
    /// turned to.
    pub source: Source,
    check: Option<DeviceCheck>,
    /// What the transfer's status reads heard, kept however it ended, for the count check once every read is in.
    heard: Heard,
}

impl Acquisition {
    /// The received documents are usable, but the scanner may still be busy.
    /// Check independently before authorizing a new scan when this returns `Some`.
    pub fn check_before_retry(&self) -> Option<&DeviceCheck> {
        self.check.as_ref().filter(|check| check.required())
    }
}

impl Default for Acquisition {
    /// Nothing scanned yet, from the glass.
    fn default() -> Self {
        Self { documents: Vec::new(), warning: None, deskew: Deskew::default(), source: Source::Glass, check: None, heard: Heard::default() }
    }
}

/// Each measurement names its unit. A network transfer may contain a multi-page PDF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScanEvent {
    Scanning,
    ImagesScanned(u32),
    Receiving {
        transfer: usize,
        bytes: u64,
        length: Option<u64>,
    },
    Received(usize),
    WindowsTransfer {
        files: u32,
        bytes: u64,
    },
    #[cfg(target_os = "linux")]
    SanePage {
        page: usize,
        percent: Option<u8>,
    },
    PreparingPdf,
}

impl Scanner {
    /// Validate and normalize the service address without opening files or contacting the device.
    pub fn parse_address(address: &str) -> Result<Url, ScanError> {
        let input = address.trim();
        if input.is_empty() || input.len() > 512 {
            return Err(ScanError::new(ErrorKind::Address, "Enter the scanner's local network address."));
        }
        let value = if input.parse::<std::net::Ipv6Addr>().is_ok() {
            format!("http://[{input}]")
        } else if input.contains("://") {
            input.to_owned()
        } else {
            format!("http://{input}")
        };
        let mut base = Url::parse(&value).map_err(|_| ScanError::new(ErrorKind::Address, "Invalid scanner address."))?;
        if !matches!(base.scheme(), "http" | "https")
            || base.host().is_none()
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || (base.fragment().is_some() && crate::discovery::Destination::read(&base).is_none())
        {
            return Err(ScanError::new(
                ErrorKind::Address,
                "Use a local HTTP or HTTPS scanner address without credentials, a query or a custom fragment.",
            ));
        }
        let path = base.path().trim_end_matches('/');
        let service = if path.is_empty() { "/eSCL/".into() } else { format!("{path}/") };
        base.set_path(&service);
        Ok(base)
    }

    pub fn new(address: &str) -> Result<Self, ScanError> {
        Self::with_options(address, &ScannerOptions::default())
    }

    pub fn with_options(address: &str, options: &ScannerOptions) -> Result<Self, ScanError> {
        let base = Self::parse_address(address)?;
        let mut config = Agent::config_builder();
        if base.scheme() == "https"
            && let Some(pem) = options.ca_certificate_pem.as_deref()
        {
            let cert = ureq::tls::Certificate::from_pem(pem).map_err(|e| format!("Invalid scanner CA certificate: {e}"))?;
            config = config.tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::Specific(vec![cert].into())).build());
        }
        let config = config
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_resolve(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(60)))
            .build();
        let edge = Edge { destination: crate::discovery::Destination::read(&base), ..Edge::default() };
        let agent =
            Agent::with_parts(config, EdgeConnector { inner: DefaultConnector::default(), edge: edge.clone() }, LanResolver { edge: edge.clone() });
        Ok(Self { base, inspect_pdf: None, device: None, image_count: options.image_count, agent, edge })
    }

    /// Name the physical device this service belongs to, such as a [`crate::discovery::Device`]'s `id`, so that it
    /// shares a lease and cooldown with the device's other routes in this process only. Without it the
    /// service address names the device.
    pub fn with_device_id(mut self, id: &str) -> Self {
        self.device = Some(id.to_owned());
        self
    }

    pub(crate) fn device_key(&self) -> String {
        // Explicit IDs also reserve the physical device across its routes.
        self.device.clone().unwrap_or_else(|| format!("escl:{}", &self.base[..url::Position::AfterPath]))
    }

    pub(crate) fn endpoint_key(&self) -> String {
        use crate::discovery::Destination;
        let mut key = format!("escl:{}", &self.base[..url::Position::AfterPath]);
        match self.edge.destination {
            Some(Destination::Address(link, ip)) => key.push_str(&format!("#mdns-link={link}&mdns-ip={ip}")),
            Some(Destination::Link(link)) => key.push_str(&format!("#mdns-link={link}")),
            None => {}
        }
        key
    }

    fn endpoint(&self, path: &str) -> Result<Url, ScanError> {
        self.base.join(path).map_err(|e| ScanError::from(e.to_string()))
    }

    fn xml(&self, path: &str) -> Result<String, ScanError> {
        self.xml_with_timeout(path, Duration::from_secs(60))
    }

    fn xml_with_timeout(&self, path: &str, timeout: Duration) -> Result<String, ScanError> {
        self.read_xml(path, timeout, &mut false)
    }

    fn read_xml(&self, path: &str, timeout: Duration, timed_out: &mut bool) -> Result<String, ScanError> {
        let mut observe = |error: &ureq::Error| {
            *timed_out = matches!(error, ureq::Error::Timeout(_)) || matches!(error, ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::TimedOut);
        };
        let mut response = self.agent.get(self.endpoint(path)?.as_str()).config().timeout_global(Some(timeout)).build().call().map_err(|e| {
            observe(&e);
            ScanError::new(reach_kind(&e), format!("Cannot reach the scanner: {e}"))
        })?;
        if response.status() != 200 {
            return Err(format!("The scanner returned HTTP {} for {path}.", response.status()).into());
        }
        // ureq refuses a body that reaches its limit, so read one byte past ours and refuse only beyond it.
        let too_large = || ScanError::new(ErrorKind::Limit, format!("The scanner's reply for {path} exceeds {XML_LIMIT} bytes."));
        // ureq's limit counts the bytes received, before any decompression: the decoded reply is capped too.
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut std::io::Read::take(response.body_mut().with_config().limit(XML_LIMIT + 1).reader(), XML_LIMIT + 1),
            &mut bytes,
        )
        .map_err(|e| match ureq::Error::from(e) {
            // ureq's own limit, reached once a reply is one byte longer than ours.
            ureq::Error::BodyExceedsLimit(_) => too_large(),
            e => {
                observe(&e);
                ScanError::from(format!("Could not read the scanner's reply for {path}: {e}"))
            }
        })?;
        if bytes.len() as u64 > XML_LIMIT {
            return Err(too_large());
        }
        String::from_utf8(bytes).map_err(|_| "The scanner returned invalid XML text.".into())
    }

    /// Inspect each delivered document before counting it as complete.
    pub fn with_pdf_inspector(mut self, inspect: InspectPdf) -> Self {
        self.inspect_pdf = Some(inspect);
        self
    }

    pub fn capabilities(&self) -> Result<Capabilities, ScanError> {
        self.capabilities_with_timeout(Duration::from_secs(60))
    }

    pub fn capabilities_with_timeout(&self, timeout: Duration) -> Result<Capabilities, ScanError> {
        // A failed first query has selected nothing. Publish its peer only once the
        // full reply parses, without allowing concurrent queries to replace a selection.
        let query = if self.edge.peer.get().is_some() {
            self.for_job()
        } else {
            self.with_edge(Edge { destination: self.edge.destination, clock: self.edge.clock.clone(), ..Edge::default() })
        };
        let caps = Capabilities::parse(&query.xml_with_timeout("ScannerCapabilities", timeout)?)?;
        let peer = query
            .edge
            .peer
            .get()
            .copied()
            .ok_or_else(|| ScanError::new(ErrorKind::Address, "Could not identify the scanner that supplied these settings."))?;
        if *self.edge.peer.get_or_init(|| peer) != peer {
            return Err(ScanError::new(ErrorKind::Address, "The scanner changed during the capability query. Refresh the settings."));
        }
        Ok(caps.served_by_peer(self.base.as_str(), Some(peer)))
    }

    fn job_location(&self, location: &str) -> Result<JobLocation, ScanError> {
        let mut jobs = self.endpoint("ScanJobs/")?;
        if location.trim().is_empty() {
            return Err("The scanner returned an empty job location.".into());
        }
        let url = resolve_job_uri(&self.base, location).map_err(|e| e.to_string())?;
        let suffix = url.path().strip_prefix(jobs.path()).unwrap_or_default();
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.query().is_some()
            || suffix.is_empty()
            || !suffix.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b':'))
        {
            return Err("The scanner returned a job location outside its scan service.".into());
        }
        // Only the validated identifier is used, even if the device reported a different hostname.
        jobs.path_segments_mut().map_err(|_| "Invalid scan service.")?.pop_if_empty().push(suffix);
        Ok(JobLocation { service: self.base.clone(), endpoint: jobs, reported: url })
    }

    /// Never retry creation: a timed out POST might already be feeding the first sheet.
    pub fn acquire(
        &self,
        caps: &Capabilities,
        settings: Settings,
        cancelled: impl Fn() -> bool + Sync,
        progress: impl Fn(usize),
    ) -> Result<Acquisition, ScanError> {
        self.acquire_inner(
            caps,
            settings,
            &cancelled,
            &|event| {
                if let ScanEvent::Received(count) = event {
                    progress(count);
                }
            },
            None,
            TransferLimits::default(),
        )
    }

    pub fn acquire_with_progress(
        &self,
        caps: &Capabilities,
        settings: Settings,
        cancelled: impl Fn() -> bool + Sync,
        progress: impl Fn(ScanEvent) + Sync,
    ) -> Result<Acquisition, ScanError> {
        self.acquire_inner(caps, settings, &cancelled, &progress, Some(&|n| progress(ScanEvent::ImagesScanned(n))), TransferLimits::default())
    }

    // An app can reconstruct the client after confirmation. Keep the capability peer
    // in that case too, and refuse conflicting selections before reading status or submitting.
    fn for_acquisition(&self, caps: &Capabilities) -> Result<Self, ScanError> {
        if let Some(peer) = caps.peer_for(self.base.as_str())?
            && *self.edge.peer.get_or_init(|| peer) != peer
        {
            return Err(ScanError::new(ErrorKind::Address, "The scanner changed. Refresh its capabilities and confirm the settings again."));
        }
        Ok(self.for_job())
    }

    // Status, feeder, glass and cleanup share the selected peer but have independent
    // connections and deadlines. Stopping one agent cannot shut down the next.
    fn for_job(&self) -> Self {
        self.with_edge(self.edge.independent_deadline())
    }

    /// This scanner with its retry window and its waits for replies on `clock`, which a test moves.
    #[cfg(test)]
    pub(crate) fn with_clock(self, clock: &std::sync::Arc<ManualClock>) -> Self {
        let timed = self.with_edge(Edge { clock: Clock::manual(clock), ..self.edge.clone() });
        Self { device: self.device, ..timed }
    }

    fn with_edge(&self, edge: Edge) -> Self {
        Self {
            base: self.base.clone(),
            inspect_pdf: self.inspect_pdf,
            device: None,
            image_count: self.image_count,
            agent: Agent::with_parts(
                self.agent.config().clone(),
                EdgeConnector { inner: DefaultConnector::default(), edge: edge.clone() },
                LanResolver { edge: edge.clone() },
            ),
            edge,
        }
    }

    fn acquire_inner(
        &self,
        caps: &Capabilities,
        settings: Settings,
        cancelled: &(impl Fn() -> bool + Sync),
        progress: &impl Fn(ScanEvent),
        image_count: Option<&(dyn Fn(u32) + Sync)>,
        limits: TransferLimits,
    ) -> Result<Acquisition, ScanError> {
        // A cancel heard once counts for the rest of the scan, whichever check heard it, the release monitor's and the
        // status reads' included: a check that answers yes only once can neither go unsaid nor let another job start.
        let heard = std::sync::atomic::AtomicBool::new(false);
        let cancelled = &|| {
            heard.load(std::sync::atomic::Ordering::Acquire) || {
                let now = cancelled();
                if now {
                    heard.store(true, std::sync::atomic::Ordering::Release);
                }
                now
            }
        };
        // An automatic scan takes the feeder or the glass by what the tray holds, so its settings must make a ticket for
        // both before the status is read: otherwise the same settings would work with paper loaded and fail without.
        if let Some(feeder) = settings.source.feeder_part() {
            caps.ticket_for(settings.with_source(feeder), self.base.as_str())?;
            caps.ticket_for(settings.with_source(Source::Glass), self.base.as_str())?;
        }
        let automatic = settings.source.feeder_part().is_some();
        // The lease comes first, so a resting or busy scanner is not asked its status. Until a job is sent, a way
        // out gives the lease back unused, a panic in `cancelled` included: the status read and the checks start no
        // job, so they start no rest.
        let key = self.device_key();
        let endpoint = self.endpoint_key();
        let mut leases = vec![guard::endpoint_lease(&endpoint)?];
        if self.device.is_some() && key != endpoint {
            leases.push(guard::lease(&key)?.before_sending());
        }
        let mut opened = false;
        let acquisition = self.for_acquisition(caps)?;
        let preflight = (|| {
            // A scan cancelled already reads no status: a fault the status reported would hide the cancel.
            if cancelled() {
                return Err(ScanError::cancelled());
            }
            let source = if automatic { acquisition.automatic_source(settings) } else { Ok((settings, None)) };
            // A cancel heard while the tray was read wins over what the read found, a fault included.
            if cancelled() {
                return Err(ScanError::cancelled());
            }
            let (settings, unsure) = source?;
            let ticket = caps.ticket_for(settings, self.base.as_str())?;
            if cancelled() {
                return Err(ScanError::cancelled());
            }
            Ok((settings, unsure, ticket))
        })();
        let (mut settings, unsure, ticket) = match preflight {
            Ok(ready) => ready,
            Err(error) => {
                drop(leases);
                return Err(error);
            }
        };
        let mut ticket = ticket;
        loop {
            let transfer = acquisition.for_job();
            let control = &transfer.for_job();
            let check = DeviceCheck::pending();
            let mut create = |ticket: &str, feeder: bool| {
                std::thread::scope(|scope| {
                    let (finished, stop) = mpsc::channel::<()>();
                    let interrupt = transfer.agent.clone();
                    // Without its watchdog a cancel could not interrupt creating the job, so a thread that cannot
                    // start ends the scan before anything is submitted.
                    let watchdog = match start_worker(scope, Worker::CreateWatchdog, move || {
                        while stop.recv_timeout(Duration::from_millis(50)) == Err(RecvTimeoutError::Timeout) {
                            if cancelled() {
                                interrupt.shutdown();
                                break;
                            }
                        }
                    }) {
                        Ok(watchdog) => watchdog,
                        Err(error) => {
                            check.confirm_idle();
                            return Err(ScanError::new(
                                ErrorKind::Other,
                                format!("The scan could not start a thread to watch for cancellation: {error}"),
                            ));
                        }
                    };
                    let result = if cancelled() {
                        check.confirm_idle();
                        Err(ScanError::cancelled())
                    } else {
                        for lease in &mut leases {
                            lease.submitting(&check);
                        }
                        let created = transfer.create_job(ticket, feeder, &check);
                        opened |= transfer.edge.opened.load(Ordering::Acquire);
                        created
                    };
                    drop(finished);
                    // The watchdog runs the app's cancel check, which can panic. A job the scanner confirmed is released
                    // before the panic goes on, as from every other way out once a job is held.
                    if let Err(panic) = watchdog.join() {
                        if let Ok(job) = &result {
                            drop(HeldJob { scanner: control, check: &check, endpoint: &job.endpoint, released: std::sync::OnceLock::new() });
                        }
                        std::panic::resume_unwind(panic);
                    }
                    result
                })
            };
            let job = create(&ticket, settings.source != Source::Glass);
            if let Err(error) = &job
                && !opened
                && !check.required()
            {
                for lease in leases {
                    lease.unused();
                }
                return Err(error.clone());
            }
            // The feeder was emptied after the status read: the scanner refused the feeder job and its status says the
            // feeder is empty (an unconfirmed request, a cancel or a jam is another error). An automatic scan then takes
            // the glass, as if the tray had read empty, still under this lease.
            // The refusal is checked before the app's cancel check: a confirmed job reaches its release guard below
            // without that callback running first, so a panic in it cannot leave the job on the scanner.
            if automatic && settings.source != Source::Glass && job.as_ref().is_err_and(|e| e.kind() == ErrorKind::FeederEmpty) && !cancelled() {
                settings = settings.with_source(Source::Glass);
                ticket = caps.ticket_for(settings, self.base.as_str())?;
                continue;
            }
            let feeder = settings.source != Source::Glass;
            let job = match job {
                Ok(job) => job,
                Err(error) if error.kind() == ErrorKind::Cancelled => return Err(error.with_check(&check)),
                Err(_) if cancelled() => {
                    return Err(ScanError::new(
                        ErrorKind::Cancelled,
                        "Scan cancelled before job creation could be confirmed. Check the scanner before retrying.",
                    )
                    .with_check(&check));
                }
                Err(error) => return Err(error.with_check(&check)),
            };
            // From here the scanner holds a job: every way out releases it once, a panic in the app's callbacks included.
            let held = HeldJob { scanner: control, check: &check, endpoint: &job.endpoint, released: std::sync::OnceLock::new() };
            let release = || held.release();
            if cancelled() {
                let message = if release() {
                    "Scan cancelled."
                } else {
                    "Scan cancelled. Could not confirm the job was released. Check the scanner before retrying."
                };
                return Err(ScanError::new(ErrorKind::Cancelled, message).with_check(&check));
            }
            progress(ScanEvent::Scanning);
            let mut output = Acquisition { deskew: Deskew::unavailable_for(feeder), source: settings.source, ..Acquisition::default() };
            let faulty = std::sync::atomic::AtomicBool::new(false);
            let accepting_status = std::sync::atomic::AtomicBool::new(true);
            // The most images the background status reads said this job scanned: evidence the job found paper, which
            // the transfer's own status reads may never see.
            let polled_images = std::sync::atomic::AtomicU32::new(0);
            let (result, cleanup, fault) = std::thread::scope(|scope| {
                let (finished, stop) = mpsc::channel::<()>();
                let (current, stopped) = (&job, &cancelled);
                let interrupt = transfer.agent.clone();
                let monitor = start_worker(scope, Worker::Monitor, move || {
                    while matches!(stop.recv_timeout(Duration::from_millis(100)), Err(RecvTimeoutError::Timeout)) {
                        if stopped() {
                            interrupt.shutdown();
                            return Some(release());
                        }
                    }
                    None
                });
                // Query only our job while a scanner buffers pages. A slow status endpoint must
                // never occupy the cancellation monitor or prevent it from releasing the feeder.
                let (status_done, status_stop) = mpsc::channel::<()>();
                let status_interrupt = transfer.agent.clone();
                let fault = &faulty;
                let active = &accepting_status;
                let polled = &polled_images;
                // Both acquisition calls poll for feeder faults; only the image count is optional.
                let status_worker = start_worker(scope, Worker::Status, move || {
                    while matches!(status_stop.recv_timeout(Duration::from_millis(850)), Err(RecvTimeoutError::Timeout)) && !stopped() {
                        if let Ok(xml) = control.xml_with_timeout("ScannerStatus", Duration::from_millis(1200)) {
                            let state = read_status(&xml, Some(current), feeder);
                            // The count is kept before a fault is acted on, so the fault does not hide what was scanned;
                            // it is reported only once the fault, if any, has stopped the job.
                            let raised = state.images.filter(|n| *n > polled.fetch_max(*n, std::sync::atomic::Ordering::AcqRel));
                            if let Some(message) = state.problem {
                                if !active.swap(false, std::sync::atomic::Ordering::AcqRel) {
                                    break;
                                }
                                fault.store(true, std::sync::atomic::Ordering::Release);
                                status_interrupt.shutdown();
                                return Some((message, release()));
                            }
                            if let Some(n) = raised
                                && let Some(report) = image_count
                            {
                                report(n);
                            }
                        }
                    }
                    None
                });
                // Both workers are needed: without the monitor a blocked request cannot be interrupted promptly, and
                // without the status worker the scanned-image count is lost, so a feeder that scanned paper could be
                // taken for an empty one. The transfer therefore does not start when either cannot start.
                let monitor_failed =
                    monitor.as_ref().err().map(|error| format!("The scan could not start a thread to watch for cancellation: {error}."));
                let status_failed =
                    status_worker.as_ref().err().map(|error| format!("The scan could not start a thread to read the job's status: {error}."));
                let monitor = monitor.ok();
                let status_worker = status_worker.ok();
                if let Some(message) = monitor_failed.or(status_failed) {
                    // Dropping both senders stops whichever worker did start: it exits at its next check, and is joined
                    // here, so a cancel it heard keeps its release. The job is released as after any other way out, and
                    // nothing else is sent: the scan returns this error, so no glass job or retry follows it.
                    drop(status_done);
                    drop(finished);
                    let cleanup = monitor.and_then(|monitor| monitor.join().ok()).flatten();
                    if let Some(status_worker) = status_worker {
                        let _ = status_worker.join();
                    }
                    return (Err(ScanError::new(ErrorKind::Other, message)), Some(cleanup.unwrap_or_else(release)), None);
                }
                let mut limits = limits;
                if feeder && caps.model.split(|c: char| c.is_whitespace() || c == ',').any(|word| word.eq_ignore_ascii_case("MFC-L2710DW")) {
                    limits.inter_document = Duration::from_secs(1);
                }
                let stopped = || cancelled() || faulty.load(std::sync::atomic::Ordering::Acquire);
                let result = transfer.receive_with_limits(&job, feeder, &mut output, &stopped, progress, limits);
                accepting_status.store(false, std::sync::atomic::Ordering::Release);
                drop(status_done);
                drop(finished);
                // A worker that failed while it ran heard no fault and released nothing: the job is released below as if
                // it had not stopped it, and the transfer's own timeouts still bound the scan. A worker that could not
                // start ended the transfer above instead.
                let fault = status_worker.and_then(|worker| worker.join().ok()).flatten();
                let cleanup = monitor.and_then(|monitor| monitor.join().ok()).flatten();
                (result, cleanup, fault)
            });
            let polled = polled_images.into_inner();
            let (result, cleanup) = transfer_outcome(result, cleanup, fault, cancelled());
            // A finished job is deleted too: some scanners refuse new jobs until the last one is cleared, and a job that
            // is already gone answers 404, which counts as released. A release the scanner did not confirm keeps the
            // pages but says so, and the scanner rests as after a failed job.
            // The lease lasts through the release, so a failed job's rest starts once its cleanup is done.
            let released = if result.is_ok() { release() } else { cleanup.unwrap_or_else(release) };
            // The cancel is asked once after the release, and that answer decides both whether the glass follows and
            // what the scan reports: a check that answers yes only once cannot stop the glass yet go unsaid.
            let stopped = cancelled();
            // A cancel that came while the job was being released still counts: the pages and any earlier warning
            // are kept, the cancel is said after the transfer's own error if it failed, and the scanner rests as after
            // any job that did not end cleanly.
            let result = match result {
                Ok(()) if stopped => Err(ScanError::cancelled()),
                Err(error) if error.kind() != ErrorKind::Cancelled && stopped => {
                    Err(ScanError::new(ErrorKind::Cancelled, format!("{} {}", error.message(), ScanError::cancelled().message())))
                }
                result => result,
            };
            // Every status read is in: what the transfer and the background reads heard is checked against what arrived,
            // however the transfer ended. A shortfall is kept with its error, a cancel included.
            let result = transfer.counted(result, polled, &mut output);
            // A job the background reads saw scan an image found paper, however empty the tray reads at the end: it is
            // not an empty feeder, and no glass job follows it. That it sent no document is said only when none arrived.
            let result = match (result, polled) {
                (Err(error), scanned) if scanned > 0 && output.documents.is_empty() && error.kind() == ErrorKind::FeederEmpty => {
                    let plural = if scanned == 1 { "" } else { "s" };
                    Err(format!("The scanner reported {scanned} scanned image{plural}, but sent no document.").into())
                }
                (result, _) => result,
            };
            // The scanner took the feeder job and then found the tray empty before a first page. Once that job is
            // confirmed gone, an automatic scan takes the glass under the same lease, as if the tray had read empty; an
            // unconfirmed release keeps the error, so no second job joins one that may still run.
            if automatic
                && feeder
                && released
                && output.documents.is_empty()
                && !stopped
                && result.as_ref().is_err_and(|e| e.kind() == ErrorKind::FeederEmpty)
            {
                settings = settings.with_source(Source::Glass);
                ticket = caps.ticket_for(settings, self.base.as_str())?;
                continue;
            }
            for lease in leases {
                lease.finished(result.is_ok() && released);
            }
            if !released {
                output.check = Some(check.clone());
            }
            return concluded(output, result, released, unsure).map_err(|error| error.with_check(&check));
        }
    }

    /// An automatic source: the feeder, one side or both, when the scanner reports paper in it (`ScannerAdfLoaded`),
    /// else the glass. A feeder fault is the scan's error. A scanner that does not say gets the glass, with a warning.
    fn automatic_source(&self, settings: Settings) -> Result<(Settings, Option<&'static str>), ScanError> {
        let feeder = settings.source.feeder_part().unwrap_or(Source::Feeder);
        let state = self.xml_with_timeout("ScannerStatus", STATUS_READ).ok().map(|xml| read_status(&xml, None, true));
        if state.is_none() && self.base.domain().is_some() && self.edge.peer.get().is_none() {
            return Err(ScanError::new(ErrorKind::Offline, "Could not select the scanner for automatic scanning. Check the address and try again."));
        }
        match state {
            Some(State { problem: Some(problem), .. }) => Err(problem),
            Some(State { loaded: true, .. }) => Ok((settings.with_source(feeder), None)),
            Some(State { empty: true, .. }) => Ok((settings.with_source(Source::Glass), None)),
            _ => Ok((settings.with_source(Source::Glass), Some("The scanner did not say whether its feeder holds paper, so the glass was scanned."))),
        }
    }

    fn create_job(&self, ticket: &str, feeder: bool, check: &DeviceCheck) -> Result<JobLocation, ScanError> {
        let res =
            self.agent.post(self.endpoint("ScanJobs")?.as_str()).header("Content-Type", "text/xml; charset=utf-8").send(ticket.as_bytes()).map_err(
                |e| {
                    if !self.edge.opened.load(Ordering::Acquire) {
                        check.confirm_idle();
                        return ScanError::new(reach_kind(&e), format!("Could not connect to the scanner: {e}"));
                    }
                    ScanError::from(format!("Could not confirm job creation: {e}. Check the scanner before retrying."))
                },
            )?;
        if res.status() != 201 {
            let status = res.status().as_u16();
            // A success other than 201 (202 Accepted, say) took the request without confirming a job: it may still
            // start, so it is not a refusal, and nothing may follow it on another source.
            if res.status().is_success() {
                return Err(format!(
                    "The scanner accepted the job without confirming it (HTTP {status}), so it may still start. Check the scanner before retrying."
                )
                .into());
            }
            // Only a refusal (a client error, or 503: not processed) says no job started, so only a refusal may be read
            // as an empty feeder and lead to the glass. A redirect or another server error may have started one.
            if !(res.status().is_client_error() || status == 503) {
                return Err(
                    format!("Could not confirm job creation (HTTP {status}), so a job may have started. Check the scanner before retrying.").into()
                );
            }
            check.confirm_idle();
            return Err(self.explain(status, None, feeder));
        }
        let location =
            res.headers().get("Location").and_then(|v| v.to_str().ok()).ok_or("The scanner accepted the job without returning its location.")?;
        self.job_location(location)
    }
}

/// A job the scanner confirmed. It is released once: by the first path that asks, or, if none did, as it drops, so a
/// panic in the app's progress callback or PDF check does not leave the job on the scanner.
struct HeldJob<'a> {
    scanner: &'a Scanner,
    check: &'a DeviceCheck,
    endpoint: &'a Url,
    released: std::sync::OnceLock<bool>,
}

impl HeldJob<'_> {
    /// Release the job, or give the result of the release already made.
    fn release(&self) -> bool {
        *self.released.get_or_init(|| {
            let released = self.scanner.release(self.endpoint);
            if released {
                self.check.confirm_idle();
            }
            released
        })
    }
}

impl Drop for HeldJob<'_> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

impl Scanner {
    fn release(&self, job: &Url) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        for attempt in 0..2 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(150));
            }
            let timeout = deadline.saturating_duration_since(Instant::now()).min(Duration::from_secs(2));
            if !timeout.is_zero()
                && self
                    .agent
                    .delete(job.as_str())
                    .config()
                    .timeout_global(Some(timeout))
                    .build()
                    .call()
                    // 202 Accepted only queues the delete; the job may still be feeding.
                    .is_ok_and(|r| (r.status().is_success() && r.status() != 202) || matches!(r.status().as_u16(), 404 | 410))
            {
                return true;
            }
        }
        false
    }

    fn receive_with_limits(
        &self,
        job: &JobLocation,
        feeder: bool,
        output: &mut Acquisition,
        cancelled: &impl Fn() -> bool,
        progress: &impl Fn(ScanEvent),
        limits: TransferLimits,
    ) -> Result<(), ScanError> {
        let next = format!("{}/NextDocument", job.endpoint.as_str());
        let mut received_bytes = 0u64;
        let mut stored_bytes = 0u64;
        let mut verified_pages = 0usize;
        let mut retry_until = None::<Instant>;
        // Retries the scanner asked for without saying when, since the last document.
        let mut retries = 0u32;
        // The retry window is one deadline for every request and status read in it. Its last `reserve`
        // is kept for one final status read, so a job that finishes at the edge of the window is still
        // recognised without running past it.
        // Whatever is compared with the window, or waits for it, reads this one clock.
        let clock = &self.edge.clock;
        let reserve = STATUS_READ.min(limits.retry / 4);
        let edge = |end: Instant| end.checked_sub(reserve).unwrap_or(end);
        // A status read inside the window gets only the time left before its edge; None when that time is
        // spent, before or during the read, so the final check decides.
        let expired = std::cell::Cell::new(false);
        let read_status = |retry_until: Option<Instant>| -> Option<State> {
            let Some(end) = retry_until else { return Some(self.job_status(job, feeder)) };
            let state = retry_status(
                edge(end),
                || clock.now(),
                |budget, timed_out| self.read_xml("ScannerStatus", budget, timed_out).ok().map(|xml| read_status(&xml, Some(job), feeder)),
            );
            expired.set(state.is_none());
            state
        };
        // The most images any status read said this job scanned. A later status that leaves the job out, or counts
        // less, does not erase that evidence: the job found paper, whatever the tray reads afterwards. It is only
        // evidence of paper: a count read while the job was still processing never confirms a finished job, which only
        // the finished job's own count (`State::images`) does.
        let scanned = std::cell::Cell::new(0u32);
        let read_status_in = |retry_until: Option<Instant>| -> Option<State> {
            let state = read_status(retry_until)?;
            scanned.set(scanned.get().max(state.images.unwrap_or(0)));
            Some(state)
        };

        loop {
            if cancelled() {
                return Err(ScanError::cancelled());
            }
            if let Some(end) = retry_until
                && (expired.get() || clock.now() >= edge(end))
            {
                let verdict = self.final_check(job, feeder, end, (verified_pages, output.documents.len()), &scanned);
                output.heard.scanned = scanned.get();
                output.heard.finished = verdict?;
                return Ok(());
            }
            let timeout = retry_until.map_or(limits.headers, |end| edge(end).saturating_duration_since(clock.now()));
            let request = self
                .agent
                .get(&next)
                .header("Accept-Encoding", "identity")
                .config()
                .timeout_global(None)
                .timeout_connect(Some(timeout.min(Duration::from_secs(5))))
                .timeout_resolve(Some(timeout.min(Duration::from_secs(5))))
                .timeout_send_request(Some(timeout))
                .timeout_recv_response(Some(timeout))
                .timeout_recv_body(Some(limits.body))
                .build();
            let response = if let Some(end) = retry_until {
                let edge = edge(end);
                // Name lookup, connection and headers share the edge; the body keeps its own budget.
                self.edge.set(Some(edge));
                let _open = EdgeOpen(&self.edge);
                let phase = HeaderPhase::default();
                let (response, answered) = std::thread::scope(|scope| -> Result<_, ScanError> {
                    let (done, finished) = mpsc::channel::<()>();
                    let phase = &phase;
                    // The watchdog shuts the request down at the window's edge, which its own timeouts only approximate, so
                    // the request is not sent without it: a watchdog that cannot start ends the transfer, and the caller
                    // releases the job.
                    let _watchdog = start_worker(scope, Worker::HeaderWatchdog, move || {
                        if clock.reaches(edge, &finished) && phase.expired() {
                            self.agent.clone().shutdown();
                        }
                    })
                    .map_err(|error| {
                        ScanError::new(ErrorKind::Other, format!("The scan could not start a thread to watch the retry deadline: {error}."))
                    })?;
                    let response = request.call();
                    let answered = phase.answered(clock.now(), edge);
                    drop(done);
                    Ok((response, answered))
                })?;
                // The watchdog stopped this request at the edge, so even a reply that just arrived is not read: the
                // final check decides.
                if !answered {
                    continue;
                }
                response
            } else {
                request.call()
            };
            // A request that failed at the window's edge leaves the decision to the final check. One whose
            // reply arrived is read on its own body budget.
            if response.is_err() && retry_until.is_some_and(|end| clock.now() >= edge(end)) {
                continue;
            }
            let mut res = match response {
                Ok(response) => response,
                Err(ureq::Error::Timeout(_)) if !cancelled() => {
                    let Some(state) = read_status_in(retry_until) else { continue };
                    output.heard.scanned = scanned.get();
                    if let Some(error) = state.problem {
                        return Err(error);
                    }
                    if state.completed && state.empty_before_pages(output.documents.len(), scanned.get()) {
                        return Err(ScanError::new(ErrorKind::FeederEmpty, "The document feeder is empty."));
                    }
                    if state.completed && !output.documents.is_empty() {
                        if self.countable(verified_pages)
                            && state.images.is_some_and(|n| count(n, verified_pages, output.documents.len(), self.image_count) == Count::Complete)
                        {
                            output.heard.finished = state.images;
                            return Ok(());
                        }
                        return Err("The scanner finished, but the last document request timed out. Verify the received pages.".into());
                    }
                    if !state.processing {
                        return Err("The scanner timed out waiting for a document.".into());
                    }
                    retry_until.get_or_insert_with(|| clock.now() + limits.retry);
                    continue;
                }
                Err(_) if cancelled() => return Err(ScanError::cancelled()),
                Err(e) => return Err(format!("The scanner transfer stopped: {e}").into()),
            };
            if cancelled() {
                return Err(ScanError::cancelled());
            }
            match res.status().as_u16() {
                200 => {
                    if output.documents.len() >= MAX_DOCUMENTS {
                        return Err(ScanError::new(ErrorKind::Limit, "The scan reached the document limit."));
                    }
                    let limit = limits.pdf_bytes.min(limits.job_bytes - received_bytes);
                    // The header measures wire bytes; the reader may yield decoded bytes.
                    let identity = res.headers().get("Content-Encoding").is_none_or(|v| v.as_bytes().eq_ignore_ascii_case(b"identity"));
                    let chunked = res.version() != ureq::http::Version::HTTP_10 && chunked_encoding(res.headers());
                    // ureq built with gzip support, which another crate of a build can turn on, decodes a compressed
                    // response though identity was asked for, removes both headers and gives no length, and its
                    // public interface does not say how the response was framed. Such a response is read as one
                    // with no stated length, which never keeps a document a cancel may have cut short.
                    let close_delimited = !chunked && !res.headers().contains_key("Content-Length");
                    let body = res.body_mut();
                    let length = body.content_length().filter(|n| *n > 0 && identity && !chunked);
                    let mut reader = body.with_config().limit(limit + 1).reader();
                    let mut pdf = read_pdf(&mut reader, limit, length, close_delimited, output.documents.len() + 1, cancelled, progress)?;
                    received_bytes += pdf.len() as u64;
                    let mut pages = 0;
                    if let Some(inspect) = self.inspect_pdf {
                        let (checked, counted) = inspect(pdf)?;
                        pdf = checked;
                        pages = counted;
                    }
                    // What the inspector returns is what is kept, so the document limit holds for it too.
                    if pdf.len() as u64 > limits.pdf_bytes {
                        return Err(ScanError::new(ErrorKind::Limit, "The inspected PDF exceeds the document size limit."));
                    }
                    if pdf.len() as u64 > limits.job_bytes - stored_bytes {
                        return Err(ScanError::new(ErrorKind::Limit, "The inspected PDF exceeds the remaining job size limit."));
                    }
                    stored_bytes += pdf.len() as u64;
                    output.documents.push(pdf);
                    // A PDF's pages count once it is kept.
                    verified_pages = verified_pages.saturating_add(pages);
                    output.heard.pages = verified_pages;
                    progress(ScanEvent::Received(output.documents.len()));
                    let ready = clock.now() + limits.inter_document;
                    while clock.now() < ready {
                        if cancelled() {
                            return Err(ScanError::cancelled());
                        }
                        clock.wait(ready.saturating_duration_since(clock.now()).min(Duration::from_millis(50)));
                    }
                    retry_until = None;
                    retries = 0;
                }
                status @ (404 | 410 | 503) => {
                    let Some(state) = read_status_in(retry_until) else { continue };
                    output.heard.scanned = scanned.get();
                    if let Some(error) = state.problem {
                        return Err(error);
                    }
                    let have_pages = !output.documents.is_empty();
                    if have_pages && (state.completed || (!feeder && status == 404 && !state.processing)) {
                        if state.completed
                            && self.countable(verified_pages)
                            && let Some(reported) = state.images
                        {
                            let documents = output.documents.len();
                            match count(reported, verified_pages, documents, self.image_count) {
                                Count::Complete => {}
                                Count::Missing if self.image_count == ImageCount::Documents => {
                                    return Err(
                                        format!("The scanner reported {reported} scanned documents, but {documents} PDF documents arrived.").into()
                                    );
                                }
                                Count::Missing => {
                                    return Err(format!(
                                        "The scanner reported {reported} scanned images, but the received PDFs contain {verified_pages} pages."
                                    )
                                    .into());
                                }
                                Count::Unsure => {
                                    let note = format!(
                                        "The scanner reported {reported} scanned images and {documents} PDF documents with {verified_pages} pages arrived. \
                                         The scanner does not say whether it counts pages or documents, so it could not be confirmed that every document arrived."
                                    );
                                    output.warning = Some(output.warning.take().map_or_else(|| note.clone(), |w| format!("{w} {note}")));
                                }
                            }
                        }
                        // Only a count that was checked against what arrived can account for an earlier one.
                        output.heard.finished = state.images.filter(|_| state.completed && self.countable(verified_pages));
                        return Ok(());
                    }
                    // A finished job that counted images but sent none lost them: the tray being empty now does not
                    // mean it found no paper, so this is no reason to turn to the glass.
                    if !have_pages && (state.completed || (state.empty && !state.processing)) && scanned.get() > 0 {
                        return Err(format!("The scanner stopped the transfer (HTTP {status}).").into());
                    }
                    if state.empty && output.documents.is_empty() && !state.processing {
                        return Err(ScanError::new(ErrorKind::FeederEmpty, "The document feeder is empty."));
                    }
                    if !state.completed && (status == 503 || status == 410 || (feeder && status == 404 && (state.processing || have_pages))) {
                        let now = clock.now();
                        let end = *retry_until.get_or_insert_with(|| now + limits.retry);
                        let delay = res
                            .headers()
                            .get("Retry-After")
                            .filter(|_| status == 503)
                            .and_then(|v| retry_after(v.to_str().ok()?))
                            // Without a date from the scanner, wait longer after each retry, so a scanner still
                            // preparing the next page is not asked again every few hundred milliseconds.
                            .unwrap_or_else(|| guard::backoff(retries, Duration::from_millis(350), Duration::from_secs(5)));
                        retries = retries.saturating_add(1);
                        // The wait ends at the window's edge at the latest, so the final status read keeps its time.
                        let ready = now + delay.min(edge(end).saturating_duration_since(now));
                        while clock.now() < ready {
                            if cancelled() {
                                return Err(ScanError::cancelled());
                            }
                            clock.wait(ready.saturating_duration_since(clock.now()).min(Duration::from_millis(50)));
                        }
                        continue;
                    }
                    return Err(if output.documents.is_empty() && (status == 404 || status == 410 || state.completed) {
                        "The scanner delivered no pages. Check the source and the feeder.".into()
                    } else {
                        format!("The scanner stopped the transfer (HTTP {status}).").into()
                    });
                }
                // Inside a retry window the explanation gets only the window's time; when that is spent, the final
                // check decides, as for any other answer at the window's edge.
                // Any image a status read counted is evidence the job found paper, so the answer is no empty feeder.
                status if retry_until.is_some() => match read_status_in(retry_until) {
                    Some(state) => {
                        output.heard.scanned = scanned.get();
                        let error = explained(status, Some(State { images: state.images.max(Some(scanned.get()).filter(|n| *n > 0)), ..state }));
                        return Err(answered(status, error, output.documents.len()));
                    }
                    None => continue,
                },
                status => {
                    let state = self.xml("ScannerStatus").ok().map(|xml| self::read_status(&xml, Some(job), feeder));
                    // The explaining read's count is kept, as any status read's is.
                    if let Some(n) = state.as_ref().and_then(|state| state.images) {
                        scanned.set(scanned.get().max(n));
                        output.heard.scanned = scanned.get();
                    }
                    return Err(answered(status, explained(status, state), output.documents.len()));
                }
            }
        }
    }

    fn job_status(&self, job: &JobLocation, feeder: bool) -> State {
        self.status_within(job, feeder, STATUS_READ).unwrap_or_default()
    }

    fn status_within(&self, job: &JobLocation, feeder: bool, budget: Duration) -> Option<State> {
        self.xml_with_timeout("ScannerStatus", budget).ok().map(|xml| read_status(&xml, Some(job), feeder))
    }

    /// The retry window's last status read, made in the time the window kept for it. A finished job counts
    /// only when the scanner confirms every received page (`received`: verified pages and documents), as after any
    /// timed-out request. A job that ended with the feeder empty, having sent nothing and, by any status read
    /// (`scanned`), scanned nothing, found no paper: an empty feeder, as on the ordinary path ([`explained`]). A count
    /// this read gives in time is added to `scanned`, whatever the verdict.
    fn final_check(
        &self,
        job: &JobLocation,
        feeder: bool,
        end: Instant,
        received: (usize, usize),
        scanned: &std::cell::Cell<u32>,
    ) -> Result<Option<u32>, ScanError> {
        // The transfer agent may have been shut down to end a request at the window's edge.
        let fresh = self.for_job();
        self.final_verdict(end, received, scanned, |budget| fresh.status_within(job, feeder, budget), || self.edge.clock.now())
    }

    /// [`Self::final_check`]'s decision: `read` makes the status read within the budget left before `end`, and `now`
    /// tells the time before it and once it is ready. A finished job gives the count that confirmed it.
    fn final_verdict(
        &self,
        end: Instant,
        received: (usize, usize),
        scanned: &std::cell::Cell<u32>,
        read: impl FnOnce(Duration) -> Option<State>,
        now: impl Fn() -> Instant,
    ) -> Result<Option<u32>, ScanError> {
        let (verified_pages, documents) = received;
        let budget = end.saturating_duration_since(now());
        let state = if budget.is_zero() { State::default() } else { in_time(read(budget).unwrap_or_default(), end, now()) };
        // A count from a read that came in time is evidence whatever the verdict; a late one says nothing.
        if let Some(n) = state.images {
            scanned.set(scanned.get().max(n));
        }
        if let Some(error) = state.problem {
            return Err(error);
        }
        if state.empty_before_pages(documents, scanned.get()) {
            return Err(ScanError::new(ErrorKind::FeederEmpty, "The document feeder is empty."));
        }
        if state.completed && documents > 0 {
            if self.countable(verified_pages)
                && state.images.is_some_and(|n| count(n, verified_pages, documents, self.image_count) == Count::Complete)
            {
                return Ok(state.images);
            }
            return Err("The scanner finished, but the last document request timed out. Verify the received pages.".into());
        }
        Err("The scanner did not finish the active transfer in time.".into())
    }

    /// A transfer's `result`, however it ended, with what arrived checked against the most images any status read heard
    /// while the job ran (the transfer's own, and `polled` from the background reads): see [`Self::earlier_count`].
    /// A shortfall is said with the transfer's error, before a cancel and after any other error.
    fn counted(&self, result: Result<(), ScanError>, polled: u32, output: &mut Acquisition) -> Result<(), ScanError> {
        // Keep positive counts even when the first document request fails. A background count that
        // contradicts an empty tray is handled separately below the call to counted.
        let earlier = output.heard.scanned.max(polled);
        if output.documents.is_empty() {
            return match result {
                Err(error) if error.kind() != ErrorKind::FeederEmpty && earlier > 0 => {
                    let plural = if earlier == 1 { "" } else { "s" };
                    let counted = format!("The scanner reported {earlier} scanned image{plural}, but sent no document.");
                    let message = if error.kind() == ErrorKind::Cancelled {
                        crate::error::joined(&counted, error.message())
                    } else {
                        crate::error::joined(error.message(), &counted)
                    };
                    Err(ScanError::new(error.kind(), message))
                }
                result => result,
            };
        }
        match (result, self.earlier_count(output.heard, polled, output)) {
            (result, Ok(())) => result,
            (Ok(()), short) => short,
            (Err(error), Err(short)) if error.kind() == ErrorKind::Cancelled => {
                Err(ScanError::new(ErrorKind::Cancelled, crate::error::joined(short.message(), error.message())))
            }
            (Err(error), Err(short)) => Err(ScanError::new(error.kind(), crate::error::joined(error.message(), short.message()))),
        }
    }

    /// What arrived, checked against the least the job scanned: the most images any status read heard while it ran
    /// (`heard`, and `polled` from the background reads). That count never confirms a job, but one larger than what
    /// arrived, and than the finished job's own count, shows a page or document may be missing: the PDFs are kept, with
    /// that said. With the unit unknown, a count that only one reading leaves short is a warning. So is a count of
    /// pages, or of an unknown unit, larger than the documents received when no inspector counted their pages.
    fn earlier_count(&self, heard: Heard, polled: u32, output: &mut Acquisition) -> Result<(), ScanError> {
        let (earlier, documents, pages) = (heard.scanned.max(polled), output.documents.len(), heard.pages);
        if documents == 0 || earlier <= heard.finished.unwrap_or(0) {
            return Ok(());
        }
        if !self.countable(pages) {
            if earlier as usize > documents {
                // Not a count of documents, which needs no pages, so nothing here could check it.
                let unchecked = if self.image_count == ImageCount::Pages {
                    "The pages were not counted, so it could not be confirmed that every page arrived."
                } else {
                    "The scanner does not say whether it counts pages or documents, and the pages were not counted, so it could not be \
                     confirmed that every document arrived."
                };
                let note =
                    format!("While the job ran, the scanner reported {earlier} scanned images, and {documents} PDF documents arrived. {unchecked}");
                output.warning = Some(output.warning.take().map_or_else(|| note.clone(), |w| format!("{w} {note}")));
            }
            return Ok(());
        }
        match short(earlier, pages, documents, self.image_count) {
            Count::Complete => Ok(()),
            Count::Missing if self.image_count == ImageCount::Documents => {
                Err(format!("While the job ran, the scanner reported {earlier} scanned documents, but {documents} PDF documents arrived.").into())
            }
            Count::Missing => {
                Err(format!("While the job ran, the scanner reported {earlier} scanned images, but the received PDFs contain {pages} pages.").into())
            }
            Count::Unsure => {
                let note = format!(
                    "While the job ran, the scanner reported {earlier} scanned images, and {documents} PDF documents with {pages} pages \
                     arrived. The scanner does not say whether it counts pages or documents, so it could not be confirmed that every \
                     document arrived."
                );
                output.warning = Some(output.warning.take().map_or_else(|| note.clone(), |w| format!("{w} {note}")));
                Ok(())
            }
        }
    }

    /// Whether a finished job's `ImagesCompleted` can be checked against what arrived: a count of documents needs only
    /// the documents received; any other reading needs their pages, which only a PDF inspector gives.
    fn countable(&self, verified_pages: usize) -> bool {
        verified_pages > 0 || self.image_count == ImageCount::Documents
    }

    fn explain(&self, status: u16, job: Option<&JobLocation>, feeder: bool) -> ScanError {
        explained(status, self.xml("ScannerStatus").ok().map(|xml| read_status(&xml, job, feeder)))
    }
}

/// The final status read's `state`, ready at `at`: one ready only after the window's `end` says nothing, as for any
/// status read inside the window, however quickly its reply came.
fn in_time(state: State, end: Instant, at: Instant) -> State {
    if at < end { state } else { State::default() }
}

/// A scan's outcome once its job is released (`released` says whether the scanner confirmed it). A failed scan that
/// kept documents returns them with its error as a warning, added after any warning the transfer gave (such as a count
/// it could not confirm), so a cancel at completion does not hide it. An unconfirmed release and a source chosen
/// without the scanner's word (`unsure`) are warnings too.
fn concluded(mut output: Acquisition, result: Result<(), ScanError>, released: bool, unsure: Option<&str>) -> Result<Acquisition, ScanError> {
    fn warn(output: &mut Acquisition, note: String) {
        output.warning = Some(match output.warning.take() {
            Some(earlier) => format!("{earlier} {note}"),
            None => note,
        });
    }
    if result.is_ok() && !released {
        warn(&mut output, "Could not confirm the scanner released the finished job. Check the scanner before starting another job.".to_owned());
    }
    if let Err(message) = result {
        let detail = if released {
            message
        } else {
            let text = format!("{message} Could not confirm the job was released. Check the scanner before starting another job.");
            ScanError::new(message.kind(), text)
        };
        if output.documents.is_empty() {
            return Err(detail);
        }
        warn(&mut output, detail.into());
    }
    if let Some(note) = unsure {
        warn(&mut output, note.to_owned());
    }
    Ok(output)
}

/// Why the scanner answered `status`: a problem or an empty feeder its status reports (`state`, when it was read),
/// else what the status code says. A tray that reads empty while the job is still processing has fed its last sheet;
/// the job found paper, so the answer is not an empty feeder.
fn explained(status: u16, state: Option<State>) -> ScanError {
    if let Some(state) = state {
        if let Some(reason) = state.problem {
            return reason;
        }
        // A job that counted scanned images found paper, whatever the tray reads now.
        if status != 500 && state.empty_before_pages(0, 0) {
            return ScanError::new(ErrorKind::FeederEmpty, "The document feeder is empty.");
        }
    }
    match status {
        409 | 503 => ScanError::new(
            ErrorKind::Busy,
            format!("The scanner is busy with another job or needs attention (HTTP {status}). Let it finish before scanning again."),
        ),
        _ => format!("The scanner rejected the request (HTTP {status}).").into(),
    }
}

/// The explanation of a document request the scanner answered with `status`. Once documents have arrived, it starts
/// with that answer: a status read that finds the tray empty, say, does not tell the user how the next document failed.
fn answered(status: u16, error: ScanError, documents: usize) -> ScanError {
    if documents == 0 {
        return error;
    }
    let stopped = format!("The scanner stopped the transfer (HTTP {status}).");
    ScanError::new(error.kind(), crate::error::joined(&stopped, error.message()))
}

/// What a finished job's `ImagesCompleted` says of everything received.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Count {
    /// Every page and document arrived.
    Complete,
    /// Pages or documents are missing or extra.
    Missing,
    /// One reading of the count confirms, but another leaves a document or page missing.
    Unsure,
}

/// Read `reported` in `unit`. Scanners count either pages or, for PDF output, the documents they delivered (a Brother
/// MFC-L8900CDW reports 1 for one six-page duplex PDF). With the unit unknown, a reading that would mean more arrived
/// than was scanned is ruled out; a count that one reading confirms and another leaves short is `Unsure`.
fn count(reported: u32, pages: usize, documents: usize, unit: ImageCount) -> Count {
    let reported = reported as usize;
    let complete = |received: usize| if received == reported { Count::Complete } else { Count::Missing };
    if reported == 0 {
        return Count::Missing;
    }
    match unit {
        ImageCount::Pages => complete(pages),
        ImageCount::Documents => complete(documents),
        _ => {
            let readings = [pages, documents].into_iter().filter(|received| *received <= reported).map(complete).collect::<Vec<_>>();
            match (readings.contains(&Count::Complete), readings.contains(&Count::Missing)) {
                (true, false) => Count::Complete,
                (true, true) => Count::Unsure,
                _ => Count::Missing,
            }
        }
    }
}

/// What a count heard while the job ran, the least it scanned, says of what arrived: something is missing only where
/// it counted more than arrived in `unit`. With the unit unknown, a count that one reading leaves short and the other
/// does not is `Unsure`.
fn short(earlier: u32, pages: usize, documents: usize, unit: ImageCount) -> Count {
    let more = |received: usize| earlier as usize > received;
    let missing = |short: bool| if short { Count::Missing } else { Count::Complete };
    match unit {
        ImageCount::Pages => missing(more(pages)),
        ImageCount::Documents => missing(more(documents)),
        _ => match (more(pages), more(documents)) {
            (true, true) => Count::Missing,
            (false, false) => Count::Complete,
            _ => Count::Unsure,
        },
    }
}

/// What a transfer that ended well heard: the most images any of its status reads said were scanned, the finished
/// job's own count, and the pages the PDF inspector verified.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Heard {
    scanned: u32,
    finished: Option<u32>,
    pages: usize,
}

fn retry_after(header: &str) -> Option<Duration> {
    let value = header.trim();
    if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        return Some(Duration::from_secs(value.parse().unwrap_or(u64::MAX)));
    }
    let date = ["%a, %d %b %Y %T GMT", "%A, %d-%b-%y %T GMT", "%a %b %e %T %Y"]
        .into_iter()
        .find_map(|format| chrono::NaiveDateTime::parse_from_str(value, format).ok())?
        .and_utc();
    let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now());
    Some((date - now).to_std().unwrap_or_default())
}

/// A transport timeout may arrive before the local clock reaches the deadline.
/// If the diagnostic had the entire remaining budget, go straight to the final
/// check. A shorter status timeout still leaves room for document retries.
fn retry_status(edge: Instant, now: impl Fn() -> Instant, read: impl FnOnce(Duration, &mut bool) -> Option<State>) -> Option<State> {
    let remaining = edge.saturating_duration_since(now());
    if remaining.is_zero() {
        return None;
    }
    let mut timed_out = false;
    let state = read(remaining.min(STATUS_READ), &mut timed_out);
    if timed_out && remaining <= STATUS_READ {
        return None;
    }
    (now() < edge).then(|| state.unwrap_or_default())
}

/// The monitor can interrupt a request, but it cannot cause an independent
/// scanner fault. Preserve that fault even when both workers released the job.
fn transfer_outcome(
    result: Result<(), ScanError>,
    cleanup: Option<bool>,
    fault: Option<(ScanError, bool)>,
    cancelled: bool,
) -> (Result<(), ScanError>, Option<bool>) {
    let (result, cleanup) = match fault {
        Some((fault, released)) => {
            // Interrupted I/O reports the monitor's cancellation. Independent errors
            // (notably a rejected PDF) must still reach the caller with the fault.
            let error = match result {
                Err(error) if error != ScanError::cancelled() && error != fault => {
                    ScanError::new(fault.kind(), crate::error::joined(fault.message(), error.message()))
                }
                _ => fault,
            };
            (Err(error), Some(released))
        }
        None => (result, cleanup),
    };
    if !cancelled {
        return (result, cleanup);
    }
    let cancel = ScanError::cancelled();
    let error = match result {
        // An error that already says the scan was cancelled keeps what it says beside that, such as the scanner's
        // own report of the cancel joined with a document that was rejected.
        Err(error) if error.kind() == ErrorKind::Cancelled => error,
        Err(error) => ScanError::new(ErrorKind::Cancelled, crate::error::joined(error.message(), cancel.message())),
        Ok(()) => cancel,
    };
    (Err(error), cleanup)
}

#[derive(Clone, Copy)]
struct TransferLimits {
    inter_document: Duration,
    headers: Duration,
    body: Duration,
    retry: Duration,
    pdf_bytes: u64,
    job_bytes: u64,
}

impl Default for TransferLimits {
    fn default() -> Self {
        Self {
            inter_document: Duration::ZERO,
            headers: Duration::from_secs(300),
            body: Duration::from_secs(300),
            retry: Duration::from_secs(40),
            pdf_bytes: PDF_LIMIT,
            job_bytes: JOB_LIMIT,
        }
    }
}

#[derive(Default)]
struct State {
    images: Option<u32>,
    empty: bool,
    /// The feeder holds paper.
    loaded: bool,
    completed: bool,
    processing: bool,
    problem: Option<ScanError>,
}

impl State {
    fn empty_before_pages(&self, documents: usize, scanned: u32) -> bool {
        documents == 0 && scanned == 0 && self.empty && !self.processing && self.images.unwrap_or_default() == 0
    }
}

fn read_status(xml: &str, job: Option<&JobLocation>, feeder: bool) -> State {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return State::default() };
    let nodes = doc.root_element().descendants();
    let adf = nodes.clone().find(|n| n.tag_name().name() == "AdfState").and_then(|n| n.text()).unwrap_or("");
    let mut state = State { empty: feeder && adf == "ScannerAdfEmpty", loaded: feeder && adf == "ScannerAdfLoaded", ..State::default() };
    if feeder
        && (adf.contains("Jam")
            || adf.contains("DoorOpen")
            || adf.contains("CoverOpen")
            || matches!(
                adf,
                "ScannerAdfHatchOpen"
                    | "ScannerAdfMispick"
                    | "ScannerAdfMultipickDetected"
                    | "ScannerAdfDuplexPageTooShort"
                    | "ScannerAdfDuplexPageTooLong"
                    | "ScannerAdfInputTrayFailed"
                    | "ScannerAdfInputTrayOverloaded"
            ))
    {
        // The Mopria eSCL AdfState values name the fault; a caller can act on these three.
        let kind = if adf.contains("Jam") || adf == "ScannerAdfMispick" {
            ErrorKind::PaperJam
        } else if adf == "ScannerAdfMultipickDetected" {
            ErrorKind::DoubleFeed
        } else if adf.contains("Open") {
            ErrorKind::CoverOpen
        } else {
            ErrorKind::Other
        };
        state.problem = Some(ScanError::new(kind, format!("The feeder needs attention ({adf}).")));
    }
    if let Some(job) = job {
        for info in nodes.filter(|n| n.tag_name().name() == "JobInfo") {
            let value = |name: &str| info.children().find(|n| n.tag_name().name() == name).and_then(|n| n.text());
            if !value("JobUri").is_some_and(|u| {
                resolve_job_uri(&job.service, u).is_ok_and(|v| {
                    v == job.endpoint
                        || v == job.reported
                        || (matches!(v.scheme(), "http" | "https")
                            && v.username().is_empty()
                            && v.password().is_none()
                            && (v.path() == job.endpoint.path()
                                || job
                                    .endpoint
                                    .path()
                                    .rsplit_once("/ScanJobs/")
                                    .is_some_and(|(_, id)| v.path().strip_prefix("/ScanJobs/") == Some(id)))
                            && v.query().is_none()
                            && v.fragment().is_none())
                })
            }) {
                continue;
            }
            state.images = value("ImagesCompleted").and_then(|v| v.trim().parse().ok());
            match value("JobState") {
                Some("Completed") => state.completed = true,
                Some("Processing" | "Pending") => state.processing = true,
                Some("Aborted") if state.problem.is_some() => {}
                // A cancelled job is still a cancelled one, and the feeder's fault is still said.
                Some("Canceled") if state.problem.is_some() => {
                    let fault = state.problem.take().map(|problem| problem.message().to_owned()).unwrap_or_default();
                    state.problem = Some(ScanError::new(ErrorKind::Cancelled, format!("{fault} The scanner reported that the job was Canceled.")));
                }
                Some(s @ ("Canceled" | "Aborted")) => {
                    let kind = if s == "Canceled" { ErrorKind::Cancelled } else { ErrorKind::Other };
                    state.problem = Some(ScanError::new(kind, format!("The scanner reported that the job was {s}.")));
                }
                _ => {}
            }
        }
    }
    state
}

/// Who ends a document request's header phase at the retry window's edge: its answer, or the watchdog that stops it
/// there. Exactly one wins, so an answer that came in time keeps its connection for the body's own budget, and a
/// request the watchdog stopped is not read.
#[derive(Default)]
struct HeaderPhase(AtomicU8);

impl HeaderPhase {
    const WAITING: u8 = 0;
    const ANSWERED: u8 = 1;
    const EXPIRED: u8 = 2;

    /// The request returned at `at`: whether it did so before `edge` and before the watchdog stopped it, so its answer
    /// may be read. A reply at or after the edge is not read even when the watchdog has not woken yet: the final
    /// check decides.
    fn answered(&self, at: Instant, edge: Instant) -> bool {
        if at >= edge {
            self.expired();
            return false;
        }
        self.0.compare_exchange(Self::WAITING, Self::ANSWERED, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }

    /// The edge passed: whether the request was still waiting, so the watchdog may shut its connection.
    fn expired(&self) -> bool {
        self.0.compare_exchange(Self::WAITING, Self::EXPIRED, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[cfg(test)]
mod transfer_tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn an_answer_in_time_is_never_cut_off_by_the_edge_watchdog() {
        // The answer came first: the watchdog, waking at the edge afterwards, leaves its connection for the body.
        let edge = Instant::now() + Duration::from_secs(60);
        let phase = HeaderPhase::default();
        assert!(phase.answered(Instant::now(), edge));
        assert!(!phase.expired(), "the watchdog would shut down a response whose body is still to be read");
        // The watchdog came first: an answer returning afterwards is not read, as its connection was shut.
        let phase = HeaderPhase::default();
        assert!(phase.expired());
        assert!(!phase.answered(Instant::now(), edge), "a reply on a connection the watchdog shut would be read");
    }

    #[test]
    fn name_lookup_and_connection_share_the_retry_windows_edge() {
        use ureq::unversioned::transport::time::Duration as Budget;
        let now = Instant::now();
        let three = NextTimeout { after: Budget::Exact(Duration::from_secs(3)), reason: ureq::Timeout::Connect, per_read: None, per_write: None };
        // The lookup took most of the window: the connection gets what is left, not a fresh three seconds.
        let capped = cap_at(three, Some(now + Duration::from_millis(200)), now).unwrap();
        assert!(*capped.after <= Duration::from_millis(200), "{capped:?}");
        // Outside a window nothing changes.
        assert_eq!(*cap_at(three, None, now).unwrap().after, Duration::from_secs(3));
        // Past the edge, no phase starts.
        assert!(cap_at(three, Some(now), now).is_err());
        // The transfer agent's resolver applies it: past the edge, even an address that needs no lookup is refused.
        let edge = Edge::default();
        edge.set(Some(now));
        let resolver = LanResolver { edge: edge.clone() };
        let uri: Uri = "http://192.168.1.5/eSCL".parse().unwrap();
        assert!(resolver.resolve(&uri, &Config::default(), three).is_err(), "a lookup started past the edge");
        // Once the request returns, the edge closes and later requests keep their own budgets.
        drop(EdgeOpen(&edge));
        assert!(resolver.resolve(&uri, &Config::default(), three).is_ok());
    }

    #[test]
    fn no_connection_starts_with_less_left_than_ureqs_least_connect_wait() {
        use ureq::unversioned::transport::time::Duration as Budget;
        let now = Instant::now();
        let three = NextTimeout { after: Budget::Exact(Duration::from_secs(3)), reason: ureq::Timeout::Connect, per_read: None, per_write: None };
        // ureq would wait its least connect time however little is left, past the edge into the final read's time.
        assert!(cap_connect_at(three, Some(now + Duration::from_millis(3)), now).is_err(), "a connection started too near the edge");
        assert!(cap_connect_at(three, Some(now + Duration::from_millis(50)), now).is_ok());
        assert!(cap_connect_at(three, None, now).is_ok());
    }

    #[test]
    fn candidate_specific_route_rejection_keeps_the_next_address_eligible() {
        let peers = ["192.168.1.8:443".parse().unwrap(), "192.168.1.9:443".parse().unwrap()];
        let start = Instant::now();
        let mut attempted = Vec::new();
        let result = connect_before(
            &peers,
            NextTimeout::default(),
            start + Duration::from_secs(1),
            || start,
            |peer, _| peer == peers[1],
            |peer, _, _| {
                attempted.push(peer);
                Ok(peer)
            },
        );
        assert_eq!(result.unwrap(), peers[1]);
        assert_eq!(attempted, [peers[1]]);
        assert!(matches!(
            connect_before(&peers, NextTimeout::default(), start + Duration::from_secs(1), || start, |_, _| false, |_, _, _| Ok(())),
            Err(ureq::Error::ConnectionFailed)
        ));
    }

    #[test]
    fn a_rejected_alternative_reserves_none_of_the_connection_time() {
        let peers = ["192.168.1.8:443".parse().unwrap(), "192.168.1.9:443".parse().unwrap()];
        let start = Instant::now();
        let end = start + Duration::from_secs(1);
        let budget = |eligible: fn(std::net::SocketAddr) -> bool| {
            let mut given = None;
            let _ = connect_before(
                &peers,
                NextTimeout::default(),
                end,
                || start,
                |peer, _| eligible(peer),
                |_, _, timeout| {
                    given = Some(*timeout.after);
                    Ok(())
                },
            );
            given.expect("the first address was tried")
        };
        // Only the first address qualifies, as when a more specific route takes the second through another interface.
        let alone = budget(|peer| peer.ip() == std::net::IpAddr::from([192, 168, 1, 8]));
        let shared = budget(|_| true);
        assert!(alone > shared, "the first address got {alone:?} with no eligible alternative, as when it shared {shared:?}");
    }

    #[test]
    fn a_slow_check_of_an_alternative_leaves_a_verified_address_half_the_time() {
        let peers: [std::net::SocketAddr; 2] = ["192.168.1.8:443".parse().unwrap(), "192.168.1.9:443".parse().unwrap()];
        let start = Instant::now();
        let end = start + Duration::from_secs(1);
        let clock = std::cell::Cell::new(start);
        let mut given = None;
        let _ = connect_before(
            &peers,
            NextTimeout::default(),
            end,
            || clock.get(),
            |peer, by| {
                // The first address verifies at once; the second's check runs until its deadline without settling.
                if peer == peers[1] {
                    clock.set(by);
                    return false;
                }
                true
            },
            |peer, _, timeout| {
                given.get_or_insert((peer, *timeout.after));
                Ok(())
            },
        );
        let (first, budget) = given.expect("an address was tried");
        assert_eq!(first, peers[0]);
        assert!(budget >= (end - start) / 2, "the verified address kept only {budget:?} after its alternative's check");
    }

    #[test]
    fn a_slow_check_of_an_alternative_that_qualifies_leaves_the_first_address_its_half() {
        let peers: [std::net::SocketAddr; 2] = ["192.168.1.8:443".parse().unwrap(), "192.168.1.9:443".parse().unwrap()];
        let start = Instant::now();
        let end = start + Duration::from_secs(1);
        let clock = std::cell::Cell::new(start);
        let mut given = None;
        let _ = connect_before(
            &peers,
            NextTimeout::default(),
            end,
            || clock.get(),
            |peer, by| {
                // The second address's check takes most of the time it may, then passes.
                if peer == peers[1] {
                    clock.set(clock.get() + by.saturating_duration_since(clock.get()) * 4 / 5);
                }
                true
            },
            |peer, _, timeout| {
                given.get_or_insert((peer, *timeout.after));
                Ok(())
            },
        );
        let (first, budget) = given.expect("an address was tried");
        assert_eq!(first, peers[0]);
        assert!(budget >= (end - start) / 2, "the first address kept only {budget:?} after its alternative's check");
    }

    #[test]
    fn retry_budget_includes_route_verification_and_leaves_time_for_tcp() {
        let start = Instant::now();
        let end = start + LEAST_CONNECT + Duration::from_millis(5);
        let peers = ["192.168.1.8:443".parse().unwrap()];
        let clock = std::cell::Cell::new(start);
        let attempt = connect_before(
            &peers,
            NextTimeout::default(),
            end,
            || clock.get(),
            |_, deadline| {
                assert!(deadline < end && deadline > start);
                clock.set(deadline);
                false
            },
            |_, _, _| Ok(()),
        );
        assert!(matches!(attempt, Err(ureq::Error::Timeout(_))));
        // The simulated verification deadline plus the reserved TCP window must
        // reconstruct the original cutoff, independently of elapsed wall time.
        assert_eq!(clock.get() + LEAST_CONNECT, end);
    }

    #[test]
    fn verification_time_is_charged_once_to_the_tcp_and_tls_budget() {
        let start = Instant::now();
        let end = start + Duration::from_millis(100);
        let clock = std::cell::Cell::new(start);
        let peers = ["192.168.1.8:443".parse().unwrap()];
        connect_before(
            &peers,
            NextTimeout::default(),
            end,
            || clock.get(),
            |_, _| {
                clock.set(start + Duration::from_millis(40));
                true
            },
            |_, began, timeout| {
                assert_eq!(began, clock.get());
                assert_eq!(began + *timeout.after, end);
                Ok(())
            },
        )
        .unwrap();
    }

    #[test]
    fn alternate_addresses_share_the_time_before_the_final_status_read() {
        let start = Instant::now();
        let addresses = [std::net::SocketAddr::from(([127, 0, 0, 1], 80)), std::net::SocketAddr::from(([127, 0, 0, 2], 80))];
        let timeout = NextTimeout {
            after: ureq::unversioned::transport::time::Duration::Exact(Duration::from_secs(3)),
            reason: ureq::Timeout::Connect,
            per_read: None,
            per_write: None,
        };
        for left in [Duration::from_millis(6), Duration::from_millis(30)] {
            let clock = std::cell::Cell::new(start);
            let end = start + Duration::from_millis(40);
            let result = connect_before(
                &addresses,
                timeout,
                end,
                || clock.get(),
                |_, _| true,
                |addr, attempt, budget| {
                    if addr == addresses[0] {
                        clock.set(end - left);
                        return Err(ureq::Error::Timeout(timeout.reason));
                    }
                    assert_eq!(attempt, clock.get(), "an earlier address was charged to this TLS handshake");
                    assert!(*budget.after <= left);
                    Ok(addr)
                },
            );
            if left < LEAST_CONNECT {
                assert!(result.is_err());
            } else {
                assert_eq!(result.unwrap(), addresses[1]);
            }
        }
    }

    #[test]
    fn an_answer_after_the_edge_is_not_read_though_the_watchdog_is_late() {
        let edge = Instant::now();
        let phase = HeaderPhase::default();
        // The watchdog has not woken yet, but the reply came back at the edge: the final check decides.
        assert!(!phase.answered(edge + Duration::from_millis(1), edge), "a reply after the deadline would be read");
        assert!(!phase.expired(), "the phase was already settled, so the watchdog has nothing to stop");
    }

    pub(super) fn accept_request(listener: &TcpListener, path: &str) -> std::net::TcpStream {
        listener.set_nonblocking(true).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                    return stream;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => panic!("waiting for {path}: {e}"),
            }
        }
    }

    /// The next request, read to its end; it must be for `path`.
    fn requested(listener: &TcpListener, path: &str) -> std::net::TcpStream {
        let stream = accept_request(listener, path);
        let mut lines = BufReader::new(&stream).lines();
        let line = lines.next().unwrap().unwrap();
        assert!(line.contains(&format!("/{path} HTTP/")), "expected {path}, got {line}");
        for line in lines {
            if line.unwrap().is_empty() {
                break;
            }
        }
        stream
    }

    /// How long after it opens a retry window of the shipped length has its edge, where only the final status read's
    /// time is left. The clock of these tests stands still between moves, so that read always has all of its time.
    fn window_edge() -> Duration {
        TransferLimits::default().retry - STATUS_READ
    }

    /// Less than one status read takes, so a read that starts with this left before the edge is cut short by it.
    const NEAR_EDGE: Duration = Duration::from_millis(1500);

    #[test]
    fn automatic_takes_the_feeder_only_when_the_scanner_says_it_holds_paper() {
        for (source, adf, expected) in [
            (Source::Auto, Some("ScannerAdfLoaded"), Ok((Source::Feeder, false))),
            (Source::Auto, Some("ScannerAdfEmpty"), Ok((Source::Glass, false))),
            (Source::Auto, None, Ok((Source::Glass, true))),
            // A jammed feeder is the scan's error, not a reason to scan the glass instead.
            (Source::Auto, Some("ScannerAdfJam"), Err(ErrorKind::PaperJam)),
            // Both sides: the feeder's two-sided scan when it holds paper, the glass when it doesn't.
            (Source::AutoDuplex, Some("ScannerAdfLoaded"), Ok((Source::Duplex, false))),
            (Source::AutoDuplex, Some("ScannerAdfEmpty"), Ok((Source::Glass, false))),
        ] {
            let settings = Settings::new(source, 300, crate::Colour::Gray, crate::Paper::Letter);
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let scanner = Scanner::new(&listener.local_addr().unwrap().to_string()).unwrap();
            let worker = std::thread::spawn(move || {
                let mut stream = accept_request(&listener, "ScannerStatus");
                for line in BufReader::new(&stream).lines() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                let body = adf.map_or_else(|| "<ScannerStatus/>".to_owned(), |a| format!("<ScannerStatus><AdfState>{a}</AdfState></ScannerStatus>"));
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            });
            let chosen = scanner.automatic_source(settings).map(|(s, note)| (s.source, note.is_some())).map_err(|e| e.kind());
            worker.join().unwrap();
            assert_eq!(chosen, expected, "{source:?}, {adf:?}");
        }
    }

    #[test]
    fn job_budget_limits_received_and_inspected_files_independently() {
        let expand: InspectPdf = |mut pdf| {
            pdf.resize(8, 0);
            Ok((pdf, 1))
        };
        let shrink: InspectPdf = |mut pdf| {
            pdf.truncate(4);
            Ok((pdf, 1))
        };
        // The last case: one document's own limit holds for what the inspector returns, with room left in the job.
        let job = || TransferLimits { job_bytes: 12, ..Default::default() };
        let document = TransferLimits { pdf_bytes: 6, ..Default::default() };
        for (inspect, requests, retained, limits) in [(expand, 2, 1, job()), (shrink, 3, 2, job()), (expand, 1, 0, document)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let scanner = Scanner::new(&listener.local_addr().unwrap().to_string()).unwrap().with_pdf_inspector(inspect);
            let job = scanner.job_location("one").unwrap();
            let worker = std::thread::spawn(move || {
                for _ in 0..requests {
                    let mut stream = accept_request(&listener, "NextDocument");
                    for line in BufReader::new(&stream).lines() {
                        if line.unwrap().is_empty() {
                            break;
                        }
                    }
                    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A").unwrap();
                }
            });
            let mut output = Acquisition::default();
            let result = scanner.receive_with_limits(&job, true, &mut output, &|| false, &|_| {}, limits);
            assert_eq!(result.unwrap_err().kind(), ErrorKind::Limit);
            assert_eq!(output.documents.len(), retained);
            worker.join().unwrap();
        }
    }

    #[test]
    fn feeder_retry_after_cannot_outlive_the_job_deadline_or_cancel() {
        for cancel in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let clock = ManualClock::new();
            let scanner = Scanner::new(&listener.local_addr().unwrap().to_string()).unwrap().with_clock(&clock);
            let job = scanner.job_location("one").unwrap();
            let worker_listener = listener.try_clone().unwrap();
            let worker = std::thread::spawn(move || {
                let status = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n<ScannerStatus/>";
                let script = [
                    ("NextDocument", "HTTP/1.1 503 Busy\r\nRetry-After: 60\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                    ("ScannerStatus", status),
                    // The window's final status read, which a cancelled transfer does not make.
                    ("ScannerStatus", status),
                ];
                for (path, response) in script.into_iter().take(if cancel { 2 } else { 3 }) {
                    requested(&worker_listener, path).write_all(response.as_bytes()).unwrap();
                }
            });
            let mut output = Acquisition::default();
            // The cancel comes once the wait for the retry has begun.
            let cancelled = || cancel && clock.moved() > Duration::ZERO;
            let result = scanner.receive_with_limits(&job, true, &mut output, &cancelled, &|_| {}, TransferLimits::default());
            if cancel {
                assert!(clock.moved() < window_edge(), "the wait went on after the cancel: {:?}", clock.moved());
            } else {
                assert_eq!(clock.moved(), window_edge(), "the 60-second wait must end at the window's edge");
            }
            worker.join().unwrap();
            let error = result.unwrap_err();
            assert!(error.message().contains(if cancel { "cancelled" } else { "in time" }), "{error}");
            listener.set_nonblocking(true).unwrap();
            assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        }
    }

    #[test]
    fn only_the_first_transfer_encoding_field_controls_framing() {
        let mut headers = ureq::http::HeaderMap::new();
        headers.append("transfer-encoding", "identity".parse().unwrap());
        headers.append("transfer-encoding", "chunked".parse().unwrap());
        assert!(!chunked_encoding(&headers));
        for (value, expected) in [("gzip, CHUNKED", true), ("notchunked", false)] {
            headers.insert("transfer-encoding", value.parse().unwrap());
            assert_eq!(chunked_encoding(&headers), expected);
        }
    }

    #[test]
    fn ambiguous_manual_route_cannot_clear_sibling_checks() {
        let base = "https://multi-test.local/custom";
        let route = |scope: &str| Scanner::new(&format!("{base}{scope}")).unwrap().endpoint_key();
        let manual = route("");
        let first = route("#mdns-link=1&mdns-ip=192.168.1.9");
        let second = route("#mdns-link=1&mdns-ip=192.168.1.10");
        let third = route("#mdns-link=2&mdns-ip=192.168.1.9");
        let held = guard::endpoint_lease(&manual).unwrap();
        let pinned = Scanner::new(&format!("{base}#mdns-link=1&mdns-ip=192.168.1.9")).unwrap().with_device_id("route-check-first");
        let caps = Capabilities::parse(&crate::tests::caps()).unwrap();
        let settings = Settings::new(Source::Duplex, 300, crate::Colour::Gray, crate::Paper::Letter);
        assert!(pinned.acquire(&caps, settings, || true, |_| {}).is_err_and(|e| e.kind() == ErrorKind::Busy));
        assert!(guard::endpoint_lease(&first).is_err_and(|e| e.kind() == ErrorKind::Busy));
        drop(held);
        let mut a = guard::endpoint_lease(&first).unwrap();
        let sibling = Scanner::new(&format!("{base}#mdns-link=1&mdns-ip=192.168.1.10")).unwrap().with_device_id("route-check-second");
        assert!(sibling.acquire(&caps, settings, || true, |_| {}).is_err_and(|e| e.kind() == ErrorKind::Cancelled));
        let mut b = guard::endpoint_lease(&second).unwrap();
        assert!(guard::endpoint_lease(&third).is_ok());
        assert!(guard::endpoint_lease(&route("#mdns-link=1")).is_err());
        let ca = DeviceCheck::pending();
        let cb = DeviceCheck::pending();
        a.submitting(&ca);
        b.submitting(&cb);
        drop((a, b));
        assert!(guard::endpoint_lease(&manual).is_err_and(|e| e.check_before_retry().is_none()));
        let ea = guard::endpoint_lease(&first).err().unwrap();
        ea.check_before_retry().unwrap().confirm_idle();
        assert!(!ca.required() && cb.required());
        assert!(guard::endpoint_lease(&second).is_err_and(|e| e.check_before_retry() == Some(&cb)));
    }

    #[test]
    fn discovered_hostname_restricts_capabilities_and_submission_but_direct_loopback_still_works() {
        let allowed = "192.168.1.9:8443".parse().unwrap();
        let other = "192.168.1.10:8443".parse().unwrap();
        let local = "127.0.0.1:8443".parse().unwrap();
        let direct = Scanner::new("127.0.0.1:8443").unwrap();
        assert!(LanResolver { edge: direct.edge }.select(&[local]).is_ok());
        for scope in ["mdns-link=1&mdns-ip=192.168.1.9", "mdns-link=1"] {
            let scanner = Scanner::new(&format!("https://desk.local:8443/custom#{scope}")).unwrap();
            let manual = Scanner::new("https://desk.local:8443/custom").unwrap();
            assert_eq!(scanner.device_key(), manual.device_key());
            for client in [&scanner, &scanner.for_job(), &scanner.for_job().for_job()] {
                let resolver = LanResolver { edge: client.edge.clone() };
                for blocked in [local, "[::1]:8443".parse().unwrap(), "[::ffff:127.0.0.1]:8443".parse().unwrap()] {
                    assert!(resolver.select(&[blocked]).is_err(), "{scope}: {blocked}");
                }
                if scope.contains("mdns-ip") {
                    assert!(resolver.select(&[other]).is_err());
                    assert_eq!(&resolver.select(&[local, other, allowed]).unwrap()[..], &[allowed]);
                }
                assert_eq!(client.endpoint("ScannerCapabilities").unwrap().as_str(), "https://desk.local:8443/custom/ScannerCapabilities");
                assert_eq!(client.job_location("one").unwrap().endpoint.as_str(), "https://desk.local:8443/custom/ScanJobs/one");
            }
        }
        for invalid in [
            "mdns-link=1&mdns-ip=127.0.0.1",
            "mdns-link=1&mdns-ip=::1",
            "mdns-link=1&mdns-ip=192.0.2.1",
            "mdns-ip=192.168.1.9",
            "mdns-link=0",
            "other",
        ] {
            assert!(Scanner::new(&format!("https://desk.local/#{invalid}")).is_err());
        }
    }

    #[test]
    fn a_route_pinned_to_an_advertised_address_connects_to_it_whatever_a_lookup_of_the_name_would_return() {
        let timeout = || NextTimeout {
            after: ureq::unversioned::transport::time::Duration::Exact(Duration::from_secs(1)),
            reason: ureq::Timeout::Resolve,
            per_read: None,
            per_write: None,
        };
        for (address, expected) in [("https://desk.local:8443/custom", "192.168.1.9:8443"), ("https://desk.local/custom", "192.168.1.9:443")] {
            let scanner = Scanner::new(&format!("{address}#mdns-link=1&mdns-ip=192.168.1.9")).unwrap();
            let resolver = LanResolver { edge: scanner.edge.clone() };
            LOOKUPS.set(0);
            let addresses = resolver.resolve(&address.parse().unwrap(), scanner.agent.config(), timeout());
            assert_eq!(addresses.ok().as_deref(), Some(&[expected.parse().unwrap()][..]), "{address}");
            assert_eq!(LOOKUPS.get(), 0, "the name was looked up, and the lookup may return another of the host's addresses");
        }
    }

    #[test]
    fn cleanup_reconnects_to_the_peer_that_accepted_the_job() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let peer = listener.local_addr().unwrap();
        let transfer = Scanner::new(&format!("http://localhost:{}", peer.port())).unwrap().for_job();
        let control = transfer.for_job();
        let worker = std::thread::spawn(move || {
            for (method, response) in [("POST", "201 Created\r\nLocation: /eSCL/ScanJobs/one"), ("DELETE", "204 No Content")] {
                let mut stream = accept_request(&listener, method);
                let mut lines = BufReader::new(&stream).lines();
                assert!(lines.next().unwrap().unwrap().starts_with(method));
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                write!(stream, "HTTP/1.1 {response}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            }
        });
        let job = transfer.create_job("", true, &DeviceCheck::pending()).unwrap();
        transfer.agent.clone().shutdown();
        assert_eq!(control.edge.peer.get(), Some(&peer));
        // Model a new lookup that would connect elsewhere. The control resolver must use the original socket.
        let timeout = NextTimeout {
            after: ureq::unversioned::transport::time::Duration::Exact(Duration::from_secs(1)),
            reason: ureq::Timeout::Resolve,
            per_read: None,
            per_write: None,
        };
        let resolver = LanResolver { edge: control.edge.clone() };
        let addresses = resolver.resolve(&"http://127.0.0.2/eSCL".parse().unwrap(), control.agent.config(), timeout).unwrap();
        assert_eq!(&addresses[..], &[peer]);
        assert!(control.release(&job.endpoint));
        worker.join().unwrap();
    }

    #[test]
    fn capability_peer_is_not_retained_after_an_invalid_reply() {
        let (scanner, finish) = crate::tests::failed_capability_fixture();
        let named = Scanner::new(&format!("http://localhost:{}", scanner.base.port().unwrap())).unwrap();
        LOOKUPS.set(0);
        assert!(named.capabilities().is_err());
        assert!(named.capabilities().is_ok());
        finish();
        assert_eq!(LOOKUPS.get(), 2, "the first failed query pinned its peer");
    }

    #[test]
    fn capability_peer_survives_confirmation_and_client_recreation() {
        for recreate in [false, true] {
            let (scanner, settings, finish) = crate::tests::capability_fixture();
            let url = format!("http://localhost:{}", scanner.base.port().unwrap());
            let selected = Scanner::new(&url).unwrap();
            LOOKUPS.set(0);
            let caps = selected.capabilities().unwrap();
            let confirmed = if recreate { Scanner::new(&url).unwrap() } else { selected };
            let scan = confirmed.acquire(&caps, settings, || false, |_| {}).unwrap();
            finish();
            assert_eq!(scan.documents, [b"%PDF-scan"]);
            assert_eq!(LOOKUPS.get(), 1, "submission resolved the confirmed scanner again");
        }
    }

    #[test]
    fn capability_peer_conflicts_require_reconfirmation() {
        let scanner = Scanner::new("http://desk.local").unwrap();
        let mut caps =
            Capabilities::parse(&crate::tests::caps()).unwrap().served_by_peer(scanner.base.as_str(), Some("192.168.1.8:80".parse().unwrap()));
        let other = "192.168.1.9:80".parse().unwrap();
        scanner.edge.peer.set(other).unwrap();
        assert!(scanner.for_acquisition(&caps).is_err_and(|e| e.kind() == ErrorKind::Address));
        caps.include(&caps.clone().served_by_peer(scanner.base.as_str(), Some(other)));
        assert!(caps.peer_for(scanner.base.as_str()).is_err());
    }

    #[test]
    fn automatic_jobs_resolve_a_manual_hostname_once_across_feeder_release_and_glass() {
        let (scanner, caps, settings, finish) = crate::tests::held_feeder_then_glass(false);
        // The fixture's clock ends the held feeder request, so the named scanner waits on it too.
        let named = Scanner::new(&format!("http://localhost:{}", scanner.base.port().unwrap())).unwrap();
        let named = named.with_edge(Edge { clock: scanner.edge.clock.clone(), ..Edge::default() });
        // The server closes connections after each reply. Another lookup could choose a different scanner.
        LOOKUPS.set(0);
        let scan = named.acquire_inner(&caps, settings, &|| false, &|_| {}, None, TransferLimits::default()).unwrap();
        finish();
        assert_eq!(scan.source, Source::Glass);
        assert_eq!(scan.documents, [b"%PDF-glass"]);
        assert_eq!(LOOKUPS.get(), 1);
    }

    #[test]
    fn a_first_header_timeout_can_confirm_an_empty_feeder() {
        let (scanner, caps, settings, finish) = crate::tests::held_feeder_then_glass(false);
        let scan = scanner.acquire_inner(&caps, settings, &|| false, &|_| {}, None, TransferLimits::default()).unwrap();
        finish();
        assert_eq!(scan.source, Source::Glass);
        assert_eq!(scan.documents, [b"%PDF-glass"]);
    }

    #[test]
    fn the_glass_job_can_start_after_the_feeder_watchdog_closed_its_agent() {
        let (scanner, caps, settings, finish) = crate::tests::held_feeder_then_glass(true);
        let scan = scanner.acquire_inner(&caps, settings, &|| false, &|_| {}, None, TransferLimits::default()).expect("a fresh glass job");
        finish();
        assert_eq!(scan.source, Source::Glass);
        assert_eq!(scan.documents, [b"%PDF-glass"]);
    }

    #[test]
    fn inspection_failure_is_preserved_alongside_a_concurrent_jam() {
        let fault = ScanError::new(ErrorKind::PaperJam, "Paper jam.");
        for (error, rejected) in [(ScanError::from("Inspection failed."), true), (ScanError::cancelled(), false)] {
            let (result, cleanup) = transfer_outcome(Err(error), None, Some((fault.clone(), true)), false);
            let mut scan = Acquisition::default();
            scan.documents.push(b"%PDF-kept".to_vec());
            let scan = concluded(scan, result, cleanup.unwrap(), None).unwrap();
            assert_eq!(scan.documents, [b"%PDF-kept"]);
            let warning = scan.warning.unwrap();
            assert!(warning.contains("Paper jam."));
            assert_eq!(warning.contains("Inspection failed."), rejected);
            assert!(!warning.contains("cancelled"));
        }
    }

    #[test]
    fn cancellation_cleanup_keeps_a_concurrent_scanner_fault() {
        let (result, cleanup) = transfer_outcome(Err("socket closed".into()), Some(true), Some(("paper jam".into(), true)), true);
        let error = result.unwrap_err();
        assert_eq!(cleanup, Some(true));
        assert_eq!(error.kind(), ErrorKind::Cancelled);
        assert!(error.message().contains("paper jam") && error.message().contains(ScanError::cancelled().message()));
    }

    #[test]
    fn a_cancel_the_scanner_reported_keeps_the_rejected_document_it_arrived_with() {
        // The scanner's status says the job was cancelled while a document's inspection fails, and the caller cancelled.
        let reported = ScanError::new(ErrorKind::Cancelled, "The scanner reported that the job was Canceled.");
        let (result, _) = transfer_outcome(Err("Inspection failed.".into()), None, Some((reported, true)), true);
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
        assert!(error.message().contains("Inspection failed."), "the cancel replaced the document's own failure: {error}");
    }

    #[test]
    fn a_transport_timeout_can_exhaust_the_retry_window_before_the_clock_ticks() {
        let now = Instant::now();
        let timed_out = |_: Duration, timeout: &mut bool| {
            *timeout = true;
            None
        };
        assert!(retry_status(now + STATUS_READ / 2, || now, timed_out).is_none());
        assert!(retry_status(now + STATUS_READ * 2, || now, timed_out).is_some());
        assert!(retry_status(now + STATUS_READ / 2, || now, |_, _| None).is_some());
    }

    #[test]
    fn an_unexpected_answer_inside_the_retry_window_is_explained_within_its_time() {
        // The feeder asks to be retried, which opens the window; the retry fails near the window's edge with a 500, and
        // the status read that would explain it gets no answer. The final status read says the job still runs.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let clock = ManualClock::new();
        let scanner = Scanner::new(&listener.local_addr().unwrap().to_string()).unwrap().with_clock(&clock);
        let job = scanner.job_location("one").unwrap();
        let moved = clock.clone();
        let server = std::thread::spawn(move || {
            let xml = "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>";
            let processing = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}", xml.len());
            let busy = b"HTTP/1.1 503 Busy\r\nRetry-After: 0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            requested(&listener, "NextDocument").write_all(busy).unwrap();
            requested(&listener, "ScannerStatus").write_all(processing.as_bytes()).unwrap();
            let mut retry = requested(&listener, "NextDocument");
            moved.advance(window_edge() - NEAR_EDGE);
            retry.write_all(b"HTTP/1.1 500 Oops\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            let unanswered = requested(&listener, "ScannerStatus");
            moved.expire(Wait::Reply(ureq::Timeout::Global));
            requested(&listener, "ScannerStatus").write_all(processing.as_bytes()).unwrap();
            drop(unanswered);
        });
        let mut output = Acquisition::default();
        let error = scanner.receive_with_limits(&job, true, &mut output, &|| false, &|_| {}, TransferLimits::default()).unwrap_err();
        server.join().unwrap();
        assert_eq!(clock.moved(), window_edge(), "the diagnostic must end at the window's edge");
        // The window's own deadline decides, not an explanation that did not come.
        assert!(error.message().contains("in time"), "{error}");
    }

    #[test]
    fn an_empty_feeder_the_final_status_read_confirms_lets_an_automatic_scan_turn_to_the_glass() {
        // The feeder asks to be retried in a minute while the job processes; the window's final status read says the
        // job ended with the feeder empty. Nothing was sent, and the job scanned nothing unless an earlier read said so.
        for earlier in [0, 1] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let clock = ManualClock::new();
            let scanner = Scanner::new(&listener.local_addr().unwrap().to_string()).unwrap().with_clock(&clock);
            let job = scanner.job_location("one").unwrap();
            let worker = std::thread::spawn(move || {
                let processing = format!(
                    "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState><ImagesCompleted>{earlier}</ImagesCompleted></JobInfo></ScannerStatus>"
                );
                let ended = "<ScannerStatus><AdfState>ScannerAdfEmpty</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState><ImagesCompleted>0</ImagesCompleted></JobInfo></ScannerStatus>";
                for (path, response) in [
                    ("NextDocument", "HTTP/1.1 503 Busy\r\nRetry-After: 60\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()),
                    ("ScannerStatus", format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{processing}", processing.len())),
                    ("ScannerStatus", format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ended}", ended.len())),
                ] {
                    let mut stream = accept_request(&listener, path);
                    let mut lines = BufReader::new(&stream).lines();
                    assert!(lines.next().unwrap().unwrap().contains(path));
                    for line in lines {
                        if line.unwrap().is_empty() {
                            break;
                        }
                    }
                    stream.write_all(response.as_bytes()).unwrap();
                }
            });
            let mut output = Acquisition::default();
            let result = scanner.receive_with_limits(&job, true, &mut output, &|| false, &|_| {}, TransferLimits::default());
            assert_eq!(clock.moved(), window_edge(), "the wait for the retry must leave the final status read its time");
            worker.join().unwrap();
            let kind = result.err().map(|e| e.kind());
            // A job an earlier read said had scanned a page found paper, whatever the tray reads at the end.
            assert_eq!(kind == Some(ErrorKind::FeederEmpty), earlier == 0, "earlier images {earlier}: {kind:?}");
            assert!(kind.is_some(), "nothing arrived, so the transfer cannot succeed");
        }
    }

    #[test]
    fn a_long_retry_after_still_leaves_the_final_status_read_its_time() {
        // A two-page PDF arrives, then the feeder asks to be retried in a minute while the job is still processing.
        // The scanner, known to count pages, confirms the job only in the window's final status read, which needs the
        // time kept for it. A scanner known to count documents confirms its one PDF there with no PDF inspector.
        for (unit, inspect, images) in [(ImageCount::Pages, true, 2), (ImageCount::Documents, false, 1)] {
            confirmed_by_the_final_status_read(unit, inspect, images);
        }
    }

    fn confirmed_by_the_final_status_read(unit: ImageCount, inspect: bool, images: u32) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let options = ScannerOptions { image_count: unit, ..ScannerOptions::default() };
        let scanner = Scanner::with_options(&listener.local_addr().unwrap().to_string(), &options).unwrap();
        let clock = ManualClock::new();
        let scanner = if inspect { scanner.with_pdf_inspector(|doc| Ok((doc, 2))) } else { scanner }.with_clock(&clock);
        let job = scanner.job_location("one").unwrap();
        let worker_listener = listener.try_clone().unwrap();
        let worker = std::thread::spawn(move || {
            let processing = "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>";
            let completed = format!(
                "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState><ImagesCompleted>{images}</ImagesCompleted></JobInfo></ScannerStatus>"
            );
            for (path, response) in [
                ("NextDocument", "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A".to_owned()),
                ("NextDocument", "HTTP/1.1 503 Busy\r\nRetry-After: 60\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()),
                ("ScannerStatus", format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{processing}", processing.len())),
                ("ScannerStatus", format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{completed}", completed.len())),
            ] {
                let mut stream = accept_request(&worker_listener, path);
                let mut lines = BufReader::new(&stream).lines();
                assert!(lines.next().unwrap().unwrap().contains(path));
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        let mut output = Acquisition::default();
        let result = scanner.receive_with_limits(&job, true, &mut output, &|| false, &|_| {}, TransferLimits::default());
        assert_eq!(clock.moved(), window_edge(), "the wait for the retry must leave the final status read its time");
        worker.join().unwrap();
        assert_eq!(output.documents, [b"%PDF-A"]);
        result.unwrap_or_else(|e| panic!("the final status read confirms what arrived ({unit:?}, inspected {inspect}): {e}"));
    }

    #[test]
    fn a_slow_status_read_cannot_outlive_the_retry_window() {
        // Observe the actual request budget, including the timeout applied by read_xml. The first
        // diagnostic precedes the retry window. The next one must fit inside it.
        #[derive(Debug)]
        struct StatusBudgets(mpsc::Sender<Option<Duration>>);

        impl Resolver for StatusBudgets {
            fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
                if uri.path().ends_with("/ScannerStatus") {
                    self.0.send(config.timeouts().global).unwrap();
                }
                LanResolver::default().resolve(uri, config, timeout)
            }
        }

        // One two-page PDF arrives, then the feeder answers 503 and the retry window opens. It answers 503 again near
        // the window's edge, and from then on the scanner says the job is complete only after the window has ended. A
        // status read held past the window would take that late answer as success; one that ends with it reports a
        // timeout.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let options = ScannerOptions { image_count: ImageCount::Pages, ..ScannerOptions::default() };
        let clock = ManualClock::new();
        let scanner = Scanner::with_options(&listener.local_addr().unwrap().to_string(), &options).unwrap();
        let mut scanner = scanner.with_pdf_inspector(|doc| Ok((doc, 2))).with_clock(&clock);
        let (observe, budgets) = mpsc::channel();
        let connector = EdgeConnector { inner: DefaultConnector::default(), edge: scanner.edge.clone() };
        scanner.agent = Agent::with_parts(scanner.agent.config().clone(), connector, StatusBudgets(observe));
        let job = scanner.job_location("one").unwrap();
        let (stop, stopped) = mpsc::channel::<()>();
        let moved = clock.clone();
        let worker = std::thread::spawn(move || {
            let mut documents = 0;
            let mut statuses = 0;
            let mut late = Vec::new();
            while stopped.try_recv() == Err(mpsc::TryRecvError::Empty) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let is_status = line.contains("/ScannerStatus ");
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap() == 0 || header.trim().is_empty() {
                        break;
                    }
                }
                if !is_status && documents == 0 {
                    documents += 1;
                    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A").unwrap();
                } else if !is_status {
                    if statuses == 1 {
                        moved.advance(window_edge() - NEAR_EDGE);
                    }
                    stream.write_all(b"HTTP/1.1 503 Busy\r\nRetry-After: 0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                } else if statuses == 0 {
                    statuses += 1;
                    let xml = "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>";
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}", xml.len()).unwrap();
                } else {
                    // Keep accepting the final check, but withhold completion until the caller returns.
                    late.push(stream);
                    moved.expire(Wait::Reply(ureq::Timeout::Global));
                }
            }
            assert_eq!(late.len(), 2, "one status read inside the window and the final one were withheld");
            for mut stream in late {
                let xml = "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState><ImagesCompleted>2</ImagesCompleted></JobInfo></ScannerStatus>";
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}", xml.len());
            }
        });
        let mut output = Acquisition::default();
        let result = scanner.receive_with_limits(&job, true, &mut output, &|| false, &|_| {}, TransferLimits::default());
        // A worker that ended has panicked, which its join says.
        let _ = stop.send(());
        worker.join().unwrap();
        let reads: Vec<_> = budgets.try_iter().collect();
        assert_eq!(reads, [Some(STATUS_READ), Some(NEAR_EDGE)], "the read inside the window must end at the window's edge");
        assert_eq!(clock.moved(), TransferLimits::default().retry, "the final status read must end with the retry window");
        assert_eq!(output.documents, [b"%PDF-A"]);
        let error = result.expect_err("a completion confirmed only after the retry window was taken as success");
        assert!(error.message().contains("in time"), "{error}");
    }

    #[test]
    fn completion_at_the_deadline_cannot_confirm_a_retained_pdf() {
        let options = ScannerOptions { image_count: ImageCount::Pages, ..ScannerOptions::default() };
        let scanner = Scanner::with_options("127.0.0.1:9", &options).unwrap();
        let start = Instant::now();
        let remaining = STATUS_READ / 4;
        let end = start + remaining;
        let verdict = |ready| {
            let clock = std::cell::Cell::new(start);
            let read = |budget| {
                assert_eq!(budget, remaining);
                clock.set(ready);
                Some(State { completed: true, images: Some(2), ..State::default() })
            };
            scanner.final_verdict(end, (2, 1), &std::cell::Cell::new(0), read, || clock.get())
        };
        assert_eq!(verdict(start).unwrap(), Some(2));
        assert!(verdict(end).is_err());
        assert!(retry_status(end, || end, |_, _| panic!("started an expired read")).is_none());
    }

    #[test]
    fn retry_after_accepts_seconds_and_dates() {
        assert_eq!(retry_after("2"), Some(Duration::from_secs(2)));
        assert_eq!(retry_after("Sun, 06 Nov 1994 08:49:37 GMT"), Some(Duration::ZERO));
        assert!(retry_after("-1").is_none() && retry_after("later").is_none());
    }

    #[test]
    fn header_timeout_checks_job_and_retry_has_its_own_body_budget() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let clock = ManualClock::new();
        let scanner = Scanner::new(&listener.local_addr().unwrap().to_string()).unwrap().with_clock(&clock);
        let job = scanner.job_location("one").unwrap();
        let alias = scanner.job_location("https://alias.local/eSCL/ScanJobs/one").unwrap();
        assert_eq!(alias.endpoint, job.endpoint);
        assert!(read_status("<ScannerStatus><JobInfo><JobUri>https://alias.local/eSCL/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>", Some(&alias), true).processing);
        let literal = scanner.job_location("/eSCL/ScanJobs/device:one").unwrap();
        assert_eq!(literal.endpoint.origin(), scanner.base.origin());
        assert_eq!(literal.endpoint.path(), "/eSCL/ScanJobs/device:one");
        assert!(scanner.job_location("https://alias.local/elsewhere/one").is_err());
        let server = std::thread::spawn(move || {
            let mut held = None;
            for (path, response) in [
                ("NextDocument", "hold"),
                ("ScannerStatus", "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Processing</JobState></JobInfo></ScannerStatus>"),
                ("NextDocument", "slow"),
                ("NextDocument", "gone"),
                ("ScannerStatus", "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>"),
            ] {
                let mut stream = accept_request(&listener, path);
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.contains(&format!("/{path} HTTP/")));
                for line in reader.lines() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                match response {
                    "hold" => {
                        held = Some(stream);
                        clock.expire(Wait::Reply(ureq::Timeout::RecvResponse));
                    }
                    "slow" => {
                        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n").unwrap();
                        // The whole retry window passes while the client waits for the body.
                        clock.wait_started(Wait::Reply(ureq::Timeout::RecvBody));
                        clock.advance(TransferLimits::default().retry);
                        stream.write_all(b"%PDF-B").unwrap();
                    }
                    "gone" => stream.write_all(b"HTTP/1.1 410 Gone\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap(),
                    xml => write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}", xml.len()).unwrap(),
                }
            }
            drop(held);
        });
        let mut output = Acquisition { documents: vec![b"%PDF-A".to_vec()], ..Acquisition::default() };
        let limits = TransferLimits { pdf_bytes: 6, ..TransferLimits::default() };
        let result = scanner.receive_with_limits(&job, true, &mut output, &|| false, &|_| {}, limits);
        server.join().unwrap();
        result.unwrap();
        assert_eq!(output.documents, [b"%PDF-A", b"%PDF-B"]);
    }

    #[test]
    fn a_private_ca_applies_only_to_https_addresses() {
        let options = ScannerOptions { ca_certificate_pem: Some(b"not a certificate".to_vec()), ..ScannerOptions::default() };
        assert!(Scanner::with_options("https://192.168.1.12", &options).is_err(), "an unreadable CA was ignored for https");
        assert!(Scanner::with_options("http://192.168.1.12", &options).is_ok(), "a CA was required for http");
    }

    #[test]
    fn aborted_preserves_the_feeder_fault() {
        let job = Scanner::new("scanner.local").unwrap().job_location("one").unwrap();
        let xml = "<ScannerStatus><AdfState>ScannerAdfJam</AdfState><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Aborted</JobState></JobInfo></ScannerStatus>";
        assert_eq!(read_status(xml, Some(&job), true).problem.unwrap().kind(), ErrorKind::PaperJam);
        assert!(read_status(xml, Some(&job), false).problem.unwrap().message().contains("Aborted"));
        let cancelled = read_status(&xml.replace("Aborted", "Canceled"), Some(&job), true).problem.unwrap();
        assert_eq!(cancelled.kind(), ErrorKind::Cancelled);
        assert!(cancelled.message().contains("ScannerAdfJam"), "a cancelled job lost the feeder's fault: {cancelled}");
    }

    #[test]
    fn service_relative_status_identifies_only_the_created_job() {
        let scanner = Scanner::new("http://scanner.local/custom/scan").unwrap();
        let job = scanner.job_location("ScanJobs/one").unwrap();
        for (uri, completed) in [("ScanJobs/one", true), ("one", true), ("ScanJobs/two", false)] {
            let xml = format!("<ScannerStatus><JobInfo><JobUri>{uri}</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>");
            assert_eq!(read_status(&xml, Some(&job), true).completed, completed, "{uri}");
        }
    }

    #[test]
    fn hatch_open_and_short_job_uri_refer_to_the_correct_job() {
        let ipv6 = Scanner::new("fd00::8").unwrap();
        assert_eq!(ipv6.base.host_str(), Some("[fd00::8]"));
        let local = Scanner::new("192.168.1.12").unwrap().job_location("one").unwrap();
        let alias =
            "<ScannerStatus><JobInfo><JobUri>http://office.local/eSCL/ScanJobs/one</JobUri><JobState>Completed</JobState></JobInfo></ScannerStatus>";
        assert!(read_status(alias, Some(&local), true).completed);
        assert!(read_status(&alias.replace("/eSCL/ScanJobs/", "/ScanJobs/"), Some(&local), true).completed);
        assert!(!read_status(&alias.replace("ScanJobs/one", "ScanJobs/two"), Some(&local), true).completed);
        let job = Scanner::new("http://scanner.local/custom").unwrap().job_location("one").unwrap();
        let xml = "<ScannerStatus><AdfState>ScannerAdfHatchOpen</AdfState><JobInfo><JobUri>/ScanJobs/two</JobUri><ImagesCompleted>77</ImagesCompleted></JobInfo><JobInfo><JobUri>/ScanJobs/one</JobUri><ImagesCompleted>2</ImagesCompleted></JobInfo></ScannerStatus>";
        let status = read_status(xml, Some(&job), true);
        assert_eq!(status.images, Some(2));
        assert_eq!(status.problem.unwrap().kind(), ErrorKind::CoverOpen);
        for fault in ["Mispick", "MultipickDetected", "DuplexPageTooShort", "DuplexPageTooLong", "InputTrayFailed", "InputTrayOverloaded"] {
            let xml = xml.replace("HatchOpen", fault);
            let problem = read_status(&xml, None, true).problem.unwrap();
            assert!(problem.message().contains(fault));
            let kind = match fault {
                "Mispick" => ErrorKind::PaperJam,
                "MultipickDetected" => ErrorKind::DoubleFeed,
                _ => ErrorKind::Other,
            };
            assert_eq!(problem.kind(), kind, "{fault}");
            assert!(read_status(&xml, None, false).problem.is_none());
        }
    }

    #[test]
    fn a_header_timeout_needs_confirmation_of_every_received_page() {
        // One PDF of two pages. A count of 1 can only be documents and confirms it. A count of 2 confirms it from a
        // scanner known to count pages; with the unit unknown it may be two documents, one missing, so it does not.
        // A scanner known to count documents is checked without a PDF inspector too.
        for (images, unit, inspect, complete) in [
            (Some(2), ImageCount::Pages, true, true),
            (Some(2), ImageCount::Unknown, true, false),
            (Some(1), ImageCount::Unknown, true, true),
            (Some(3), ImageCount::Unknown, true, false),
            (None, ImageCount::Unknown, true, false),
            (Some(1), ImageCount::Documents, false, true),
            (Some(2), ImageCount::Documents, false, false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let options = ScannerOptions { image_count: unit, ..ScannerOptions::default() };
            let scan = Scanner::with_options(&listener.local_addr().unwrap().to_string(), &options).unwrap();
            let clock = ManualClock::new();
            let scan = if inspect { scan.with_pdf_inspector(|doc| Ok((doc, 2))) } else { scan }.with_clock(&clock);
            let job = scan.job_location("one").unwrap();
            let worker = std::thread::spawn(move || {
                let mut held = None;
                for path in ["page", "wait", "status"] {
                    let mut s = accept_request(&listener, path);
                    let mut reader = BufReader::new(&s);
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    assert!(line.contains(if path == "status" { "/ScannerStatus " } else { "/NextDocument " }), "expected {path}, got {line}");
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                            break;
                        }
                    }
                    match path {
                        "page" => s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A").unwrap(),
                        "wait" => {
                            held = Some(s);
                            clock.expire(Wait::Reply(ureq::Timeout::RecvResponse));
                        }
                        _ => {
                            let count = images.map(|v| format!("<ImagesCompleted>{v}</ImagesCompleted>")).unwrap_or_default();
                            let xml = format!(
                                "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState>{count}</JobInfo></ScannerStatus>"
                            );
                            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}", xml.len()).unwrap();
                        }
                    }
                }
                drop(held);
            });
            let mut output = Acquisition::default();
            let result = scan.receive_with_limits(&job, true, &mut output, &|| false, &|_| {}, TransferLimits::default());
            worker.join().unwrap();
            assert_eq!(result.is_ok(), complete, "ImagesCompleted {images:?} in {unit:?}, inspected {inspect}: {result:?}");
            assert_eq!(output.documents, [b"%PDF-A"]);
        }
    }

    #[test]
    fn a_count_read_while_processing_does_not_confirm_a_finished_job() {
        // The scanner is busy at first and says it has scanned one image so far; one PDF then arrives, the next request
        // times out, and the finished job's status gives no count. Only a finished job's count confirms what arrived,
        // so the PDF is kept with the timeout's warning.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let options = ScannerOptions { image_count: ImageCount::Documents, ..ScannerOptions::default() };
        let clock = ManualClock::new();
        let scan = Scanner::with_options(&listener.local_addr().unwrap().to_string(), &options).unwrap().with_clock(&clock);
        let job = scan.job_location("one").unwrap();
        let worker = std::thread::spawn(move || {
            let mut held = None;
            for path in ["busy", "processing", "page", "wait", "finished"] {
                let mut s = accept_request(&listener, path);
                let mut reader = BufReader::new(&s);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let status = matches!(path, "processing" | "finished");
                assert!(line.contains(if status { "/ScannerStatus " } else { "/NextDocument " }), "expected {path}, got {line}");
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                        break;
                    }
                }
                let job = |state: &str| {
                    let xml = format!("<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri>{state}</JobInfo></ScannerStatus>");
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}", xml.len())
                };
                match path {
                    "busy" => s.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap(),
                    "processing" => s.write_all(job("<JobState>Processing</JobState><ImagesCompleted>1</ImagesCompleted>").as_bytes()).unwrap(),
                    "page" => s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A").unwrap(),
                    "wait" => {
                        held = Some(s);
                        clock.expire(Wait::Reply(ureq::Timeout::RecvResponse));
                    }
                    _ => s.write_all(job("<JobState>Completed</JobState>").as_bytes()).unwrap(),
                }
            }
            drop(held);
        });
        let mut output = Acquisition::default();
        let result = scan.receive_with_limits(&job, true, &mut output, &|| false, &|_| {}, TransferLimits::default());
        worker.join().unwrap();
        assert!(result.as_ref().is_err_and(|e| e.message().contains("Verify the received pages")), "{result:?}");
        assert_eq!(output.documents, [b"%PDF-A"]);
    }

    /// A transfer whose scanner is busy at first and says `earlier` images are scanned so far; `pdfs` PDFs then arrive
    /// (each of `pages` pages to the inspector, when there is one), and the next request ends the job: a 404 (`gone`),
    /// no reply in time (`wait`), an HTTP 500 (`fail`), or a 404 to a glass scan whose last status gives no job state
    /// (`glass`). The last status gives `finished` as its count. The transfer's result is then checked against the earlier
    /// count, as `acquire` does once every status read is in.
    fn heard_then_finished(
        earlier: u32,
        pdfs: usize,
        end: &'static str,
        finished: Option<u32>,
        unit: ImageCount,
        pages: Option<usize>,
    ) -> (Result<(), ScanError>, Acquisition) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let options = ScannerOptions { image_count: unit, ..ScannerOptions::default() };
        let scan = Scanner::with_options(&listener.local_addr().unwrap().to_string(), &options).unwrap();
        let scan = match pages {
            Some(1) => scan.with_pdf_inspector(|doc| Ok((doc, 1))),
            Some(2) => scan.with_pdf_inspector(|doc| Ok((doc, 2))),
            Some(other) => panic!("no inspector for {other} pages"),
            None => scan,
        };
        let clock = ManualClock::new();
        let scan = scan.with_clock(&clock);
        let job = scan.job_location("one").unwrap();
        let script: Vec<&'static str> =
            ["busy", "processing"].into_iter().chain(std::iter::repeat_n("page", pdfs)).chain([end, "finished"]).collect();
        let worker = std::thread::spawn(move || {
            let mut held = None;
            for path in script {
                let mut s = accept_request(&listener, path);
                let mut reader = BufReader::new(&s);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let status = matches!(path, "processing" | "finished");
                assert!(line.contains(if status { "/ScannerStatus " } else { "/NextDocument " }), "expected {path}, got {line}");
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                        break;
                    }
                }
                let job = |state: &str| {
                    let xml = format!("<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri>{state}</JobInfo></ScannerStatus>");
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}", xml.len())
                };
                let count = finished.map(|n| format!("<ImagesCompleted>{n}</ImagesCompleted>")).unwrap_or_default();
                let reply = match path {
                    "busy" => "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                    "processing" => job(&format!("<JobState>Processing</JobState><ImagesCompleted>{earlier}</ImagesCompleted>")),
                    "page" => "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A".to_owned(),
                    "gone" | "glass" => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                    "fail" => "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                    "wait" => {
                        held = Some(s);
                        clock.expire(Wait::Reply(ureq::Timeout::RecvResponse));
                        continue;
                    }
                    _ if end == "glass" => job(&count),
                    _ => job(&format!("<JobState>Completed</JobState>{count}")),
                };
                s.write_all(reply.as_bytes()).unwrap();
            }
            drop(held);
        });
        let mut output = Acquisition::default();
        let result = scan.receive_with_limits(&job, end != "glass", &mut output, &|| false, &|_| {}, TransferLimits::default());
        worker.join().unwrap();
        let result = scan.counted(result, 0, &mut output);
        assert_eq!(output.documents.len(), pdfs, "a received PDF was dropped");
        (result, output)
    }

    #[test]
    fn a_larger_count_heard_while_the_job_ran_is_said_when_the_finished_job_gives_none() {
        // The scanner said two documents were scanned so far; one PDF arrives, the next request finds no document, and
        // the finished job gives no count. The PDF is kept, with the possible shortfall said.
        let (short, _) = heard_then_finished(2, 1, "gone", None, ImageCount::Documents, None);
        assert!(short.as_ref().is_err_and(|e| e.message().contains("reported 2 scanned documents")), "a possible shortfall went unsaid: {short:?}");
        // An earlier count of one, as many as arrived, leaves the job clean.
        assert!(heard_then_finished(1, 1, "gone", None, ImageCount::Documents, None).0.is_ok());
    }

    #[test]
    fn a_finished_count_after_a_timeout_does_not_hide_a_larger_earlier_one() {
        // One PDF arrives, the next request gets no reply in time, and the finished job counts one document: that
        // confirms the PDF only when no earlier count said more.
        let (short, _) = heard_then_finished(2, 1, "wait", Some(1), ImageCount::Documents, None);
        assert!(short.as_ref().is_err_and(|e| e.message().contains("reported 2 scanned documents")), "a possible shortfall went unsaid: {short:?}");
        assert!(heard_then_finished(1, 1, "wait", Some(1), ImageCount::Documents, None).0.is_ok());
    }

    #[test]
    fn only_an_earlier_count_above_what_arrived_is_a_shortfall() {
        // The scanner said one document so far, and two PDFs arrived: more than counted is no shortfall.
        let (more, output) = heard_then_finished(1, 2, "gone", None, ImageCount::Documents, None);
        assert!(more.is_ok() && output.warning.is_none(), "more PDFs than counted were called a shortfall: {more:?}, {:?}", output.warning);
        // Three counted and two arrived is one.
        let (short, _) = heard_then_finished(3, 2, "gone", None, ImageCount::Documents, None);
        assert!(short.as_ref().is_err_and(|e| e.message().contains("reported 3 scanned documents")), "{short:?}");
    }

    #[test]
    fn an_earlier_count_one_reading_leaves_short_is_a_warning_when_the_unit_is_unknown() {
        // Two images counted so far and one two-page PDF arrived: two pages, or two documents with one missing.
        let (unsure, output) = heard_then_finished(2, 1, "gone", None, ImageCount::Unknown, Some(2));
        let warning = output.warning.unwrap_or_default();
        assert!(unsure.is_ok() && warning.contains("could not be confirmed"), "the uncertainty went unsaid: {unsure:?}, {warning}");
        // A scanner known to count pages is accounted for by the two pages.
        let (pages, output) = heard_then_finished(2, 1, "gone", None, ImageCount::Pages, Some(2));
        assert!(pages.is_ok() && output.warning.is_none(), "{pages:?}, {:?}", output.warning);
    }

    #[test]
    fn a_shortfall_is_said_with_the_error_of_a_transfer_that_failed() {
        // Three documents counted so far, one PDF arrived, and the next request failed: both the failure and the
        // possible shortfall are said.
        let (failed, _) = heard_then_finished(3, 1, "fail", None, ImageCount::Documents, None);
        let message = failed.as_ref().err().map(ScanError::message).unwrap_or_default();
        assert!(message.contains("HTTP 500") && message.contains("reported 3 scanned documents"), "{failed:?}");
    }

    #[test]
    fn only_a_finished_jobs_count_can_account_for_an_earlier_one() {
        // A glass scan whose last status counts three images but does not say the job finished, after one PDF: that
        // count confirms nothing, so the three are a possible shortfall.
        let (short, _) = heard_then_finished(1, 1, "glass", Some(3), ImageCount::Documents, None);
        assert!(short.as_ref().is_err_and(|e| e.message().contains("reported 3 scanned documents")), "{short:?}");
    }

    #[test]
    fn an_earlier_count_above_the_documents_is_a_warning_when_neither_unit_nor_pages_are_known() {
        // No inspector and the unit unknown: three images counted so far and one counted at the end, after one PDF.
        let (unsure, output) = heard_then_finished(3, 1, "gone", Some(1), ImageCount::Unknown, None);
        let warning = output.warning.unwrap_or_default();
        assert!(unsure.is_ok() && warning.contains("could not be confirmed"), "the uncertainty went unsaid: {unsure:?}, {warning}");
        // A count no larger than the documents received says nothing.
        let (clean, output) = heard_then_finished(1, 1, "gone", Some(1), ImageCount::Unknown, None);
        assert!(clean.is_ok() && output.warning.is_none(), "{clean:?}, {:?}", output.warning);
        // A scanner known to count pages, with no inspector to count them: three pages against one PDF is unconfirmed too.
        let (pages, output) = heard_then_finished(3, 1, "gone", Some(3), ImageCount::Pages, None);
        let warning = output.warning.unwrap_or_default();
        assert!(pages.is_ok() && warning.contains("could not be confirmed"), "the unchecked pages went unsaid: {pages:?}, {warning}");
    }

    #[test]
    fn a_final_status_ready_only_after_the_window_says_nothing() {
        let scanner = Scanner::new("127.0.0.1:9").unwrap();
        let end = Instant::now() + Duration::from_secs(1);
        // Nothing arrived and nothing was scanned; the final read, begun in time, says the tray is empty. The clock
        // reaches `ready` only while that read is made, so a time taken before it reads too early.
        let verdict = |ready: Instant| {
            let clock = std::cell::Cell::new(end - Duration::from_millis(500));
            let read = |_| {
                clock.set(ready);
                Some(State { empty: true, ..State::default() })
            };
            scanner.final_verdict(end, (0, 0), &std::cell::Cell::new(0), read, || clock.get())
        };
        let in_time = verdict(end - Duration::from_millis(1));
        assert!(in_time.as_ref().is_err_and(|e| e.kind() == ErrorKind::FeederEmpty), "a status ready in time was not used: {in_time:?}");
        // Begun before the end, ready at it: an empty tray it reports could still lead to the glass.
        let at_end = verdict(end);
        assert!(at_end.as_ref().is_err_and(|e| e.kind() != ErrorKind::FeederEmpty), "a status ready at the window's end was used: {at_end:?}");
    }

    #[test]
    fn the_final_status_reads_count_is_kept_though_it_confirms_nothing() {
        let scanner = Scanner::new("127.0.0.1:9").unwrap();
        let end = Instant::now() + Duration::from_secs(1);
        // One PDF arrived; the final read says the job is still scanning and has scanned three images.
        let verdict = |ready: Instant| {
            let clock = std::cell::Cell::new(end - Duration::from_millis(500));
            let scanned = std::cell::Cell::new(0);
            let read = |_| {
                clock.set(ready);
                Some(State { processing: true, images: Some(3), ..State::default() })
            };
            (scanner.final_verdict(end, (0, 1), &scanned, read, || clock.get()), scanned.get())
        };
        let (result, scanned) = verdict(end - Duration::from_millis(1));
        assert!(result.is_err(), "an unfinished job was confirmed: {result:?}");
        assert_eq!(scanned, 3, "the count of a read in time was dropped");
        // A read ready only at the end says nothing, its count included.
        assert_eq!(verdict(end).1, 0, "the count of a late read was kept");
    }

    #[test]
    fn a_pdf_dropped_after_inspection_adds_no_pages() {
        // Two images counted in the background; the first PDF is kept, and the second grows past the job's size limit
        // once inspected, so it is dropped. Only the kept PDF's page can account for the count.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let options = ScannerOptions { image_count: ImageCount::Pages, ..ScannerOptions::default() };
        let scan = Scanner::with_options(&listener.local_addr().unwrap().to_string(), &options)
            .unwrap()
            .with_pdf_inspector(|doc| if doc.starts_with(b"%PDF-B") { Ok((vec![b'%'; 200], 1)) } else { Ok((doc, 1)) });
        let job = scan.job_location("one").unwrap();
        let worker = std::thread::spawn(move || {
            for body in ["%PDF-A", "%PDF-B"] {
                let mut s = accept_request(&listener, body);
                let mut reader = BufReader::new(&s);
                let mut line = String::new();
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                        break;
                    }
                }
                s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n{body}").as_bytes()).unwrap();
            }
        });
        let mut output = Acquisition::default();
        let limits = TransferLimits { job_bytes: 100, ..TransferLimits::default() };
        let result = scan.receive_with_limits(&job, true, &mut output, &|| false, &|_| {}, limits);
        worker.join().unwrap();
        assert_eq!(output.documents, [b"%PDF-A"]);
        let result = scan.counted(result, 2, &mut output);
        let message = result.as_ref().err().map(ScanError::message).unwrap_or_default();
        assert!(message.contains("contain 1 pages"), "the dropped PDF's page was counted: {result:?}");
    }

    #[test]
    fn a_finished_count_nothing_checked_does_not_account_for_itself() {
        // No inspector and the unit unknown: one image counted while the job ran, then the finished job counts three
        // after one PDF. Nothing checked that count, so it is the possible shortfall.
        let (unsure, output) = heard_then_finished(1, 1, "gone", Some(3), ImageCount::Unknown, None);
        let warning = output.warning.unwrap_or_default();
        assert!(unsure.is_ok() && warning.contains("could not be confirmed"), "the uncertainty went unsaid: {unsure:?}, {warning}");
    }

    #[test]
    fn the_count_read_to_explain_a_failed_request_is_kept() {
        // Nothing counted while the job ran; one PDF arrives, the next request fails, and the status read to explain it
        // counts three documents: the failure and the possible shortfall are both said.
        let (failed, _) = heard_then_finished(0, 1, "fail", Some(3), ImageCount::Documents, None);
        let message = failed.as_ref().err().map(ScanError::message).unwrap_or_default();
        assert!(message.contains("HTTP 500") && message.contains("reported 3 scanned documents"), "{failed:?}");
    }

    #[test]
    fn a_cancel_at_completion_keeps_the_transfer_warning() {
        // The transfer kept a PDF with a count it could not confirm, then the caller cancelled before the scan ended:
        // the PDF is returned, and its warning names both the count and the cancel.
        let counted = "The scanner reported 2 scanned images and 1 PDF documents with 2 pages arrived.";
        for released in [true, false] {
            let output = Acquisition { documents: vec![b"%PDF-A".to_vec()], warning: Some(counted.to_owned()), ..Acquisition::default() };
            let kept = concluded(output, Err(ScanError::cancelled()), released, None).unwrap();
            let warning = kept.warning.unwrap_or_default();
            assert!(warning.contains(counted), "released {released}: {warning}");
            assert!(warning.contains(&ScanError::cancelled().to_string()), "released {released}: {warning}");
            assert_eq!(kept.documents.len(), 1);
        }
    }

    #[test]
    fn a_finished_feeder_job_counted_in_documents_is_complete() {
        // A feeder job ends with 404 after its last PDF. Its two pages arrived in one PDF. A count of 1 can only be
        // documents. A count of 2 is every page, or two documents of which one is missing: a scanner known to count
        // pages confirms it, and with the unit unknown the PDF is kept with a warning. Any other count is a mismatch.
        // A count of documents needs no page count, so it is checked without a PDF inspector too.
        for (images, unit, inspect, complete, warned) in [
            (1, ImageCount::Unknown, true, true, false),
            (2, ImageCount::Unknown, true, true, true),
            (2, ImageCount::Pages, true, true, false),
            (2, ImageCount::Documents, true, false, false),
            (3, ImageCount::Unknown, true, false, false),
            (1, ImageCount::Documents, false, true, false),
            (2, ImageCount::Documents, false, false, false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let options = ScannerOptions { image_count: unit, ..ScannerOptions::default() };
            let scan = Scanner::with_options(&listener.local_addr().unwrap().to_string(), &options).unwrap();
            let scan = if inspect { scan.with_pdf_inspector(|doc| Ok((doc, 2))) } else { scan };
            let job = scan.job_location("one").unwrap();
            let worker = std::thread::spawn(move || {
                for path in ["page", "gone", "status"] {
                    let mut s = accept_request(&listener, path);
                    let mut reader = BufReader::new(&s);
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    assert!(line.contains(if path == "status" { "/ScannerStatus " } else { "/NextDocument " }));
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                            break;
                        }
                    }
                    match path {
                        "page" => s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n%PDF-A").unwrap(),
                        "gone" => s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap(),
                        _ => {
                            let xml = format!(
                                "<ScannerStatus><JobInfo><JobUri>/ScanJobs/one</JobUri><JobState>Completed</JobState><ImagesCompleted>{images}</ImagesCompleted></JobInfo></ScannerStatus>"
                            );
                            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}", xml.len()).unwrap();
                        }
                    }
                }
            });
            let mut output = Acquisition::default();
            let result = scan.receive_with_limits(
                &job,
                true,
                &mut output,
                &|| false,
                &|_| {},
                TransferLimits { inter_document: Duration::ZERO, ..TransferLimits::default() },
            );
            worker.join().unwrap();
            assert_eq!(result.is_ok(), complete, "ImagesCompleted {images} in {unit:?}, inspected {inspect}: {result:?}");
            assert_eq!(output.warning.is_some(), warned, "ImagesCompleted {images} in {unit:?}, inspected {inspect}: {:?}", output.warning);
            assert_eq!(output.documents, [b"%PDF-A"]);
        }
    }
}
