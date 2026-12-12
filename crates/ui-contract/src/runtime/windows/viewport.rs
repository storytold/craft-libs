//! Viewport mounts: opening a mount's OS viewport and its close requests.

use super::host::monitors;
use super::native::{WindowAction, act, keep_borderless, route_hit_test};
use super::placement::{content_room, record_placement, saved_placement};
use super::shell::{app_id, base_shell, os_of, refresh, shell_of};
use super::spec::{WindowLevel, WindowSpec, frame_of_spec};
use super::{Record, refuse_close_under_modal, shared};
use crate::runtime::egui::viewports;
use crate::runtime::frame::PerViewport;
use craft_behavior::placement::{Defaults, place};
use craft_host::target::{Backend, Os, WindowChrome, WindowKind};
use egui::{Context, Id, Pos2, Rect, Ui, Vec2, ViewportId};

/// What a viewport mount asks for.
pub(crate) struct ViewportOpen<'a> {
    /// The container's id.
    pub id: Id,
    /// The window title.
    pub title: &'a str,
    /// The size to open with when nothing is saved.
    pub size: Option<Vec2>,
    /// Who sizes the window once it opened.
    pub size_owner: SizeOwner,
    /// The key the placement is saved under.
    pub save: Option<&'a str>,
    /// How the window opens.
    pub spec: &'a WindowSpec,
    /// The smallest and largest inner size, from the container's overlay.
    pub limits: (Option<Vec2>, Option<Vec2>),
    /// The outer position in desktop points when nothing is saved, from the container's overlay.
    pub position: Option<Pos2>,
    /// Whether the user can resize the window, from the container's overlay.
    pub resizable: bool,
    /// Whether the app moves the window from its move band, from the container's overlay (`Overlay::moved_by_app`).
    pub moved_by_app: bool,
}

/// Who sizes a viewport mount's window once it opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SizeOwner {
    /// The caller keeps the window at its size: a placed window, or one the user cannot resize.
    Caller,
    /// The caller keeps the window at its content's size while it stands at the size last given; once the user
    /// resizes it, its size is the user's. Its content may be smaller than the least size a resize leaves.
    CallerUntilResized,
    /// The user: the caller sizes the window only to open it.
    User,
}

