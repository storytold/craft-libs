//! Chrome Web Bluetooth adapter for read-only Silhouette probes. The raw
//! transport is private so this cannot send arbitrary jobs from the browser.

use std::{
    cell::{Cell, RefCell},
    future::{Future, poll_fn},
    rc::Rc,
    task::{Poll, Waker},
};

use craft_plotter::gpgl::silhouette::VERSION_QUERY;
use js_sys::Reflect;
use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};
use web_sys::{
    BluetoothLeScanFilterInit, BluetoothRemoteGattCharacteristic as Characteristic, BluetoothRemoteGattServer as Server, Event, EventTarget,
    RequestDeviceOptions, Window,
};

use super::{
    AsyncTransport,
    ble_gatt::{INDICATE, MAX_REPLY, PACKET, SERVICE, WRITE},
    silhouette_ble_probe::{SilhouetteBleProbe, by_advertised_name, chooser_names, probe},
};
use crate::{DeviceRegistry, ESC_STATUS, MachineError};

const OP_TIMEOUT_MS: i32 = 5_000;
const CONNECT_TIMEOUT_MS: i32 = 20_000;

fn error(message: &str) -> MachineError {
    MachineError::Transport(format!("Web Bluetooth: {message}"))
}

// Keep the browser's diagnostic. A rejected GATT request does not necessarily
// mean the cutter is missing the service or characteristic.
fn browser_error(stage: &str, reason: &JsValue) -> MachineError {
    let details = ["name", "message"]
        .into_iter()
        .filter_map(|key| Reflect::get(reason, &JsValue::from_str(key)).ok()?.as_string())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(": ");
    if details.is_empty() {
        return error(stage);
    }
    let details: String = details.chars().take(320).collect();
    error(&format!("{stage} ({details})"))
}

thread_local! { static PROBE_ACTIVE: Cell<bool> = const { Cell::new(false) }; }

struct ProbeReservation;
impl ProbeReservation {
    fn acquire() -> Result<Self, MachineError> {
        if PROBE_ACTIVE.with(|active| active.replace(true)) { Err(error("a cutter check is already in progress")) } else { Ok(Self) }
    }
}
impl Drop for ProbeReservation {
    fn drop(&mut self) {
        PROBE_ACTIVE.with(|active| active.set(false));
    }
}

/// Request the browser's explicit chooser, confirm a built-in Silhouette BLE profile and read its
/// firmware/readiness. No job, registration, or motion commands are available
/// here. Call directly from a user gesture, before other awaits. A dismissed
/// chooser returns None. An unavailable browser API returns an export fallback.
pub async fn probe_silhouette_ble() -> Result<Option<SilhouetteBleProbe>, MachineError> {
    probe_with_filter(false).await
}

/// Restrict the chooser to models whose cutter service is already visible.
/// This excludes same-named Classic entries but can hide undiscovered LE services.
pub async fn probe_silhouette_ble_by_service() -> Result<Option<SilhouetteBleProbe>, MachineError> {
    probe_with_filter(true).await
}

