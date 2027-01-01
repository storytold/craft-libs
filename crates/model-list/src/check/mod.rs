//! Asking the hosts whether the entries of a list are right.
//!
//! [`Checker::links`] makes a few small requests for each entry. [`Checker::whole_files`] downloads
//! every file to its end and stores nothing. Both give one [`Line`] for each thing they looked at.
//! [`run`] is the program `model-list-check`.
//!
//! The requests have no account, no cookie and nothing about the person or the computer.

mod cli;
mod fetch;
mod format;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::entry::{Entry, License, ModelFile, Source};
use fetch::{Answer, Ask, read_up_to};
use format::{FormatReader, HEAD};

pub use cli::run;

/// The largest license text that is read.
const MAX_LICENSE_BYTES: u64 = 1 << 20;

/// The slowest download that is waited for, in bytes per second.
const SLOWEST: u64 = 4 << 20;

/// What is wrong with an address, or why it could not be checked.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Fault {
    /// The address, or the one of a redirect, cannot be used.
    Address(String),
    /// The host says that there is nothing at the address.
    Gone {
        /// The HTTP status.
        status: u16,
    },
    /// The host asks for an account, and the entry says that none is needed. For a repository that is
    /// gone or private, the host does the same without saying that the repository is there.
    AccountNeeded {
        /// Whether the host says that the repository is there.
        confirmed: bool,
    },
    /// The host gives the file without an account, and the entry says that one is needed.
    NoAccountNeeded,
    /// The address sends the request to a host that does not belong to the source.
    OtherHost {
        /// The host.
        host: String,
    },
    /// The address sends the request on too many times.
    TooManyRedirects,
    /// The answer is a web page, such as one for signing in, and not the file.
    WebPage,
    /// The host gives an HTTP status that no working address gives.
    Status(u16),
    /// The host reports another revision than the entry, or none.
    Revision {
        /// The revision that the host reports.
        found: Option<String>,
    },
    /// The file has another size than the entry says, or the host reports none.
    Size {
        /// The size in the entry.
        listed: u64,
        /// The size that was found.
        found: Option<u64>,
    },
    /// The file has another SHA-256 than the entry says, or the host reports none.
    Sha256 {
        /// The SHA-256 that was found.
        found: Option<String>,
    },
    /// The text of the license is not the one that was read.
    LicenseText {
        /// The SHA-256 of the text now.
        found: String,
    },
    /// The file does not have the format that the entry names.
    Format(String),
    /// Host trouble: no answer came, or it took too long.
    NoAnswer(String),
    /// Host trouble: the answer stopped before its end.
    CutOff {
        /// The bytes that came.
        got: u64,
    },
    /// Host trouble: the host reports an error of its own.
    HostError {
        /// The HTTP status.
        status: u16,
        /// How long the host asks to wait.
        wait: Option<Duration>,
    },
    /// Host trouble: the host takes no more requests for now.
    TooManyRequests {
        /// How long the host asks to wait.
        wait: Option<Duration>,
    },
}

impl Fault {
    /// Whether the host could not be asked. Such a fault says nothing about the entry, and it can be
    /// gone at the next try.
    pub const fn is_host_trouble(&self) -> bool {
        matches!(self, Self::NoAnswer(_) | Self::CutOff { .. } | Self::HostError { .. } | Self::TooManyRequests { .. })
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Address(why) => write!(f, "the address cannot be used: {why}"),
            Self::Gone { status } => write!(f, "dead link: the host answers with status {status}"),
            Self::AccountNeeded { confirmed: true } => f.write_str("the host asks for an account"),
            Self::AccountNeeded { confirmed: false } => f.write_str("the host asks for an account, or the repository is gone"),
            Self::NoAccountNeeded => f.write_str("the host gives the file without an account, and the entry says that one is needed"),
            Self::OtherHost { host } => write!(f, "the address leads to another host, {host}"),
            Self::TooManyRedirects => f.write_str("the address leads from one place to the next without an end"),
            Self::WebPage => f.write_str("the address gives a web page and not the file"),
            Self::Status(status) => write!(f, "the host answers with status {status}"),
            Self::Revision { found: Some(found) } => write!(f, "the host reports the revision {found}, and the entry names another one"),
            Self::Revision { found: None } => f.write_str("the host does not report the revision"),
            Self::Size { listed, found: Some(found) } => write!(f, "the file has {found} bytes, and the entry says {listed}"),
            Self::Size { found: None, .. } => f.write_str("the host does not report the size"),
            Self::Sha256 { found: Some(found) } => write!(f, "the file has the SHA-256 {found}, and the entry names another one"),
            Self::Sha256 { found: None } => f.write_str("the host does not report the SHA-256"),
            Self::LicenseText { found } => {
                write!(f, "the license text has changed and has to be read again; its SHA-256 is now {found}")
            }
            Self::Format(why) => f.write_str(why),
            Self::NoAnswer(why) => write!(f, "no answer from the host: {why}"),
            Self::CutOff { got } => write!(f, "the answer stopped after {got} bytes"),
            Self::HostError { status, .. } => write!(f, "the host has an error of its own, status {status}"),
            Self::TooManyRequests { wait: Some(wait) } => write!(f, "the host takes no more requests for {} seconds", wait.as_secs()),
            Self::TooManyRequests { wait: None } => f.write_str("the host takes no more requests for now"),
        }
    }
}

