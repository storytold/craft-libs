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
        ColorPanel::poll(self).map_err(|error| error.to_string())
    }

    fn set(&self, color: [u8; 3]) -> Result<(), String> {
        ColorPanel::set(self, color).map_err(|error| error.to_string())
    }
}

/// How often an open session is read, in seconds: the system panel does not wake the app for its colour changes.
const POLL_INTERVAL: f64 = 0.033;

type Opener = Box<dyn FnMut([u8; 3]) -> Result<Box<dyn PanelSession>, String>>;

/// The host-held session slot: the open panel, if any, and what opens one.
pub struct SystemPanel {
    open: Opener,
    session: Option<Box<dyn PanelSession>>,
    pub(super) error: Option<String>,
    pub(super) scripted: bool,
}

impl Default for SystemPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemPanel {
    /// A slot whose sessions are the system's own `craft_window::color_panel` sessions.
    pub fn new() -> Self {
        Self {
            open: Box::new(|color| {
                craft_window::color_panel::open(color).map(|panel| Box::new(panel) as Box<dyn PanelSession>).map_err(|error| error.to_string())
            }),
            session: None,
            error: None,
            scripted: false,
        }
    }

    /// A slot that opens sessions through `open`, for a scripted stand-in.
    pub fn with(open: impl FnMut([u8; 3]) -> Result<Box<dyn PanelSession>, String> + 'static) -> Self {
        SystemPanel { open: Box::new(open), session: None, error: None, scripted: true }
    }

    /// Opens a session showing `color`.
    pub fn open(&mut self, color: [u8; 3]) -> Result<(), String> {
        match (self.open)(color) {
            Ok(session) => {
                self.session = Some(session);
                self.error = None;
                Ok(())
            }
            Err(error) => {
                self.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Shows `color` in the open session.
    pub fn set(&self, color: [u8; 3]) -> Result<(), String> {
        match &self.session {
            Some(session) => session.set(color),
            None => Ok(()),
        }
    }

    /// The open session's state: the colour the user chose and whether the panel is still open; `None` with no open
    /// session. While a session is open it asks `ctx` for another pass after 33 ms, so the panel keeps
    /// being read: the system does not wake the app while the user changes the colour in its panel.
    pub fn poll(&self, ctx: &egui::Context) -> Option<Result<SystemPanelState, String>> {
        let session = self.session.as_ref()?;
        craft_ui::runtime::frame::request_repaint_after(ctx, POLL_INTERVAL);
        Some(session.poll())
    }

    /// Whether a session is open.
    pub fn is_open(&self) -> bool {
        self.session.is_some()
    }

    /// Ends the session, ordering the panel out.
    pub fn close(&mut self) {
        self.session = None;
    }
}
