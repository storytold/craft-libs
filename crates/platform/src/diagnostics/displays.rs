//! The displays with their usable areas.

use std::time::Duration;

use serde::Serialize;

use super::fact::Slot;

/// One display, without its name or serial number.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DisplayFacts {
    /// Left, top, width and height on the desktop, with y down from the top of the primary display: in points on macOS
    /// and in physical pixels elsewhere.
    pub area: [i32; 4],
    /// The part of `area` that the menu bar, taskbar, dock and panels leave free, in the same units.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usable_area: Option<[i32; 4]>,
    /// Width and height in physical pixels.
    pub pixels: [u32; 2],
    /// The scale factor in percent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale_percent: Option<u32>,
    /// The refresh rate in thousandths of a hertz. On macOS, a display with a variable rate reports its highest rate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_millihertz: Option<u32>,
    /// Whether HDR is on (Windows), or whether the display can show more than plain white (macOS).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hdr: Option<bool>,
    /// Whether this is the primary display.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary: Option<bool>,
}

impl DisplayFacts {
    /// A display that shows `area` of the desktop with `pixels`. Set the other fields that are known.
    pub fn new(area: [i32; 4], pixels: [u32; 2]) -> Self {
        Self { area, pixels, ..Self::default() }
    }
}

/// The system's list, where a fact that it lacks comes from the display of `app` with the same area; the app's list when
/// the system has none.
pub(super) fn merged(system: Option<Vec<DisplayFacts>>, app: &[DisplayFacts]) -> Option<Vec<DisplayFacts>> {
    let mut list = system.unwrap_or_default();
    if list.is_empty() {
        return (!app.is_empty()).then(|| app.to_vec());
    }
    for display in &mut list {
        if let Some(same) = app.iter().find(|same| same.area == display.area) {
            display.usable_area = display.usable_area.or(same.usable_area);
            display.scale_percent = display.scale_percent.or(same.scale_percent);
            display.refresh_millihertz = display.refresh_millihertz.or(same.refresh_millihertz);
            display.hdr = display.hdr.or(same.hdr);
            display.primary = display.primary.or(same.primary);
        }
    }
    Some(list)
}

/// A factor as a whole percent.
#[cfg(any(target_os = "macos", test))]
pub(super) fn percent(scale: f64) -> Option<u32> {
    rounded_positive(scale * 100.0)
}

/// A rate in hertz as thousandths.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
pub(super) fn millihertz(hertz: f64) -> Option<u32> {
    rounded_positive(hertz * 1000.0)
}

/// Rounds to a positive integer that fits in a `u32`.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn rounded_positive(value: f64) -> Option<u32> {
    let rounded = value.round();
    (1.0..=f64::from(u32::MAX)).contains(&rounded).then_some(rounded as u32)
}

/// The refresh rate of an X11 mode from its pixel clock and its total size. An interlaced mode draws half of the lines
/// each time, and a double-scan mode draws each line twice.
#[cfg(any(target_os = "linux", test))]
pub(super) fn mode_rate(dot_clock: u32, [width, height]: [u16; 2], interlaced: bool, double_scan: bool) -> Option<u32> {
    let lines = f64::from(height) * if double_scan { 2.0 } else { 1.0 } / if interlaced { 2.0 } else { 1.0 };
    millihertz(f64::from(dot_clock) / (f64::from(width) * lines))
}

/// A rectangle of AppKit (x, y, width, height, with y up from the bottom of the primary screen) with y down from the top
/// of the primary screen, which is `primary_height` tall.
#[cfg(any(target_os = "macos", test))]
pub(super) fn flipped([x, y, width, height]: [f64; 4], primary_height: f64) -> [i32; 4] {
    [x, primary_height - y - height, width, height].map(|value| value.round() as i32)
}

