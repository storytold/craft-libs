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

use windows_sys::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
use winsafe::{self as w, co};

/// One display attached to the desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    /// The GDI device name, such as `\\.\DISPLAY1`.
    pub device: String,
    /// The monitor's friendly name or child device description. Empty when Windows supplies neither.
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
    let target_names = active_target_names();
    let mut list = Vec::new();
    for adapter in w::EnumDisplayDevices(None, None) {
        let Ok(adapter) = adapter else { break };
        let flags = adapter.StateFlags;
        if !flags.has(co::DISPLAY_DEVICE::ATTACHED_TO_DESKTOP) || flags.has(co::DISPLAY_DEVICE::MIRRORING_DRIVER) {
            continue;
        }
        let device = adapter.DeviceName();
        let monitor = monitor_of(&device);
        let name = display_name(&target_names, &device, monitor.as_ref().map(|(name, _)| name.as_str())).to_owned();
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

/// The place and mode of one display, without a name.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Screen {
    /// Left, top, width and height on the virtual desktop, in physical pixels with y down.
    pub area: [i32; 4],
    /// The part of `area` that the taskbar and docked toolbars leave free.
    pub work_area: [i32; 4],
    /// Whether this is the primary display.
    pub primary: bool,
    /// The effective DPI on Windows 8.1 and later. It reflects this monitor only in a per-monitor DPI-aware process.
    pub dpi: Option<u32>,
    /// The refresh rate in whole hertz. `None` when Windows gives only "the default rate".
    pub refresh_hertz: Option<u32>,
    /// Whether HDR is on. `None` before Windows 10 1703 and for a mirrored display whose targets differ.
    pub hdr: Option<bool>,
}

/// The displays with their work areas, the primary one first.
/// Skips mirroring drivers and displays that go away during enumeration.
pub fn screens() -> Vec<Screen> {
    use winsafe::prelude::Handle as _;
    let mut mirrored = Vec::new();
    for adapter in w::EnumDisplayDevices(None, None) {
        let Ok(adapter) = adapter else { break };
        if adapter.StateFlags.has(co::DISPLAY_DEVICE::MIRRORING_DRIVER) {
            mirrored.push(adapter.DeviceName());
        }
    }
    let hdr = hdr_states();
    let mut list = Vec::new();
    let listed = w::HDC::NULL.EnumDisplayMonitors(None, |monitor, _, _| {
        if let Ok(info) = monitor.GetMonitorInfo() {
            let device = info.szDevice();
            if mirrored.iter().any(|adapter| adapter.eq_ignore_ascii_case(&device)) {
                return true;
            }
            let sides = |r: w::RECT| [r.left, r.top, r.right.saturating_sub(r.left), r.bottom.saturating_sub(r.top)];
            list.push(Screen {
                area: sides(info.rcMonitor),
                work_area: sides(info.rcWork),
                primary: info.dwFlags == co::MONITORINFOF::PRIMARY,
                dpi: crate::dpi_of_monitor(&monitor),
                refresh_hertz: refresh_of(&device),
                hdr: state_of(&hdr, &device),
            });
        }
        true
    });
    if listed.is_err() {
        return Vec::new();
    }
    list.sort_by_key(|screen| !screen.primary);
    list
}

