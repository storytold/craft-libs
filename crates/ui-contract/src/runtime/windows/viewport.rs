//! Viewport mounts: opening a mount's OS viewport and its close requests.

use super::host::{WindowHost, monitors, scale_of};
use super::native::{WindowAction, act, fill_corners, keep_borderless, native_of, restack, route_hit_test};
use super::placement::{content_room, record_placement, saved_placement};
use super::shell::{SeeThrough, app_id, base_shell, os_of, refresh, see_through, shell_of, window_icon, window_info};
use super::spec::{AppState, Standing, WindowLevel, WindowSpec, frame_of_spec, owned_by_opener};
use super::{FocusBack, Record, in_family, lies_over_desktop, modal_family, refuse_close_under_modal, shared};
use crate::runtime::egui::viewports;
use crate::runtime::focus::{KeyNeed, opener_takes_keys};
use crate::runtime::frame::PerViewport;
use craft_behavior::Monitor;
use craft_behavior::placement::{Defaults, Placement, monitor_of, place};
use craft_host::target::{Backend, Os, WindowChrome, WindowKind};
use egui::{Context, Id, Pos2, Rect, Ui, Vec2, ViewportId};
use smallvec::SmallVec;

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
    /// Whether a first open with nothing saved and no `position` is fitted on screen at the opener's place
    /// ([`opening_geometry`]): a full-window container's window, which opens at the opener's content size.
    pub fits_opener: bool,
    /// Whether the window holds an app-modal layer. It appears after the palettes and lifted layers it lowers.
    pub app_modal: bool,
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
///
/// After the first build, a window counts as recreated when egui's backend replaces it: `ViewportBuilder::patch` reports
/// a replacement for the new builder ([`builder_recreated`]), or, on Windows, its owner's recreation count changes. A
/// recreated window drops its cached native window and hit-test sink and carries any last reported maximized and
/// fullscreen state into the new builder.
pub(crate) fn show_viewport(ctx: &Context, open: &ViewportOpen<'_>, mut body: impl FnMut(&mut Ui)) {
    let viewport = viewports::viewport_id(open.id);
    shared(ctx, |shared| {
        if !shared.shown.contains(&viewport) {
            shared.shown.push(viewport);
        }
    });
    let opened = PerViewport::<Record>::with(ctx, viewport, |record| record.has_reported_place);
    let spec = open.spec;
    let (chrome, captions) = frame_of_spec(ctx, spec);
    let geometry = saved_geometry(ctx, open, opened).or_else(|| (!opened).then(|| opening_geometry(ctx, open, chrome)).flatten());
    let saved_maximized = geometry.is_some_and(|geometry| geometry.maximized);
    let (size, pos) = geometry.map_or((open.size, None), |geometry| (Some(geometry.size), geometry.pos));
    let user_moves_dialog = spec.kind == WindowKind::Dialog && open.position.is_none() && !open.moved_by_app;
    let pos = if user_moves_dialog && !opened && base_shell(ctx).window_positions() {
        // The owner's facts as its begin hook recorded them, with the zoom its rects were measured at.
        let owner_viewport = crate::runtime::egui::pass::current_viewport(ctx);
        let owner = PerViewport::<Record>::with(ctx, owner_viewport, |record| record.facts).unwrap_or_else(|| viewports::current(ctx));
        // The dialog's size is in points at the current interface zoom; the owner's rect and the display are taken there.
        let zoom = ctx.zoom_factor().max(f32::EPSILON);
        let to_current = owner.zoom.unwrap_or(zoom) / zoom;
        let owner_rect = owner.inner.or(owner.outer).map(|rect| Rect::from_min_max(rect.min * to_current, rect.max * to_current));
        let frame = frame_around(ctx, owner_viewport, &owner, chrome) * to_current;
        let (display, owner_scale) = super::host::monitor_of(ctx, &owner).map_or((None, None), |monitor| {
            let scale = (monitor.scale * zoom).max(f32::EPSILON);
            (Some(monitor.work_points_at(scale)), Some(scale))
        });
        let saved = geometry.and_then(|geometry| {
            let to_owner = owner_scale.map_or(1.0, |scale| geometry.scale.max(f32::EPSILON) * zoom / scale);
            Some(Rect::from_min_size(geometry.pos? * to_owner, geometry.covered * to_owner))
        });
        dialog_position(owner_rect, display, size, frame, saved)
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
    let modal_lowers = state.modal_lowers(ctx, viewport);
    let os = os_of(ctx);
    let tool_window = spec.kind == WindowKind::Tool && !spec.taskbar;
    let owner = crate::runtime::egui::pass::current_viewport(ctx);
    let opener_has_window = owner != ViewportId::ROOT || !super::windowless_root(ctx);
    // The opener has already updated its count before running the pass that shows this window.
    let owner_recreations = PerViewport::<Record>::with(ctx, owner, |record| record.recreations);
    let frame = crate::runtime::egui::pass::root_frame_nr(ctx);
    let waits_for_opening_frame = os == Os::Windows && base_shell(ctx).window_positions();
    let waits = open.app_modal && !opened && (waits_for_opening_frame || palette_on_top(ctx, viewport) || shared(ctx, |shared| shared.lowered_anew));
    let away = away_in_turn(ctx, viewport, owner, state);
    if away != state.away {
        ctx.request_repaint_of(ViewportId::ROOT);
    }
    let x11_opener = super::native::x11_opener(ctx, owner);
    let (standing, owned, builder_owner, released) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let level = *record.level.get_or_insert(spec.level);
        // A popup's host decides in each pass: the popup's palette can lose its own OS owner while the popup is open, and
        // the window of a lifted modal can take or lose the topmost level.
        let popup = record.opener.is_some();
        let stays = record.owned && spec.kind != WindowKind::Document && !popup;
        record.owned = stays || owned_by_opener(spec, level, opener_has_window);
        record.has_os_owner = record.owned && opener_has_window;
        let x11_owner = x11_opener.filter(|_| record.has_os_owner && (owner == ViewportId::ROOT || popup && !record.lifted));
        let changed_owner = x11_owner != record.x11_owner || record.owner != Some(owner);
        let released = record.x11_owned.take_if(|_| changed_owner);
        if changed_owner {
            record.x11_search = craft_window::native::X11Search::default();
        }
        record.x11_owner = x11_owner;
        record.owner = Some(owner);
        record.kind = Some(spec.kind);
        record.passes_pointer = spec.passes_pointer;
        record.chrome = Some(chrome);
        record.captions = captions.clone();
        record.resizable = Some(open.resizable);
        record.min_size = min_size;
        record.max_size = open.limits.1;
        record.moved_by_app = open.moved_by_app;
        record.cancel_to = cancel_to;
        if waits && record.facts.is_none() && record.awaits_palettes_since.is_none() {
            record.awaits_palettes_since = Some(frame);
        }
        record.awaiting_first_paint |= (spec.shown_after_first_paint || record.awaits_palettes_since.is_some()) && record.facts.is_none();
        if record.title.as_deref() != Some(open.title) {
            record.title = Some(open.title.to_owned());
            record.told_title = Some(open.title.to_owned());
            // A routed window keeps its handle: the title the system shows changes after this pass.
            if record.sink.is_none() {
                record.native = None;
                record.searched = None;
            }
        }
        // The builder names the current opener while owned. After conversion it names itself to replace the old owner.
        // Eframe opens a self-owned viewport without an owner, and resolves a windowless root to no OS owner.
        let builder_owner = record.owned.then_some(owner).or_else(|| record.builder.as_ref()?.owner.map(|_| viewport));
        let standing = level.standing(modal_lowers, AppState { away, ..state }, os, record.stands_at_owner_level(os, away));
        // A popup that waits for its opener keeps the level it has, which a modal may have lowered.
        let behind = away != state.away && record.stood_away.is_some_and(|(stood, _)| stood == away);
        let kept = record.stood_at.filter(|_| behind);
        // Known before the body runs, so a window that opens from the body in this pass opens at the same level.
        record.stood_away.get_or_insert((away, None));
        (Standing { level: kept.unwrap_or(standing.level), ..standing }, record.owned, builder_owner, released)
    });
    if let Some(window) = released {
        window.disown();
    }
    let app = app_id(ctx);
    let mut builder = viewports::builder(&viewports::Spec {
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
        active: spec.takes_focus,
        passes_pointer: spec.passes_pointer,
        transparent: spec.transparent,
        app_id: &app,
        icon: window_icon(ctx),
        x11_type: x11_window_type(spec.kind),
        owner: builder_owner,
        modal: open.app_modal,
    });
    let sending = super::Sending::now(ctx);
    let (window_state, recreated) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let owner_recreated = os == Os::Windows && record.owner_recreations.is_some_and(|previous| previous != owner_recreations);
        let recreated = record.patch_builder(&builder, os, owner_recreated, sending).is_some();
        record.owner_recreations = owned.then_some(owner_recreations);
        if recreated {
            record.recreations += 1;
            record.told_title = Some(open.title.to_owned());
            record.recreated_in = Some(sending.frame);
            record.native = None;
            record.sink = None;
            record.searched = None;
            record.rounded = None;
            (record.x11_owned, record.x11_search) = (None, craft_window::native::X11Search::default());
            record.opacity_yields_to_popup = false;
        }
        // A window saved maximized opens maximized, over the saved normal size it opens at, which it comes back to when
        // the user restores it. Only before it opens: an open window's state is the user's.
        let restored = (!opened && saved_maximized).then_some((true, false));
        (recreated_window_state(recreated, record.facts).or(restored), recreated)
    });
    // A palette also yields to the root window's layers: hidden while an app-modal layer shows, or while a popup over
    // its window shows.
    let (root_modal, popup) = yields_to_root_layers(ctx, viewport);
    // On Windows palettes and owned tools also yield to those modals in their OS owners' windows that show in no window
    // above them.
    let yields_to_modal = root_modal || yields_to_owner_modal(ctx, viewport, os);
    let owner_minimized = os == Os::Windows && hides_with_minimized_owner(ctx, viewport);
    // A modal window that opens in this pass records its own modal only during the pass: it opens hidden, and the check
    // runs again after the pass.
    let recheck_modal = (yields_to_modal || popup) && open.app_modal && PerViewport::<Record>::with(ctx, viewport, |record| record.facts.is_none());
    let unknown_popup = shared(ctx, |shared| shared.palettes_yield.unknown_popup);
    let yields_to_popup = standing.shown && popup && !yields_to_modal && !unknown_popup;
    // Windows already layers pointer-transparent windows. Setting their alpha here would leave those windows transparent
    // after the handoff, because full opacity only removes the layered style the runtime added itself.
    // A window replaced in this pass gets no opacity change: until `show_immediate` replaces it, a lookup would find and
    // keep the old window. A palette that yields to a popup in that pass hides instead.
    let transparent = os == Os::Windows && !recreated && set_popup_opacity(ctx, viewport, yields_to_popup && !spec.passes_pointer);
    let hidden = !standing.shown || (popup && !transparent) || yields_to_modal || owner_minimized;
    let newly = PerViewport::<Record>::with(ctx, viewport, |record| {
        record.awaiting_first_paint |= recheck_modal;
        let before = std::mem::replace(&mut record.lowered, standing.lowered);
        !before || (record.hidden && !hidden)
    });
    if standing.lowered {
        shared(ctx, |shared| {
            shared.lowered.push(viewport);
            shared.lowered_anew |= newly;
        });
    }
    let appeared = PerViewport::<Record>::with(ctx, viewport, |record| {
        let shown = record.level == Some(WindowLevel::Palette) && record.opener.is_none() && standing.shown;
        record.palette_shown_since = shown.then(|| record.palette_shown_since.unwrap_or(frame));
        record.palette_shown_since
    });
    if appeared.is_some_and(|since| frame <= since + 1) {
        // A settled popup runs again when a palette appears. The main input lists the palette only in the next
        // frame, so the main window and every open document window run again in that frame too.
        run_layers_again(ctx);
    }
    let since = PerViewport::<Record>::with(ctx, viewport, |record| {
        record.yields_to_popup = (yields_to_popup && !owner_minimized).then(|| record.yields_to_popup.unwrap_or(frame));
        record.yields_to_popup
    });
    if since.is_some_and(|since| frame <= since + 1) {
        // A settled view runs its popup or modal again so it can open a window above the palette. The main window's
        // input lists a palette that just opened only in the next frame, so the view runs again in that one too.
        run_layers_again(ctx);
    }
    // The builder sets initial visibility for new and replacement windows. Commands update visibility between builds.
    let opens_hidden = PerViewport::<Record>::with(ctx, viewport, |record| record.awaiting_first_paint || (hidden && record.facts.is_none()));
    if recreated || opens_hidden {
        builder = builder.with_visible(!opens_hidden && !hidden);
    }
    if let Some((maximized, fullscreen)) = window_state {
        builder = builder.with_maximized(maximized).with_fullscreen(fullscreen);
    }
    // The replacement's first pass carries the hide command even if the retained builder already says to open hidden.
    if recreated && hidden && !PerViewport::<Record>::with(ctx, viewport, |record| std::mem::replace(&mut record.hidden, true)) {
        viewports::set_visible(ctx, viewport, false);
    }
    crate::runtime::overlay::note_dialog_window(ctx, owner, viewport);
    let ran = viewports::show_immediate(ctx, viewport, builder, |ui| {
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
        if spec.transparent && see_through(&ctx) == SeeThrough::Never {
            fill_corners(&ctx, viewport);
        }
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
            shared.forget_kept(viewport);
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
    if transparent {
        // A changed native window style can drop the layered style while the viewport is drawn.
        set_popup_opacity(ctx, viewport, true);
    }
    let layers_after = yields_to_root_layers(ctx, viewport);
    let hidden = if recheck_modal {
        owner_minimized || !standing.shown || layers_after.0 || layers_after.1 || yields_to_owner_modal(ctx, viewport, os)
    } else {
        hidden
    };
    // A palette hidden again before its focus came back gives none back: the focus would restore the minimized main
    // window.
    if hidden {
        PerViewport::<Record>::with(ctx, viewport, |record| record.focus_back = None);
    } else {
        hand_focus_back(ctx, viewport, None);
    }
    // The window's pass read where it is now: a palette moved onto a popup or off it is decided again in the next frame.
    // So is a document moved onto a modal of its owner or off it.
    let makes_way = |lowers: bool, yields: bool| super::is_document(ctx, viewport) && (lowers || yields);
    let before = makes_way(modal_lowers, yields_to_modal);
    let after = makes_way(state.modal_lowers(ctx, viewport), yields_to_owner_modal(ctx, viewport, os));
    if layers_after != (root_modal, popup) || before != after {
        ctx.request_repaint();
    }
    // A window opened hidden appears once its first pass ran; a window the app's state hides goes and comes back with
    // it. Visibility commands update the window after it opens. An app-modal dialog waits for the palettes and lifted
    // layers it lowers.
    let waiting_since = PerViewport::<Record>::with(ctx, viewport, |record| record.awaits_palettes_since);
    let waiting_to_reveal = waiting_since.is_some_and(|since| {
        // The lowering must leave in an earlier frame than the dialog's reveal because window commands from one output
        // can reach the system in either order. A window built at the ordinary level earlier in this frame already
        // records that level, but its lowering still leaves with this frame's output.
        let lowering = palette_on_top(ctx, viewport) || shared(ctx, |shared| shared.lowered_anew);
        frame == since || (frame < since.saturating_add(PALETTES_LOWER_WITHIN) && lowering)
    });
    let (reveal, changed) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let changed = std::mem::replace(&mut record.hidden, hidden) != hidden;
        if waiting_to_reveal {
            return (false, changed);
        }
        record.awaits_palettes_since = None;
        let first = std::mem::take(&mut record.awaiting_first_paint);
        (first || changed, changed)
    });
    if waiting_to_reveal {
        ctx.request_repaint_of(ViewportId::ROOT);
    }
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
            // The next root pass can come after the user has switched to another app.
            let active_at = (active_now(ctx) == Some(true)).then(|| shared(ctx, |shared| shared.activity_reports));
            PerViewport::<Record>::with(ctx, viewport, |record| record.focus_back = Some(FocusBack { to, due, active_at, waits: false }));
        }
        viewports::set_visible(ctx, viewport, true);
    }
    // A dialog opened from another window of the app comes in front of it as it appears. No window has an owner the
    // window system keeps it above, and a window that appears is not always put in front of the one it was opened
    // from: Windows left such a dialog hidden behind its opener. The end of the root pass raises it ([`raise_appeared`]).
    let raises_on_appearance = spec.kind == WindowKind::Dialog && owner != ViewportId::ROOT && super::mounted(ctx, owner);
    let stood_at = PerViewport::<Record>::with(ctx, viewport, |record| {
        let stood_at = record.stood_at.replace(standing.level);
        let leveled = stood_at != Some(standing.level);
        if record.stood_away.is_some_and(|(stood, _)| stood != away) {
            record.stood_away = Some((away, Some(frame)));
        }
        let before = record.in_front_since;
        record.in_front_since = match before {
            _ if hidden || waiting_to_reveal => None,
            // A window the backend replaced in this pass opened anew.
            Some(since) if !reveal && !leveled && !recreated => Some(since),
            _ => Some(frame),
        };
        let appeared = before.is_none();
        record.pending_appearance_raise = record.in_front_since.is_some() && raises_on_appearance && (appeared || record.pending_appearance_raise);
        stood_at
    });
    if recreated {
        shared(ctx, |shared| shared.sunk.retain(|(window, _)| *window != viewport));
    } else if let Some(before) = stood_at {
        super::note_levels(ctx, viewport, before, &[standing.level]);
    }
    // After the visibility above, so a window that stays hidden is not looked for and one just shown is.
    super::native::own_on_x11(ctx, viewport);
}