async fn probe_with_filter(require_service: bool) -> Result<Option<SilhouetteBleProbe>, MachineError> {
    let _reservation = ProbeReservation::acquire()?;
    let window = web_sys::window().ok_or_else(|| error("use a browser window or export the file"))?;
    let bluetooth =
        window.navigator().bluetooth().ok_or_else(|| error("unavailable here. Use a browser with Web Bluetooth on HTTPS or localhost"))?;

    let registry = DeviceRegistry::builtin();
    let names = chooser_names(registry);
    if names.is_empty() {
        return Err(error("no supported cutter profiles are available; export the file instead"));
    }
    let filters: Vec<_> = names
        .iter()
        .flat_map(|name| {
            let exact = BluetoothLeScanFilterInit::new();
            exact.set_name(name);
            // Include the delimiter so a base model cannot match its Plus/Pro variants.
            let unit = BluetoothLeScanFilterInit::new();
            unit.set_name_prefix(&format!("{name}-"));
            if require_service {
                exact.set_services(&[SERVICE.into()]);
                unit.set_services(&[SERVICE.into()]);
            }
            [exact, unit]
        })
        .collect();
    let options = RequestDeviceOptions::new();
    options.set_filters(&filters);
    options.set_optional_services(&[SERVICE.into()]);
    let device = match bluetooth.request_device(&options).await {
        Ok(device) => device,
        Err(reason)
            if Reflect::get(&reason, &JsValue::from_str("name")).ok().and_then(|name| name.as_string()).as_deref() == Some("NotFoundError") =>
        {
            return Ok(None);
        }
        Err(_) => {
            return Err(error("the chooser could not grant access; verify browser permissions and try again"));
        }
    };
    let name = device.name();
    let model = name
        .as_deref()
        .and_then(|name| by_advertised_name(registry, name))
        .ok_or_else(|| error("the selected device has no unique supported Silhouette BLE profile"))?;
    let server = device.gatt().ok_or_else(|| error("the selected device has no GATT server"))?;
    if server.connected() {
        return Err(error("the device is already in use"));
    }
    let connection = Connection(server);
    deadline(&window, CONNECT_TIMEOUT_MS, connection.0.connect())
        .await?
        .map_err(|reason| browser_error("could not connect to the cutter", &reason))?;
    let service = deadline(&window, OP_TIMEOUT_MS, connection.0.get_primary_service_with_str(SERVICE))
        .await?
        .map_err(|reason| browser_error("could not open the cutter GATT service", &reason))?;
    let writer = deadline(&window, OP_TIMEOUT_MS, service.get_characteristic_with_str(WRITE))
        .await?
        .map_err(|reason| browser_error("could not open the write characteristic", &reason))?;
    let reader = deadline(&window, OP_TIMEOUT_MS, service.get_characteristic_with_str(INDICATE))
        .await?
        .map_err(|reason| browser_error("could not open the reply characteristic", &reason))?;

    let inbox = Rc::new(RefCell::new(Inbox::default()));
    let notifier_inbox = Rc::clone(&inbox);
    let notify = Listener::new(reader.clone().unchecked_into(), "characteristicvaluechanged", move |event| {
        let Some(data) = event.target().and_then(|target| target.dyn_into::<Characteristic>().ok()).and_then(|characteristic| characteristic.value())
        else {
            return;
        };
        if data.byte_length() == 0 {
            return;
        }
        let mut inbox = notifier_inbox.borrow_mut();
        if data.byte_length() > MAX_REPLY || inbox.reply.is_some() {
            inbox.failure = Some("unexpected cutter reply");
        } else {
            // DataView#getUint8 honors its own byte offset.
            inbox.reply = Some((0..data.byte_length()).map(|i| data.get_uint8(i)).collect());
        }
        inbox.wake();
    })?;
    let disconnection_inbox = Rc::clone(&inbox);
    let disconnected = Listener::new(device.unchecked_into(), "gattserverdisconnected", move |_| {
        let mut inbox = disconnection_inbox.borrow_mut();
        inbox.failure = Some("the cutter disconnected");
        inbox.wake();
    })?;
    deadline(&window, OP_TIMEOUT_MS, reader.start_notifications())
        .await?
        .map_err(|reason| browser_error("could not listen for cutter replies", &reason))?;
    let mut transport = ReadOnlyTransport { window, connection: Some(connection), writer, inbox, _notify: notify, _disconnected: disconnected };
    let result = probe(&mut transport, model).await;
    transport.disconnect().await?;
    result.map(Some)
}

struct Connection(Server);
impl Drop for Connection {
    fn drop(&mut self) {
        self.0.disconnect();
    }
}

struct Listener {
    target: EventTarget,
    kind: &'static str,
    callback: Closure<dyn FnMut(Event)>,
}
impl Listener {
    fn new(target: EventTarget, kind: &'static str, handler: impl FnMut(Event) + 'static) -> Result<Self, MachineError> {
        let callback = Closure::new(handler);
        target.add_event_listener_with_callback(kind, callback.as_ref().unchecked_ref()).map_err(|_| error("could not listen for cutter events"))?;
        Ok(Self { target, kind, callback })
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback(self.kind, self.callback.as_ref().unchecked_ref());
    }
}

