//! What can go wrong, in terms an app can act on.
use craft_suite_account::Secret;
use std::fmt;

/// What an app can do about an [`Error`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// ArtCraft did not accept the session. The person signs in again.
    Auth,
    /// Too many requests. [`Error::retry_after_secs`] says how long to wait, when the server did.
    RateLimited,
    /// The request itself is wrong, such as a service address this crate does not send to.
    InvalidRequest,
    /// ArtCraft could not be reached.
    Network,
    /// ArtCraft failed or sent something unusable.
    Provider,
    /// The saved sign-in could not be read, written or removed.
    Storage,
    /// The saved sign-in is not usable and will not be later. Remove it with
    /// [`crate::ArtCraftAccount::forget_unreadable`] before the next sign-in.
    Damaged,
    /// The call cannot be made as the program is set up now.
    Internal,
    /// A [`crate::CancelToken`] stopped the call.
    Cancelled,
    /// The folder or the picture is no longer there, or this account may no longer see it.
    Gone,
    /// The session belongs to another account than the list being read. Clear the list and read the
    /// first page.
    OtherAccount,
    /// ArtCraft gave an address for a picture that this crate does not download from.
    UnknownAddress,
    /// The picture has more bytes or more pixels than this crate accepts.
    TooLarge,
    /// The file is damaged or is not a picture of a kind in [`crate::PictureFormat`].
    NotAPicture,
}

/// A failure. The message is in English, is for people and holds no session and no picture address.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    /// How long the server asked to wait.
    pub retry_after_secs: Option<u64>,
}

impl Error {
    /// An error with no waiting time.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), retry_after_secs: None }
    }

    /// The same error with every one of `secrets` taken out of its message.
    pub(crate) fn hiding(mut self, secrets: &[&Secret]) -> Self {
        for secret in secrets.iter().filter(|s| !s.is_empty()) {
            self.message = self.message.replace(secret.expose(), "[hidden]");
        }
        self
    }

    /// Asking the same thing again may work.
    pub(crate) fn may_pass(&self) -> bool {
        matches!(self.kind, ErrorKind::RateLimited | ErrorKind::Network | ErrorKind::Provider)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}
