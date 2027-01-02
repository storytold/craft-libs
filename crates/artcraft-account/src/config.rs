//! Where the account service is and how long to wait for it.
use crate::{
    clock::{Clock, SystemClock},
    craft_id::{CraftIdClient, SignInWay},
    error::{Error, ErrorKind},
};
use std::{net::SocketAddr, sync::Arc, time::Duration};

/// The only remote address a session is sent to, and the service the shared account store files it under.
pub(crate) const SERVICE: &str = "https://api.storyteller.ai";

/// Settings for [`crate::ArtCraftAccount`]. The default talks to the ArtCraft service.
#[derive(Clone)]
#[non_exhaustive]
pub struct AccountConfig {
    /// The ArtCraft service, or for tests an address on this computer such as `http://127.0.0.1:8080`.
    pub base: String,
    /// How long to wait for a connection.
    pub connect_timeout: Duration,
    /// How long one request may take in all, the download of a small picture included.
    pub request_timeout: Duration,
    /// How long the download of one whole picture may take in all.
    pub download_timeout: Duration,
    /// How long the request that makes a picture may take in all. ArtCraft calls the model during it.
    pub generate_timeout: Duration,
    /// How long the download of a picture made here may take in all.
    pub made_picture_timeout: Duration,
    /// The time a sign-in waits by, and the age of a session check in the library.
    pub clock: Arc<dyn Clock>,
    /// The way the next sign-in goes. A sign-in that is saved goes on working after a change: the
    /// saved one says which way it came from.
    pub sign_in: SignInWay,
    /// The app's registration at Craft ID. [`SignInWay::CraftId`] needs it, and so does a saved sign-in
    /// that came from there, also while [`Self::sign_in`] is [`SignInWay::Website`].
    pub craft_id: Option<CraftIdClient>,
}

impl Default for AccountConfig {
    fn default() -> Self {
        Self::new(SERVICE)
    }
}

impl AccountConfig {
    /// The default settings for the service at `base`.
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            base: base.into(),
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(20),
            download_timeout: Duration::from_secs(120),
            generate_timeout: Duration::from_secs(180),
            made_picture_timeout: Duration::from_secs(600),
            clock: Arc::new(SystemClock::default()),
            sign_in: SignInWay::default(),
            craft_id: None,
        }
    }

    /// Whether the service runs on this computer. Any other address than the ArtCraft service is
    /// refused.
    pub(crate) fn is_local(&self) -> Result<bool, Error> {
        if self.base == SERVICE {
            return Ok(false);
        }
        if self.base.strip_prefix("http://").is_some_and(is_this_computer) {
            Ok(true)
        } else {
            Err(Error::new(ErrorKind::InvalidRequest, "the ArtCraft account address is not the ArtCraft service"))
        }
    }
}

/// Whether `host` is an address and port of this computer, such as `127.0.0.1:8080`.
pub(crate) fn is_this_computer(host: &str) -> bool {
    host.parse::<SocketAddr>().is_ok_and(|address| address.ip().is_loopback())
}
