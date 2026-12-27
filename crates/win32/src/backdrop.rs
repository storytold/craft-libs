//! Windows DWM system backdrop (Mica, Mica Alt, Acrylic), dark mode and rounded corners.
//!
//! All `unsafe` calls wrap documented `dwmapi.dll` functions and carry `// SAFETY:` comments.

use std::ffi::c_void;
use std::mem::size_of;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows_sys::Win32::UI::Controls::MARGINS;

/// Requested DWM system backdrop material on Windows 11 22621+.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    /// No system backdrop (`DWMSBT_NONE`).
    Solid,
    /// Mica (`DWMSBT_MAINWINDOW`).
    Mica,
    /// Mica Alt (`DWMSBT_TABBEDWINDOW`).
    MicaAlt,
    /// Acrylic (`DWMSBT_TRANSIENTWINDOW`).
    Acrylic,
}

/// Applies rounded corners, immersive dark mode, and the requested DWM backdrop to `raw_hwnd`.
/// Returns `true` only when a translucent DWM system backdrop succeeded (`S_OK`), so older Windows
/// versions degrade cleanly to a solid palette.
pub fn apply(raw_hwnd: isize, material: Material, dark: bool) -> bool {
    if raw_hwnd == 0 {
        return false;
    }
    let hwnd = raw_hwnd as HWND;
    let dark_flag: i32 = i32::from(dark);
    let round: i32 = DWMWCP_ROUND;
    // SAFETY: `hwnd` is passed to DWM APIs which validate the handle and return an error HRESULT if
    // invalid; each attribute pointer points to a live initialized `i32` for the call duration.
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&raw const dark_flag).cast::<c_void>(), size_of::<i32>() as u32);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&raw const round).cast::<c_void>(), size_of::<i32>() as u32);
    }
    let kind: i32 = match material {
        Material::Solid => {
            // SAFETY: As above; restores `DWMSBT_NONE`.
            unsafe {
                let _ =
                    DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE as u32, (&raw const DWMSBT_NONE).cast::<c_void>(), size_of::<i32>() as u32);
            }
            return false;
        }
        Material::Mica => DWMSBT_MAINWINDOW,
        Material::MicaAlt => DWMSBT_TABBEDWINDOW,
        Material::Acrylic => DWMSBT_TRANSIENTWINDOW,
    };
    let margins = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
    // SAFETY: Both `margins` and `kind` are valid initialized stack values for the call duration.
    let hr = unsafe {
        let extend = DwmExtendFrameIntoClientArea(hwnd, &raw const margins);
        if extend != 0 {
            extend
        } else {
            DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE as u32, (&raw const kind).cast::<c_void>(), size_of::<i32>() as u32)
        }
    };
    hr == 0
}
