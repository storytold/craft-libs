use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// SHA-256 fingerprint of a server's leaf certificate (DER).
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Fingerprint(pub [u8; 32]);

impl Fingerprint {
    /// Fingerprint of a DER-encoded certificate.
    pub fn of(der: &[u8]) -> Fingerprint {
        Fingerprint(Sha256::digest(der).into())
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, b) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(":")?;
            }
            write!(f, "{b:02X}")?;
        }
        Ok(())
    }
}

impl FromStr for Fingerprint {
    type Err = Error;

    /// Accepts upper or lower case hex, with or without `:` separators.
    fn from_str(s: &str) -> Result<Self, Error> {
        let digits: Vec<u8> = s.chars().filter(|c| *c != ':').map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>().ok_or_else(bad)?;
        if digits.len() != 64 {
            return Err(bad());
        }
        let mut out = [0u8; 32];
        for (byte, pair) in out.iter_mut().zip(digits.as_chunks::<2>().0) {
            *byte = pair.iter().fold(0, |acc, d| acc << 4 | d);
        }
        Ok(Fingerprint(out))
    }
}

fn bad() -> Error {
    Error::Malformed("not a SHA-256 fingerprint".into())
}

impl From<Fingerprint> for String {
    fn from(f: Fingerprint) -> String {
        f.to_string()
    }
}

impl TryFrom<String> for Fingerprint {
    type Error = Error;

    fn try_from(s: String) -> Result<Self, Error> {
        s.parse()
    }
}

