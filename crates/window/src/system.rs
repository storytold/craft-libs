//! `WindowSystem`: the OS calls the window host makes outside egui (desktop pointer, mouse button, modifier and key
//! state, monitors). egui-free. `SystemWindows` is the running platform's, `ListingWindows` the running platform's
//! with the monitors from a listing the app supplies, `FakeSystem` the scripted implementation for tests.

use crate::native::{NativeWindow, front_to_back};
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

/// A rect of a [`RectsWindow`], filled with one colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilledRect {
    /// Its left, top, right and bottom, in physical pixels from the window's top left corner.
    pub rect: [i32; 4],
    /// Its red, green, blue and alpha, the colours multiplied by the alpha.
    pub color: [u8; 4],
}

/// A window of the window system that shows filled rects above the other windows and nothing else: it is see-through
/// elsewhere, lets the pointer through and never takes the focus. It closes when dropped.
pub trait RectsWindow: Send {
    /// Shows `rects` in place of what the window showed, and puts the window above every other. Where rects overlap the
    /// last one alone shows: its colour, alpha included, replaces theirs and is not blended with them. The window's top left
    /// corner is at `origin` on the desktop and it is `size` large, in physical pixels; the rects show only inside it.
    /// Returns false when the window system failed the window, which then shows nothing it can be relied on for: drop it.
    fn show(&mut self, origin: [i32; 2], size: [u32; 2], rects: &[FilledRect]) -> bool;

    /// Shows nothing until the next [`show`](Self::show). Returns as that does.
    fn hide(&mut self) -> bool;
}

/// A monitor's place on the desktop: its top left corner and its size, in physical pixels.
pub type MonitorArea = ([i32; 2], [u32; 2]);

/// OS services the multi-window driver uses. Every method runs on the UI thread, outside every egui lock:
/// [`window_maximized`](Self::window_maximized) and [`window_focused`](Self::window_focused) in the pass that asks,
/// [`app_active`](Self::app_active) there and in the UI's `set_input`, [`open_rects`](Self::open_rects) as the root's pass
/// ends, the others in `set_input`.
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

    /// The order the desktop shows `windows` in: their places in `windows`, that of the window in front first. A window the
    /// platform cannot place is left out, so the result may hold fewer than were given, or none. `None` where the
    /// platform tells no order (Wayland, the web, and X11 without a running window manager that lists its windows and says so in
    /// `_NET_SUPPORTED`). Read while a drag can cross from one window of the app to another.
    ///
    /// Windows places every window that is still open. On macOS and X11 (XWayland included) the app's windows are told apart
    /// by their titles, so a window whose title another shown or given window has too is left out. On X11 this does not
    /// hold for a window given by its id ([`NativeWindow::of_x11_id`]), nor does its title count for the others. A window
    /// that AppKit does not show, or that the X11 window manager does not list, is left out too. Ask on X11 only for an app
    /// whose windows are X11 windows: the first call connects to the X server.
    fn window_order(&self, windows: &[NativeWindow]) -> Option<Vec<usize>> {
        let _ = windows;
        None
    }

    /// Whether the app's window titled `title` is maximized now, or `None` where the platform does not tell or the title
    /// does not name one state. Read when an action turns on the state (a double click on the title bar), because on
    /// macOS egui reports the state the window was created with, or the last one the app set.
    fn window_maximized(&self, title: &str) -> Option<bool> {
        let _ = title;
        None
    }

    /// Whether the window that has the focus now is the app's and is titled `title`, or `None` where the platform does not
    /// tell. Read before the focus goes from one window of the app to another: the first can have lost it since its last
    /// pass.
    fn window_focused(&self, title: &str) -> Option<bool> {
        let _ = title;
        None
    }

    /// The connected monitors.
    fn monitors(&self) -> Vec<Monitor>;

    /// Where the connected monitors are, for a system whose [`monitors`](Self::monitors) lists none. Linux and the BSDs
    /// tell on X11 (XWayland included); it is empty elsewhere. Ask only for an app whose windows are X11 windows: the
    /// first call connects to the X server.
    fn monitor_areas(&self) -> Vec<MonitorArea> {
        Vec::new()
    }

    /// Opens a [`RectsWindow`], which shows nothing yet: the running platform's, unless the system says otherwise. Windows
    /// has one, and Linux and the BSDs on X11 (XWayland included), for an app whose windows are X11 windows. `None` where
    /// the platform has none or the window system gives none. A system for tests overrides this, so that no window opens.
    fn open_rects(&self) -> Option<Box<dyn RectsWindow>> {
        platform_rects()
    }
}