/// Raises the dialogs among `windows`, the windows mounts showed in this frame, that appeared since their last raise in
/// front of the windows they were opened from. `open` are the app's open windows. Runs at the end of the root pass, when
/// each window has reported its focus. The raise waits while a native dialog is open or the app is away, so it does not
/// put the dialog over the native dialog or another app. What one frame's output tells several windows reaches them in
/// no set order, so a dialog opened from one that is raised in this frame is raised in the next.
pub(super) fn raise_appeared(ctx: &Context, windows: &[ViewportId], open: &[ViewportId]) {
    let mut due = windows.to_vec();
    due.retain(|window| PerViewport::<Record>::with(ctx, *window, |record| record.pending_appearance_raise));
    if due.is_empty() || crate::runtime::frame::external_modal_open(ctx) || super::app_elsewhere(ctx, open) {
        return;
    }
    // egui drops the commands of a window that a discarded pass left out: the pass that runs in its place raises them.
    if shared(ctx, |shared| !shared.left_out.is_empty()) {
        return;
    }
    // An earlier pass of this frame may have raised an opener.
    let raised: Vec<ViewportId> = shared(ctx, |shared| shared.raised.iter().filter(|raised| raised.at.fresh).map(|raised| raised.window).collect());
    let opener_first = |window: &ViewportId| {
        let openers = owner_chain(ctx, *window, |record| record.owner);
        openers.iter().any(|opener| due.contains(opener) || raised.contains(opener))
    };
    let (later, now): (Vec<ViewportId>, Vec<ViewportId>) = due.iter().copied().partition(opener_first);
    for window in now {
        PerViewport::<Record>::with(ctx, window, |record| record.pending_appearance_raise = false);
        act(ctx, window, WindowAction::Raise);
    }
    if !later.is_empty() {
        ctx.request_repaint();
    }
}

/// Whether `viewport`, shown from `owner`'s window, stands in this frame as a window of an app without the focus, where
/// `app` is the app's state. It differs from that state while the window waits for its turn to change its level.
fn away_in_turn(ctx: &Context, viewport: ViewportId, owner: ViewportId, app: AppState) -> bool {
    let frame = crate::runtime::egui::pass::root_frame_nr(ctx);
    if os_of(ctx) == Os::Windows && app.away {
        away_after_popups(ctx, viewport, frame)
    } else if app.modal_lowers(ctx, viewport) {
        // A modal's window is raised above the popups it lowers in the frame after they are lowered, so they don't wait.
        app.away
    } else {
        away_after_opener(ctx, viewport, owner, app.away, frame)
    }
}

/// Whether the mounted `viewport` at the palette level waits for its turn to take the level of the app's state.
pub(super) fn awaits_turn(ctx: &Context, viewport: ViewportId) -> bool {
    let opener = |record: &mut Record| record.owner.filter(|_| record.level == Some(WindowLevel::Palette));
    let app = shared(ctx, |shared| shared.app);
    PerViewport::<Record>::with_existing(ctx, viewport, opener).flatten().is_some_and(|owner| away_in_turn(ctx, viewport, owner, app) != app.away)
}

/// Whether `viewport`, shown from `owner`'s window, stands in this frame as a window of an app without the focus, where
/// the app is `away`. A popup window, and any window shown from inside one, stands as `owner` did in the last frame, so
/// it follows each change one frame after `owner`, also one the app takes back at once. A window that takes a level
/// comes in front of the windows at it, and what one frame's output tells several windows reaches them in no set order,
/// so a popup that took its level in its opener's frame could end up behind the opener. Every other window follows the
/// app at once. On Windows an app that loses the focus takes its windows down in the other order ([`away_after_popups`]).
fn away_after_opener(ctx: &Context, viewport: ViewportId, owner: ViewportId, away: bool, frame: u64) -> bool {
    if !in_popup(ctx, viewport, owner) {
        return away;
    }
    let stood = PerViewport::<Record>::with_existing(ctx, owner, |record| record.stood_away).flatten();
    // An owner that changed in an earlier pass of this frame stood the other way in the last one.
    stood.map_or(away, |(stood, changed)| if changed == Some(frame) { !stood } else { stood })
}

/// Whether `viewport` stands in this frame as a window of an app without the focus, on Windows while the app is away. A
/// window that takes the bottom level there goes behind the windows at it, and what one frame's output tells several
/// windows reaches them in no set order. So a window goes down in the frame after the last of the popup windows shown
/// from it, and the innermost popup goes first. A popup window that Windows keeps above its owner or that does not
/// stand at the palette level holds nothing up. A window that is down already stays down.
fn away_after_popups(ctx: &Context, viewport: ViewportId, frame: u64) -> bool {
    let stood = PerViewport::<Record>::with_existing(ctx, viewport, |record| record.stood_away).flatten();
    if stood.is_none_or(|(stood, _)| stood) {
        return true;
    }
    let popups: Vec<ViewportId> = shared(ctx, |shared| shared.popup_stack.iter().map(|(popup, _)| *popup).collect());
    let still_up = |popup: &ViewportId| {
        PerViewport::<Record>::with_existing(ctx, *popup, |record| {
            let goes_down = record.level == Some(WindowLevel::Palette) && !record.kept_above_owner(Os::Windows);
            goes_down && record.stood_away.is_none_or(|(stood, changed)| !stood || changed == Some(frame))
        }) == Some(true)
    };
    !popups.iter().any(|popup| still_up(popup) && owner_chain(ctx, *popup, |record| record.owner).contains(&viewport))
}

