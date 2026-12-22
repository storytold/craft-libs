//! `WindowSystem`: the OS calls the window host makes outside egui (desktop pointer, mouse button, modifier and key
//! state, monitors). egui-free. `SystemWindows` is the running platform's, `ListingWindows` the running platform's
//! with the monitors from a listing the app supplies, `FakeSystem` the scripted implementation for tests.

use craft_behavior::Monitor;
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

/// The mouse buttons the OS reports down, with no egui types.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeldButtons(u8);

impl HeldButtons {
    /// No button.
    pub const NONE: HeldButtons = HeldButtons(0);
    /// The primary button.
    pub const PRIMARY: HeldButtons = HeldButtons(1);
    /// The secondary button.
    pub const SECONDARY: HeldButtons = HeldButtons(2);
    /// The middle button.
    pub const MIDDLE: HeldButtons = HeldButtons(4);
    /// The first extra button.
    pub const EXTRA1: HeldButtons = HeldButtons(8);
    /// The second extra button.
    pub const EXTRA2: HeldButtons = HeldButtons(16);

    /// Whether every button of `b` is down.
    pub fn contains(self, b: HeldButtons) -> bool {
        self.0 & b.0 == b.0
    }

    /// Adds the buttons of `b`.
    pub fn insert(&mut self, b: HeldButtons) {
        self.0 |= b.0;
    }
}

/// The buttons down from the state of the physical left, right, middle and two extra buttons, in that order. With
/// `swapped`, the right button is the primary one and the left button the secondary one.
#[cfg_attr(not(windows), allow(dead_code))]
fn physical_buttons(physical: [bool; 5], swapped: bool) -> HeldButtons {
    let [left, right, middle, extra1, extra2] = physical;
    let (primary, secondary) = if swapped { (right, left) } else { (left, right) };
    let mut held = HeldButtons::NONE;
    for (down, button) in [
        (primary, HeldButtons::PRIMARY),
        (secondary, HeldButtons::SECONDARY),
        (middle, HeldButtons::MIDDLE),
        (extra1, HeldButtons::EXTRA1),
        (extra2, HeldButtons::EXTRA2),
    ] {
        if down {
            held.insert(button);
        }
    }
    held
}

/// One reading of the desktop pointer.
#[derive(Clone, Copy, Debug)]
pub struct DesktopPointer {
    /// The platform's desktop points, when it can convert the sampled position.
    pub points: Option<[f32; 2]>,
    /// Physical desktop pixels, when the platform reports them for the same reading.
    pub pixels: Option<[f32; 2]>,
}

/// OS services the multi-window driver reads. Every method runs on the UI thread: in its `set_input` or, for
/// [`window_states`](Self::window_states), before and after the root window's pass; all outside every egui lock.
pub trait WindowSystem: Send + Sync {
    /// The system pointer in desktop points, or `None` where the platform does not tell (Wayland, the web).
    fn desktop_pointer(&self) -> Option<[f32; 2]>;

    /// The pointer in desktop points, with the physical position when available.
    fn desktop_pointer_sample(&self) -> Option<DesktopPointer> {
        self.desktop_pointer().map(|points| DesktopPointer { points: Some(points), pixels: None })
    }

    /// Every mouse button down now, or `None` where the platform does not tell. Read while the OS moves a window for a
    /// drag and sends the app no pointer events, and to find a release the window never received.
    fn buttons_held(&self) -> Option<HeldButtons>;

    /// Asks the input method to drop its marked text. Returns whether it did.
    fn discard_marked_text(&self) -> bool;

    /// Whether the platform's command modifier (Cmd on macOS, Ctrl elsewhere) is down now, or `None` where the platform
    /// does not tell. Read while the OS moves a window for a drag and sends the app no key events.
    fn command_held(&self) -> Option<bool>;

    /// Whether the physical key `name` is down now, or `None` where the platform does not tell or has no such key.
    /// `name` is the key's name as `egui::Key::name` gives it (`"Space"`, `"A"`, `"Left"`), for the key at that place
    /// on a US keyboard. On macOS, a key the keypad also types (a digit, Enter, Period, Slash, Minus or Equals) is down
    /// while either its main key or its keypad key is down, since the key stage holds a keypad press as the key it
    /// types. Plus reads its keypad key. Read to find a key release the window never receives.
    fn key_held(&self, name: &str) -> Option<bool> {
        let _ = name;
        None
    }

    /// Whether the app is the active app now, or `None` where the platform does not tell. Read so that a window focus
    /// change the app never received (one lost while the computer slept) does not keep its palettes above other apps.
    fn app_active(&self) -> Option<bool> {
        None
    }

    /// The connected monitors. Read on the UI thread at any time, the root window's options included, before the window
    /// and its event loop exist: an implementation answers with what it knows then rather than waiting for either, which
    /// is no monitor for a listing that needs the window ([`ListingWindows`]).
    fn monitors(&self) -> Vec<Monitor>;

    /// The state of the app's window titled `title`, where the platform knows it better than the window facts
    /// egui-winit reports: on macOS `maximized` and `minimized` are only current in a window's first frame. `None` where
    /// the platform tells nothing of the sort, and where it cannot find that window. Read when the window's rect changed
    /// or once in a while, not each frame.
    fn window_states(&self, title: &str) -> Option<WindowStates> {
        let _ = title;
        None
    }
}

/// What the platform reports about a window's state, where the window facts egui-winit gives are stale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct WindowStates {
    /// The window is maximized (zoomed). `None` where the platform does not say.
    pub maximized: Option<bool>,
    /// The window is minimized. `None` where the platform does not say.
    pub minimized: Option<bool>,
}

/// A platform with none of the services: the pointer is unknown and no monitors are listed.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoWindows;

impl WindowSystem for NoWindows {
    fn desktop_pointer(&self) -> Option<[f32; 2]> {
        None
    }

    fn buttons_held(&self) -> Option<HeldButtons> {
        None
    }

    fn discard_marked_text(&self) -> bool {
        false
    }

    fn command_held(&self) -> Option<bool> {
        None
    }

    fn monitors(&self) -> Vec<Monitor> {
        Vec::new()
    }
}

/// The running platform's services. AppKit tells the pointer, the primary button, Cmd and whether the app is active on
/// macOS, and Core Graphics the state of a key (with the `appkit` feature); Windows tells the pointer, the mouse buttons and Ctrl; elsewhere
/// none is told. It lists no monitors.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemWindows;

