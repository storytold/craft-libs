//! The hooks an app with its own eframe `App` calls to host the runtime: [`install`] once, then [`before_input`] and
//! [`logic`] each frame and [`before_ui`] each pass, in that order. `app::run`'s driver is such an app and calls the
//! same hooks. What the app calls where, and what the install takes over, is in docs/craft-framework.md section 2.2.
//! With feature `app`, `app::run` installs the root window's monitors itself ([`with_listed_monitors`]) so the saved
//! placement is validated against the displays that are there; an app that hosts the runtime from its own eframe `App`
//! opts in with [`listed_monitors`].
//!
//! The window's keys that no component took (an Escape while nothing has framework focus) are read with
//! [`crate::runtime::keys::with_window_intents`], last in the app's UI.

use crate::fonts::{Stack, UiFonts};
#[cfg(not(target_arch = "wasm32"))]
use crate::runtime::egui::memory;
use crate::runtime::frame::{FrameInput, FrameOutput, set_input, take_output};
use crate::runtime::windows;
use crate::runtime::{InstallError, InstallSpec};
use egui::Context;

/// What the app decides when the root window is asked to close: the quit command, or with a windowless root also the
/// last document window going.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum CloseDecision {
    /// The window may close; the platform quit takes it from there.
    #[default]
    Close,
    /// The window stays open, brought forward, while the app asks (for example about unsaved documents) and closes
    /// it with `WindowAction::Close` once the answer allows. With a windowless root, the document window that has the
    /// focus comes forward, and the app ends by closing its document windows, as it does with its last one.
    Hold,
}

/// Installs the runtime on `ctx`, then `fonts`. Call it once, when the app is created (eframe's `CreationContext`).
/// Returns the installed font stack; an error when the context has the runtime already or `spec` replaces one style
/// key twice. An app that installs its fonts again later (a language change) calls [`UiFonts::install`] itself.
pub fn install(ctx: &Context, spec: InstallSpec, fonts: &UiFonts<'_>) -> Result<Stack, InstallError> {
    crate::install(ctx, spec)?;
    Ok(fonts.install(ctx))
}

/// Before each frame, from eframe's `App::raw_input_hook`: opens what the passes since the last frame asked to open
/// (`Cx::open_url`, `open::request_open`) through `open::run`, hands `app` what the runtime accumulated (fired
/// commands, announcements, the chrome toggle, and in `open_failures` every open that failed) and gives the coming
/// passes the input `app` returns (the root env, the command states, the host's services). The app reads the output
/// first, so the input it returns already reflects it. The output's `opened` is empty: its requests have run.
///
/// An app that follows the suite routes `.crafttheme` drops to its follow before its own drop handling: in `app` it
/// calls `SuiteFollow::take_dropped` on the output before reading it, and `SuiteFollow::frame` on the input it returns,
/// which claims those drops (`FrameInput::claimed_extensions`) so no drop target sees them.
pub fn before_input(ctx: &Context, app: impl FnOnce(FrameOutput) -> FrameInput) {
    let mut output = take_output(ctx);
    for request in std::mem::take(&mut output.opened) {
        if let Err(error) = crate::runtime::open::run(ctx, &request) {
            output.open_failures.push((request, error));
        }
    }
    let input = app(output);
    set_input(ctx, input);
}

/// Each frame, from eframe's `App::logic`, after the app's own logic: runs the root window's close path. When the
/// root window was asked to close and no modal layer refuses it, `close_requested` decides; then the platform quit
/// takes the close where the platform has one. eframe runs `logic` while the window is minimized or hidden too, so
/// the close path runs there and nowhere else.
pub fn logic(ctx: &Context, close_requested: impl FnOnce() -> CloseDecision) {
    if windows::root_close_requested(ctx) {
        match close_requested() {
            CloseDecision::Hold => windows::hold_close(ctx),
            _ => windows::let_close(ctx),
        }
    }
    windows::logic(ctx);
}

/// Each pass of the root window, from eframe's `App::ui`, before the app's UI: hands the runtime the root's native
/// window (`window`, eframe's `Frame`) where the runtime drives it (Windows), and fits the root window to its monitor
/// once the monitor is known. Native only: in the browser the page owns the canvas's size and there is no native
/// window.
#[cfg(not(target_arch = "wasm32"))]
pub fn before_ui(ctx: &Context, window: &impl raw_window_handle::HasWindowHandle) {
    // A windowless root has no native window to route or fit.
    if windows::windowless_root(ctx) {
        return;
    }
    #[cfg(windows)]
    windows::route_root(ctx, || craft_window::native::NativeWindow::of_handle(window));
    #[cfg(not(windows))]
    let _ = window;
    fit_once(ctx);
}