/// Whether `viewport`, shown from `owner`'s window, is a popup window or was shown from inside one. A lifted layer's
/// window follows its own rules, and so do the windows shown from it.
fn in_popup(ctx: &Context, viewport: ViewportId, owner: ViewportId) -> bool {
    let (mut next, mut seen) = (Some(viewport), egui::ViewportIdSet::default());
    while let Some(window) = next.filter(|window| seen.insert(*window)) {
        let facts = |record: &mut Record| (record.opener.is_some(), record.lifted, record.owner);
        let (opened, lifted, above) = PerViewport::<Record>::with_existing(ctx, window, facts).unwrap_or_default();
        if opened || lifted {
            return !lifted;
        }
        // The first mount of `viewport` has not recorded its owner yet.
        next = if window == viewport { Some(owner) } else { above };
    }
    false
}

/// Runs the settled layers of the main window and of every open document window again: the windows whose layers show
/// above the palettes.
fn run_layers_again(ctx: &Context) {
    let documents = viewports::reported(ctx).into_iter().map(|(id, _)| id).filter(|id| super::is_document(ctx, *id));
    for owner in std::iter::once(ViewportId::ROOT).chain(documents) {
        crate::runtime::inputs::bump_in(ctx, owner, crate::runtime::inputs::Input::Overlays);
        ctx.request_repaint_of(owner);
    }
}

/// Temporarily takes an existing Windows palette out of painting and hit-testing with zero opacity. Showing a
/// hidden window would otherwise activate it and put it above the popup whose fade just ended.
fn set_popup_opacity(ctx: &Context, viewport: ViewportId, yields: bool) -> bool {
    let (was_transparent, hidden, opacity) =
        PerViewport::<Record>::with(ctx, viewport, |record| (record.opacity_yields_to_popup, record.hidden, record.opacity.unwrap_or(1.0)));
    if !was_transparent && (!yields || hidden) {
        return false;
    }
    let Some(native) = native_of(ctx, viewport) else { return false };
    if !native.set_opacity(if yields { 0.0 } else { opacity }) {
        return false;
    }
    PerViewport::<Record>::with(ctx, viewport, |record| record.opacity_yields_to_popup = yields);
    yields
}

/// Yield to an inline opening fade in the pass that paints the popup.
pub(super) fn yield_to_inline_popup(ctx: &Context, viewport: ViewportId) {
    let passes_pointer = PerViewport::<Record>::with_existing(ctx, viewport, |record| {
        (!record.is_hidden() && !record.awaiting_first_paint).then_some(record.passes_pointer)
    })
    .flatten();
    let Some(passes_pointer) = passes_pointer else { return };
    if passes_pointer || !set_popup_opacity(ctx, viewport, true) {
        PerViewport::<Record>::with(ctx, viewport, |record| {
            record.hidden = true;
            record.focus_back = None;
            record.in_front_since = None;
        });
        viewports::set_visible(ctx, viewport, false);
    }
}

/// The maximum number of root frames an opening app-modal window waits for palettes and lifted layers to lower.
const PALETTES_LOWER_WITHIN: u64 = 4;

/// Whether a shown palette or lifted window outside the modal's window and its popup chain was last built at
/// `AlwaysOnTop`. A Wayland compositor gives an app's windows no such level.
fn palette_on_top(ctx: &Context, viewport: ViewportId) -> bool {
    base_shell(ctx).window_positions()
        && viewports::reported(ctx).into_iter().any(|(window, _)| {
            let topmost = PerViewport::<Record>::with_existing(ctx, window, |record| {
                (record.level == Some(WindowLevel::Palette) || record.lifted)
                    && !record.is_hidden()
                    && record.stood_at == Some(egui::WindowLevel::AlwaysOnTop)
            });
            topmost == Some(true) && !in_family(ctx, window, viewport)
        })
}

/// The level `window` was last built at when it is a shown palette window other than one showing a lifted layer;
/// `None` for any other window.
pub(super) fn shown_palette_level(ctx: &Context, window: ViewportId) -> Option<egui::WindowLevel> {
    PerViewport::<Record>::with_existing(ctx, window, |record| {
        record.stood_at.filter(|_| record.level == Some(WindowLevel::Palette) && !record.is_hidden() && !record.lifted)
    })
    .flatten()
}

/// The level the window system has `window` at: the one its mount last built it at, else, for a window no mount opened,
/// the one a command gave it, else the one its builder names, else the ordinary one.
pub(super) fn applied_level(ctx: &Context, window: ViewportId) -> egui::WindowLevel {
    PerViewport::<Record>::with_existing(ctx, window, |record| {
        record.stood_at.or(record.sent_level).or_else(|| record.built.and_then(|built| built.level))
    })
    .flatten()
    .unwrap_or_default()
}

/// The windows at the end of a root pass, when it decides the focus returns that wait ([`settle_focus_returns`]).
#[derive(Clone, Copy)]
pub(super) struct Settling<'a> {
    /// The windows open now, the ones that opened in this frame included.
    pub(super) open: &'a [ViewportId],
    /// The windows whose own passes ran in the root pass. A deferred window and the windows it shows are not among them.
    pub(super) ran: &'a [ViewportId],
}

/// Gives the focus back to the window that had it when the app's state showed `viewport` again, once `viewport`
/// reports the focus within [`super::FOCUS_HANDOFF_WAIT`] of being shown. A third window that reports the focus first
/// ends the wait, and so does a press in `viewport`. A return that waits for a minimized window or a new report of the
/// app's activity ([`return_focus`]) is decided only at the end of the root pass, which gives `settling`, and also ends
/// once `viewport` loses the focus, also where only the system tells so far ([`lost_focus_since`]), or the app is inactive.
fn hand_focus_back(ctx: &Context, viewport: ViewportId, settling: Option<Settling<'_>>) {
    let waits = settling.is_some();
    let decides = |record: &mut Record| record.focus_back.is_some_and(|back| back.waits == waits);
    if PerViewport::<Record>::with_existing(ctx, viewport, decides) != Some(true) {
        return;
    }
    let now = crate::runtime::egui::pass::now(ctx);
    // A child window's own pass reads its facts before the root's listing of it catches up: its recorded facts win. The
    // focus can have changed since the last pass of a window that did not run in the root pass, so the listing of it wins.
    let mut reported: Vec<(ViewportId, viewports::Facts)> = viewports::reported(ctx)
        .into_iter()
        .map(|(id, listed)| {
            let own = id != ViewportId::ROOT && settling.is_none_or(|settling| settling.ran.contains(&id));
            let recorded = || PerViewport::<Record>::with_existing(ctx, id, |record| record.facts).flatten();
            (id, own.then(recorded).flatten().unwrap_or(listed))
        })
        .collect();
    // The listing leaves out a window that opened in this frame, which may have the focus already.
    for id in settling.map(|settling| settling.open).unwrap_or_default() {
        if reported.iter().all(|(listed, _)| listed != id)
            && let Some(facts) = PerViewport::<Record>::with_existing(ctx, *id, |record| record.facts).flatten()
        {
            reported.push((*id, facts));
        }
    }
    let pressed = pressed_lately(ctx, viewport);
    // The root pass that ends asked the system: the palette still reports a focus it lost to another app. When the app
    // became active after that, the next root pass decides.
    let reports = shared(ctx, |shared| shared.activity_reports);
    let reported_away = reported_inactive(ctx);
    let newest = reported.iter().find(|(id, _)| *id == viewport).map(|(_, facts)| *facts);
    let lost = lost_focus_since(ctx, viewport);
    let back = PerViewport::<Record>::with(ctx, viewport, |record| {
        let FocusBack { to, due, active_at, .. } = record.focus_back?;
        let elsewhere = reported.iter().any(|(id, facts)| *id != viewport && *id != to && facts.focus_reported);
        // Before the palette took the focus, only a report after an active one ends the return: the app may be coming back.
        let inactive = reported_away && active_at.map_or(waits, |at| at < reports);
        let focused = !lost && newest.or(record.facts).is_some_and(|facts| facts.focus_reported);
        if now > due || elsewhere || pressed || inactive || (waits && !focused) {
            record.focus_back = None;
            return None;
        }
        record.focus_back.take_if(|_| focused)
    });
    let Some(FocusBack { to, due, active_at, .. }) = back else { return };
    // A window that closed gets no focus.
    let Some((_, facts)) = reported.iter().find(|(id, _)| *id == to) else { return };
    // Neither does one blocked by a modal that opened in this frame.
    if settling.is_some_and(|settling| crate::runtime::overlay::modal_viewport_among(ctx, to, settling.open).is_some()) {
        return;
    }
    // A return that waits keeps the time of the first decision, so the wait ends.
    let due = if waits { due } else { now + super::FOCUS_HANDOFF_WAIT };
    // A child window whose own pass has not run in this frame may have been minimized since: it takes the focus back in
    // its own pass, which reads it now.
    let frame = crate::runtime::egui::pass::root_frame_nr(ctx);
    if to != ViewportId::ROOT && PerViewport::<Record>::with(ctx, to, |record| record.facts_frame) != Some(frame) {
        shared(ctx, |shared| {
            shared.focus_return_pending.retain(|(window, _, _)| *window != to);
            shared.focus_return_pending.push((to, viewport, due));
        });
        crate::runtime::egui::repaint::request_of(ctx, to);
        return;
    }
    return_focus(ctx, to, viewport, facts, (due, active_at));
}

/// Whether the system reported the app inactive in the last root pass. In the pass of a deferred window the report can be
/// old.
fn reported_inactive(ctx: &Context) -> bool {
    shared(ctx, |shared| shared.system_active == Some(false))
}

/// Whether the app is active now, or `None` where the system does not tell. The user can switch to another app after the
/// report of the last root pass, before the pass of a deferred window. Asks the system outside the shared lock.
fn active_now(ctx: &Context) -> Option<bool> {
    shared(ctx, |shared| shared.system.clone())?.app_active()
}

/// Whether the system tells that `window` does not have the focus now. The root's listing of a window in a deferred one's
/// pass is as old as that pass, so it can still show a focus that another deferred window has taken. Asks the system
/// outside the shared lock.
fn lost_focus_since(ctx: &Context, window: ViewportId) -> bool {
    // The app can have given the window another title than its mount.
    let mounted = || PerViewport::<Record>::with_existing(ctx, window, |record| record.title.clone()).flatten();
    let title = viewports::title_of(ctx, window).or_else(mounted);
    let system = shared(ctx, |shared| shared.system.clone());
    system.zip(title).and_then(|(system, title)| system.window_focused(&title)) == Some(false)
}

/// Whether the user pressed in `window` in this root frame or the last: a palette pressed before it gave the focus back is
/// the window the user chose.
fn pressed_lately(ctx: &Context, window: ViewportId) -> bool {
    let frame = crate::runtime::egui::pass::root_frame_nr(ctx);
    shared(ctx, |shared| shared.presses.iter().any(|(pressed, _, (at, _))| *pressed == window && at + 1 >= frame))
}