#[cfg(windows)]
fn platform_rects() -> Option<Box<dyn RectsWindow>> {
    Some(Box::new(crate::win32::Rects::open()?))
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
fn platform_rects() -> Option<Box<dyn RectsWindow>> {
    Some(Box::new(crate::x11::Rects::open()?))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
fn platform_rects() -> Option<Box<dyn RectsWindow>> {
    None
}

/// A platform with none of the services: the pointer is unknown, no monitors are listed and no window opens.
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

    fn open_rects(&self) -> Option<Box<dyn RectsWindow>> {
        None
    }
}

/// The running platform's services. AppKit tells the pointer, the primary button, Cmd and whether the app is active on
/// macOS, and Core Graphics the state of a key (with the `appkit` feature); Windows tells the pointer, the
/// mouse buttons and Ctrl. Both tell the order of the app's windows, as do Linux and the BSDs on X11. Elsewhere none is told.
/// It lists no monitors; on X11 it tells [where they are](WindowSystem::monitor_areas).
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

    /// Windows walks its Z order from the top; AppKit's `NSApplication.orderedWindows` is read on the main thread; on X11 it
    /// is the running window manager's `_NET_CLIENT_LIST_STACKING`.
    fn window_order(&self, windows: &[NativeWindow]) -> Option<Vec<usize>> {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        {
            Some(front_to_back(&NativeWindow::shown_front_to_back()?, windows))
        }
        #[cfg(windows)]
        {
            Some(front_to_back(&NativeWindow::met_from_the_top(windows), windows))
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
        {
            Some(front_to_back(&NativeWindow::managed_front_to_back(windows)?, windows))
        }
        #[cfg(not(any(
            all(feature = "appkit", target_os = "macos"),
            windows,
            target_os = "linux",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd"
        )))]
        {
            let _ = windows;
            None
        }
    }

    /// AppKit's `NSWindow.isZoomed` ([`crate::mac::is_zoomed`]); `None` elsewhere, where egui reports the state itself.
    fn window_maximized(&self, title: &str) -> Option<bool> {
        crate::mac::is_zoomed(title)
    }

    /// The Win32 `GetForegroundWindow`; `None` while no window is in front, as during a change, and on other platforms.
    fn window_focused(&self, title: &str) -> Option<bool> {
        #[cfg(windows)]
        {
            crate::win32::is_foreground(title)
        }
        #[cfg(not(windows))]
        {
            let _ = title;
            None
        }
    }

    fn monitors(&self) -> Vec<Monitor> {
        Vec::new()
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    fn monitor_areas(&self) -> Vec<MonitorArea> {
        crate::x11::monitor_areas()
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

/// The platform's services of [`SystemWindows`], with the monitors from a listing the app supplies (winit's, for an
/// eframe app), listed again once [`RELIST_AFTER`] has passed. On Windows each monitor gets the work area the taskbar
/// leaves free. On macOS (with the `appkit` feature, listed on the main thread) each monitor gets the part of its screen
/// the menu bar and a visible Dock leave free, which a listing on another thread keeps, and no monitors are listed while the displays have different scales:
/// winit gives each display's position in that display's own scale, so the pixel areas of such displays overlap or leave
/// gaps. Elsewhere the monitors have no work area.
#[cfg(not(target_arch = "wasm32"))]
pub struct ListingWindows {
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
        Self::timed(move || list().and_then(for_placement), Instant::now)
    }

    /// Lists the monitors with `list` as they come, timed by `now`.
    fn timed(list: impl Fn() -> Option<Vec<Monitor>> + Send + Sync + 'static, now: impl Fn() -> Instant + Send + Sync + 'static) -> Self {
        Self { list: Box::new(list), now: Box::new(now), listed: Mutex::default() }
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
        SystemWindows.desktop_pointer()
    }

    fn desktop_pointer_sample(&self) -> Option<DesktopPointer> {
        SystemWindows.desktop_pointer_sample()
    }

    fn buttons_held(&self) -> Option<HeldButtons> {
        SystemWindows.buttons_held()
    }

    fn discard_marked_text(&self) -> bool {
        SystemWindows.discard_marked_text()
    }

    fn command_held(&self) -> Option<bool> {
        SystemWindows.command_held()
    }

    fn key_held(&self, name: &str) -> Option<bool> {
        SystemWindows.key_held(name)
    }

    fn app_active(&self) -> Option<bool> {
        SystemWindows.app_active()
    }

    fn window_order(&self, windows: &[NativeWindow]) -> Option<Vec<usize>> {
        SystemWindows.window_order(windows)
    }

    fn window_maximized(&self, title: &str) -> Option<bool> {
        SystemWindows.window_maximized(title)
    }

    fn window_focused(&self, title: &str) -> Option<bool> {
        SystemWindows.window_focused(title)
    }

    fn monitor_areas(&self) -> Vec<MonitorArea> {
        SystemWindows.monitor_areas()
    }

    /// The monitors of the last listing that succeeded, listed again once [`RELIST_AFTER`] has passed since the last
    /// listing. A listing that fails keeps the monitors listed before it.
    fn monitors(&self) -> Vec<Monitor> {
        let now = (self.now)();
        // A poisoned lock still holds consistent plain data. The listing runs with the lock released: on macOS it waits
        // for the main thread, which may be asking for the monitors at the same time.
        let (stored, number) = {
            let mut listed = self.listed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((at, monitors)) = &listed.last
                && now.saturating_duration_since(*at) < RELIST_AFTER
            {
                return monitors.clone();
            }
            listed.started += 1;
            (listed.stored, listed.started)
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
                let kept = listed.last.as_ref().map_or(&[][..], |(_, monitors)| monitors.as_slice());
                keep_work_areas(monitors, kept)
            }
            None => listed.last.as_ref().map_or_else(Vec::new, |(_, monitors)| monitors.clone()),
        };
        // An overlapping attempt that started later may have recorded a later time; the last attempt's time stays.
        let at = listed.last.as_ref().map_or(now, |(at, _)| now.max(*at));
        listed.last = Some((at, monitors.clone()));
        monitors
    }
}

