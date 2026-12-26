//! [`X11Window`] where no window is an X11 window (Windows, macOS, the web).

use std::convert::Infallible;

/// An X11 window of the app. There is none on this platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct X11Window(Infallible);

impl X11Window {
    /// Always `None`.
    pub fn of_handle<W>(_handle: &W) -> Option<Self> {
        None
    }

    /// Never called: there is no such window.
    pub fn own_titled(self, _title: &str, _client_origin: [i32; 2]) -> Option<X11Window> {
        match self.0 {}
    }

    /// Never called: there is no such window.
    pub fn disown(self) {
        match self.0 {}
    }
}