/// The pass of `viewport` runs with its current `facts`: a focus return decided before it ran ([`hand_focus_back`])
/// gives it the focus now, if the palette still has the focus, no third window took it and the user has not pressed the
/// palette. This pass's input tells whether a window has the focus that did not run in this root pass, in a deferred window
/// for example, and the system tells what no input does yet ([`lost_focus_since`]). While the app is inactive, the return is
/// left to the end of a root pass ([`return_focus`]).
pub(crate) fn take_pending_focus_return(ctx: &Context, viewport: ViewportId, facts: &viewports::Facts) {
    let now = crate::runtime::egui::pass::now(ctx);
    let pending = shared(ctx, |shared| {
        let at = shared.focus_return_pending.iter().position(|(to, _, _)| *to == viewport)?;
        Some(shared.focus_return_pending.remove(at))
    });
    let Some((_, from, due)) = pending.filter(|(_, _, due)| now <= *due) else { return };
    let ran: Vec<ViewportId> = shared(ctx, |shared| shared.immediate.iter().map(|(window, _)| *window).collect());
    let recorded = |window| PerViewport::<Record>::with_existing(ctx, window, |record| record.facts).flatten();
    let mut newest: Vec<_> = viewports::reported(ctx).into_iter().filter(|(window, _)| !ran.contains(window)).collect();
    newest.extend(ran.iter().filter_map(|window| Some((*window, recorded(*window)?))));
    // Another window can have taken the focus from the palette since the palette's pass.
    let elsewhere = newest.iter().any(|(window, facts)| ![viewport, from].contains(window) && facts.focus_reported);
    let palette = newest.iter().find(|(window, _)| *window == from).map(|(_, facts)| *facts).or_else(|| recorded(from));
    let focused = palette.is_some_and(|facts| facts.focus_reported) && !lost_focus_since(ctx, from);
    if !elsewhere && focused && !pressed_lately(ctx, from) {
        return_focus(ctx, viewport, from, facts, (due, None));
    }
}

/// Decides the focus returns of the palettes that wait for a minimized window or a new report of the app's activity
/// ([`return_focus`]). Runs at the end of the root pass, which began with a new report of the app's activity, when the
/// windows' own passes of the frame have told whether they are minimized. `windows` lists the windows shown since the last
/// one. A palette in a deferred window is not shown in every frame: the root's input lists it. While the app is inactive,
/// no return stays pending for the own pass of its window. One whose palette has not taken the focus yet ends once the
/// app was active with the palette shown and is not any more: the app may not be active yet as it is restored. A report of
/// an inactive app from before the palette was shown in this pass ends none. A press in the palette ends the pending return
/// here too: the window's own pass can come frames later.
pub(super) fn settle_focus_returns(ctx: &Context, windows: &[ViewportId], settling: Settling<'_>) {
    let pending: Vec<ViewportId> = shared(ctx, |shared| shared.focus_return_pending.iter().map(|(_, from, _)| *from).collect());
    let pressed: Vec<ViewportId> = pending.into_iter().filter(|from| pressed_lately(ctx, *from)).collect();
    let (active, reports) = shared(ctx, |shared| {
        shared.focus_return_pending.retain(|(_, from, _)| !pressed.contains(from));
        if shared.system_active == Some(false) {
            shared.focus_return_pending.clear();
        }
        (shared.system_active, shared.activity_reports)
    });
    let listed = viewports::reported(ctx).into_iter().map(|(window, _)| window).filter(|window| !windows.contains(window));
    for window in windows.iter().copied().chain(listed) {
        PerViewport::<Record>::with_existing(ctx, window, |record| {
            let Some(back) = &mut record.focus_back else { return };
            match active {
                Some(true) => back.active_at = Some(reports),
                Some(false) if back.active_at.is_some_and(|at| at < reports) => record.focus_back = None,
                _ => {}
            }
        });
        hand_focus_back(ctx, window, Some(settling));
    }
}

/// Gives the focus back to `to`, whose current facts are `facts`, from the palette `from` if no modal blocks it and no
/// native dialog holds the input. While a minimized window hides `to` or the last root pass found the app inactive, the
/// return waits for the end of a root pass ([`settle_focus_returns`]), until the pass time `due`. It ends when the app
/// became inactive after that root pass, or after it was active at `active_at` ([`FocusBack::active_at`]).
fn return_focus(ctx: &Context, to: ViewportId, from: ViewportId, facts: &viewports::Facts, (due, active_at): (f64, Option<u64>)) {
    // A window minimized again gets no focus: the focus would restore it.
    if facts.minimized {
        return;
    }
    // The palette can report a focus it lost to a native dialog: the focus would bring `to` over the dialog.
    if crate::runtime::frame::external_modal_open(ctx) {
        return;
    }
    // A Wayland window asks for the user's attention instead of taking the focus: the focus is not given back there.
    if shell_of(ctx, to).backend == Backend::Wayland {
        return;
    }
    // The user has switched to another app since the last root pass: a palette that has the focus once the app is active
    // again is the window the user chose.
    let (active, reports) = (active_now(ctx), shared(ctx, |shared| shared.activity_reports));
    if active == Some(false) && (!reported_inactive(ctx) || active_at == Some(reports)) {
        return;
    }
    // The focus would restore the minimized window too. One that is just being restored tells it in its own pass, which may
    // still come in this frame. While the app is inactive, the palette can report a focus it lost to another app.
    if reported_inactive(ctx) || minimized_with_owner(ctx, crate::runtime::egui::root::target(ctx, to)) {
        let active_at = (active == Some(true)).then_some(reports);
        PerViewport::<Record>::with(ctx, from, |record| record.focus_back = Some(FocusBack { to, due, active_at, waits: true }));
        crate::runtime::egui::repaint::request_after(ctx, ViewportId::ROOT, super::FOCUS_RETURN_POLL_SECONDS);
        return;
    }
    let now = crate::runtime::egui::pass::now(ctx);
    if crate::runtime::overlay::modal_viewport(ctx, to).is_none() && act(ctx, to, WindowAction::Focus) {
        // Until `to` reports the focus, no window may have it, and the app is not away: its palettes keep their level.
        let due = now + super::FOCUS_HANDOFF_WAIT;
        shared(ctx, |shared| {
            shared.focus_returning.retain(|(window, _, _)| *window != to);
            shared.focus_returning.push((to, from, due));
        });
    }
}

/// Whether egui's backend replaces the window for `builder`, the window's builder in this pass. `kept` holds the builder
/// the backend keeps for the window: the first builder, patched with each later one (`ViewportBuilder::patch`). A first
/// build replaces nothing. The tool-window, owner and modal flags count only when `os` is Windows, as `patch` counts
/// them in a Windows build.
pub(super) fn builder_recreated(kept: &mut Option<egui::ViewportBuilder>, builder: &egui::ViewportBuilder, os: Os) -> bool {
    let mut patch = builder.clone();
    let Some(kept) = kept else {
        *kept = Some(patch);
        return false;
    };
    let tool_window = patch.tool_window.take();
    let owner = patch.owner.take();
    let modal = patch.modal.take();
    let (_, recreated) = kept.patch(patch);
    let recreated_on_windows = os == Os::Windows
        && (tool_window.is_some_and(|after| tool_window_recreated(os, Some(kept.tool_window.unwrap_or(false)), after))
            || owner.is_some_and(|owner| kept.owner != Some(owner))
            || modal.is_some_and(|modal| kept.modal != Some(modal)));
    kept.tool_window = tool_window.or(kept.tool_window);
    kept.owner = owner.or(kept.owner);
    kept.modal = modal.or(kept.modal);
    recreated || recreated_on_windows
}

/// Whether an existing builder's tool-window flag changed on Windows. An unset previous flag counts as the first build.
pub(crate) fn tool_window_recreated(os: Os, before: Option<bool>, after: bool) -> bool {
    os == Os::Windows && before.is_some_and(|before| before != after)
}

/// Carries any last reported maximized and fullscreen state when the window counts as recreated.
pub(crate) fn recreated_window_state(recreated: bool, facts: Option<viewports::Facts>) -> Option<(bool, bool)> {
    facts.filter(|_| recreated).map(|facts| (facts.maximized, facts.fullscreen))
}

/// Whether a palette or an owned Windows tool follows the visibility rules for OS owners. A lifted layer's window
/// follows its own.
fn follows_os_owner(record: &Record) -> bool {
    !record.lifted && (record.level == Some(WindowLevel::Palette) || (record.kind == Some(WindowKind::Tool) && record.has_os_owner))
}

/// Every window that `viewport` hangs from through OS owners and popup openers, with a flag for windows reached
/// as OS owners. The walk skips the popup opener of a lifted layer.
fn window_ancestors(ctx: &Context, viewport: ViewportId) -> Vec<(ViewportId, bool)> {
    let mut windows = vec![(viewport, false)];
    let mut next = 0;
    while let Some(&(window, _)) = windows.get(next) {
        next += 1;
        let Some((owner, opener)) = PerViewport::<Record>::with_existing(ctx, window, |record| {
            (record.owner.filter(|_| record.has_os_owner), record.opener.filter(|_| !record.lifted))
        }) else {
            continue;
        };
        let edges = owner.map(|owner| (owner, true)).into_iter().chain(opener.map(|opener| (opener, false)));
        for (ancestor, os_owner) in edges.filter(|(ancestor, _)| *ancestor != viewport) {
            if let Some((_, reached_as_owner)) = windows.iter_mut().find(|(window, _)| *window == ancestor) {
                *reached_as_owner |= os_owner;
            } else {
                windows.push((ancestor, os_owner));
            }
        }
    }
    windows.remove(0);
    windows
}

/// Whether a Windows palette or owned tool yields to a modal in an OS owner reached through its owners or openers.
/// Windows keeps an owned window above its owner, so the window hides unless it or an opener stands above the
/// owner's modal ([`stands_above_layers`]) or the modal shows above it ([`stays_behind_modals`]). A document window the
/// window system keeps above its owner hides only over a modal that cannot show above it
/// ([`super::spec::AppState::documents_yield`], [`covers_modal_of`]).
fn yields_to_owner_modal(ctx: &Context, viewport: ViewportId, os: Os) -> bool {
    let document = super::is_document(ctx, viewport);
    let follows = PerViewport::<Record>::with_existing(ctx, viewport, |record| {
        if document { record.kept_above_owner(os) } else { os == Os::Windows && follows_os_owner(record) }
    });
    if follows != Some(true) || (document && !shared(ctx, |shared| shared.app.documents_yield)) {
        return false;
    }
    let behind = if document { Vec::new() } else { stays_behind_modals(ctx, viewport) };
    window_ancestors(ctx, viewport).into_iter().any(|(owner, os_owner)| {
        os_owner
            && !behind.iter().any(|(window, _)| *window == owner)
            && crate::runtime::overlay::app_modal_among(ctx, vec![owner]).is_some()
            && !stands_above_layers(ctx, viewport, owner)
            && (!document || covers_modal_of(ctx, viewport, owner))
    })
}

/// Whether the document window `viewport` stands over an app-modal layer that `owner` shows in its own window, as the last
/// passes of both saw it. An unknown place of either counts as over it.
pub(super) fn covers_modal_of(ctx: &Context, viewport: ViewportId, owner: ViewportId) -> bool {
    let facts = PerViewport::<Record>::with_existing(ctx, viewport, |record| record.facts).flatten();
    let Some(at) = facts.and_then(|facts| desktop_place(ctx, &facts)) else { return true };
    shared(ctx, |shared| {
        let modals = shared.modal_places.iter().find(|(window, _)| *window == owner);
        modals.is_none_or(|(_, modals)| modals.iter().any(|modal| modal.intersects(at)))
    })
}

