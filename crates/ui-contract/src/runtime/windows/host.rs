//! WindowHost, the multi-window driver: window facts, monitors and the pointer of a drag across windows.

use super::hit::{CaptionRegions, HitSink, with_exclusive};
use super::native::{WindowAction, act};
use super::placement::{StandardRestart, placement_of, window_known};
use super::shell::{base_shell, shell_of, window_info};
use super::spec::frame_of;
use super::viewport::{applied_level, owners_below};
use super::{Record, keep_root_frame, shared};
use crate::runtime::egui::access::{AccessTree, Declared, NodeKey};
use crate::runtime::egui::injected::{self, InjectedPointer, Released};
use crate::runtime::egui::input_filter;
use crate::runtime::egui::screenshot::{ScreenshotFacts, ScreenshotSlot};
use crate::runtime::egui::{pass, screenshot, viewports};
use crate::runtime::frame::PerViewport;
use crate::runtime::{inputs, replay};
use craft_behavior::placement::Placement;
use craft_behavior::{Monitor, PointerButton};
use craft_host::target::{Caps, Os, Runtime, ShellInfo, WindowKind, WindowState};
use craft_keymap::{Chord, Key, Mods};
use craft_window::desktop::Desktop;
use craft_window::policy::{Decision, Frame, LayoutWatch};
use craft_window::system::HeldButtons;
use egui::{Context, Id, Pos2, Rect, Vec2, ViewportId};

/// What the OS tells about a window, in desktop points.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct WindowFacts {
    /// The inner rect.
    pub inner: Rect,
    /// The outer rect, where the platform tells.
    pub outer: Option<Rect>,
    /// Physical pixels per point of the monitor the window is on, without the interface zoom: the platform's report,
    /// else the scale of the monitor the window lies on. `None` for a window on no known monitor.
    pub scale: Option<f32>,
    /// The interface zoom that `inner` and `outer` are points at. A point of them is `scale * zoom` pixels. In the pass
    /// in which the zoom changes it is the zoom from before.
    pub zoom: f32,
    /// Normal, minimized, maximized or full screen.
    pub state: WindowState,
    /// Whether the window has OS focus.
    pub focused: bool,
}

/// A point on the desktop. Outside macOS a window's points are its physical pixels over its own scale, so windows on
/// displays of different density number the same place differently: the point carries the scale it is given in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DesktopPoint {
    at: Pos2,
    /// Shared desktop units per unit of `at`. `None` where it is not known, and for the system's own points: such a
    /// point is taken to be in the points of the window that reads it.
    scale: Option<f32>,
}

impl DesktopPoint {
    /// The point in the points of a window with the scale `to`.
    fn at_scale(self, to: Option<f32>) -> Pos2 {
        self.scale.zip(to).map_or(self.at, |(from, to)| self.at * (from / to))
    }
}

/// Where a window's content lies on the desktop, in the window's own points, as the window last reported it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WindowPlace {
    inner: Rect,
    /// Shared desktop units per point of the window ([`desktop_scale_of`]) with its interface zoom; `None` before the
    /// scale is known.
    scale: Option<f32>,
}

impl WindowPlace {
    /// `at` in the window as a point on the desktop.
    pub(crate) fn to_desktop(self, at: Pos2) -> DesktopPoint {
        DesktopPoint { at: self.inner.min + at.to_vec2(), scale: self.scale }
    }

    /// `point` in the window's coordinates, wherever it lies.
    pub(crate) fn local(self, point: DesktopPoint) -> Pos2 {
        Pos2::ZERO + (point.at_scale(self.scale) - self.inner.min)
    }

    /// `point` in the window's coordinates, when it lies inside the window.
    pub(crate) fn inside(self, point: DesktopPoint) -> Option<Pos2> {
        self.inner.contains(point.at_scale(self.scale)).then(|| self.local(point))
    }
}

/// A key equivalent the platform's menu took from the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyEquivalent {
    /// The press of `chord`. The platform delivers the key-up itself.
    Press(Chord),
    /// A press and its release of `chord`: a click that stands for the key, or a key equivalent whose key-up never
    /// reaches egui (AppKit took its key-down, and egui-winit passes on no key-up of a key-down it didn't deliver).
    /// A key-up of the key already in the input stands for the release.
    Tap(Chord),
    /// A [`KeyEquivalent::Tap`] whose press is the auto-repeat of the held key, so the key stage's repeat rules apply
    /// to it.
    Repeat(Chord),
    /// The platform's copy command: egui's copy event.
    Copy,
    /// The platform's cut command: egui's cut event.
    Cut,
}

/// The multi-window driver of one context.
#[derive(Clone)]
pub struct WindowHost {
    ctx: Context,
}

impl WindowHost {
    /// The window host of `ctx`.
    pub fn of(ctx: &Context) -> Self {
        WindowHost { ctx: ctx.clone() }
    }

    /// The viewport the running pass is for.
    pub fn current(&self) -> ViewportId {
        pass::current_viewport(&self.ctx)
    }

    /// The number of the root window's frame, which a child window's pass shares.
    #[doc(hidden)]
    pub fn root_frame(&self) -> u64 {
        pass::root_frame_nr(&self.ctx)
    }

    /// The shell as the running viewport sees it.
    pub fn shell(&self) -> ShellInfo {
        shell_of(&self.ctx, pass::current_viewport(&self.ctx))
    }

    /// Whether OS viewports can open: the capability is on and the integration does not embed them.
    pub fn viewports_available(&self) -> bool {
        base_shell(&self.ctx).caps.contains(Caps::VIEWPORTS) && viewports::available(&self.ctx)
    }

    /// Whether a viewport mount opened in the running viewport's pass shows in an OS window of its own, and not in
    /// its fallback layer: OS viewports are available and the running window is neither full screen nor, on Wayland,
    /// maximized.
    pub fn opens_windows(&self) -> bool {
        super::opens_over(&self.ctx, pass::current_viewport(&self.ctx))
    }

    /// Whether the platform reports where windows are on the desktop and moves them there; false on Wayland.
    pub fn positions_reported(&self) -> bool {
        base_shell(&self.ctx).window_positions()
    }

    /// Whether the running viewport's window is drawn; a minimized or covered window runs no UI pass, so this reads
    /// false only from the app's `logic`.
    pub fn visible(&self) -> bool {
        viewports::current(&self.ctx).visible
    }

    /// Whether a pass runs now, and how many the root window has ended. Any thread may ask, also while a pass runs: the
    /// control server tells a window that is busy from one that is not drawn by it.
    pub fn drawing(&self) -> crate::runtime::frame::Drawing {
        crate::runtime::frame::drawing(&self.ctx)
    }

    /// Runs and paints the next pass even while the window is hidden; holds for one frame. On macOS it also orders
    /// the app's windows to the front without activating the app, so the painted window is on screen while the
    /// focus stays with the app the user is in.
    pub fn paint_while_hidden(&self) {
        viewports::paint_while_hidden(&self.ctx, crate::runtime::egui::pass::current_viewport(&self.ctx));
        // Whether the windows came forward changes nothing here: the pass runs either way. The function does nothing
        // off macOS, as craft-window's other `mac` calls.
        let _ = craft_window::mac::order_front_without_activating();
    }

    /// Issues one screenshot of `viewport`: a fresh slot bounded to `max_image_bytes` for its one image, and a pass of
    /// the viewport even while its window is hidden. The bound covers the single retained image; the application
    /// reserves its aggregate budget before asking.
    pub fn screenshot(&self, viewport: ViewportId, max_image_bytes: usize) -> ScreenshotSlot {
        screenshot::issue(&self.ctx, viewport, max_image_bytes)
    }

    /// Whether `viewport`'s window is open this pass, measured or not.
    pub fn is_open(&self, viewport: ViewportId) -> bool {
        viewports::reported(&self.ctx).iter().any(|(id, _)| *id == viewport)
    }

