//! Where the account service is and how long to wait for it.
use crate::{
    clock::{Clock, SystemClock},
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
    /// How long one request may take in all.
    pub request_timeout: Duration,
    /// The time a sign-in waits by.
    pub clock: Arc<dyn Clock>,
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
            clock: Arc::new(SystemClock::default()),
        }
    }

    /// Whether the service runs on this computer. Any other address than the ArtCraft service is
    /// refused.
    pub(crate) fn is_local(&self) -> Result<bool, Error> {
        if self.base == SERVICE {
            return Ok(false);
        }
        let address = self.base.strip_prefix("http://").and_then(|rest| rest.parse::<SocketAddr>().ok());
        if address.is_some_and(|address| address.ip().is_loopback()) {
            Ok(true)
        } else {
            Err(Error::new(ErrorKind::InvalidRequest, "the ArtCraft account address is not the ArtCraft service"))
        }
    }
}
