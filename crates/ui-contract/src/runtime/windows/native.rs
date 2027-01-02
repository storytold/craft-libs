//! The OS window of a viewport: finding it, sending it window commands, routing its hit test and the OS move hand-off.

use super::hit::{HitSink, ResizeEdge, hit_sink_installed};
use super::host::scale_of;
#[cfg(doc)]
use super::logic;
use super::shell::{base_shell, maximized_now, os_of, window_info};
use super::spec::{Standing, WindowLevel};
use super::viewport::{applied_level, awaits_turn, owners_below};
use super::{HandOff, Record, SEARCH_EVERY, shared};
use crate::runtime::egui::{pass, repaint, viewports, window_fill};
use crate::runtime::frame::PerViewport;
use craft_host::target::{Caps, DoubleClick, Os, WindowState};
use craft_window::native::{Corners, NativeWindow, X11Search, X11Window};
use craft_window::policy::Frame;
use egui::{Context, Pos2, Rect, Vec2, ViewportId};
use std::sync::Arc;

fn set_fullscreen(ctx: &Context, viewport: ViewportId, on: bool) {
    if viewport == ViewportId::ROOT && !crate::runtime::egui::root::windowless(ctx) && !crate::runtime::measure::active(ctx) {
        super::placement::note_root_fullscreen_action(ctx, on);
    }
    viewports::command(ctx, viewport, egui::ViewportCommand::Fullscreen(on));
}

/// A window command `act` sends.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WindowAction {
    /// Closes the window; the root window's close goes through the close guard.
    Close,
    /// Minimizes.
    Minimize,
    /// Maximizes, or restores a maximized window.
    ToggleMaximize,
    /// Enters or leaves full screen.
    ToggleFullscreen,
    /// Enters full screen (`true`) or leaves it. Unlike [`WindowAction::ToggleMaximize`] it is not refused while the
    /// window is in full screen, so a sequence of actions can be sent in one pass.
    SetFullscreen(bool),
    /// Maximizes (`true`) or restores the window, whatever state it reports.
    SetMaximized(bool),
    /// Raises the window and gives it OS focus.
    Focus,
    /// Brings the window in front of the app's other windows without giving it focus, as the window holding an
    /// app-modal layer comes in front of the palettes the modal lowered. A window that stands above every window stays
    /// where it is among the others that do. So does a palette or popup window that is about to change its level with the
    /// app's focus: its place follows from that change.
    Raise,
    /// The OS starts moving the window with the pointer.
    StartMove,
    /// The OS starts resizing the window from `edge`.
    StartResize(ResizeEdge),
    /// Moves the window's outer top-left corner to a desktop position in points.
    SetOuterPosition(Pos2),
    /// Sizes the window's inner area in points; its outer top-left corner stays where it is known to be.
    SetInnerSize(Vec2),
    /// Restores a minimized window.
    Restore,
    /// Sets the smallest inner size the window can be given, in points.
    SetMinInnerSize(Vec2),
    /// Changes the window's level.
    SetLevel(WindowLevel),
    /// Changes the window's title.
    SetTitle(String),
    /// Sets the window's opacity, 1 being opaque (a dock window fades while its drag highlights a drop target).
    /// The platform applies it where it can: a layered window on Windows, `NSWindow.alphaValue` on macOS. The
    /// action returns whether the platform applied it.
    SetOpacity(f32),
}

/// What a double click on a window's free move band (its title bar, or the strip a modal leaves over it) asks of the
/// window in `frame`: an integrated or macOS inset frame follows the system setting `setting` (zoom, the default,
/// maximizes or restores; GNOME's setting comes from `craft_window::desktop::double_click`); a native frame is the
/// OS's. `maximized` is the window's state at the click ([`WindowHost::maximized_now`](super::WindowHost::maximized_now)).
pub fn double_click_action(frame: &Frame, setting: DoubleClick, maximized: bool) -> Option<WindowAction> {
    match (frame, setting) {
        (Frame::Native, _) => None,
        (Frame::Integrated(_) | Frame::Inset(_), DoubleClick::Zoom) => Some(WindowAction::SetMaximized(!maximized)),
        (Frame::Integrated(_) | Frame::Inset(_), DoubleClick::Minimize) => Some(WindowAction::Minimize),
        _ => None,
    }
}

