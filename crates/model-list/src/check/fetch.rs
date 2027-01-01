//! Requests with bounded waits, sizes, redirects and tries.

use std::io::{self, Read};
use std::time::{Duration, Instant};

use craft_http_url::{Url, parse_content_range};
use ureq::http::HeaderMap;

use super::{Checker, Fault};

/// The most redirects that one request follows.
const MAX_REDIRECTS: usize = 5;

/// The longest time that an address counts as busy, whatever its host asks for.
const MAX_BUSY: Duration = Duration::from_secs(24 * 60 * 60);

/// What a request asks for.
#[derive(Clone, Copy)]
pub(super) struct Ask {
    /// The bytes at the start that are wanted, or `None` for the whole answer.
    pub(super) first_bytes: Option<u64>,
    /// How long the answer may take after its headers.
    pub(super) body_time: Duration,
    /// Whether it counts against the host's smaller allowance for pages.
    pub(super) page: bool,
}

/// What the host that the entry names says about a file, before it sends the request elsewhere.
#[derive(Default)]
pub(super) struct Facts {
    pub(super) revision: Option<String>,
    pub(super) bytes: Option<u64>,
    pub(super) sha256: Option<String>,
}

impl Facts {
    fn read(&mut self, headers: &HeaderMap) {
        if let Some(revision) = text(headers, "x-repo-commit") {
            self.revision = Some(revision.to_owned());
        }
        if let Some(bytes) = text(headers, "x-linked-size").and_then(|bytes| bytes.parse().ok()) {
            self.bytes = Some(bytes);
        }
        // A small file has a 40-digit id of another kind here.
        let tag = text(headers, "x-linked-etag").map(|tag| tag.trim_start_matches("W/").trim_matches('"'));
        if let Some(sha256) = tag.filter(|tag| tag.len() == 64 && tag.bytes().all(|byte| byte.is_ascii_hexdigit())) {
            self.sha256 = Some(sha256.to_ascii_lowercase());
        }
    }
}

/// An answer with the status 200 or 206.
pub(super) struct Answer {
    pub(super) facts: Facts,
    /// The size of the whole file, when the answer says it.
    pub(super) bytes: Option<u64>,
    /// Whether it is a web page.
    pub(super) is_page: bool,
    pub(super) body: ureq::Body,
}

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok().map(str::trim)
}

/// The hosts that a host sends its downloads to. Any other redirect is an error.
fn may_send_on(first: &str, next: &str) -> bool {
    let family: &[&str] = match first {
        "huggingface.co" => &[".huggingface.co", ".hf.co"],
        "github.com" => &[".githubusercontent.com"],
        _ => &[],
    };
    next == first || family.iter().any(|end| next.ends_with(end))
}

/// How long the host asks to wait in `Retry-After`, when given in seconds.
fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    text(headers, "retry-after")?.parse().ok().map(Duration::from_secs)
}

/// One second more than the host asks for, because it counts in whole seconds.
const fn with_rounding(wait: Duration) -> Duration {
    wait.saturating_add(Duration::from_secs(1))
}

/// How long a rate limit lasts, if the host says.
fn asked_wait(headers: &HeaderMap) -> Option<Duration> {
    retry_after(headers).or_else(|| {
        let seconds = text(headers, "ratelimit")?.split(';').find_map(|part| part.trim().strip_prefix("t=")?.parse().ok())?;
        Some(Duration::from_secs(seconds))
    })
}

/// The fault of a request that got no answer. The text has no address, because the address of a
/// redirect can hold a signature.
fn no_answer(err: &ureq::Error) -> Fault {
    Fault::NoAnswer(match err {
        ureq::Error::Timeout(_) => "it took too long".into(),
        ureq::Error::HostNotFound => "the host was not found".into(),
        ureq::Error::Io(err) => format!("the connection failed ({})", err.kind()),
        ureq::Error::Rustls(_) | ureq::Error::Tls(_) => "the secure connection failed".into(),
        _ => "the request failed".into(),
    })
}

/// The fault of an answer that stopped after `got` bytes.
pub(super) fn broken_off(err: io::Error, got: u64) -> Fault {
    match ureq::Error::from(err) {
        ureq::Error::Io(err) if err.kind() == io::ErrorKind::UnexpectedEof => Fault::CutOff { got },
        err => no_answer(&err),
    }
}

