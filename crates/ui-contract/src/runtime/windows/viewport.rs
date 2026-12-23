//! Viewport mounts: opening a mount's OS viewport and its close requests.

use super::host::{Spot, monitors, scale_of};
use super::native::{WindowAction, act, keep_borderless, native_of, route_hit_test};
use super::placement::{content_room, record_placement, saved_placement};
use super::shell::{app_id, base_shell, os_of, refresh, shell_of, window_icon, window_info};
use super::spec::{WindowLevel, WindowSpec, frame_of_spec, owned_by_opener};
use super::{Record, in_family, modal_family, refuse_close_under_modal, shared};
use crate::runtime::egui::viewports;
use crate::runtime::frame::PerViewport;
use craft_behavior::Monitor;
use craft_behavior::placement::{Defaults, Placement, monitor_of, place};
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
    /// Whether the caller keeps the window at `size` once it opened: a placed window or one sized by its content does;
    /// a resizable window's size is the user's.
    pub follows_size: bool,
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

/// Opens the OS viewport of a mount and runs `body` once for each pass it gets: with the saved placement, the OS
/// close request turned into a request to the container, and the placement saved after the pass.
///
/// The window opens at the caller's place (saved, placed or measured). From then on the window has two writers, the
/// OS and the caller, and only one writes at a time: a caller's place goes out as a command only where it differs
/// from the place the window is known at ([`keep_placed`]), and the OS's moves and resizes become the known place
/// that the caller records. A caller that follows the window so never sends it its own place back a pass late. A
/// resizable window's size goes out only to open it (`ViewportOpen::follows_size`).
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
    let (size, pos, saved_maximized, saved_scale) = saved_geometry(ctx, open, opened)
        .or_else(|| (!opened).then(|| opening_geometry(ctx, open, chrome)).flatten())
        .map_or((open.size, None, false, 1.0), |(size, pos, maximized, scale)| (Some(size), pos, maximized, scale));
    let user_moves_dialog = spec.kind == WindowKind::Dialog && open.position.is_none() && !open.moved_by_app;
    let pos = if user_moves_dialog && !opened && base_shell(ctx).window_positions() {
        // The owner's facts as its begin hook recorded them, with the zoom its rects were measured at.
        let owner_viewport = crate::runtime::egui::pass::current_viewport(ctx);
        let owner = PerViewport::<Record>::with(ctx, owner_viewport, |record| record.facts).unwrap_or_else(|| viewports::current(ctx));
        // The dialog's size is in points at the current interface zoom; the owner's rect and the display are taken there.
        let zoom = ctx.zoom_factor().max(f32::EPSILON);
        let to_current = owner.zoom.unwrap_or(zoom) / zoom;
        let owner_rect = owner.inner.or(owner.outer).map(|rect| Rect::from_min_max(rect.min * to_current, rect.max * to_current));
        let (display, pos) = super::host::monitor_of(ctx, &owner).map_or((None, pos), |monitor| {
            let scale = (monitor.scale * zoom).max(f32::EPSILON);
            let to_owner = saved_scale.max(f32::EPSILON) * zoom / scale;
            (Some(monitor.work_points_at(scale)), pos.map(|pos| pos * to_owner))
        });
        dialog_position(owner_rect, display, size, pos)
    } else {
        pos.or(open.position)
    };
    if opened {
        // A remembered position initializes a dialog once. Sending it back during an OS drag pins the window.
        keep_placed(ctx, viewport, pos.filter(|_| !user_moves_dialog), size.filter(|_| open.follows_size));
    }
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
    let (standing, owned, builder_owner) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let level = *record.level.get_or_insert(spec.level);
        record.owned = (record.owned && spec.kind != WindowKind::Document) || owned_by_opener(spec, level, opener_has_window);
        record.has_os_owner = record.owned && opener_has_window;
        record.owner = Some(owner);
        record.kind = Some(spec.kind);
        record.passes_pointer = spec.passes_pointer;
        record.chrome = Some(chrome);
        record.captions = captions.clone();
        record.resizable = Some(open.resizable);
        record.min_size = open.limits.0;
        record.max_size = open.limits.1;
        record.moved_by_app = open.moved_by_app;
        record.cancel_to = cancel_to;
        if waits && record.facts.is_none() && record.awaits_palettes_since.is_none() {
            record.awaits_palettes_since = Some(frame);
        }
        record.awaiting_first_paint |= (spec.shown_after_first_paint || record.awaits_palettes_since.is_some()) && record.facts.is_none();
        if record.title.as_deref() != Some(open.title) {
            record.title = Some(open.title.to_owned());
            // A routed window keeps its handle: the title the system shows changes after this pass.
            if record.sink.is_none() {
                record.native = None;
                record.searched = None;
            }
        }
        // The builder names the current opener while owned. After conversion it names itself to replace the old owner.
        // Eframe opens a self-owned viewport without an owner, and resolves a windowless root to no OS owner.
        let builder_owner = record.owned.then_some(owner).or_else(|| record.builder.as_ref()?.owner.map(|_| viewport));
        (level.standing(modal_lowers, state, os, record.has_os_owner), record.owned, builder_owner)
    });
    let app = app_id(ctx);
    let mut builder = viewports::builder(&viewports::Spec {
        title: open.title,
        // The builder carries the place only until the window opens: egui would send each change of it as a command.
        size: size.filter(|_| !opened),
        pos: pos.filter(|_| !opened),
        chrome,
        // A tool window has no OS caption buttons; its panel's title row carries a close action.
        os_buttons: !(spec.kind == WindowKind::Tool && captions.is_none() && chrome != WindowChrome::Native),
        min_size: open.limits.0,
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
    let (window_state, recreated) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let owner_recreated = os == Os::Windows && record.owner_recreations.is_some_and(|previous| previous != owner_recreations);
        let recreated = builder_recreated(&mut record.builder, &builder, os) || owner_recreated;
        record.owner_recreations = owned.then_some(owner_recreations);
        if recreated {
            record.recreations += 1;
            record.native = None;
            record.sink = None;
            record.searched = None;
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
    // On Windows palettes and owned tools also yield to modals in their OS owners' windows.
    let yields_to_modal = root_modal || (os == Os::Windows && yields_to_owner_modal(ctx, viewport));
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
        let documents = viewports::reported(ctx).into_iter().map(|(id, _)| id).filter(|id| super::is_document(ctx, *id));
        for owner in std::iter::once(ViewportId::ROOT).chain(documents) {
            crate::runtime::inputs::bump_in(ctx, owner, crate::runtime::inputs::Input::Overlays);
            ctx.request_repaint_of(owner);
        }
    }
    let since = PerViewport::<Record>::with(ctx, viewport, |record| {
        record.yields_to_popup = (yields_to_popup && !owner_minimized).then(|| record.yields_to_popup.unwrap_or(frame));
        record.yields_to_popup
    });
    if since.is_some_and(|since| frame <= since + 1) {
        // A settled view runs its popup again so it can open a window above the palette. The main window's input lists a
        // palette that just opened only in the next frame, so the view runs again in that one too.
        crate::runtime::inputs::bump_in(ctx, ViewportId::ROOT, crate::runtime::inputs::Input::Overlays);
        ctx.request_repaint_of(ViewportId::ROOT);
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
    if transparent {
        // A changed native window style can drop the layered style while the viewport is drawn.
        set_popup_opacity(ctx, viewport, true);
    }
    let layers_after = yields_to_root_layers(ctx, viewport);
    let hidden = if recheck_modal {
        owner_minimized || !standing.shown || layers_after.0 || layers_after.1 || (os == Os::Windows && yields_to_owner_modal(ctx, viewport))
    } else {
        hidden
    };
    // A palette hidden again before its focus came back gives none back: the focus would restore the minimized main
    // window.
    if hidden {
        PerViewport::<Record>::with(ctx, viewport, |record| record.focus_back = None);
    } else {
        hand_focus_back(ctx, viewport);
    }
    // The window's pass read where it is now: a palette moved onto a popup or off it is decided again in the next frame.
    if layers_after != (root_modal, popup) {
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
            PerViewport::<Record>::with(ctx, viewport, |record| record.focus_back = Some((to, due)));
        }
        viewports::set_visible(ctx, viewport, true);
    }
    let appeared = PerViewport::<Record>::with(ctx, viewport, |record| {
        let leveled = record.stood_at.replace(standing.level) != Some(standing.level);
        let before = record.in_front_since;
        record.in_front_since = match before {
            _ if hidden || waiting_to_reveal => None,
            Some(since) if !reveal && !leveled => Some(since),
            _ => Some(frame),
        };
        before.is_none() && record.in_front_since.is_some()
    });
    // A dialog opened from another window of the app comes in front of it as it appears. No window has an owner the
    // window system keeps it above, and a window that appears is not always put in front of the one it was opened
    // from: Windows left such a dialog hidden behind its opener.
    if appeared && spec.kind == WindowKind::Dialog && owner != ViewportId::ROOT && super::mounted(ctx, owner) {
        act(ctx, viewport, WindowAction::Raise);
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

/// Whether a window of the app stands over `viewport`'s at `spot`: a window that stands above it ([`stands_above`]: a
/// palette over the main window, say) holds the spot, so the desktop shows that window there and not `viewport`'s. The
/// window holds the spot anywhere on it, title bar and frame included. The spot and the windows are compared in the space
/// the windows share, since each reports its place at its own monitor's scale.
///
/// A window opened from another (a popup or menu), `moved`, the window a drag moves, which the drop looks through, and a
/// window that takes no pointer on the desktop ([`takes_desktop_pointer`]) are not counted. A window that shows a layer
/// of `viewport`'s above the palettes and holds the spot and takes the pointer on the desktop shows `viewport`'s window
/// there. The window of a popup or such a layer that closed stays listed until the next frame: until then the popup's
/// counts like any other, and the layer's still shows `viewport`'s.
pub(crate) fn covered_at(ctx: &Context, viewport: ViewportId, spot: Spot, moved: Option<ViewportId>) -> bool {
    let host = super::WindowHost::of(ctx);
    let Some(place) = host.place_for(viewport, spot) else { return false };
    let reported = viewports::reported(ctx);
    let lifted_over = reported.iter().any(|(window, _)| {
        takes_desktop_pointer(ctx, *window, &reported)
            && PerViewport::<Record>::with_existing(ctx, *window, |record| record.lifted && record.opener == Some(viewport)).unwrap_or(false)
            && host.holds(*window, place, false)
    });
    if lifted_over {
        return false;
    }
    reported.iter().any(|&(window, _)| {
        window != viewport
            && Some(window) != moved
            && takes_desktop_pointer(ctx, window, &reported)
            && stands_above(ctx, window, viewport)
            && PerViewport::<Record>::with_existing(ctx, window, |record| record.opener.is_none()).unwrap_or(false)
            && host.holds(window, place, true)
    })
}

/// Whether the desktop keeps `window` above `other` whichever was raised last: `other` is one of its owners that the
/// window system keeps it above ([`kept_above`]), or it is at the top level ([`at_top_level`]) and `other` is not. Two
/// windows at the same level, neither of which owns the other, have no order the app knows.
fn stands_above(ctx: &Context, window: ViewportId, other: ViewportId) -> bool {
    kept_above(ctx, window).contains(&other) || (at_top_level(ctx, window) && !at_top_level(ctx, other))
}

/// The OS owners the window system keeps `window` above, at whatever level it stands, and hides it with when they are
/// minimized: Windows does so.
fn kept_above(ctx: &Context, window: ViewportId) -> Vec<ViewportId> {
    if os_of(ctx) == Os::Windows { os_owners(ctx, window) } else { Vec::new() }
}

/// Whether `window` is shown above every ordinary window, whatever [`WindowLevel`] put it there: by the level it was
/// last built at, or the one last sent to a window the app does not build (the root), or because it is kept above an
/// owner that is ([`kept_above`]).
fn at_top_level(ctx: &Context, window: ViewportId) -> bool {
    let at_top = |window| {
        PerViewport::<Record>::with_existing(ctx, window, |record| {
            !record.is_hidden() && record.stood_at.or(record.told_level) == Some(egui::WindowLevel::AlwaysOnTop)
        })
        .unwrap_or(false)
    };
    at_top(window) || kept_above(ctx, window).into_iter().any(at_top)
}

/// Whether `window`, one of the windows `reported` that the root's input lists, shows on the desktop and takes the
/// pointer there: neither that listing nor a window's own pass reports it or an owner it is hidden with
/// ([`kept_above`]) minimized, the app's state shows it, its first pass has run and the pointer does not pass through
/// it. A window the app keeps no record of is not counted.
fn takes_desktop_pointer(ctx: &Context, window: ViewportId, reported: &[(ViewportId, viewports::Facts)]) -> bool {
    let minimized = |window: ViewportId| {
        reported.iter().any(|(listed, facts)| *listed == window && facts.minimized)
            || PerViewport::<Record>::with_existing(ctx, window, |record| record.facts.is_some_and(|facts| facts.minimized)).unwrap_or(false)
    };
    PerViewport::<Record>::with_existing(ctx, window, |record| !record.is_hidden() && !record.awaiting_first_paint && !record.passes_pointer)
        .unwrap_or(false)
        && !minimized(window)
        && !kept_above(ctx, window).into_iter().any(minimized)
}

/// The level `window` was last built at when it is a shown palette window other than one showing a lifted layer;
/// `None` for any other window.
pub(super) fn shown_palette_level(ctx: &Context, window: ViewportId) -> Option<egui::WindowLevel> {
    PerViewport::<Record>::with_existing(ctx, window, |record| {
        record.stood_at.filter(|_| record.level == Some(WindowLevel::Palette) && !record.is_hidden() && !record.lifted)
    })
    .flatten()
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

/// Gives the focus back to `to`, whose current facts are `facts`, from the palette `from` if no modal blocks it.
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
    if crate::runtime::overlay::modal_viewport(ctx, to).is_none() && act(ctx, to, WindowAction::Focus) {
        // Until `to` reports the focus, no window may have it, and the app is not away: its palettes keep their level.
        let due = now + super::FOCUS_HANDOFF_WAIT;
        shared(ctx, |shared| {
            shared.focus_returning.retain(|(window, _, _)| *window != to);
            shared.focus_returning.push((to, viewport, due));
        });
    }
}

/// Whether egui's backend replaces the window for `builder`, the window's builder in this pass. `kept` holds the builder
/// the backend keeps for the window: the first builder, patched with each later one (`ViewportBuilder::patch`). A first
/// build replaces nothing. The tool-window, owner and modal flags count only when `os` is Windows, as `patch` counts
/// them in a Windows build.
fn builder_recreated(kept: &mut Option<egui::ViewportBuilder>, builder: &egui::ViewportBuilder, os: Os) -> bool {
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

/// Whether a palette or an owned Windows tool follows the visibility rules for OS owners.
fn follows_os_owner(record: &Record) -> bool {
    record.level == Some(WindowLevel::Palette) || (record.kind == Some(WindowKind::Tool) && record.has_os_owner)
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
/// owner's modal ([`stands_above_layers`]).
fn yields_to_owner_modal(ctx: &Context, viewport: ViewportId) -> bool {
    if PerViewport::<Record>::with_existing(ctx, viewport, |record| follows_os_owner(record)) != Some(true) {
        return false;
    }
    window_ancestors(ctx, viewport).into_iter().any(|(owner, os_owner)| {
        os_owner && crate::runtime::overlay::app_modal_among(ctx, vec![owner]).is_some() && !stands_above_layers(ctx, viewport, owner)
    })
}

/// Whether a Windows palette or owned tool without a modal of its own hides because an opener or OS owner is minimized.
/// Windows manages minimization for dialogs, and lifted layers follow their own visibility rules.
fn hides_with_minimized_owner(ctx: &Context, viewport: ViewportId) -> bool {
    let follows_owner = PerViewport::<Record>::with_existing(ctx, viewport, |record| {
        follows_os_owner(record) && record.kind != Some(WindowKind::Dialog) && !record.lifted
    });
    if follows_owner != Some(true) || crate::runtime::overlay::app_modal_among(ctx, vec![viewport]).is_some() {
        return false;
    }
    // The integration reports all windows, including minimized owners whose own passes may not run.
    let reported = viewports::reported(ctx);
    let minimized = |window| reported.iter().any(|(id, facts)| *id == window && facts.minimized);
    out_of_sight(ctx, viewport, &minimized, &mut egui::ViewportIdSet::default())
}

/// The window's chain of OS owners, starting with its immediate owner.
pub(super) fn os_owners(ctx: &Context, window: ViewportId) -> Vec<ViewportId> {
    let mut owners = Vec::new();
    let mut current = window;
    while let Some(Some(owner)) = PerViewport::<Record>::with_existing(ctx, current, |record| record.owner.filter(|_| record.has_os_owner)) {
        if owner == window || owners.contains(&owner) {
            break;
        }
        owners.push(owner);
        current = owner;
    }
    owners
}

/// A minimized OS owner hides the window even if it holds a modal. A modal otherwise keeps its window reachable.
/// Windows without a modal follow their popup opener and OS owners.
fn out_of_sight(ctx: &Context, window: ViewportId, minimized: &impl Fn(ViewportId) -> bool, seen: &mut egui::ViewportIdSet) -> bool {
    if !seen.insert(window) {
        return false;
    }
    let owners = os_owners(ctx, window);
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
/// A document window at the palette level never hides: it holds the document a dialog of the main window may preview
/// on, and a document view is too large to vanish under a menu. Under an app-modal layer it stands as an ordinary
/// window, with the modal's window raised above it, as every palette does ([`WindowLevel::Palette`]), so the modal
/// stays in front.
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
    let at = facts.and_then(|facts| {
        let rect = facts.outer.or(facts.inner)?;
        let scale = super::host::desktop_scale_of(ctx, &facts);
        Some(Rect::from_min_max(rect.min * scale, rect.max * scale))
    });
    let (modal, root_popup, documents) = shared(ctx, |shared| {
        let documents = shared
            .document_popups
            .iter()
            .filter(|(_, rects)| rects.iter().any(|popup| at.is_none_or(|at| popup.intersects(at))))
            .map(|(document, _)| *document)
            .collect::<Vec<_>>();
        (shared.palettes_yield.modal, shared.palettes_yield.popup_covers(at), documents)
    });
    let yields_to_root = (modal || root_popup) && !stands_above_layers(ctx, viewport, ViewportId::ROOT);
    let popup = opener_popup || (root_popup && yields_to_root) || documents.into_iter().any(|document| !stands_above_layers(ctx, viewport, document));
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
/// focus back when it closes ([`close_popup`]). When a window that takes the focus opens, the app is not away while the
/// focus is on its way to it.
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
            shared.focus_opening.retain(|(popup, _)| *popup != viewport);
            shared.focus_opening.push((viewport, due));
        });
    }
    let mount = ViewportOpen {
        id: open.id,
        title: "",
        size: open.rect.map(|rect| rect.size()),
        follows_size: true,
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

/// On first open, place an unplaced dialog over its owner. Use the display's work area if the platform reports one,
/// or the whole display otherwise. Keep a saved spot within those bounds. If only part of the saved dialog overlaps
/// those bounds, move it just far enough to show the whole dialog, or its top-left corner if the dialog is too large.
/// A saved dialog with no visible overlap opens over its owner.
pub(crate) fn dialog_position(owner: Option<Rect>, display: Option<Rect>, size: Option<Vec2>, saved: Option<Pos2>) -> Option<Pos2> {
    let (Some(owner), Some(size)) = (owner, size) else { return saved };
    let on_display = |at: Pos2, screen: Rect| at.clamp(screen.min, screen.min.max(screen.max - size));
    if let Some(p) = saved.filter(|p| display.is_none_or(|screen| Rect::from_min_size(*p, size).intersect(screen).is_positive())) {
        return Some(display.map_or(p, |screen| on_display(p, screen)));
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

/// Fits saved geometry to the current display layout once, before the viewport opens. Returns the normal size, the
/// position, whether the window was maximized, and the monitor scale used for the position.
fn saved_geometry(ctx: &Context, open: &ViewportOpen<'_>, opened: bool) -> Option<(Vec2, Option<Pos2>, bool, f32)> {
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
    Some((Vec2::from(placement.normal.size) / zoom, pos, placement.maximized, placement.scale))
}

/// What a native frame takes around a window's inner size at least, in points: a title bar and the borders, as the
/// desktop OS with the tallest one draws them at 100 %. Kept where the opener's own frame says less, because an
/// opener that draws its frame itself reports none (or only the overhang of a maximized window).
const NATIVE_FRAME: Vec2 = Vec2::new(16.0, 39.0);

/// The place a window that fits its opener ([`ViewportOpen::fits_opener`]) first opens at when nothing is saved and
/// the caller gives no position: its opening size at the opener's place, fitted to the opener's monitor as a saved
/// placement is (`place`), so a window as large as a maximized opener does not run off the screen. The fit is of the
/// outer rect: a window with a native frame counts a frame around its size, the opener's own where the opener has a
/// native one too, else at least [`NATIVE_FRAME`]; a window that draws its own frame opens at the opener's inner
/// corner, as its outer rect is its inner one. Where the platform gives no window positions (Wayland) the opener
/// reports no rect: the size stays as it is unless it fits no listed monitor ([`fitted_to_a_monitor`]). `None` (the
/// system places the window) where the opener has not reported its place or the platform lists no monitor.
fn opening_geometry(ctx: &Context, open: &ViewportOpen<'_>, chrome: WindowChrome) -> Option<(Vec2, Option<Pos2>, bool, f32)> {
    if !open.fits_opener || open.position.is_some() {
        return None;
    }
    let size = open.size?;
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
        return fitted_to_a_monitor(size, open.limits.0, &facts, &monitors).map(|size| (size, None, false, 1.0));
    };
    let outer = facts.outer.unwrap_or(inner);
    let scale = scale_of(ctx, &facts)?;
    let outer_px = Rect::from_min_max(outer.min * scale, outer.max * scale);
    let monitor = monitor_of(&monitors, outer_px)?;
    let (frame, corner) = if chrome == WindowChrome::Native {
        let measured = (outer.size() - inner.size()).max(Vec2::ZERO);
        let opener_chrome = window_info(ctx, opener, &base_shell(ctx)).chrome;
        (if opener_chrome == WindowChrome::Native { measured } else { measured.max(NATIVE_FRAME) }, outer.min)
    } else {
        (Vec2::ZERO, inner.min)
    };
    let mut opening = Placement::new((size + frame).into(), scale);
    opening.position_px = Some([(corner.x * scale).round() as i32, (corner.y * scale).round() as i32]);
    opening.monitor = Some(monitor.key.clone());
    let min = open.limits.0.unwrap_or(Vec2::splat(1.0)) + frame;
    let defaults = Defaults::new(opening.normal.size, min.into()).with_no_position(!positions);
    let placed = place(Some(&opening), &monitors, None, &defaults);
    let size = (Vec2::from(placed.normal.size) - frame).max(Vec2::splat(1.0));
    Some((size, placed.position().filter(|_| positions).map(Pos2::from), false, placed.scale))
}

/// Where the opener's place is unknown: `size` as it is when it fits the work area of some listed monitor, measured
/// in points at the opener's reported scale (the scale of the primary monitor, with none reported). Else `size`
/// fitted to the largest such area, no smaller than `min` unless the area is. The window can open on any monitor
/// then, so only a size no monitor holds is shrunk. `None` leaves the size alone.
fn fitted_to_a_monitor(size: Vec2, min: Option<Vec2>, facts: &viewports::Facts, monitors: &[Monitor]) -> Option<Vec2> {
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
    let min = min.unwrap_or(Vec2::splat(1.0));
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
    PerViewport::<Record>::with(ctx, viewport, |record| {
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