/// `monitors`, where one listed without a work area takes the one it has in `kept`, the listing before, when it is
/// otherwise the same monitor: a listing off the main thread of macOS reads no work areas.
#[cfg(not(target_arch = "wasm32"))]
fn keep_work_areas(mut monitors: Vec<Monitor>, kept: &[Monitor]) -> Vec<Monitor> {
    for monitor in monitors.iter_mut().filter(|monitor| monitor.work_px.is_none()) {
        let area = |of: &Monitor| (of.pos_px, of.size_px, of.scale);
        let before = kept.iter().find(|before| before.key == monitor.key && area(before) == area(monitor));
        monitor.work_px = before.and_then(|before| before.work_px);
    }
    monitors
}

/// `monitors` as placement reads them on the running platform: on Windows with each one's work area, on macOS with the
/// work area of each one AppKit tells ([`screens`]), and none unless every display has the same scale. `None` when a
/// display's area no longer matches the listing (Windows).
#[cfg(not(target_arch = "wasm32"))]
fn for_placement(monitors: Vec<Monitor>) -> Option<Vec<Monitor>> {
    let monitors = if cfg!(target_os = "macos") { with_visible_frames(one_scale_only(monitors), &screens()) } else { monitors };
    for_placement_with(monitors, cfg!(windows), monitor_areas_px)
}

/// One screen as AppKit measures it: x, y, width and height in points, from the bottom-left corner of the primary
/// screen, y up.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug)]
struct Screen {
    /// The whole screen.
    frame: [f64; 4],
    /// The part the menu bar and a visible Dock leave free.
    visible: [f64; 4],
}