/// Whether the fit has run for this context.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Fitted(bool);

/// Runs [`fit_first`] from the first passes until its monitor is known, then never again for this context.
#[cfg(not(target_arch = "wasm32"))]
fn fit_once(ctx: &Context) {
    if memory::with::<Fitted, _>(ctx, |fitted| fitted.0) {
        return;
    }
    if fit_first(ctx) {
        memory::with::<Fitted, _>(ctx, |fitted| fitted.0 = true);
    }
}

/// Maximizes the root window, once its monitor is known, when it is larger than the monitor's usable area (Photoshop
/// opens maximized on a small display). Never on macOS, which keeps new windows inside the screen's visible frame
/// itself, and never for a window that is already maximized or in full screen. Returns whether the monitor was
/// known, which is when the fit has run.
#[cfg(not(target_arch = "wasm32"))]
fn fit_first(ctx: &Context) -> bool {
    use crate::runtime::windows::{WindowAction, WindowHost};
    use craft_host::target::{Os, WindowState};
    use craft_window::desktop::fits;
    use egui::ViewportId;
    let host = WindowHost::of(ctx);
    let monitor = ctx.input(|input| input.viewport().monitor_size);
    let (Some(facts), Some(monitor)) = (host.facts(ViewportId::ROOT), monitor) else { return false };
    let outer = facts.outer.unwrap_or(facts.inner);
    if windows::os_of(ctx) != Os::Mac
        && facts.state == WindowState::Normal
        && monitor.is_finite()
        && outer.is_finite()
        && !fits(outer.size(), monitor)
    {
        host.act(ViewportId::ROOT, WindowAction::SetMaximized(true));
    }
    true
}

/// `system`'s services, with the root window's distinct monitors listed through `cc`'s winit window, again once
/// [`RELIST_AFTER`](craft_window::system::RELIST_AFTER) has passed. On Windows each monitor carries the work area the
/// taskbar leaves free; on macOS no monitor is listed while the displays have different scales (see
/// [`ListingWindows`](craft_window::system::ListingWindows)).
///
/// `app::run` installs it over the app's own window system once the root window exists, so the placement the app saved
/// is validated against the displays that are there — when the window opens and whenever the display list changes — for
/// every app that passes a placement `Store`, with nothing for the app to call. While the root window exists the app's
/// own [`WindowSystem::monitors`](craft_window::system::WindowSystem::monitors) is not asked: the root window's listing is
/// the one the platform has. A creation context with no native root window — a windowless Wgpu app's — has no displays to
/// list, so it keeps the supplied system unchanged, monitors and all. An app that hosts the runtime from its own eframe
/// `App` calls [`listed_monitors`] instead.
#[cfg(all(feature = "app", not(target_arch = "wasm32")))]
pub fn with_listed_monitors(
    system: std::sync::Arc<dyn craft_window::system::WindowSystem>,
    cc: &eframe::CreationContext<'_>,
) -> std::sync::Arc<dyn craft_window::system::WindowSystem> {
    use std::sync::Arc;

    root_listing(system, cc.winit_window().map(Arc::downgrade))
}

/// The system the root's listing is installed over: `system` itself when there is no root window to list (a windowless
/// Wgpu app's creation context), which keeps the app's own monitors; otherwise the app's services with the root
/// window's monitors listed over them (#7294 review, dotCooCoo's reproduction).
#[cfg(all(feature = "app", not(target_arch = "wasm32")))]
fn root_listing(
    system: std::sync::Arc<dyn craft_window::system::WindowSystem>,
    window: Option<std::sync::Weak<winit::window::Window>>,
) -> std::sync::Arc<dyn craft_window::system::WindowSystem> {
    use craft_window::system::ListingWindows;
    use std::sync::Arc;

    let Some(window) = window else { return system };
    Arc::new(ListingWindows::over(system, move || {
        let window = window.upgrade()?;
        window_monitors(&window)
    }))
}

