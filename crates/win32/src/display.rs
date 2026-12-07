//! The displays attached to the desktop and the ICC profile Windows colour-manages each one with, read in this
//! process: no script host or other program is started.
//!
//! The displays come from `EnumDisplayDevices` and their frames from `EnumDisplaySettings`, through `winsafe`. The
//! profile is the one Windows Color System associates with the monitor (`WcsGetDefaultColorProfile`, in the current
//! user's scope when the monitor uses per-user profiles, then system-wide). A monitor with no association has the
//! profile GDI colour-manages its device context with (`GetICMProfile`), usually the sRGB profile Windows ships.
//! `mscms` and `gdi32` have no safe wrapper, so those calls are declared here.

use std::ffi::c_void;
use std::path::PathBuf;

use winsafe::{self as w, co};

/// One display attached to the desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    /// The GDI device name, such as `\\.\DISPLAY1`.
    pub device: String,
    /// The monitor's name, or the display adapter's when Windows names no monitor.
    pub name: String,
    /// Whether this is the primary display.
    pub primary: bool,
    /// Left, top, width and height on the virtual desktop, in physical pixels with y down; zeros when Windows reports
    /// no current mode.
    pub frame: [i32; 4],
    /// The display's ICC profile file. A path Windows names is returned even when the file is missing, so the caller
    /// can say so; `None` when Windows reports no profile at all or the lookup failed ([`Display::profile_error`]).
    pub profile: Option<PathBuf>,
    /// Why the monitor's associated profile couldn't be read, when the lookup failed rather than found none. The
    /// device context's profile is not used then, so a known association is never replaced by another profile. A
    /// display with no association whose device context reports no profile has neither `profile` nor an error.
    pub profile_error: Option<String>,
}

/// The displays attached to the desktop, the primary one first. Mirroring pseudo-displays are left out. A display
/// whose enumeration fails ends the list there.
pub fn displays() -> Vec<Display> {
    let mut list = Vec::new();
    for adapter in w::EnumDisplayDevices(None, None) {
        let Ok(adapter) = adapter else { break };
        let flags = adapter.StateFlags;
        if !flags.has(co::DISPLAY_DEVICE::ATTACHED_TO_DESKTOP) || flags.has(co::DISPLAY_DEVICE::MIRRORING_DRIVER) {
            continue;
        }
        let device = adapter.DeviceName();
        let adapter_name = adapter.DeviceString();
        let monitor = monitor_of(&device);
        let name = monitor.as_ref().map(|m| m.0.clone()).filter(|n| !n.trim().is_empty()).unwrap_or(adapter_name);
        let (profile, profile_error) = match monitor.as_ref().map_or(Ok(None), |m| associated_profile(&m.1)) {
            Ok(Some(path)) => (Some(path), None),
            Ok(None) => (device_context_profile(&device), None),
            Err(e) => (None, Some(e)),
        };
        let primary = flags.has(co::DISPLAY_DEVICE::PRIMARY_DEVICE);
        list.push(Display { frame: frame_of(&device), primary, device, name, profile, profile_error });
    }
    // Stable: the other displays keep the order Windows lists them in.
    list.sort_by_key(|d| !d.primary);
    list
}

/// The name and registry key of the first monitor on the display adapter `device`.
fn monitor_of(device: &str) -> Option<(String, String)> {
    // The record lives in the iterator, which must outlive both reads.
    let mut monitors = w::EnumDisplayDevices(Some(device), Some(co::EDD::GET_DEVICE_INTERFACE_NAME));
    let monitor = monitors.next()?.ok()?;
    Some((monitor.DeviceString(), monitor.DeviceKey()))
}

fn frame_of(device: &str) -> [i32; 4] {
    let mut mode = w::DEVMODE::default();
    match w::EnumDisplaySettings(Some(device), w::GmidxEnum::Enum(co::ENUM_SETTINGS::CURRENT), &mut mode) {
        Ok(true) => {
            let at = mode.dmPosition();
            [at.x, at.y, i32::try_from(mode.dmPelsWidth).unwrap_or(0), i32::try_from(mode.dmPelsHeight).unwrap_or(0)]
        }
        _ => [0; 4],
    }
}

const WCS_SCOPE_SYSTEM_WIDE: u32 = 0;
const WCS_SCOPE_CURRENT_USER: u32 = 1;
const CPT_ICC: u32 = 0;
const CPST_NONE: u32 = 4;
/// `CLASS_MONITOR`, `'mntr'`.
const CLASS_MONITOR: u32 = 0x6D6E_7472;
/// The longest profile name or path read, in UTF-16 units.
const MAX_NAME: u32 = 32 * 1024;

