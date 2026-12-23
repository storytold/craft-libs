//! WindowHost, the multi-window driver: window facts, monitors and the pointer of a drag across windows.

use super::hit::{CaptionRegions, HitSink, with_exclusive};
use super::native::{WindowAction, act};
use super::placement::{StandardRestart, placement_of};
use super::shell::{base_shell, shell_of, window_info};
use super::spec::frame_of;
use super::{Record, keep_root_frame, shared};
use crate::runtime::egui::access::{AccessTree, Declared, NodeKey};
use crate::runtime::egui::injected::{self, InjectedPointer, Released};
use crate::runtime::egui::input_filter;
use crate::runtime::egui::screenshot::{ScreenshotFacts, ScreenshotSlot};
use crate::runtime::egui::{pass, screenshot, viewports};
use crate::runtime::frame::PerViewport;
use craft_behavior::placement::Placement;
use craft_behavior::{Monitor, PointerButton};
use craft_host::target::{Caps, ShellInfo, WindowKind, WindowState};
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
    /// Physical pixels per point of the monitor the window is on: the platform's report, else the scale of the
    /// monitor the window lies on. `None` for a window on no known monitor.
    pub scale: Option<f32>,
    /// Normal, minimized, maximized or full screen.
    pub state: WindowState,
    /// Whether the window has OS focus.
    pub focused: bool,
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
        self.pointer_spot().map(|spot| spot.desktop)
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

    /// `viewport`'s window facts, once it has reported its inner rect.
    pub fn facts(&self, viewport: ViewportId) -> Option<WindowFacts> {
        let facts = PerViewport::<Record>::with(&self.ctx, viewport, |record| record.facts)?;
        let info = window_info(&self.ctx, viewport, &base_shell(&self.ctx));
        Some(WindowFacts { inner: facts.inner?, outer: facts.outer, scale: scale_of(&self.ctx, &facts), state: info.state, focused: facts.focused })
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

    /// Places `viewport`'s outer rect at `outer`: its position, and the inner size that leaves the window's
    /// decoration as it is. A minimized window is restored first, and a placement below the window's smallest inner
    /// size lowers that size to the placed one, so the window takes the place it is given. False when a command could
    /// not go out.
    pub fn set_outer(&self, viewport: ViewportId, outer: Rect) -> bool {
        let facts = self.facts(viewport);
        let decoration = facts.and_then(|facts| facts.outer.map(|current| current.size() - facts.inner.size())).unwrap_or(Vec2::ZERO);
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

    /// The shown window under the desktop point `at`: where windows overlap, the focused one, else the one focused
    /// last, else the smallest.
    pub fn viewport_at(&self, at: Pos2) -> Option<ViewportId> {
        self.viewports_at(at).first().copied()
    }

    /// The shown windows under the desktop point `at`, the topmost first (the order of [`Self::viewport_at`]). A
    /// minimized window, a window the app's state hides and a window waiting for its first pass are not listed, and
    /// neither is one that only shows a layer of another window above the palettes.
    pub fn viewports_at(&self, at: Pos2) -> Vec<ViewportId> {
        let stacking = shared(&self.ctx, |shared| shared.stacking.clone());
        let mut under: Vec<(ViewportId, WindowFacts)> = viewports::reported(&self.ctx)
            .into_iter()
            .filter(|(viewport, _)| {
                !PerViewport::<Record>::with_existing(&self.ctx, *viewport, |record| {
                    record.is_hidden() || record.awaiting_first_paint || record.lifted
                })
                .unwrap_or(false)
            })
            .filter_map(|(viewport, _)| self.facts(viewport).map(|facts| (viewport, facts)))
            .filter(|(_, facts)| facts.state != WindowState::Minimized && facts.outer.unwrap_or(facts.inner).contains(at))
            .collect();
        let area = |facts: &WindowFacts| {
            let rect = facts.outer.unwrap_or(facts.inner);
            rect.width() * rect.height()
        };
        let height = |viewport: &ViewportId| stacking.iter().position(|stacked| stacked == viewport).map_or(0, |at| at + 1);
        under.sort_by(|(a_id, a), (b_id, b)| b.focused.cmp(&a.focused).then(height(b_id).cmp(&height(a_id))).then(area(a).total_cmp(&area(b))));
        under.into_iter().map(|(viewport, _)| viewport).collect()
    }

    /// Who draws the running viewport's frame, and the caption buttons it shows. An inset frame whose window was
    /// measured with the traffic lights at the right end says so ([`MacInset::lights_right`](craft_window::policy::MacInset)).
    pub fn frame(&self) -> Frame {
        let viewport = pass::current_viewport(&self.ctx);
        let frame = match shared(&self.ctx, |shared| shared.root_frame.clone()) {
            Some(frame) if viewport == ViewportId::ROOT => frame,
            _ => frame_in(&self.ctx, viewport),
        };
        match frame {
            Frame::Inset(inset) if !inset.lights_right => {
                let right = PerViewport::<Record>::with_existing(&self.ctx, viewport, |record| record.lights.lights_right()).unwrap_or(false);
                Frame::Inset(inset.with_lights_right(right))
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
        let desktop = self.desktop_pointer()?;
        let inner = self.inner_on_desktop(viewport)?;
        inner.contains(desktop).then(|| Pos2::ZERO + (desktop - inner.min))
    }

    /// What a point of `from`'s window adds to land at the same desktop place in `to`'s window, by the inner rects
    /// the windows last reported, as [`Self::pointer_in`] maps the desktop pointer.
    pub(crate) fn offset_between(&self, from: ViewportId, to: ViewportId) -> Option<Vec2> {
        Some(self.inner_on_desktop(from)?.min - self.inner_on_desktop(to)?.min)
    }

    /// `at` in `viewport`'s window as a desktop point, by the inner rect the window last reported.
    pub(crate) fn to_desktop(&self, viewport: ViewportId, at: Pos2) -> Option<Pos2> {
        Some(self.inner_on_desktop(viewport)?.min + at.to_vec2())
    }

    /// The desktop point `desktop` in the coordinates of `viewport`'s window, when it lies inside that window, as
    /// [`Self::pointer_in`] maps the desktop pointer.
    pub(crate) fn desktop_in(&self, viewport: ViewportId, desktop: Pos2) -> Option<Pos2> {
        let inner = self.inner_on_desktop(viewport)?;
        inner.contains(desktop).then(|| Pos2::ZERO + (desktop - inner.min))
    }

    /// `spot` as a desktop point in the points of `viewport`'s window, the ones [`Self::desktop_in`] and
    /// [`Self::to_desktop`] work in: its place at the scale the window last reported. Where the place is unknown, the
    /// point is taken to be in those points already.
    pub(crate) fn desktop_for(&self, viewport: ViewportId, spot: Spot) -> Option<Pos2> {
        let Some(place) = spot.place else { return Some(spot.desktop) };
        let facts = PerViewport::<Record>::with(&self.ctx, viewport, |record| record.facts)?;
        Some(place / desktop_scale_of(&self.ctx, &facts))
    }

    /// Where the desktop pointer is ([`Self::desktop_pointer`]).
    pub(crate) fn pointer_spot(&self) -> Option<Spot> {
        self.system_spot().or_else(|| shared(&self.ctx, |shared| shared.source_pointer))
    }

    /// Where the system's pointer is, `None` where the platform does not tell it. The platform tells its place in
    /// physical pixels, or on macOS in the points all windows share; where it tells only points of an unknown scale, the
    /// place is unknown.
    pub(crate) fn system_spot(&self) -> Option<Spot> {
        let mac = super::shell::os_of(&self.ctx) == craft_host::target::Os::Mac;
        let zoom = self.ctx.zoom_factor();
        shared(&self.ctx, |shared| {
            let desktop = shared.system_pointer?;
            let pixels = shared.system_pointer_pixels.map(|pixels| pixels / shared.input_zoom.unwrap_or(zoom));
            Some(Spot { desktop, place: if mac { Some(desktop) } else { pixels } })
        })
    }

    /// Where `at` in `viewport`'s window is, by the inner rect and the scale the window last reported.
    pub(crate) fn spot_of(&self, viewport: ViewportId, at: Pos2) -> Option<Spot> {
        let desktop = self.to_desktop(viewport, at)?;
        Some(Spot { desktop, place: self.place_of(viewport, desktop) })
    }

    /// The place of the desktop point `desktop` in `viewport`'s points.
    fn place_of(&self, viewport: ViewportId, desktop: Pos2) -> Option<Pos2> {
        let facts = PerViewport::<Record>::with(&self.ctx, viewport, |record| record.facts)?;
        Some(desktop * desktop_scale_of(&self.ctx, &facts))
    }

    /// The place of `spot`; where it is unknown, the point is taken to be in `viewport`'s points.
    pub(crate) fn place_for(&self, viewport: ViewportId, spot: Spot) -> Option<Pos2> {
        spot.place.or_else(|| self.place_of(viewport, spot.desktop))
    }

    /// Whether `viewport`'s window holds the point `place` of the space all the app's windows share ([`Spot::place`]), by the rects the window last reported at its own scale: its content, and with `framed` also
    /// its title bar and frame, where it reported a finite outer rect.
    pub(crate) fn holds(&self, viewport: ViewportId, place: Pos2, framed: bool) -> bool {
        let Some(facts) = PerViewport::<Record>::with(&self.ctx, viewport, |record| record.facts) else { return false };
        let outer = facts.outer.filter(|outer| framed && outer.min.is_finite() && outer.max.is_finite());
        let rect = match (facts.inner, outer) {
            (Some(inner), Some(outer)) => Some(inner.union(outer)),
            (inner, outer) => inner.or(outer),
        };
        let scale = desktop_scale_of(&self.ctx, &facts);
        rect.is_some_and(|rect| Rect::from_min_max(rect.min * scale, rect.max * scale).contains(place))
    }

    /// The native pointer in this window's coordinates, using the window's scale when the system gave pixels.
    pub(crate) fn system_pointer_in(&self, viewport: ViewportId) -> Option<Pos2> {
        let desktop = match shared(&self.ctx, |shared| shared.system_pointer_pixels) {
            Some(pixels) => pixels / self.pixels_per_point_of(viewport)?.0,
            None => system_pointer(&self.ctx)?,
        };
        self.desktop_in(viewport, desktop)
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

    /// The inner rect of `viewport`'s window on the desktop, as the window last reported it.
    fn inner_on_desktop(&self, viewport: ViewportId) -> Option<Rect> {
        PerViewport::<Record>::with(&self.ctx, viewport, |record| record.facts.and_then(|facts| facts.inner))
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

/// A point of the desktop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spot {
    /// The point in desktop points, which outside macOS are points of the scale where it was measured: the source
    /// window's, that of the monitor under the system's pointer, or for a window the app moves the one the window had at
    /// the move's last step ([`note_moved_pointer`]).
    pub desktop: Pos2,
    /// The same point in the space all the app's windows share ([`desktop_scale_of`]): physical pixels over the interface
    /// zoom, on macOS desktop points. It tells where the point lies in and among windows of different scales, and stays
    /// right when the scale of the window it was measured in changes. `None` where the platform told points of an unknown
    /// scale.
    pub place: Option<Pos2>,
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

/// The scale of a window with `facts`: the platform's report, else the scale of its monitor ([`monitor_of`]).
pub(super) fn scale_of(ctx: &Context, facts: &viewports::Facts) -> Option<f32> {
    facts.native_scale.or_else(|| monitor_of(ctx, facts).map(|monitor| monitor.scale))
}

/// The factor that takes a window's rects from its points to the desktop space all the app's windows share. On macOS
/// a window's points are already the shared desktop points, whatever the backing scale of its display; elsewhere the
/// shared space is physical pixels, at the window's own scale.
pub(super) fn desktop_scale_of(ctx: &Context, facts: &viewports::Facts) -> f32 {
    if super::shell::os_of(ctx) == craft_host::target::Os::Mac { 1.0 } else { scale_of(ctx, facts).unwrap_or(1.0) }
}

/// Records the pointer of the viewport a drag runs in, `local` in that viewport's coordinates, as a desktop
/// position: the fallback where the platform tells no system pointer. While the app moves that viewport's window the
/// move's own pointer counts ([`note_moved_pointer`]). `None` keeps the last position.
pub(crate) fn note_source_pointer(ctx: &Context, viewport: ViewportId, local: Option<Pos2>) {
    let moved = PerViewport::<Record>::with(ctx, viewport, |record| record.moved_pointer.or(record.let_go));
    if let Some(spot) = moved.or_else(|| WindowHost::of(ctx).spot_of(viewport, local?)) {
        shared(ctx, |shared| shared.source_pointer = Some(spot));
    }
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
/// move last put it, in the window's points. `None` once the move ends. Its place is taken now, from the system where it
/// tells one: a window that reaches a monitor of another scale reports the new scale while the pointer rests.
pub(crate) fn note_moved_pointer(ctx: &Context, viewport: ViewportId, desktop: Option<Pos2>) {
    let host = WindowHost::of(ctx);
    let spot = desktop.map(|desktop| {
        let place = host.system_spot().and_then(|system| system.place).or_else(|| host.place_of(viewport, desktop));
        Spot { desktop, place }
    });
    PerViewport::<Record>::with(ctx, viewport, |record| record.moved_pointer = spot);
}

/// Records where the pointer let go of the move the app ran of `viewport`'s window, before the move's own pointer is
/// forgotten: the system's pointer, else `moved`, the pass's last pointer move in the window's coordinates, else the
/// move's last step. A release event repeats the place of the last pointer move in the window, and the window moved by a
/// step since, so mapped by where the window lies it is off by that step, however long the pointer rested.
pub(crate) fn note_let_go(ctx: &Context, viewport: ViewportId, moved: Option<Pos2>) {
    let host = WindowHost::of(ctx);
    let spot = host.system_spot().or_else(|| host.spot_of(viewport, moved?));
    PerViewport::<Record>::with(ctx, viewport, |record| record.let_go = spot.or(record.moved_pointer));
}

/// Takes what [`note_let_go`] recorded in this pass of `viewport`.
pub(crate) fn take_let_go(ctx: &Context, viewport: ViewportId) -> Option<Spot> {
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