/// Opens the OS viewport of a mount and runs `body` once for each pass it gets: with the saved placement, the OS
/// close request turned into a request to the container, and the placement saved after the pass.
///
/// The window opens at the caller's place (saved, placed or measured). From then on the window has two writers, the
/// OS and the caller, and only one writes at a time: a caller's place goes out as a command only where it differs
/// from the place the window is known at ([`keep_placed`]), and the OS's moves and resizes become the known place
/// that the caller records. A caller that follows the window so never sends it its own place back a pass late.
/// [`SizeOwner`] tells which sizes go out.
pub(crate) fn show_viewport(ctx: &Context, open: &ViewportOpen<'_>, mut body: impl FnMut(&mut Ui)) {
    let viewport = viewports::viewport_id(open.id);
    shared(ctx, |shared| {
        if !shared.shown.contains(&viewport) {
            shared.shown.push(viewport);
        }
    });
    let opened = PerViewport::<Record>::with(ctx, viewport, |record| record.seen.is_some());
    let (size, pos, saved_maximized) =
        saved_geometry(ctx, open, opened).map_or((open.size, None, false), |(size, pos, maximized)| (Some(size), pos, maximized));
    let spec = open.spec;
    let user_moves_dialog = spec.kind == WindowKind::Dialog && open.position.is_none() && !open.moved_by_app;
    let pos = if user_moves_dialog && !opened && base_shell(ctx).window_positions() {
        // The owner's facts as its begin hook recorded them, with the zoom its rects were measured at.
        let owner_viewport = crate::runtime::egui::pass::current_viewport(ctx);
        let owner = PerViewport::<Record>::with(ctx, owner_viewport, |record| record.facts).unwrap_or_else(|| viewports::current(ctx));
        // The dialog's size is in points at the current interface zoom; the owner's rect and the display are taken there.
        let zoom = ctx.zoom_factor().max(f32::EPSILON);
        let to_current = owner.zoom.unwrap_or(zoom) / zoom;
        let owner_rect = owner.inner.or(owner.outer).map(|rect| Rect::from_min_max(rect.min * to_current, rect.max * to_current));
        let display = super::host::monitor_of(ctx, &owner).map(|monitor| monitor.points_at(monitor.scale * zoom));
        dialog_position(owner_rect, display, size, pos)
    } else {
        pos.or(open.position)
    };
    if opened {
        // A remembered position initializes a dialog once. Sending it back during an OS drag pins the window.
        keep_placed(ctx, viewport, pos.filter(|_| !user_moves_dialog), size.filter(|size| keeps_size(ctx, viewport, open.size_owner, *size)));
    }
    let min_size = least_size(ctx, viewport, open);
    let cancel_to = spec.hands_on_cancel.then(|| crate::runtime::egui::pass::current_viewport(ctx));
    let state = shared(ctx, |shared| shared.app);
    let os = os_of(ctx);
    let (chrome, captions) = frame_of_spec(ctx, spec);
    let tool_window = spec.kind == WindowKind::Tool && !spec.taskbar;
    let owner = crate::runtime::egui::pass::current_viewport(ctx);
    let (standing, window_state) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let recreated = tool_window_recreated(os, record.tool_window, tool_window);
        // A window saved maximized opens maximized, over the saved normal size it opens at, which it comes back to when
        // the user restores it. Only before it opens: an open window's state is the user's.
        let restored = (!opened && saved_maximized).then_some((true, false));
        let window_state = recreated_window_state(recreated, record.facts).or(restored);
        if recreated {
            record.native = None;
            record.sink = None;
            record.searched = None;
        }
        record.tool_window = Some(tool_window);
        record.owner = Some(owner);
        record.kind = Some(spec.kind);
        record.chrome = Some(chrome);
        record.captions = captions.clone();
        record.resizable = Some(open.resizable);
        record.min_size = min_size;
        record.moved_by_app = open.moved_by_app;
        record.cancel_to = cancel_to;
        record.awaiting_first_paint |= spec.shown_after_first_paint && record.facts.is_none();
        if record.title.as_deref() != Some(open.title) {
            record.title = Some(open.title.to_owned());
            // A routed window keeps its handle: the title the system shows changes after this pass.
            if record.sink.is_none() {
                record.native = None;
                record.searched = None;
            }
        }
        (record.level.get_or_insert(spec.level).standing(viewport, state, os), window_state)
    });
    if standing.lowered {
        shared(ctx, |shared| shared.lowered = true);
    }
    // A palette also yields to the root window's layers: hidden while an app-modal layer shows, or while a popup over
    // its window shows.
    let yields = yields_to_root_layers(ctx, viewport);
    let hidden = !standing.shown || yields;
    let app = app_id(ctx);
    let opens = viewports::Spec {
        title: open.title,
        // The builder carries the place only until the window opens: egui would send each change of it as a command.
        size: size.filter(|_| !opened),
        pos: pos.filter(|_| !opened),
        chrome,
        // A tool window has no OS caption buttons; its panel's title row carries a close action.
        os_buttons: !(spec.kind == WindowKind::Tool && captions.is_none() && chrome != WindowChrome::Native),
        min_size,
        // egui sends a limit only when it has one: an open window always carries its maximum, unbounded when the
        // caller has none, so a lifted maximum reaches the OS.
        max_size: open.limits.1.or(opened.then_some(Vec2::INFINITY)),
        level: standing.level,
        resizable: open.resizable,
        taskbar: spec.taskbar,
        // A tool window without a taskbar entry also stays out of Alt-Tab on Windows.
        tool_window,
        window_state,
        // The builder's visibility opens a window the app's state hides already hidden, and only opens it: egui would
        // send each later change of it as a command beside the one below.
        hidden: PerViewport::<Record>::with(ctx, viewport, |record| record.awaiting_first_paint || (hidden && record.facts.is_none())),
        active: spec.takes_focus,
        passes_pointer: spec.passes_pointer,
        transparent: spec.transparent,
        app_id: &app,
        x11_type: x11_window_type(spec.kind),
    };
    let ran = viewports::show_immediate(ctx, viewport, &opens, |ui| {
        let ctx = ui.ctx().clone();
        let facts = viewports::current(&ctx);
        refresh(&ctx, viewport, facts);
        note_seen(&ctx, viewport, &facts);
        if viewports::current(&ctx).close_requested && !refuse_close_under_modal(&ctx) {
            viewports::cancel_close(&ctx);
            shared(&ctx, |shared| {
                if !shared.close_requests.contains(&open.id) {
                    shared.close_requests.push(open.id);
                }
            });
        }
        body(ui);
        if chrome == WindowChrome::Integrated && os == Os::Windows {
            route_hit_test(&ctx, viewport);
            keep_borderless(&ctx, viewport);
        }
        if let Some(key) = open.save {
            record_placement(&ctx, viewport, key, &at_known(&ctx, viewport, viewports::current(&ctx)));
        }
    });
    if ran.is_none() {
        // The window did not open: it is not shown, and its container is asked to close, so the app neither waits for
        // it nor asks again every frame.
        log::warn!("window {:?} could not be opened", open.title);
        shared(ctx, |shared| {
            shared.shown.retain(|shown| *shown != viewport);
            // A windowless root ends with its last document window: a first one that never opened counts as shown. A
            // tool window, dialog or popup that never opened does not.
            if spec.kind == WindowKind::Document {
                shared.had_documents = true;
            }
            if !shared.close_requests.contains(&open.id) {
                shared.close_requests.push(open.id);
            }
        });
        return;
    }
    // A palette hidden again before its focus came back gives none back: the focus would restore the minimized main
    // window.
    if hidden {
        PerViewport::<Record>::with(ctx, viewport, |record| record.focus_back = None);
    } else {
        hand_focus_back(ctx, viewport);
    }
    // The window's pass read where it is now: a palette moved onto a popup or off it is decided again in the next frame.
    if yields_to_root_layers(ctx, viewport) != yields {
        ctx.request_repaint();
    }
    // A window opened hidden appears once its first pass ran; a window the app's state hides goes and comes back with
    // it. The builder's visibility only opens the window: egui sends no change of it once the window is open.
    let (reveal, changed) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let first = std::mem::take(&mut record.awaiting_first_paint);
        let changed = std::mem::replace(&mut record.hidden, hidden) != hidden;
        (first || changed, changed)
    });
    if hidden && changed {
        PerViewport::<Record>::with(ctx, viewport, |record| record.focus_back = None);
        viewports::set_visible(ctx, viewport, false);
    } else if !hidden && reveal {
        if changed {
            // The OS activates a window it shows again: the window that had the focus gets it back.
            let focused = viewports::reported(ctx).into_iter().find(|(id, facts)| *id != viewport && facts.focus_reported).map(|(id, _)| id);
            // A windowless root's focus goes to the document window that has it now, not to the one focused last when
            // the palette takes it.
            let to = crate::runtime::egui::root::target(ctx, focused.unwrap_or(owner));
            let due = crate::runtime::egui::pass::now(ctx) + super::FOCUS_HANDOFF_WAIT;
            PerViewport::<Record>::with(ctx, viewport, |record| record.focus_back = Some((to, due)));
        }
        viewports::set_visible(ctx, viewport, true);
    }
}

