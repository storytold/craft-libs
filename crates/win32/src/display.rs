//! The displays attached to the desktop and the ICC profile Windows colour-manages each one with.
//!
//! The displays and their frames come from `EnumDisplayDevices` and `EnumDisplaySettings` (winsafe, no `unsafe`
//! here). The profile is the monitor's assigned one from the Windows Color System (`WcsGetDefaultColorProfile`: the
//! current user's when the user has chosen per-user profiles for it, else the system-wide one); a display without one
//! takes the profile Windows itself uses for it (`GetICMProfile` on the display's device context, normally sRGB).

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::PathBuf;

use winsafe::{self as w, co};

/// A display attached to the desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Display {
    /// The GDI device name, such as `\\.\DISPLAY1`.
    pub device: String,
    /// The monitor's description (the adapter's when the monitor gives none).
    pub name: String,
    /// Whether it is the primary display.
    pub primary: bool,
    /// `[x, y, width, height]` on the virtual desktop in physical pixels: origin at the primary display's top-left
    /// corner, y down.
    pub frame: [i32; 4],
    /// The ICC profile Windows uses for it; `None` when Windows reports none.
    pub profile: Option<PathBuf>,
}

/// The displays attached to the desktop, primary first. Mirroring drivers and adapters without a desktop are left
/// out; a display whose profile can't be read is listed without one.
pub fn displays() -> Vec<Display> {
    let mut adapters = Vec::new();
    for adapter in w::EnumDisplayDevices(None, None) {
        // `EnumDisplayDevices` ends the list by failing, with an error code that varies (winsafe#36; 187,
        // ERROR_SEM_NOT_FOUND, on Windows 11), so any failure ends it.
        let Ok(adapter) = adapter else { break };
        let flags = adapter.StateFlags;
        if flags.has(co::DISPLAY_DEVICE::ATTACHED_TO_DESKTOP) && !flags.has(co::DISPLAY_DEVICE::MIRRORING_DRIVER) {
            adapters.push((adapter.DeviceName(), adapter.DeviceString(), flags.has(co::DISPLAY_DEVICE::PRIMARY_DEVICE)));
        }
    }
    let mut out: Vec<Display> = adapters.into_iter().map(|(device, adapter_name, primary)| display(device, adapter_name, primary)).collect();
    out.sort_by_key(|d| !d.primary);
    out
}

