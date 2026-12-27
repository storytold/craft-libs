//! Cross-platform OS window translucency (macOS vibrancy, Windows 11 Mica/Acrylic, rounded corners).
//!
//! No `unsafe` here: platform FFI lives in `craft-appkit` and `craft-win32`.

use serde::{Deserialize, Serialize};

/// The requested behind-window backdrop material.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Backdrop {
    /// Choose the platform's natural translucent backdrop (vibrancy on macOS, Mica on Windows 11).
    #[default]
    Automatic,
    /// Opaque window background with no system backdrop.
    Solid,
    /// Windows 11 Mica (or macOS sidebar vibrancy).
    Mica,
    /// Windows 11 Mica Alt (or macOS under-window vibrancy).
    MicaAlt,
    /// Windows 11 Acrylic (or macOS HUD vibrancy).
    Acrylic,
    /// macOS behind-window vibrancy (or Acrylic on Windows 11).
    Vibrancy,
}

/// Applies `backdrop` and dark/light appearance to app windows matching `title` (or all visible
/// app windows when `title` is empty). Returns `true` when a live OS translucent backdrop is
/// active; returns `false` when the host should paint opaque fallback fills.
pub fn apply_backdrop(title: &str, backdrop: Backdrop, dark: bool) -> bool {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    {
        let material = match backdrop {
            Backdrop::Solid => craft_appkit::backdrop::Material::Solid,
            Backdrop::Automatic | Backdrop::Mica | Backdrop::Vibrancy => craft_appkit::backdrop::Material::Sidebar,
            Backdrop::MicaAlt => craft_appkit::backdrop::Material::UnderWindow,
            Backdrop::Acrylic => craft_appkit::backdrop::Material::Hud,
        };
        craft_appkit::backdrop::apply(title, material, dark)
    }
    #[cfg(windows)]
    {
        let hwnds = crate::win32::find_all(title);
        if hwnds.is_empty() {
            return false;
        }
        let material = match backdrop {
            Backdrop::Solid => craft_win32::backdrop::Material::Solid,
            Backdrop::Automatic | Backdrop::Mica => craft_win32::backdrop::Material::Mica,
            Backdrop::MicaAlt => craft_win32::backdrop::Material::MicaAlt,
            Backdrop::Acrylic | Backdrop::Vibrancy => craft_win32::backdrop::Material::Acrylic,
        };
        let mut active = false;
        for hwnd in hwnds {
            if craft_win32::backdrop::apply(hwnd.raw(), material, dark) {
                active = true;
            }
        }
        active
    }
    #[cfg(not(any(all(feature = "appkit", target_os = "macos"), windows)))]
    {
        let _ = (title, backdrop, dark);
        false
    }
}
