//! Browser USB bulk byte pipe using the WebUSB backend of the native USB
//! library. No protocol, document, or UI code is duplicated here.

use nusb::descriptors::TransferType;
use nusb::transfer::{Buffer, Bulk, Direction, In, Out};
use nusb::{DeviceSelector, Endpoint, Interface};

use super::{AsyncTransport, PACKET_BYTES, async_transport::model_usb_ids};
use crate::MachineError;

const READ_BYTES: usize = 4096;

fn transport(context: &str, error: impl std::fmt::Display) -> MachineError {
    MachineError::Transport(format!("WebUSB {context}: {error}"))
}

struct Session {
    interface: Interface,
    reader: Endpoint<Bulk, In>,
    writer: Endpoint<Bulk, Out>,
    read_size: usize,
}

/// A chooser-granted connection to a built-in Silhouette USB cutter profile.
/// This adapter is not enabled in the browser app; listed profiles and actual
/// browser/OS device access still require hardware verification.
pub struct WebUsbTransport {
    session: Option<Session>,
}

impl WebUsbTransport {
    /// Built-in models accepted by the exact USB chooser.
    pub fn models() -> impl Iterator<Item = &'static crate::Capabilities> {
        crate::DeviceRegistry::builtin().machines().iter().filter(|model| model_usb_ids(&model.id).is_some())
    }

    /// Request one exact model using the browser's permission chooser. Start
    /// polling this future directly from a user gesture, before other awaits.
    /// Does not send a device protocol command. Returns None if the chooser
    /// did not grant a device.
    pub async fn request(model_id: &str) -> Result<Option<Self>, MachineError> {
        let (vid, pid) = model_usb_ids(model_id).ok_or_else(|| MachineError::Unsupported("this cutter is not a WebUSB candidate".into()))?;
        let selectors = [DeviceSelector::all().with_vid_pid(vid, pid)];
        let info = nusb::request_device(&selectors).await.map_err(|err| transport("chooser", err))?;
        let Some(info) = info else { return Ok(None) };
        if (info.vendor_id(), info.product_id()) != (vid, pid) {
            return Err(transport("chooser", "selected device does not match the requested cutter"));
        }
        let device = info.open().await.map_err(|err| transport("open", err))?;
        if device.active_configuration().is_err() {
            let mut configs = device.configurations();
            let config = configs.next().map(|cfg| cfg.configuration_value());
            let Some(config) = config.filter(|_| configs.next().is_none()) else {
                return Err(transport("configuration", "no single USB configuration to select"));
            };
            device.set_configuration(config).await.map_err(|err| transport("configuration", err))?;
        }
        // A browser claim cannot be cancelled. Finish polling even if the caller
        // goes away so nusb constructs an Interface whose Drop releases the claim.
        let (sender, receiver) = futures_channel::oneshot::channel();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = sender.send(device.claim_interface(0).await);
        });
        let interface = receiver.await.map_err(|err| transport("claim task", err))?.map_err(|err| transport("claim interface 0", err))?;
        let mut addresses = (None, None);
        if let Some(desc) = interface.descriptor() {
            for ep in desc.endpoints().filter(|ep| ep.transfer_type() == TransferType::Bulk) {
                let address = match ep.direction() {
                    Direction::Out => &mut addresses.0,
                    Direction::In => &mut addresses.1,
                };
                if address.replace(ep.address()).is_some() {
                    return Err(transport("interface", "more than one bulk endpoint in a direction"));
                }
            }
        }
        let (Some(write), Some(read)) = addresses else {
            return Err(transport("interface", "no bulk IN/OUT pair on interface 0"));
        };
        let writer = interface.endpoint::<Bulk, Out>(write).map_err(|err| transport("bulk OUT", err))?;
        let reader = interface.endpoint::<Bulk, In>(read).map_err(|err| transport("bulk IN", err))?;
        let packet = reader.max_packet_size();
        if !(1..=READ_BYTES).contains(&packet) {
            return Err(transport("bulk IN", "invalid maximum packet size"));
        }
        let read_size = READ_BYTES.div_ceil(packet) * packet;
        Ok(Some(Self { session: Some(Session { interface, reader, writer, read_size }) }))
    }

    // Move the whole session into each transfer future: if it is cancelled or
    // completes with an error, no later transfer can reuse a possibly stale
    // completion. WebUSB cannot cancel individual outstanding transfers.
    fn take_session(&mut self) -> Result<Session, MachineError> {
        self.session.take().ok_or_else(|| transport("transfer", "disconnected"))
    }
}

impl AsyncTransport for WebUsbTransport {
    async fn write(&mut self, bytes: &[u8]) -> Result<(), MachineError> {
        if bytes.len() > *PACKET_BYTES.end() {
            return Err(transport("write", "packet too large"));
        }
        let mut session = self.take_session()?;
        if !bytes.is_empty() {
            session.writer.submit(Buffer::from(bytes));
            let completion = session.writer.next_complete().await;
            completion.status.map_err(|err| transport("write", err))?;
            if completion.actual_len != bytes.len() {
                return Err(transport("write", "short write; reconnect before retrying"));
            }
        }
        self.session = Some(session);
        Ok(())
    }

    async fn read(&mut self) -> Result<Vec<u8>, MachineError> {
        let mut session = self.take_session()?;
        session.reader.submit(Buffer::new(session.read_size));
        let completion = session.reader.next_complete().await;
        let bytes = completion.into_result().map_err(|err| transport("read", err))?.into_vec();
        self.session = Some(session);
        Ok(bytes)
    }

    async fn disconnect(&mut self) -> Result<(), MachineError> {
        let Some(Session { interface, reader, writer, .. }) = self.session.take() else {
            return Ok(());
        };
        drop(reader);
        drop(writer);
        interface.release().await.map_err(|err| transport("release", err))
    }
}
