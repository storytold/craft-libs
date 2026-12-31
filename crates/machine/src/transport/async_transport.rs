//! Awaitable byte pipes for event-loop-bound transports. The desktop send
//! sessions still use the synchronous Transport API.

use std::future::Future;

use crate::MachineError;

/// An interactive transport with no blocking calls. Transfer boundaries need
/// not match protocol reply boundaries. A caller accumulates successive reads
/// until the existing protocol parser has the bytes it needs.
pub trait AsyncTransport {
    /// Write exactly these bytes, or fail without retrying a partial transfer.
    fn write(&mut self, bytes: &[u8]) -> impl Future<Output = Result<(), MachineError>>;
    /// Read the next chunk of bytes without blocking the browser event loop.
    fn read(&mut self) -> impl Future<Output = Result<Vec<u8>, MachineError>>;
    /// Release the session. This does not revoke browser permission.
    fn disconnect(&mut self) -> impl Future<Output = Result<(), MachineError>>;
}

/// Exact built-in Silhouette USB profiles; do not pass a wildcard filter
/// or let an imported profile change the browser chooser's scope.
#[cfg(any(test, all(feature = "webusb", target_arch = "wasm32")))]
pub(super) fn model_usb_ids(model_id: &str) -> Option<(u16, u16)> {
    use crate::{DeviceRegistry, MakeConnection, Support, USB_VENDORS};

    let caps = DeviceRegistry::builtin().by_id(model_id)?;
    let (vid, pid) = caps.usb_ids()?;
    (caps.support == Support::Supported
        && caps.protocol.is_silhouette()
        && caps.make_connections.contains(&MakeConnection::Usb)
        && USB_VENDORS.contains(&vid))
    .then_some((vid, pid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MockTransport, Transport};

    impl AsyncTransport for MockTransport {
        async fn write(&mut self, bytes: &[u8]) -> Result<(), MachineError> {
            Transport::write(self, bytes).map(|_| ())
        }

        async fn read(&mut self) -> Result<Vec<u8>, MachineError> {
            if self.closed {
                return Err(MachineError::Transport("mock: closed".into()));
            }
            Ok(self.replies.pop_front().unwrap_or_default())
        }

        async fn disconnect(&mut self) -> Result<(), MachineError> {
            self.close()
        }
    }

    #[test]
    fn webusb_candidates_come_from_exact_built_in_usb_cutter_profiles() {
        assert_eq!(model_usb_ids("cameo-4"), Some((0x0b4d, 0x1137)));
        assert_eq!(model_usb_ids("cameo-5-alpha"), Some((0x3844, 1)));
        for excluded in ["cricut-explore-3", "grbl-laser", "curio", "generic-hpgl", "unknown"] {
            assert!(model_usb_ids(excluded).is_none(), "{excluded}");
        }
    }

    #[test]
    fn async_transport_preserves_bytes_and_releases_session() {
        let mut mock = MockTransport::with_replies(&[&[0xfc, 0], &[1, 2]]);
        {
            let mut test = std::pin::pin!(async {
                AsyncTransport::write(&mut mock, &[0, 1, 0xfd]).await.unwrap();
                assert_eq!(AsyncTransport::read(&mut mock).await.unwrap(), [0xfc, 0]);
                assert_eq!(AsyncTransport::read(&mut mock).await.unwrap(), [1, 2]);
                mock.disconnect().await.unwrap();
                assert!(AsyncTransport::read(&mut mock).await.is_err());
                assert!(AsyncTransport::write(&mut mock, &[1]).await.is_err());
            });
            assert!(test.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())).is_ready());
        }
        assert_eq!(mock.written, [0, 1, 0xfd]);
    }
}
