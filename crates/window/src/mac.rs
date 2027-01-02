//! The macOS traffic lights, measured, so an app-drawn title bar fits around them.
//!
//! AppKit places the lights; their size and position change between macOS versions (they grew
//! in macOS 26). [`measure`] reads the zoom button of a titled window with a full-size content
//! view and gives the [`MacInset`] the title bar reserves. [`Cache`] keeps the result: the AppKit
//! calls run again only after leaving full screen or when the scale changes. Before a window
//! exists [`os_default`] gives [`default_inset`] for the running macOS version.
//!
//! # Checklist on a Mac
//!
//! Run an app that reserves this inset on macOS 26 and 27, one window with the
//! app-drawn bar, and compare against the real lights:
//!
//! - The reserved leading space ends one gap after the green button; the bar's content centres
//!   on the lights' centre line.
//! - A second window of the same app gets the same inset.
//! - Full screen: the inset is `None` and the bar's content starts at the left edge. Leaving
//!   full screen restores the inset with no frame at the default.
//! - Dragging the window between a Retina and a non-Retina display re-measures; the inset stays
//!   equal to the lights.

use crate::policy::MacInset;

/// How far AppKit's corner resize area reaches into a titled, resizable window along each edge: AppKit takes a press
/// there before the content sees it and shows its resize cursor. Measured on macOS 26 as a 19 pt square at each
/// corner, about 15 pt of it inside a square-cornered window
/// (<https://noheger.at/blog/2026/01/11/the-struggle-of-resizing-windows-on-macos-tahoe/>); there is no published
/// measurement for earlier releases.
pub const RESIZE_CORNER: f32 = 15.0;

/// How far AppKit's edge resize area reaches into the content between the corners: a few points; most of it lies
/// outside the window.
pub const RESIZE_EDGE: f32 = 4.0;

/// Whether `at`, in the coordinates of a window's content of `size` (points from its top-left corner), lies in
/// AppKit's resize areas: a [`RESIZE_CORNER`] square at each corner and a [`RESIZE_EDGE`] strip along each edge.
pub fn in_resize_area(size: [f32; 2], at: [f32; 2]) -> bool {
    let [w, h] = size;
    let [x, y] = at;
    let inside = (0.0..=w).contains(&x) && (0.0..=h).contains(&y);
    let near = |pos: f32, len: f32, reach: f32| pos <= reach || pos >= len - reach;
    inside && ((near(x, w, RESIZE_CORNER) && near(y, h, RESIZE_CORNER)) || near(x, w, RESIZE_EDGE) || near(y, h, RESIZE_EDGE))
}

/// The three buttons as AppKit laid them out, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lights {
    /// The far edge of the zoom button (the last of the three) from the window edge the lights start at: its right edge
    /// from the left edge, or, with the lights at the right ([`MacInset::lights_right`]), its left edge from the right.
    pub right: f32,
    /// The lights' vertical centre below the window's top.
    pub centre_from_top: f32,
    /// A button's diameter.
    pub size: f32,
}

/// Largest plausible distance of the lights' centre from the window top, in points.
const MAX_CENTRE_FROM_TOP: f32 = 40.0;
/// Largest plausible distance of the zoom button's right edge from the window's left, in points.
const MAX_RIGHT: f32 = 200.0;

/// The inset for measured lights: the lights are centred in a band `2 * centre_from_top` tall,
/// and content starts the band's side gap after them, the same gap they keep from the top.
/// `None` for a measurement that is not a plausible button.
pub fn inset_from_lights(lights: Lights) -> Option<MacInset> {
    let Lights { right, centre_from_top, size } = lights;
    // The bounds keep out a full-screen window, whose lights sit in the toolbar window about
    // 1000 pt from the left.
    let sane = [right, centre_from_top, size].iter().all(|v| v.is_finite() && *v > 0.0)
        && size <= 2.0 * centre_from_top
        && centre_from_top <= MAX_CENTRE_FROM_TOP
        && right <= MAX_RIGHT;
    sane.then_some(MacInset { leading: right + (centre_from_top - size / 2.0), centre_from_top, lights_right: false })
}