/// The outer rect of the window with these `facts` in the desktop space the app's windows share; the inner one where the
/// outer is unknown.
fn desktop_place(ctx: &Context, facts: &viewports::Facts) -> Option<Rect> {
    let rect = facts.outer.or(facts.inner)?;
    let scale = super::host::desktop_scale_of(ctx, facts);
    Some(Rect::from_min_max(rect.min * scale, rect.max * scale))
}

/// The windows that own the palette `viewport` on Windows and whose app-modal layers it stays shown behind
/// ([`super::follow_inline_modals`]), each with the desktop rects of the layers that show in no window above the
/// palettes: the palette yields to one that covers it. A modal of such a window shows above the palettes only while no
/// other window holds the app's top modal, so the palette hides for it then.
fn stays_behind_modals(ctx: &Context, viewport: ViewportId) -> Vec<(ViewportId, Vec<Rect>)> {
    if PerViewport::<Record>::with_existing(ctx, viewport, |record| record.level == Some(WindowLevel::Palette)) != Some(true) {
        return Vec::new();
    }
    let owners = os_owners(ctx, viewport);
    shared(ctx, |shared| {
        let top = shared.app.modal;
        let stays = |owner: ViewportId| owners.contains(&owner) && top.is_none_or(|top| top == owner);
        shared.inline_modals.iter().filter(|(owner, _)| stays(*owner)).cloned().collect()
    })
}

/// Whether a Windows palette or owned tool without a modal of its own hides because an opener or OS owner is minimized.
/// Windows manages minimization for dialogs, and lifted layers follow their own visibility rules.
fn hides_with_minimized_owner(ctx: &Context, viewport: ViewportId) -> bool {
    let follows_owner =
        PerViewport::<Record>::with_existing(ctx, viewport, |record| follows_os_owner(record) && record.kind != Some(WindowKind::Dialog));
    if follows_owner != Some(true) || crate::runtime::overlay::app_modal_among(ctx, vec![viewport]).is_some() {
        return false;
    }
    // The integration reports all windows, including minimized owners whose own passes may not run.
    let reported = viewports::reported(ctx);
    let minimized = |window| reported.iter().any(|(id, facts)| *id == window && facts.minimized);
    out_of_sight(ctx, viewport, &minimized, &mut egui::ViewportIdSet::default())
}

/// Whether `window` is minimized or a minimized opener or OS owner hides it ([`out_of_sight`]). Only Windows hides the
/// windows a minimized one owns. A window's recorded facts tell it once its own pass ran in this frame. Until then a
/// window counts as minimized when those facts or the integration's report of it say so.
fn minimized_with_owner(ctx: &Context, window: ViewportId) -> bool {
    let frame = crate::runtime::egui::pass::root_frame_nr(ctx);
    let reported = viewports::reported(ctx);
    let minimized = |window: ViewportId| {
        let recorded = |record: &mut Record| (record.facts.is_some_and(|facts| facts.minimized), record.facts_frame == Some(frame));
        let (minimized, current) = PerViewport::<Record>::with_existing(ctx, window, recorded).unwrap_or_default();
        minimized || (!current && reported.iter().any(|(id, facts)| *id == window && facts.minimized))
    };
    minimized(window) || (os_of(ctx) == Os::Windows && out_of_sight(ctx, window, &minimized, &mut egui::ViewportIdSet::default()))
}

/// The window's chain of OS owners, starting with its immediate owner.
pub(super) fn os_owners(ctx: &Context, window: ViewportId) -> Vec<ViewportId> {
    owner_chain(ctx, window, |record| record.owner.filter(|_| record.has_os_owner))
}

/// The windows the window system keeps `window` above ([`Record::kept_above_owner`]). On Windows they are its chain of OS
/// owners ([`os_owners`]), the owners named by the builders of windows no mount opened included; a windowless root and a
/// closed window own none. On X11 a window marked as belonging to the root window has that one, and elsewhere no window
/// has any.
pub(super) fn owners_below(ctx: &Context, window: ViewportId) -> Vec<ViewportId> {
    let (os, windowless) = (os_of(ctx), super::windowless_root(ctx));
    // Only on Windows do the owners that builders name count.
    let open = if os == Os::Windows { viewports::reported(ctx) } else { Vec::new() };
    let has_window = |owner: &ViewportId| if *owner == ViewportId::ROOT { !windowless } else { open.iter().any(|(id, _)| id == owner) };
    owner_chain(ctx, window, |record| {
        let built = || record.built?.owner.filter(|owner| os == Os::Windows && has_window(owner));
        record.owner.filter(|_| record.kept_above_owner(os)).or_else(built)
    })
}

fn owner_chain(ctx: &Context, window: ViewportId, owner_of: impl Fn(&Record) -> Option<ViewportId>) -> Vec<ViewportId> {
    let mut owners = Vec::new();
    let mut current = window;
    while let Some(Some(owner)) = PerViewport::<Record>::with_existing(ctx, current, |record| owner_of(record)) {
        if owner == window || owners.contains(&owner) {
            break;
        }
        owners.push(owner);
        current = owner;
    }
    owners
}

/// A minimized OS owner hides the window even if it holds a modal. A modal otherwise keeps its window reachable.
/// Windows without a modal follow their popup opener and OS owners. The owners are those of [`owners_below`], so the
/// owner that a window's own builder names counts too.
fn out_of_sight(ctx: &Context, window: ViewportId, minimized: &impl Fn(ViewportId) -> bool, seen: &mut egui::ViewportIdSet) -> bool {
    if !seen.insert(window) {
        return false;
    }
    let owners = owners_below(ctx, window);
    if owners.iter().copied().any(minimized) {
        return true;
    }
    if crate::runtime::overlay::app_modal_among(ctx, vec![window]).is_some() {
        return false;
    }
    let opener = PerViewport::<Record>::with_existing(ctx, window, |record| record.opener.filter(|_| !record.lifted)).flatten();
    opener.is_some_and(|opener| opener != window && (minimized(opener) || out_of_sight(ctx, opener, minimized, seen)))
        || owners.into_iter().any(|owner| out_of_sight(ctx, owner, minimized, seen))
}

/// Whether `window` or an opener in its modal family holds a modal that opened in the same frame as `owner`'s top
/// modal or later, or holds a modal while `owner` holds none. The family stops at a popup beneath a modal.
pub(super) fn stands_above_layers(ctx: &Context, window: ViewportId, owner: ViewportId) -> bool {
    modal_family(ctx, window).into_iter().any(|window| crate::runtime::overlay::app_modal_among(ctx, vec![owner, window]) == Some(window))
}

/// Whether `viewport` is a palette window that the root window's layers hide ([`super::PalettesYield`]): first whether
/// the root window's app-modal layer hides it, then whether a popup of the root window or of a document window over
/// its window hides it, by its outer rect in the desktop space the app's windows share, as its last pass saw it. A
/// palette that stands above a window's layers ([`stands_above_layers`]) yields to none of that window's layers. A
/// popup window also inherits its opener's popup result while the window holds no modal of its own. A window that
/// shows one of those layers above the palettes ([`super::lift_layer`]) yields to none.
///
/// A palette that stays shown behind the modals of the window that owns it ([`stays_behind_modals`]) yields to such a
/// modal as to a popup: only while the modal covers it and shows in no window above it.
///
/// A document window at the palette level does not hide for these layers: it holds the document a dialog of the main
/// window may preview on, and a document view is too large to vanish under a menu. An app-modal layer shows above it
/// ([`super::lift_layer`]). Where it cannot, the document window stands as an ordinary window, with the modal's window
/// raised above it, as every palette does ([`WindowLevel::Palette`]), so the modal stays in front.
fn yields_to_root_layers(ctx: &Context, viewport: ViewportId) -> (bool, bool) {
    let (palette, opener, facts) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let palette = record.level == Some(WindowLevel::Palette) && !record.lifted && record.kind != Some(WindowKind::Document);
        (palette, record.opener, record.facts)
    });
    if !palette {
        return (false, false);
    }
    let opener_popup = opener.is_some_and(|opener| {
        opener != viewport && crate::runtime::overlay::app_modal_among(ctx, vec![viewport]).is_none() && yields_to_root_layers(ctx, opener).1
    });
    let at = facts.and_then(|facts| desktop_place(ctx, &facts));
    let (modal, root_popup, documents) = shared(ctx, |shared| {
        let documents = shared
            .document_popups
            .iter()
            .filter(|(_, rects)| rects.iter().any(|popup| at.is_none_or(|at| popup.intersects(at))))
            .map(|(document, _)| *document)
            .collect::<Vec<_>>();
        (shared.palettes_yield.modal, shared.palettes_yield.popup_covers(at), documents)
    });
    let behind = stays_behind_modals(ctx, viewport);
    let modal = modal && !behind.iter().any(|(owner, _)| *owner == ViewportId::ROOT);
    let covering = behind.into_iter().filter(|(_, rects)| rects.iter().any(|modal| at.is_none_or(|at| modal.intersects(at))));
    let yields_to_root = (modal || root_popup) && !stands_above_layers(ctx, viewport, ViewportId::ROOT);
    let popup = opener_popup
        || (root_popup && yields_to_root)
        || documents.into_iter().chain(covering.map(|(owner, _)| owner)).any(|window| !stands_above_layers(ctx, viewport, window));
    (modal && yields_to_root, popup)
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
/// focus back when it closes ([`close_popup`]). When a window that takes the focus opens, a frame in which no window has
/// the focus does not make the app away for [`super::FOCUS_HANDOFF_WAIT`].
pub(crate) fn show_popup(ctx: &Context, open: &PopupOpen<'_>, body: impl FnMut(&mut Ui)) {
    let opener = crate::runtime::egui::pass::current_viewport(ctx);
    let viewport = viewports::viewport_id(open.id);
    let under_modal = crate::runtime::overlay::popup_under_modal(ctx, open.id);
    let opening = PerViewport::<Record>::with(ctx, viewport, |record| {
        record.under_modal = under_modal;
        record.opener.replace(opener).is_none()
    });
    if opening && open.spec.takes_focus {
        let due = crate::runtime::egui::pass::now(ctx) + super::FOCUS_HANDOFF_WAIT;
        shared(ctx, |shared| {
            shared.focus_opening.retain(|(popup, _, _)| *popup != viewport);
            shared.focus_opening.push((viewport, due, false));
        });
    }
    // Native lookup needs a unique title on macOS and for persistent X11 popups with a known owner.
    let names_x11_popup = open.spec.owned && super::native::x11_opener(ctx, opener).is_some();
    let title = if os_of(ctx) == Os::Mac || names_x11_popup { format!("popup {:x}", open.id.value()) } else { String::new() };
    let mount = ViewportOpen {
        id: open.id,
        title: &title,
        size: open.rect.map(|rect| rect.size()),
        size_owner: SizeOwner::Caller,
        save: None,
        spec: open.spec,
        limits: (None, None),
        position: open.rect.map(|rect| rect.min),
        resizable: false,
        moved_by_app: false,
        fits_opener: false,
        app_modal: false,
    };
    show_viewport(ctx, &mount, body);
}

/// Sends the popup window of layer `id` to `rect` (desktop points) where it is not there already: a layer whose size
/// its pass measured is placed once that pass ran.
pub(crate) fn place_popup(ctx: &Context, id: Id, rect: Rect) {
    let viewport = viewports::viewport_id(id);
    let known = PerViewport::<Record>::with(ctx, viewport, |record| record.queued_geometry());
    if known.is_none_or(|known| differs(ctx, viewport, rect.min - known.min)) {
        act(ctx, viewport, WindowAction::SetOuterPosition(rect.min));
    }
    if known.is_none_or(|known| differs(ctx, viewport, rect.size() - known.size())) {
        act(ctx, viewport, WindowAction::SetInnerSize(rect.size()));
    }
    PerViewport::<Record>::with(ctx, viewport, |record| record.known = Some(rect));
}