/// Everything that can go wrong talking to a Nextcloud server.
///
/// `Display` is technical English for logs and bug reports, not text for users: library strings don't go through the
/// translation system. An app shows its own translated message for each variant; each variant's documentation says what
/// it means and what the user can do about it. New variants may be added, so a `match` needs a catch-all arm.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The server couldn't be reached or the connection broke: DNS, connect, TLS setup, timeout, or a body that ended
    /// early. The detail says which. The user can check the address and their connection, then try again.
    Unreachable(String),
    /// The server rejected the app password (HTTP 401), e.g. because it was revoked. The user signs in again.
    Unauthorized,
    /// The file or folder isn't on the server (HTTP 404), or the folder [`Client::create`](crate::Client::create) was
    /// to write into is missing (HTTP 409). It was probably moved or deleted on the server.
    NotFound,
    /// The server's certificate isn't the one pinned in [`Account::trust`](crate::Account::trust). It may have been
    /// renewed, or something is intercepting the connection: the user checks with the server's admin, then signs in
    /// again to trust the new certificate.
    CertificateChanged,
    /// The server's certificate isn't trusted by the system (e.g. self-signed) and no certificate is pinned yet. The
    /// user confirms `fingerprint` with the server's admin before trusting it; [`SignIn`](crate::SignIn) asks with
    /// [`SignInState::NeedsTrust`](crate::SignInState::NeedsTrust).
    UnknownCertificate { fingerprint: Fingerprint },
    /// The server is busy (HTTP 429 or 503 after the retries) or in maintenance mode. The user tries again later.
    RateLimited,
    /// More data than this crate allows: a response over its size cap, a listing of more than 100,000 entries or with
    /// one entry too large to read, or a [`Client::read_range`](crate::Client::read_range) of more than 64 MiB.
    TooLarge,
    /// A server reply that couldn't be used (bad XML or JSON, an unexpected status or redirect, a `Content-Range` that
    /// doesn't match), or a malformed value passed in (a remote path, a fingerprint). The detail says what was wrong.
    /// For the user, the server sent something this app can't read.
    Malformed(String),
    /// The server didn't store an uploaded file. The detail names why: no permission to write there (HTTP 403), the
    /// file is larger than the server accepts (HTTP 413) or the account is out of space (HTTP 507).
    Refused(String),
    /// A server address that can't be used, from [`SignIn::start`](crate::SignIn::start) or
    /// [`Client::new`](crate::Client::new). The detail says what is wrong with it (e.g. `http://` for a host other than
    /// localhost, a user name in the address, a bad port). The user checks what they typed.
    InvalidAddress(String),
    /// Stopped before it finished: the sign-in was cancelled, its certificate wasn't trusted in
    /// [`SignIn::confirm_trust`](crate::SignIn::confirm_trust) or it ran past
    /// [`SIGN_IN_TIMEOUT`](crate::SIGN_IN_TIMEOUT), or a download was cancelled through its flag.
    Cancelled,
    /// A local error: reading or writing a file, the originals cache (already open elsewhere is
    /// [`io::ErrorKind::WouldBlock`](std::io::ErrorKind::WouldBlock)), or the OS keyring.
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unreachable(d) => write!(f, "Nextcloud server unreachable: {d}"),
            Error::Unauthorized => f.write_str("Nextcloud server rejected the app password (HTTP 401)"),
            Error::NotFound => f.write_str("file or folder not found on the Nextcloud server"),
            Error::CertificateChanged => f.write_str("Nextcloud server certificate doesn't match the pinned fingerprint"),
            Error::UnknownCertificate { fingerprint } => write!(f, "Nextcloud server certificate not trusted by the system (SHA-256 {fingerprint})"),
            Error::RateLimited => f.write_str("Nextcloud server busy or in maintenance mode"),
            Error::TooLarge => f.write_str("more data than the limit allows"),
            Error::Malformed(d) => write!(f, "malformed reply or value: {d}"),
            Error::Refused(d) => write!(f, "Nextcloud server refused the upload: {d}"),
            Error::InvalidAddress(d) => write!(f, "invalid Nextcloud server address: {d}"),
            Error::Cancelled => f.write_str("cancelled"),
            Error::Io(e) => write!(f, "local I/O error: {e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        Error::Io(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_keeps_the_details() {
        let fingerprint = Fingerprint([0xAB; 32]);
        assert!(Error::UnknownCertificate { fingerprint }.to_string().contains(&fingerprint.to_string()));
        for (e, detail) in [
            (Error::Unreachable("timed out".into()), "timed out"),
            (Error::Malformed("unexpected status 418".into()), "unexpected status 418"),
            (Error::Refused("the account is out of space".into()), "the account is out of space"),
            (Error::InvalidAddress("bad port".into()), "bad port"),
        ] {
            assert!(e.to_string().contains(detail), "{e}");
        }
    }

    #[test]
    fn io_error_has_source() {
        let e = Error::from(std::io::Error::other("boom"));
        assert!(e.to_string().contains("boom"), "{e}");
        assert!(std::error::Error::source(&e).is_some());
    }

    #[test]
    fn fingerprint_display_and_parse() {
        let f = Fingerprint([0xAB; 32]);
        let s = f.to_string();
        assert!(s.starts_with("AB:AB:"));
        assert_eq!(s.len(), 95);
        assert_eq!("ab".repeat(32).parse::<Fingerprint>().unwrap(), f);
        assert_eq!(s.parse::<Fingerprint>().unwrap(), f);
        assert!("ab:cd".parse::<Fingerprint>().is_err());
        assert!("zz".repeat(32).parse::<Fingerprint>().is_err());
    }

    #[test]
    fn fingerprint_of_is_sha256() {
        assert!(Fingerprint::of(b"").to_string().starts_with("E3:B0:C4:42:"));
    }

    #[test]
    fn fingerprint_serde_is_the_display_string() {
        let f = Fingerprint([0x01; 32]);
        let json = serde_json::to_string(&f).unwrap();
        assert_eq!(json, format!("\"{f}\""));
        assert_eq!(serde_json::from_str::<Fingerprint>(&json).unwrap(), f);
        assert!(serde_json::from_str::<Fingerprint>("\"nope\"").is_err());
    }
}