/// Whether `action` changes where its window is or how large it is, or can: AppKit enlarges a window that is smaller
/// than a new smallest size. The app places a root window that lies over the desktop, so [`act`] refuses these for it.
fn places_window(action: &WindowAction) -> bool {
    matches!(
        action,
        WindowAction::ToggleMaximize
            | WindowAction::ToggleFullscreen
            | WindowAction::SetFullscreen(_)
            | WindowAction::SetMaximized(_)
            | WindowAction::StartMove
            | WindowAction::StartResize(_)
            | WindowAction::SetOuterPosition(_)
            | WindowAction::SetInnerSize(_)
            | WindowAction::SetMinInnerSize(_)
    )
}

/// Sends `action` to `viewport`. It is the only sender of window commands: it checks the capabilities and the
/// window's state; a root `Close` reaches the app's close decision and the platform quit in [`logic`]. Returns
/// whether a command went out.
pub fn act(ctx: &Context, viewport: ViewportId, action: WindowAction) -> bool {
    // A windowless root has no window: what is asked of it goes to the document that has the focus. A close is the
    // root's own, which ends the app.
    let viewport = if matches!(action, WindowAction::Close) { viewport } else { crate::runtime::egui::root::target(ctx, viewport) };
    if let WindowAction::SetOpacity(opacity) = action {
        return set_opacity(ctx, viewport, opacity);
    }
    if places_window(&action) && super::lies_over_desktop(ctx, viewport) {
        return false;
    }
    let base = base_shell(ctx);
    let commands = base.caps.contains(Caps::WINDOW_COMMANDS);
    let window = window_info(ctx, viewport, &base);
    let resizable = PerViewport::<Record>::with(ctx, viewport, |record| record.resizable != Some(false));
    let allowed = match action {
        WindowAction::Close => true,
        WindowAction::Focus => commands || base.caps.contains(Caps::VIEWPORTS),
        WindowAction::Minimize => commands && window.state != WindowState::Minimized,
        WindowAction::ToggleMaximize => commands && window.state != WindowState::Fullscreen,
        WindowAction::StartResize(_) => commands && resizable,
        WindowAction::ToggleFullscreen
        | WindowAction::SetFullscreen(_)
        | WindowAction::SetMaximized(_)
        | WindowAction::StartMove
        | WindowAction::SetOuterPosition(_)
        | WindowAction::SetInnerSize(_)
        | WindowAction::Restore
        | WindowAction::SetMinInnerSize(_)
        | WindowAction::SetLevel(_)
        | WindowAction::SetTitle(_)
        | WindowAction::Raise => commands,
        WindowAction::SetOpacity(_) => false,
    };
    if !allowed {
        return false;
    }
    match action {
        WindowAction::Close => viewports::close(ctx, viewport),
        WindowAction::Focus => viewports::raise(ctx, viewport),
        WindowAction::Raise => {
            // A window no mount opened and no `SetLevel` reached goes back to the level it has.
            let own = PerViewport::<Record>::with(ctx, viewport, |record| record.level);
            let level = own.map_or_else(|| applied_level(ctx, viewport), |level| standing(ctx, viewport, level).level);
            let before = applied_level(ctx, viewport);
            // A palette or popup that waits for its turn comes in front of the others, or goes behind them, as it takes
            // the new level. Sending that level now would put it out of order with its popups or its opener.
            if before != level && awaits_turn(ctx, viewport) {
                return true;
            }
            PerViewport::<Record>::with(ctx, viewport, |record| record.sent_level = Some(level));
            // On Windows a window that leaves the topmost level takes its owners out of it too.
            let on_top = |window: ViewportId| applied_level(ctx, window) == egui::WindowLevel::AlwaysOnTop;
            let leaves_alone = os_of(ctx) != Os::Windows || !owners_below(ctx, viewport).into_iter().any(on_top);
            let restacks = own.is_none() && level == egui::WindowLevel::AlwaysOnTop && leaves_alone;
            if restacks {
                viewports::restack(ctx, viewport, level);
                ctx.request_repaint_of(viewport);
            } else {
                viewports::raise_above(ctx, viewport, level);
            }
            // A topmost window that is not restacked keeps its place: it never leaves its level.
            if restacks || [before, level] != [egui::WindowLevel::AlwaysOnTop; 2] {
                super::note_came_forward(ctx, viewport);
                super::note_raised(ctx, viewport, level);
            }
        }
        WindowAction::Minimize => viewports::command(ctx, viewport, egui::ViewportCommand::Minimized(true)),
        WindowAction::ToggleMaximize => viewports::command(ctx, viewport, egui::ViewportCommand::Maximized(!maximized_now(ctx, viewport))),
        WindowAction::ToggleFullscreen => set_fullscreen(ctx, viewport, window.state != WindowState::Fullscreen),
        WindowAction::SetFullscreen(on) => set_fullscreen(ctx, viewport, on),
        WindowAction::SetMaximized(on) => viewports::command(ctx, viewport, egui::ViewportCommand::Maximized(on)),
        WindowAction::StartMove => {
            viewports::command(ctx, viewport, egui::ViewportCommand::StartDrag);
            hand_off(ctx, viewport);
            if base.caps.contains(Caps::OS_MOVES_TRACKED) {
                shared(ctx, |shared| shared.tracked_move = Some(viewport));
            }
        }
        WindowAction::StartResize(edge) => {
            viewports::command(ctx, viewport, egui::ViewportCommand::BeginResize(viewports::resize_direction(edge)));
            hand_off(ctx, viewport);
        }
        WindowAction::SetOuterPosition(pos) => {
            viewports::command(ctx, viewport, egui::ViewportCommand::OuterPosition(pos));
            PerViewport::<Record>::with(ctx, viewport, |record| {
                record.known = record.known.map(|known| Rect::from_min_size(pos, known.size()));
                record.queued_place.0 = Some(pos);
                record.commanded_outer = Some(pos);
            });
        }
        WindowAction::SetInnerSize(size) => {
            viewports::command(ctx, viewport, egui::ViewportCommand::InnerSize(size));
            let pos = PerViewport::<Record>::with(ctx, viewport, |record| {
                record.known = record.known.map(|known| Rect::from_min_size(known.min, size));
                record.queued_place.1 = Some(size);
                record.queued_place.0.or(record.commanded_outer).or_else(|| record.known.filter(|_| record.seen_outer).map(|known| known.min))
            });
            // AppKit keeps a window's bottom-left corner when its size changes (`setContentSize`), so a new height
            // moves its top edge: the window goes back to the top-left corner its caller knows it at, which a position
            // sent before the size has already set. An inner rect alone cannot tell where to put the outer corner.
            if base.os == Os::Mac
                && let Some(pos) = pos
            {
                viewports::command(ctx, viewport, egui::ViewportCommand::OuterPosition(pos));
                PerViewport::<Record>::with(ctx, viewport, |record| record.queued_place.0 = Some(pos));
            }
        }
        WindowAction::Restore => viewports::command(ctx, viewport, egui::ViewportCommand::Minimized(false)),
        WindowAction::SetMinInnerSize(size) => viewports::command(ctx, viewport, egui::ViewportCommand::MinInnerSize(size)),
        WindowAction::SetLevel(level) => {
            // A window opened by `show_viewport` gets its level with the next build of its viewport; any other (the
            // root) is told now.
            let opened = PerViewport::<Record>::with(ctx, viewport, |record| {
                record.level = Some(level);
                record.kind.is_some()
            });
            if opened {
                ctx.request_repaint_of(viewport);
            } else {
                let level = standing(ctx, viewport, level).level;
                let before = applied_level(ctx, viewport);
                PerViewport::<Record>::with(ctx, viewport, |record| {
                    record.level_before_set.get_or_insert(before);
                    record.sent_level = Some(level);
                });
                viewports::command(ctx, viewport, egui::ViewportCommand::WindowLevel(level));
                super::note_levels(ctx, viewport, before, &[level]);
            }
        }
        WindowAction::SetTitle(title) => {
            // X11 rejects a title holding a NUL, so the host drops it before the compare: a title that differs only by
            // NULs is the one already sent.
            let title: String = title.chars().filter(|c| *c != '\0').collect();
            let before = PerViewport::<Record>::with(ctx, viewport, |record| record.told_title.replace(title.clone()));
            if before.as_ref() != Some(&title) {
                viewports::command(ctx, viewport, egui::ViewportCommand::Title(title));
            }
        }
        WindowAction::SetOpacity(_) => {}
    }
    true
}