    /// The number of the frame that the window whose viewport id has the value `viewport` is in, or runs next; `None`
    /// when it is not open. Only for a window that ran a pass.
    #[doc(hidden)]
    pub fn frame_of(&self, viewport: u64) -> Option<u64> {
        pass::live_viewports(&self.ctx).into_iter().find(|id| id.0.value() == viewport).map(|id| pass::frame_nr(&self.ctx, id))
    }

    /// What a screenshot of `viewport` measures this pass; `None` when the viewport is not running.
    pub fn screenshot_facts(&self, viewport: ViewportId) -> Option<ScreenshotFacts> {
        screenshot::facts(&self.ctx, viewport)
    }

    /// Queues a pointer move to `at` in `viewport` with `mods` held, delivered on a pass of its own; the modifiers stay
    /// held after it, and a button held by earlier injected input stays down, so the move drags. With `rest` (seconds)
    /// the input counts as processed only once the pointer has rested that long. As a window never reports a NaN or
    /// infinite pointer, a non-finite `at` here and in every `inject_*` below queues nothing; a release there releases
    /// where the injected pointer is.
    pub fn inject_move(&self, viewport: ViewportId, at: Pos2, mods: Mods, rest: f64) {
        injected::inject_move(&self.ctx, viewport, at, mods, rest);
    }

    /// Queues a move to `at`, then `count` presses and releases of `button` with `mods` held, one pass each. With
    /// `hold` the last press stays down until [`inject_release`](Self::inject_release). A button egui has no
    /// counterpart for queues nothing.
    pub fn inject_click(&self, viewport: ViewportId, at: Pos2, button: PointerButton, count: u32, mods: Mods, hold: bool) {
        injected::inject_click(&self.ctx, viewport, at, button, count, mods, hold);
    }

    /// Queues `key` pressed with `mods` held, as the platform reports them, and released unless `hold`.
    pub fn inject_key(&self, viewport: ViewportId, key: Key, mods: Mods, hold: bool) {
        injected::inject_key(&self.ctx, viewport, key, mods, hold);
    }

    /// Queues a move to `at`, then a wheel turn of `delta` in `unit` with `mods` held. A non-finite `delta` queues
    /// nothing.
    pub fn inject_wheel(&self, viewport: ViewportId, at: Pos2, delta: Vec2, unit: egui::MouseWheelUnit, mods: Mods) {
        // PLAN: `injected::inject_wheel` (injected.rs:477) takes `unit` after `delta` once shell-w1 writes it (sh.K4)
        injected::inject_wheel(&self.ctx, viewport, at, delta, unit, mods);
    }

    /// Turns AccessKit on, idempotent and off by default; from then the settled tree of every finished pass is kept
    /// per viewport (`access_tree`).
    pub fn keep_access_trees(&self) {
        self.ctx.enable_accesskit();
    }

    /// The access tree of `viewport`'s latest settled pass, a host fact of the window as its screenshot facts are;
    /// `None` while AccessKit is off or before the viewport has run.
    pub fn access_tree(&self, viewport: ViewportId) -> Option<std::sync::Arc<crate::runtime::egui::access::AccessTree>> {
        crate::runtime::egui::access::settled_tree(&self.ctx, viewport)
    }

    /// Queues the release of what `released` names, at `at` or where the injected pointer is: a button, a key,
    /// `Released::Files` (the held file hover ends with no drop) or `Released::All` (everything, the hover too).
    pub fn inject_release(&self, viewport: ViewportId, at: Option<Pos2>, released: Released) {
        injected::inject_release(&self.ctx, viewport, at, released);
    }

    /// The paths of the file hover `viewport` holds, as of its running pass (empty when none).
    pub fn injected_files(&self, viewport: ViewportId) -> Vec<std::path::PathBuf> {
        injected::injected_files(&self.ctx, viewport)
    }

    /// Queues one pointer step in `viewport` as a device would send it, one pass per event, with the pen's reading
    /// for a pen: its pass reads the reading in place of the tablet's.
    pub fn inject_pointer(&self, viewport: ViewportId, step: InjectedPointer) {
        injected::inject_pointer(&self.ctx, viewport, step);
    }

    /// Queues `key` held down in `viewport` with no key event, on a pass of its own: no shortcut or key stage sees it,
    /// only [`injected_holds`](Self::injected_holds), until [`inject_let_go`](Self::inject_let_go). It ends where
    /// injected input is dropped: a withdrawal, a window focus loss, a cancel, the end of the injection session.
    pub fn inject_hold(&self, viewport: ViewportId, key: Key) {
        injected::inject_hold(&self.ctx, viewport, key, true);
    }

    /// Queues the release of a key [`inject_hold`](Self::inject_hold) holds, on a pass of its own.
    pub fn inject_let_go(&self, viewport: ViewportId, key: Key) {
        injected::inject_hold(&self.ctx, viewport, key, false);
    }

    /// The keys [`inject_hold`](Self::inject_hold) holds in `viewport`, as of its running pass.
    pub fn injected_holds(&self, viewport: ViewportId) -> Vec<Key> {
        injected::holds(&self.ctx, viewport)
    }

    /// Holds Caps Lock on or off in place of the platform's state; `None` returns to the platform's.
    pub fn set_caps_lock(&self, on: Option<bool>) {
        injected::set_caps_lock(&self.ctx, on);
    }

    /// The Caps Lock state injected input holds, when it holds one.
    pub fn injected_caps_lock(&self) -> Option<bool> {
        injected::caps_lock(&self.ctx)
    }

    /// Whether the running pass's input carries injected input: what it triggers acts for an automation client.
    pub fn injected_pass(&self) -> bool {
        injected::in_pass(&self.ctx)
    }

    /// Adds `equivalent` to the next input of `viewport`: a key equivalent the platform's menu took from the window
    /// reaches the application as the key press the user made.
    pub fn key_equivalent(&self, viewport: ViewportId, equivalent: KeyEquivalent) {
        input_filter::add_key_equivalent(&self.ctx, viewport, equivalent);
    }

    /// Records whether the platform's menu of `viewport` is open. While it is, the window's next press or Escape is
    /// taken from the input once (it closes the menu); see [`take_menu_close`](Self::take_menu_close).
    pub fn menu_open(&self, viewport: ViewportId, open: bool) {
        input_filter::set_menu_open(&self.ctx, viewport, open);
    }

    /// True once after a press or Escape reached `viewport`'s input: the platform's menu is to close.
    pub fn take_menu_close(&self, viewport: ViewportId) -> bool {
        input_filter::take_menu_close(&self.ctx, viewport)
    }

    /// Queues `text` as typed text.
    pub fn inject_text(&self, viewport: ViewportId, text: &str) {
        injected::inject_text(&self.ctx, viewport, text);
    }

    /// Queues `event` as the platform's input method would deliver it (a preedit or a commit), behind earlier
    /// injected input.
    pub fn inject_ime(&self, viewport: ViewportId, event: egui::ImeEvent) {
        injected::inject_ime(&self.ctx, viewport, event);
    }

    /// Hovers the files over `at` and, with `drop`, drops them in the following injected step, through the same
    /// hovered and dropped file input a window's drag session fills. Without `drop` the hover is held: every pass of
    /// `viewport` reads the paths as hovered files until a drop, [`inject_release`](Self::inject_release) of
    /// `Released::Files` or `Released::All`, a focus loss or the end of injection. `drop` with no path drops the held
    /// hover; with nothing held, no path queues nothing.
    pub fn inject_files(&self, viewport: ViewportId, at: Option<Pos2>, paths: Vec<std::path::PathBuf>, drop: bool) {
        injected::inject_files(&self.ctx, viewport, at, paths, drop);
    }

    /// Queues one AccessKit action request (click, focus, context menu or scroll into view) on `node` as one injected
    /// step behind earlier injected input.
    pub fn inject_access(&self, viewport: ViewportId, node: NodeKey, action: Declared) {
        injected::inject_access(&self.ctx, viewport, node, action);
    }

