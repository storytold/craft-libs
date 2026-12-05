//! `WindowSystem`: the OS calls the window host makes outside egui (desktop pointer, mouse button and modifier state,
//! pointer warp, monitors). egui-free. `SystemWindows` is the running platform's, `ListingWindows` the running
//! platform's with the monitors from a listing the app supplies, `FakeSystem` the scripted implementation for tests.

use craft_behavior::Monitor;
use std::sync::Mutex;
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

/// OS services the multi-window driver reads. Every method runs in the UI's `set_input`, outside every egui lock.
pub trait WindowSystem: Send + Sync {
    /// The system pointer in desktop points, or `None` where the platform does not tell (Wayland, the web).
    fn desktop_pointer(&self) -> Option<[f32; 2]>;

    /// Every mouse button down now, or `None` where the platform does not tell. Read while the OS moves a window for a
    /// drag and sends the app no pointer events, and to find a release the window never received.
    fn buttons_held(&self) -> Option<HeldButtons>;

    /// Asks the input method to drop its marked text. Returns whether it did.
    fn discard_marked_text(&self) -> bool;

    /// Whether the platform's command modifier (Cmd on macOS, Ctrl elsewhere) is down now, or `None` where the platform
    /// does not tell. Read while the OS moves a window for a drag and sends the app no key events.
    fn command_held(&self) -> Option<bool>;

    /// Moves the system pointer to `to` in desktop points. Returns whether the platform moved it.
    fn warp_pointer(&self, to: [f32; 2]) -> bool;

    /// The connected monitors.
    fn monitors(&self) -> Vec<Monitor>;
}

/// A platform with none of the services: the pointer is unknown, cannot be moved, and no monitors are listed.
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

    fn warp_pointer(&self, _: [f32; 2]) -> bool {
        false
    }

    fn monitors(&self) -> Vec<Monitor> {
        Vec::new()
    }
}

/// The running platform's services. AppKit tells the pointer, the primary button and Cmd on macOS (with the
/// `appkit` feature); Windows tells the pointer; elsewhere none is told. It warps no pointer and lists no monitors.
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
            // Physical pixels whatever this thread's DPI awareness.
            let at = winsafe::GetPhysicalCursorPos().ok()?;
            let dpi = winsafe::HWND::WindowFromPhysicalPoint(at)?.GetDpiForWindow();
            // 0 is an invalid window; 96 DPI is a scale of 1.
            let scale = (dpi > 0).then(|| dpi as f32 / 96.0)?;
            Some([at.x as f32 / scale, at.y as f32 / scale])
        }
        #[cfg(not(any(all(feature = "appkit", target_os = "macos"), windows)))]
        {
            None
        }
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

    fn command_held(&self) -> Option<bool> {
        #[cfg(all(feature = "appkit", target_os = "macos"))]
        {
            use objc2_app_kit::{NSEvent, NSEventModifierFlags};
            Some(NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Command))
        }
        #[cfg(not(all(feature = "appkit", target_os = "macos")))]
        {
            None
        }
    }

    fn warp_pointer(&self, _: [f32; 2]) -> bool {
        false
    }

    fn monitors(&self) -> Vec<Monitor> {
        Vec::new()
    }
}

/// How long [`ListingWindows`] uses one listing of the monitors. Placement asks for the monitors several times a frame;
/// a display that is added, removed, moved or rescaled shows up in the first listing after this.
#[cfg(not(target_arch = "wasm32"))]
pub const RELIST_AFTER: Duration = Duration::from_secs(1);