/// The level `viewport`'s window was opened with or last set to.
fn level_of(ctx: &Context, viewport: ViewportId) -> WindowLevel {
    PerViewport::<Record>::with(ctx, viewport, |record| record.level.unwrap_or_default())
}

/// Whether `viewport`'s window stands above every ordinary window in the app's current state.
pub(super) fn stands_on_top(ctx: &Context, viewport: ViewportId) -> bool {
    standing(ctx, viewport, level_of(ctx, viewport)).level == egui::WindowLevel::AlwaysOnTop
}

/// How `viewport`'s window at `level` stands given its OS ownership and the app's current state.
fn standing(ctx: &Context, viewport: ViewportId, level: WindowLevel) -> Standing {
    let os = os_of(ctx);
    let app = shared(ctx, |shared| shared.app);
    let at_owner_level = PerViewport::<Record>::with(ctx, viewport, |record| record.stands_at_owner_level(os, app.away));
    level.standing(app.modal_lowers(ctx, viewport), app, os, at_owner_level)
}

/// Puts the window of the lifted or popup layer `viewport` in front of the others at `level`, its own level, without giving
/// it the focus. On macOS, where a window that leaves a level and comes back to it keeps its place, AppKit does it: at
/// once, before the commands of this frame, so a window that one of them gives the focus comes in front of it. AppKit finds
/// the window by its title, which is the layer's own and never changes.
pub(super) fn restack(ctx: &Context, viewport: ViewportId, level: egui::WindowLevel) {
    if os_of(ctx) != Os::Mac {
        viewports::restack(ctx, viewport, level);
        return;
    }
    if !crate::runtime::measure::effect(ctx, "windows::restack") {
        return;
    }
    #[cfg(feature = "testing")]
    shared(ctx, |shared| shared.fronted.push(viewport));
    let title = PerViewport::<Record>::with(ctx, viewport, |record| record.title.clone());
    if let Some(window) = title.and_then(|title| NativeWindow::titled(&title, None)) {
        window.order_front();
    }
}

