//! Browser storage as text items under text keys: [`Items`] and, on the web, [`LocalStorage`].

use std::io;

/// Text items under text keys, as the browser's localStorage keeps them. Everything that stores data in the browser
/// goes through this trait: settings files ([`LocalStorageFiles`](super::LocalStorageFiles)) and the suite themes
/// (`craft-theme-store`). Tests use an in-memory one (`craft_settings::testing::MemoryItems`).
///
/// A write the browser's storage has no room for fails with `io::ErrorKind::QuotaExceeded`.
pub trait Items: Send + Sync {
    /// The item under `key`; `None` when there is none.
    fn get(&self, key: &str) -> io::Result<Option<String>>;
    /// Puts `value` under `key`, replacing any item there.
    fn set(&self, key: &str, value: &str) -> io::Result<()>;
    /// Removes the item under `key`; removing a missing item succeeds.
    fn remove(&self, key: &str) -> io::Result<()>;
    /// Every key that starts with `prefix`, in no particular order.
    fn keys(&self, prefix: &str) -> io::Result<Vec<String>>;
}

/// The page's localStorage. It is looked up on every call rather than held, which keeps the type `Send + Sync`; a
/// browser page has one thread, so nothing is shared across threads.
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalStorage;

#[cfg(target_arch = "wasm32")]
impl LocalStorage {
    /// Whether the page has a localStorage it may use: false in a worker, and where the browser blocks it (private
    /// modes, a sandboxed frame).
    pub fn available() -> bool {
        storage().is_ok()
    }
}

/// The page's localStorage; an error when the browser has none or blocks it.
#[cfg(target_arch = "wasm32")]
fn storage() -> io::Result<web_sys::Storage> {
    let window = web_sys::window().ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "no browser window"))?;
    match window.local_storage() {
        Ok(Some(storage)) => Ok(storage),
        Ok(None) => Err(io::Error::new(io::ErrorKind::Unsupported, "localStorage is not available")),
        Err(e) => Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("localStorage is blocked: {e:?}"))),
    }
}

/// What localStorage threw, as an I/O error; its `QuotaExceededError` is `QuotaExceeded`.
#[cfg(target_arch = "wasm32")]
fn refused(what: &str, e: wasm_bindgen::JsValue) -> io::Error {
    use wasm_bindgen::JsCast;
    match e.dyn_ref::<web_sys::DomException>() {
        Some(e) if e.name() == "QuotaExceededError" => io::Error::new(io::ErrorKind::QuotaExceeded, "the browser's storage for this site is full"),
        _ => io::Error::other(format!("localStorage refused the {what}: {e:?}")),
    }
}

#[cfg(target_arch = "wasm32")]
impl Items for LocalStorage {
    fn get(&self, key: &str) -> io::Result<Option<String>> {
        storage()?.get_item(key).map_err(|e| refused("read", e))
    }

    fn set(&self, key: &str, value: &str) -> io::Result<()> {
        storage()?.set_item(key, value).map_err(|e| refused("write", e))
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        storage()?.remove_item(key).map_err(|e| refused("removal", e))
    }

    fn keys(&self, prefix: &str) -> io::Result<Vec<String>> {
        let storage = storage()?;
        let len = storage.length().map_err(|e| refused("listing", e))?;
        let mut keys = Vec::new();
        for i in 0..len {
            if let Some(key) = storage.key(i).map_err(|e| refused("listing", e))?
                && key.starts_with(prefix)
            {
                keys.push(key);
            }
        }
        Ok(keys)
    }
}