/// The platform's services of [`SystemWindows`], with the monitors from a listing the app supplies (winit's, for an
/// eframe app), listed again once [`RELIST_AFTER`] has passed. On Windows each monitor gets the work area the taskbar
/// leaves free. On macOS no monitors are listed while the displays have different scales: winit gives each display's
/// position in that display's own scale, so the pixel areas of such displays overlap or leave gaps.
#[cfg(not(target_arch = "wasm32"))]
pub struct ListingWindows {
    list: Box<dyn Fn() -> Option<Vec<Monitor>> + Send + Sync>,
    now: Box<dyn Fn() -> Instant + Send + Sync>,
    /// When the monitors were last listed, and the last listing that succeeded.
    listed: Mutex<Option<(Instant, Vec<Monitor>)>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl ListingWindows {
    /// Lists the monitors with `list`, which returns `None` when a listing fails (a display went away while it was
    /// listed, or the window is gone).
    pub fn new(list: impl Fn() -> Option<Vec<Monitor>> + Send + Sync + 'static) -> Self {
        Self::timed(move || list().map(for_placement), Instant::now)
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

    fn buttons_held(&self) -> Option<HeldButtons> {
        SystemWindows.buttons_held()
    }

    fn discard_marked_text(&self) -> bool {
        SystemWindows.discard_marked_text()
    }

    fn command_held(&self) -> Option<bool> {
        SystemWindows.command_held()
    }

    fn warp_pointer(&self, to: [f32; 2]) -> bool {
        SystemWindows.warp_pointer(to)
    }

    /// The monitors of the last listing that succeeded, listed again once [`RELIST_AFTER`] has passed since the last
    /// listing. A listing that fails keeps the monitors listed before it.
    fn monitors(&self) -> Vec<Monitor> {
        let now = (self.now)();
        // A poisoned lock still holds consistent plain data.
        let mut listed = self.listed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let kept = match listed.take() {
            Some((at, monitors)) if now.saturating_duration_since(at) < RELIST_AFTER => {
                *listed = Some((at, monitors.clone()));
                return monitors;
            }
            Some((_, monitors)) => monitors,
            None => Vec::new(),
        };
        let monitors = (self.list)().unwrap_or(kept);
        *listed = Some((now, monitors.clone()));
        monitors
    }
}

/// `monitors` as placement reads them on the running platform: on Windows with each one's work area, on macOS none
/// unless every display has the same scale.
#[cfg(not(target_arch = "wasm32"))]
fn for_placement(monitors: Vec<Monitor>) -> Vec<Monitor> {
    let monitors = if cfg!(target_os = "macos") { one_scale_only(monitors) } else { monitors };
    monitors
        .into_iter()
        .map(|monitor| match work_area_px(monitor.pos_px) {
            Some((pos, size)) => monitor.with_work_px(pos, size),
            None => monitor,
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

/// The work area of the monitor that shows the desktop pixel `pos_px`: the part the taskbar leaves free, as its
/// top-left corner and size in desktop pixels. Windows only, through `GetMonitorInfo`; `None` elsewhere, and where no
/// monitor shows that pixel.
pub fn work_area_px(pos_px: [i32; 2]) -> Option<([i32; 2], [u32; 2])> {
    #[cfg(windows)]
    {
        use winsafe::{HMONITOR, POINT, co};
        let [x, y] = pos_px;
        let work = HMONITOR::MonitorFromPoint(POINT { x, y }, co::MONITOR::DEFAULTTONULL).GetMonitorInfo().ok()?.rcWork;
        from_edges(work.left, work.top, work.right, work.bottom)
    }
    #[cfg(not(windows))]
    {
        let _ = pos_px;
        None
    }
}

/// The top-left corner and size of the pixel rectangle with these edges; `None` for an empty or inverted one.
#[cfg(any(windows, test))]
fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Option<([i32; 2], [u32; 2])> {
    let width = u32::try_from(right.checked_sub(left)?).ok().filter(|width| *width > 0)?;
    let height = u32::try_from(bottom.checked_sub(top)?).ok().filter(|height| *height > 0)?;
    Some(([left, top], [width, height]))
}

/// A scripted system: the pointer, the button and modifier state and the monitors are set by the test, warps are
/// recorded.
#[derive(Debug, Default)]
pub struct FakeSystem {
    state: Mutex<FakeState>,
}

#[derive(Debug, Default)]
struct FakeState {
    pointer: Option<[f32; 2]>,
    buttons: Option<HeldButtons>,
    discards: usize,
    command: Option<bool>,
    monitors: Vec<Monitor>,
    warps: Vec<[f32; 2]>,
}

impl FakeSystem {
    /// A system with no pointer and no monitors.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the desktop pointer.
    pub fn set_pointer(&self, pointer: Option<[f32; 2]>) {
        self.with(|state| state.pointer = pointer);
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

    /// Sets the monitors.
    pub fn set_monitors(&self, monitors: Vec<Monitor>) {
        self.with(|state| state.monitors = monitors);
    }

    /// The targets of every warp so far.
    pub fn warps(&self) -> Vec<[f32; 2]> {
        self.with(|state| state.warps.clone())
    }

    fn with<R>(&self, f: impl FnOnce(&mut FakeState) -> R) -> R {
        // A poisoned lock still holds consistent plain data.
        let mut guard = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }
}

impl WindowSystem for FakeSystem {
    fn desktop_pointer(&self) -> Option<[f32; 2]> {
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

    fn warp_pointer(&self, to: [f32; 2]) -> bool {
        self.with(|state| {
            state.warps.push(to);
            state.pointer = Some(to);
        });
        true
    }

    fn monitors(&self) -> Vec<Monitor> {
        self.with(|state| state.monitors.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::{HeldButtons, physical_buttons};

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
        use super::super::{ListingWindows, RELIST_AFTER, WindowSystem, from_edges, one_scale_only};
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

        /// A first listing that fails lists no monitors.
        #[test]
        fn a_failed_first_listing_lists_none() {
            let (_, now) = clock();
            let system = ListingWindows::timed(|| None, now);
            assert!(system.monitors().is_empty());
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
