//! Sessions on the shared system colour panel.

use std::fmt;

#[cfg(all(feature = "appkit", target_os = "macos"))]
use objc2::{MainThreadMarker, rc::Retained};
#[cfg(all(feature = "appkit", target_os = "macos"))]
use objc2_app_kit::{NSColor, NSColorPanel, NSColorSpace};
#[cfg(all(feature = "appkit", target_os = "macos"))]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(all(feature = "appkit", target_os = "macos"))]
static OWNER: AtomicU64 = AtomicU64::new(0);

/// A session on the shared panel. Only the newest session owns it.
#[derive(Debug)]
pub struct ColorPanel {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    panel: Retained<NSColorPanel>,
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    id: u64,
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
    /// A newer session owns the panel.
    NotOwner,
    /// The colour cannot be converted.
    BadColor,
}

impl fmt::Display for SystemPanelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "the system colour panel is not available here",
            Self::NotMainThread => "the system colour panel opens on the main thread only",
            Self::NotOwner => "a newer session owns the system colour panel",
            Self::BadColor => "the colour cannot be shown in the system colour panel",
        })
    }
}
impl std::error::Error for SystemPanelError {}

/// Whether this platform provides the panel.
pub fn available() -> bool {
    cfg!(all(feature = "appkit", target_os = "macos"))
}

/// Opens the panel with an sRGB colour.
pub fn open(color: [u8; 3]) -> Result<ColorPanel, SystemPanelError> {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    {
        let mtm = MainThreadMarker::new().ok_or(SystemPanelError::NotMainThread)?;
        let color = native_color(color);
        let panel = NSColorPanel::sharedColorPanel(mtm);
        panel.setShowsAlpha(false);
        panel.setContinuous(true);
        panel.setColor(&color);
        let id = OWNER.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        panel.makeKeyAndOrderFront(None);
        Ok(ColorPanel { panel, id })
    }
    #[cfg(not(all(feature = "appkit", target_os = "macos")))]
    {
        let _ = color;
        Err(SystemPanelError::Unsupported)
    }
}

#[cfg(all(feature = "appkit", target_os = "macos"))]
fn native_color(rgb: [u8; 3]) -> Retained<NSColor> {
    let [r, g, b] = rgb.map(|c| f64::from(c) / 255.0);
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0)
}

#[cfg(all(feature = "appkit", target_os = "macos"))]
fn channel(value: f64) -> Result<u8, SystemPanelError> {
    if !value.is_finite() {
        return Err(SystemPanelError::BadColor);
    }
    Ok((value.clamp(0.0, 1.0) * 255.0).round() as u8)
}

impl ColorPanel {
    /// Reads the selected colour and visibility.
    pub fn poll(&self) -> Result<SystemPanelState, SystemPanelError> {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        {
            if OWNER.load(Ordering::SeqCst) != self.id {
                return Ok(SystemPanelState { color: None, open: false });
            }
            let rgb = self.panel.color().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()).ok_or(SystemPanelError::BadColor)?;
            Ok(SystemPanelState {
                color: Some([channel(rgb.redComponent())?, channel(rgb.greenComponent())?, channel(rgb.blueComponent())?]),
                open: self.panel.isVisible(),
            })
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
            if OWNER.load(Ordering::SeqCst) != self.id {
                return Err(SystemPanelError::NotOwner);
            }
            self.panel.setColor(&native_color(color));
            Ok(())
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
        if OWNER.load(Ordering::SeqCst) == self.id {
            self.panel.orderOut(None);
        }
    }
}