/// Applies `opacity` to the OS window. A faded window is told again in every pass, because the window system's own
/// style changes can drop the layered style; an opaque one only when it was faded. On Windows the system's move loop
/// (`SC_MOVE`, [`Shared::tracked_move`](super::Shared::tracked_move)) drops mouse capture and aborts the move if
/// `WS_EX_LAYERED` changes on the window it moves, so an opacity change waits while the OS moves it. Returns whether
/// the platform applied it now.
fn set_opacity(ctx: &Context, viewport: ViewportId, opacity: f32) -> bool {
    let opacity = opacity.clamp(0.0, 1.0);
    if os_of(ctx) == Os::Windows && shared(ctx, |shared| shared.tracked_move == Some(viewport)) {
        return false;
    }
    let (before, yields) = PerViewport::<Record>::with(ctx, viewport, |record| (record.opacity.replace(opacity), record.opacity_yields_to_popup));
    if before != Some(opacity) {
        #[cfg(feature = "testing")]
        shared(ctx, |shared| shared.sent.push((viewport, WindowAction::SetOpacity(opacity))));
    }
    let faded = yields || opacity < 1.0 || before.is_some_and(|before| before < 1.0);
    let effective_opacity = if yields { 0.0 } else { opacity };
    let applied = faded && native_of(ctx, viewport).is_some_and(|native| native.set_opacity(effective_opacity));
    applied && effective_opacity == opacity
}

