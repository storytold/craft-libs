//! The host-held session on the system colour panel, for [`ColorPickerLayout::SystemPanel`](super::ColorPickerLayout).

use craft_window::color_panel::{ColorPanel, SystemPanelState};

/// A session on a system colour panel, as the picker reads and drives it.
pub trait PanelSession {
    /// The panel's state: the colour the user chose, and whether it is still open.
    fn poll(&self) -> Result<SystemPanelState, String>;
    /// Shows `color` in the panel.
    fn set(&self, color: [u8; 3]) -> Result<(), String>;
}

impl PanelSession for ColorPanel {
    fn poll(&self) -> Result<SystemPanelState, String> {
        todo!("pf.C10d")
    }

    fn set(&self, color: [u8; 3]) -> Result<(), String> {
        let _ = color;
        todo!("pf.C10d")
    }
}

type Opener = Box<dyn FnMut([u8; 3]) -> Result<Box<dyn PanelSession>, String>>;

/// The host-held session slot: the open panel, if any, and what opens one.
#[allow(dead_code)] // P3(platform-w5): pf.C10d
pub struct SystemPanel {
    open: Opener,
    session: Option<Box<dyn PanelSession>>,
}

impl Default for SystemPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemPanel {
    /// A slot whose sessions are the system's own `craft_window::color_panel` sessions.
    pub fn new() -> Self {
        todo!("pf.C10d")
    }

    /// A slot that opens sessions through `open`, for a scripted stand-in.
    pub fn with(open: impl FnMut([u8; 3]) -> Result<Box<dyn PanelSession>, String> + 'static) -> Self {
        SystemPanel { open: Box::new(open), session: None }
    }

    /// Opens a session showing `color`.
    pub fn open(&mut self, color: [u8; 3]) -> Result<(), String> {
        let _ = color;
        todo!("pf.C10d")
    }

    /// Shows `color` in the open session.
    pub fn set(&self, color: [u8; 3]) -> Result<(), String> {
        let _ = color;
        todo!("pf.C10d")
    }

    /// The open session's state: the colour the user chose and whether the panel is still open; `None` with no open
    /// session.
    pub fn poll(&self) -> Option<Result<SystemPanelState, String>> {
        todo!("pf.C10d")
    }

    /// Whether a session is open.
    pub fn is_open(&self) -> bool {
        todo!("pf.C10d")
    }

    /// Ends the session, ordering the panel out.
    pub fn close(&mut self) {
        todo!("pf.C10d")
    }
}