/// The displays from Core Graphics. AppKit tells the usable areas, scales and HDR on the main thread only; when that
/// thread does not answer within `limit`, or still has the request before this one in `main_thread`, they are left out.
#[cfg(target_os = "macos")]
pub(super) fn read(limit: Duration, main_thread: &Slot) -> Option<Vec<DisplayFacts>> {
    use objc2_core_graphics::{CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMode, CGMainDisplayID};
    let displays: Vec<_> = craft_appkit::display::active_displays(64)?
        .into_iter()
        .filter_map(|id| {
            let mode = CGDisplayCopyDisplayMode(id)?;
            let mode = Some(&*mode);
            let bounds = CGDisplayBounds(id);
            let area = [bounds.origin.x, bounds.origin.y, bounds.size.width, bounds.size.height].map(|value| value.round() as i32);
            let pixels = [CGDisplayMode::pixel_width(mode), CGDisplayMode::pixel_height(mode)].map(|value| u32::try_from(value).unwrap_or(0));
            let refresh_millihertz = millihertz(CGDisplayMode::refresh_rate(mode));
            Some(DisplayFacts { refresh_millihertz, primary: Some(id == CGMainDisplayID()), ..DisplayFacts::new(area, pixels) })
        })
        .collect();
    if displays.is_empty() {
        return None;
    }
    let (tx, screens) = std::sync::mpsc::channel();
    // One request waits at most: a main thread that is stuck does not find a queue of them when it goes on.
    if let Some(busy) = main_thread.take() {
        dispatch2::DispatchQueue::main().exec_async(move || {
            let answer = screens_on_main();
            drop(busy);
            let _ = tx.send(answer);
        });
    }
    merged(Some(displays), &screens.recv_timeout(limit).unwrap_or_default())
}

/// What AppKit tells about the screens. Empty off the main thread.
#[cfg(target_os = "macos")]
fn screens_on_main() -> Vec<DisplayFacts> {
    let Some(main) = objc2::MainThreadMarker::new() else { return Vec::new() };
    let screens = objc2_app_kit::NSScreen::screens(main);
    let edges = |rect: objc2_foundation::NSRect| [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height];
    let Some(primary_height) = screens.firstObject().map(|screen| screen.frame().size.height) else { return Vec::new() };
    // macOS 11 does not have this one.
    let refresh = |screen: &objc2_app_kit::NSScreen| {
        use objc2::runtime::NSObjectProtocol as _;
        screen.respondsToSelector(objc2::sel!(maximumFramesPerSecond)).then(|| screen.maximumFramesPerSecond() as f64)
    };
    let facts = |screen: objc2::rc::Retained<objc2_app_kit::NSScreen>| DisplayFacts {
        area: flipped(edges(screen.frame()), primary_height),
        usable_area: Some(flipped(edges(screen.visibleFrame()), primary_height)),
        scale_percent: percent(screen.backingScaleFactor()),
        refresh_millihertz: refresh(&screen).and_then(millihertz),
        hdr: Some(screen.maximumPotentialExtendedDynamicRangeColorComponentValue() > 1.0),
        ..DisplayFacts::default()
    };
    screens.iter().map(facts).collect()
}

#[cfg(windows)]
pub(super) fn read(_limit: Duration, _main_thread: &Slot) -> Option<Vec<DisplayFacts>> {
    let facts = |screen: craft_win32::display::Screen| {
        let [_, _, width, height] = screen.area;
        DisplayFacts {
            area: screen.area,
            usable_area: Some(screen.work_area),
            pixels: [width, height].map(|value| u32::try_from(value).unwrap_or(0)),
            scale_percent: screen.dpi.map(|dpi| (dpi * 100 + 48) / 96),
            refresh_millihertz: screen.refresh_hertz.and_then(|hertz| hertz.checked_mul(1000)),
            hdr: screen.hdr,
            primary: Some(screen.primary),
        }
    };
    Some(craft_win32::display::screens().into_iter().map(facts).collect())
}

