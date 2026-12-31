//! Optional 3D mouse client for the foreground application using the macOS client framework.
//! No driver or SDK is needed at build time.
//!
//! The vendor describes [client selection](https://forum.3dconnexion.com/viewtopic.php?t=34846),
//! [button subscriptions](https://forum.3dconnexion.com/viewtopic.php?t=19371) and
//! [teardown order](https://forum.3dconnexion.com/viewtopic.php?t=4251).
//! These describe behaviour. The binary layout and callback lifetimes still need independent review.

use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use libloading::Library;

const FRAMEWORK: &str = "/Library/Frameworks/3DconnexionClient.framework/3DconnexionClient";
type Message = extern "C" fn(u32, u32, *const c_void);
type Device = extern "C" fn(u32);
type Install = unsafe extern "C" fn(Message, Device, Device, bool) -> i16;
type Register = unsafe extern "C" fn(u32, *mut u8, u16, u32) -> u16;
type ButtonMask = unsafe extern "C" fn(u16, u32);
type Unregister = unsafe extern "C" fn(u16);
type Cleanup = unsafe extern "C" fn();

/// One owned report. The driver owns the original packed buffer only during its callback.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Report {
    /// Translation and rotation, in the driver's axis order.
    Axes([i16; 6]),
    /// Current button mask.
    Buttons(u32),
    /// Device added or removed. Discard previously held motion and buttons.
    Device {
        /// True for an arrival, false for a removal.
        connected: bool,
    },
}

type Handler = Arc<dyn Fn(Report) + Send + Sync>;

// The native callbacks have no user-data argument. Keep one live registration per process.
// No foreign call or application callback runs while either mutex is held.
static REGISTERED: AtomicBool = AtomicBool::new(false);
static LISTENER: Mutex<Option<(u16, Handler)>> = Mutex::new(None);

struct Registration;

impl Drop for Registration {
    fn drop(&mut self) {
        REGISTERED.store(false, Ordering::Release);
    }
}

/// A single foreground client. Create and drop it on the host's event loop thread.
pub struct Client {
    id: u16,
    unregister: Unregister,
    cleanup: Cleanup,
    _library: Library,
    _name: Box<[u8; 256]>,
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
    _registration: Registration,
}

impl Client {
    /// Register the bundle signature and application name, taking the six axes and first
    /// two buttons. Returns Ok(None) when no framework is installed. The handler runs
    /// on a driver thread and should only publish input and wake the event loop.
    pub fn open(signature: [u8; 4], app: &str, handler: impl Fn(Report) + Send + Sync + 'static) -> Result<Option<Self>, String> {
        Self::open_with_buttons(signature, app, 3, handler)
    }

    /// Register the six axes and request the indicated device buttons for an application
    /// with configurable bindings. The driver still controls which presses it forwards.
    pub fn open_with_buttons(
        signature: [u8; 4],
        app: &str,
        button_mask: u32,
        handler: impl Fn(Report) + Send + Sync + 'static,
    ) -> Result<Option<Self>, String> {
        if !Path::new(FRAMEWORK).is_file() {
            return Ok(None);
        }
        let mut name = pascal_name(app)?;
        if REGISTERED.swap(true, Ordering::AcqRel) {
            return Err("3D mouse client already registered".into());
        }
        let registration = Registration;
        // SAFETY: Load only the installed framework. Resolve the required symbols
        // before installing callbacks. Keep both the Pascal string and library alive
        // until unregistration. The callbacks themselves have static lifetime.
        unsafe {
            let library = Library::new(FRAMEWORK).map_err(|e| e.to_string())?;
            let install: Install = *library.get(b"SetConnexionHandlers").map_err(|e| e.to_string())?;
            let register: Register = *library.get(b"RegisterConnexionClient").map_err(|e| e.to_string())?;
            let mask: ButtonMask = *library.get(b"SetConnexionClientButtonMask").map_err(|e| e.to_string())?;
            let unregister: Unregister = *library.get(b"UnregisterConnexionClient").map_err(|e| e.to_string())?;
            let cleanup: Cleanup = *library.get(b"CleanupConnexionHandlers").map_err(|e| e.to_string())?;
            let result = install(message, added, removed, true);
            if result != 0 {
                return Err(format!("handler setup failed ({result})"));
            }
            let id = register(u32::from_be_bytes(signature), name.as_mut_ptr(), 1, 0x3f03);
            if id == 0 {
                cleanup();
                return Err("registration failed".into());
            }
            mask(id, button_mask);
            *LISTENER.lock().unwrap_or_else(|e| e.into_inner()) = Some((id, Arc::new(with_presence(handler))));
            Ok(Some(Self { id, unregister, cleanup, _library: library, _name: name, _thread: std::marker::PhantomData, _registration: registration }))
        }
    }

