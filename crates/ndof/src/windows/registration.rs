//! Identify a foreground native client to the optional Windows driver. A direct HID
//! reader alone can receive both motion and emulated wheel turns for one gesture.
//! The legacy automation interface is optional. HID remains the sole motion source.
//! See <https://forum.3dconnexion.com/viewtopic.php?t=40644> and
//! <https://forum.3dconnexion.com/viewtopic.php?t=53727>.

use std::cell::Cell;
use std::marker::PhantomData;
use std::rc::Rc;
use winsafe::{self as w, co, prelude::*};

#[derive(Default)]
pub(super) struct Registration {
    requested: Cell<bool>,
    connection: Cell<Option<Connection>>,
}

impl Registration {
    pub(super) fn update(&self, wanted: bool) {
        self.update_with(wanted, Connection::open);
    }

    fn update_with(&self, wanted: bool, open: impl FnOnce() -> Option<Connection>) {
        if self.requested.replace(wanted) == wanted {
            return;
        }
        // Focus belongs to the application, even over a disabled panel or a popup.
        // Try once per activation so missing drivers never get polled every frame.
        let connection = wanted.then(open).flatten();
        self.connection.set(connection);
    }
}

struct Connection {
    device: w::IDispatch,
    // Release the interface before uninitializing COM. Both belong to the UI
    // thread, which pumps the window messages for this single-threaded apartment.
    _apartment: w::guard::CoUninitializeGuard,
    _ui_thread: PhantomData<Rc<()>>,
}

impl Connection {
    fn open() -> Option<Self> {
        // Check the local class registration first. Don't ask COM to resolve an
        // unknown name on systems without the optional driver.
        let _key = w::HKEY::CLASSES_ROOT.RegOpenKeyEx(Some(r"TDxInput.Device\CLSID"), co::REG_OPTION::NON_VOLATILE, co::KEY::QUERY_VALUE).ok()?;
        let apartment = w::CoInitializeEx(co::COINIT::APARTMENTTHREADED).ok()?;
        let class = w::CLSIDFromProgIDEx("TDxInput.Device").ok()?;
        let context = co::CLSCTX::INPROC_SERVER;
        let device = w::CoCreateInstance::<w::IDispatch>(&class, None::<&w::IUnknown>, context).ok()?;
        if let Err(error) = device.invoke_method("Connect", &[]) {
            log::debug!("3D mouse driver connection unavailable: {error}");
            return None;
        }
        log::info!("3D mouse driver connected alongside direct HID");
        Some(Self { device, _apartment: apartment, _ui_thread: PhantomData })
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.device.invoke_method("Disconnect", &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::Registration;

    #[test]
    fn unavailable_driver_retries_only_on_reactivation() {
        let registration = Registration::default();
        let mut tries = 0;
        for active in [false, true, true, true, false, false, true, true] {
            registration.update_with(active, || {
                tries += 1;
                None
            });
        }
        assert_eq!(tries, 2, "each foreground session should get one chance to register");
    }
}