impl std::error::Error for Fault {}

/// The result for one thing of an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Line {
    /// The id of the entry.
    pub entry: String,
    /// What was looked at: `page`, `license text`, or the path of a file.
    pub item: String,
    /// What came out.
    pub outcome: Outcome,
}

/// What came out of a check.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome {
    /// It is right.
    Right,
    /// It could not be checked here, for the reason given. This is no failure.
    NotChecked(String),
    /// It is wrong, or the host could not be asked.
    Failed(Fault),
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { entry, item, outcome } = self;
        match outcome {
            Outcome::Right => write!(f, "ok           {entry}  {item}"),
            Outcome::NotChecked(why) => write!(f, "not checked  {entry}  {item}: {why}"),
            Outcome::Failed(fault) if fault.is_host_trouble() => write!(f, "NO ANSWER    {entry}  {item}: {fault}"),
            Outcome::Failed(fault) => write!(f, "WRONG        {entry}  {item}: {fault}"),
        }
    }
}

/// How long a [`Checker`] waits, and how often it tries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// For finding the address of the host, and again for the connection.
    pub connect: Duration,
    /// For the headers of an answer.
    pub answer: Duration,
    /// For the content of an answer. A whole file gets 1 more second for each 4 MiB.
    pub body: Duration,
    /// The most tries when the host gives no usable answer.
    pub tries: u32,
    /// The longest wait before another try. When the host asks for a longer one, there is no other try.
    pub longest_wait: Duration,
}

impl Limits {
    /// For a check that nobody waits for. It waits out the 5 minutes for which the model host counts
    /// requests.
    pub const PATIENT: Self = Self {
        connect: Duration::from_secs(20),
        answer: Duration::from_secs(60),
        body: Duration::from_secs(60),
        tries: 4,
        longest_wait: Duration::from_secs(310),
    };

    /// For a check right before a person is offered a download.
    pub const QUICK: Self = Self {
        connect: Duration::from_secs(5),
        answer: Duration::from_secs(8),
        body: Duration::from_secs(8),
        tries: 2,
        longest_wait: Duration::from_secs(2),
    };
}

/// When the last requests were sent.
#[derive(Default)]
struct Last {
    page: Option<Instant>,
    file: Option<Instant>,
}

/// Asks the hosts about entries. It sends one request at a time and keeps to the hosts' limits.
pub struct Checker {
    agent: ureq::Agent,
    limits: Limits,
    /// A file up to this size is read whole when its links are checked, because the host reports no
    /// SHA-256 for a small file.
    small: u64,
    sleep: Box<dyn Fn(Duration) + Send + Sync>,
    last: Mutex<Last>,
    /// Until when an address takes no more requests, and what it answered, where that is longer than a
    /// check waits.
    busy: Mutex<HashMap<String, (Instant, Fault)>>,
    /// The port on this computer that gets every request instead of its host, in tests.
    stand_in: Option<u16>,
}

impl Checker {
    /// A checker with these limits.
    pub fn new(limits: Limits) -> Self {
        Self::build(limits, None, Box::new(std::thread::sleep))
    }

    fn build(limits: Limits, stand_in: Option<u16>, sleep: Box<dyn Fn(Duration) + Send + Sync>) -> Self {
        let mut config = ureq::Agent::config_builder()
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .https_only(stand_in.is_none())
            .http_status_as_error(false)
            // The redirects are followed here, where their hosts are looked at.
            .max_redirects(0)
            .max_redirects_will_error(false)
            // The size and the SHA-256 are those of the file and not of a compressed answer.
            .accept_encoding("identity")
            .user_agent(concat!("craft-model-list/", env!("CARGO_PKG_VERSION")))
            .timeout_resolve(Some(limits.connect))
            .timeout_connect(Some(limits.connect))
            .timeout_recv_response(Some(limits.answer));
        if stand_in.is_some() {
            config = config.proxy(None);
        }
        Self { agent: config.build().new_agent(), limits, small: 4 << 20, sleep, last: Mutex::default(), busy: Mutex::default(), stand_in }
    }