/// Where the client area of the window with `facts` starts, in physical screen pixels. The facts' points are at the
/// interface zoom they were recorded at.
fn client_origin(ctx: &Context, facts: &viewports::Facts) -> Option<[i32; 2]> {
    let scale = scale_of(ctx, facts)? * facts.zoom.unwrap_or_else(|| ctx.zoom_factor());
    let origin = facts.inner?.min * scale;
    Some([origin.x.round() as i32, origin.y.round() as i32])
}

/// The OS window of `viewport`, found once its window exists: by its title among the thread's windows, when exactly
/// one starts at the reported client origin. A failed search repeats every `SEARCH_EVERY` passes. The root window's is
/// set by [`route_root`].
pub(super) fn native_of(ctx: &Context, viewport: ViewportId) -> Option<NativeWindow> {
    let pass = pass::pass_nr(ctx, viewport);
    let (known, title, searched, facts) =
        PerViewport::<Record>::with(ctx, viewport, |record| (record.native.clone(), record.title.clone(), record.searched, record.facts));
    if known.is_some() || searched.is_some_and(|last| pass < last + SEARCH_EVERY) {
        return known;
    }
    let (title, origin) = (title?, client_origin(ctx, &facts?)?);
    let found = NativeWindow::titled(&title, Some(origin));
    PerViewport::<Record>::with(ctx, viewport, |record| {
        record.searched = found.is_none().then_some(pass);
        record.native = found.clone();
    });
    found
}

/// The OS window of `viewport` that the system finds in its window order
/// ([`WindowSystem::window_order`](craft_window::system::WindowSystem::window_order)). On X11 the
/// root is found by its id ([`note_x11_root`]). The others there, and every window on macOS, are found by the title they
/// have now, which an app may change after the window opened. AppKit reports it; on X11 it is the one last given to the
/// window. Call it on Linux only where the app's windows are X11 windows.
pub(super) fn native_in_order(ctx: &Context, viewport: ViewportId) -> Option<NativeWindow> {
    #[cfg(feature = "testing")]
    if let Some(given) = PerViewport::<Record>::with(ctx, viewport, |record| record.in_order.clone()) {
        return Some(given);
    }
    match os_of(ctx) {
        Os::Mac => NativeWindow::titled(&viewports::title_of(ctx, viewport)?, None),
        Os::Linux if viewport == ViewportId::ROOT && shared(ctx, |shared| shared.x11_root.is_some()) => {
            shared(ctx, |shared| shared.x11_root)?.in_order()
        }
        Os::Linux => NativeWindow::on_x11(&PerViewport::<Record>::with(ctx, viewport, |record| record.told_title.clone())?),
        _ => native_of(ctx, viewport),
    }
}

