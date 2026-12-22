//! Bluetooth Classic Serial Port Profile (SPP) via Web Serial.
//! https://developer.chrome.com/blog/serial-over-bluetooth
use crate::{ETX, MachineError};

fn error(message: &str) -> MachineError {
    MachineError::Transport(format!("Web Serial: {message}"))
}

const LIMIT: usize = 64;

// Stream reads can split a reply anywhere. Reject extra frames before the next query.
fn append(reply: &mut Vec<u8>, chunk: &[u8]) -> Result<bool, MachineError> {
    if chunk.is_empty() || chunk.len() > LIMIT.saturating_sub(reply.len()) {
        return Err(error("empty or oversized serial reply"));
    }
    reply.extend_from_slice(chunk);
    match chunk.iter().position(|b| *b == ETX) {
        Some(i) if i + 1 == chunk.len() => Ok(true),
        Some(_) => Err(error("unexpected data after the cutter reply")),
        None => Ok(false),
    }
}

#[cfg(target_arch = "wasm32")]
pub use browser::{classic_models, probe_silhouette_classic};

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::{LIMIT, append, error};
    use crate::transport::{AsyncTransport, SilhouetteBleProbe, silhouette_ble_probe::probe, web_bluetooth::deadline};
    use crate::{DeviceRegistry, ESC_STATUS, MachineError, MakeConnection, Support};
    use craft_plotter::gpgl::silhouette::VERSION_QUERY;
    use js_sys::{Array, Promise, Reflect, Uint8Array};
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::spawn_local;
    use web_sys::{ReadableStreamDefaultReader, SerialOptions, SerialPort, SerialPortFilter, SerialPortRequestOptions, WritableStreamDefaultWriter};

    const SPP: &str = "00001101-0000-1000-8000-00805f9b34fb";
    const SERVICE: &str = "bluetoothServiceClassId";

    fn open_error(reason: JsValue) -> MachineError {
        let name = Reflect::get(&reason, &"name".into()).ok().and_then(|n| n.as_string());
        match name.as_deref() {
            Some("InvalidStateError") => {
                error("InvalidStateError. This port is already open or changing state. Close other cutter sessions and retry.")
            }
            Some("NetworkError") => error(
                "NetworkError. The browser could not open the paired port. Close other cutter apps and tabs, then reconnect the cutter and try again.",
            ),
            Some("SecurityError" | "NotAllowedError") => error("Serial access was blocked. Check site permissions and try again."),
            _ => error("Could not open the paired port. Check the cutter connection and close other cutter sessions."),
        }
    }

    /// Built-in profiles eligible for the paired serial port check.
    pub fn classic_models() -> impl Iterator<Item = &'static crate::Capabilities> {
        DeviceRegistry::builtin().machines().iter().filter(|m| {
            m.support == Support::Supported
                && m.protocol.is_silhouette()
                && m.bluetooth == Some(true)
                && m.make_connections.contains(&MakeConnection::BluetoothClassic)
                && m.firmware.is_some()
        })
    }

    /// Call from a user gesture. The browser exposes the service, but no model
    /// or address. Require the selected profile to match before asking status.
    pub async fn probe_silhouette_classic(model_id: &str, progress: impl Fn(&str)) -> Result<Option<SilhouetteBleProbe>, MachineError> {
        let model = classic_models().find(|m| m.id == model_id).ok_or_else(|| error("choose a supported Bluetooth Classic cutter"))?;
        let window = web_sys::window().ok_or_else(|| error("a browser window is required"))?;
        let serial = window.navigator().serial();
        if serial.is_null() || serial.is_undefined() {
            return Err(error("use a browser with Bluetooth Classic serial support on HTTPS or localhost"));
        }
        // web-sys does not yet expose the Bluetooth fields of these dictionaries.
        let filter = SerialPortFilter::new();
        Reflect::set(&filter, &SERVICE.into(), &SPP.into()).map_err(|_| error("cannot filter serial ports"))?;
        let options = SerialPortRequestOptions::new();
        options.set_filters(&[filter]);
        let port = match serial.request_port_with_options(&options).await {
            Ok(port) => port,
            Err(e) if Reflect::get(&e, &"name".into()).ok().and_then(|n| n.as_string()).as_deref() == Some("NotFoundError") => {
                return Ok(None);
            }
            Err(_) => return Err(error("cannot request a paired serial port")),
        };
        if Reflect::get(&port.get_info(), &SERVICE.into()).ok().and_then(|v| v.as_string()).as_deref() != Some(SPP) {
            return Err(error("choose a paired Bluetooth Classic serial port"));
        }
        progress("Opening the paired Bluetooth Classic port…");
        // A late successful open must still close if the caller cancels or times out.
        let (tx, rx) = futures_channel::oneshot::channel();
        spawn_local(async move {
            let result = port.open(&SerialOptions::new(9600)).await.map(|_| Session(Some(port))).map_err(open_error);
            let _ = tx.send(result);
        });
        let mut session = deadline(&window, 20_000, rx)
            .await
            .map_err(|_| error("opening the port timed out. Close other cutter tabs or apps, check that the cutter is on, then try again."))?
            .map_err(|_| error("opening the port was interrupted"))??;
        progress("Reading cutter firmware and readiness…");
        let result = deadline(&window, 10_000, probe(&mut session, model)).await.map_err(|_| error("the cutter did not reply in time"));
        progress("Closing the serial port…");
        deadline(&window, 5_000, session.disconnect()).await.map_err(|_| error("closing the port timed out"))??;
        result?.map(Some)
    }

    struct Session(Option<SerialPort>);
    impl Session {
        fn port(&self) -> Result<&SerialPort, MachineError> {
            self.0.as_ref().ok_or_else(|| error("port is closed"))
        }
    }
    impl Drop for Session {
        fn drop(&mut self) {
            if let Some(port) = self.0.take() {
                spawn_local(async move {
                    let _ = port.close().await;
                });
            }
        }
    }
    struct Reader(ReadableStreamDefaultReader);
    impl Drop for Reader {
        fn drop(&mut self) {
            self.0.release_lock();
        }
    }
    struct Writer(WritableStreamDefaultWriter);
    impl Drop for Writer {
        fn drop(&mut self) {
            self.0.release_lock();
        }
    }
    impl AsyncTransport for Session {
        async fn write(&mut self, bytes: &[u8]) -> Result<(), MachineError> {
            if ![VERSION_QUERY, ESC_STATUS.as_bytes()].contains(&bytes) {
                return Err(error("only firmware and readiness queries are allowed"));
            }
            if bytes == ESC_STATUS.as_bytes() {
                // An already queued read settles ahead of the sentinel. If the
                // queue is empty, releasing the reader rejects the pending read,
                // whose rejection is handled by race. Never consume the next reply.
                let reader =
                    Reader(ReadableStreamDefaultReader::new(&self.port()?.readable()).map_err(|_| error("cannot check pending serial data"))?);
                let pending = Array::of2(&reader.0.read(), &JsValue::UNDEFINED);
                let first = Promise::race(&pending).await.map_err(|_| error("serial port failed before readiness"))?;
                if !first.is_undefined() {
                    return Err(error("unexpected serial data before readiness"));
                }
            }
            let writer = Writer(WritableStreamDefaultWriter::new(&self.port()?.writable()).map_err(|_| error("cannot acquire serial writer"))?);
            writer.0.write_with_chunk(&Uint8Array::from(bytes)).await.map_err(|_| error("serial write failed"))?;
            Ok(())
        }
        async fn read(&mut self) -> Result<Vec<u8>, MachineError> {
            let reader = Reader(ReadableStreamDefaultReader::new(&self.port()?.readable()).map_err(|_| error("cannot acquire serial reader"))?);
            let mut reply = Vec::new();
            loop {
                let read = reader.0.read().await.map_err(|_| error("serial read failed"))?;
                let chunk = Reflect::get(&read, &JsValue::from_str("value"))
                    .ok()
                    .and_then(|v| v.dyn_into::<Uint8Array>().ok())
                    .ok_or_else(|| error("serial port closed before the reply"))?;
                if chunk.length() as usize > LIMIT {
                    return Err(error("oversized serial reply"));
                }
                if append(&mut reply, &chunk.to_vec())? {
                    return Ok(reply);
                }
            }
        }
        async fn disconnect(&mut self) -> Result<(), MachineError> {
            let Some(port) = self.0.take() else {
                return Ok(());
            };
            // A UI deadline must not drop the owner of an in-flight close.
            // On rejection Session::drop makes a final cleanup attempt.
            let (tx, rx) = futures_channel::oneshot::channel();
            spawn_local(async move {
                let mut owner = Session(Some(port.clone()));
                let closed = port.close().await;
                if closed.is_ok() {
                    owner.0 = None;
                }
                let _ = tx.send(closed);
            });
            rx.await.map_err(|_| error("closing the port was interrupted"))?.map_err(|_| error("could not close the port"))?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn serial_frames_span_reads_but_reject_trailing_or_excess_bytes() {
        let mut reply = Vec::new();
        assert!(!append(&mut reply, b"CAMEO 4 V1.").unwrap());
        assert!(append(&mut reply, b"20\x03").unwrap());
        assert_eq!(reply, b"CAMEO 4 V1.20\x03");
        assert!(append(&mut Vec::new(), b"0\x031\x03").is_err());
        assert!(append(&mut vec![b'a'; LIMIT], &[ETX]).is_err());
    }
}