    /// Asks about the page, the license texts and every file of `entry`, with a few small requests.
    ///
    /// For a file, the revision, the size and the SHA-256 that the host reports have to be those of
    /// the entry, and the file has to start like its format. A file of up to 4 MiB is read whole.
    /// When only the first bytes are read, a second address that reports no SHA-256 gives
    /// [`Outcome::NotChecked`], and so do JSON settings that start with nothing but spaces.
    pub fn links(&self, entry: &Entry) -> Vec<Line> {
        let mut lines = vec![line(entry, "page", self.page(&entry.source)), line(entry, "license text", self.license(&entry.license))];
        if let Some(converted) = &entry.converted {
            lines.push(line(entry, "page of the original", self.page(&converted.original.source)));
            lines.push(line(entry, "license text of the original", self.license(&converted.original.license)));
        }
        for file in &entry.files {
            if entry.account_needed {
                lines.push(Line { entry: entry.id.clone(), item: file.path.clone(), outcome: self.asks_for_account(file) });
                continue;
            }
            let mut add = |item, address, revision| {
                let outcome = match self.link(address, file, revision) {
                    Ok(None) => Outcome::Right,
                    Ok(Some(open)) => Outcome::NotChecked(open.into()),
                    Err(fault) => Outcome::Failed(fault),
                };
                lines.push(Line { entry: entry.id.clone(), item, outcome });
            };
            add(file.path.clone(), &file.address, Some(entry.source.revision()));
            if let Some(second) = &file.second_address {
                add(second_item(file), second, None);
            }
        }
        lines
    }

    /// Downloads every file of `entry` from each of its addresses to the end, and compares the size,
    /// the SHA-256 and the format. It stores nothing.
    ///
    /// A file that needs an account is not downloaded and gives [`Outcome::NotChecked`].
    pub fn whole_files(&self, entry: &Entry) -> Vec<Line> {
        let mut lines = Vec::new();
        for file in &entry.files {
            if entry.account_needed {
                let outcome = Outcome::NotChecked("the host gives the file only to a person who is signed in".into());
                lines.push(Line { entry: entry.id.clone(), item: file.path.clone(), outcome });
                continue;
            }
            let revision = Some(entry.source.revision());
            lines.push(line(entry, &file.path, self.with_tries(|| self.whole_file(&file.address, file, revision))));
            if let Some(second) = &file.second_address {
                lines.push(line(entry, &second_item(file), self.with_tries(|| self.whole_file(second, file, None))));
            }
        }
        lines
    }

    fn page(&self, source: &Source) -> Result<(), Fault> {
        let ask = Ask { first_bytes: None, body_time: self.limits.body, page: true };
        self.with_tries(|| self.open(&source.page(), ask).map(|_| ()))
    }

    fn license(&self, license: &License) -> Result<(), Fault> {
        let ask = Ask { first_bytes: None, body_time: self.limits.body, page: false };
        self.with_tries(|| {
            let mut answer = self.open(&license.text.address, ask)?;
            let mut hash = Sha256::new();
            let got = read_up_to(&mut answer.body, MAX_LICENSE_BYTES.saturating_add(1), |piece| hash.update(piece))?;
            if got > MAX_LICENSE_BYTES {
                return Err(Fault::Format(format!("the license text is larger than {MAX_LICENSE_BYTES} bytes, so it cannot be compared")));
            }
            if answer.bytes.is_some_and(|bytes| bytes > got) {
                return Err(Fault::CutOff { got });
            }
            let found = hex(hash);
            if found == license.text.sha256 { Ok(()) } else { Err(Fault::LicenseText { found }) }
        })
    }

    /// A file that needs an account must not come without one. The host does not tell whether the file
    /// is there: it confirms only that the repository is, with the same answer for every path.
    fn asks_for_account(&self, file: &ModelFile) -> Outcome {
        let ask = Ask { first_bytes: Some(HEAD), body_time: self.limits.body, page: false };
        let asked = self.with_tries(|| match self.open(&file.address, ask) {
            Err(Fault::AccountNeeded { confirmed: true }) => Ok(()),
            Ok(_) => Err(Fault::NoAccountNeeded),
            Err(fault) => Err(fault),
        });
        asked.map_or_else(Outcome::Failed, |()| Outcome::NotChecked("the host shows it only to a person who is signed in".into()))
    }