/// The screens, the primary one first, through `NSScreen`. Empty without the `appkit` feature, on other platforms and
/// off the main thread, where AppKit is out of reach.
#[cfg(not(target_arch = "wasm32"))]
fn screens() -> Vec<Screen> {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    {
        use objc2_foundation::NSRect;
        let Some(mtm) = objc2::MainThreadMarker::new() else { return Vec::new() };
        let edges = |rect: NSRect| [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height];
        objc2_app_kit::NSScreen::screens(mtm)
            .iter()
            .map(|screen| Screen { frame: edges(screen.frame()), visible: edges(screen.visibleFrame()) })
            .collect()
    }
    #[cfg(not(all(feature = "appkit", target_os = "macos")))]
    {
        Vec::new()
    }
}

/// `monitors`, each with the visible part of the screen of `screens` (the primary one first) that covers the same
/// pixels as its work area. A monitor that no screen matches gets no work area here. [`ListingWindows`] then keeps the
/// work area from the previous listing if the monitor is otherwise unchanged.
#[cfg(not(target_arch = "wasm32"))]
fn with_visible_frames(monitors: Vec<Monitor>, screens: &[Screen]) -> Vec<Monitor> {
    let Some(primary) = screens.first() else { return monitors };
    let height = primary.frame[3];
    monitors
        .into_iter()
        .map(|monitor| {
            let to_px = |rect| flipped_px(rect, height, f64::from(monitor.scale));
            let screen = screens.iter().find(|screen| to_px(screen.frame) == Some((monitor.pos_px, monitor.size_px)));
            match screen.and_then(|screen| to_px(screen.visible)) {
                Some((pos, size)) => monitor.with_work_px(pos, size),
                None => monitor,
            }
        })
        .collect()
}

/// AppKit's `rect` (x, y, width and height in points, y up from the foot of the primary screen, which is
/// `primary_height` points tall) in desktop pixels at `scale`, y down from the primary screen's top. `None` for an
/// empty one.
#[cfg(not(target_arch = "wasm32"))]
fn flipped_px([x, y, width, height]: [f64; 4], primary_height: f64, scale: f64) -> Option<PixelArea> {
    let px = |points: f64| (points * scale).round() as i32;
    from_edges(px(x), px(primary_height - y - height), px(x + width), px(primary_height - y))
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
#[cfg(not(target_arch = "wasm32"))]
fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Option<([i32; 2], [u32; 2])> {
    let width = u32::try_from(right.checked_sub(left)?).ok().filter(|width| *width > 0)?;
    let height = u32::try_from(bottom.checked_sub(top)?).ok().filter(|height| *height > 0)?;
    Some(([left, top], [width, height]))
}

/// A scripted system: the pointer, the button, modifier and key state, whether the app is active, whether a window is
/// maximized, the order of its windows and the monitors are set by the test, which also reads what the open
/// [`RectsWindow`] shows.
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
    /// The windows from front to back; `None` where the platform does not tell.
    order: Option<Vec<NativeWindow>>,
    order_asked: usize,
    /// The title of a window and whether it is maximized; `None` where the platform does not tell.
    maximized: Option<(String, bool)>,
    /// The title of the window that has the focus; `None` where the platform does not tell.
    focused: Option<String>,
    monitors: Vec<Monitor>,
    monitor_areas: Vec<MonitorArea>,
    rects: Arc<Mutex<FakeRectsState>>,
}

/// What a [`RectsWindow`] shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownRects {
    /// The window's top left corner on the desktop, in physical pixels.
    pub origin: [i32; 2],
    /// Its size in physical pixels.
    pub size: [u32; 2],
    /// The rects, in the order [`RectsWindow::show`] got them.
    pub rects: Vec<FilledRect>,
}

/// The windows of filled rects of a [`FakeSystem`].
#[derive(Debug, Default)]
struct FakeRectsState {
    refused: bool,
    asked: usize,
    /// The open windows with what each shows, by the number of the call that opened it.
    open: Vec<(usize, Option<ShownRects>)>,
}

/// One of them.
struct FakeRects {
    number: usize,
    state: Arc<Mutex<FakeRectsState>>,
}

impl FakeRects {
    fn put(&self, shown: Option<ShownRects>) -> bool {
        let mut state = lock(&self.state);
        if let Some((_, held)) = state.open.iter_mut().find(|(number, _)| *number == self.number) {
            *held = shown;
        }
        !state.refused
    }
}

