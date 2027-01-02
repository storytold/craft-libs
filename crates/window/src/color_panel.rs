//! Sessions on the shared system colour panel.

use std::fmt;

#[cfg(all(feature = "appkit", target_os = "macos"))]
use objc2::{MainThreadMarker, rc::Retained};
#[cfg(all(feature = "appkit", target_os = "macos"))]
use objc2_app_kit::{NSColor, NSColorPanel, NSColorSpace};

mod dialog;
pub use dialog::ColorDialog;

#[cfg(any(test, all(feature = "appkit", target_os = "macos")))]
mod ownership;
#[cfg(all(feature = "appkit", target_os = "macos"))]
use ownership::Owner;

/// A live session on the shared panel. Only the newest live session owns it.
#[derive(Debug)]
pub struct ColorPanel {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    panel: Retained<NSColorPanel>,
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    owner: Owner,
}

/// A reading from the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemPanelState {
    /// The chosen sRGB colour, if available.
    pub color: Option<[u8; 3]>,
    /// Whether the panel is visible.
    pub open: bool,
}

/// Why a panel call failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemPanelError {
    /// No system colour panel is available.
    Unsupported,
    /// AppKit requires the main thread.
    NotMainThread,
    /// Another session owns the panel.
    NotOwner,
    /// The colour cannot be converted.
    BadColor,
}

impl fmt::Display for SystemPanelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "the system colour panel is not available here",
            Self::NotMainThread => "the system colour panel opens on the main thread only",
            Self::NotOwner => "another session owns the system colour panel",
            Self::BadColor => "the colour cannot be shown in the system colour panel",
        })
    }
}
impl std::error::Error for SystemPanelError {}

/// Whether this platform provides the panel.
pub fn available() -> bool {
    cfg!(all(feature = "appkit", target_os = "macos"))
}

/// Opens the live panel with an sRGB colour, replacing any previous live session.
/// Returns [`SystemPanelError::NotOwner`] while a [`ColorDialog`] owns the panel.
pub fn open(color: [u8; 3]) -> Result<ColorPanel, SystemPanelError> {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    {
        let mtm = MainThreadMarker::new().ok_or(SystemPanelError::NotMainThread)?;
        let session = ColorPanel::acquire(mtm, Owner::live()?)?;
        session.panel.setContinuous(true);
        session.set(color)?;
        session.panel.makeKeyAndOrderFront(None);
        Ok(session)
    }
    #[cfg(not(all(feature = "appkit", target_os = "macos")))]
    {
        let _ = color;
        Err(SystemPanelError::Unsupported)
    }
}

#[cfg(all(feature = "appkit", target_os = "macos"))]
impl ColorPanel {
    fn acquire(mtm: MainThreadMarker, owner: Owner) -> Result<Self, SystemPanelError> {
        let panel = NSColorPanel::sharedColorPanel(mtm);
        // A font panel or another AppKit client can be using the panel outside our sessions.
        if Owner::dialog_shown() && (panel.isVisible() || panel.accessoryView().is_some()) {
            return Err(SystemPanelError::NotOwner);
        }
        panel.setShowsAlpha(false);
        Ok(Self { panel, owner })
    }

    fn set_rgb(&self, [r, g, b]: [f64; 3]) -> Result<(), SystemPanelError> {
        if !self.owner.current() {
            return Err(SystemPanelError::NotOwner);
        }
        if ![r, g, b].into_iter().all(f64::is_finite) {
            return Err(SystemPanelError::BadColor);
        }
        self.panel.setColor(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0));
        Ok(())
    }

    fn rgb(&self) -> Result<[f64; 3], SystemPanelError> {
        let rgb = self.panel.color().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()).ok_or(SystemPanelError::BadColor)?;
        let components = [rgb.redComponent(), rgb.greenComponent(), rgb.blueComponent()];
        if !components.into_iter().all(f64::is_finite) {
            return Err(SystemPanelError::BadColor);
        }
        Ok(components.map(|v| v.clamp(0.0, 1.0)))
    }
}

impl ColorPanel {
    /// Reads the selected colour and visibility.
    pub fn poll(&self) -> Result<SystemPanelState, SystemPanelError> {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        {
            if !self.owner.current() {
                return Ok(SystemPanelState { color: None, open: false });
            }
            Ok(SystemPanelState { color: Some(self.rgb()?.map(|c| (c * 255.0).round() as u8)), open: self.panel.isVisible() })
        }
        #[cfg(not(all(feature = "appkit", target_os = "macos")))]
        {
            Err(SystemPanelError::Unsupported)
        }
    }

    /// Sets the panel's colour.
    pub fn set(&self, color: [u8; 3]) -> Result<(), SystemPanelError> {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        {
            self.set_rgb(color.map(|c| f64::from(c) / 255.0))
        }
        #[cfg(not(all(feature = "appkit", target_os = "macos")))]
        {
            let _ = color;
            Err(SystemPanelError::Unsupported)
        }
    }
}

impl Drop for ColorPanel {
    fn drop(&mut self) {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        if self.owner.current() {
            self.panel.orderOut(None);
        }
    }
}
