//! The window client: one authenticated connection to the open ThemeCraft's control server, over craft-automation's
//! [`ControlClient`] (challenge sign-in: the app proves it holds the token before the client sends its own proof).
//! Calls block on the socket, so they run on tokio's blocking pool; a lost connection is made again on the next call,
//! and a call that was sent is never replayed.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use craft_automation::client::ControlClient;
use serde_json::Value;

/// One app window's control connection.
pub struct Bridge {
    addr: SocketAddr,
    token: String,
    client: Arc<Mutex<Option<ControlClient>>>,
}

impl Bridge {
    /// A client for the control server at `addr` (`127.0.0.1:<port>`), signing in with `token`; connects on the first
    /// call.
    pub fn new(addr: &str, token: String) -> Result<Self, String> {
        let addr: SocketAddr = addr.parse().map_err(|e| format!("window address {addr}: {e}"))?;
        if !addr.ip().is_loopback() {
            return Err(format!("window address {addr} is not on loopback"));
        }
        Ok(Bridge { addr, token, client: Arc::new(Mutex::new(None)) })
    }

    /// Calls `method` in the window; `Err` is the window's refusal text or why it could not be reached.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let (addr, token, slot, method) = (self.addr, self.token.clone(), Arc::clone(&self.client), method.to_owned());
        tokio::task::spawn_blocking(move || {
            let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
            if !guard.as_ref().is_some_and(ControlClient::is_usable) {
                *guard = Some(ControlClient::connect_challenged(addr, &token).map_err(|e| format!("ThemeCraft: {e}"))?);
            }
            let client = guard.as_mut().ok_or("not connected")?;
            client.call(&method, params)
        })
        .await
        .map_err(|e| format!("task failed: {e}"))?
    }
}
