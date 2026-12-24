//! `NativeWindow`: the operating system's window behind an app window, for what egui has no command for: the
//! Windows hit test of an app-drawn frame (snap layouts, native move and resize), keeping an app-drawn frame's window
//! borderless on Windows, a window's opacity, and the order the app's windows lie in.
//!
//! The hit test is answered by [`Hits`], which the app side implements from the exclusive parts of its last pass.
//! The pure part (which zone is which `WM_NCHITTEST` value) is here and runs everywhere; the Win32 calls are in
//! `win32.rs`, which calls craft-win32 for the `unsafe` ones.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

/// An edge or corner of a window that a resize starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Edge {
    #[allow(missing_docs)]
    Top,
    #[allow(missing_docs)]
    Bottom,
    #[allow(missing_docs)]
    Left,
    #[allow(missing_docs)]
    Right,
    #[allow(missing_docs)]
    TopLeft,
    #[allow(missing_docs)]
    TopRight,
    #[allow(missing_docs)]
    BottomLeft,
    #[allow(missing_docs)]
    BottomRight,
}

/// What the app draws at a point of the window frame, for the operating system's hit test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Zone {
    /// The area that drags the window.
    Move,
    /// An edge or corner that resizes the window.
    Edge(Edge),
    /// A caption button.
    Button(crate::Button),
}

/// What the pointer does at a caption button the operating system owns the pointer over (the maximize button, whose
/// hit test answers `HTMAXBUTTON`: the pointer lies in the non-client area, so the app gets no client pointer there).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum CaptionEvent {
    /// The pointer is over the button.
    Hover(crate::Button),
    /// The pointer left the button without a press ending on it.
    Leave,
    /// The primary button went down on the button.
    Press(crate::Button),
    /// The primary button went up on the button: a click when it went down there.
    Release(crate::Button),
    /// The press ended away from the button.
    Cancel,
    /// The primary button went down twice on the drag area, at this client pixel. The operating system's own
    /// handling (it would maximize the window) is replaced by the app's.
    BandDouble([f32; 2]),
    /// The secondary button went up on the drag area, at this client pixel. The system menu does not open.
    BandMenu([f32; 2]),
}

/// What a window procedure asks the app side.
pub trait Hits: Send + Sync {
    /// What the app draws at `pixel`, in physical pixels from the top left of the client area; `None` leaves the hit
    /// test to the window's content.
    fn zone_at(&self, pixel: [f32; 2]) -> Option<Zone>;

    /// A caption button's pointer event, from any thread the window procedure runs on.
    fn caption(&self, event: CaptionEvent);

    /// The colour, as red, green and blue, that fills the window's own surface when its size changes, before the
    /// app's next frame reaches the new area; `None` leaves the surface as it is.
    fn background(&self) -> Option<[u8; 3]> {
        None
    }

    /// Whether a press activates the window. A window that does not gets the press and leaves the keyboard where it is,
    /// as a menu's window does.
    fn activates(&self) -> bool {
        true
    }
}

/// The `WM_NCHITTEST` result for `zone`, or `None` for the default hit test. Only the maximize button is the
/// operating system's (snap layouts show over it); the other buttons are answered in the client area.
#[cfg(windows)]
pub(crate) fn hit_code(zone: Option<Zone>) -> Option<u16> {
    Some(match zone? {
        Zone::Move => 2,
        Zone::Edge(Edge::Left) => 10,
        Zone::Edge(Edge::Right) => 11,
        Zone::Edge(Edge::Top) => 12,
        Zone::Edge(Edge::TopLeft) => 13,
        Zone::Edge(Edge::TopRight) => 14,
        Zone::Edge(Edge::Bottom) => 15,
        Zone::Edge(Edge::BottomLeft) => 16,
        Zone::Edge(Edge::BottomRight) => 17,
        Zone::Button(crate::Button::Maximize) => 9,
        Zone::Button(_) => return None,
    })
}