#[derive(Default)]
struct Inbox {
    reply: Option<Vec<u8>>,
    failure: Option<&'static str>,
    waiter: Option<Waker>,
}
impl Inbox {
    fn wake(&mut self) {
        if let Some(waiter) = self.waiter.take() {
            waiter.wake();
        }
    }
}

struct ReadOnlyTransport {
    window: Window,
    connection: Option<Connection>,
    writer: Characteristic,
    inbox: Rc<RefCell<Inbox>>,
    _notify: Listener,
    _disconnected: Listener,
}

impl AsyncTransport for ReadOnlyTransport {
    async fn write(&mut self, bytes: &[u8]) -> Result<(), MachineError> {
        if bytes.len() > PACKET || ![VERSION_QUERY, ESC_STATUS.as_bytes()].contains(&bytes) {
            return Err(error("the browser probe only accepts firmware and readiness queries"));
        }
        {
            let inbox = self.inbox.borrow();
            if let Some(failure) = inbox.failure {
                return Err(error(failure));
            }
            if inbox.reply.is_some() {
                return Err(error("unexpected pending cutter reply"));
            }
        }
        let Some(connection) = self.connection.take() else {
            return Err(error("the connection is closed"));
        };
        let promise = self.writer.write_value_with_response_with_u8_slice(bytes).map_err(|_| error("could not write the probe"))?;
        deadline(&self.window, OP_TIMEOUT_MS, promise).await?.map_err(|reason| browser_error("could not send the query", &reason))?;
        self.connection = Some(connection);
        Ok(())
    }

    async fn read(&mut self) -> Result<Vec<u8>, MachineError> {
        let Some(connection) = self.connection.take() else {
            return Err(error("the connection is closed"));
        };
        let reply = poll_fn(|cx| {
            let mut inbox = self.inbox.borrow_mut();
            if let Some(failure) = inbox.failure {
                return Poll::Ready(Err(error(failure)));
            }
            if let Some(reply) = inbox.reply.take() {
                return Poll::Ready(Ok(reply));
            }
            inbox.waiter = Some(cx.waker().clone());
            Poll::Pending
        });
        let result = deadline(&self.window, OP_TIMEOUT_MS, reply).await??;
        self.connection = Some(connection);
        Ok(result)
    }

    async fn disconnect(&mut self) -> Result<(), MachineError> {
        self.connection = None;
        Ok(())
    }
}

struct Timer {
    window: Window,
    id: i32,
    _callback: Closure<dyn FnMut()>,
}
impl Drop for Timer {
    fn drop(&mut self) {
        self.window.clear_timeout_with_handle(self.id);
    }
}

pub(super) async fn deadline<F: IntoFuture>(window: &Window, ms: i32, operation: F) -> Result<F::Output, MachineError> {
    let expired = Rc::new(Cell::new(false));
    let waiter = Rc::new(RefCell::new(None::<Waker>));
    let callback_expired = Rc::clone(&expired);
    let callback_waiter = Rc::clone(&waiter);
    let callback = Closure::new(move || {
        callback_expired.set(true);
        if let Some(waiter) = callback_waiter.borrow_mut().take() {
            waiter.wake();
        }
    });
    let id = window
        .set_timeout_with_callback_and_timeout_and_arguments_0(callback.as_ref().unchecked_ref(), ms)
        .map_err(|_| error("could not schedule the cutter timeout"))?;
    let _timer = Timer { window: window.clone(), id, _callback: callback };
    let mut operation = std::pin::pin!(operation.into_future());
    poll_fn(|cx| {
        if expired.get() {
            return Poll::Ready(Err(error("cutter did not respond in time")));
        }
        *waiter.borrow_mut() = Some(cx.waker().clone());
        operation.as_mut().poll(cx).map(Ok)
    })
    .await
}
