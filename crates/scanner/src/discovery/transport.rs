#[cfg(windows)]
mod winrt;

/// Each question an exchange sent: the link it went out on and its place among the questions, with whether it had
/// the exchange's whole response window (it went out in the first send, not only in the repeat a second later).
pub(super) type Sent = std::collections::BTreeMap<(u32, usize), bool>;

/// The questions one send got out: the link and the place of each.
#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
pub(super) type Posted = std::collections::BTreeSet<(u32, usize)>;

/// Add one send's questions (`posted`) to `sent`. `full` says it was the exchange's first send, whose questions had its
/// whole response window; a question sent first in the repeat keeps a shorter one.
#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
pub(super) fn record(sent: &mut Sent, posted: Posted, full: bool) {
    for question in posted {
        sent.entry(question).or_insert(full);
    }
}

/// Whether this system's transport can tell each reply's receiving link and destination, which the on-link check of
/// RFC 6762 §11 needs. Where it cannot, discovery is not offered.
pub(super) const CHECKS_ON_LINK: bool = cfg!(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
));

#[cfg(windows)]
pub(super) use winrt::{exchange, subnets_by_link};

/// No links are read where no transport can check replies.
#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
)))]
pub(super) fn subnets_by_link() -> Vec<super::Subnet> {
    Vec::new()
}

/// Nothing is sent where no transport can check replies: std's sockets say neither a reply's receiving interface nor
/// its destination, and a private source address is no proof that a reply came from the local link. The browse
/// refuses first ([`CHECKS_ON_LINK`]); this answers the same if it is ever asked.
#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
)))]
pub(super) fn exchange(_: &[Vec<u8>], _: &impl Fn() -> bool, _: impl FnOnce(Vec<super::Subnet>), _: impl FnMut(u32, &[u8])) -> Result<Sent, String> {
    Err(super::UNCHECKED.into())
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
mod interfaces;

#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
mod onlink;

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
pub(super) use interfaces::{exchange, subnets_by_link};