/// The window the popup window `viewport` was opened from; `None` for any other window.
pub(crate) fn popup_opener(ctx: &Context, viewport: ViewportId) -> Option<ViewportId> {
    PerViewport::<Record>::with_existing(ctx, viewport, |record| record.popup_opener()).flatten()
}

/// Whether a popup window opened from `viewport`'s window, or from one of its popups, shows at the point `at` of that
/// window. Such a popup lies over the window, whichever of them has the focus. One that does not show or passes the pointer
/// to the windows behind it (a tooltip's) does not count ([`WindowHost::takes_pointer`]), nor does one without a reported
/// place: a popup in its first pass, and every popup where the platform reports no window places (Wayland).
pub(crate) fn under_popup(ctx: &Context, viewport: ViewportId, at: Pos2) -> bool {
    // The open popup windows, each with the window it was opened from.
    let mut popups: SmallVec<[(ViewportId, ViewportId); 4]> = SmallVec::new();
    PerViewport::<Record>::each_viewport(ctx, |window, record| popups.extend(record.popup_opener().map(|opener| (window, opener))));
    if popups.is_empty() {
        return false;
    }
    let host = WindowHost::of(ctx);
    let Some(point) = host.place(viewport).map(|place| place.to_desktop(at)) else { return false };
    let opener_of = |window: ViewportId| popups.iter().find(|(popup, _)| *popup == window).map(|(_, opener)| *opener);
    let opened_here =
        |popup: ViewportId| std::iter::successors(opener_of(popup), |window| opener_of(*window)).take(popups.len()).any(|window| window == viewport);
    let lies_there = |popup: ViewportId| host.place(popup).is_some_and(|place| place.inside(point).is_some());
    popups.iter().any(|&(popup, _)| opened_here(popup) && lies_there(popup) && host.takes_pointer(popup))
}

/// Keeps the OS focus in the running viewport, the opener of the popup window of layer `id`, which opened without it: the
/// popup window hands back the focus a press in it, or the window system, gave it, unless its layer needs the keys
/// (`need`). It hands the focus back once for each time it gets the focus or a press, so a control the user moves to with
/// the keyboard inside the popup keeps the keys, and once more when the focus goes from a text field in it to the list. A
/// press that leaves the layer needing the keys brings its window the focus where the window system did not, and so does a
/// text field in it that takes the focus (the search field of a list, as the list opens). Neither moves while a native
/// dialog holds the input, the app is inactive, a modal blocks the opener or a minimized window hides it.
///
/// A window system can report the focus frames before the press that moved it, so the popup window keeps a focus it got
/// without a press for [`super::FOCUS_PRESS_WAIT`]. While the focus is on its way between the two windows, a frame in
/// which neither reports it does not make the app away for [`super::FOCUS_HANDOFF_WAIT`].
pub(crate) fn keep_focus_in_opener(ctx: &Context, id: Id, need: KeyNeed) {
    let opener = crate::runtime::egui::pass::current_viewport(ctx);
    let viewport = viewports::viewport_id(id);
    let has_focus = |window: ViewportId| {
        PerViewport::<Record>::with_existing(ctx, window, |record| record.facts.is_some_and(|facts| facts.focus_reported)).unwrap_or(false)
    };
    let (at_opener, at_popup) = (has_focus(opener), has_focus(viewport));
    let now = crate::runtime::egui::pass::now(ctx);
    let due = now + super::FOCUS_HANDOFF_WAIT;
    let takes = opener_takes_keys(ctx, need);
    let unsettled = need == KeyNeed::Unsettled;
    let (left, owes, wants) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let had_focus = std::mem::replace(&mut record.popup_had_focus, at_popup);
        let left = (std::mem::replace(&mut record.opener_had_focus, at_opener) || had_focus) && !at_opener && !at_popup;
        let before = std::mem::replace(&mut record.key_need, need);
        let settled = before == KeyNeed::Unsettled && !unsettled;
        let typed = before == KeyNeed::Typing && takes;
        let asks = settled || (need == KeyNeed::Typing && before != KeyNeed::Typing);
        record.wants_focus = (record.wants_focus || asks) && !at_popup && !takes && !unsettled;
        let since =
            if unsettled || settled || typed { Some(now) } else { record.owes_focus.or((!had_focus).then_some(now + super::FOCUS_PRESS_WAIT)) };
        record.owes_focus = since.filter(|_| at_popup && (takes || unsettled));
        (left, record.owes_focus.filter(|_| takes), record.wants_focus)
    });
    if left {
        shared(ctx, |shared| {
            shared.focus_opening.retain(|(popup, _, _)| *popup != viewport);
            shared.focus_opening.push((viewport, due, false));
        });
    }
    let to = match owes {
        Some(at) if now < at => {
            crate::runtime::egui::repaint::request_after(ctx, opener, at - now);
            return;
        }
        Some(_) => opener,
        None if wants && at_opener => viewport,
        None => return,
    };
    if crate::runtime::frame::external_modal_open(ctx)
        || reported_inactive(ctx)
        || active_now(ctx) == Some(false)
        || crate::runtime::overlay::modal_viewport(ctx, opener).is_some()
        || minimized_with_owner(ctx, crate::runtime::egui::root::target(ctx, opener))
    {
        return;
    }
    if act(ctx, to, WindowAction::Focus) {
        PerViewport::<Record>::with(ctx, viewport, |record| (record.owes_focus, record.wants_focus) = (None, false));
        shared(ctx, |shared| shared.focus_handoff = Some((Some(to), due)));
    }
}

/// Keeps the popup windows of each palette, and the windows shown from inside them, in front of the palette and in the
/// order they last came forward in, a window shown from another above it. The window system puts a palette in front of
/// its own popups when a press or the focus reaches it or the app raises it, as they share a level. Runs at the end of
/// the root pass. `windows` lists the windows shown through mounts and the root window, if any. `stacked` also lists
/// the windows the app opened with egui itself.
///
/// What one frame's output tells several windows reaches them in no set order, so one window of a palette comes in front
/// in each frame, the lowest covered one first, and the ones above it follow. None takes the focus. Nothing is sent to a
/// window the window system keeps above the one beneath it or that stands at another level, nor while another app or a
/// native dialog is in front. If a discarded pass left out a window, restacking waits for its replacement pass.
pub(super) fn stack_popups(ctx: &Context, windows: &[ViewportId], stacked: &[ViewportId]) {
    if shared(ctx, |shared| !shared.left_out.is_empty()) {
        return;
    }
    let times = |window: ViewportId| {
        PerViewport::<Record>::with_existing(ctx, window, |record| (record.in_front_since, record.came_forward.max(record.pressed_in)))
    };
    let came = |window: ViewportId| {
        let (since, forward) = times(window)?;
        since.map(|since| forward.map_or(since, |forward| since.max(forward)))
    };
    let owner_of = |window: ViewportId| PerViewport::<Record>::with_existing(ctx, window, |record| record.owner).flatten();
    let of_popup = |window: ViewportId| owner_of(window).is_some_and(|owner| in_popup(ctx, window, owner));
    let shown: Vec<(ViewportId, u64)> =
        windows.iter().filter(|window| of_popup(**window)).filter_map(|window| Some((*window, came(*window)?))).collect();
    let mut stack = shared(ctx, |shared| std::mem::take(&mut shared.popup_stack));
    stack.retain(|(window, _)| shown.iter().any(|(id, _)| id == window));
    if shown.is_empty() {
        return;
    }
    let opened = shown.iter().filter(|(window, _)| stack.iter().all(|(id, _)| id != window)).copied();
    let known = stack.iter().filter_map(|held| shown.iter().find(|(id, _)| *id == held.0).filter(|now| **now != *held).copied());
    let mut forward: Vec<(ViewportId, u64)> = known.chain(opened).collect();
    forward.sort_by_key(|(_, at)| *at);
    for (window, at) in forward {
        // The windows shown from inside it stay above it.
        let (inside, others): (Vec<_>, Vec<_>) =
            stack.into_iter().filter(|(id, _)| *id != window).partition(|(id, _)| owner_chain(ctx, *id, |record| record.owner).contains(&window));
        stack = others;
        stack.push((window, at));
        stack.extend(inside);
    }
    let blocked = crate::runtime::frame::external_modal_open(ctx) || shared(ctx, |shared| shared.app.away) || reported_inactive(ctx);
    if !blocked {
        // The root's listing has a window the app opened with egui itself only from the frame after its first pass.
        let mut stacked = stacked.to_vec();
        let frame = crate::runtime::egui::pass::root_frame_nr(ctx);
        PerViewport::<Record>::each_viewport(ctx, |window, record| {
            if record.kind.is_none() && record.facts_frame == Some(frame) && window != ViewportId::ROOT && !stacked.contains(&window) {
                stacked.push(window);
            }
        });
        raise_covered_popups(ctx, windows, &stacked, &mut stack, times, of_popup);
    }
    shared(ctx, |shared| shared.popup_stack = stack);
}

/// Brings the lowest covered window of each palette in `stack` in front ([`stack_popups`]), unless a press, the focus or
/// an app raise brought a shown topmost window outside that palette's family forward after the window that covers it.
/// In the same root frame, the window that reports focus takes precedence over one that does not.
/// `times` gives the root frame in which a window last appeared, took its level or was restacked, and the frame of its
/// last press, focus gain or app raise. `of_popup` identifies popup windows and windows shown from inside them.
fn raise_covered_popups(
    ctx: &Context,
    windows: &[ViewportId],
    stacked: &[ViewportId],
    stack: &mut [(ViewportId, u64)],
    times: impl Fn(ViewportId) -> Option<(Option<u64>, Option<u64>)>,
    of_popup: impl Fn(ViewportId) -> bool,
) {
    let frame = crate::runtime::egui::pass::root_frame_nr(ctx);
    let focused = |record: &Record| record.focus_in_pass == Some(true);
    let topmost = |window: ViewportId| applied_level(ctx, window) == egui::WindowLevel::AlwaysOnTop;
    let palette_of = |window: ViewportId| owner_chain(ctx, window, |record| record.owner).into_iter().find(|owner| !of_popup(*owner));
    let mut settled: Vec<ViewportId> = Vec::new();
    for at in 0..stack.len() {
        let (window, own) = stack[at];
        let Some(palette) = palette_of(window).filter(|palette| topmost(window) && !settled.contains(palette)) else { continue };
        // The root frame in which `beneath` came in front of the window, if it did. One that appeared or took its level in
        // the window's own frame may stand above it; a press or a focus of that frame came before the window did.
        let covered_in = |beneath: ViewportId| {
            let (leveled, forward) = times(beneath)?;
            let since = leveled.filter(|since| *since >= own).max(forward.filter(|since| *since > own))?;
            let has_focus = PerViewport::<Record>::with_existing(ctx, beneath, |record| focused(record)) == Some(true);
            Some((since, has_focus))
        };
        let kept_above = owners_below(ctx, window);
        let family = stack[..at].iter().map(|(below, _)| *below).filter(|below| palette_of(*below) == Some(palette));
        let beneath = std::iter::once(palette).chain(family).filter(|below| topmost(*below) && !kept_above.contains(below));
        let Some((covered, covering_focused)) = beneath.filter_map(covered_in).max() else { continue };
        settled.push(palette);
        // A repair here would also cover a topmost window that a press, the focus or the app brought forward since.
        let elsewhere = |other: &ViewportId| *other != palette && palette_of(*other) != Some(palette) && topmost(*other);
        let newer = |other: &ViewportId| {
            PerViewport::<Record>::with_existing(ctx, *other, |record| {
                let shown = record.in_front_since.is_some() || (!windows.contains(other) && !record.hidden_by_app());
                let forward = record.came_forward.max(record.pressed_in);
                if shown && forward == Some(covered) && focused(record) && !covering_focused {
                    // It stays the later one when the focus moves on.
                    record.last_of_frame = Some(covered);
                }
                shown && (forward > Some(covered) || (forward == Some(covered) && record.last_of_frame == forward))
            }) == Some(true)
        };
        if stacked.iter().any(|other| elsewhere(other) && newer(other)) {
            continue;
        }
        // On Windows a window that leaves the topmost level takes the windows it owns and its owners out of it too.
        let linked = |other: &ViewportId| topmost(*other) && (kept_above.contains(other) || owners_below(ctx, *other).contains(&window));
        if os_of(ctx) == Os::Windows && windows.iter().any(linked) {
            continue;
        }
        if covered < frame {
            stack[at].1 = frame;
            PerViewport::<Record>::with(ctx, window, |record| record.in_front_since = Some(frame));
            restack(ctx, window, egui::WindowLevel::AlwaysOnTop);
            super::note_raised(ctx, window, egui::WindowLevel::AlwaysOnTop);
        }
        // This window comes in front in the next frame, or the one above it does.
        crate::runtime::egui::repaint::request_of(ctx, ViewportId::ROOT);
    }
}