/// Routes the Windows hit test of `viewport`'s window to its hit sink, once, when the OS window exists and the app
/// draws its frame. A platform without the routing leaves the sink uninstalled, so the app moves and resizes the
/// window itself.
pub(super) fn route_hit_test(ctx: &Context, viewport: ViewportId) {
    if hit_sink_installed(ctx, viewport) || PerViewport::<Record>::with(ctx, viewport, |record| record.moved_by_app) {
        return;
    }
    #[cfg(feature = "testing")]
    PerViewport::<Record>::with(ctx, viewport, |record| {
        record.first_route_while_hidden.get_or_insert(record.awaiting_first_paint);
    });
    let Some(native) = native_of(ctx, viewport) else { return };
    let sink = HitSink::linked(ctx, viewport, PerViewport::<Record>::with(ctx, viewport, |record| record.lifted));
    if native.route_hits(Arc::new(sink.clone())) {
        PerViewport::<Record>::with(ctx, viewport, |record| record.sink = Some(sink));
    }
}

/// Keeps `viewport`'s undecorated window borderless ([`NativeWindow::keep_borderless`]) once its OS window is found.
/// Runs in each of the window's own passes while the app draws its frame: winit gives the window its caption styles
/// back whenever it changes the window's flags.
pub(super) fn keep_borderless(ctx: &Context, viewport: ViewportId) {
    if let Some(native) = native_of(ctx, viewport) {
        native.keep_borderless(viewports::current(ctx).fullscreen);
    }
}

/// Fills the window's corners and asks Windows to match the frame's radius.
/// The border is square unless Windows accepts a rounded preference. Runs at the end of each window pass.
pub(super) fn fill_corners(ctx: &Context, viewport: ViewportId) {
    let Some(radius) = window_fill::fill_corners(ctx) else { return };
    let corners = Corners::of_radius(radius * ctx.zoom_factor());
    let accepted = PerViewport::<Record>::with(ctx, viewport, |record| record.rounded);
    let taken = accepted == Some(corners)
        || native_of(ctx, viewport).or_else(|| untitled(ctx, viewport)).is_some_and(|native| {
            let taken = native.round_corners(corners);
            if taken {
                PerViewport::<Record>::with(ctx, viewport, |record| record.rounded = Some(corners));
            }
            taken
        });
    if !taken || corners == Corners::Square {
        window_fill::square_border(ctx);
    }
}

/// The OS window of a popup without a title ([`show_popup`](super::viewport::show_popup)), by where it starts.
fn untitled(ctx: &Context, viewport: ViewportId) -> Option<NativeWindow> {
    let (title, facts) = PerViewport::<Record>::with(ctx, viewport, |record| (record.title.clone(), record.facts));
    title?.is_empty().then(|| NativeWindow::untitled_at(client_origin(ctx, &facts?)?)).flatten()
}

/// Gives the root window its OS window (`handle` finds it from eframe's window handle; it runs until the window is
/// known), and while the app draws the frame routes its hit test and keeps it borderless. Runs each pass: a frame that
/// becomes integrated later is routed then.
#[cfg(windows)]
#[doc(hidden)]
pub fn route_root(ctx: &Context, handle: impl FnOnce() -> Option<NativeWindow>) {
    if PerViewport::<Record>::with(ctx, ViewportId::ROOT, |record| record.native.is_none()) {
        let Some(native) = handle() else { return };
        PerViewport::<Record>::with(ctx, ViewportId::ROOT, |record| record.native = Some(native));
    }
    if matches!(shared(ctx, |shared| shared.root_frame.clone()), Some(Frame::Integrated(_))) {
        route_hit_test(ctx, ViewportId::ROOT);
        keep_borderless(ctx, ViewportId::ROOT);
    }
}

/// The root window on X11, or a window marked as belonging to another app window ([`own_on_x11`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OnX11 {
    /// A window of the X server.
    Server(X11Window),
    /// A window of a test without an X server, where each mark is taken.
    #[cfg(feature = "testing")]
    Scripted,
}

impl OnX11 {
    /// Marks the window [`X11Window::own_titled`] finds as belonging to this one, and returns it.
    fn own_titled(self, title: &str, client_origin: [i32; 2]) -> Option<Self> {
        match self {
            OnX11::Server(window) => window.own_titled(title, client_origin).map(OnX11::Server),
            #[cfg(feature = "testing")]
            OnX11::Scripted => Some(self),
        }
    }