    /// Turns AccessKit output on, so [`access_tree`](Self::access_tree) and
    /// [`access_tree_view`](Self::access_tree_view) have each viewport's settled tree from then on.
    pub fn keep_access_tree(&self) {
        crate::runtime::egui::access::keep_trees(&self.ctx);
    }

    /// [`access_tree`](Self::access_tree) as a tree to walk: `None` before the viewport's first pass or while
    /// AccessKit is off ([`keep_access_tree`](Self::keep_access_tree) turns it on).
    pub fn access_tree_view(&self, viewport: ViewportId) -> Option<AccessTree> {
        crate::runtime::egui::access::kept_tree(&self.ctx, viewport)
    }

    /// Changes the open root window's frame to `decision`'s and returns true: the window gets the commands
    /// [`policy::reframe`](craft_window::policy::reframe) gives, and [`frame`](Self::frame),
    /// [`desktop`](Self::desktop) and the root shell's chrome follow at once. A change of caption buttons alone sends
    /// no command, and the decision in force changes nothing. A change to or from the inset frame cannot reach an open
    /// window: it keeps the current decision and returns false. Call it when the app's decision changes (the user's
    /// title bar setting); between calls the caption layout follows the desktop.
    pub fn set_root_frame(&self, decision: Decision) -> bool {
        let (installed, desktop) = shared(&self.ctx, |shared| (shared.root_frame.clone(), shared.desktop.clone()));
        let current = installed.unwrap_or_else(|| frame_in(&self.ctx, ViewportId::ROOT));
        let Some(commands) = craft_window::policy::reframe(&current, &decision.frame) else { return false };
        if current == decision.frame && desktop.as_ref() == Some(&decision.desktop) {
            return true;
        }
        // The watch may read the desktop's settings, so it is built outside the lock.
        let layouts = LayoutWatch::new(&decision);
        shared(&self.ctx, |shared| keep_root_frame(shared, decision, layouts));
        for command in commands {
            viewports::command(&self.ctx, ViewportId::ROOT, command);
        }
        self.ctx.request_repaint_of(ViewportId::ROOT);
        true
    }