/// Gives the focus back to the window that had it when the app's state showed `viewport` again, once `viewport`
/// reports the focus within [`super::FOCUS_HANDOFF_WAIT`] of being shown. A third window that reports the focus first
/// ends the wait.
fn hand_focus_back(ctx: &Context, viewport: ViewportId) {
    if PerViewport::<Record>::with(ctx, viewport, |record| record.focus_back.is_none()) {
        return;
    }
    let now = crate::runtime::egui::pass::now(ctx);
    // A child window's own pass reads its facts before the root's listing of it catches up: its recorded facts win.
    let reported: Vec<(ViewportId, viewports::Facts)> = viewports::reported(ctx)
        .into_iter()
        .map(|(id, listed)| {
            let own = if id == ViewportId::ROOT { None } else { PerViewport::<Record>::with(ctx, id, |record| record.facts) };
            (id, own.unwrap_or(listed))
        })
        .collect();
    let back = PerViewport::<Record>::with(ctx, viewport, |record| {
        let (to, due) = record.focus_back?;
        let elsewhere = reported.iter().any(|(id, facts)| *id != viewport && *id != to && facts.focus_reported);
        if now > due || elsewhere {
            record.focus_back = None;
            return None;
        }
        let focused = record.facts.is_some_and(|facts| facts.focus_reported);
        focused.then(|| {
            record.focus_back = None;
            to
        })
    });
    // A window that closed gets no focus.
    let Some((to, facts)) = back.and_then(|to| reported.iter().find(|(id, _)| *id == to).copied()) else { return };
    // A child window whose own pass has not run in this frame may have been minimized since: it takes the focus back in
    // its own pass, which reads it now.
    let frame = crate::runtime::egui::pass::root_frame_nr(ctx);
    if to != ViewportId::ROOT && PerViewport::<Record>::with(ctx, to, |record| record.facts_frame) != Some(frame) {
        let due = now + super::FOCUS_HANDOFF_WAIT;
        shared(ctx, |shared| {
            shared.focus_return_pending.retain(|(window, _, _)| *window != to);
            shared.focus_return_pending.push((to, viewport, due));
        });
        crate::runtime::egui::repaint::request_of(ctx, to);
        return;
    }
    return_focus(ctx, to, viewport, &facts);
}