/// The root window's monitors as winit lists them, for the placement to adjust
/// ([`ListingWindows`](craft_window::system::ListingWindows) adds each display's work area and, on macOS, lists none
/// while the displays have different scales). `None` when a listing fails, as when a display went away while it was
/// listed. A window that is gone lists nothing.
#[cfg(all(feature = "app", not(target_arch = "wasm32")))]
pub(crate) fn window_monitors(window: &winit::window::Window) -> Option<Vec<craft_behavior::Monitor>> {
    use std::collections::BTreeSet;
    // Wayland may repeat an output handle; distinct handles can have the same name and size.
    let distinct = || -> Vec<_> { window.available_monitors().collect::<BTreeSet<_>>().into_iter().collect() };
    #[cfg(windows)]
    {
        let handles = distinct();
        // winit on Windows unwraps `GetMonitorInfo` for a monitor's name, position and size, which fails for a
        // display that went away while it was listed; `displays_px` reads them without panicking.
        use winit::platform::windows::MonitorHandleExtWindows;
        let displays = craft_window::system::displays_px()?;
        craft_window::system::monitors_of_displays(handles.into_iter().map(|handle| (handle.hmonitor(), handle.scale_factor() as f32)), &displays)
    }
    #[cfg(not(windows))]
    {
        use craft_behavior::{Monitor, MonitorKey};
        use std::panic::{AssertUnwindSafe, catch_unwind};
        // winit's X11 and macOS backends can panic when a display changes while it is listed.
        catch_unwind(AssertUnwindSafe(|| {
            distinct()
                .into_iter()
                .map(|handle| {
                    let position = handle.position();
                    let size = handle.size();
                    let size_px = [size.width, size.height];
                    Monitor::new(
                        MonitorKey::new(handle.name().unwrap_or_default(), size_px),
                        [position.x, position.y],
                        size_px,
                        handle.scale_factor() as f32,
                    )
                })
                .collect()
        }))
        .ok()
    }
}

/// An opt-in window system that lists the root window's distinct monitors through winit, for an app that hosts the
/// runtime from its own eframe `App` ([`ListingWindows`](craft_window::system::ListingWindows) itself is the same
/// listing over the platform's own services). `app::run` installs the same listing by itself
/// ([`with_listed_monitors`]).
#[cfg(all(feature = "app", not(target_arch = "wasm32")))]
pub fn listed_monitors(cc: &eframe::CreationContext<'_>) -> std::sync::Arc<dyn craft_window::system::WindowSystem> {
    with_listed_monitors(std::sync::Arc::new(craft_window::system::SystemWindows), cc)
}

#[cfg(all(test, feature = "app", not(target_arch = "wasm32")))]
mod tests {
    use super::root_listing;
    use craft_behavior::{Monitor, MonitorKey};
    use craft_window::system::{FakeSystem, WindowSystem};
    use std::sync::Arc;

    /// A windowless root has no displays to list: the app's own system, and its monitors, are kept as they are.
    #[test]
    fn a_windowless_root_keeps_the_apps_own_monitor_service() {
        let inner = Arc::new(FakeSystem::new());
        inner.set_monitors(vec![Monitor::new(MonitorKey::new("app", [1920, 1080]), [0, 0], [1920, 1080], 1.0)]);
        let system: Arc<dyn WindowSystem> = inner.clone();
        let installed = root_listing(Arc::clone(&system), None);
        assert!(Arc::ptr_eq(&installed, &system), "the supplied system is installed unchanged");
        assert_eq!(installed.monitors().len(), 1, "with the monitors the app supplied");
    }

    /// A root window means the platform's listing: the app's own monitors are replaced by what the root lists, and a
    /// window that is gone reports none. A dangling `Weak` stands in for that window here, so no winit window is needed.
    #[test]
    fn a_root_window_lists_the_platforms_monitors_over_the_apps() {
        let inner = Arc::new(FakeSystem::new());
        inner.set_monitors(vec![Monitor::new(MonitorKey::new("app", [1920, 1080]), [0, 0], [1920, 1080], 1.0)]);
        let system: Arc<dyn WindowSystem> = inner.clone();
        let installed = root_listing(Arc::clone(&system), Some(std::sync::Weak::new()));
        assert!(!Arc::ptr_eq(&installed, &system), "the root's listing is installed over the app's system");
        assert!(installed.monitors().is_empty(), "a window that is gone lists nothing, not the app's monitor");
    }
}