    /// What a few bytes leave open, or `None` when the file is right. Only a second address can leave the
    /// SHA-256 open. `revision` is set for the address of the source, which reports the revision.
    fn link(&self, address: &str, file: &ModelFile, revision: Option<&str>) -> Result<Option<&'static str>, Fault> {
        let whole = file.bytes <= self.small;
        let ask = Ask { first_bytes: (!whole).then_some(HEAD), body_time: self.limits.body, page: false };
        self.with_tries(|| {
            let mut answer = self.open(address, ask)?;
            check_facts(&answer, file, revision)?;
            let mut format = FormatReader::new(file.format, file.bytes);
            if whole {
                self.read_whole(&mut answer, file, format)?;
                return Ok(None);
            }
            if answer.bytes.or(answer.facts.bytes).is_none() {
                return Err(Fault::Size { listed: file.bytes, found: None });
            }
            let got = read_up_to(&mut answer.body, HEAD, |piece| format.feed(piece))?;
            if got < HEAD {
                return Err(Fault::CutOff { got });
            }
            if let Some(why) = format.head_problem() {
                return Err(Fault::Format(why));
            }
            match &answer.facts.sha256 {
                None if revision.is_some() => Err(Fault::Sha256 { found: None }),
                None => Ok(Some("the size is right, and only a download shows the SHA-256 at this address")),
                Some(_) if format.is_blank_json() => Ok(Some("the file starts with spaces, and only a download shows whether it is JSON")),
                Some(_) => Ok(None),
            }
        })
    }

    fn whole_file(&self, address: &str, file: &ModelFile, revision: Option<&str>) -> Result<(), Fault> {
        let body_time = self.limits.body.saturating_add(Duration::from_secs(file.bytes / SLOWEST));
        let mut answer = self.open(address, Ask { first_bytes: None, body_time, page: false })?;
        check_facts(&answer, file, revision)?;
        self.read_whole(&mut answer, file, FormatReader::new(file.format, file.bytes))
    }

    /// Reads an answer to its end, or to one byte past the size in the entry.
    fn read_whole(&self, answer: &mut Answer, file: &ModelFile, mut format: FormatReader) -> Result<(), Fault> {
        let mut hash = Sha256::new();
        let got = read_up_to(&mut answer.body, file.bytes.saturating_add(1), |piece| {
            hash.update(piece);
            format.feed(piece);
        })?;
        if got > file.bytes {
            return Err(Fault::Size { listed: file.bytes, found: Some(got) });
        }
        if got < file.bytes {
            return Err(match answer.bytes {
                Some(_) => Fault::CutOff { got },
                None => Fault::Size { listed: file.bytes, found: Some(got) },
            });
        }
        let found = hex(hash);
        if found != file.sha256 {
            return Err(Fault::Sha256 { found: Some(found) });
        }
        format.problem().map_or(Ok(()), |why| Err(Fault::Format(why)))
    }
}

/// Compares what an answer says about the file, before its content is read. An answer can leave out
/// the size and the SHA-256, and it has to report `revision` when that is set.
fn check_facts(answer: &Answer, file: &ModelFile, revision: Option<&str>) -> Result<(), Fault> {
    if answer.is_page {
        return Err(Fault::WebPage);
    }
    let Answer { facts, bytes, .. } = answer;
    if revision.is_some() && facts.revision.as_deref() != revision {
        return Err(Fault::Revision { found: facts.revision.clone() });
    }
    if let Some(found) = [*bytes, facts.bytes].into_iter().flatten().find(|found| *found != file.bytes) {
        return Err(Fault::Size { listed: file.bytes, found: Some(found) });
    }
    match &facts.sha256 {
        Some(found) if *found != file.sha256 => Err(Fault::Sha256 { found: Some(found.clone()) }),
        _ => Ok(()),
    }
}

fn line(entry: &Entry, item: &str, result: Result<(), Fault>) -> Line {
    Line { entry: entry.id.clone(), item: item.to_owned(), outcome: result.map_or_else(Outcome::Failed, |()| Outcome::Right) }
}

fn second_item(file: &ModelFile) -> String {
    format!("{} (second address)", file.path)
}

fn hex(hash: Sha256) -> String {
    use fmt::Write;
    hash.finalize().iter().fold(String::with_capacity(64), |mut text, byte| {
        // Writing to a string does not fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}