/// The pass of `viewport` runs with its current `facts`: a focus return decided before it ran ([`hand_focus_back`])
/// gives it the focus now.
pub(crate) fn take_pending_focus_return(ctx: &Context, viewport: ViewportId, facts: &viewports::Facts) {
    let now = crate::runtime::egui::pass::now(ctx);
    let pending = shared(ctx, |shared| {
        let at = shared.focus_return_pending.iter().position(|(to, _, _)| *to == viewport)?;
        Some(shared.focus_return_pending.remove(at))
    });
    if let Some((_, from, _)) = pending.filter(|(_, _, due)| now <= *due) {
        return_focus(ctx, viewport, from, facts);
    }
}

/// Gives the focus back to `to`, whose current facts are `facts`, from the palette `from`.
fn return_focus(ctx: &Context, to: ViewportId, from: ViewportId, facts: &viewports::Facts) {
    // A window minimized again gets no focus: the focus would restore it.
    if facts.minimized {
        return;
    }
    // A Wayland window asks for the user's attention instead of taking the focus: the focus is not given back there.
    if shell_of(ctx, to).backend == Backend::Wayland {
        return;
    }
    let now = crate::runtime::egui::pass::now(ctx);
    let viewport = from;
    if act(ctx, to, WindowAction::Focus) {
        // Until `to` reports the focus, no window may have it, and the app is not away: its palettes keep their level.
        let due = now + super::FOCUS_HANDOFF_WAIT;
        shared(ctx, |shared| {
            shared.focus_returning.retain(|(window, _, _)| *window != to);
            shared.focus_returning.push((to, viewport, due));
        });
    }
}

pub(crate) fn tool_window_recreated(os: Os, before: Option<bool>, after: bool) -> bool {
    os == Os::Windows && before.is_some_and(|before| before != after)
}