    /// macOS: makes the root window a see-through layer over the desktop (`true`) or an ordinary window again (`false`),
    /// for an app whose documents show in windows of their own while its bars and docks stay at the edges of the screen.
    ///
    /// While it is on, the root's `AppShell` paints no window background, so what no bar, dock or body paints shows the
    /// desktop, and a modal layer in the root dims nothing, except in an embedded shell, where it dims that shell; the
    /// root reports a native frame, with no room kept for frame buttons; [`act`](Self::act) refuses to move, resize,
    /// maximize or fill the screen with the root window or to set its smallest size, and a full-screen mode reaches it
    /// once this is off; and the placement store keeps the placement the root had as a window. Once this is off, the
    /// store records the root again when the OS reports it somewhere else than in the pass that turned this off, or in
    /// full screen. A root that had no placement as a window yet is recorded as soon as the OS reports it somewhere else
    /// than over the desktop. A new place reported in the pass that turns this off can be either: it is kept out while
    /// the root has a placement as a window, also from the size a restart from full screen gets, and recorded when it
    /// has none.
    ///
    /// The app takes the window out of full screen and waits until the OS reports that it left, then turns this on. It
    /// makes the OS window transparent and immovable, clears its frames to a transparent color
    /// (`eframe::App::clear_color`), places it over the screen and lets clicks through where nothing shows. It turns
    /// this off before the first frame at the window's own place, and then sends a smallest size it was refused. Other
    /// platforms, a browser on a Mac, and a root without a window of its own ignore this.
    pub fn set_root_over_desktop(&self, over: bool) {
        let shell = base_shell(&self.ctx);
        // A browser on a Mac has the same `Os`, and no OS window to place.
        let has_window = shell.runtime == Runtime::Native && !crate::runtime::egui::root::windowless(&self.ctx);
        let over = over && shell.os == Os::Mac && has_window;
        if !over && window_known(&self.ctx) {
            // The end hook has not seen this pass's report yet, which can be a new place over the desktop. It must not
            // replace the placement the root had as a window.
            super::follow_desktop_place(&self.ctx);
        }
        let changed = shared(&self.ctx, |shared| std::mem::replace(&mut shared.over_desktop, over) != over);
        if changed {
            // A window whose frame was native before has the same facts, so the memoized views that read this run by it.
            inputs::bump_in(&self.ctx, ViewportId::ROOT, inputs::Input::Shell);
            self.ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    /// Whether the running viewport is the root window and lies over the desktop
    /// ([`set_root_over_desktop`](Self::set_root_over_desktop)).
    pub fn over_desktop(&self) -> bool {
        replay::note_input(&self.ctx, inputs::Input::Shell);
        super::lies_over_desktop(&self.ctx, pass::current_viewport(&self.ctx))
    }

    /// Withdraws the stale injected input of `viewport` (the document or layout changed) at its next input hook: the
    /// requests aimed at a screen point and the node actions whose node is gone. Keys, text and input-method steps go to
    /// the focus current when they run, and the other node actions to their nodes. What is dropped counts as withdrawn
    /// ([`take_injected_withdrawn`](Self::take_injected_withdrawn)). Called from the raw input hook, so every
    /// request queued before the framework's input hook is judged with the rest.
    pub fn withdraw_injected(&self, viewport: ViewportId) {
        injected::withdraw(&self.ctx, viewport);
    }

    /// Drops every injected queue and step in flight, and the keys [`inject_hold`](Self::inject_hold) holds; true
    /// when anything was pending.
    pub fn cancel_injected(&self) -> bool {
        injected::cancel(&self.ctx)
    }

    /// Ends the injection session: the automation connection that fed it is gone. Drops every queue and step in
    /// flight, queues the release of every button, key and modifier injected input holds (they run on each
    /// viewport's next pass), and returns Caps Lock to the platform's state.
    pub fn end_injection(&self) {
        injected::end(&self.ctx);
    }

    /// Whether no injected step is queued or awaits its pass: the application may answer its waiters.
    pub fn injected_idle(&self) -> bool {
        injected::idle(&self.ctx)
    }

    /// [`injected_idle`](Self::injected_idle) asked at the end of a pass, after its UI ran: the step the running pass
    /// carried counts as run, unless egui runs the pass again. Outside a pass it is `injected_idle`.
    pub fn injected_idle_at_pass_end(&self) -> bool {
        injected::idle_at_pass_end(&self.ctx)
    }

    /// Whether an injected step was withdrawn since the last call.
    pub fn take_injected_withdrawn(&self) -> bool {
        injected::take_withdrawn(&self.ctx)
    }

    /// How a failure names the node of a node action ([`inject_access`](Self::inject_access)) withdrawn since the
    /// last call because its node is gone: its number and its name.
    pub fn take_injected_gone(&self) -> Option<String> {
        injected::take_gone(&self.ctx)
    }

    /// Asks for one pass of `viewport` after `seconds`; a negative time means now, a non-finite one asks for
    /// nothing. An idle window draws no frames, so a timer that must fire asks for its own. Any thread may call it:
    /// outside a pass of this context (the control server's and agent link's threads) it only asks egui, since the
    /// pass state that records a pass's wake belongs to the thread running the pass.
    pub fn repaint_in(&self, viewport: ViewportId, seconds: f64) {
        if !seconds.is_finite() {
            return;
        }
        if crate::runtime::pass_state::in_pass_here(&self.ctx) {
            crate::runtime::egui::repaint::request_after(&self.ctx, viewport, seconds);
        } else {
            self.ctx.request_repaint_after_for(std::time::Duration::from_secs_f64(seconds.max(0.0)), viewport);
        }
    }

    /// Sends `action` to `viewport`; see [`act`].
    pub fn act(&self, viewport: ViewportId, action: WindowAction) -> bool {
        act(&self.ctx, viewport, action)
    }

    /// The root's Standard placement before its current full-screen entry, available after the
    /// integration has called `Context::on_exit`. An app can use it in its final save to restart
    /// windowed. It is absent during ordinary saves or if the root had no observed Standard state.
    pub fn standard_for_graceful_restart(&self) -> Option<StandardRestart> {
        shared(&self.ctx, |shared| shared.standard_restart.for_graceful_restart())
    }

    /// The system pointer in desktop points, as the platform tells it or, failing that, as the window a drag
    /// started in saw it.
    pub fn desktop_pointer(&self) -> Option<Pos2> {
        shared(&self.ctx, |shared| shared.system_pointer.or(shared.source_pointer.map(|pointer| pointer.at)))
    }

    /// The main window's native handle (the Win32 `HWND` value, read through the safe `HasWindowHandle` API), `None` on
    /// other platforms and where no window is open. A driver dialog takes it as its owner.
    pub fn main_window_handle(&self) -> Option<std::num::NonZeroIsize> {
        // The root window's OS window comes from eframe's handle (`route_root`), read through `HasWindowHandle`.
        PerViewport::<Record>::with(&self.ctx, ViewportId::ROOT, |record| record.native.clone())?.raw_handle()
    }

    /// The Win32 HWND of the given viewport's window, for owning a native dialog. Returns
    /// `None` if the viewport has no native window handle.
    pub fn native_window_handle(&self, viewport: ViewportId) -> Option<std::num::NonZeroIsize> {
        if viewport == ViewportId::ROOT {
            return self.main_window_handle();
        }
        if !self.is_open(viewport) {
            return None;
        }
        super::native::native_of(&self.ctx, viewport)?.raw_handle()
    }

    /// Whether `viewport`'s window is maximized, read from the platform at the call. An action that maximizes or restores
    /// the window by its state reads this, and not [`shell`](Self::shell) or [`facts`](Self::facts): on macOS those hold
    /// the state the window was created with, or the last one the app set, whatever the user did to the window since.
    /// Where the platform does not tell, it is the state the window last reported. False in full screen.
    pub fn maximized_now(&self, viewport: ViewportId) -> bool {
        super::shell::maximized_now(&self.ctx, viewport)
    }

    /// `viewport`'s window facts, once it has reported its inner rect. A platform that tells no window positions
    /// (Wayland, the web) reports none, so this stays `None` there; [`focused`](Self::focused) reads the focus on
    /// every platform.
    pub fn facts(&self, viewport: ViewportId) -> Option<WindowFacts> {
        let facts = PerViewport::<Record>::with(&self.ctx, viewport, |record| record.facts)?;
        let info = window_info(&self.ctx, viewport, &base_shell(&self.ctx));
        Some(WindowFacts {
            inner: facts.inner?,
            outer: facts.outer,
            scale: scale_of(&self.ctx, &facts),
            zoom: facts.zoom.unwrap_or_else(|| self.ctx.zoom_factor()),
            state: info.state,
            focused: facts.focused,
        })
    }

    /// Whether `viewport`'s window has OS focus, as its last pass began. It needs no window position, unlike
    /// [`facts`](Self::facts). Where the platform does not tell the window's focus (the web), the focus of the pass's
    /// input stands for it. A window that has run no pass is not focused. A memoized view that read it runs again when
    /// the focus of the window the view is in changes, and not for another window's: read another window's focus outside
    /// the view and pass it in.
    pub fn focused(&self, viewport: ViewportId) -> bool {
        replay::note_input(&self.ctx, inputs::Input::Shell);
        PerViewport::<Record>::with_existing(&self.ctx, viewport, |record| record.focused_as_pass_began).unwrap_or(false)
    }

    /// True while some open app window reports [`WindowFacts::focused`]; a window that has not reported its facts yet
    /// counts as focused.
    pub fn any_focused(&self) -> bool {
        // The open windows come from the input: a record may not exist yet for a window that has run no pass.
        viewports::reported(&self.ctx).iter().any(|(viewport, _)| {
            PerViewport::<Record>::with_existing(&self.ctx, *viewport, |record| record.facts).flatten().is_none_or(|facts| facts.focused)
        })
    }

    /// The window that has the keys: the one the platform reports focused, else the main window. A key the platform
    /// takes from the windows (a native menu's key equivalent) belongs to it, or to the main window
    /// ([`key_equivalent_window`](Self::key_equivalent_window)).
    pub fn key_window(&self) -> ViewportId {
        let key = viewports::key_window(&self.ctx);
        PerViewport::<Record>::with_existing(&self.ctx, key, |record| record.opener.filter(|_| record.lifted)).flatten().unwrap_or(key)
    }

    /// Whether a text field has the keys in [`key_window`](Self::key_window), as its last pass ended.
    pub fn typing(&self) -> bool {
        crate::runtime::focus::typing_in_field(&self.ctx, self.key_window())
    }

    /// The window a native menu's key equivalent goes to as a key press: the [`key_window`](Self::key_window), except
    /// a tool window ([`WindowSpec::tool`](super::WindowSpec::tool)) where no text field has the keys
    /// ([`typing`](Self::typing)). From such a tool window the press goes to the main window, as it does while the
    /// tool window's panel is docked there.
    pub fn key_equivalent_window(&self) -> ViewportId {
        let key = self.key_window();
        let tool = PerViewport::<Record>::with_existing(&self.ctx, key, |record| record.kind == Some(WindowKind::Tool)).unwrap_or(false);
        if tool && !self.typing() { ViewportId::ROOT } else { key }
    }

    /// `previous` (or a new record) updated to where `viewport`'s window is, recorded as an app window's saved
    /// placement is: where it last reported itself, or where the app last sent it. Its sizes and points are egui's, at
    /// the interface zoom, where the placement store keeps an app window's at zoom 1. A caller that places the window
    /// at this placement sends it nothing. `None` before the window has reported its rect and scale.
    #[doc(hidden)]
    pub fn placement(&self, viewport: ViewportId, previous: Option<Placement>) -> Option<Placement> {
        let facts = PerViewport::<Record>::with(&self.ctx, viewport, |record| record.facts)?;
        placement_of(&self.ctx, &super::viewport::at_known(&self.ctx, viewport, facts), previous)
    }

    /// The placement after the child's changed geometry is recorded, without overlaying commands queued earlier
    /// in this root frame. Unchanged report axes retain their known values. Used to merge app edits with new OS
    /// geometry before correcting commands already sent in this frame.
    #[doc(hidden)]
    pub fn observed_placement(&self, viewport: ViewportId, previous: Option<Placement>) -> Option<Placement> {
        let facts = PerViewport::<Record>::with(&self.ctx, viewport, |record| record.facts)?;
        placement_of(&self.ctx, &super::viewport::at_recorded(&self.ctx, viewport, facts, false), previous)
    }

    /// The connected monitors, in desktop pixels; none where the platform does not list them.
    /// [`Monitor::points_at`] gives one in the points of a window ([`WindowFacts::scale`]).
    pub fn monitors(&self) -> Vec<Monitor> {
        monitors(&self.ctx)
    }

    /// The monitor `viewport`'s window lies on: the one its top-left corner is on, at the window's own scale where the
    /// platform reports it outside macOS, else at each monitor's scale, the rule its scale ([`WindowFacts::scale`])
    /// falls back to. `None` before the window has reported its rect, or where the platform lists no monitor under the
    /// corner.
    pub fn monitor_of(&self, viewport: ViewportId) -> Option<Monitor> {
        let facts = PerViewport::<Record>::with(&self.ctx, viewport, |record| record.facts)?;
        monitor_of(&self.ctx, &facts)
    }

    /// The monitor of `monitors` that shows most of a window at `rect`, or the nearest one where none shows it. `rect`
    /// is in points at the interface zoom `zoom`, and `scale` is the window's, as [`WindowFacts`] gives them. On macOS,
    /// where the points of every window are the desktop's, each monitor is compared at its own scale.
    #[doc(hidden)]
    pub fn monitor_showing<'m>(&self, monitors: &'m [Monitor], rect: Rect, scale: f32, zoom: f32) -> Option<&'m Monitor> {
        monitor_showing(monitors, super::shell::os_of(&self.ctx) == Os::Mac, rect, (scale, zoom))
    }