/// The inset for macOS `major` (26 for Tahoe) before a window exists to measure.
///
/// Before 26 the lights are 12 pt, 20 pt apart, 7 pt from the left, in a 28 pt band: 67 / 14.
/// DeckCraft measured macOS 27 at 14 pt, 23 pt apart, 9 pt from the left, in a 32 pt band:
/// 78 / 16. macOS 26 has not been measured; it shares 27's redesigned lights, so it uses the same.
pub fn default_inset(major: u32) -> MacInset {
    let lights = if major >= 26 {
        Lights { right: 9.0 + 2.0 * 23.0 + 14.0, centre_from_top: 16.0, size: 14.0 }
    } else {
        Lights { right: 7.0 + 2.0 * 20.0 + 12.0, centre_from_top: 14.0, size: 12.0 }
    };
    inset_from_lights(lights).unwrap_or_default()
}

/// The measured inset, kept as app state and re-measured when the scale changes or full screen ends.
#[derive(Clone, Debug, Default)]
pub struct Cache {
    measured: Option<MacInset>,
    scale: Option<u32>,
}

impl Cache {
    /// The inset for this frame. `measure` runs only when there is no measurement, the scale
    /// changed since it, or full screen ended since it; it returns `None` while no window can be
    /// measured, and the next frame tries again. Without a measurement the result is `default`.
    /// `None` in full screen.
    pub fn inset(
        &mut self,
        scale: f32,
        fullscreen: bool,
        default: impl FnOnce() -> MacInset,
        measure: impl FnOnce() -> Option<MacInset>,
    ) -> Option<MacInset> {
        if fullscreen {
            // The lights move or hide in full screen; what was measured is out of date.
            self.measured = None;
            return None;
        }
        let key = scale.to_bits();
        if self.scale != Some(key) {
            self.measured = None;
        }
        if self.measured.is_none() {
            self.measured = measure();
            self.scale = self.measured.map(|_| key);
        }
        Some(self.measured.unwrap_or_else(default))
    }

    /// Whether the last measurement found the lights at the window's right end ([`MacInset::lights_right`]); false
    /// before a window was measured.
    pub fn lights_right(&self) -> bool {
        self.measured.is_some_and(|inset| inset.lights_right)
    }
}

/// The inset for the running macOS version before a window exists to measure; [`MacInset::default`] elsewhere.
#[cfg(all(feature = "appkit", target_os = "macos"))]
pub fn os_default() -> MacInset {
    use objc2_foundation::NSProcessInfo;
    let major = NSProcessInfo::processInfo().operatingSystemVersion().majorVersion;
    default_inset(u32::try_from(major).unwrap_or(0))
}

/// The inset for the running macOS version before a window exists to measure; [`MacInset::default`] elsewhere.
#[cfg(not(all(feature = "appkit", target_os = "macos")))]
pub fn os_default() -> MacInset {
    MacInset::default()
}

/// One measurement of the first titled full-size-content window, without the cache. `None` when no such window
/// exists, off the main thread, and off macOS.
#[cfg(all(feature = "appkit", target_os = "macos"))]
pub fn measure() -> Option<MacInset> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSUserInterfaceLayoutDirection, NSWindowButton, NSWindowStyleMask};

    // eframe runs the app on the main thread; anywhere else AppKit is out of reach.
    let mtm = MainThreadMarker::new()?;
    // Every titled window with a full-size content view has the same geometry; floating panels
    // hide the buttons and are skipped.
    // A window in full screen is skipped: its buttons live in the full-screen toolbar window.
    let window = NSApplication::sharedApplication(mtm).windows().to_vec().into_iter().find(|w| {
        let mask = w.styleMask();
        mask.contains(NSWindowStyleMask::Titled)
            && mask.contains(NSWindowStyleMask::FullSizeContentView)
            && !mask.contains(NSWindowStyleMask::FullScreen)
            && w.standardWindowButton(NSWindowButton::CloseButton).is_some_and(|close| !close.isHidden())
            && w.standardWindowButton(NSWindowButton::ZoomButton).and_then(|zoom| zoom.window()).is_some_and(|owner| owner == *w)
    })?;
    let zoom = window.standardWindowButton(NSWindowButton::ZoomButton)?;
    // Window coordinates count up from the bottom.
    let frame = zoom.convertRect_toView(zoom.bounds(), None);
    let window_size = window.frame().size;
    // A right-to-left titlebar (a right-to-left system language) lays the lights out from the right edge, the zoom
    // button leftmost: the reserved room is measured from that edge.
    let lights_right = window.windowTitlebarLayoutDirection() == NSUserInterfaceLayoutDirection::RightToLeft;
    let far = if lights_right { window_size.width - frame.origin.x } else { frame.origin.x + frame.size.width };
    inset_from_lights(Lights {
        right: far as f32,
        centre_from_top: (window_size.height - (frame.origin.y + frame.size.height / 2.0)) as f32,
        size: frame.size.height as f32,
    })
    .map(|inset| inset.with_lights_right(lights_right))
}