/// The shared part of two rectangles given as left, top, width and height.
#[cfg(any(target_os = "linux", test))]
pub(super) fn intersection(first: [i32; 4], second: [i32; 4]) -> Option<[i32; 4]> {
    let [x, y, width, height] = first.map(i64::from);
    let [other_x, other_y, other_width, other_height] = second.map(i64::from);
    let left = x.max(other_x);
    let top = y.max(other_y);
    let right = (x + width).min(other_x + other_width);
    let bottom = (y + height).min(other_y + other_height);
    if left >= right || top >= bottom {
        return None;
    }
    Some([i32::try_from(left).ok()?, i32::try_from(top).ok()?, i32::try_from(right - left).ok()?, i32::try_from(bottom - top).ok()?])
}

/// The monitors of an X11 session. The app's list stands in when RandR reports no monitors or the session is Wayland.
#[cfg(target_os = "linux")]
pub(super) fn read(_limit: Duration, _main_thread: &Slot) -> Option<Vec<DisplayFacts>> {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::randr::{ConnectionExt as _, ModeFlag};
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

    if super::desktop::session(&super::probe::Here) != Some(super::SessionKind::X11) {
        return None;
    }
    let (connection, index) = x11rb::connect(None).ok()?;
    let screen = connection.setup().roots.get(index)?;
    let root = screen.root;
    let monitors =
        connection.randr_get_monitors(root, true).ok().and_then(|cookie| cookie.reply().ok()).map(|reply| reply.monitors).unwrap_or_default();
    if monitors.is_empty() {
        return None;
    }
    let numbers = |name: &[u8], offset: u32, length: u32| -> Option<Vec<i32>> {
        let atom = connection.intern_atom(true, name).ok()?.reply().ok()?.atom;
        let reply = connection.get_property(false, root, atom, AtomEnum::CARDINAL, offset, length).ok()?.reply().ok()?;
        Some(reply.value32()?.filter_map(|value| i32::try_from(value).ok()).collect())
    };
    // `_NET_WORKAREA` gives one rectangle for the whole virtual desktop.
    let work_area = || {
        let current = numbers(b"_NET_CURRENT_DESKTOP", 0, 1)?.first().copied()?;
        let offset = u32::try_from(current).ok()?.checked_mul(4)?;
        <[i32; 4]>::try_from(numbers(b"_NET_WORKAREA", offset, 4)?).ok()
    };
    let resources = connection.randr_get_screen_resources_current(root).ok().and_then(|cookie| cookie.reply().ok());
    let refresh = |output: u32| {
        let resources = resources.as_ref()?;
        let crtc = connection.randr_get_output_info(output, resources.config_timestamp).ok()?.reply().ok()?.crtc;
        let mode = connection.randr_get_crtc_info(crtc, resources.config_timestamp).ok()?.reply().ok()?.mode;
        let mode = resources.modes.iter().find(|listed| listed.id == mode)?;
        let flag = |flag: ModeFlag| mode.mode_flags.contains(flag);
        mode_rate(mode.dot_clock, [mode.htotal, mode.vtotal], flag(ModeFlag::INTERLACE), flag(ModeFlag::DOUBLE_SCAN))
    };
    let single = monitors.len() == 1;
    let facts = monitors.iter().map(|monitor| {
        let area = [monitor.x.into(), monitor.y.into(), monitor.width.into(), monitor.height.into()];
        DisplayFacts {
            area,
            usable_area: if single { work_area().and_then(|work| intersection(area, work)) } else { None },
            pixels: [monitor.width.into(), monitor.height.into()],
            refresh_millihertz: monitor.outputs.first().and_then(|output| refresh(*output)),
            primary: Some(monitor.primary),
            ..DisplayFacts::default()
        }
    });
    Some(facts.collect())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(super) fn read(_limit: Duration, _main_thread: &Slot) -> Option<Vec<DisplayFacts>> {
    None
}