pub(crate) fn recreated_window_state(recreated: bool, facts: Option<viewports::Facts>) -> Option<(bool, bool)> {
    facts.filter(|_| recreated).map(|facts| (facts.maximized, facts.fullscreen))
}

/// Whether `viewport` is a palette window that the root window's layers hide ([`super::PalettesYield::hides`]), by its
/// outer rect in the desktop space the app's windows share, as its last pass saw it. A popup window opened from a palette hides with the palette.
fn yields_to_root_layers(ctx: &Context, viewport: ViewportId) -> bool {
    let (palette, opener, facts) =
        PerViewport::<Record>::with(ctx, viewport, |record| (record.level == Some(WindowLevel::Palette), record.opener, record.facts));
    if !palette {
        return false;
    }
    if opener.is_some_and(|opener| opener != viewport && yields_to_root_layers(ctx, opener)) {
        return true;
    }
    let at = facts.and_then(|facts| {
        let rect = facts.outer.or(facts.inner)?;
        let scale = super::host::desktop_scale_of(ctx, &facts);
        Some(Rect::from_min_max(rect.min * scale, rect.max * scale))
    });
    shared(ctx, |shared| shared.palettes_yield.hides(at))
}

/// What a layer shown in a popup window asks for ([`show_popup`]).
pub(crate) struct PopupOpen<'a> {
    /// The layer's id; the popup's viewport derives from it.
    pub id: Id,
    /// How the window opens: a [`WindowSpec::popup`].
    pub spec: &'a WindowSpec,
    /// The window's place in desktop points (outer top-left corner and inner size) when the layer's size is known
    /// before its pass; otherwise the caller places it after the pass ([`place_popup`]).
    pub rect: Option<Rect>,
}

/// Opens the popup window of a layer opened in the running viewport (its opener) and runs `body` in its pass. The
/// window is a viewport mount without a container: it opens at `open.rect` and follows it, and the opener gets the OS
/// focus back when it closes ([`close_popup`]). When a window that takes the focus opens, the app is not away while the
/// focus is on its way to it.
pub(crate) fn show_popup(ctx: &Context, open: &PopupOpen<'_>, body: impl FnMut(&mut Ui)) {
    let opener = crate::runtime::egui::pass::current_viewport(ctx);
    let viewport = viewports::viewport_id(open.id);
    let opening = PerViewport::<Record>::with(ctx, viewport, |record| record.opener.replace(opener).is_none());
    if opening && open.spec.takes_focus {
        let due = crate::runtime::egui::pass::now(ctx) + super::FOCUS_HANDOFF_WAIT;
        shared(ctx, |shared| {
            shared.focus_opening.retain(|(popup, _)| *popup != viewport);
            shared.focus_opening.push((viewport, due));
        });
    }
    let mount = ViewportOpen {
        id: open.id,
        title: "",
        size: open.rect.map(|rect| rect.size()),
        size_owner: SizeOwner::Caller,
        save: None,
        spec: open.spec,
        limits: (None, None),
        position: open.rect.map(|rect| rect.min),
        resizable: false,
        moved_by_app: false,
    };
    show_viewport(ctx, &mount, body);
}

/// Sends the popup window of layer `id` to `rect` (desktop points) where it is not there already: a layer whose size
/// its pass measured is placed once that pass ran.
pub(crate) fn place_popup(ctx: &Context, id: Id, rect: Rect) {
    let viewport = viewports::viewport_id(id);
    let known = PerViewport::<Record>::with(ctx, viewport, |record| record.known);
    if known.is_none_or(|known| differs(ctx, viewport, rect.min - known.min)) {
        act(ctx, viewport, WindowAction::SetOuterPosition(rect.min));
    }
    if known.is_none_or(|known| differs(ctx, viewport, rect.size() - known.size())) {
        act(ctx, viewport, WindowAction::SetInnerSize(rect.size()));
    }
    PerViewport::<Record>::with(ctx, viewport, |record| record.known = Some(rect));
}