#[link(name = "mscms")]
unsafe extern "system" {
    fn WcsGetUsePerUserProfiles(device: *const u16, device_class: u32, per_user: *mut i32) -> i32;
    fn WcsGetDefaultColorProfileSize(scope: u32, device: *const u16, kind: u32, sub_kind: u32, id: u32, bytes: *mut u32) -> i32;
    fn WcsGetDefaultColorProfile(scope: u32, device: *const u16, kind: u32, sub_kind: u32, id: u32, bytes: u32, name: *mut u16) -> i32;
    fn GetColorDirectoryW(machine: *const u16, buffer: *mut u16, bytes: *mut u32) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateDCW(driver: *const u16, device: *const u16, port: *const u16, mode: *const c_void) -> *mut c_void;
    fn DeleteDC(dc: *mut c_void) -> i32;
    fn GetICMProfileW(dc: *mut c_void, chars: *mut u32, name: *mut u16) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The text before the first NUL of `buf`.
fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// What `WcsGetDefaultColorProfileSize` and `WcsGetDefaultColorProfile` fail with when the device has no
/// association in that scope (also for a device name Windows doesn't know).
const ERROR_FILE_NOT_FOUND: i32 = 2;

/// The profile Windows Color System associates with the monitor whose registry key is `key`: `Ok(None)` when it has
/// none, an error when the lookup failed or the named profile can't be placed in the colour folder.
fn associated_profile(key: &str) -> Result<Option<PathBuf>, String> {
    let device = wide(key);
    let mut per_user = 0i32;
    // SAFETY: `device` is NUL-terminated and outlives the call; `per_user` is a valid place for the BOOL it writes.
    if unsafe { WcsGetUsePerUserProfiles(device.as_ptr(), CLASS_MONITOR, &mut per_user) } == 0 {
        // Without the setting, the system-wide profile may not be the one Windows uses for this user.
        return Err(format!("WcsGetUsePerUserProfiles failed: {}", std::io::Error::last_os_error()));
    }
    let scopes: &[u32] = if per_user != 0 { &[WCS_SCOPE_CURRENT_USER, WCS_SCOPE_SYSTEM_WIDE] } else { &[WCS_SCOPE_SYSTEM_WIDE] };
    // The first scope with an association wins; a failed lookup stops there rather than trying the next scope.
    let mut found = None;
    for &scope in scopes {
        if let Some(name) = default_profile_name(&device, scope)? {
            found = Some(name);
            break;
        }
    }
    let Some(name) = found.map(PathBuf::from) else { return Ok(None) };
    if name.is_absolute() {
        return Ok(Some(name));
    }
    let dir = color_directory().ok_or_else(|| format!("{}: the Windows colour folder is unknown", name.display()))?;
    Ok(Some(dir.join(name)))
}

/// The profile name associated in `scope`: `Ok(None)` when there is none.
fn default_profile_name(device: &[u16], scope: u32) -> Result<Option<String>, String> {
    let failed = |call: &str| {
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND) { Ok(None) } else { Err(format!("{call} failed: {e}")) }
    };
    let mut bytes = 0u32;
    // SAFETY: `device` is NUL-terminated and outlives the call; `bytes` is a valid place for the size it writes.
    if unsafe { WcsGetDefaultColorProfileSize(scope, device.as_ptr(), CPT_ICC, CPST_NONE, 0, &mut bytes) } == 0 {
        return failed("WcsGetDefaultColorProfileSize");
    }
    if !(4..=MAX_NAME * 2).contains(&bytes) {
        return Err(format!("WcsGetDefaultColorProfileSize reported {bytes} bytes for the profile name"));
    }
    let mut buf = vec![0u16; bytes.div_ceil(2) as usize];
    // SAFETY: `buf` holds at least `bytes` bytes, the size passed, and `device` is NUL-terminated; both outlive the call.
    if unsafe { WcsGetDefaultColorProfile(scope, device.as_ptr(), CPT_ICC, CPST_NONE, 0, bytes, buf.as_mut_ptr()) } == 0 {
        return failed("WcsGetDefaultColorProfile");
    }
    Ok(Some(from_wide(&buf)).filter(|n| !n.trim().is_empty()))
}

/// The folder Windows keeps colour profiles in (`…\spool\drivers\color`).
fn color_directory() -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: `buf` holds `bytes` bytes, the size passed; a null machine name means this computer.
    if unsafe { GetColorDirectoryW(std::ptr::null(), buf.as_mut_ptr(), &mut bytes) } == 0 {
        return None;
    }
    Some(PathBuf::from(from_wide(&buf))).filter(|p| !p.as_os_str().is_empty())
}

/// The profile GDI colour-manages the display `device`'s device context with.
fn device_context_profile(device: &str) -> Option<PathBuf> {
    let driver = wide("DISPLAY");
    let name = wide(device);
    // SAFETY: both strings are NUL-terminated and outlive the call; the port and mode may be null for a display.
    let dc = unsafe { CreateDCW(driver.as_ptr(), name.as_ptr(), std::ptr::null(), std::ptr::null()) };
    if dc.is_null() {
        return None;
    }
    let mut chars = 0u32;
    // SAFETY: `dc` is the device context created above. A null buffer asks only for the size, written to `chars`.
    unsafe { GetICMProfileW(dc, &mut chars, std::ptr::null_mut()) };
    let mut path = None;
    if (1..=MAX_NAME).contains(&chars) {
        let mut buf = vec![0u16; chars as usize];
        // SAFETY: `buf` holds `chars` UTF-16 units, the size passed, and `dc` is still live.
        if unsafe { GetICMProfileW(dc, &mut chars, buf.as_mut_ptr()) } != 0 {
            path = Some(PathBuf::from(from_wide(&buf))).filter(|p| !p.as_os_str().is_empty());
        }
    }
    // SAFETY: `dc` was created above by `CreateDCW` and is deleted once, here.
    unsafe { DeleteDC(dc) };
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_lists_the_primary_display_first_with_an_absolute_profile_path() {
        let list = displays();
        // A service session (some CI runners) may have no display; a desktop has one primary display.
        if let Some(first) = list.first() {
            assert!(first.primary, "{list:?}");
            assert_eq!(list.iter().filter(|d| d.primary).count(), 1, "{list:?}");
            assert!(list.iter().all(|d| d.device.starts_with(r"\\.\")), "{list:?}");
            assert!(list.iter().filter_map(|d| d.profile.as_ref()).all(|p| p.is_absolute()), "{list:?}");
        }
    }
}