fn display(device: String, adapter_name: String, primary: bool) -> Display {
    let mut mode = w::DEVMODE::default();
    let frame = match w::EnumDisplaySettings(Some(&device), w::GmidxEnum::Enum(co::ENUM_SETTINGS::CURRENT), &mut mode) {
        Ok(true) => {
            let at = mode.dmPosition();
            [at.x, at.y, i32::try_from(mode.dmPelsWidth).unwrap_or(0), i32::try_from(mode.dmPelsHeight).unwrap_or(0)]
        }
        _ => [0; 4],
    };
    // The first monitor on the adapter: its description, and its registry key, which names it to the Windows
    // Color System.
    let monitor = w::EnumDisplayDevices(Some(&device), None).next().and_then(Result::ok).map(|m| (m.DeviceString(), m.DeviceKey()));
    let name = monitor.as_ref().map(|(name, _)| name.trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or(adapter_name);
    let profile = monitor.and_then(|(_, key)| assigned_profile(&key)).or_else(|| device_context_profile(&device));
    Display { device, name, primary, frame, profile }
}

/// `WCS_PROFILE_MANAGEMENT_SCOPE`.
const SCOPE_SYSTEM_WIDE: u32 = 0;
const SCOPE_CURRENT_USER: u32 = 1;
/// `COLORPROFILETYPE::CPT_ICC`.
const CPT_ICC: u32 = 0;
/// `COLORPROFILESUBTYPE::CPST_NONE`.
const CPST_NONE: u32 = 4;
/// `CLASS_MONITOR` ('mntr').
const CLASS_MONITOR: u32 = 0x6D6E_7472;
/// The longest profile name or path taken, in UTF-16 units.
const MAX_NAME: u32 = 32 * 1024;

#[link(name = "mscms", kind = "raw-dylib")]
unsafe extern "system" {
    fn WcsGetUsePerUserProfiles(device: *const u16, device_class: u32, per_user: *mut i32) -> i32;
    fn WcsGetDefaultColorProfileSize(scope: u32, device: *const u16, cpt: u32, cpst: u32, id: u32, bytes: *mut u32) -> i32;
    fn WcsGetDefaultColorProfile(scope: u32, device: *const u16, cpt: u32, cpst: u32, id: u32, bytes: u32, name: *mut u16) -> i32;
    fn GetColorDirectoryW(machine: *const u16, dir: *mut u16, bytes: *mut u32) -> i32;
}

#[link(name = "gdi32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateDCW(driver: *const u16, device: *const u16, port: *const u16, mode: *const c_void) -> *mut c_void;
    fn DeleteDC(dc: *mut c_void) -> i32;
    fn GetICMProfileW(dc: *mut c_void, chars: *mut u32, name: *mut u16) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// The text before the first NUL of `buf`.
fn from_wide(buf: &[u16]) -> PathBuf {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    PathBuf::from(OsString::from_wide(&buf[..end]))
}

/// The profile assigned to the monitor with registry key `key`: the current user's when per-user profiles are on
/// for it, then the system-wide one.
fn assigned_profile(key: &str) -> Option<PathBuf> {
    let device = wide(key);
    let mut per_user = 0i32;
    // SAFETY: `device` is a NUL-terminated UTF-16 string that outlives the call, and `per_user` is a valid BOOL the
    // call writes.
    let asked = unsafe { WcsGetUsePerUserProfiles(device.as_ptr(), CLASS_MONITOR, &raw mut per_user) } != 0;
    let scopes: &[u32] = if asked && per_user != 0 { &[SCOPE_CURRENT_USER, SCOPE_SYSTEM_WIDE] } else { &[SCOPE_SYSTEM_WIDE] };
    scopes.iter().find_map(|&scope| {
        let mut bytes = 0u32;
        // SAFETY: as above; `bytes` is a valid DWORD the call writes.
        let sized = unsafe { WcsGetDefaultColorProfileSize(scope, device.as_ptr(), CPT_ICC, CPST_NONE, 0, &raw mut bytes) } != 0;
        if !sized || !(4..=MAX_NAME * 2).contains(&bytes) {
            return None;
        }
        let mut name = vec![0u16; bytes.div_ceil(2) as usize];
        // SAFETY: `name` holds at least `bytes` bytes, the size the call was told it may write.
        let got = unsafe { WcsGetDefaultColorProfile(scope, device.as_ptr(), CPT_ICC, CPST_NONE, 0, bytes, name.as_mut_ptr()) } != 0;
        let name = from_wide(&name);
        (got && !name.as_os_str().is_empty()).then(|| in_color_directory(name)).filter(|p| p.is_file())
    })
}

/// `name` as a path: a bare file name is in the system's colour directory.
fn in_color_directory(name: PathBuf) -> PathBuf {
    if name.is_absolute() {
        return name;
    }
    let mut dir = vec![0u16; 1024];
    let mut bytes = (dir.len() * 2) as u32;
    // SAFETY: a null machine name means this computer; `dir` holds `bytes` bytes and `bytes` is a valid DWORD the
    // call writes.
    let got = unsafe { GetColorDirectoryW(std::ptr::null(), dir.as_mut_ptr(), &raw mut bytes) } != 0;
    if got { from_wide(&dir).join(name) } else { name }
}

/// The profile Windows uses for the display `device` when none is assigned (its device context's).
fn device_context_profile(device: &str) -> Option<PathBuf> {
    let device = wide(device);
    // SAFETY: `device` is a NUL-terminated UTF-16 display device name that outlives the call; the other arguments may
    // be null for a display. The context is deleted below.
    let dc = unsafe { CreateDCW(device.as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null()) };
    if dc.is_null() {
        return None;
    }
    let mut chars = 0u32;
    // SAFETY: `dc` is the live context made above; with a null buffer the call only writes the length to `chars`.
    unsafe { GetICMProfileW(dc, &raw mut chars, std::ptr::null_mut()) };
    let mut name = vec![0u16; chars.clamp(1, MAX_NAME) as usize];
    let mut size = name.len() as u32;
    // SAFETY: `name` holds `size` UTF-16 units, the size the call was told it may write.
    let got = unsafe { GetICMProfileW(dc, &raw mut size, name.as_mut_ptr()) } != 0;
    // SAFETY: `dc` came from `CreateDCW` above and is not used after this.
    unsafe { DeleteDC(dc) };
    let name = from_wide(&name);
    (got && !name.as_os_str().is_empty()).then_some(name).filter(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    #[test]
    fn displays_are_listed_primary_first_with_a_size() {
        // A session without a desktop (a service) may have no displays.
        let displays = super::displays();
        assert!(displays.iter().skip(1).all(|d| !d.primary), "{displays:?}");
        for d in &displays {
            assert!(d.frame[2] > 0 && d.frame[3] > 0, "{d:?}");
            assert!(d.profile.as_ref().is_none_or(|p| p.is_file()), "{d:?}");
        }
    }
}