impl WindowSystem for SystemWindows {
    /// AppKit measures from the bottom-left of the primary screen (the one with the menu bar, first in
    /// `NSScreen::screens`), y up; winit flips window positions against that screen's height, whichever screen a
    /// window is on, so the pointer is flipped the same way. Windows tells physical pixels, and winit gives a window's
    /// position as its physical pixels over the window's own scale, so the pointer is divided by the scale of the
    /// window under it: the app's window wherever the pointer is over one.
    fn desktop_pointer(&self) -> Option<[f32; 2]> {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        {
            use objc2_app_kit::{NSEvent, NSScreen};
            // eframe runs the app on the main thread; anywhere else AppKit is out of reach.
            let mtm = objc2::MainThreadMarker::new()?;
            let primary = NSScreen::screens(mtm).firstObject()?;
            let at = NSEvent::mouseLocation();
            Some([at.x as f32, (primary.frame().size.height - at.y) as f32])
        }
        #[cfg(windows)]
        {
            self.desktop_pointer_sample().and_then(|sample| sample.points)
        }
        #[cfg(not(any(all(feature = "appkit", target_os = "macos"), windows)))]
        {
            None
        }
    }

    #[cfg(windows)]
    fn desktop_pointer_sample(&self) -> Option<DesktopPointer> {
        // Physical pixels whatever this thread's DPI awareness.
        let at = winsafe::GetPhysicalCursorPos().ok()?;
        let pixels = [at.x as f32, at.y as f32];
        let points = craft_win32::dpi_at(at).map(|dpi| pixels.map(|coordinate| coordinate / (dpi as f32 / 96.0)));
        Some(DesktopPointer { points, pixels: Some(pixels) })
    }

    /// AppKit's `pressedMouseButtons` has one bit per button in the order of [`HeldButtons`]'s constants. Windows tells
    /// each physical button's state through `GetAsyncKeyState`, and `SM_SWAPBUTTON` says whether the left and right
    /// buttons are swapped.
    fn buttons_held(&self) -> Option<HeldButtons> {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        {
            Some(HeldButtons((objc2_app_kit::NSEvent::pressedMouseButtons() & 0x1f) as u8))
        }
        #[cfg(windows)]
        {
            use winsafe::{GetAsyncKeyState, GetSystemMetrics, co};
            let physical = [co::VK::LBUTTON, co::VK::RBUTTON, co::VK::MBUTTON, co::VK::XBUTTON1, co::VK::XBUTTON2].map(GetAsyncKeyState);
            Some(physical_buttons(physical, GetSystemMetrics(co::SM::SWAPBUTTON) != 0))
        }
        #[cfg(not(any(all(feature = "appkit", target_os = "macos"), windows)))]
        {
            None
        }
    }

    /// Not while the key window has a sheet attached: a file dialog's name field would lose its composition.
    fn discard_marked_text(&self) -> bool {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        {
            use objc2_app_kit::{NSApplication, NSTextInputContext};
            let discarded = || -> Option<()> {
                let mtm = objc2::MainThreadMarker::new()?;
                if NSApplication::sharedApplication(mtm).keyWindow().is_some_and(|window| window.attachedSheet().is_some()) {
                    return None;
                }
                NSTextInputContext::currentInputContext(mtm)?.discardMarkedText();
                Some(())
            };
            discarded().is_some()
        }
        #[cfg(not(all(feature = "appkit", target_os = "macos")))]
        {
            false
        }
    }

    /// Windows tells the state of either Ctrl key through `GetAsyncKeyState`.
    fn command_held(&self) -> Option<bool> {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        {
            use objc2_app_kit::{NSEvent, NSEventModifierFlags};
            Some(NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Command))
        }
        #[cfg(windows)]
        {
            Some(winsafe::GetAsyncKeyState(winsafe::co::VK::CONTROL))
        }
        #[cfg(not(any(all(feature = "appkit", target_os = "macos"), windows)))]
        {
            None
        }
    }

    /// Core Graphics tells the state of a key by its virtual key code in the combined session state. A key the keypad
    /// also types (a digit, Enter, Period, Slash, Minus or Equals) is down while either of its two keys is down.
    /// Plus reads only its keypad key.
    fn key_held(&self, name: &str) -> Option<bool> {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        {
            use objc2_core_graphics::{CGEventSource, CGEventSourceStateID};
            combined_key_state(name, |code| CGEventSource::key_state(CGEventSourceStateID::CombinedSessionState, code))
        }
        #[cfg(not(all(feature = "appkit", target_os = "macos")))]
        {
            let _ = name;
            None
        }
    }

    /// AppKit's `NSApplication.isActive`, read on the main thread.
    fn app_active(&self) -> Option<bool> {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        {
            let mtm = objc2::MainThreadMarker::new()?;
            Some(objc2_app_kit::NSApplication::sharedApplication(mtm).isActive())
        }
        #[cfg(not(all(feature = "appkit", target_os = "macos")))]
        {
            None
        }
    }

    fn monitors(&self) -> Vec<Monitor> {
        Vec::new()
    }

    /// AppKit's `isZoomed` and `isMiniaturized` for the window titled `title`, on the main thread
    /// ([`crate::mac::states`]).
    fn window_states(&self, title: &str) -> Option<WindowStates> {
        crate::mac::states(title)
    }
}

/// Whether either macOS key that types `name` is down, or `None` for a name with no main or keypad key.
#[cfg(any(all(feature = "appkit", target_os = "macos"), test))]
fn combined_key_state(name: &str, down: impl Fn(u16) -> bool) -> Option<bool> {
    let (main, keypad) = (mac_key_code(name), mac_keypad_code(name));
    if main.is_none() && keypad.is_none() {
        return None;
    }
    Some(main.is_some_and(&down) || keypad.is_some_and(down))
}

/// The macOS virtual key code (`kVK_ANSI_Keypad*`) of the keypad key that types `name`: the key stage
/// holds a keypad press as the key it types. Plus has no unshifted main key. `None` for a key the keypad does not type.
#[cfg(any(all(feature = "appkit", target_os = "macos"), test))]
fn mac_keypad_code(name: &str) -> Option<u16> {
    Some(match name {
        "Period" => 0x41,
        "Plus" => 0x45,
        "Slash" => 0x4B,
        "Enter" => 0x4C,
        "Minus" => 0x4E,
        "Equals" => 0x51,
        "0" => 0x52,
        "1" => 0x53,
        "2" => 0x54,
        "3" => 0x55,
        "4" => 0x56,
        "5" => 0x57,
        "6" => 0x58,
        "7" => 0x59,
        "8" => 0x5B,
        "9" => 0x5C,
        _ => return None,
    })
}

