//! The popup window of a hosted app.

use crate::link::{LinkError, LinkLimits, LinkState, WindowLink};

/// Opens a second window with a link token and accepts only its same-origin messages.
pub struct PopupOpener {}

impl PopupOpener {
    /// Creates an opener that mints a link token and reports a blocked popup.
    pub fn new(app: &'static str, features: &str, limits: LinkLimits, wake: impl Fn() + 'static) -> Result<Self, LinkError> {
        let _ = (app, features, limits, wake);
        todo!("ss.F11")
    }
}

impl WindowLink for PopupOpener {
    fn open(&mut self) -> Result<(), LinkError> {
        todo!("ss.F11")
    }

    fn state(&self) -> LinkState {
        todo!("ss.F11")
    }

    fn post(&mut self, payload: &str) -> Result<(), LinkError> {
        let _ = payload;
        todo!("ss.F11")
    }

    fn take(&mut self) -> Vec<String> {
        todo!("ss.F11")
    }

    fn take_ready(&mut self) -> bool {
        todo!("ss.F11")
    }

    fn close(&mut self) {
        todo!("ss.F11")
    }
}

/// Connects a popup to its same-origin opener using the token in its URL fragment.
pub struct PopupPeer {}

impl PopupPeer {
    /// Connects only with a link token and a same-origin opener, then posts ready.
    pub fn connect(app: &'static str, limits: LinkLimits, wake: impl Fn() + 'static) -> Option<Self> {
        let _ = (app, limits, wake);
        todo!("ss.F11")
    }

    /// Reports the time of the last accepted message from the opener.
    pub fn last_heard(&self) -> f64 {
        todo!("ss.F11")
    }
}

impl WindowLink for PopupPeer {
    fn open(&mut self) -> Result<(), LinkError> {
        todo!("ss.F11")
    }

    fn state(&self) -> LinkState {
        todo!("ss.F11")
    }

    fn post(&mut self, payload: &str) -> Result<(), LinkError> {
        let _ = payload;
        todo!("ss.F11")
    }

    fn take(&mut self) -> Vec<String> {
        todo!("ss.F11")
    }

    fn take_ready(&mut self) -> bool {
        todo!("ss.F11")
    }

    fn close(&mut self) {
        todo!("ss.F11")
    }
}
