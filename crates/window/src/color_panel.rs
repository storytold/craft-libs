//! The system colour panel as one session on the shared panel.

use std::fmt;

/// A session on the system colour panel. Only the newest session owns the panel; dropping the owner orders the panel
/// out.
#[derive(Debug)]
pub struct ColorPanel {
    #[allow(dead_code)] // P3(platform-w5): pf.C10a
    private: (),
}

/// What the panel shows now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemPanelState {
    /// The colour the user chose, as sRGB bytes, once they chose one.
    pub color: Option<[u8; 3]>,
    /// The panel is still open.
    pub open: bool,
}

/// Why a panel call failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemPanelError {
    /// This platform has no system colour panel.
    Unsupported,
    /// AppKit is reachable only from the main thread.
    NotMainThread,
    /// A newer session owns the panel.
    NotOwner,
    /// The colour cannot be shown.
    BadColor,
}

impl fmt::Display for SystemPanelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SystemPanelError::Unsupported => "the system colour panel is not available here",
            SystemPanelError::NotMainThread => "the system colour panel opens on the main thread only",
            SystemPanelError::NotOwner => "a newer session owns the system colour panel",
            SystemPanelError::BadColor => "the colour cannot be shown in the system colour panel",
        })
    }
}

impl std::error::Error for SystemPanelError {}

/// Whether this platform has a system colour panel (macOS with `appkit`).
pub fn available() -> bool {
    todo!("pf.C10a")
}

/// Opens the panel showing `color` and starts a session on it.
pub fn open(color: [u8; 3]) -> Result<ColorPanel, SystemPanelError> {
    let _ = color;
    todo!("pf.C10a")
}

impl ColorPanel {
    /// The panel's state: the colour the user chose, and whether it is still open.
    pub fn poll(&self) -> Result<SystemPanelState, SystemPanelError> {
        todo!("pf.C10a")
    }

    /// Shows `color` in the panel.
    pub fn set(&self, color: [u8; 3]) -> Result<(), SystemPanelError> {
        let _ = color;
        todo!("pf.C10a")
    }
}

impl Drop for ColorPanel {
    fn drop(&mut self) {
        todo!("pf.C10a")
    }
}