/// Reads until `wanted` bytes or the end, and gives each piece to `take`. Returns the number of bytes.
pub(super) fn read_up_to(body: &mut ureq::Body, wanted: u64, mut take: impl FnMut(&[u8])) -> Result<u64, Fault> {
    let mut reader = body.as_reader().take(wanted);
    let mut piece = vec![0; 64 << 10];
    let mut got: u64 = 0;
    loop {
        match reader.read(&mut piece) {
            Ok(0) => return Ok(got),
            Ok(count) => {
                got = got.saturating_add(count as u64);
                take(piece.get(..count).unwrap_or_default());
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(broken_off(err, got)),
        }
    }
}

impl Checker {
    /// Runs `work` again while the host gives no usable answer, within the limits.
    pub(super) fn with_tries<T>(&self, work: impl Fn() -> Result<T, Fault>) -> Result<T, Fault> {
        let mut pause = Duration::from_secs(2);
        let mut tried: u32 = 1;
        loop {
            let fault = match work() {
                Err(fault) if fault.is_host_trouble() && tried < self.limits.tries => fault,
                done => return done,
            };
            let wait = match fault {
                Fault::TooManyRequests { wait: Some(wait) } | Fault::HostError { wait: Some(wait), .. } => with_rounding(wait),
                _ => pause,
            };
            if wait > self.limits.longest_wait {
                return Err(fault);
            }
            (self.sleep)(wait);
            pause = pause.saturating_mul(4);
            tried = tried.saturating_add(1);
        }
    }

    /// One request, with its redirects.
    pub(super) fn open(&self, address: &str, ask: Ask) -> Result<Answer, Fault> {
        let first = Url::parse(address).map_err(|err| Fault::Address(err.to_string()))?;
        let mut url = first.clone();
        let mut facts = Facts::default();
        // Without a fragment, which is no part of the request.
        let place = |url: &Url| format!("{}{}", url.host_header(), url.path);
        for _ in 0..=MAX_REDIRECTS {
            self.check_busy(&place(&url))?;
            let response = self.send(&url, ask)?;
            let headers = response.headers();
            let at_first_host = url.host == first.host;
            if at_first_host {
                facts.read(headers);
            }
            match response.status().as_u16() {
                200 | 206 => {
                    let range = text(headers, "content-range").and_then(parse_content_range);
                    let bytes = match (response.status().as_u16(), range) {
                        (206, Some((0, whole))) => whole,
                        (206, _) => return Err(Fault::Status(206)),
                        _ => text(headers, "content-length").and_then(|bytes| bytes.parse().ok()),
                    };
                    let kind = text(headers, "content-type").unwrap_or_default().to_ascii_lowercase();
                    let is_page = kind.starts_with("text/html") || kind.starts_with("application/xhtml");
                    return Ok(Answer { facts, bytes, is_page, body: response.into_body() });
                }
                301 | 302 | 303 | 307 | 308 => {
                    let location = text(headers, "location").ok_or(Fault::Status(response.status().as_u16()))?;
                    let next = url.join(location).map_err(|err| Fault::Address(err.to_string()))?;
                    if !next.tls || !may_send_on(&first.host, &next.host) {
                        return Err(Fault::OtherHost { host: next.host });
                    }
                    url = next;
                }
                401 | 403 if at_first_host => {
                    return Err(Fault::AccountNeeded { confirmed: text(headers, "x-error-code") == Some("GatedRepo") });
                }
                404 | 410 | 451 if at_first_host => return Err(Fault::Gone { status: response.status().as_u16() }),
                429 => return Err(self.keep_busy([place(&first), place(&url)], Fault::TooManyRequests { wait: asked_wait(headers) })),
                status @ (408 | 425 | 500..=599) => {
                    return Err(self.keep_busy([place(&first), place(&url)], Fault::HostError { status, wait: retry_after(headers) }));
                }
                // The host's storage does not have what the host sends people to.
                status if !at_first_host => return Err(Fault::HostError { status, wait: None }),
                status => return Err(Fault::Status(status)),
            }
        }
        Err(Fault::TooManyRedirects)
    }

    /// Gives `fault` back. When it asks for a longer wait than a check makes, the later requests to
    /// `addresses` end with it until that time: the one that was asked for, and the one it was sent on to.
    fn keep_busy(&self, addresses: [String; 2], fault: Fault) -> Fault {
        if let Fault::TooManyRequests { wait: Some(wait) } | Fault::HostError { wait: Some(wait), .. } = &fault
            && with_rounding(*wait) > self.limits.longest_wait
            && let Some(until) = Instant::now().checked_add((*wait).min(MAX_BUSY))
        {
            let mut busy = self.busy.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            busy.extend(addresses.map(|address| (address, (until, fault.clone()))));
        }
        fault
    }

    /// The error, with the rest of the wait, while `address` still takes no requests.
    fn check_busy(&self, address: &str) -> Result<(), Fault> {
        let mut busy = self.busy.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = Instant::now();
        busy.retain(|_, (until, _)| *until > now);
        let Some((until, fault)) = busy.get(address) else { return Ok(()) };
        let mut fault = fault.clone();
        if let Fault::TooManyRequests { wait } | Fault::HostError { wait, .. } = &mut fault {
            *wait = Some(until.saturating_duration_since(now));
        }
        Err(fault)
    }

    fn send(&self, url: &Url, ask: Ask) -> Result<ureq::http::Response<ureq::Body>, Fault> {
        self.keep_pace(ask.page);
        let address = match self.stand_in {
            Some(port) => format!("http://127.0.0.1:{port}/{}{}", url.host, url.path),
            None => format!("https://{}{}", url.host_header(), url.path),
        };
        let mut request = self.agent.get(address).config().timeout_recv_body(Some(ask.body_time)).build();
        if let Some(bytes) = ask.first_bytes {
            request = request.header("Range", format!("bytes=0-{}", bytes.saturating_sub(1)));
        }
        request.call().map_err(|err| no_answer(&err))
    }

    /// Waits until the next request keeps to the allowance that the model host gives an address
    /// without an account: 3,000 files and 100 pages in 5 minutes.
    fn keep_pace(&self, page: bool) {
        let gap = Duration::from_millis(if page { 3100 } else { 110 });
        let mut last = self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let last = if page { &mut last.page } else { &mut last.file };
        if let Some(rest) = last.and_then(|last| gap.checked_sub(last.elapsed())) {
            (self.sleep)(rest);
        }
        *last = Some(Instant::now());
    }
}