/// The macOS virtual key code (`kVK_*` in `HIToolbox/Events.h`) of the physical key `name`, as `egui::Key::name` names
/// the key at that place on a US keyboard, plus the ISO section key and F16 through F20. `None` for a name with no
/// fixed main key, including Plus, which only the keypad types without Shift.
#[cfg(any(all(feature = "appkit", target_os = "macos"), test))]
fn mac_key_code(name: &str) -> Option<u16> {
    Some(match name {
        "A" => 0x00,
        "S" => 0x01,
        "D" => 0x02,
        "F" => 0x03,
        "H" => 0x04,
        "G" => 0x05,
        "Z" => 0x06,
        "X" => 0x07,
        "C" => 0x08,
        "V" => 0x09,
        "IntlBackslash" => 0x0A,
        "B" => 0x0B,
        "Q" => 0x0C,
        "W" => 0x0D,
        "E" => 0x0E,
        "R" => 0x0F,
        "Y" => 0x10,
        "T" => 0x11,
        "1" => 0x12,
        "2" => 0x13,
        "3" => 0x14,
        "4" => 0x15,
        "6" => 0x16,
        "5" => 0x17,
        "Equals" => 0x18,
        "9" => 0x19,
        "7" => 0x1A,
        "Minus" => 0x1B,
        "8" => 0x1C,
        "0" => 0x1D,
        "CloseBracket" => 0x1E,
        "O" => 0x1F,
        "U" => 0x20,
        "OpenBracket" => 0x21,
        "I" => 0x22,
        "P" => 0x23,
        "Enter" => 0x24,
        "L" => 0x25,
        "J" => 0x26,
        "Quote" => 0x27,
        "K" => 0x28,
        "Semicolon" => 0x29,
        "Backslash" => 0x2A,
        "Comma" => 0x2B,
        "Slash" => 0x2C,
        "N" => 0x2D,
        "M" => 0x2E,
        "Period" => 0x2F,
        "Tab" => 0x30,
        "Space" => 0x31,
        "Backtick" => 0x32,
        "Backspace" => 0x33,
        "Escape" => 0x35,
        "F17" => 0x40,
        "F18" => 0x4F,
        "F19" => 0x50,
        "F20" => 0x5A,
        "F5" => 0x60,
        "F6" => 0x61,
        "F7" => 0x62,
        "F3" => 0x63,
        "F8" => 0x64,
        "F9" => 0x65,
        "F11" => 0x67,
        "F13" => 0x69,
        "F16" => 0x6A,
        "F14" => 0x6B,
        "F10" => 0x6D,
        "F12" => 0x6F,
        "F15" => 0x71,
        "Insert" => 0x72,
        "Home" => 0x73,
        "PageUp" => 0x74,
        "Delete" => 0x75,
        "F4" => 0x76,
        "End" => 0x77,
        "F2" => 0x78,
        "PageDown" => 0x79,
        "F1" => 0x7A,
        "Left" => 0x7B,
        "Right" => 0x7C,
        "Down" => 0x7D,
        "Up" => 0x7E,
        _ => return None,
    })
}

/// How long [`ListingWindows`] uses one listing of the monitors. Placement asks for the monitors several times a frame;
/// a display that is added, removed, moved or rescaled shows up in the first listing after this.
#[cfg(not(target_arch = "wasm32"))]
pub const RELIST_AFTER: Duration = Duration::from_secs(1);

/// The services of a [`WindowSystem`] — [`SystemWindows`]'s alone, or those of the system an app passed in
/// [`over`](Self::over) — with the monitors from a listing the app supplies (winit's, for an eframe app), listed again
/// once [`RELIST_AFTER`] has passed. On Windows each monitor gets the work area the taskbar leaves free. On macOS no
/// monitors are listed while the displays have different scales: winit gives each display's position in that display's
/// own scale, so the pixel areas of such displays overlap or leave gaps.
#[cfg(not(target_arch = "wasm32"))]
pub struct ListingWindows {
    /// The services every call but [`monitors`](WindowSystem::monitors) goes to.
    inner: Arc<dyn WindowSystem>,
    list: Box<dyn Fn() -> Option<Vec<Monitor>> + Send + Sync>,
    now: Box<dyn Fn() -> Instant + Send + Sync>,
    listed: Mutex<Listed>,
}

