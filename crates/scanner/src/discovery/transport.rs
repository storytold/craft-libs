#[cfg(windows)]
mod winrt;

/// Each question an exchange sent: the link it went out on, and its place among the questions.
pub(super) type Sent = std::collections::BTreeSet<(u32, usize)>;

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