    /// Places `viewport`'s outer rect at `outer`: its position, and the inner size that leaves the window's
    /// decoration as it is. `outer` is in points at the current interface zoom, also in the pass in which the zoom
    /// changes. A minimized window is restored first, and a placement below the window's smallest inner size lowers that
    /// size to the placed one, so the window takes the place it is given. False when a command could not go out.
    pub fn set_outer(&self, viewport: ViewportId, outer: Rect) -> bool {
        let facts = self.facts(viewport);
        // The facts are in points at the zoom they were recorded at, and the command goes out in points at the current one.
        let zoom = self.ctx.zoom_factor().max(f32::EPSILON);
        let decoration =
            facts.and_then(|facts| facts.outer.map(|current| (current.size() - facts.inner.size()) * (facts.zoom / zoom))).unwrap_or(Vec2::ZERO);
        let inner = (outer.size() - decoration).max(Vec2::ZERO);
        let mut sent = true;
        if facts.is_some_and(|facts| facts.state == WindowState::Minimized) {
            sent &= act(&self.ctx, viewport, WindowAction::Restore);
        }
        let least = PerViewport::<Record>::with(&self.ctx, viewport, |record| record.min_size);
        if let Some(least) = least.filter(|least| inner.x < least.x || inner.y < least.y) {
            sent &= act(&self.ctx, viewport, WindowAction::SetMinInnerSize(least.min(inner)));
        }
        sent &= act(&self.ctx, viewport, WindowAction::SetOuterPosition(outer.min));
        sent & act(&self.ctx, viewport, WindowAction::SetInnerSize(inner))
    }

    /// After `viewport`'s pass, sends its window to position `pos` and inner size `size`, within its size limits, where
    /// they differ from its known place with the latest position and size sent in this root frame. `None` skips that
    /// value. The host skips both while the window is minimized, maximized or full screen, or during a move gesture.
    /// Returns the clamped size even when no size command goes out, or `None` if `size` was omitted.
    #[doc(hidden)]
    pub fn keep_merged(&self, viewport: ViewportId, pos: Option<Pos2>, size: Option<Vec2>) -> Option<Vec2> {
        self.keep_merged_with_status(viewport, pos, size).1
    }

    /// Like [`Self::keep_merged`], returning whether all requested geometry was accepted alongside the clamped size.
    /// An unknown or held window returns false. A request for a supported value the window already has succeeds
    /// without a command. On a backend without window positions, a position request returns false and any requested
    /// size is handled independently.
    #[doc(hidden)]
    pub fn keep_merged_with_status(&self, viewport: ViewportId, pos: Option<Pos2>, size: Option<Vec2>) -> (bool, Option<Vec2>) {
        super::viewport::keep_merged(&self.ctx, viewport, pos, size)
    }

    /// The viewport of the container `id` while its window is open.
    pub fn viewport_of(&self, id: Id) -> Option<ViewportId> {
        let viewport = viewports::viewport_id(id);
        PerViewport::<Record>::with(&self.ctx, viewport, |record| record.kind.is_some()).then_some(viewport)
    }

    /// The shown window under the desktop point `at`: where windows overlap, the one at the highest level (a palette or
    /// another window that stays on top), else the focused one, else the one focused last, else the smallest. A window
    /// that [`WindowAction::Raise`] or a change of its level brought to the front counts as the focused one until a window
    /// takes the focus, and one sent behind the others comes last at its level until it takes the focus or the user
    /// presses or moves it. On Windows a palette comes to the front with the window that owns it and lies over it. On X11
    /// a document window marked as belonging to the main window ([`WindowSpec::owned`](super::WindowSpec::owned)) does
    /// the same. Of windows without the focus, one that opened, was shown again, took its level or was pressed since the
    /// others came to the front lies over them. While something the app drags can cross from one of its windows to another,
    /// the order the window system tells of them, where it tells one, counts in place of all this but the level. A root
    /// over the desktop ([`set_root_over_desktop`](Self::set_root_over_desktop)) comes after every other window, also where
    /// one of its bars shows: an app that drops on those asks its own shell first.
    pub fn viewport_at(&self, at: Pos2) -> Option<ViewportId> {
        self.viewports_at(at).first().copied()
    }

    /// The shown windows under the desktop point `at`, the topmost first (the order of [`Self::viewport_at`]). A
    /// minimized window, a window the app's state hides and a window waiting for its first pass are not listed, and
    /// neither is one that only shows a layer of another window above the palettes, nor one that passes the pointer to
    /// the windows behind it (a tooltip's). Where the sizes tell the order, a window that the window system keeps above
    /// its owner counts as no larger than that owner, which it lies over.
    pub fn viewports_at(&self, at: Pos2) -> Vec<ViewportId> {
        self.stacked_at(DesktopPoint { at, scale: None })
    }

    /// The shown windows under the point `at` of `viewport`'s window, the topmost first, as [`Self::viewports_at`]
    /// lists them. The point is found in each window at that window's own scale, so windows on displays of different
    /// density are listed where they lie. Empty while `viewport`'s window reports no place on the desktop (Wayland).
    pub fn viewports_under(&self, viewport: ViewportId, at: Pos2) -> Vec<ViewportId> {
        self.place(viewport).map(|place| self.stacked_at(place.to_desktop(at))).unwrap_or_default()
    }

    /// Whether the window reports a place on the desktop, which it does not on Wayland and the web, and is not the
    /// topmost window of the app that takes the pointer at its point `at`. That is so where another window of the app
    /// lies in front of it, at a point outside it, and while it is minimized, hidden or lets the pointer through.
    pub fn covered_at(&self, viewport: ViewportId, at: Pos2) -> bool {
        self.facts(viewport).is_some() && self.viewports_under(viewport, at).first() != Some(&viewport)
    }

    /// The frontmost shown window under `point`.
    pub(crate) fn front_at(&self, point: DesktopPoint) -> Option<ViewportId> {
        self.stacked_at(point).first().copied()
    }

    /// The pointer of a drag as the windows other than its source's know it, wherever it lies: the system's, else the
    /// source window's.
    pub(crate) fn drag_point(&self) -> Option<DesktopPoint> {
        system_point(&self.ctx).or_else(|| shared(&self.ctx, |shared| shared.source_pointer))
    }

    /// The app's windows that lie over `viewport`'s at `point`, for a running drag, the frontmost first
    /// ([`Self::viewports_at`]), title bar and frame included. While there is one, the desktop does not show `viewport`'s
    /// window there. The window the drag started in counts like any other.
    ///
    /// `moved`, the window the drag moves, which the drop looks through, does not count, and neither does a window opened
    /// from another (a popup or menu). A window the app opened with egui itself covers only the windows below its level or
    /// that own it, and is covered in the same way. A window that shows a layer of `viewport`'s above the palettes at
    /// `point` and takes the pointer shows `viewport`'s window there. The window of a popup or such a layer that closed
    /// stays listed until the next frame: until then the popup's counts like any other, and the layer's still shows
    /// `viewport`'s.
    pub(crate) fn covering_for_drag(&self, viewport: ViewportId, point: DesktopPoint, moved: Option<ViewportId>) -> Vec<ViewportId> {
        let shows_layer = |window: ViewportId| {
            PerViewport::<Record>::with_existing(&self.ctx, window, |record| {
                let shows = !record.is_hidden() && !record.awaiting_first_paint && !record.lets_pointer_through();
                shows && record.lifted && record.opener == Some(viewport)
            })
            .unwrap_or(false)
        };
        let lies_there = |window: ViewportId| self.place(window).is_some_and(|place| place.inside(point).is_some());
        let mut windows = viewports::reported(&self.ctx).into_iter().map(|(window, _)| window);
        if windows.any(|window| shows_layer(window) && lies_there(window) && !self.is_minimized_with_owner(window)) {
            return Vec::new();
        }
        // A window the app opened with egui itself has no known place among the others: only its level tells there.
        let known = |window: ViewportId| window == ViewportId::ROOT || super::mounted(&self.ctx, window);
        let lies_over = |window: ViewportId| {
            let ordered = known(window) && known(viewport);
            ordered || self.level(window) > self.level(viewport) || owners_below(&self.ctx, window).contains(&viewport)
        };
        let counts = |window: &ViewportId| {
            let opened_from = PerViewport::<Record>::with_existing(&self.ctx, *window, |record| record.opener).flatten();
            Some(*window) != moved && opened_from.is_none() && lies_over(*window)
        };
        self.stacked_at(point).into_iter().take_while(|window| *window != viewport).filter(counts).collect()
    }