/// The listing state of [`ListingWindows`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Listed {
    /// When the monitors were last listed, and the last listing that succeeded.
    last: Option<(Instant, Vec<Monitor>)>,
    /// The count of listings started; each listing takes the next number when it starts.
    started: u64,
    /// The number of the listing whose monitors `last` holds (0 before any listing is stored). A listing stores its
    /// monitors only when its number is higher, so an older listing that ends after a newer one does not replace them.
    stored: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl ListingWindows {
    /// Lists the monitors with `list`, which returns `None` when a listing fails (a display went away while it was
    /// listed, or the window is gone).
    pub fn new(list: impl Fn() -> Option<Vec<Monitor>> + Send + Sync + 'static) -> Self {
        Self::over(Arc::new(SystemWindows), list)
    }

    /// The services of `inner`, with the monitors from `list` instead of the ones `inner` lists: the run path installs it
    /// around the app's system once the root window exists, so placement reads the monitors the window really has
    /// without giving up the app's own pointer, button and window-state services.
    pub fn over(inner: Arc<dyn WindowSystem>, list: impl Fn() -> Option<Vec<Monitor>> + Send + Sync + 'static) -> Self {
        Self::timed_over(inner, move || list().and_then(for_placement), Instant::now)
    }

    /// Lists the monitors with `list` as they come, timed by `now`: [`new`](Self::new) for a test that moves the clock.
    #[cfg(test)]
    fn timed(list: impl Fn() -> Option<Vec<Monitor>> + Send + Sync + 'static, now: impl Fn() -> Instant + Send + Sync + 'static) -> Self {
        Self::timed_over(Arc::new(SystemWindows), list, now)
    }

    /// [`over`](Self::over) with the listings timed by `now`.
    fn timed_over(
        inner: Arc<dyn WindowSystem>,
        list: impl Fn() -> Option<Vec<Monitor>> + Send + Sync + 'static,
        now: impl Fn() -> Instant + Send + Sync + 'static,
    ) -> Self {
        Self { inner, list: Box::new(list), now: Box::new(now), listed: Mutex::default() }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Debug for ListingWindows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListingWindows").finish_non_exhaustive()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl WindowSystem for ListingWindows {
    fn desktop_pointer(&self) -> Option<[f32; 2]> {
        self.inner.desktop_pointer()
    }

    fn desktop_pointer_sample(&self) -> Option<DesktopPointer> {
        self.inner.desktop_pointer_sample()
    }

    fn buttons_held(&self) -> Option<HeldButtons> {
        self.inner.buttons_held()
    }

    fn discard_marked_text(&self) -> bool {
        self.inner.discard_marked_text()
    }

    fn command_held(&self) -> Option<bool> {
        self.inner.command_held()
    }

    fn key_held(&self, name: &str) -> Option<bool> {
        self.inner.key_held(name)
    }

    fn app_active(&self) -> Option<bool> {
        self.inner.app_active()
    }

    /// The monitors of the last listing that succeeded, listed again once [`RELIST_AFTER`] has passed since the last
    /// listing. A listing that fails keeps the monitors listed before it.
    fn monitors(&self) -> Vec<Monitor> {
        let now = (self.now)();
        // A poisoned lock still holds consistent plain data. The listing runs with the lock released: on macOS it waits
        // for the main thread, which may be asking for the monitors at the same time.
        let (kept, stored, number) = {
            let mut listed = self.listed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let kept = match &listed.last {
                Some((at, monitors)) if now.saturating_duration_since(*at) < RELIST_AFTER => return monitors.clone(),
                Some((_, monitors)) => monitors.clone(),
                None => Vec::new(),
            };
            listed.started += 1;
            (kept, listed.stored, listed.started)
        };
        let listing = (self.list)();
        let mut listed = self.listed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if listed.stored > number || (listing.is_none() && listed.stored != stored) {
            // A listing that started after this one stored its monitors while this one ran (or this one failed after
            // another caller's listing succeeded): those monitors are newer, so they stay.
            // This attempt's time still counts when it is the later one.
            if let Some((at, monitors)) = &mut listed.last {
                *at = now.max(*at);
                return monitors.clone();
            }
        }
        let monitors = match listing {
            Some(monitors) => {
                listed.stored = number;
                monitors
            }
            None => kept,
        };
        // An overlapping attempt that started later may have recorded a later time; the last attempt's time stays.
        let at = listed.last.as_ref().map_or(now, |(at, _)| now.max(*at));
        listed.last = Some((at, monitors.clone()));
        monitors
    }

    fn window_states(&self, title: &str) -> Option<WindowStates> {
        self.inner.window_states(title)
    }
}

/// `monitors` as placement reads them on the running platform: on Windows with each one's work area, on macOS none
/// unless every display has the same scale. `None` when a display's area no longer matches the listing.
#[cfg(not(target_arch = "wasm32"))]
fn for_placement(monitors: Vec<Monitor>) -> Option<Vec<Monitor>> {
    let monitors = if cfg!(target_os = "macos") { one_scale_only(monitors) } else { monitors };
    for_placement_with(monitors, cfg!(windows), monitor_areas_px)
}

/// `monitors`, each with the work area `areas` gives for its corner. `areas` returns the area and the work area of the
/// display that now shows that pixel; `None` when a display there has an area other than the listed one, since the
/// displays changed after the listing. With `needs_areas` (Windows, where every display has a work area), a corner that
/// no display shows also gives `None`; without it, such a monitor is kept without a work area.
#[cfg(not(target_arch = "wasm32"))]
fn for_placement_with(monitors: Vec<Monitor>, needs_areas: bool, areas: impl Fn([i32; 2]) -> Option<(PixelArea, PixelArea)>) -> Option<Vec<Monitor>> {
    monitors
        .into_iter()
        .map(|monitor| match areas(monitor.pos_px) {
            Some((area, _)) if area != (monitor.pos_px, monitor.size_px) => None,
            Some((_, (pos, size))) => Some(monitor.with_work_px(pos, size)),
            None if needs_areas => None,
            None => Some(monitor),
        })
        .collect()
}

/// A pixel rectangle as its top-left corner and size.
#[cfg(not(target_arch = "wasm32"))]
type PixelArea = ([i32; 2], [u32; 2]);

/// The area and the work area (the part the taskbar leaves free) of the monitor that shows the desktop pixel `pos_px`,
/// in desktop pixels. Windows only, through `GetMonitorInfo`; `None` elsewhere, and where no monitor shows that pixel.
#[cfg(not(target_arch = "wasm32"))]
fn monitor_areas_px(pos_px: [i32; 2]) -> Option<(PixelArea, PixelArea)> {
    #[cfg(windows)]
    {
        use winsafe::{HMONITOR, POINT, co};
        let [x, y] = pos_px;
        let info = HMONITOR::MonitorFromPoint(POINT { x, y }, co::MONITOR::DEFAULTTONULL).GetMonitorInfo().ok()?;
        let (area, work) = (info.rcMonitor, info.rcWork);
        Some((from_edges(area.left, area.top, area.right, area.bottom)?, from_edges(work.left, work.top, work.right, work.bottom)?))
    }
    #[cfg(not(windows))]
    {
        let _ = pos_px;
        None
    }
}

/// A display as Windows lists it: its `HMONITOR` value, its device name and its pixel rectangle.
#[cfg(not(target_arch = "wasm32"))]
pub type Display = (isize, String, [i32; 2], [u32; 2]);

/// Every display with its `HMONITOR` value, device name and pixel rectangle, through `EnumDisplayMonitors` and
/// `GetMonitorInfo`. Windows only; `None` elsewhere, and when a display's information cannot be read because the
/// display went away while it was listed. Unlike winit's monitor handles, a failed read returns `None` instead of
/// panicking.
#[cfg(not(target_arch = "wasm32"))]
pub fn displays_px() -> Option<Vec<Display>> {
    #[cfg(windows)]
    {
        use winsafe::HDC;
        use winsafe::prelude::Handle;
        let mut displays = Some(Vec::new());
        HDC::NULL
            .EnumDisplayMonitors(None, |monitor, _, _| {
                let read = monitor.GetMonitorInfo().ok().and_then(|info| {
                    let area = info.rcMonitor;
                    let (pos, size) = from_edges(area.left, area.top, area.right, area.bottom)?;
                    Some((monitor.ptr() as isize, info.szDevice(), pos, size))
                });
                match (read, displays.as_mut()) {
                    (Some(display), Some(list)) => {
                        list.push(display);
                        true
                    }
                    _ => {
                        displays = None;
                        false
                    }
                }
            })
            .ok()?;
        displays
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The monitors for `handles`, each an `HMONITOR` value with its scale factor, with the name and rectangle `displays`
/// gives for that value. `None` when a handle has no display in `displays`, since the displays changed between the two
/// listings.
#[cfg(not(target_arch = "wasm32"))]
pub fn monitors_of_displays(handles: impl IntoIterator<Item = (isize, f32)>, displays: &[Display]) -> Option<Vec<Monitor>> {
    handles
        .into_iter()
        .map(|(handle, scale)| {
            let (_, name, pos, size) = displays.iter().find(|display| display.0 == handle)?;
            Some(Monitor::new(craft_behavior::MonitorKey::new(name.clone(), *size), *pos, *size, scale))
        })
        .collect()
}

/// `monitors` when they all have the same scale, else none.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn one_scale_only(monitors: Vec<Monitor>) -> Vec<Monitor> {
    let mut scales = monitors.iter().map(|monitor| monitor.scale);
    match scales.next() {
        Some(first) if scales.all(|scale| scale == first) => monitors,
        _ => Vec::new(),
    }
}

/// The top-left corner and size of the pixel rectangle with these edges; `None` for an empty or inverted one.
#[cfg(any(windows, test))]
fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Option<([i32; 2], [u32; 2])> {
    let width = u32::try_from(right.checked_sub(left)?).ok().filter(|width| *width > 0)?;
    let height = u32::try_from(bottom.checked_sub(top)?).ok().filter(|height| *height > 0)?;
    Some(([left, top], [width, height]))
}

/// A scripted system: the pointer, the button, modifier and key state, whether the app is active and the monitors are
/// set by the test.
#[derive(Debug, Default)]
pub struct FakeSystem {
    state: Mutex<FakeState>,
}

#[derive(Debug, Default)]
struct FakeState {
    pointer: Option<DesktopPointer>,
    buttons: Option<HeldButtons>,
    discards: usize,
    command: Option<bool>,
    /// The keys reported down, by name; `None` where the platform does not tell.
    keys: Option<Vec<String>>,
    /// Whether the app is active; `None` where the platform does not tell.
    active: Option<bool>,
    monitors: Vec<Monitor>,
    /// The window the test system reports a state for: its title, whether it is maximized, whether it is minimized.
    states: Option<(String, bool, bool)>,
}

impl FakeSystem {
    /// A system with no pointer and no monitors.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the desktop pointer.
    pub fn set_pointer(&self, pointer: Option<[f32; 2]>) {
        self.with(|state| state.pointer = pointer.map(|points| DesktopPointer { points: Some(points), pixels: None }));
    }

    /// Sets the pointer's desktop points and physical pixels from the same reading.
    pub fn set_pointer_sample(&self, pointer: DesktopPointer) {
        self.with(|state| state.pointer = Some(pointer));
    }

    /// Sets the buttons the test system reports down; `None` where the platform does not tell.
    pub fn set_buttons_held(&self, held: Option<HeldButtons>) {
        self.with(|state| state.buttons = held);
    }

    /// The count of asked discards of marked text.
    pub fn discards(&self) -> usize {
        self.with(|state| state.discards)
    }

    /// Sets whether the command modifier is down; `None` where the platform does not tell.
    pub fn set_command_held(&self, held: Option<bool>) {
        self.with(|state| state.command = held);
    }

    /// Sets the keys the test system reports down, by their `egui::Key::name`; `None` where the platform does not tell.
    pub fn set_keys_held(&self, held: Option<&[&str]>) {
        self.with(|state| state.keys = held.map(|keys| keys.iter().map(|key| (*key).to_owned()).collect()));
    }

    /// Sets whether the test system reports the app active; `None` where the platform does not tell.
    pub fn set_app_active(&self, active: Option<bool>) {
        self.with(|state| state.active = active);
    }

    /// Sets the monitors.
    pub fn set_monitors(&self, monitors: Vec<Monitor>) {
        self.with(|state| state.monitors = monitors);
    }

    /// Sets the window the test system calls maximized (zoomed): the one titled `title`, and whether it is. A title no
    /// window has reports nothing, as the platform does where it cannot tell.
    pub fn set_window_maximized(&self, title: &str, maximized: bool) {
        self.with(|state| {
            let (_, _, minimized) = state.states.clone().unwrap_or_else(|| (title.to_owned(), false, false));
            state.states = Some((title.to_owned(), maximized, minimized));
        });
    }

    /// Sets whether the window the test system reports the state of is minimized, as AppKit tells it where egui's window
    /// facts do not ([`window_states`](WindowSystem::window_states)).
    pub fn set_window_minimized(&self, title: &str, minimized: bool) {
        self.with(|state| {
            let (_, maximized, _) = state.states.clone().unwrap_or_else(|| (title.to_owned(), false, false));
            state.states = Some((title.to_owned(), maximized, minimized));
        });
    }

    fn with<R>(&self, f: impl FnOnce(&mut FakeState) -> R) -> R {
        // A poisoned lock still holds consistent plain data.
        let mut guard = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }
}

impl WindowSystem for FakeSystem {
    fn desktop_pointer(&self) -> Option<[f32; 2]> {
        self.desktop_pointer_sample().and_then(|sample| sample.points)
    }

    fn desktop_pointer_sample(&self) -> Option<DesktopPointer> {
        self.with(|state| state.pointer)
    }

    fn buttons_held(&self) -> Option<HeldButtons> {
        self.with(|state| state.buttons)
    }

    fn discard_marked_text(&self) -> bool {
        self.with(|state| state.discards += 1);
        true
    }

    fn command_held(&self) -> Option<bool> {
        self.with(|state| state.command)
    }

    fn key_held(&self, name: &str) -> Option<bool> {
        self.with(|state| state.keys.as_ref().map(|keys| keys.iter().any(|key| key == name)))
    }

    fn app_active(&self) -> Option<bool> {
        self.with(|state| state.active)
    }

    fn monitors(&self) -> Vec<Monitor> {
        self.with(|state| state.monitors.clone())
    }

    fn window_states(&self, title: &str) -> Option<WindowStates> {
        self.with(|state| {
            let (held, maximized, minimized) = state.states.as_ref()?;
            (held == title).then_some(WindowStates { maximized: Some(*maximized), minimized: Some(*minimized) })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{HeldButtons, combined_key_state, mac_key_code, mac_keypad_code, physical_buttons};

    /// A digit or Enter stays down while either its main key or its keypad key is down, and is up when both are up.
    /// Plus reads only its keypad key, and a name with no key has no state even if the reader reports keys down.
    #[test]
    fn mac_key_state_combines_main_and_keypad_keys() {
        for (name, main, keypad) in [("8", 0x1C, 0x5B), ("Enter", 0x24, 0x4C)] {
            assert_eq!(combined_key_state(name, |code| code == main), Some(true), "the main key alone holds {name}");
            assert_eq!(combined_key_state(name, |code| code == keypad), Some(true), "the keypad key alone holds {name}");
            assert_eq!(combined_key_state(name, |_| false), Some(false), "both keys are up for {name}");
        }
        assert_eq!(combined_key_state("Plus", |code| code == 0x45), Some(true));
        assert_eq!(combined_key_state("Plus", |_| false), Some(false));
        assert_eq!(combined_key_state("no key", |_| true), None);
    }

    /// A key's macOS code is the one of its US place, whatever the layout types there (`kVK_ANSI_Y` and `kVK_ANSI_Z`
    /// are the keys a German layout swaps); a name with no fixed key, such as a typed symbol, has none. A digit or
    /// Enter also has the keypad key that types it. The ISO section key and extended function keys have fixed places,
    /// and Plus has only a keypad key that types it without Shift.
    #[test]
    fn mac_key_codes_follow_us_key_places() {
        assert_eq!(mac_key_code("Space"), Some(0x31));
        assert_eq!(mac_key_code("Y"), Some(0x10));
        assert_eq!(mac_key_code("Z"), Some(0x06));
        assert_eq!(mac_key_code("Left"), Some(0x7B));
        assert_eq!(mac_key_code("IntlBackslash"), Some(0x0A));
        assert_eq!(mac_key_code("F16"), Some(0x6A));
        assert_eq!(mac_key_code("F17"), Some(0x40));
        assert_eq!(mac_key_code("F20"), Some(0x5A));
        assert_eq!((mac_key_code("Plus"), mac_keypad_code("Plus")), (None, Some(0x45)));
        assert_eq!(mac_key_code(""), None);
        assert_eq!((mac_key_code("8"), mac_keypad_code("8")), (Some(0x1C), Some(0x5B)));
        assert_eq!((mac_key_code("Enter"), mac_keypad_code("Enter")), (Some(0x24), Some(0x4C)));
        assert_eq!(mac_keypad_code("Space"), None);
    }

    #[test]
    fn physical_buttons_map_to_held_buttons_and_follow_the_swap_setting() {
        assert_eq!(physical_buttons([false; 5], false), HeldButtons::NONE);
        assert_eq!(physical_buttons([true, false, false, false, false], false), HeldButtons::PRIMARY);
        assert_eq!(physical_buttons([false, true, false, false, false], false), HeldButtons::SECONDARY);
        assert_eq!(physical_buttons([true, false, false, false, false], true), HeldButtons::SECONDARY);
        assert_eq!(physical_buttons([false, true, false, false, false], true), HeldButtons::PRIMARY);
        let all = physical_buttons([true; 5], false);
        for button in [HeldButtons::PRIMARY, HeldButtons::SECONDARY, HeldButtons::MIDDLE, HeldButtons::EXTRA1, HeldButtons::EXTRA2] {
            assert!(all.contains(button));
        }
        assert_eq!(physical_buttons([false, false, true, false, false], true), HeldButtons::MIDDLE);
        assert_eq!(physical_buttons([false, false, false, true, false], false), HeldButtons::EXTRA1);
        assert_eq!(physical_buttons([false, false, false, false, true], false), HeldButtons::EXTRA2);
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod listing {
        use super::super::{
            FakeSystem, ListingWindows, RELIST_AFTER, WindowSystem, for_placement_with, from_edges, monitors_of_displays, one_scale_only,
        };
        use craft_behavior::{Monitor, MonitorKey};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        fn monitor(name: &str, pos: [i32; 2], size: [u32; 2], scale: f32) -> Monitor {
            Monitor::new(MonitorKey::new(name, size), pos, size, scale)
        }

        fn names(monitors: Vec<Monitor>) -> Vec<String> {
            monitors.into_iter().map(|monitor| monitor.key.name).collect()
        }

        /// A clock the test moves.
        fn clock() -> (Arc<Mutex<Instant>>, impl Fn() -> Instant + Send + Sync + 'static) {
            let time = Arc::new(Mutex::new(Instant::now()));
            let read = Arc::clone(&time);
            (time, move || *read.lock().unwrap())
        }

        fn advance(time: &Mutex<Instant>, by: Duration) {
            *time.lock().unwrap() += by;
        }

        /// The system the run path installs: the app's services, with the monitors from the root window's listing
        /// instead of the ones the app's own system lists.
        #[test]
        fn a_listing_over_a_system_lists_its_own_monitors_and_keeps_the_systems_services() {
            let inner = Arc::new(FakeSystem::new());
            inner.set_pointer(Some([10.0, 20.0]));
            inner.set_monitors(vec![monitor("app", [0, 0], [800, 600], 1.0)]);
            inner.set_window_maximized("Craft", true);
            let system = ListingWindows::timed_over(inner.clone(), || Some(vec![monitor("listed", [0, 0], [1920, 1080], 1.0)]), Instant::now);
            assert_eq!(names(system.monitors()), ["listed"], "the listing's monitors, not the app's");
            assert_eq!(system.desktop_pointer(), Some([10.0, 20.0]), "the app's services are the ones asked");
            assert_eq!(system.window_states("Craft").and_then(|states| states.maximized), Some(true), "and its window state");
        }

        /// Every read but the listing itself reaches the app's own system: a self-hosted app's key state and sampled
        /// pointer are its own, not the platform's.
        #[test]
        fn a_listing_over_a_system_reads_that_systems_keys_pointer_and_activity() {
            let inner = Arc::new(FakeSystem::new());
            inner.set_keys_held(Some(&["Space"]));
            inner.set_pointer(Some([11.0, 22.0]));
            let system = ListingWindows::timed_over(inner.clone(), || Some(vec![monitor("listed", [0, 0], [800, 600], 1.0)]), Instant::now);
            assert_eq!(system.key_held("Space"), Some(true), "the app system's held key, not the platform's");
            assert_eq!(system.key_held("Control"), Some(false), "and its key that is up");
            assert_eq!(system.desktop_pointer_sample().and_then(|sample| sample.points), Some([11.0, 22.0]), "and its sampled pointer");
            inner.set_app_active(Some(false));
            assert_eq!(system.app_active(), Some(false), "and whether the app is active");
        }

        /// Placement's many calls a frame share one listing, and a display added since shows up in the first listing
        /// after [`RELIST_AFTER`].
        #[test]
        fn monitors_are_listed_once_per_relist_time_and_follow_display_changes() {
            let listings = Arc::new(AtomicUsize::new(0));
            let count = Arc::clone(&listings);
            let (time, now) = clock();
            let system = ListingWindows::timed(
                move || {
                    let mut monitors = vec![monitor("A", [0, 0], [1920, 1080], 1.0)];
                    if count.fetch_add(1, Ordering::SeqCst) > 0 {
                        monitors.push(monitor("B", [1920, 0], [2560, 1440], 1.0));
                    }
                    Some(monitors)
                },
                now,
            );
            assert_eq!(names(system.monitors()), ["A"]);
            advance(&time, RELIST_AFTER - Duration::from_millis(1));
            assert_eq!(names(system.monitors()), ["A"]);
            assert_eq!(listings.load(Ordering::SeqCst), 1, "calls within the relist time share one listing");
            advance(&time, Duration::from_millis(1));
            assert_eq!(names(system.monitors()), ["A", "B"], "the added display shows up in the next listing");
            assert_eq!(listings.load(Ordering::SeqCst), 2);
        }

        /// A listing that fails keeps the monitors listed before it, and the next listing waits the relist time like
        /// any other.
        #[test]
        fn a_failed_listing_keeps_the_last_monitors() {
            let listings = Arc::new(AtomicUsize::new(0));
            let count = Arc::clone(&listings);
            let (time, now) = clock();
            let system = ListingWindows::timed(
                move || match count.fetch_add(1, Ordering::SeqCst) {
                    0 => Some(vec![monitor("A", [0, 0], [1920, 1080], 1.0)]),
                    1 => None,
                    _ => Some(vec![monitor("B", [0, 0], [2560, 1440], 1.0)]),
                },
                now,
            );
            assert_eq!(names(system.monitors()), ["A"]);
            advance(&time, RELIST_AFTER);
            assert_eq!(names(system.monitors()), ["A"], "the failed listing keeps the last monitors");
            assert_eq!(names(system.monitors()), ["A"]);
            assert_eq!(listings.load(Ordering::SeqCst), 2, "a failed listing is not retried within the relist time");
            advance(&time, RELIST_AFTER);
            assert_eq!(names(system.monitors()), ["B"]);
        }

        /// A first listing that fails lists no monitors.
        #[test]
        fn a_failed_first_listing_lists_none() {
            let (_, now) = clock();
            let system = ListingWindows::timed(|| None, now);
            assert!(system.monitors().is_empty());
        }

        /// The listing runs with the cache unlocked, so a thread that asks for the monitors while another one lists them
        /// is not held up behind it (on macOS winit lists on the main thread).
        #[test]
        fn the_cache_is_unlocked_while_the_monitors_are_listed() {
            let listing: Arc<std::sync::OnceLock<std::sync::Weak<ListingWindows>>> = Arc::default();
            let unlocked = Arc::new(Mutex::new(Vec::new()));
            let (seen, record) = (Arc::clone(&listing), Arc::clone(&unlocked));
            let (_, now) = clock();
            let system = Arc::new(ListingWindows::timed(
                move || {
                    if let Some(system) = seen.get().and_then(std::sync::Weak::upgrade) {
                        record.lock().unwrap().push(system.listed.try_lock().is_ok());
                    }
                    Some(vec![monitor("A", [0, 0], [1920, 1080], 1.0)])
                },
                now,
            ));
            listing.set(Arc::downgrade(&system)).unwrap();
            assert_eq!(names(system.monitors()), ["A"]);
            assert_eq!(*unlocked.lock().unwrap(), [true]);
        }

        /// A listing that another caller's listing overtook keeps that caller's monitors: a slower listing that fails
        /// does not put back the monitors listed before both.
        #[test]
        fn an_overtaken_listing_keeps_the_newer_monitors() {
            let listing: Arc<std::sync::OnceLock<std::sync::Weak<ListingWindows>>> = Arc::default();
            let listings = Arc::new(AtomicUsize::new(0));
            let (seen, count) = (Arc::clone(&listing), Arc::clone(&listings));
            let (_, now) = clock();
            let system = Arc::new(ListingWindows::timed(
                move || match count.fetch_add(1, Ordering::SeqCst) {
                    0 => {
                        // Another caller lists the monitors while this listing runs, and this listing then fails.
                        let system = seen.get().and_then(std::sync::Weak::upgrade).unwrap();
                        assert!(system.listed.try_lock().is_ok(), "the cache is unlocked while the monitors are listed");
                        assert_eq!(names(system.monitors()), ["B"]);
                        None
                    }
                    _ => Some(vec![monitor("B", [0, 0], [2560, 1440], 1.0)]),
                },
                now,
            ));
            listing.set(Arc::downgrade(&system)).unwrap();
            assert_eq!(names(system.monitors()), ["B"], "the overtaken listing returns the newer monitors");
            assert_eq!(names(system.monitors()), ["B"], "and leaves them listed");
            assert_eq!(listings.load(Ordering::SeqCst), 2);
        }

        /// A listing that succeeds is kept even when another caller's listing failed while it ran.
        #[test]
        fn a_listing_overtaken_by_a_failed_one_keeps_its_monitors() {
            let listing: Arc<std::sync::OnceLock<std::sync::Weak<ListingWindows>>> = Arc::default();
            let listings = Arc::new(AtomicUsize::new(0));
            let (seen, count) = (Arc::clone(&listing), Arc::clone(&listings));
            let (_, now) = clock();
            let system = Arc::new(ListingWindows::timed(
                move || match count.fetch_add(1, Ordering::SeqCst) {
                    0 => {
                        // Another caller's listing fails while this one runs, and this one then succeeds.
                        let system = seen.get().and_then(std::sync::Weak::upgrade).unwrap();
                        assert!(system.listed.try_lock().is_ok(), "the cache is unlocked while the monitors are listed");
                        assert!(system.monitors().is_empty());
                        Some(vec![monitor("A", [0, 0], [1920, 1080], 1.0)])
                    }
                    _ => None,
                },
                now,
            ));
            listing.set(Arc::downgrade(&system)).unwrap();
            assert_eq!(names(system.monitors()), ["A"], "the successful listing returns its monitors");
            assert_eq!(names(system.monitors()), ["A"], "and leaves them listed");
            assert_eq!(listings.load(Ordering::SeqCst), 2);
        }

        /// An older listing that succeeds after a newer one has stored its monitors does not replace them.
        #[test]
        fn an_older_listing_that_ends_last_keeps_the_newer_monitors() {
            let listing: Arc<std::sync::OnceLock<std::sync::Weak<ListingWindows>>> = Arc::default();
            let listings = Arc::new(AtomicUsize::new(0));
            let (seen, count) = (Arc::clone(&listing), Arc::clone(&listings));
            let (_, now) = clock();
            let system = Arc::new(ListingWindows::timed(
                move || match count.fetch_add(1, Ordering::SeqCst) {
                    0 => {
                        // Another caller starts and finishes a newer listing while this one runs, then this one succeeds.
                        let system = seen.get().and_then(std::sync::Weak::upgrade).unwrap();
                        assert_eq!(names(system.monitors()), ["B"]);
                        Some(vec![monitor("A", [0, 0], [1920, 1080], 1.0)])
                    }
                    _ => Some(vec![monitor("B", [0, 0], [2560, 1440], 1.0)]),
                },
                now,
            ));
            listing.set(Arc::downgrade(&system)).unwrap();
            assert_eq!(names(system.monitors()), ["B"], "the older listing returns the newer monitors");
            assert_eq!(names(system.monitors()), ["B"], "and leaves them listed");
            assert_eq!(listings.load(Ordering::SeqCst), 2);
        }

        /// When attempts overlap, the next listing waits for the latest attempt's time, not the time of the attempt that
        /// ended last.
        #[test]
        fn overlapping_attempts_keep_the_latest_attempt_time() {
            let listing: Arc<std::sync::OnceLock<std::sync::Weak<ListingWindows>>> = Arc::default();
            let listings = Arc::new(AtomicUsize::new(0));
            let (seen, count) = (Arc::clone(&listing), Arc::clone(&listings));
            let (time, now) = clock();
            let moved = Arc::clone(&time);
            let system = Arc::new(ListingWindows::timed(
                move || match count.fetch_add(1, Ordering::SeqCst) {
                    0 => {
                        // A newer attempt starts later and fails while this one runs; this one then succeeds.
                        advance(&moved, RELIST_AFTER / 2);
                        let system = seen.get().and_then(std::sync::Weak::upgrade).unwrap();
                        assert!(system.monitors().is_empty());
                        Some(vec![monitor("A", [0, 0], [1920, 1080], 1.0)])
                    }
                    1 => None,
                    _ => Some(vec![monitor("B", [0, 0], [2560, 1440], 1.0)]),
                },
                now,
            ));
            listing.set(Arc::downgrade(&system)).unwrap();
            assert_eq!(names(system.monitors()), ["A"]);
            advance(&time, RELIST_AFTER / 2);
            assert_eq!(names(system.monitors()), ["A"], "no listing starts at the older attempt's deadline");
            assert_eq!(listings.load(Ordering::SeqCst), 2);
        }

        /// A newer attempt that fails after an older one has stored its monitors still records its own time, so the next
        /// listing waits for the newer attempt's deadline.
        #[test]
        fn a_newer_failed_attempt_keeps_its_time_after_an_older_one_succeeds() {
            let listings = Arc::new(AtomicUsize::new(0));
            let count = Arc::clone(&listings);
            let (time, now) = clock();
            let (go_older, older_may_end) = std::sync::mpsc::channel::<()>();
            let (older_started, wait_older_started) = std::sync::mpsc::channel::<()>();
            let (older_ended, wait_older_ended) = std::sync::mpsc::channel::<()>();
            let older_may_end = Mutex::new(older_may_end);
            let wait_older_ended = Mutex::new(wait_older_ended);
            let system = Arc::new(ListingWindows::timed(
                move || match count.fetch_add(1, Ordering::SeqCst) {
                    0 => {
                        // The older attempt waits until the newer one has started.
                        older_started.send(()).unwrap();
                        older_may_end.lock().unwrap().recv().unwrap();
                        Some(vec![monitor("A", [0, 0], [1920, 1080], 1.0)])
                    }
                    1 => {
                        // The newer attempt lets the older one store its monitors, then fails.
                        go_older.send(()).unwrap();
                        wait_older_ended.lock().unwrap().recv().unwrap();
                        None
                    }
                    _ => Some(vec![monitor("B", [0, 0], [2560, 1440], 1.0)]),
                },
                now,
            ));
            let older = {
                let system = Arc::clone(&system);
                std::thread::spawn(move || {
                    let monitors = system.monitors();
                    older_ended.send(()).unwrap();
                    monitors
                })
            };
            wait_older_started.recv().unwrap();
            advance(&time, RELIST_AFTER / 2);
            assert_eq!(names(system.monitors()), ["A"], "the failed attempt returns the older attempt's monitors");
            assert_eq!(names(older.join().unwrap()), ["A"]);
            advance(&time, RELIST_AFTER / 2);
            assert_eq!(names(system.monitors()), ["A"], "no listing starts at the older attempt's deadline");
            assert_eq!(listings.load(Ordering::SeqCst), 2);
        }

        /// A display whose area no longer matches the listing (the displays changed while they were listed) fails the
        /// whole listing, so the work area of one display is never attached to another; a matching one gets its work
        /// area.
        #[test]
        fn a_work_area_is_kept_only_for_the_display_that_was_listed() {
            let area = ([0, 0], [1920, 1080]);
            let work = ([0, 0], [1920, 1040]);
            let listed = for_placement_with(vec![monitor("A", [0, 0], [1920, 1080], 1.0)], true, |_| Some((area, work)));
            assert_eq!(listed.map(|monitors| monitors[0].work_px), Some(Some(work)));
            let moved = for_placement_with(vec![monitor("A", [0, 0], [2560, 1440], 1.0)], true, |_| Some((area, work)));
            assert!(moved.is_none(), "a display that now has another size fails the listing");
            let none = for_placement_with(vec![monitor("A", [0, 0], [1920, 1080], 1.0)], false, |_| None);
            assert_eq!(none.map(|monitors| monitors[0].work_px), Some(None), "no work area where the platform has none");
        }

        /// Where every display has a work area (Windows), a listed corner that no display shows now means the displays
        /// moved after the listing, so the listing fails instead of keeping a rectangle that no longer exists.
        #[test]
        fn a_corner_no_display_shows_fails_the_listing_where_displays_have_work_areas() {
            let gone = for_placement_with(vec![monitor("A", [-1920, 0], [1920, 1080], 1.0)], true, |_| None);
            assert!(gone.is_none(), "a stale rectangle is not kept");
        }

        /// Each handle takes the name and rectangle of the display with its value; a handle whose display is no longer
        /// listed fails the listing.
        #[test]
        fn monitors_take_their_display_or_fail_the_listing() {
            let displays = vec![(7, "\\\\.\\DISPLAY1".to_owned(), [0, 0], [1920, 1080]), (9, "\\\\.\\DISPLAY2".to_owned(), [1920, 0], [2560, 1440])];
            let listed = monitors_of_displays([(9, 1.5), (7, 1.0)], &displays).map(names);
            assert_eq!(listed, Some(vec!["\\\\.\\DISPLAY2".to_owned(), "\\\\.\\DISPLAY1".to_owned()]));
            let second = monitors_of_displays([(9, 1.5)], &displays).and_then(|monitors| monitors.into_iter().next());
            assert_eq!(second.map(|monitor| (monitor.pos_px, monitor.size_px, monitor.scale)), Some(([1920, 0], [2560, 1440], 1.5)));
            assert!(monitors_of_displays([(7, 1.0), (8, 1.0)], &displays).is_none(), "a display that went away fails the listing");
        }

        #[test]
        fn displays_of_different_scales_are_not_listed_together() {
            let one = monitor("A", [0, 0], [2880, 1800], 2.0);
            let same = monitor("B", [2880, 0], [3840, 2160], 2.0);
            let other = monitor("C", [2880, 0], [1920, 1080], 1.0);
            assert_eq!(names(one_scale_only(vec![one.clone(), same])), ["A", "B"]);
            assert!(one_scale_only(vec![one, other]).is_empty());
            assert!(one_scale_only(Vec::new()).is_empty());
        }

        #[test]
        fn work_area_edges_give_corner_and_size() {
            assert_eq!(from_edges(-1920, -200, 0, 840), Some(([-1920, -200], [1920, 1040])));
            assert_eq!(from_edges(0, 0, 0, 1040), None, "no width");
            assert_eq!(from_edges(100, 0, 0, 1040), None, "inverted");
            assert_eq!(from_edges(i32::MIN, 0, i32::MAX, 10), None, "overflowing width");
        }
    }
}