/// What the app last stated with [`set_draws_through_opengl`]: 0 when it has stated nothing, 1 for no, 2 for yes.
static DRAWS_THROUGH_OPENGL: AtomicU8 = AtomicU8::new(0);

/// States whether the app's windows draw through OpenGL, for [`NativeWindow::keep_borderless`]. On Windows, `None`
/// (the default, renderer unknown) and `Some(true)` make the guard strip the caption from every undecorated window.
/// An app using Direct3D, Vulkan or wgpu calls this with `Some(false)` to have its windows animated. The guard keeps
/// the caption unless the window's device context has a pixel format, which WGL sets, including when wgpu uses its
/// OpenGL backend. A window the guard stripped before the call gets its caption back at its next pass.
pub fn set_draws_through_opengl(opengl: Option<bool>) {
    DRAWS_THROUGH_OPENGL.store(
        match opengl {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
        Ordering::Relaxed,
    );
}

/// What the app last stated with [`set_draws_through_opengl`].
#[cfg(any(windows, test))]
pub(crate) fn stated_opengl() -> Option<bool> {
    match DRAWS_THROUGH_OPENGL.load(Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// How far, in physical pixels, a window's client origin may lie from the one the app reported.
#[cfg(any(windows, target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
pub(crate) const ORIGIN_SLOP: u32 = 2;

/// Whether a window's client origin lies within `slop` physical pixels of the one the app reported, on both axes.
/// Any pair of `i32` points is compared without overflow, so a reported origin far off screen is simply not near.
#[cfg(any(windows, test, target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
pub(crate) fn near_origin(origin: [i32; 2], reported: [i32; 2], slop: u32) -> bool {
    origin[0].abs_diff(reported[0]) <= slop && origin[1].abs_diff(reported[1]) <= slop
}

/// The places in `windows` of those that `ordered`, a list from front to back, holds, in its order. A window that is in either
/// list twice cannot be told from its double and is left out.
pub(crate) fn front_to_back(ordered: &[NativeWindow], windows: &[NativeWindow]) -> Vec<usize> {
    let once = |list: &[NativeWindow], window: &NativeWindow| list.iter().filter(|listed| *listed == window).count() == 1;
    ordered
        .iter()
        .filter(|window| once(ordered, window) && once(windows, window))
        .filter_map(|window| windows.iter().position(|given| given == window))
        .collect()
}

pub use crate::title_bar_icon::{MAX_ICON_DIMENSION, RgbaIcon, TitleBarIcon, rgba_to_top_down_bgra};
pub use crate::x11::X11Window;
pub use crate::x11_search::X11Search;

/// How the system cuts a window's corners ([`NativeWindow::round_corners`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Corners {
    /// Not at all.
    Square,
    /// With the small radius of Windows 11, 4 pixels at 96 dpi.
    Small,
    /// With the usual radius of Windows 11, 8 pixels at 96 dpi.
    Round,
}

impl Corners {
    /// The corners nearest to those of a frame with `radius`, in pixels at 96 dpi.
    /// Values other than radii of 2 or more give [`Corners::Square`].
    pub fn of_radius(radius: f32) -> Self {
        if radius >= 6.0 {
            Corners::Round
        } else if radius >= 2.0 {
            Corners::Small
        } else {
            Corners::Square
        }
    }
}

/// The operating system window of an app window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeWindow {
    #[cfg(windows)]
    hwnd: crate::win32::Hwnd,
    #[cfg(not(windows))]
    known: Known,
}

/// What tells a window apart from the app's others.
#[cfg(not(windows))]
#[derive(Clone, Debug, PartialEq, Eq)]
enum Known {
    Title(String),
    /// The id of an X11 window.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    Id(u32),
}

impl NativeWindow {
    /// The window titled `title`. On Windows, among several with that title, only the one whose client area starts
    /// within a pixel or two of `client_origin` (physical screen pixels) and that is not routed yet, and none when
    /// that is not exactly one window (the caller tries again later); on macOS AppKit finds windows by title,
    /// so two windows with one title share what is set on them. `None` where the platform has no such window, an
    /// empty title, and platforms that do not support it.
    pub fn titled(title: &str, client_origin: Option<[i32; 2]>) -> Option<Self> {
        if title.is_empty() {
            return None;
        }
        #[cfg(windows)]
        {
            let hwnd = crate::win32::find(title, client_origin)?;
            Some(NativeWindow { hwnd })
        }
        #[cfg(not(windows))]
        {
            let _ = client_origin;
            cfg!(all(feature = "appkit", target_os = "macos")).then(|| NativeWindow::by_title(title.to_owned()))
        }
    }

    /// On Windows, finds an untitled window among the calling thread's top-level windows, excluding windows whose hit
    /// test is routed. Its client area must start within a pixel or two of `client_origin` in physical screen pixels.
    /// Returns `None` unless exactly one window matches, and on other platforms.
    pub fn untitled_at(client_origin: [i32; 2]) -> Option<Self> {
        #[cfg(windows)]
        {
            crate::win32::find("", Some(client_origin)).map(|hwnd| NativeWindow { hwnd })
        }
        #[cfg(not(windows))]
        {
            let _ = client_origin;
            None
        }
    }

    #[cfg(not(windows))]
    fn by_title(title: String) -> Self {
        NativeWindow { known: Known::Title(title) }
    }

    /// This process's window titled `title` on the X server, by which
    /// [`WindowSystem::window_order`](crate::system::WindowSystem::window_order) places it. It serves for nothing else: what
    /// is set on it has no effect. `None` for an empty title, and where craft-window does not support X11. A window whose id
    /// is known is better found by that ([`of_x11_id`](Self::of_x11_id)).
    pub fn on_x11(title: &str) -> Option<Self> {
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
        {
            (!title.is_empty()).then(|| NativeWindow::by_title(title.to_owned()))
        }
        #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
        {
            let _ = title;
            None
        }
    }

    /// The window with the id `window` on the X server ([`X11Window::in_order`]), for the same use as one of
    /// [`on_x11`](Self::on_x11). No other
    /// window's title can be confused with it. `None` where craft-window does not support X11.
    pub fn of_x11_id(window: u32) -> Option<Self> {
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
        {
            Some(NativeWindow { known: Known::Id(window) })
        }
        #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
        {
            let _ = window;
            None
        }
    }

    /// A window for tests with a [`FakeSystem`](crate::system::FakeSystem), the same one for the same `number`: no
    /// window of the operating system is behind it.
    #[doc(hidden)]
    pub fn stand_in(number: u8) -> Self {
        #[cfg(windows)]
        {
            NativeWindow { hwnd: crate::win32::Hwnd::new(number.into()) }
        }
        #[cfg(not(windows))]
        {
            NativeWindow::by_title(format!("stand-in {number}"))
        }
    }

    /// Those of `windows` that are open, each once, as the Z order has them from the top.
    #[cfg(windows)]
    pub(crate) fn met_from_the_top(windows: &[NativeWindow]) -> Vec<NativeWindow> {
        let handles: Vec<_> = windows.iter().map(|window| window.hwnd).collect();
        crate::win32::met_from_the_top(&handles).into_iter().map(|hwnd| NativeWindow { hwnd }).collect()
    }

    /// The app's shown windows from front to back, by their titles; `None` off the main thread.
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    pub(crate) fn shown_front_to_back() -> Option<Vec<NativeWindow>> {
        // eframe runs the app on the main thread; anywhere else AppKit is out of reach.
        let mtm = objc2::MainThreadMarker::new()?;
        let ordered = objc2_app_kit::NSApplication::sharedApplication(mtm).orderedWindows();
        Some(ordered.iter().map(|window| NativeWindow::by_title(window.title().to_string())).collect())
    }

    /// The app's windows on the X server from front to back, those of `windows` known by their id by that and the others by
    /// their titles; `None` where the window manager tells no order.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    pub(crate) fn managed_front_to_back(windows: &[NativeWindow]) -> Option<Vec<NativeWindow>> {
        let known = |(id, title): (u32, Option<String>)| {
            let by_id = NativeWindow { known: Known::Id(id) };
            if windows.contains(&by_id) { Some(by_id) } else { title.map(NativeWindow::by_title) }
        };
        Some(crate::x11::listed_front_to_back()?.into_iter().filter_map(known).collect())
    }

    /// The window `handle` names (the root window's handle from eframe's `Frame`).
    ///
    /// Returns `Some` on Windows when `handle` yields a Win32 `HWND`, and `None` on platforms whose
    /// native windows are not addressed through Win32 handles.
    pub fn of_handle(handle: &impl raw_window_handle::HasWindowHandle) -> Option<Self> {
        #[cfg(windows)]
        {
            let raw = handle.window_handle().ok()?.as_raw();
            let raw_window_handle::RawWindowHandle::Win32(win32) = raw else { return None };
            Some(NativeWindow { hwnd: crate::win32::Hwnd::new(win32.hwnd.get()) })
        }
        #[cfg(not(windows))]
        {
            let _ = handle;
            None
        }
    }

    /// The Win32 `HWND` value of the window, which a driver dialog takes as its owner; `None` on other platforms.
    pub fn raw_handle(&self) -> Option<std::num::NonZeroIsize> {
        #[cfg(windows)]
        {
            std::num::NonZeroIsize::new(self.hwnd.raw())
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    /// Sets the window's opacity, 1 being opaque. Returns whether the platform applied it: a layered window on
    /// Windows, `NSWindow.alphaValue` on macOS, nothing elsewhere.
    pub fn set_opacity(&self, opacity: f32) -> bool {
        let opacity = opacity.clamp(0.0, 1.0);
        #[cfg(windows)]
        {
            crate::win32::set_opacity(self.hwnd, opacity)
        }
        #[cfg(not(windows))]
        {
            match &self.known {
                Known::Title(title) => crate::mac::set_opacity(title, opacity),
                #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
                Known::Id(_) => false,
            }
        }
    }

    /// Asks the system to cut the window's corners as `corners` says. Returns whether it took the preference: Windows 11
    /// and later do, and may still show a window square, as a maximized one. Nothing elsewhere.
    pub fn round_corners(&self, corners: Corners) -> bool {
        #[cfg(windows)]
        {
            crate::win32::round_corners(self.hwnd, corners)
        }
        #[cfg(not(windows))]
        {
            let _ = corners;
            false
        }
    }

    /// Puts the window in front of the others at its level, without giving it the focus. Returns whether it did: on macOS,
    /// for a shown window whose title no other shown one has. Nothing elsewhere, where a window that leaves its level and
    /// comes back to it is put in front.
    pub fn order_front(&self) -> bool {
        #[cfg(windows)]
        {
            false
        }
        #[cfg(not(windows))]
        {
            match &self.known {
                Known::Title(title) => crate::mac::order_front(title),
                #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
                Known::Id(_) => false,
            }
        }
    }

    /// Configures the application icon displayed in the window's title bar while leaving taskbar,
    /// dock, and application-switcher icons in full color wherever the host platform distinguishes
    /// them.
    ///
    /// - **Windows:** [`TitleBarIcon::Default`] restores the window's original `ICON_SMALL`;
    ///   [`TitleBarIcon::Custom`] resamples the RGBA image to the window's per-monitor DPI
    ///   small-icon size (`SM_CXSMICON` / `SM_CYSMICON`) at call time and assigns it strictly to
    ///   `ICON_SMALL` via `WM_SETICON` (leaving `ICON_BIG` unaltered). Changes take effect
    ///   dynamically without restarting the application. Because the icon is sized at call time,
    ///   callers should invoke `set_title_bar_icon(TitleBarIcon::Custom(..))` again after a DPI
    ///   change to rebuild it at the new scale ([`Self::refresh_title_bar_icon`] does not rebuild
    ///   an intact handle).
    /// - **macOS, Linux, BSD, and other platforms:** Native title bars either do not display an
    ///   application icon or share a single icon property with the taskbar/switcher; this call is
    ///   a documented no-op returning `false`.
    pub fn set_title_bar_icon(&self, icon: TitleBarIcon<'_>) -> bool {
        #[cfg(windows)]
        {
            crate::win32::set_title_bar_icon(self.hwnd, icon)
        }
        #[cfg(not(windows))]
        {
            let _ = icon;
            false
        }
    }

    /// Re-applies the active custom title-bar icon if another layer (such as a windowing framework's
    /// lazy startup icon setter) overwrote `ICON_SMALL` after [`Self::set_title_bar_icon`] ran.
    ///
    /// - **Windows:** Checks `WM_GETICON(ICON_SMALL)` against the currently owned custom `HICON`.
    ///   When they already match (or no custom icon is active), returns `false` without allocating
    ///   or sending `WM_SETICON`. When overwritten, re-sends the existing custom `HICON` to
    ///   `ICON_SMALL` (leaving `ICON_BIG` unaltered) and returns `true`.
    /// - **Other platforms:** Clean no-op returning `false`.
    pub fn refresh_title_bar_icon(&self) -> bool {
        #[cfg(windows)]
        {
            crate::win32::refresh_title_bar_icon(self.hwnd)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Keeps an undecorated window (one the app draws the frame of) borderless: on Windows, takes off the caption and
    /// border styles winit gives it when the renderer is unknown or uses OpenGL, where some systems still reserve
    /// them for the window surface so the content draws offset from the pointer. The caption stays only when the app
    /// stated `Some(false)` with [`set_draws_through_opengl`] and the window's device context has no pixel format.
    /// The desktop needs the caption to animate minimize, maximize, restore, open and close. It also keeps a maximize
    /// of it clear of the taskbar unless the window is in full screen (`fullscreen`), which covers the whole monitor.
    /// winit puts the styles back when it changes the window's flags. Call this each pass on the thread that owns the
    /// window. On Windows, a call from another thread leaves the caption styles alone. Returns whether it changed
    /// the window. On other platforms, it returns false.
    pub fn keep_borderless(&self, fullscreen: bool) -> bool {
        #[cfg(windows)]
        {
            crate::win32::keep_borderless(self.hwnd, fullscreen)
        }
        #[cfg(not(windows))]
        {
            let _ = fullscreen;
            false
        }
    }

    /// Makes the window procedure answer the hit test from `hits` until the Windows window closes. Returns true
    /// when hit-test routing is active. An existing app subclass handler keeps its registration, and routing returns false.
    pub fn route_hits(&self, hits: Arc<dyn Hits>) -> bool {
        #[cfg(windows)]
        {
            crate::win32::route(self.hwnd, hits)
        }
        #[cfg(not(windows))]
        {
            let _ = hits;
            false
        }
    }
}

#[cfg(test)]
mod opengl_tests {
    use super::{set_draws_through_opengl, stated_opengl};

    #[test]
    fn the_stated_renderer_is_kept_until_the_app_states_another() {
        assert_eq!(stated_opengl(), None, "nothing stated");
        set_draws_through_opengl(Some(true));
        assert_eq!(stated_opengl(), Some(true));
        set_draws_through_opengl(Some(false));
        assert_eq!(stated_opengl(), Some(false));
        set_draws_through_opengl(None);
        assert_eq!(stated_opengl(), None, "back to an unknown renderer");
    }
}

#[cfg(test)]
mod order_tests {
    use super::{NativeWindow, front_to_back};

    /// The system lists windows nobody asked for, and a given one may be closed or share its title with another.
    #[test]
    fn windows_take_the_order_of_the_system_and_one_it_cannot_tell_apart_is_left_out() {
        let of = |numbers: &[u8]| numbers.iter().copied().map(NativeWindow::stand_in).collect::<Vec<_>>();
        assert_eq!(front_to_back(&of(&[9, 3, 8, 1, 2]), &of(&[1, 2, 3])), [2, 0, 1]);
        assert_eq!(front_to_back(&of(&[3, 1]), &of(&[1, 2, 3])), [2, 0], "2 is closed");
        assert_eq!(front_to_back(&of(&[3, 1, 2, 3]), &of(&[1, 2, 3])), [0, 1], "two shown windows are titled as 3");
        assert_eq!(front_to_back(&of(&[2, 1, 3]), &of(&[1, 2, 1])), [1], "two given windows are titled as 1");
        assert_eq!(front_to_back(&[], &of(&[1])), [0; 0]);
    }
}

#[cfg(test)]
mod corner_tests {
    use super::Corners;

    #[test]
    fn a_frame_gets_the_system_corners_nearest_to_its_own() {
        for (radius, corners) in [
            (-1.0, Corners::Square),
            (f32::NAN, Corners::Square),
            (0.0, Corners::Square),
            (2.0, Corners::Small),
            (4.0, Corners::Small),
            (6.0, Corners::Round),
            (8.0, Corners::Round),
            (24.0, Corners::Round),
        ] {
            assert_eq!(Corners::of_radius(radius), corners, "radius {radius}");
        }
    }
}

#[cfg(test)]
mod origin_tests {
    use super::near_origin;

    #[test]
    fn a_window_is_near_a_reported_origin_within_the_slop_on_both_axes() {
        assert!(near_origin([100, 200], [102, 198], 2));
        assert!(!near_origin([100, 200], [103, 200], 2), "too far on x");
        assert!(!near_origin([100, 200], [100, 197], 2), "too far on y");
    }

    #[test]
    fn a_reported_origin_at_the_ends_of_the_range_is_not_near_and_does_not_overflow() {
        assert!(!near_origin([-100, 0], [i32::MAX, 0], 2));
        assert!(!near_origin([0, 100], [0, i32::MIN], 2));
        assert!(!near_origin([i32::MIN, 0], [0, 0], 2));
        assert!(near_origin([i32::MIN, i32::MAX], [i32::MIN, i32::MAX], 2));
    }
}

#[cfg(all(test, not(windows)))]
mod non_windows_title_bar_icon_tests {
    use super::{NativeWindow, RgbaIcon, TitleBarIcon};

    #[test]
    fn title_bar_icon_is_clean_no_op_off_windows() {
        let window = NativeWindow::by_title(String::from("test"));
        let px = [153u8, 0, 0, 255];
        let custom = RgbaIcon::new(&px, 1, 1).expect("valid 1x1 icon");
        assert!(!window.set_title_bar_icon(TitleBarIcon::Default));
        assert!(!window.set_title_bar_icon(TitleBarIcon::Custom(custom)));
        assert!(!window.refresh_title_bar_icon());
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::num::NonZeroIsize;

    /// A driver dialog takes the main window's handle as its owner: a window with a Win32 handle gives that value,
    /// a null handle gives none, so no dialog is owned by a window that is not there.
    #[test]
    fn a_window_gives_its_win32_handle_and_a_null_handle_gives_none() {
        let window = NativeWindow { hwnd: crate::win32::Hwnd::new(0x1a2b) };
        assert_eq!(window.raw_handle(), NonZeroIsize::new(0x1a2b));
        let null = NativeWindow { hwnd: crate::win32::Hwnd::new(0) };
        assert_eq!(null.raw_handle(), None);
    }
}