/// The layer `id` is hidden: when it showed in a popup window that still has the OS focus, the window it was opened
/// from takes the focus back, unless a native dialog holds the input or that window is minimized or hidden by a minimized
/// one ([`minimized_with_owner`]). A focus still on its way to the popup window, which has not reported one since it
/// opened, is settled at the end of the frame ([`settle_owed_focus`]), and so is the focus of one that closes while the
/// system reports the app inactive. Once per close; a layer that never showed in a popup does nothing.
pub(crate) fn close_popup(ctx: &Context, id: Id) {
    let viewport = viewports::viewport_id(id);
    let now = crate::runtime::egui::pass::now(ctx);
    let opening = shared(ctx, |shared| {
        shared.forget_kept(viewport);
        let opening = shared.focus_opening.iter().any(|(popup, due, had)| *popup == viewport && now < *due && !had);
        shared.focus_opening.retain(|(popup, _, _)| *popup != viewport);
        opening
    });
    let closed = PerViewport::<Record>::with_existing(ctx, viewport, |record| {
        let focused = record.facts.is_some_and(|facts| facts.focus_reported);
        record.opener.take().map(|opener| (opener, focused))
    });
    let Some((opener, focused)) = closed.flatten() else { return };
    if focused {
        // The facts can be older than the native dialog or the minimized window: the popup window has no focus to give back.
        if crate::runtime::frame::external_modal_open(ctx) || minimized_with_owner(ctx, crate::runtime::egui::root::target(ctx, opener)) {
            return;
        }
        // The popup window can report a focus it lost to another app. The window the user comes back to keeps the focus.
        if active_now(ctx) == Some(false) {
            return;
        }
        if reported_inactive(ctx) {
            shared(ctx, |shared| shared.focus_owed.push((opener, Some((viewport, shared.activity_reports)))));
            crate::runtime::egui::repaint::request_of(ctx, ViewportId::ROOT);
            return;
        }
        act(ctx, opener, WindowAction::Focus);
        shared(ctx, |shared| shared.focus_handoff = Some((Some(opener), now + super::FOCUS_HANDOFF_WAIT)));
    } else if opening {
        shared(ctx, |shared| shared.focus_owed.push((opener, None)));
    }
}

/// Gives the focus that was on its way to popup windows closed in this frame ([`close_popup`]) to the popup windows they
/// were opened from (a submenu's to its menu), which would otherwise close as if the user had left the app. A popup window
/// that had the focus and closed under an old report of an inactive app gives it to the window it was opened from, popup
/// or not. `open` are the app's open windows. The end of the frame decides it, when each window's own pass has read its
/// focus and every popup window that opens or closes in the frame is known. The focus stays where it is when the opener
/// closed too, when the opener of a popup window that had no focus yet is no popup window, when the user presses another
/// window, when another popup window is taking the focus, when a window the popup was not opened from has it, when a native
/// dialog holds the input, or when the system reports the app inactive. When the app became active after the report under
/// which the popup window closed, the next root pass decides with a new report. The window of a modal that blocks the
/// opener gets the focus in its place. A minimized window, or one that a minimized opener or OS owner hides, gets none: the
/// focus would restore it.
pub(super) fn settle_owed_focus(ctx: &Context, open: &[ViewportId]) {
    let mut owed = shared(ctx, |shared| std::mem::take(&mut shared.focus_owed));
    // A native dialog is none of the `open` windows, so its focus shows in none of their reports.
    let native_dialog = crate::runtime::frame::external_modal_open(ctx);
    // The user can have switched to another app since the report this root pass began with.
    if owed.is_empty() || native_dialog || active_now(ctx) == Some(false) {
        return;
    }
    if reported_inactive(ctx) {
        let reports = shared(ctx, |shared| shared.activity_reports);
        owed.retain(|(_, had)| had.is_some_and(|(_, at)| at == reports));
        if !owed.is_empty() {
            shared(ctx, |shared| shared.focus_owed.extend(owed));
            crate::runtime::egui::repaint::request_of(ctx, ViewportId::ROOT);
        }
        return;
    }
    let now = crate::runtime::egui::pass::now(ctx);
    let frame = crate::runtime::egui::pass::root_frame_nr(ctx);
    let (opening, pressed) = shared(ctx, |shared| {
        let waiting = shared.focus_opening.iter().filter(|(popup, due, _)| open.contains(popup) && now < *due);
        let opening: Vec<ViewportId> = waiting.map(|(popup, _, _)| *popup).collect();
        // The presses of this root frame and the last.
        let recent = shared.presses.iter().filter(|(_, _, (at, _))| at + 1 >= frame);
        let pressed: Vec<ViewportId> = recent.map(|(window, _, _)| *window).collect();
        (opening, pressed)
    });
    // A deferred window can have taken the focus since its own last pass.
    let listed = viewports::reported(ctx);
    // Only an open popup window has an opener.
    let opener_of = |window: ViewportId| PerViewport::<Record>::with_existing(ctx, window, |record| record.opener).flatten();
    for (opener, had) in owed.into_iter().filter(|(opener, had)| open.contains(opener) && (had.is_some() || opener_of(*opener).is_some())) {
        let mut openers = Vec::new();
        let mut next = Some(opener);
        while let Some(window) = next.filter(|window| !openers.contains(window)) {
            openers.push(window);
            next = opener_of(window);
        }
        let has_focus = |window: &ViewportId| super::newest_facts(ctx, *window, &listed).is_some_and(|facts| facts.focus_reported);
        // The closed popup window's last report of the focus is no other window's. One that opened again since counts.
        let closed = had.map(|(popup, _)| popup).filter(|popup| opener_of(*popup).is_none());
        let mut others = open.iter().filter(|window| !openers.contains(window) && closed != Some(**window));
        let elsewhere = others.any(|window| opening.contains(window) || has_focus(window));
        let to = crate::runtime::overlay::modal_viewport_among(ctx, opener, open).unwrap_or(opener);
        if minimized_with_owner(ctx, crate::runtime::egui::root::target(ctx, to))
            || elsewhere
            || pressed.iter().any(|window| ![to, opener].contains(window) && open.contains(window))
        {
            continue;
        }
        act(ctx, to, WindowAction::Focus);
        shared(ctx, |shared| shared.focus_handoff = Some((had.map(|_| to), now + super::FOCUS_HANDOFF_WAIT)));
    }
}