/// One measurement of the first titled full-size-content window, without the cache. `None` when no such window
/// exists, off the main thread, and off macOS.
#[cfg(not(all(feature = "appkit", target_os = "macos")))]
pub fn measure() -> Option<MacInset> {
    None
}

/// Sets the `movable` flag of the key window when it has a full-size content view, whose transparent title strip
/// AppKit would otherwise move the window from: the app's own title bar or a tool window's title row says where it
/// may. `applied` holds the value last set. Does nothing off macOS.
pub fn set_movable(movable: bool, applied: &mut Option<bool>) {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSApplication, NSWindowStyleMask};

        // eframe runs the app on the main thread; anywhere else AppKit is out of reach.
        let Some(mtm) = MainThreadMarker::new() else { return };
        let Some(window) = NSApplication::sharedApplication(mtm).keyWindow() else { return };
        if window.styleMask().contains(NSWindowStyleMask::FullSizeContentView) {
            window.setMovable(movable);
            *applied = Some(movable);
        }
    }
    #[cfg(not(all(feature = "appkit", target_os = "macos")))]
    let _ = (movable, applied);
}

/// Whether AppKit calls the app's window titled `title` zoomed now (`NSWindow.isZoomed`). egui-winit reads the state on
/// macOS only when it creates the window, so what it reports is out of date after the user zooms or resizes the window
/// (<https://github.com/emilk/egui/issues/3494>).
///
/// A window is found by title, as in [`set_opacity`]. `None` when no window has the title, when several have it and
/// their states differ, off the main thread and off macOS. Also `None` when a window with the title is a sheet, cannot
/// be resized by the user or has no title bar: `isZoomed` does not tell the state of such a window, and another window
/// with its title does not answer for it.
pub fn is_zoomed(title: &str) -> Option<bool> {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSApplication, NSWindowStyleMask};
        use objc2_foundation::NSString;

        let mtm = MainThreadMarker::new()?;
        let title = NSString::from_str(title);
        let zooms = NSWindowStyleMask::Titled | NSWindowStyleMask::Resizable;
        let mut state = None;
        for window in NSApplication::sharedApplication(mtm).windows().iter().filter(|window| window.title().isEqualToString(&title)) {
            if window.isSheet() || !window.styleMask().contains(zooms) {
                return None;
            }
            let zoomed = window.isZoomed();
            if state.is_some_and(|state| state != zoomed) {
                return None;
            }
            state = Some(zoomed);
        }
        state
    }
    #[cfg(not(all(feature = "appkit", target_os = "macos")))]
    {
        let _ = title;
        None
    }
}

/// Orders every visible or minimised app window to the front without activating the app. Returns whether it did: on
/// macOS with `appkit`, on the main thread; `false` off the main thread and elsewhere.
pub fn order_front_without_activating() -> bool {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSApplication;
        let Some(mtm) = MainThreadMarker::new() else { return false };
        for window in NSApplication::sharedApplication(mtm).windows().iter() {
            if window.isVisible() || window.isMiniaturized() {
                window.orderFrontRegardless();
            }
        }
        true
    }
    #[cfg(not(all(feature = "appkit", target_os = "macos")))]
    {
        false
    }
}