    /// The window as the system finds it in its window order.
    fn in_order(self) -> Option<NativeWindow> {
        match self {
            OnX11::Server(window) => window.in_order(),
            #[cfg(feature = "testing")]
            OnX11::Scripted => None,
        }
    }

    /// Takes back the mark of [`Self::own_titled`].
    pub(super) fn disown(self) {
        match self {
            OnX11::Server(window) => window.disown(),
            #[cfg(feature = "testing")]
            OnX11::Scripted => {}
        }
    }
}

/// Keeps the root's X11 window, which `window` names: it owns the app's floating windows, and the window order finds the
/// root by its id. `window` runs until it is known.
#[doc(hidden)]
pub fn note_x11_root(ctx: &Context, window: impl FnOnce() -> Option<X11Window>) {
    if shared(ctx, |shared| shared.x11_root.is_none()) {
        let window = window().map(OnX11::Server);
        shared(ctx, |shared| shared.x11_root = window);
    }
}

/// Makes the root window one of X11 that every window takes as its owner, as [`note_x11_root`] does with an X server.
#[cfg(feature = "testing")]
pub(crate) fn script_x11_root(ctx: &Context) {
    shared(ctx, |shared| shared.x11_root = Some(OnX11::Scripted));
}

/// Finds the X11 owner already known to this app. A persistent popup can use a palette or another popup that was
/// marked in a preceding pass, keeping the ownership chain aligned with its actual openers.
pub(super) fn x11_opener(ctx: &Context, owner: ViewportId) -> Option<OnX11> {
    if owner == ViewportId::ROOT {
        shared(ctx, |shared| shared.x11_root)
    } else {
        PerViewport::<Record>::with_existing(ctx, owner, |record| record.x11_owned).flatten()
    }
}

/// Marks an eligible window as belonging to its X11 owner, where egui's owner does nothing. Finds the window by title
/// and place after it shows, and retries with a bounded backoff while the window manager has yet to list it.
pub(super) fn own_on_x11(ctx: &Context, viewport: ViewportId) {
    use craft_host::target::WindowKind;

    let now = pass::now(ctx);
    let target = PerViewport::<Record>::with(ctx, viewport, |record| {
        let owner = record.x11_owner?;
        let tool = record.kind == Some(WindowKind::Tool) && record.opener.is_none();
        let root_child = record.owner == Some(ViewportId::ROOT) && (record.kind == Some(WindowKind::Document) || tool || record.lifted);
        let persistent_popup = record.opener.is_some() && !record.lifted;
        let wanted = (root_child || persistent_popup) && record.x11_owned.is_none() && !record.hidden;
        record.title.clone().zip(record.facts).filter(|_| wanted).map(|(title, facts)| (owner, title, facts))
    });
    let Some((owner, title, facts)) = target else { return };
    let Some(origin) = client_origin(ctx, &facts) else { return };
    if !PerViewport::<Record>::with(ctx, viewport, |record| record.x11_search.is_due(&title, origin, now)) {
        return;
    }
    let owned = owner.own_titled(&title, origin);
    let wait = PerViewport::<Record>::with(ctx, viewport, |record| {
        record.x11_owned = owned;
        if owned.is_some() {
            record.x11_search = X11Search::default();
            // An owned window stands at another level.
            return 0.0;
        }
        record.x11_search.missed(title, origin, now)
    });
    repaint::request_after(ctx, ViewportId::ROOT, wait);
}

/// The OS took the press that started a move or resize of `viewport`'s window: [`input_hook`] ends it once the system
/// tells the button is up, or on the next input where it does not tell.
fn hand_off(ctx: &Context, viewport: ViewportId) {
    let pass = pass::pass_nr(ctx, viewport);
    PerViewport::<Record>::with(ctx, viewport, |record| record.handoff = Some(HandOff { pass, released: None }));
}