/// The layer `id` is hidden: when it showed in a popup window that still has the OS focus, the window it was opened
/// from takes the focus back. Once per close; a layer that never showed in a popup does nothing.
pub(crate) fn close_popup(ctx: &Context, id: Id) {
    let viewport = viewports::viewport_id(id);
    shared(ctx, |shared| shared.focus_opening.retain(|(popup, _)| *popup != viewport));
    let closed = PerViewport::<Record>::with_existing(ctx, viewport, |record| {
        let focused = record.facts.is_some_and(|facts| facts.focus_reported);
        record.opener.take().filter(|_| focused)
    });
    if let Some(opener) = closed.flatten() {
        act(ctx, opener, WindowAction::Focus);
        let due = crate::runtime::egui::pass::now(ctx) + super::FOCUS_HANDOFF_WAIT;
        shared(ctx, |shared| shared.focus_handoff = Some(due));
    }
}

/// On first open put an unplaced dialog on its owner's display and keep its saved spot on that display.
pub(crate) fn dialog_position(owner: Option<Rect>, display: Option<Rect>, size: Option<Vec2>, saved: Option<Pos2>) -> Option<Pos2> {
    let (Some(owner), Some(size)) = (owner, size) else { return saved };
    if saved.is_some_and(|p| display.is_none_or(|screen| screen.contains(p + size * 0.5))) {
        return saved;
    }
    let at = owner.center() - size * 0.5;
    Some(display.map_or(at, |screen| at.clamp(screen.min, screen.min.max(screen.max - size))))
}

/// The X11 window type of a window of `kind`. A tiling window manager floats a utility or dialog window over the main
/// window and tiles a normal one beside it.
pub(crate) fn x11_window_type(kind: WindowKind) -> egui::X11WindowType {
    match kind {
        WindowKind::Tool => egui::X11WindowType::Utility,
        WindowKind::Dialog => egui::X11WindowType::Dialog,
        _ => egui::X11WindowType::Normal,
    }
}

/// The size a window of `kind` reopens at from its saved size `saved`: within the container's `limits`, and a tool
/// window no larger than its owner's inner size `owner` where that is known. A tiling window manager that tiled the
/// window records the tile's size.
pub(crate) fn restored_size(kind: WindowKind, saved: Vec2, limits: (Option<Vec2>, Option<Vec2>), owner: Option<Vec2>) -> Vec2 {
    let mut size = saved;
    if let Some(max) = limits.1 {
        size = size.min(max);
    }
    if kind == WindowKind::Tool
        && let Some(owner) = owner
    {
        size = size.min(owner);
    }
    if let Some(min) = limits.0 {
        size = size.max(min);
    }
    size
}

/// Fits saved geometry to the current display layout once, before the viewport opens: the normal size, the position,
/// and whether the window was maximized.
fn saved_geometry(ctx: &Context, open: &ViewportOpen<'_>, opened: bool) -> Option<(Vec2, Option<Pos2>, bool)> {
    let saved = saved_placement(ctx, open.save?)?.repaired()?;
    let positions = base_shell(ctx).window_positions();
    // The store keeps points at zoom 1; the window is opened and placed in points at the interface zoom.
    let zoom = ctx.zoom_factor();
    let placement = if opened {
        saved
    } else {
        // `place` works in the store's points, and the window's limits and its owner's size are in egui points.
        let min = open.limits.0.map_or([1.0; 2], |min| (min * zoom).into());
        let owner = viewports::current(ctx);
        let owner_size = owner.inner.or(owner.outer).map(|rect| rect.size());
        let size = restored_size(open.spec.kind, Vec2::from(saved.normal.size) / zoom, open.limits, owner_size) * zoom;
        let mut saved = saved;
        saved.normal.size = size.into();
        let defaults = Defaults::new(saved.normal.size, min).with_no_position(!positions);
        place(Some(&saved), &monitors(ctx), None, &defaults)
    };
    let pos = placement.position().filter(|_| positions).map(|pos| Pos2::from(pos) / zoom);
    Some((Vec2::from(placement.normal.size) / zoom, pos, placement.maximized))
}