/// The refresh rate of the current mode; 0 and 1 stand for the hardware's default rate.
fn refresh_of(device: &str) -> Option<u32> {
    let mut mode = w::DEVMODE::default();
    match w::EnumDisplaySettings(Some(device), w::GmidxEnum::Enum(co::ENUM_SETTINGS::CURRENT), &mut mode) {
        Ok(true) => Some(mode.dmDisplayFrequency).filter(|&hertz| hertz > 1),
        _ => None,
    }
}

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2` (Windows 11 24H2), which windows-sys does not have.
#[repr(C)]
#[derive(Default)]
struct AdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    color_encoding: i32,
    bits_per_channel: u32,
    /// `DISPLAYCONFIG_ADVANCED_COLOR_MODE`: 0 is SDR, 1 is wide color gamut and 2 is HDR.
    active_mode: i32,
}

/// Whether HDR is on, by GDI device name, with one entry for each target of a device.
fn hdr_states() -> Vec<(String, Option<bool>)> {
    let state =
        |path: DISPLAYCONFIG_PATH_INFO| Some((path_names(path)?.0, active_mode_is_hdr(&path).unwrap_or_else(|_| advanced_color_is_hdr(&path))));
    active_display_paths().into_iter().flatten().filter_map(state).collect()
}

/// The answer of Windows 11 24H2 and later, which names the color mode.
fn active_mode_is_hdr(path: &DISPLAYCONFIG_PATH_INFO) -> Result<Option<bool>, i32> {
    /// `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2`.
    const GET_ADVANCED_COLOR_INFO_2: i32 = 15;
    let mut color = AdvancedColorInfo2 {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: GET_ADVANCED_COLOR_INFO_2,
            size: std::mem::size_of::<AdvancedColorInfo2>() as u32,
            adapterId: path.targetInfo.adapterId,
            id: path.targetInfo.id,
        },
        ..Default::default()
    };
    // SAFETY: the header starts a writable packet and gives its complete size; an older Windows refuses the type.
    let result = unsafe { DisplayConfigGetDeviceInfo((&raw mut color).cast()) };
    if result == ERROR_SUCCESS as i32 { Ok(color_mode_is_hdr(color.active_mode)) } else { Err(result) }
}

fn color_mode_is_hdr(mode: i32) -> Option<bool> {
    match mode {
        0 | 1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// The answer of Windows 10 1703 and later.
fn advanced_color_is_hdr(path: &DISPLAYCONFIG_PATH_INFO) -> Option<bool> {
    let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size: std::mem::size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
            adapterId: path.targetInfo.adapterId,
            id: path.targetInfo.id,
        },
        ..Default::default()
    };
    // SAFETY: the header starts a writable packet and gives its complete size.
    if unsafe { DisplayConfigGetDeviceInfo((&raw mut color).cast()) } != ERROR_SUCCESS as i32 {
        return None;
    }
    // SAFETY: both members of the union are the same 32 bits.
    Some(flags_are_hdr(unsafe { color.Anonymous.value }))
}

/// `advancedColorEnabled` is bit 1. `wideColorEnforced`, bit 2, is also set when automatic color management turned it on
/// for an SDR display.
fn flags_are_hdr(flags: u32) -> bool {
    flags & 0b110 == 0b010
}

/// The HDR state when every target of `device` answers and agrees.
fn state_of(states: &[(String, Option<bool>)], device: &str) -> Option<bool> {
    let mut of_device = states.iter().filter(|(source, _)| source.eq_ignore_ascii_case(device)).map(|(_, on)| *on);
    let first = of_device.next()??;
    of_device.all(|on| on == Some(first)).then_some(first)
}

/// The name and registry key of the first monitor on the display adapter `device`.
fn monitor_of(device: &str) -> Option<(String, String)> {
    // The record lives in the iterator, which must outlive both reads.
    let mut monitors = w::EnumDisplayDevices(Some(device), Some(co::EDD::GET_DEVICE_INTERFACE_NAME));
    let monitor = monitors.next()?.ok()?;
    Some((monitor.DeviceString(), monitor.DeviceKey()))
}

/// Active display paths can change between the size and data requests. Retry only on a size change.
fn active_display_paths() -> Option<Vec<DISPLAYCONFIG_PATH_INFO>> {
    let flags = QDC_ONLY_ACTIVE_PATHS;
    for _ in 0..3 {
        let (mut paths, mut modes) = (0, 0);
        // SAFETY: both counts are writable, and the active-path flag needs no topology pointer.
        if unsafe { GetDisplayConfigBufferSizes(flags, &mut paths, &mut modes) } != ERROR_SUCCESS || paths == 0 {
            return None;
        }
        let mut path_info = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode_info = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        // SAFETY: both vectors hold the supplied number of initialized records and stay live for the call.
        let status =
            unsafe { QueryDisplayConfig(flags, &mut paths, path_info.as_mut_ptr(), &mut modes, mode_info.as_mut_ptr(), std::ptr::null_mut()) };
        match status {
            ERROR_SUCCESS => {
                path_info.truncate(paths as usize);
                return Some(path_info);
            }
            ERROR_INSUFFICIENT_BUFFER => continue,
            _ => return None,
        }
    }
    None
}

fn active_target_names() -> Vec<(String, String)> {
    active_display_paths().into_iter().flatten().filter_map(path_names).collect()
}

/// Pair the GDI source name with the target's friendly name. Keep an unnamed target in the result
/// so a mirrored source does not look like a single display merely because a target lookup failed.
fn path_names(path: DISPLAYCONFIG_PATH_INFO) -> Option<(String, String)> {
    let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
            adapterId: path.sourceInfo.adapterId,
            id: path.sourceInfo.id,
        },
        ..Default::default()
    };
    // SAFETY: the header starts a writable source-name packet and gives its complete size.
    if unsafe { DisplayConfigGetDeviceInfo((&raw mut source).cast()) } != ERROR_SUCCESS as i32 {
        return None;
    }
    let device = from_wide(&source.viewGdiDeviceName);
    if device.is_empty() {
        return None;
    }

    let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
            adapterId: path.targetInfo.adapterId,
            id: path.targetInfo.id,
        },
        ..Default::default()
    };
    // SAFETY: the header starts a writable target-name packet and gives its complete size.
    let friendly = if unsafe { DisplayConfigGetDeviceInfo((&raw mut target).cast()) } == ERROR_SUCCESS as i32 {
        from_wide(&target.monitorFriendlyDeviceName)
    } else {
        String::new()
    };
    Some((device, friendly))
}

fn display_name<'a>(targets: &'a [(String, String)], device: &str, child: Option<&'a str>) -> &'a str {
    let mut matching = targets.iter().filter(|(source, _)| source.eq_ignore_ascii_case(device));
    let friendly = matching.next().map(|(_, name)| name.trim());
    // A mirrored GDI source may have several physical targets. Keep its child label rather than
    // picking one target arbitrarily or repeating the adapter's name.
    if let Some(name) = friendly.filter(|name| !name.is_empty() && matching.next().is_none()) {
        return name;
    }
    child.map(str::trim).unwrap_or_default()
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
    fn only_hdr_mode_reports_hdr() {
        assert_eq!([0, 1, 2, 3, -1].map(color_mode_is_hdr), [Some(false), Some(false), Some(true), None, None]);
    }

    #[test]
    fn the_friendly_name_follows_the_gdi_source_with_child_and_unnamed_fallbacks() {
        let targets = [
            (r"\\.\DISPLAY2".into(), "Desk monitor".into()),
            (r"\\.\DISPLAY1".into(), "Built-in panel".into()),
            (r"\\.\DISPLAY3".into(), "Projector".into()),
            (r"\\.\DISPLAY3".into(), " ".into()),
            (r"\\.\DISPLAY4".into(), "".into()),
        ];
        assert_eq!(display_name(&targets, r"\\.\display1", Some("Generic PnP Monitor")), "Built-in panel");
        assert_eq!(display_name(&targets, r"\\.\DISPLAY2", None), "Desk monitor");
        assert_eq!(display_name(&targets, r"\\.\DISPLAY3", Some("Mirrored monitor")), "Mirrored monitor");
        assert_eq!(display_name(&targets, r"\\.\DISPLAY4", Some(" Child display ")), "Child display");
        assert_eq!(display_name(&targets, r"\\.\DISPLAY5", Some(" ")), "");
    }

    #[test]
    fn the_color_state_of_mirrored_targets_counts_only_when_they_agree() {
        let states = [
            (r"\\.\DISPLAY1".to_owned(), Some(true)),
            (r"\\.\DISPLAY1".to_owned(), Some(true)),
            (r"\\.\DISPLAY2".to_owned(), Some(true)),
            (r"\\.\DISPLAY2".to_owned(), Some(false)),
            (r"\\.\DISPLAY3".to_owned(), Some(true)),
            (r"\\.\DISPLAY3".to_owned(), None),
            (r"\\.\DISPLAY4".to_owned(), Some(false)),
        ];
        assert_eq!(state_of(&states, r"\\.\display1"), Some(true));
        assert_eq!(state_of(&states, r"\\.\DISPLAY2"), None);
        assert_eq!(state_of(&states, r"\\.\DISPLAY3"), None);
        assert_eq!(state_of(&states, r"\\.\DISPLAY4"), Some(false));
        assert_eq!(state_of(&states, r"\\.\DISPLAY5"), None);
        // On, on for an SDR display's color management, and supported only.
        assert_eq!([0b011, 0b111, 0b001].map(flags_are_hdr), [true, false, false]);
    }

    #[test]
    fn a_screen_holds_its_work_area() {
        for Screen { area: [x, y, width, height], work_area: [left, top, wide, high], .. } in screens() {
            assert!(left >= x && top >= y && left + wide <= x + width && top + high <= y + height);
        }
    }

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