/// Puts the shown AppKit window titled `title` in front of the others at its level, without making it the key window. A
/// level change alone moves no window on macOS. A window of an app that is not active stays behind the active app's windows
/// at its level. Returns whether one shown window has the title: a hidden one is not shown by this, and of two none is
/// moved. Does nothing off macOS.
pub fn order_front(title: &str) -> bool {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSApplication;
        use objc2_foundation::NSString;

        let Some(mtm) = MainThreadMarker::new() else { return false };
        let title = NSString::from_str(title);
        let windows = NSApplication::sharedApplication(mtm).windows();
        let mut titled = windows.iter().filter(|window| window.isVisible() && window.title().isEqualToString(&title));
        let (Some(window), None) = (titled.next(), titled.next()) else { return false };
        window.orderFront(None);
        true
    }
    #[cfg(not(all(feature = "appkit", target_os = "macos")))]
    {
        let _ = title;
        false
    }
}

/// Sets the opacity (1 is opaque) of the AppKit windows titled `title`. egui has no viewport command for it, so this
/// goes to AppKit, which fades content, corners and shadow together. A window's native handle is a raw
/// `NSView` pointer and turning that into an `NSWindow` needs `unsafe`, so the window is found by title; two
/// windows with one title fade together. Returns whether a window was found. Does nothing off macOS.
pub fn set_opacity(title: &str, opacity: f32) -> bool {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSApplication;
        use objc2_foundation::NSString;

        let Some(mtm) = MainThreadMarker::new() else { return false };
        let title = NSString::from_str(title);
        let opacity = f64::from(opacity);
        let mut found = false;
        for window in NSApplication::sharedApplication(mtm).windows().iter() {
            if window.title().isEqualToString(&title) {
                found = true;
                if window.alphaValue() != opacity {
                    window.setAlphaValue(opacity);
                }
            }
        }
        found
    }
    #[cfg(not(all(feature = "appkit", target_os = "macos")))]
    {
        let _ = (title, opacity);
        false
    }
}

/// One attachment of a sheet. Keep this until the dialog closes.
#[must_use]
pub struct Sheet {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    child: isize,
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    parent: isize,
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    ended: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// Attaches a new sheet by window title. Returns no handle if either window is missing,
/// the child already belongs to a sheet session, or AppKit is unavailable.
pub fn begin_sheet(parent: &str, sheet: &str) -> Option<Sheet> {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    {
        let child = titled(sheet)?;
        let parent = titled(parent)?;
        if child == parent || child.sheetParent().is_some() || parent.attachedSheet().is_some() {
            return None;
        }
        let ended = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done = ended.clone();
        let completion = block2::RcBlock::new(move |_: isize| done.store(true, std::sync::atomic::Ordering::Relaxed));
        parent.beginSheet_completionHandler(&child, Some(&completion));
        (child.sheetParent().as_ref() == Some(&parent)).then(|| Sheet { child: child.windowNumber(), parent: parent.windowNumber(), ended })
    }
    #[cfg(not(all(feature = "appkit", target_os = "macos")))]
    {
        let _ = (parent, sheet);
        None
    }
}

/// Ends just the attachment returned by [`begin_sheet`], even if the window was renamed.
/// Call on the main thread. A call on another thread returns false and leaves the handle
/// available for a retry. AppKit can also end the attachment independently.
pub fn end_sheet(sheet: &Sheet) -> bool {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    {
        let Some(mtm) = objc2::MainThreadMarker::new() else { return false };
        if sheet.ended.load(std::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        let Some(child) = app.windowWithWindowNumber(sheet.child) else { return false };
        let Some(parent) = child.sheetParent().filter(|p| p.windowNumber() == sheet.parent) else { return false };
        parent.endSheet(&child);
        true
    }
    #[cfg(not(all(feature = "appkit", target_os = "macos")))]
    {
        let _ = sheet;
        false
    }
}

/// The first AppKit window titled `title`.
#[cfg(all(feature = "appkit", target_os = "macos"))]
fn titled(title: &str) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    let mtm = objc2::MainThreadMarker::new()?;
    let title = objc2_foundation::NSString::from_str(title);
    objc2_app_kit::NSApplication::sharedApplication(mtm).windows().iter().find(|window| window.title().isEqualToString(&title))
}