/// On first open, place an unplaced dialog over its owner. Use the display's work area if the platform reports one,
/// or the whole display otherwise. Keep a saved spot within those bounds. If only part of the saved dialog overlaps
/// those bounds, move it just far enough to show the whole dialog, or its top-left corner if the dialog is too large.
/// A saved dialog with no visible overlap opens over its owner. `size` is the inner size the dialog opens at, and
/// `frame` what its native frame adds to it ([`frame_around`]). `saved` is where the saved dialog lay: its corner, and
/// the size it covered there, which differs from `size` on a monitor of another scale.
pub(crate) fn dialog_position(owner: Option<Rect>, display: Option<Rect>, size: Option<Vec2>, frame: Vec2, saved: Option<Rect>) -> Option<Pos2> {
    let (Some(owner), Some(size)) = (owner, size) else { return saved.map(|saved| saved.min) };
    let on_display = |at: Pos2, screen: Rect| at.clamp(screen.min, screen.min.max(screen.max - size - frame));
    if let Some(saved) = saved.filter(|saved| display.is_none_or(|screen| saved.intersect(screen).is_positive())) {
        return Some(display.map_or(saved.min, |screen| on_display(saved.min, screen)));
    }
    let at = owner.center() - size * 0.5;
    Some(display.map_or(at, |screen| on_display(at, screen)))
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

/// The normal geometry a window opens at, in points at the interface zoom.
#[derive(Clone, Copy)]
struct OpeningGeometry {
    /// The inner size.
    size: Vec2,
    /// The outer top-left corner, where the platform gives positions.
    pos: Option<Pos2>,
    /// Whether the window was maximized.
    maximized: bool,
    /// The monitor scale used for `pos`.
    scale: f32,
    /// The size the window covered when it was saved, at `scale`: `size` before today's limits and displays changed it.
    covered: Vec2,
}

/// Fits saved geometry to the current display layout once, before the viewport opens.
fn saved_geometry(ctx: &Context, open: &ViewportOpen<'_>, opened: bool) -> Option<OpeningGeometry> {
    let saved = saved_placement(ctx, open.save?)?.repaired()?;
    let positions = base_shell(ctx).window_positions();
    // The store keeps points at zoom 1; the window is opened and placed in points at the interface zoom.
    let zoom = ctx.zoom_factor();
    let covered = Vec2::from(saved.normal.size) / zoom;
    let placement = if opened {
        saved
    } else {
        // `place` works in the store's points, and the window's limits and its owner's size are in egui points.
        let min = open.limits.0.map_or([1.0; 2], |min| (min * zoom).into());
        let owner = viewports::current(ctx);
        let owner_size = owner.inner.or(owner.outer).map(|rect| rect.size());
        let size = restored_size(open.spec.kind, covered, open.limits, owner_size) * zoom;
        let mut saved = saved;
        saved.normal.size = size.into();
        let defaults = Defaults::new(saved.normal.size, min).with_no_position(!positions);
        place(Some(&saved), &monitors(ctx), None, &defaults)
    };
    let pos = placement.position().filter(|_| positions).map(|pos| Pos2::from(pos) / zoom);
    let size = Vec2::from(placement.normal.size) / zoom;
    Some(OpeningGeometry { size, pos, maximized: placement.maximized, scale: placement.scale, covered })
}

/// What a native frame takes around a window's inner size at least, in points: a title bar and the borders, as the
/// desktop OS with the tallest one draws them at 100 %. Kept where the opener's own frame says less, because an
/// opener that draws its frame itself reports none (or only the overhang of a maximized window).
const NATIVE_FRAME: Vec2 = Vec2::new(16.0, 39.0);

/// What the frame of a window drawn as `chrome` adds to its inner size, when the window opens from `opener` with these
/// `facts`, in the points of those facts. A native frame counts as the opener's own where the opener has a native one
/// too, else as at least [`NATIVE_FRAME`]. A window that draws its own frame has none around it.
fn frame_around(ctx: &Context, opener: ViewportId, facts: &viewports::Facts, chrome: WindowChrome) -> Vec2 {
    if chrome != WindowChrome::Native {
        return Vec2::ZERO;
    }
    let measured = facts.outer.zip(facts.inner).map_or(Vec2::ZERO, |(outer, inner)| (outer.size() - inner.size()).max(Vec2::ZERO));
    // A root over the desktop reports a native frame, and has none to measure.
    let framed = window_info(ctx, opener, &base_shell(ctx)).chrome == WindowChrome::Native && !lies_over_desktop(ctx, opener);
    // The interface zoom does not scale the native frame.
    let zoom = facts.zoom.unwrap_or_else(|| ctx.zoom_factor()).max(f32::EPSILON);
    if framed { measured } else { measured.max(NATIVE_FRAME / zoom) }
}

/// The place a window that fits its opener ([`ViewportOpen::fits_opener`]) first opens at when nothing is saved and
/// the caller gives no position: its opening size at the opener's place, fitted to the opener's monitor as a saved
/// placement is (`place`), so a window as large as a maximized opener does not run off the screen. The fit is of the
/// outer rect: a window with a native frame counts a frame around its size ([`frame_around`]); a window that draws its
/// own frame opens at the opener's inner corner, as its outer rect is its inner one. Where the platform gives no window
/// positions (Wayland) the opener reports no rect: the size stays as it is unless it fits no listed monitor
/// ([`fitted_to_a_monitor`]). `None` (the system places the window) where the opener has not reported its place or the
/// platform lists no monitor. The fit is in points at zoom 1, as the monitors' areas are at their scales.
fn opening_geometry(ctx: &Context, open: &ViewportOpen<'_>, chrome: WindowChrome) -> Option<OpeningGeometry> {
    let at = |size: Vec2, pos, scale| OpeningGeometry { size, pos, maximized: false, scale, covered: size };
    if !open.fits_opener || open.position.is_some() {
        return None;
    }
    // The window's own sizes are in points at the current zoom, and its opener's rects at the zoom they were recorded at.
    let zoom = ctx.zoom_factor().max(f32::EPSILON);
    let size = open.size? * zoom;
    let min = open.limits.0.map_or(Vec2::splat(1.0), |min| min * zoom);
    let opener = crate::runtime::egui::pass::current_viewport(ctx);
    let facts = PerViewport::<Record>::with(ctx, opener, |record| record.facts)?;
    let positions = base_shell(ctx).window_positions();
    let monitors = monitors(ctx);
    if monitors.is_empty() {
        return None;
    }
    let Some(inner) = facts.inner else {
        // A platform that gives positions and whose opener has not reported a rect yet is not fitted: the opener's
        // place is not known, so nothing says which monitor the window belongs on.
        if positions {
            return None;
        }
        return fitted_to_a_monitor(size, min, &facts, &monitors).map(|size| at(size / zoom, None, 1.0));
    };
    let outer = facts.outer.unwrap_or(inner);
    let scale = scale_of(ctx, &facts)?;
    let recorded = facts.zoom.unwrap_or(zoom);
    let to_px = recorded * scale;
    let outer_px = Rect::from_min_max(outer.min * to_px, outer.max * to_px);
    let monitor = monitor_of(&monitors, outer_px)?;
    let frame = frame_around(ctx, opener, &facts, chrome) * recorded;
    let corner = if chrome == WindowChrome::Native { outer.min } else { inner.min };
    let mut opening = Placement::new((size + frame).into(), scale);
    opening.position_px = Some([(corner.x * to_px).round() as i32, (corner.y * to_px).round() as i32]);
    opening.monitor = Some(monitor.key.clone());
    let defaults = Defaults::new(opening.normal.size, (min + frame).into()).with_no_position(!positions);
    let placed = place(Some(&opening), &monitors, None, &defaults);
    let size = (Vec2::from(placed.normal.size) - frame).max(Vec2::splat(1.0));
    Some(at(size / zoom, placed.position().filter(|_| positions).map(|pos| Pos2::from(pos) / zoom), placed.scale))
}

/// Where the opener's place is unknown: `size` as it is when it fits the work area of some listed monitor, measured
/// in points at the opener's reported scale (the scale of the primary monitor, with none reported). Else `size`
/// fitted to the largest such area, no smaller than `min` unless the area is. The window can open on any monitor
/// then, so only a size no monitor holds is shrunk. `None` leaves the size alone. The sizes are in points at zoom 1.
fn fitted_to_a_monitor(size: Vec2, min: Vec2, facts: &viewports::Facts, monitors: &[Monitor]) -> Option<Vec2> {
    let primary = monitors.iter().find(|monitor| monitor.pos_px == [0, 0]).or(monitors.first())?;
    let scale = facts.native_scale.filter(|scale| scale.is_finite() && *scale > 0.0).unwrap_or(primary.scale.max(f32::EPSILON));
    let areas = monitors.iter().map(|monitor| {
        let (_, px) = monitor.work_px.unwrap_or((monitor.pos_px, monitor.size_px));
        Vec2::new(px[0] as f32, px[1] as f32) / scale
    });
    if areas.clone().any(|area| size.x <= area.x && size.y <= area.y) {
        return None;
    }
    let room = areas.max_by(|a, b| (a.x * a.y).total_cmp(&(b.x * b.y)))?;
    Some(size.min(room).max(min.min(room)).max(Vec2::splat(1.0)))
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
        && PerViewport::<Record>::with(ctx, viewports::viewport_id(id), |record| record.kind.is_some() && !record.has_reported_place)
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

/// In the window's own pass, changed axes of its reported place update the known geometry. Unchanged axes keep
/// their last command, which the report may not have acknowledged yet. Minimized, maximized and full-screen
/// reports update the window state and leave its normal geometry available.
/// On a platform that tells no window position (Wayland) the place is the pass's content rect at the origin: its size
/// is known, and its corner is never sent ([`keep_placed`]).
fn note_seen(ctx: &Context, viewport: ViewportId, facts: &viewports::Facts) {
    let positionless = || (!base_shell(ctx).window_positions()).then(|| content_room(ctx)).flatten();
    let held = facts.minimized || facts.maximized || facts.fullscreen;
    let place = place_of(facts).or_else(|| positionless().map(|room| Rect::from_min_size(Pos2::ZERO, room.size())));
    let scale = super::host::scale_of(ctx, facts);
    let zoom = facts.zoom.unwrap_or_else(|| ctx.zoom_factor());
    PerViewport::<Record>::with(ctx, viewport, |record| {
        record.seen_scale = scale;
        // A change of the interface zoom changes the window's size in points while its pixels stay. That is no resize
        // by the user: until the user has resized it, its caller gives its size anew, and the window is not yet seen
        // standing there.
        if record.seen_zoom.is_some_and(|seen| seen != zoom) && !record.user_sized {
            record.given_size = None;
            record.settled = None;
        }
        record.seen_zoom = Some(zoom);
        record.known_held = held;
        record.has_reported_place |= place.is_some();
        let Some(place) = place.filter(|_| !held) else { return };
        let outer = facts.outer.is_some();
        let gained_outer = outer && !record.seen_outer;
        record.seen_outer = outer;
        if record.seen != Some(place) || gained_outer {
            let track_origin = outer || record.commanded_outer.is_none();
            // The first outer rect can still describe the place before a command. While acquiring it, compare the
            // inner origins as well so a change in the reported frame of reference alone cannot displace the move.
            let adopt_outer = gained_outer && record.commanded_outer.is_none();
            let inner_origin = facts.inner.map_or(place.min, |inner| inner.min);
            let known = match (record.seen, record.known) {
                (Some(seen), Some(known)) => {
                    let (mut pos, mut size) = (known.min, known.size());
                    for axis in 0..2 {
                        let changed = place.min[axis] != seen.min[axis] && (!gained_outer || inner_origin[axis] != seen.min[axis]);
                        if adopt_outer || (track_origin && changed) {
                            pos[axis] = place.min[axis];
                        }
                        if place.size()[axis] != seen.size()[axis] {
                            size[axis] = place.size()[axis];
                        }
                    }
                    Rect::from_min_size(pos, size)
                }
                _ => Rect::from_min_size(record.commanded_outer.filter(|_| !outer).unwrap_or(place.min), place.size()),
            };
            if outer && record.commanded_outer.is_some_and(|pos| pos != known.min) {
                record.commanded_outer = None;
            }
            record.seen = Some(place);
            record.known = Some(known);
        }
    });
}

/// Sends the window to the caller's position `pos` and inner size `size` where they differ from its known place by
/// more than rounding. Nothing goes out while a move gesture moves the window (it sends the window's place itself),
/// nor while the window is minimized, maximized or full screen, when a caller keeps its normal place: as its latest
/// facts tell, or as its own pass saw it at its known place. The latest position and size commands in this root
/// frame take precedence over reports when comparing requested geometry. The facts the root's input lists for a
/// child window can be passes older than the window's own pass; sending a maximized window its
/// normal place on their word moved it, and winit on Windows takes a window that is moved out of the maximized state
/// (wordcraft#8838).
fn keep_placed(ctx: &Context, viewport: ViewportId, pos: Option<Pos2>, size: Option<Vec2>) -> bool {
    let (known, held) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let state = record.facts.is_some_and(|facts| facts.minimized || facts.maximized || facts.fullscreen);
        (record.queued_geometry(), state || record.known_held || record.moved_pointer.is_some())
    });
    let Some(known) = known.filter(|_| !held) else { return false };
    let placed = pos.is_none_or(|pos| {
        base_shell(ctx).window_positions() && (!differs(ctx, viewport, pos - known.min) || act(ctx, viewport, WindowAction::SetOuterPosition(pos)))
    });
    let sized =
        size.filter(|size| differs(ctx, viewport, *size - known.size())).is_none_or(|size| act(ctx, viewport, WindowAction::SetInnerSize(size)));
    placed && sized
}

/// After the window's pass, sends it to position `pos` and inner size `size`, within its size limits, where they differ
/// from where it goes: its known place with the latest position and size sent in this root frame ([`keep_placed`]).
/// Returns whether all requested geometry could be applied and the clamped size, if given.
pub(super) fn keep_merged(ctx: &Context, viewport: ViewportId, pos: Option<Pos2>, size: Option<Vec2>) -> (bool, Option<Vec2>) {
    let (min, max) = PerViewport::<Record>::with(ctx, viewport, |record| (record.min_size, record.max_size));
    let size = size.map(|size| size.min(max.unwrap_or(Vec2::INFINITY)).max(min.unwrap_or(Vec2::ZERO)));
    (keep_placed(ctx, viewport, pos, size), size)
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

/// Whether the user resized the window: it stood at the size it was given and then, at the same scale and interface
/// zoom, at another (`note_seen` gives the size anew when the zoom changes).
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
    at_recorded(ctx, viewport, facts, true)
}

/// `facts` at the recorded geometry, optionally overlaying the latest queued commands.
pub(super) fn at_recorded(ctx: &Context, viewport: ViewportId, facts: viewports::Facts, queued: bool) -> viewports::Facts {
    let (known, seen_outer) =
        PerViewport::<Record>::with(ctx, viewport, |record| (if queued { record.queued_geometry() } else { record.known }, record.seen_outer));
    if facts.minimized {
        return viewports::Facts { inner: known, outer: known.filter(|_| seen_outer), ..facts };
    }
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
