//! A question between the connection and the request that uses it.
use std::{error::Error, fmt};
use ureq::unversioned::transport::{ConnectionDetails, Connector, Transport};

/// Asks once more whether the request is wanted, as the last link of the client's connectors. The
/// connection is there by then, the TLS handshake of an HTTPS address is done, and nothing of the
/// request was written. With a proxy it asks twice: when the proxy is connected, and when the service
/// is connected through it.
///
/// A refusal is the client's [`ureq::Error::Other`] with the reason in it.
pub(crate) struct LastLook<F>(pub F);

impl<F> fmt::Debug for LastLook<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LastLook").finish_non_exhaustive()
    }
}

impl<In, E, F> Connector<In> for LastLook<F>
where
    In: Transport,
    E: Error + Send + Sync + 'static,
    F: Fn() -> Result<(), E> + Send + Sync + 'static,
{
    type Out = In;

    fn connect(&self, _: &ConnectionDetails<'_>, connection: Option<In>) -> Result<Option<In>, ureq::Error> {
        (self.0)().map_err(|refused| ureq::Error::Other(Box::new(refused)))?;
        Ok(connection)
    }
}