    /// Whether `viewport`'s window shows at `point`, title bar and frame included, or would with no window over it.
    pub(crate) fn lies_at(&self, viewport: ViewportId, point: DesktopPoint) -> bool {
        self.stacked_at(point).contains(&viewport)
    }

    /// Whether `viewport`'s window is minimized, or a window it is kept above, which it is minimized with.
    fn is_minimized_with_owner(&self, viewport: ViewportId) -> bool {
        let minimized = |window: ViewportId| self.facts(window).is_some_and(|facts| facts.state == WindowState::Minimized);
        minimized(viewport) || owners_below(&self.ctx, viewport).into_iter().any(minimized)
    }

    /// Whether `viewport`'s window shows on the desktop and takes the pointer there. A window that is hidden, minimized or
    /// waits for its first paint does not, nor does one that passes the pointer to the windows behind it.
    pub(super) fn takes_pointer(&self, viewport: ViewportId) -> bool {
        let absent = PerViewport::<Record>::with_existing(&self.ctx, viewport, |record| {
            record.is_hidden() || record.awaiting_first_paint || record.hidden_by_app() || record.lets_pointer_through()
        });
        !absent.unwrap_or(false) && !self.is_minimized_with_owner(viewport)
    }

    /// The app's open windows from the one at the back to the one in front, as the app's own order has them, without those
    /// that only show a layer of another.
    pub(super) fn back_to_front(&self) -> Vec<ViewportId> {
        let lifted = |viewport: ViewportId| PerViewport::<Record>::with_existing(&self.ctx, viewport, |record| record.lifted) == Some(true);
        let open = viewports::reported(&self.ctx).into_iter().map(|(viewport, _)| viewport).filter(|viewport| !lifted(*viewport));
        let open: Vec<ViewportId> = open.filter(|viewport| self.facts(*viewport).is_some()).collect();
        let mut windows = self.front_to_back(&open);
        windows.reverse();
        windows
    }

    /// The level `viewport`'s window stands at, a higher number above a lower one: its own, or that of a window it is kept
    /// above where that is higher.
    fn level(&self, viewport: ViewportId) -> u8 {
        let own = |window: ViewportId| match applied_level(&self.ctx, window) {
            egui::WindowLevel::AlwaysOnBottom => 0,
            egui::WindowLevel::Normal => 1,
            egui::WindowLevel::AlwaysOnTop => 2,
        };
        owners_below(&self.ctx, viewport).into_iter().map(own).fold(own(viewport), u8::max)
    }

    /// The size of `viewport`'s window in units of the desktop the windows share, as their points may differ in size; `None`
    /// before it reported its place.
    pub(super) fn area(&self, viewport: ViewportId) -> Option<f32> {
        let facts = self.facts(viewport)?;
        let size = facts.outer.unwrap_or(facts.inner).size() * self.place(viewport).and_then(|place| place.scale).unwrap_or(1.0);
        Some(size.x * size.y)
    }

    /// The shown windows under `point`, the topmost first.
    fn stacked_at(&self, point: DesktopPoint) -> Vec<ViewportId> {
        let lifted = |viewport: ViewportId| PerViewport::<Record>::with_existing(&self.ctx, viewport, |record| record.lifted) == Some(true);
        let under: Vec<ViewportId> = viewports::reported(&self.ctx)
            .into_iter()
            .filter_map(|(viewport, _)| self.facts(viewport).map(|facts| (viewport, facts)))
            .filter(|(viewport, facts)| {
                let at = point.at_scale(self.place(*viewport).and_then(|place| place.scale));
                !lifted(*viewport) && self.takes_pointer(*viewport) && facts.outer.unwrap_or(facts.inner).contains(at)
            })
            .map(|(viewport, _)| viewport)
            .collect();
        self.front_to_back(&under)
    }

    /// `windows` in the order the desktop shows them, the one in front first: of two windows one always lies over the
    /// other. While the window system tells the order ([`Shared::told_order`](super::Shared::told_order)), that one counts
    /// at each level.
    fn front_to_back(&self, windows: &[ViewportId]) -> Vec<ViewportId> {
        let told = shared(&self.ctx, |shared| shared.told_order.clone()).unwrap_or_default();
        let (stacking, sunk, raised, had_focus) =
            shared(&self.ctx, |shared| (shared.stacking.clone(), shared.sunk.clone(), !shared.raised.is_empty(), shared.had_focus.clone()));
        // A window can take the focus in a pass of its own, before the root's next pass drops the raises.
        let took_focus = |viewport: &ViewportId| {
            let focused = PerViewport::<Record>::with_existing(&self.ctx, *viewport, |record| record.facts.is_some_and(|facts| facts.focus_reported));
            focused == Some(true) && had_focus.iter().all(|(held, _)| held != viewport)
        };
        let raised_last = raised && !viewports::reported(&self.ctx).iter().any(|(viewport, _)| took_focus(viewport));
        // A window the window system keeps above its owners lies over them, at the highest of their levels and with the
        // focus one of them has.
        let owners = |viewport: &ViewportId| owners_below(&self.ctx, *viewport);
        // A window raised since the focus last moved lies over the focused one: the stacking order alone tells.
        // One sent behind the others keeps the focus there.
        let sent_back = |viewport: &ViewportId| sunk.iter().position(|(window, _)| window == viewport);
        let focused = |viewport: &ViewportId| {
            let in_place = !raised_last && (sent_back(viewport).is_none() || took_focus(viewport));
            in_place && self.facts(*viewport).is_some_and(|facts| facts.focused)
        };
        let height = |viewport: &ViewportId| {
            let raised = stacking.iter().position(|stacked| stacked == viewport).map_or(0, |at| at + 1);
            // The last window sent back lies behind the ones sent there before it.
            let back = sent_back(viewport).map_or(0, |at| at + 1);
            let owners = owners(viewport);
            // A window at a higher level lies over the ones below it, whichever has the focus.
            let level = self.level(*viewport);
            if let Some(told) = told.iter().position(|stacked| stacked == viewport) {
                return (level, false, told + 1, std::cmp::Reverse(0));
            }
            (level, focused(viewport) || owners.iter().any(focused), raised, std::cmp::Reverse(back))
        };
        // A root over the desktop is see-through between its bars, so it gives way to every window there.
        let behind = |viewport: &ViewportId| super::lies_over_desktop(&self.ctx, *viewport);
        // The sizes order the windows that never came to the front. There a window counts as no larger than its owners, and
        // lies over one it ties with. Of two windows over one owner the smaller comes first.
        let size = |viewport: &ViewportId| {
            let (owners, own) = (owners(viewport), self.area(*viewport).unwrap_or_default());
            let areas = owners.iter().filter_map(|owner| self.area(*owner));
            (areas.fold(own, f32::min), owners.len(), own)
        };
        let mut placed: Vec<_> = windows.iter().map(|viewport| (*viewport, behind(viewport), height(viewport), size(viewport))).collect();
        placed.sort_by(|(_, a_behind, a_height, (a_least, a_depth, a_own)), (_, b_behind, b_height, (b_least, b_depth, b_own))| {
            let by_height = a_behind.cmp(b_behind).then_with(|| b_height.cmp(a_height));
            by_height.then_with(|| a_least.total_cmp(b_least)).then_with(|| b_depth.cmp(a_depth)).then_with(|| a_own.total_cmp(b_own))
        });
        placed.into_iter().map(|(viewport, ..)| viewport).collect()
    }