/// Whether the OS asked the viewport of container `id` to close in this root frame; once.
pub(crate) fn take_close_request(ctx: &Context, id: Id) -> bool {
    shared(ctx, |shared| {
        let before = shared.close_requests.len();
        shared.close_requests.retain(|requested| *requested != id);
        shared.close_requests.len() != before
    })
}

/// Whether container `id` shows in an OS window that has not opened yet (no reported place, or on a platform that
/// tells no window position, no content rect): its body lays out in room the OS has not given, so what it takes there
/// is no size of its content.
pub(crate) fn unplaced(ctx: &Context, id: Id, spec: Option<&super::WindowSpec>) -> bool {
    super::mount_window(ctx, id, spec)
        && PerViewport::<Record>::with(ctx, viewports::viewport_id(id), |record| record.kind.is_some() && record.seen.is_none())
}

/// How far a caller's place may differ from the known place before it is a change, in physical pixels of the window's
/// display: the OS rounds to pixels, and a placement records the position in pixels.
const ROUNDING_PX: f32 = 0.5;

/// Whether `delta`, in points, moves the window `viewport` by more than rounding on its display: a whole pixel on
/// a 2x display is half a point.
fn differs(ctx: &Context, viewport: ViewportId, delta: Vec2) -> bool {
    let facts = PerViewport::<Record>::with(ctx, viewport, |record| record.facts);
    let scale = facts.and_then(|facts| super::host::scale_of(ctx, &facts)).unwrap_or(1.0);
    delta.x.abs() * scale > ROUNDING_PX || delta.y.abs() * scale > ROUNDING_PX
}

/// The place of a window with `facts`: its outer top-left corner and its inner size.
fn place_of(facts: &viewports::Facts) -> Option<Rect> {
    let inner = facts.inner?;
    Some(Rect::from_min_size(facts.outer.unwrap_or(inner).min, inner.size()))
}

/// In the window's own pass: a place the window reports that differs from the one it reported before is its known
/// place, as its caller reads it in this pass, and whether it is minimized, maximized or full screen is noted with it.
/// On a platform that tells no window position (Wayland) the place is the pass's content rect at the origin: its size
/// is known, and its corner is never sent ([`keep_placed`]).
fn note_seen(ctx: &Context, viewport: ViewportId, facts: &viewports::Facts) {
    let positionless = || (!base_shell(ctx).window_positions()).then(|| content_room(ctx)).flatten();
    let Some(place) = place_of(facts).or_else(|| positionless().map(|room| Rect::from_min_size(Pos2::ZERO, room.size()))) else { return };
    let scale = super::host::scale_of(ctx, facts);
    PerViewport::<Record>::with(ctx, viewport, |record| {
        record.seen_scale = scale;
        record.known_held = facts.minimized || facts.maximized || facts.fullscreen;
        if record.seen != Some(place) {
            record.seen = Some(place);
            record.known = Some(place);
        }
    });
}

/// Sends the window to the caller's position `pos` and inner size `size` where they differ from its known place by
/// more than rounding. Nothing goes out while a move gesture moves the window (it sends the window's place itself),
/// nor while the window is minimized, maximized or full screen, when a caller keeps its normal place: as its latest
/// facts tell, or as its own pass saw it at its known place. The facts the root's input lists for a child window can
/// be passes older than the window's own pass; sending a maximized window its normal place on their word moved it, and
/// winit on Windows takes a window that is moved out of the maximized state (wordcraft#8838).
fn keep_placed(ctx: &Context, viewport: ViewportId, pos: Option<Pos2>, size: Option<Vec2>) {
    let (known, held) = PerViewport::<Record>::with(ctx, viewport, |record| (record.known, is_held(record)));
    let Some(known) = known.filter(|_| !held) else { return };
    // Where the platform tells no window position, the known corner is no position, and none is sent.
    let pos = pos.filter(|_| base_shell(ctx).window_positions());
    if let Some(pos) = pos.filter(|pos| differs(ctx, viewport, *pos - known.min)) {
        act(ctx, viewport, WindowAction::SetOuterPosition(pos));
    }
    if let Some(size) = size.filter(|size| differs(ctx, viewport, *size - known.size())) {
        act(ctx, viewport, WindowAction::SetInnerSize(size));
    }
}