impl RectsWindow for FakeRects {
    fn show(&mut self, origin: [i32; 2], size: [u32; 2], rects: &[FilledRect]) -> bool {
        self.put(Some(ShownRects { origin, size, rects: rects.to_vec() }))
    }

    fn hide(&mut self) -> bool {
        self.put(None)
    }
}

impl Drop for FakeRects {
    fn drop(&mut self) {
        lock(&self.state).open.retain(|(number, _)| *number != self.number);
    }
}

/// Locks `state`. A poisoned lock still holds consistent plain data.
fn lock<T>(state: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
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

    /// Sets the order the test system tells of the app's windows ([`NativeWindow::stand_in`], or for X11
    /// [`NativeWindow::on_x11`] and [`NativeWindow::of_x11_id`]), the one in front first; `None` where the platform does not
    /// tell. It leaves out the windows missing here.
    pub fn set_window_order(&self, order: Option<Vec<NativeWindow>>) {
        self.with(|state| state.order = order);
    }

    /// Sets whether the test system reports the window titled `title` maximized. It tells nothing of any other window.
    pub fn set_window_maximized(&self, title: &str, maximized: bool) {
        self.with(|state| state.maximized = Some((title.to_owned(), maximized)));
    }

    /// Sets the title of the window that the test system reports the focus in; `None` where the platform does not tell.
    pub fn set_window_focused(&self, title: Option<&str>) {
        self.with(|state| state.focused = title.map(str::to_owned));
    }

    /// Sets the monitors.
    pub fn set_monitors(&self, monitors: Vec<Monitor>) {
        self.with(|state| state.monitors = monitors);
    }

    /// Sets where the monitors are, for a system that lists none.
    pub fn set_monitor_areas(&self, areas: Vec<MonitorArea>) {
        self.with(|state| state.monitor_areas = areas);
    }

    /// How many times the order of the app's windows was asked for.
    pub fn order_asked(&self) -> usize {
        self.with(|state| state.order_asked)
    }

    /// Makes the system refuse to open a [`RectsWindow`] and fail the open ones, or serve them again.
    pub fn refuse_rects(&self, refused: bool) {
        lock(&self.rects()).refused = refused;
    }

    /// How many times a [`RectsWindow`] was asked for.
    pub fn rects_asked(&self) -> usize {
        lock(&self.rects()).asked
    }

    /// What each open [`RectsWindow`] shows: `None` for one that shows nothing.
    pub fn open_rects_windows(&self) -> Vec<Option<ShownRects>> {
        lock(&self.rects()).open.iter().map(|(_, shown)| shown.clone()).collect()
    }

    fn rects(&self) -> Arc<Mutex<FakeRectsState>> {
        self.with(|state| Arc::clone(&state.rects))
    }

    fn with<R>(&self, f: impl FnOnce(&mut FakeState) -> R) -> R {
        f(&mut lock(&self.state))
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

    fn window_order(&self, windows: &[NativeWindow]) -> Option<Vec<usize>> {
        self.with(|state| {
            state.order_asked += 1;
            state.order.as_ref().map(|order| front_to_back(order, windows))
        })
    }

    fn window_maximized(&self, title: &str) -> Option<bool> {
        self.with(|state| state.maximized.as_ref().filter(|(window, _)| window == title).map(|(_, maximized)| *maximized))
    }

    fn window_focused(&self, title: &str) -> Option<bool> {
        self.with(|state| state.focused.as_ref().map(|window| window == title))
    }

    fn monitors(&self) -> Vec<Monitor> {
        self.with(|state| state.monitors.clone())
    }

    fn monitor_areas(&self) -> Vec<MonitorArea> {
        self.with(|state| state.monitor_areas.clone())
    }

    fn open_rects(&self) -> Option<Box<dyn RectsWindow>> {
        let state = self.rects();
        let number = {
            let mut state = lock(&state);
            state.asked += 1;
            if state.refused {
                return None;
            }
            let number = state.asked;
            state.open.push((number, None));
            number
        };
        Some(Box::new(FakeRects { number, state }))
    }
}

#[cfg(test)]
mod tests {
    use super::{HeldButtons, combined_key_state, mac_key_code, mac_keypad_code, physical_buttons};

    /// The system tells of no focus in a window the app does not have, and tells nothing where the platform does not.
    #[test]
    fn no_window_of_the_app_has_the_focus_under_an_unknown_title() {
        use super::{SystemWindows, WindowSystem as _};
        let told = SystemWindows.window_focused("a title no window has");
        assert_ne!(told, Some(true));
        assert!(cfg!(windows) || told.is_none(), "only Windows tells which window has the focus");
    }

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
            ListingWindows, RELIST_AFTER, Screen, WindowSystem, for_placement_with, from_edges, monitors_of_displays, one_scale_only,
            with_visible_frames,
        };
        use craft_behavior::placement::{Defaults, Placement, place};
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

        /// A listing that reads no work areas keeps those of the same displays; a display that moved loses its own.
        #[test]
        fn a_listing_without_work_areas_keeps_the_ones_of_the_same_displays() {
            let listings = Arc::new(AtomicUsize::new(0));
            let count = Arc::clone(&listings);
            let (time, now) = clock();
            let work = ([0, 25], [1920, 1055]);
            let system = ListingWindows::timed(
                move || {
                    Some(match count.fetch_add(1, Ordering::SeqCst) {
                        0 => vec![monitor("A", [0, 0], [1920, 1080], 1.0).with_work_px(work.0, work.1)],
                        1 => vec![monitor("A", [0, 0], [1920, 1080], 1.0), monitor("B", [1920, 0], [1920, 1080], 1.0)],
                        _ => vec![monitor("A", [-1920, 0], [1920, 1080], 1.0)],
                    })
                },
                now,
            );
            let works = || system.monitors().into_iter().map(|monitor| monitor.work_px).collect::<Vec<_>>();
            assert_eq!(works(), [Some(work)]);
            advance(&time, RELIST_AFTER);
            assert_eq!(works(), [Some(work), None], "the added display has none to keep");
            advance(&time, RELIST_AFTER);
            assert_eq!(works(), [None], "the moved display's old work area is elsewhere");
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

        /// A newer listing without work areas keeps the ones an older listing stored while it ran.
        #[test]
        fn a_listing_without_work_areas_keeps_the_latest_stored_work_area() {
            let listings = Arc::new(AtomicUsize::new(0));
            let count = Arc::clone(&listings);
            let (time, now) = clock();
            let (go_older, older_may_end) = std::sync::mpsc::channel::<()>();
            let (older_started, wait_older_started) = std::sync::mpsc::channel::<()>();
            let (older_ended, wait_older_ended) = std::sync::mpsc::channel::<()>();
            let older_may_end = Mutex::new(older_may_end);
            let wait_older_ended = Mutex::new(wait_older_ended);
            let before = ([0, 25], [1920, 1055]);
            let work = ([0, 25], [1920, 1000]);
            let system = Arc::new(ListingWindows::timed(
                move || {
                    let display = monitor("A", [0, 0], [1920, 1080], 1.0);
                    Some(vec![match count.fetch_add(1, Ordering::SeqCst) {
                        0 => display.with_work_px(before.0, before.1),
                        1 => {
                            older_started.send(()).unwrap();
                            older_may_end.lock().unwrap().recv().unwrap();
                            display.with_work_px(work.0, work.1)
                        }
                        _ => {
                            go_older.send(()).unwrap();
                            wait_older_ended.lock().unwrap().recv().unwrap();
                            display
                        }
                    }])
                },
                now,
            ));
            assert_eq!(system.monitors()[0].work_px, Some(before));
            advance(&time, RELIST_AFTER);
            let older = {
                let system = Arc::clone(&system);
                std::thread::spawn(move || {
                    let monitors = system.monitors();
                    older_ended.send(()).unwrap();
                    monitors
                })
            };
            wait_older_started.recv().unwrap();
            let newer = system.monitors();
            assert_eq!(older.join().unwrap()[0].work_px, Some(work));
            assert_eq!(newer[0].work_px, Some(work), "the newer listing keeps the work area just stored");
            assert_eq!(system.monitors()[0].work_px, Some(work), "and leaves it listed");
            assert_eq!(listings.load(Ordering::SeqCst), 3);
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

        /// A 2048 × 1152 pt primary screen with a 25 pt menu bar.
        const PRIMARY: Screen = Screen { frame: [0.0, 0.0, 2048.0, 1152.0], visible: [0.0, 0.0, 2048.0, 1127.0] };

        fn work_of(monitor: Monitor, screens: &[Screen]) -> Option<([i32; 2], [u32; 2])> {
            with_visible_frames(vec![monitor], screens).first().and_then(|monitor| monitor.work_px)
        }

        /// A window laid out from the menu bar to the foot of the screen (a hidden Dock takes no room) reopens as tall
        /// as it was.
        #[test]
        fn a_window_reaching_the_foot_of_the_visible_frame_reopens_at_its_size() {
            let main = monitor("Main", [0, 0], [2048, 1152], 1.0);
            let mut saved = Placement::new([2048.0, 1127.0], 1.0);
            saved.position_px = Some([0, 25]);
            saved.monitor = Some(main.key.clone());
            let placed = place(Some(&saved), &with_visible_frames(vec![main], &[PRIMARY]), None, &Defaults::new([1440.0, 900.0], [800.0, 500.0]));
            assert_eq!((placed.position_px, placed.normal.size), (saved.position_px, saved.normal.size));
        }

        /// AppKit's rectangles count up from the foot of the primary screen; the work area counts down from its top,
        /// for a screen on any side of the primary one, and loses the side the Dock is on.
        #[test]
        fn visible_frames_become_work_areas_on_every_side_of_the_primary() {
            let side = |x: f64, y: f64, visible: [f64; 4]| [PRIMARY, Screen { frame: [x, y, 1920.0, 1200.0], visible }];
            let second = |pos| monitor("Second", pos, [1920, 1200], 1.0);
            // On the right with its foot at the primary's, a 70 pt Dock at the foot.
            let right = side(2048.0, 0.0, [2048.0, 70.0, 1920.0, 1105.0]);
            assert_eq!(work_of(second([2048, -48]), &right), Some(([2048, -23], [1920, 1105])));
            // On the left with its top at the primary's, the Dock on its left edge.
            let left = side(-1920.0, -48.0, [-1850.0, -48.0, 1850.0, 1175.0]);
            assert_eq!(work_of(second([-1920, 0]), &left), Some(([-1850, 25], [1850, 1175])));
            // Above, with nothing taken.
            let above = side(0.0, 1152.0, [0.0, 1152.0, 1920.0, 1200.0]);
            assert_eq!(work_of(second([0, -1200]), &above), Some(([0, -1200], [1920, 1200])));
            // Below, the Dock on its right edge.
            let below = side(0.0, -1200.0, [0.0, -1200.0, 1850.0, 1175.0]);
            assert_eq!(work_of(second([0, 1152]), &below), Some(([0, 1177], [1850, 1175])));
            // The primary beside any of them keeps its own.
            assert_eq!(work_of(monitor("Main", [0, 0], [2048, 1152], 1.0), &below), Some(([0, 25], [2048, 1127])));
        }

        #[test]
        fn a_visible_frame_is_measured_in_the_pixels_of_a_dense_display() {
            let screen = Screen { frame: [0.0, 0.0, 1440.0, 900.0], visible: [0.0, 80.0, 1440.0, 795.5] };
            assert_eq!(work_of(monitor("Built-in", [0, 0], [2880, 1800], 2.0), &[screen]), Some(([0, 49], [2880, 1591])));
        }

        /// A screen that covers other pixels than the listed display, or has no visible part, gives no work area, and
        /// the display stays listed.
        #[test]
        fn a_display_without_a_matching_screen_stays_listed_with_no_work_area() {
            let monitors = vec![monitor("Main", [0, 0], [2560, 1440], 1.0)];
            let covered = Screen { visible: [0.0; 4], frame: [0.0, 0.0, 2560.0, 1440.0] };
            for screens in [&[][..], &[PRIMARY], &[covered]] {
                assert_eq!(with_visible_frames(monitors.clone(), screens), monitors, "{screens:?}");
            }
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