    /// Who draws the running viewport's frame, and the caption buttons it shows. An inset frame whose window was
    /// measured with the traffic lights at the right end says so ([`MacInset::lights_right`](craft_window::policy::MacInset)),
    /// and gives the lights' place in the interface's points at its current zoom.
    pub fn frame(&self) -> Frame {
        let viewport = pass::current_viewport(&self.ctx);
        replay::note_input(&self.ctx, inputs::Input::Shell);
        if super::lies_over_desktop(&self.ctx, viewport) {
            return Frame::Native;
        }

        let frame = match shared(&self.ctx, |shared| shared.root_frame.clone()) {
            Some(frame) if viewport == ViewportId::ROOT => frame,
            _ => frame_in(&self.ctx, viewport),
        };

        match frame {
            Frame::Inset(inset) => {
                // Inset controls follow the window edge even when the safe rect stays fixed
                replay::note_input(&self.ctx, inputs::Input::SafeRect);
                let measured = PerViewport::<Record>::with_existing(&self.ctx, viewport, |record| record.lights.lights_right()).unwrap_or(false);
                Frame::Inset(inset.with_lights_right(inset.lights_right || measured).at_zoom(self.ctx.zoom_factor()))
            }
            frame => frame,
        }
    }

    /// The room the macOS traffic lights take over the running viewport's content: `leading` wide at the end they sit
    /// at, twice their centre's distance from the top high. `None` for any other frame and in full screen, where the
    /// lights are not over the content.
    pub fn lights_room(&self) -> Option<Rect> {
        let Frame::Inset(inset) = self.frame() else { return None };
        if shell_of(&self.ctx, pass::current_viewport(&self.ctx)).window.state == WindowState::Fullscreen {
            return None;
        }
        let window = self.ctx.viewport_rect();
        let size = Vec2::new(inset.leading.min(window.width()), (2.0 * inset.centre_from_top).min(window.height()));
        let min = if inset.lights_right { Pos2::new(window.right() - size.x, window.top()) } else { window.min };
        Some(Rect::from_min_size(min, size))
    }

    /// The desktop the app's windows open on, as the installed frame decision detected it; `None` when the app
    /// installed no decision (an embedded shell, a trial). The caption buttons take the desktop's icon theme from it.
    pub fn desktop(&self) -> Option<Desktop> {
        shared(&self.ctx, |shared| shared.desktop.clone())
    }

    /// Where the exclusive parts of `viewport`'s window lay in its last complete pass: the caption buttons, the edge
    /// zones and the drag areas. `None` while the window declared none.
    pub fn caption_regions(&self, viewport: ViewportId) -> Option<CaptionRegions> {
        with_exclusive(&self.ctx, viewport, |exclusive| exclusive.done.clone())
    }

    /// The hit-test sink of `viewport`'s window, made on the first call. The platform layer calls it once it has put
    /// its window procedure in place and holds the sink there; from then on the platform answers that window's move,
    /// resize and caption hits. The window's move and resize parts still register, as the exclusive parts the sink
    /// reads, and a press on them starts no app move.
    pub fn install_hit_sink(&self, viewport: ViewportId) -> HitSink {
        PerViewport::<Record>::with(&self.ctx, viewport, |record| {
            let lifted = record.lifted;
            record.sink.get_or_insert_with(|| HitSink::linked(&self.ctx, viewport, lifted)).clone()
        })
    }

    /// The desktop pointer in the coordinates of `viewport`, when it lies inside that window.
    pub fn pointer_in(&self, viewport: ViewportId) -> Option<Pos2> {
        if self.has_system_pointer() {
            return self.system_pointer_in(viewport);
        }
        self.place(viewport)?.inside(shared(&self.ctx, |shared| shared.source_pointer)?)
    }

    /// Where `viewport`'s window lies on the desktop, as it last reported itself; `None` before it did, and where the
    /// platform tells no window position.
    pub(crate) fn place(&self, viewport: ViewportId) -> Option<WindowPlace> {
        let facts = PerViewport::<Record>::with(&self.ctx, viewport, |record| record.facts)?;
        let zoom = facts.zoom.unwrap_or_else(|| self.ctx.zoom_factor());
        let scale = shared_scale_of(&self.ctx, &facts).map(|scale| scale * zoom);
        Some(WindowPlace { inner: facts.inner?, scale })
    }

    /// The native pointer in this window's coordinates, using the window's scale when the system gave pixels.
    pub(crate) fn system_pointer_in(&self, viewport: ViewportId) -> Option<Pos2> {
        let at = match shared(&self.ctx, |shared| shared.system_pointer_pixels) {
            Some(pixels) => pixels / self.pixels_per_point_of(viewport)?.0,
            None => system_pointer(&self.ctx)?,
        };
        self.place(viewport)?.inside(DesktopPoint { at, scale: None })
    }

    /// The desktop pixels of one point of `viewport`'s window, and the interface zoom of its rects. The zoom comes
    /// from the window's facts, or the current interface zoom if the facts give none. `None` before the window reports
    /// its facts.
    pub(crate) fn pixels_per_point_of(&self, viewport: ViewportId) -> Option<(f32, f32)> {
        let facts = PerViewport::<Record>::with(&self.ctx, viewport, |record| record.facts)?;
        let zoom = facts.zoom.unwrap_or_else(|| self.ctx.zoom_factor());
        Some((desktop_scale_of(&self.ctx, &facts) * zoom, zoom))
    }

    /// The native pointer in the desktop coordinates of a window at the given scale and interface zoom, wherever
    /// the pointer is. Physical pixels are divided by `pixels_per_point`, and system points are divided by `zoom`.
    pub(crate) fn system_pointer_at(&self, pixels_per_point: f32, zoom: f32) -> Option<Pos2> {
        let (pixels, points, input_zoom) = shared(&self.ctx, |shared| (shared.system_pointer_pixels, shared.system_pointer, shared.input_zoom));
        match pixels {
            Some(pixels) => Some(pixels / pixels_per_point),
            None => points.map(|points| points * (input_zoom.unwrap_or_else(|| self.ctx.zoom_factor()) / zoom)),
        }
    }

    /// Whether the system reported the primary button up as the pass began.
    pub(crate) fn system_primary_up(&self) -> bool {
        shared(&self.ctx, |shared| shared.system_buttons.is_some_and(|held| !held.contains(HeldButtons::PRIMARY)))
    }

    /// Whether the system sampled the pointer, including when only its physical pixels are available.
    pub(crate) fn has_system_pointer(&self) -> bool {
        shared(&self.ctx, |shared| shared.system_pointer.is_some() || shared.system_pointer_pixels.is_some())
    }
}

/// The frame of `viewport`'s window as its chrome and the caption buttons it was opened with tell it, for a window
/// with no installed decision.
fn frame_in(ctx: &Context, viewport: ViewportId) -> Frame {
    let captions = PerViewport::<Record>::with(ctx, viewport, |record| record.captions.clone());
    frame_of(window_info(ctx, viewport, &base_shell(ctx)).chrome, captions)
}

/// The connected monitors in physical pixels; none where the platform does not list them.
pub(super) fn monitors(ctx: &Context) -> Vec<Monitor> {
    let system = shared(ctx, |shared| shared.system.clone());
    system.map(|system| system.monitors()).unwrap_or_default()
}