/// Whether nothing is sent to the window: a move gesture moves it, or it is minimized, maximized or full screen.
fn is_held(record: &Record) -> bool {
    let state = record.facts.is_some_and(|facts| facts.minimized || facts.maximized || facts.fullscreen);
    state || record.known_held || record.moved_pointer.is_some()
}

/// Whether the caller keeps the opened window at `size`, which then is the size the window was last given unless the
/// window is held. A window the user once resized stays the user's, also back at the size it was given.
fn keeps_size(ctx: &Context, viewport: ViewportId, owner: SizeOwner, size: Vec2) -> bool {
    let user_sized = note_user_size(ctx, viewport);
    let (known, given, held) = PerViewport::<Record>::with(ctx, viewport, |record| (record.known, record.given_size, is_held(record)));
    let resized = known.zip(given).is_some_and(|(known, given)| differs(ctx, viewport, known.size() - given));
    let keeps = match owner {
        SizeOwner::Caller => true,
        SizeOwner::CallerUntilResized => !resized && !user_sized,
        SizeOwner::User => false,
    };
    if keeps && !held {
        PerViewport::<Record>::with(ctx, viewport, |record| {
            if record.given_size != Some(size) {
                record.settled = None;
            }
            record.given_size = Some(size);
        });
    }
    keeps
}

/// Whether the user resized the window: it stood at the size it was given and then, at the same scale, at another.
fn note_user_size(ctx: &Context, viewport: ViewportId) -> bool {
    let (seen, given) = PerViewport::<Record>::with(ctx, viewport, |record| (record.seen, record.given_size));
    let resized = seen.zip(given).map(|(seen, given)| differs(ctx, viewport, seen.size() - given));
    PerViewport::<Record>::with(ctx, viewport, |record| {
        match resized {
            _ if is_held(record) => record.settled = None,
            Some(true) => record.user_sized |= record.settled.is_some() && record.settled == record.seen_scale,
            Some(false) => record.settled = record.seen_scale,
            None => {}
        }
        record.user_sized
    })
}

/// The smallest inner size of the window: its least size, but for a window opened at its content's size no more than
/// the size it was given, and none before it was given one, so the OS does not enlarge it.
fn least_size(ctx: &Context, viewport: ViewportId, open: &ViewportOpen<'_>) -> Option<Vec2> {
    if open.size_owner != SizeOwner::CallerUntilResized {
        return open.limits.0;
    }
    let given = PerViewport::<Record>::with(ctx, viewport, |record| record.given_size);
    open.limits.0.zip(given).map(|(least, given)| least.min(given))
}

/// `facts` with the window at its known place, where it has one: the place its caller records.
pub(super) fn at_known(ctx: &Context, viewport: ViewportId, facts: viewports::Facts) -> viewports::Facts {
    let known = PerViewport::<Record>::with(ctx, viewport, |record| record.known);
    let (Some(known), Some(inner)) = (known, facts.inner) else { return facts };
    let outer = facts.outer.unwrap_or(inner);
    let shift = known.min - outer.min;
    let grow = known.size() - inner.size();
    viewports::Facts {
        inner: Some(Rect::from_min_size(inner.min + shift, known.size())),
        outer: facts.outer.map(|outer| Rect::from_min_size(outer.min + shift, outer.size() + grow)),
        ..facts
    }
}