    /// Returns zero because registration does not query a hardware identifier.
    /// Observe [`Report::Device`] for connection changes.
    pub fn device(&self) -> u32 {
        0
    }
}

// A controller already attached at launch can send input without an arrival event.
// Announce it before the first report so a host's connection reset keeps that input.
fn with_presence(handler: impl Fn(Report)) -> impl Fn(Report) {
    let connected = AtomicBool::new(false);
    move |report| {
        if let Report::Device { connected: present } = report {
            connected.store(present, Ordering::Relaxed);
        } else if !connected.swap(true, Ordering::Relaxed) {
            handler(Report::Device { connected: true });
        }
        handler(report);
    }
}

fn pascal_name(app: &str) -> Result<Box<[u8; 256]>, String> {
    if app.is_empty() || app.len() > 255 || !app.is_ascii() || app.as_bytes().contains(&0) {
        return Err("expected a nonempty ASCII application name of at most 255 bytes".into());
    }
    let mut name = Box::new([0; 256]);
    name[0] = app.len() as u8;
    name[1..=app.len()].copy_from_slice(app.as_bytes());
    Ok(name)
}

impl Drop for Client {
    fn drop(&mut self) {
        let listener = LISTENER.lock().unwrap_or_else(|e| e.into_inner()).take();
        // SAFETY: This client owns the unique registration and the library remains
        // loaded while the driver stops its callbacks. No receiver lock is held.
        unsafe {
            (self.unregister)(self.id);
            (self.cleanup)();
        }
        drop(listener);
    }
}

fn publish(id: u16, report: Report) {
    let Ok(listener) = LISTENER.lock() else { return };
    let Some((registered, handler)) = listener.as_ref() else { return };
    if id != *registered && !matches!(report, Report::Device { .. }) {
        return;
    }
    let handler = handler.clone();
    drop(listener);
    // A host panic must not unwind through the C callback boundary.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || handler(report)));
}

extern "C" fn added(_product: u32) {
    publish(0, Report::Device { connected: true });
}

extern "C" fn removed(_product: u32) {
    publish(0, Report::Device { connected: false });
}

extern "C" fn message(_product: u32, kind: u32, data: *const c_void) {
    if kind != u32::from_be_bytes(*b"3dSR") || data.is_null() {
        return;
    }
    // SAFETY: This requires the device-state tag to guarantee a live, two-byte-packed
    // report with initialized fields through the axes or button mask respectively.
    // Copy the fields without assuming natural alignment. No pointer escapes the callback.
    let (id, report) = unsafe {
        let p = data.cast::<u8>();
        let id = p.add(2).cast::<u16>().read_unaligned();
        let report = match p.add(4).cast::<u16>().read_unaligned() {
            2 => Report::Buttons(p.add(44).cast::<u32>().read_unaligned()),
            3 => Report::Axes(p.add(30).cast::<[i16; 6]>().read_unaligned()),
            _ => return,
        };
        (id, report)
    };
    publish(id, report);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_device_notifications_can_bypass_the_registered_client() {
        let (send, recv) = std::sync::mpsc::channel();
        let sink: Handler = Arc::new(move |event| {
            let _ = send.send(event);
        });
        *LISTENER.lock().unwrap() = Some((7, sink));
        added(0);
        publish(0, Report::Buttons(1));
        publish(8, Report::Axes([1; 6]));
        publish(7, Report::Buttons(2));
        removed(0);
        LISTENER.lock().unwrap().take();
        publish(7, Report::Buttons(4));
        assert!(matches!(
            recv.try_iter().collect::<Vec<_>>().as_slice(),
            [Report::Device { connected: true }, Report::Buttons(2), Report::Device { connected: false }]
        ));
    }

    #[test]
    fn attached_devices_are_announced_before_input_without_resetting_every_report() {
        let reports = std::cell::RefCell::new(Vec::new());
        let send = with_presence(|report| reports.borrow_mut().push(report));
        send(Report::Axes([1; 6]));
        send(Report::Buttons(1));
        send(Report::Device { connected: false });
        send(Report::Buttons(2));
        assert!(matches!(
            reports.borrow().as_slice(),
            [
                Report::Device { connected: true },
                Report::Axes(_),
                Report::Buttons(1),
                Report::Device { connected: false },
                Report::Device { connected: true },
                Report::Buttons(2),
            ]
        ));
    }

    #[test]
    fn a_driver_name_keeps_its_length_without_truncating_or_wrapping() {
        for name in ["Editor", "Drawing App", &"x".repeat(255)] {
            let bytes = pascal_name(name).unwrap();
            assert_eq!(&bytes[1..=usize::from(bytes[0])], name.as_bytes());
        }
        assert!(pascal_name(&"x".repeat(256)).is_err());
        assert!(pascal_name("a\0b").is_err());
    }
}