/// The monitor the top-left corner of a window with `facts` lies on. A window's rects are in its points at the
/// interface zoom they were recorded at ([`viewports::Facts::zoom`]), so the corner is first taken to points at zoom 1.
/// Outside macOS, when the platform reports the window's scale, the corner is on a monitor when its pixel position at
/// that scale is inside the monitor: the window's points are its physical pixels over its own scale. On macOS, or with
/// no scale reported, a corner is on a monitor when its pixel position at that monitor's scale is inside the monitor.
/// A monitor's right and bottom edges are outside it, so a corner on the seam of two monitors is on the one it starts.
/// At the window's own scale the corner is rounded to whole pixels first, since the window's points are whole pixels
/// divided by a fractional scale.
pub(super) fn monitor_of(ctx: &Context, facts: &viewports::Facts) -> Option<Monitor> {
    let corner = facts.outer.or(facts.inner)?.min * facts.zoom.unwrap_or_else(|| ctx.zoom_factor());
    let own = facts.native_scale.filter(|scale| scale.is_finite() && *scale > 0.0 && super::shell::os_of(ctx) != craft_host::target::Os::Mac);
    let inside = |rect: Rect, point: Pos2| rect.min.x <= point.x && point.x < rect.max.x && rect.min.y <= point.y && point.y < rect.max.y;
    let pixel = |monitor: &Monitor| own.map_or(corner * monitor.scale, |scale| (corner * scale).round());
    monitors(ctx).into_iter().find(|monitor| inside(monitor.rect_px(), pixel(monitor)))
}

/// The monitor of `monitors` that shows most of a window at `rect`, or the nearest one where none shows it. `rect` is in
/// points at the interface zoom `zoom` of a window with the scale `scale`. With `mac`, where the points of every window
/// are the desktop's, the window and the monitors are compared in those points, each monitor at its own scale.
pub(super) fn monitor_showing(monitors: &[Monitor], mac: bool, rect: Rect, (scale, zoom): (f32, f32)) -> Option<&Monitor> {
    let scaled = |by: f32| Rect::from_min_max(rect.min * by, rect.max * by);
    if mac {
        craft_behavior::placement::monitor_of_points(monitors, scaled(zoom))
    } else {
        craft_behavior::placement::monitor_of(monitors, scaled(scale * zoom))
    }
}

/// The scale of a window with `facts`: the platform's report, else the scale of its monitor ([`monitor_of`]).
pub(super) fn scale_of(ctx: &Context, facts: &viewports::Facts) -> Option<f32> {
    facts.native_scale.or_else(|| monitor_of(ctx, facts).map(|monitor| monitor.scale))
}

/// The factor that takes a window's rects from its points to the desktop space all the app's windows share. On macOS
/// a window's points are already the shared desktop points, whatever the backing scale of its display; elsewhere the
/// shared space is physical pixels, at the window's own scale.
pub(super) fn desktop_scale_of(ctx: &Context, facts: &viewports::Facts) -> f32 {
    shared_scale_of(ctx, facts).unwrap_or(1.0)
}

/// [`desktop_scale_of`], `None` where the window's scale is not known.
fn shared_scale_of(ctx: &Context, facts: &viewports::Facts) -> Option<f32> {
    if super::shell::os_of(ctx) == craft_host::target::Os::Mac { Some(1.0) } else { scale_of(ctx, facts) }
}

/// Records the pointer of the viewport a drag runs in, `local` in that viewport's coordinates, as a desktop
/// position: the fallback where the platform tells no system pointer. While the app moves that viewport's window the
/// move's own pointer counts ([`note_moved_pointer`]). `None` keeps the last position.
pub(crate) fn note_source_pointer(ctx: &Context, viewport: ViewportId, local: Option<Pos2>) {
    let moved = PerViewport::<Record>::with(ctx, viewport, |record| record.moved_pointer.or(record.let_go));
    let place = WindowHost::of(ctx).place(viewport);
    if let Some(desktop) = moved.or_else(|| place.zip(local).map(|(place, local)| place.to_desktop(local))) {
        shared(ctx, |shared| shared.source_pointer = Some(desktop));
    }
}

/// The system's pointer as the pass began, as a point on the desktop: its physical pixels where the system gives them
/// outside macOS, else its points. `None` where the platform does not tell it.
pub(crate) fn system_point(ctx: &Context) -> Option<DesktopPoint> {
    let (pixels, points) = shared(ctx, |shared| (shared.system_pointer_pixels, shared.system_pointer));
    let pixels = pixels.map(|at| DesktopPoint { at, scale: Some(1.0) });
    pixels.or_else(|| points.map(|at| DesktopPoint { at, scale: None }))
}

/// The system's pointer in desktop points as the pass began, `None` where the platform does not tell it. Unlike
/// [`WindowHost::desktop_pointer`] it never falls back to a drag's own pointer, so a window moved after it does not
/// feed its own place back into the move.
pub(crate) fn system_pointer(ctx: &Context) -> Option<Pos2> {
    shared(ctx, |shared| shared.system_pointer)
}

/// Whether the system reported the primary button down as the pass began; `false` where the platform does not tell.
pub(crate) fn system_primary_held(ctx: &Context) -> bool {
    shared(ctx, |shared| shared.system_buttons.is_some_and(|held| held.contains(HeldButtons::PRIMARY)))
}

/// Records the desktop pointer of a move the app runs of `viewport`'s window: the pressed point of the window where the
/// move last put it. `None` once the move ends.
pub(crate) fn note_moved_pointer(ctx: &Context, viewport: ViewportId, desktop: Option<Pos2>) {
    // The window may report another scale before the pointer moves again: the point keeps the one it was worked out at.
    let scale = WindowHost::of(ctx).place(viewport).and_then(|place| place.scale);
    PerViewport::<Record>::with(ctx, viewport, |record| record.moved_pointer = desktop.map(|at| DesktopPoint { at, scale }));
}

/// Records the system's pointer as the desktop pointer of a move the OS runs of `viewport`'s window. The window need not
/// lie under it: Windows can move only an outline until the release, and the pointer can go on before the OS takes the
/// move. Keeps the last position where the platform does not tell the pointer.
pub(crate) fn note_tracked_pointer(ctx: &Context, viewport: ViewportId) {
    if let Some(point) = system_point(ctx) {
        PerViewport::<Record>::with(ctx, viewport, |record| record.moved_pointer = Some(point));
    }
}

/// Records where the pointer let go of a move of `viewport`'s window, before the move's own pointer is forgotten: `moved`
/// in the window's coordinates, else the last position noted for the move. For a move the app steps itself `moved` is the
/// pass's last pointer move before the release: the release event repeats that place, and the window moved by a step since,
/// so mapped by where the window lies it is off by that step, however long the pointer rested. A move the Windows move loop
/// ran has none: the release event repeats the last pointer move before the loop, so the drop lands where the last pass of
/// the loop saw the pointer and showed the mark.
pub(crate) fn note_let_go(ctx: &Context, viewport: ViewportId, moved: Option<Pos2>) {
    let point = moved.and_then(|moved| Some(WindowHost::of(ctx).place(viewport)?.to_desktop(moved)));
    PerViewport::<Record>::with(ctx, viewport, |record| record.let_go = point.or(record.moved_pointer));
}

/// Takes what [`note_let_go`] recorded in this pass of `viewport`.
pub(crate) fn take_let_go(ctx: &Context, viewport: ViewportId) -> Option<DesktopPoint> {
    PerViewport::<Record>::with(ctx, viewport, |record| record.let_go.take())
}

/// Ends a tracked OS move of `viewport`'s window ([`Shared::tracked_move`](super::Shared::tracked_move)) when the
/// window's move gesture ends.
pub(crate) fn end_tracked_move(ctx: &Context, viewport: ViewportId) {
    shared(ctx, |shared| {
        if shared.tracked_move == Some(viewport) {
            shared.tracked_move = None;
        }
    });
}

/// Forgets the drag's pointer once the session ends.
pub(crate) fn clear_source_pointer(ctx: &Context) {
    shared(ctx, |shared| shared.source_pointer = None);
}
