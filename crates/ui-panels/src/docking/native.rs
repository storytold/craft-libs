//! Native dock windows: a floating dock group that shows in an OS window of its own.
//!
//! A native group is a [`FloatingGroup`](super::FloatingGroup) mounted in a viewport. The container does the window
//! work: its title row moves the window, its grips resize it, its limits are the window's, and the OS close is the
//! group's Close action. What is left is policy, in these functions: whether a window of the dock model gets an
//! OS window, what kind of window it is, where it opens on the connected monitors, and what the dock model records
//! when the OS moves or resizes it. `DockArea` and `FloatingGroup` call them. A native window keeps the
//! [`Placement`] app windows keep, and opens where [`place`](craft_behavior::placement::place) puts it.

use super::{DockConfig, FloatingGroupOutput, PanelSpec, WindowColumn};
use crate::contract::SizeLimits;
use crate::runtime::frame::{PerViewport, Stored};
use crate::runtime::windows::{WindowAction, WindowHost, WindowSpec, shell_of};
use crate::runtime::{drag, memory, overlay, pointer};
use craft_behavior::dock::{Action, Floating, NativeReceipt, NativeSource};
use craft_behavior::placement::{Defaults, Placement, monitor_of, place_with_monitor};
use craft_behavior::{Buttons, GesturePhase, Monitor, MonitorKey};
use craft_host::target::{Caps, Os, WindowKind, WindowState};
use egui::{Context, Pos2, Rect, Vec2, ViewportId};

/// How far the OS-reported size of a window may differ from the one the dock model keeps before the difference is a
/// resize: the OS rounds to pixels, and a model that records its own rounding would re-send it for ever.
const SETTLED: f32 = 0.5;

/// How a floating window of the dock model shows.
#[derive(Clone, Debug)]
#[non_exhaustive]
#[doc(hidden)]
pub struct Opening {
    /// The rect the group is placed at: on the desktop for an OS window, in the app window otherwise.
    pub rect: Rect,
    /// The OS window to open, or `None` where the group shows in the app window.
    pub spec: Option<WindowSpec>,
    /// The group shows in the app window until the drag that moves it there ends, and in an OS window after.
    pub waits: bool,
    /// The work area's height in the opening OS window's points. This is set when the platform lists the window's
    /// monitor and the window opens at a size its content sets ([`opening`]) or at a raised height ([`opening_within`]).
    pub room: Option<f32>,
    /// The scale of the points an OS window's [`rect`](Self::rect) is in: its placement's where it has a place on the
    /// desktop, else the main window's. `None` in the app window, and while that scale is not known.
    pub scale: Option<f32>,
}

/// Whether the groups of panels with `specs` open OS windows: the dock's `config` turns them on, the platform opens
/// them over the dock's window this pass (the rule the group's mount falls back to a layer by) and reports where they
/// are, and every panel allows it.
#[doc(hidden)]
pub fn allowed<'s>(ctx: &Context, config: &DockConfig, specs: impl IntoIterator<Item = &'s PanelSpec>) -> bool {
    opens_os_windows(ctx, config) && specs.into_iter().all(|spec| spec.allow_native)
}

/// Whether the dock opens its floating windows in OS windows: `config` asks for them, and the window host opens OS
/// windows and reports where they are. A panel may still keep to the app window (`PanelSpec::allow_native`).
#[doc(hidden)]
pub fn opens_os_windows(ctx: &Context, config: &DockConfig) -> bool {
    let host = WindowHost::of(ctx);
    config.native_windows && host.opens_windows() && host.positions_reported()
}

/// The display scale the OS window `viewport` lays out at: its monitor's scale with the app's zoom, as the window
/// reported it (`WindowHost::facts`). `None` before it reported one.
pub fn pixels_per_point(ctx: &Context, viewport: ViewportId) -> Option<f32> {
    WindowHost::of(ctx).facts(viewport)?.scale.map(|scale| scale * ctx.zoom_factor())
}

/// The window a group of panels with `specs` opens: a document window when any panel is a document, else a tool
/// window (a palette level, no taskbar entry). An Escape nothing in it takes is the Cancel of the window the dock is in.
pub fn spec_for(specs: &[PanelSpec]) -> WindowSpec {
    let document = specs.iter().any(|spec| spec.window_kind == WindowKind::Document);
    let spec = if document { WindowSpec::document() } else { WindowSpec::tool() };
    spec.hands_on_cancel(true)
}

/// The rect in the main window's points of `desktop`, a rect in desktop points: where a window at `desktop` would sit
/// in the app window, as [`restore`] opens a window from its rect there. `None` while the main window has not
/// reported its place.
pub fn in_app(ctx: &Context, desktop: Rect) -> Option<Rect> {
    let main = WindowHost::of(ctx).facts(ViewportId::ROOT)?;
    Some(desktop.translate(-main.inner.min.to_vec2()))
}

/// The point `at` of the running OS window where the floating layout keeps it: the same place on the desktop, from the
/// main window's corner. For a new window that is in the main window's points; the rect of an open native window is
/// kept in the points of its own scale ([`in_app`]), so a point to move it to is given with that scale, `placed`. A
/// window that shows in the app window ([`allowed`]) is in the main window's points, also while it has a placement.
/// The point a drop is delivered at lies on the desktop where the button went up, also when the window moved since
/// ([`drag::since_release`]). With the point, how many points there one of the running window's is. `None` while one of the
/// two windows has not reported its place.
#[doc(hidden)]
pub fn to_main(ctx: &Context, at: Pos2, placed: Option<f32>) -> Option<(Pos2, f32)> {
    let host = WindowHost::of(ctx);
    let (own, main) = (host.facts(ctx.viewport_id())?, host.facts(ViewportId::ROOT)?);
    let at = drag::since_release(ctx, at);
    let ratio = points_in(&host, own.scale, placed.or(main.scale));
    Some(((own.inner.min + at.to_vec2()) * ratio - main.inner.min.to_vec2(), ratio))
}

/// `bounds`, in the main window's points, for a rect the floating layout keeps in points of the scale `scale` ([`in_app`]),
/// as it does an OS window's: in those points, from the main window's corner. The edge of `bounds` nearer such a rect is
/// told there. `bounds` itself for a rect in the main window's points and while the main window has not reported its place.
#[doc(hidden)]
pub fn bounds_for(ctx: &Context, bounds: Rect, scale: Option<f32>) -> Rect {
    let host = WindowHost::of(ctx);
    let Some(main) = host.facts(ViewportId::ROOT) else { return bounds };
    let (ratio, corner) = (points_in(&host, main.scale, scale), main.inner.min.to_vec2());
    if ratio == 1.0 {
        return bounds;
    }
    let there = |at: Pos2| (at + corner) * ratio - corner;
    Rect::from_min_max(there(bounds.min), there(bounds.max))
}

/// The work area's height in the OS window's points at the interface zoom. The monitor is the one under the open
/// window's corner, the one showing most of its reported rect if the corner is off-screen, or the one it opens on if
/// the live geometry cannot locate it. An open window uses its reported scale or its monitor's scale. An invalid
/// monitor scale counts as 1. This returns `None` when the platform lists no such monitor.
#[doc(hidden)]
pub fn work_height<P>(ctx: &Context, window: &Floating<P>, group: egui::Id) -> Option<f32> {
    let host = WindowHost::of(ctx);
    let live = host.viewport_of(group).and_then(|viewport| {
        let showing = || {
            let facts = host.facts(viewport)?;
            monitor_showing(ctx, &host.monitors(), facts.outer.unwrap_or(facts.inner), facts.scale?).cloned()
        };
        Some((viewport, host.monitor_of(viewport).or_else(showing)?))
    });
    let Some((viewport, on)) = live else {
        let size = window.native.as_ref().map_or(window.rect.size(), |native| native.normal.size.into());
        return restored(ctx, window, Some(size), None, Some(group)).1;
    };
    let scale = pixels_per_point(ctx, viewport).filter(|scale| scale.is_finite() && *scale > 0.0).unwrap_or_else(|| {
        let scale = if on.scale.is_finite() && on.scale > 0.0 { on.scale } else { 1.0 };
        scale * ctx.zoom_factor()
    });
    Some(on.work_points_at(scale).height())
}

/// The monitor of `monitors` that shows most of a window at `rect`, in points at the interface zoom, or the nearest one
/// where none shows it. `scale` is the window's. On macOS, where a window's points are the desktop's, each monitor is
/// compared at its own scale, and the one that shows most of the window in points counts.
fn monitor_showing<'m>(ctx: &Context, monitors: &'m [Monitor], rect: Rect, scale: f32) -> Option<&'m Monitor> {
    let (mac, zoom) = (WindowHost::of(ctx).shell().os == Os::Mac, ctx.zoom_factor());
    let pixels = |scale: f32| Rect::from_min_max(rect.min * scale * zoom, rect.max * scale * zoom);
    let shown = |monitor: &Monitor| {
        let own = if monitor.scale.is_finite() && monitor.scale > 0.0 { monitor.scale } else { scale };
        let overlap = pixels(own).intersect(monitor.rect_px());
        overlap.width().max(0.0) * overlap.height().max(0.0) / (own * own)
    };
    let in_points = || {
        let areas = monitors.iter().map(|monitor| (monitor, shown(monitor)));
        areas.filter(|(_, area)| *area > 0.0).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(monitor, _)| monitor)
    };
    mac.then(in_points).flatten().or_else(|| monitor_of(monitors, pixels(scale)))
}

/// How many points of a window at the scale `to` one at the scale `from` is. On macOS every window's points are the
/// desktop's; elsewhere each window's are at its own monitor's scale.
fn points_in(host: &WindowHost, from: Option<f32>, to: Option<f32>) -> f32 {
    match (from, to) {
        (Some(from), Some(to)) if host.shell().os != Os::Mac && from > 0.0 && to > 0.0 => from / to,
        _ => 1.0,
    }
}

/// Where `window` opens on the desktop, in desktop points: its saved placement fitted to the connected monitors
/// ([`place_with_monitor`]), with the main window's monitor as the home of a window whose position is unknown. A window
/// with no position, and one never shown in an OS window, opens where its group sits in the main window.
pub fn restore<P>(ctx: &Context, window: &Floating<P>) -> Rect {
    restored(ctx, window, None, None, None).0
}

/// [`restore`], for a window that shows at `shown` when its content sets its size (a column with steps), else at
/// its placement's size: placed for that size, and moved the least that puts it fully in the work area of the monitor
/// it lands on. With the rect, that work area's height. A window taller than the work area keeps its top there.
/// With `chosen_at`, the window lands where it would at that size instead, and shows at `shown` there. The last value is
/// the scale of the rect's points ([`Opening::scale`]). `group` is the id of the group that shows the window, under which a window with no saved place keeps the monitor it wrapped to fit.
fn restored<P>(
    ctx: &Context,
    window: &Floating<P>,
    shown: Option<Vec2>,
    chosen_at: Option<Vec2>,
    group: Option<egui::Id>,
) -> (Rect, Option<f32>, Option<f32>) {
    let host = WindowHost::of(ctx);
    let monitors = host.monitors();
    let main = host.facts(ViewportId::ROOT);
    let home = main
        .and_then(|facts| monitor_showing(ctx, &monitors, facts.outer.unwrap_or(facts.inner), facts.scale?))
        .and_then(|on| monitors.iter().position(|monitor| std::ptr::eq(monitor, on)));
    // The dock keeps the size of a window in points at the interface zoom, and its place as those points times its scale.
    // The placement takes the size in points at zoom 1 and the place in desktop pixels.
    let zoom = ctx.zoom_factor();
    let mut saved = window.native.clone();
    if let Some(saved) = saved.as_mut() {
        saved.normal.size = (chosen_at.or(shown).unwrap_or(saved.normal.size.into()) * zoom).into();
        saved.position_px = saved.position_px.map(|at| at.map(|v| (f64::from(v) * f64::from(zoom)).round() as i32));
    }
    let size = shown.unwrap_or(window.rect.size());
    let (placed, lands_on) = place_with_monitor(saved.as_ref(), &monitors, home, &Defaults::new((size * zoom).into(), [1.0; 2]));
    // A window the placement leaves at its saved place opens exactly there. One placed on its saved monitor at
    // `chosen_at` starts from its saved place there too, at the scale the placement chose, which the work area below
    // moves only as far as `shown` needs.
    let stays = saved.is_some_and(|saved| saved.position_px == placed.position_px);
    let own = window.native.as_ref().filter(|own| stays || chosen_at.is_some() && own.monitor.is_some() && own.monitor == placed.monitor);
    let points = |at: [i32; 2], scale: f32| Pos2::new(at[0] as f32, at[1] as f32) / scale;
    let placed_at = own
        .and_then(|own| own.position_px)
        .map(|at| points(at, placed.scale))
        .or_else(|| placed.position_px.map(|at| points(at, placed.scale * zoom)));
    let at = placed_at.or_else(|| main.map(|facts| facts.inner.min + window.rect.min.to_vec2()));
    let rect = Rect::from_min_size(at.unwrap_or(window.rect.min), shown.unwrap_or(Vec2::from(placed.normal.size) / zoom));
    let rect_scale = placed_at.map(|_| placed.scale).or_else(|| main.and_then(|facts| facts.scale));
    let Some(size) = shown else { return (rect, None, rect_scale) };
    // The scale that takes the rect to a monitor's desktop pixels, at the interface zoom: a saved place's is the
    // placement's scale. A place in the main window's points is on macOS, where points are shared desktop points, at that
    // monitor's own scale; elsewhere at the main window's scale. A placement with no place can name another monitor,
    // whose scale is not the one the main window's points are in.
    let saved_place = placed_at.is_some();
    let positive = |scale: f32| (scale.is_finite() && scale > 0.0).then_some(scale);
    let main_scale = main.and_then(|facts| facts.scale).and_then(positive).unwrap_or(placed.scale);
    let mac = host.shell().os == Os::Mac;
    let scale_on = |monitor: &Monitor| {
        let scale = if saved_place {
            placed.scale
        } else if mac {
            positive(monitor.scale).unwrap_or(main_scale)
        } else {
            main_scale
        };
        scale * zoom
    };
    // A window with no saved place is on the monitor under its top-left corner, which a wrap to more steps does not move,
    // else on the one that shows most of it.
    let under_corner = || {
        monitors.iter().find(|monitor| {
            let (bounds, corner) = (monitor.rect_px(), rect.min * scale_on(monitor));
            bounds.min.x <= corner.x && corner.x < bounds.max.x && bounds.min.y <= corner.y && corner.y < bounds.max.y
        })
    };
    // A window that wrapped after it opened at `chosen_at` is measured at that size, and keeps that monitor in later
    // passes and wraps, where it shows at the wrapped size, until it is at a recorded placement.
    let most = || monitor_showing(ctx, &monitors, Rect::from_min_size(rect.min, chosen_at.unwrap_or(size)), main_scale);
    // A saved place is on the monitor the placement chose, also where several are listed under its key.
    let placed_on = lands_on.filter(|_| saved_place);
    let kept_id = group.filter(|_| !saved_place).map(wrapped_on_id);
    let kept = || {
        let key = memory::with_session(ctx, kept_id?, |kept: &mut Option<MonitorKey>| kept.clone())?;
        monitors.iter().find(|monitor| monitor.key == key)
    };
    let rewrap = chosen_at.is_some();
    let Some(on) = placed_on.or_else(under_corner).or_else(kept).or_else(most) else {
        return (rect, None, rect_scale);
    };
    if let Some(id) = kept_id.filter(|_| rewrap) {
        memory::with_session(ctx, id, |kept: &mut Option<MonitorKey>| *kept = Some(on.key.clone()));
    }
    let scale = scale_on(on);
    let corner = rect.min * scale;
    // The window lays out at its monitor's own scale and the interface zoom: its content's room is the work area in
    // those points, and it covers its size in them in pixels.
    let own = if on.scale.is_finite() && on.scale > 0.0 { on.scale * zoom } else { placed.scale * zoom };
    let room = on.work_points_at(own).height();
    let work = on.work_points_at(1.0);
    let spans = size * own;
    let min = corner.min(work.max - spans).max(work.min) / scale;
    (Rect::from_min_size(min, size), Some(room), rect_scale)
}

/// How `window` shows: in an OS window where `config`, the platform and its panels allow one, else in the app window
/// at its own rect. `specs` are its panels' specs; `group` is the id of the group that shows it. A window that opens
/// opens at its [`restore`]d rect. An open window uses the dock model's placement or the runtime geometry while the
/// dock has a newer read or a report or edit is pending. The monitor fit of `restore` leaves an open window's place alone.
///
/// A window opens no OS window while a drag moves it in the app window: the OS gives an OS window no press that went
/// down in another window, so the drag would end. `continues` says that the window takes over the held press in this
/// pass (`DockArea::continue_move`), which a window never placed on the desktop does in the app window.
///
/// `shown` is the size of a window whose content sets it (a column with steps): one that is not yet at a recorded
/// placement opens at that size, fully in the work area of its monitor ([`Opening::room`]).
#[doc(hidden)]
pub fn opening<P>(
    ctx: &Context,
    config: &DockConfig,
    window: &Floating<P>,
    specs: &[PanelSpec],
    (group, continues): (egui::Id, bool),
    shown: Option<Vec2>,
) -> Opening {
    opened(ctx, config, window, specs, (group, continues), OpensAt { shown, ..OpensAt::default() })
}

/// Places a window as in [`opening`]. If the window's opening height would be below its minimum, it is fitted to the
/// work area at its size clamped to `limits`, which include the title row. If the work area is shorter than the minimum, the
/// window opens at the top of the work area and keeps the greater of the work area's height and its placement's height.
/// If no work area is known, the window keeps its position and takes the full minimum height.
#[doc(hidden)]
pub fn opening_within<P>(
    ctx: &Context,
    config: &DockConfig,
    window: &Floating<P>,
    specs: &[PanelSpec],
    (group, continues): (egui::Id, bool),
    limits: SizeLimits,
) -> Opening {
    opened(ctx, config, window, specs, (group, continues), OpensAt { limits, ..OpensAt::default() })
}

/// [`opening`] for a window whose content wrapped to show at `shown` after it opened at `chosen_at` (a column with
/// steps that wraps to fit its monitor's work area): it opens on the monitor it opens on at `chosen_at`, at `shown`,
/// and stays on that monitor in later passes until it is at a recorded placement.
#[doc(hidden)]
pub fn rewrapped<P>(
    ctx: &Context,
    config: &DockConfig,
    window: &Floating<P>,
    specs: &[PanelSpec],
    (group, continues): (egui::Id, bool),
    shown: Option<Vec2>,
    chosen_at: Option<Vec2>,
) -> Opening {
    opened(ctx, config, window, specs, (group, continues), OpensAt { shown, chosen_at, ..OpensAt::default() })
}

/// The size of a window that opens, while it is not at a recorded placement.
#[derive(Clone, Copy, Debug, Default)]
struct OpensAt {
    /// The size its content sets. `None` for a window of its placement's size.
    shown: Option<Vec2>,
    /// The size its content set before it wrapped to show at `shown` ([`rewrapped`]).
    chosen_at: Option<Vec2>,
    /// The limits of the whole window, including its title row.
    limits: SizeLimits,
}

/// Places the window for [`opening`], [`opening_within`] and [`rewrapped`].
fn opened<P>(
    ctx: &Context,
    config: &DockConfig,
    window: &Floating<P>,
    specs: &[PanelSpec],
    (group, continues): (egui::Id, bool),
    size: OpensAt,
) -> Opening {
    let layer = Opening { rect: window.rect, spec: None, waits: false, room: None, scale: None };
    if !allowed(ctx, config, specs) {
        return layer;
    }
    let host = WindowHost::of(ctx);
    let viewport = host.viewport_of(group);
    if viewport.is_none() {
        let takes_over = continues && window.native.is_none() && pointer::frame(ctx).buttons.contains(Buttons::PRIMARY);
        if takes_over || pointer::pressed_part(ctx, group).is_some() || drag::sourced_by(ctx, group) {
            return Opening { waits: true, ..layer };
        }
    }
    let recorded = viewport.and_then(|viewport| {
        let rect_of = |native: &Placement| Some((Rect::from_min_size(Pos2::from(native.position()?), native.normal.size.into()), Some(native.scale)));
        // The child's pass can start a move. Keep the mount at the runtime place until `recorded` can apply app edits.
        if let Some(drawn) = last_draw(ctx, viewport) {
            let read_differs = drawn.read.as_ref().is_some_and(|read| Some(read) != window.native.as_ref());
            if !host.shell().caps.contains(Caps::WINDOW_COMMANDS)
                || drawn.edited(window)
                || drawn.outstanding(window)
                || drawn.pending != Edits::default()
                || read_differs
            {
                let state = shell_of(ctx, viewport).window.state;
                let latest = drawn.latest().filter(|_| read_differs || state != WindowState::Normal);
                let previous = latest.or(drawn.after.as_ref()).cloned();
                let placed = drawn.placement(ctx, viewport, previous).as_ref().and_then(rect_of);
                return Some(placed.unwrap_or_else(|| (drawn.rect, host.facts(viewport).and_then(|facts| facts.scale))));
            }
        }
        window.native.as_ref().and_then(rect_of)
    });
    let (rect, room, scale) = match recorded {
        Some((rect, scale)) => {
            memory::with_session(ctx, wrapped_on_id(group), |kept: &mut Option<MonitorKey>| *kept = None);
            (rect, None, scale)
        }
        None => {
            let OpensAt { shown, chosen_at, limits } = size;
            let placed = restored(ctx, window, shown, chosen_at, Some(group));
            let final_size = limits.clamp(placed.0.size());
            let height = placed.0.height();
            if shown.is_some() || height >= final_size.y {
                placed
            } else {
                let chosen_at = Some(window.native.as_ref().map_or(window.rect.size(), |native| native.normal.size.into()));
                let (mut rect, room, scale) = restored(ctx, window, Some(final_size), chosen_at, None);
                if let Some(room) = room.filter(|room| *room < final_size.y) {
                    rect.max.y = rect.min.y + room.max(height);
                }
                (rect, room, scale)
            }
        }
    };
    Opening { rect, spec: Some(spec_for(specs)), waits: false, room, scale }
}

/// The session slot of the monitor that a window with no saved place, shown by the group `group`, wrapped to fit.
fn wrapped_on_id(group: egui::Id) -> egui::Id {
    memory::sub(group, "wrapped on monitor")
}

/// Asks for the pass in which a group that waits to open its OS window ([`Opening::waits`]) opens it: the next one once
/// the press that moved it has ended, or the one after a target in another window had its chance to take the drop.
#[doc(hidden)]
pub fn waited(ctx: &Context, opening: &Opening, output: &FloatingGroupOutput) {
    let ended = output.placed.is_some_and(|change| matches!(change.phase, GesturePhase::Commit | GesturePhase::Cancel));
    if opening.waits && (ended || pointer::pressed_part(ctx, output.response.id).is_none()) {
        crate::runtime::frame::request_repaint(ctx);
    }
}

/// The action that records where the OS put the native window `window`, shown in `viewport`: its placement, as an
/// app window's is recorded, with the rect `kept` gives for the rect the OS shows the window at (outer top-left corner
/// and inner size, in desktop points), so a collapsed window keeps its expanded rect
/// ([`WindowColumn::kept`]). `None` while the model already holds what the OS reports, so a
/// window at rest costs no action. A caller skips it while the window's move runs ([`FloatingGroupOutput::moving`]).
#[doc(hidden)]
pub fn reported<P: Clone>(ctx: &Context, window: &Floating<P>, viewport: ViewportId, kept: impl FnOnce(Rect) -> Rect) -> Option<Action<P>> {
    let next = keeping(ctx, viewport, window.native.clone(), WindowHost::placement, kept)?;
    report_placement(window, next)
}

fn report_placement<P: Clone>(window: &Floating<P>, next: Placement) -> Option<Action<P>> {
    let panel = window.panels().next()?;
    let settled = window.native.as_ref().is_some_and(|saved| {
        let near = (0..2).all(|i| (saved.normal.size[i] - next.normal.size[i]).abs() <= SETTLED);
        let mut next = next.clone();
        next.normal = saved.normal;
        near && next == *saved
    });
    (!settled).then(|| Action::set_native(panel.clone(), Some(next)))
}

/// The placement with the expanded geometry `kept` gives for the reported rect. The saved position is already for
/// the expanded window. Only a reported position goes through the conversion from the shown rect. While the OS
/// minimizes the window, its last visible rect can describe a strip from before the model expanded the column. A
/// maximized or full screen window shows no normal rect, so with no known placement the result waits for a normal
/// report. A saved position kept for a report without an outer rect stays in desktop points on macOS, where windows
/// are placed by points ([`Placement::outer_position`]), and in desktop pixels elsewhere.
fn keeping(
    ctx: &Context,
    viewport: ViewportId,
    mut previous: Option<Placement>,
    read: fn(&WindowHost, ViewportId, Option<Placement>) -> Option<Placement>,
    kept: impl FnOnce(Rect) -> Rect,
) -> Option<Placement> {
    if shell_of(ctx, viewport).window.state == WindowState::Minimized {
        return previous;
    }
    let known = previous.is_some();
    let saved_position = previous.as_mut().and_then(|place| {
        let points = place.position();
        place.position_px.take().map(|pixels| (pixels, points))
    });
    let host = WindowHost::of(ctx);
    let mut next = read(&host, viewport, previous)?;
    if !known && (next.maximized || next.fullscreen) {
        return None;
    }
    let position_reported = next.position_px.is_some();
    if !position_reported && let Some((pixels, points)) = saved_position {
        next.position_px = Some(match points.filter(|_| host.shell().os == Os::Mac) {
            Some(points) => points.map(|v| (v * next.scale).round() as i32),
            None => pixels,
        });
    }
    if let (false, false, Some(at)) = (next.maximized, next.fullscreen, next.position()) {
        let rect = kept(Rect::from_min_size(Pos2::from(at), Vec2::from(next.normal.size)));
        next.normal.size = rect.size().into();
        if position_reported {
            next.normal.pos = rect.min.into();
            next.position_px = Some([(rect.min.x * next.scale).round() as i32, (rect.min.y * next.scale).round() as i32]);
        }
    }
    Some(next)
}

/// What the dock kept of a native window when it last drew it ([`recorded`]), which [`native_place`] reads.
#[derive(Clone, Debug)]
struct Drawn {
    /// The window's column, which keeps its expanded rect while collapsed or minimized.
    column: WindowColumn,
    /// The window's rect, outer top-left corner and inner size in desktop points, its title row's height and the
    /// reading direction, as [`WindowColumn::kept`] takes them.
    rect: Rect,
    chrome: f32,
    rtl: bool,
    /// The placement the dock model holds at the start of the pass.
    before: Option<Placement>,
    /// The identity of the placement that the dock read, shared by clones of that snapshot.
    source: NativeSource,
    /// The receipt of the report that carried `after`, if the dock sent one.
    report: Option<NativeReceipt>,
    /// The most recent runtime placement returned before the app's pending edit, used as its baseline.
    read: Option<Placement>,
    /// The placement the dock model holds for the window once the pass's actions are applied.
    after: Option<Placement>,
    /// The runtime placement immediately after the pass, used as an edit baseline until the app reads its placement.
    seen: Option<Placement>,
    /// Geometry the app changed while the host could not place the window.
    pending: Edits,
}

impl Drawn {
    /// The rect `kept` gives for `shown`, the rect the OS shows the window at.
    fn kept(&self, shown: Rect) -> Rect {
        self.column.kept(shown, self.rect, self.chrome, self.rtl)
    }

    /// An outstanding report only covers the exact source placement that the dock read.
    fn outstanding<P>(&self, window: &Floating<P>) -> bool {
        self.report.as_ref().is_some_and(|report| !report.accepted()) && window.native == self.before && self.source.same_as(&window.native_source())
    }

    /// Whether the host supplied a placement outside the report and its outstanding source.
    fn edited<P>(&self, window: &Floating<P>) -> bool {
        if self.report.is_some() {
            return window.native.is_some() && window.native != self.after && !self.outstanding(window);
        }
        window.native.is_some() && (window.native != self.before || !self.source.same_as(&window.native_source()))
    }

    /// The latest runtime placement, including a command that the app read after the last draw.
    fn latest(&self) -> Option<&Placement> {
        self.read.as_ref().or(self.seen.as_ref())
    }

    /// The model or the last runtime normal placement, which is authoritative while held, for an outstanding report,
    /// or on a read-only host.
    fn previous<'a, P>(&'a self, window: &'a Floating<P>, can_place: bool, state: WindowState) -> Option<&'a Placement> {
        if state != WindowState::Normal || !can_place || self.outstanding(window) {
            self.latest().or(window.native.as_ref())
        } else {
            window.native.as_ref()
        }
    }

    /// The runtime geometry with the expanded size of a content-sized window.
    fn placement(&self, ctx: &Context, viewport: ViewportId, previous: Option<Placement>) -> Option<Placement> {
        keeping(ctx, viewport, previous, WindowHost::placement, |shown| self.kept(shown))
    }
}

/// The space in which the displays of the desktop lie side by side: points on macOS, pixels elsewhere. A place in it
/// stays the same place when its window comes to a display of another scale.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DesktopSpace {
    Points,
    Pixels,
}

impl DesktopSpace {
    fn of(ctx: &Context) -> Self {
        if WindowHost::of(ctx).shell().os == Os::Mac { Self::Points } else { Self::Pixels }
    }

    /// Units of the space per point of `place`.
    fn per_point(self, place: &Placement) -> f32 {
        match self {
            Self::Points => 1.0,
            Self::Pixels => place.scale.max(f32::EPSILON),
        }
    }

    /// The outer top-left corner of `place`, where it is known.
    fn position(self, place: &Placement) -> Option<[f32; 2]> {
        place.position().map(|pos| pos.map(|v| v * self.per_point(place)))
    }
}

/// App edits on individual axes, retained until the host can apply them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Edits {
    /// In [`DesktopSpace`] units: the window can come to a display of another scale before the edit is applied.
    pos: [Option<f32>; 2],
    clear_pos: bool,
    /// In points: a window keeps its size in them on every display.
    size: [Option<f32>; 2],
}

impl Edits {
    fn update(&mut self, app: &Placement, base: Option<&Placement>, space: DesktopSpace) {
        let Some(base) = base else {
            // Before the first geometry report, every axis supplied by the app is pending.
            *self = Self { pos: space.position(app).map_or([None; 2], |pos| pos.map(Some)), clear_pos: false, size: app.normal.size.map(Some) };
            return;
        };
        // A change of more than half a physical pixel, as the window host sends one.
        let scale = app.scale.max(1.0);
        let changed = |a: f32, b: f32| (a - b).abs() * scale > SETTLED;
        let moved = |a: f32, b: f32| (a - b).abs() * scale / space.per_point(app) > SETTLED;
        match (space.position(app), space.position(base)) {
            (Some(app), Some(base)) => {
                for i in 0..2 {
                    if moved(app[i], base[i]) {
                        self.pos[i] = Some(app[i]);
                        self.clear_pos = false;
                    }
                }
            }
            (Some(app), None) => {
                self.pos = app.map(Some);
                self.clear_pos = false;
            }
            (None, Some(_)) => {
                self.pos = [None; 2];
                self.clear_pos = true;
            }
            (None, None) => {}
        }
        for i in 0..2 {
            if changed(app.normal.size[i], base.normal.size[i]) {
                self.size[i] = Some(app.normal.size[i]);
            }
        }
    }

    fn apply(self, next: &mut Placement, app: &Placement, space: DesktopSpace) {
        if self.clear_pos {
            next.position_px = None;
        } else if self.pos != [None; 2]
            && let Some(at) = space.position(next).or_else(|| space.position(app))
        {
            let per_point = space.per_point(next);
            let at: [f32; 2] = std::array::from_fn(|i| self.pos[i].unwrap_or(at[i]) / per_point);
            next.normal.pos = at;
            next.position_px = Some(at.map(|v| (v * next.scale).round() as i32));
        }
        for i in 0..2 {
            if let Some(size) = self.size[i] {
                next.normal.size[i] = size;
            }
        }
    }
}

/// What the dock kept of the native window a viewport shows, dropped with the viewport.
#[derive(Default)]
struct NativePlacement(Option<Drawn>);

impl Stored for NativePlacement {}

/// [`reported`] for the native window `window` that the dock draws in `viewport` this pass, after its pass ran: `column`
/// keeps its rect, with the window's `rect`, title row height and reading direction, as [`WindowColumn::kept`] takes
/// them. `None` while the window's move runs (`moving`). An app that changed part of the window's placement in
/// [`Floating::native`] since the dock last drew did so before the window's pass saw the latest move or resize of the
/// OS. The window keeps what the app changed and takes the other geometry from the latest OS reports. If the window
/// is moving or the OS holds it away from its normal rect, those edits wait until geometry can be applied. `dock` is
/// the dock area that draws the window: its report stays outstanding until a write or installation for that area
/// supersedes it.
#[doc(hidden)]
pub fn recorded<P: Clone>(
    ctx: &Context,
    (window, dock): (&Floating<P>, egui::Id),
    viewport: ViewportId,
    column: WindowColumn,
    (rect, chrome, rtl): (Rect, f32, bool),
    moving: bool,
) -> Option<Action<P>> {
    let last = last_draw(ctx, viewport);
    let space = DesktopSpace::of(ctx);
    let can_place = WindowHost::of(ctx).shell().caps.contains(Caps::WINDOW_COMMANDS);
    let state = shell_of(ctx, viewport).window.state;
    let mut drawn = Drawn {
        column,
        rect,
        chrome,
        rtl,
        before: window.native.clone(),
        after: window.native.clone(),
        seen: None,
        source: window.native_source(),
        report: None,
        read: None,
        pending: Edits::default(),
    };
    let edited = last.as_ref().is_some_and(|last| last.edited(window));
    if can_place && let (Some(last), Some(app)) = (&last, &window.native) {
        drawn.pending = last.pending;
        if edited {
            drawn.pending.update(app, last.latest().or(last.after.as_ref()), space);
        }
        if column.held.is_none()
            && column.fitted.is_none()
            && let Some(strip) = last.column.shown(rect, last.chrome, last.rtl)
            && state != WindowState::Normal
        {
            // The mount cannot expand the strip while the OS minimizes, maximizes or shows it full screen. Apply the
            // affected axes after restore.
            let expanded = last.previous(window, can_place, state).unwrap_or(app);
            if last.column.collapsed.is_some() {
                if strip.left() != rect.left()
                    && let Some([x, _]) = space.position(expanded)
                {
                    drawn.pending.pos[0].get_or_insert(x);
                }
                drawn.pending.size[0].get_or_insert(expanded.normal.size[0]);
            }
            drawn.pending.size[1].get_or_insert(expanded.normal.size[1]);
        }
        if column.fitted.is_some() {
            drawn.pending.size = [None; 2];
        }
    }
    // Held reports leave normal geometry to the baseline. An applied merge advances it for the next read.
    let merge = !moving && can_place && (edited || drawn.pending != Edits::default());
    let previous = if merge {
        last.as_ref().and_then(Drawn::latest).or(window.native.as_ref())
    } else {
        last.as_ref().map_or(window.native.as_ref(), |last| last.previous(window, can_place, state))
    };
    let mut previous = previous.cloned();
    let action = if moving {
        None
    } else if merge {
        merged(ctx, window, viewport, &mut drawn, &mut previous)
    } else {
        drawn.placement(ctx, viewport, previous.clone()).and_then(|next| report_placement(window, next))
    };
    if let Some(Action::SetNative { placement, .. }) = &action {
        drawn.after.clone_from(placement);
        drawn.report = Some(drawn.source.watch(dock.value()));
    }
    drawn.seen = drawn.placement(ctx, viewport, previous);
    if let (Some(seen), Some(app)) = (&mut drawn.seen, &window.native) {
        drawn.pending.apply(seen, app, space);
    }
    PerViewport::<NativePlacement>::with(ctx, viewport, |kept| kept.0 = Some(drawn));
    action
}

/// Records the app's pending geometry, with the host's latest geometry on the other axes and window
/// state from the OS ([`reported`]). Sends the position and the size the column takes from its rect, within the
/// window's limits. A minimized column takes its rect's width and keeps the expanded height for the model. A
/// collapsed or fitted column sets its own shown size.
fn merged<P: Clone>(
    ctx: &Context,
    window: &Floating<P>,
    viewport: ViewportId,
    drawn: &mut Drawn,
    previous: &mut Option<Placement>,
) -> Option<Action<P>> {
    let panel = window.panels().next()?;
    let app = window.native.as_ref()?;
    let host = WindowHost::of(ctx);
    let mut next = keeping(ctx, viewport, previous.clone(), WindowHost::observed_placement, |shown| drawn.kept(shown))?;
    let column = drawn.column;
    if column.fitted.is_some()
        && let Some(placed) = drawn.placement(ctx, viewport, previous.clone())
    {
        next.normal.size = placed.normal.size;
    }
    drawn.pending.apply(&mut next, app, DesktopSpace::of(ctx));
    let at = next.position().map(Pos2::from);
    let rect = Rect::from_min_size(at.unwrap_or(Pos2::ZERO), next.normal.size.into());
    let shown = column.shown(rect, drawn.chrome, drawn.rtl);
    let pos = at.map(|_| shown.unwrap_or(rect).min);
    let size = match shown {
        Some(strip) if column.collapsed.is_none() && drawn.pending.size[0].is_some() => Some(strip.size()),
        None if column.fitted.is_none() => Some(rect.size()),
        _ => None,
    };
    let (applied, size) = host.keep_merged_with_status(viewport, pos, size);
    if applied {
        drawn.pending = Edits::default();
        if let Some(size) = size {
            next.normal.size[0] = size.x;
            if shown.is_none() {
                next.normal.size[1] = size.y;
            }
        }
        // Keep the expanded size available to the next mount even when the app has yet to apply this report.
        drawn.rect = Rect::from_min_size(drawn.rect.min, next.normal.size.into());
        // An inner-only report needs the new expanded position after the pending edits are cleared.
        *previous = Some(next.clone());
    }
    (Some(&next) != window.native.as_ref()).then(|| Action::set_native(panel.clone(), Some(next)))
}

/// The placement of the native window `window`, shown in `viewport` (`DockAreaOutput::windows`), as the dock knows it
/// before it next draws: where the window last saw itself or the dock last sent it, with the axes the app changed in
/// [`Floating::native`] since the dock last drew, and with the expanded size of a collapsed or minimized window. A report
/// reaches [`Floating::native`] only through the actions of the pass that reads it, so an app that changes part of a
/// native window's place (its width alone) takes the rest from here. The dock keeps the app's changes to position and
/// size, including edits still waiting to be sent, and takes changed OS reports for the other geometry. The OS
/// controls whether the window is maximized or full screen. While the OS holds it, the placement keeps its normal
/// geometry. A host without window commands reads the runtime geometry. Returns `None` until a placement is known
/// for the window in `viewport` and after the runtime drops it.
pub fn native_place<P>(ctx: &Context, window: &Floating<P>, viewport: ViewportId) -> Option<Placement> {
    let drawn = last_draw(ctx, viewport)?;
    let space = DesktopSpace::of(ctx);
    let can_place = WindowHost::of(ctx).shell().caps.contains(Caps::WINDOW_COMMANDS);
    if drawn.edited(window) && can_place {
        // As the next draw merges them: the axes the app changed, over the latest runtime geometry and window state.
        let app = window.native.as_ref()?;
        let base = drawn.latest().or(drawn.after.as_ref());
        let mut pending = drawn.pending;
        pending.update(app, base, space);
        if drawn.column.fitted.is_some() {
            // A fitted column sets its own size.
            pending.size = [None; 2];
        }
        let mut next = drawn.placement(ctx, viewport, base.cloned()).unwrap_or_else(|| app.clone());
        pending.apply(&mut next, app, space);
        return Some(next);
    }
    let previous = drawn.previous(window, can_place, shell_of(ctx, viewport).window.state);
    let mut next = drawn.placement(ctx, viewport, previous.cloned()).or_else(|| previous.cloned());
    if can_place && let (Some(next), Some(app)) = (&mut next, &window.native) {
        drawn.pending.apply(next, app, space);
    }
    let _ = PerViewport::<NativePlacement>::with_existing(ctx, viewport, |kept| {
        if let Some(drawn) = &mut kept.0 {
            drawn.read.clone_from(&next);
        }
    });
    next
}

fn last_draw(ctx: &Context, viewport: ViewportId) -> Option<Drawn> {
    PerViewport::<NativePlacement>::with_existing(ctx, viewport, |kept| kept.0.clone()).flatten()
}

/// The action that records the place a drop moves the native window `window` to: `rect`, the rect the layout keeps for
/// it ([`in_app`]), at its place on the desktop, the window keeping its own size. An open window stays at its recorded
/// placement ([`opening`]), so a move of its rect alone would leave it where it was. `None` for a window with no
/// recorded placement, which opens at its rect ([`restore`]), and while the main window has not reported its place.
#[doc(hidden)]
pub fn dropped<P: Clone>(ctx: &Context, window: &Floating<P>, rect: Rect) -> Option<Action<P>> {
    let panel = window.panels().next()?;
    let mut next = window.native.clone()?;
    let main = WindowHost::of(ctx).facts(ViewportId::ROOT)?;
    let at = rect.min + main.inner.min.to_vec2();
    next.normal.pos = at.into();
    next.position_px = Some([(at.x * next.scale).round() as i32, (at.y * next.scale).round() as i32]);
    next.maximized = false;
    next.fullscreen = false;
    Some(Action::set_native(panel.clone(), Some(next)))
}

/// Sends the native window shown in `viewport`, which the dock model records at `recorded` (its outer top-left
/// corner and inner size), to `rect` where it differs by more than rounding: the place the dock gives a window it
/// sizes itself (a column with steps). The window's next report is that place, which [`reported`] records.
#[doc(hidden)]
pub fn send_to(ctx: &Context, viewport: ViewportId, recorded: Rect, rect: Rect) {
    let differs = |delta: Vec2| delta.x.abs() > SETTLED || delta.y.abs() > SETTLED;
    let host = WindowHost::of(ctx);
    if differs(rect.min - recorded.min) {
        host.act(viewport, WindowAction::SetOuterPosition(rect.min));
    }
    if differs(rect.size() - recorded.size()) {
        host.act(viewport, WindowAction::SetInnerSize(rect.size()));
    }
}

/// Brings the group that `output` reports on to the front of the windows it overlaps when `asked`
/// ([`FloatingGroup::raise`](super::FloatingGroup::raise)), and an OS window also when the user began moving or
/// resizing it this pass (that press already brings a layer forward). An OS window is raised and focused; a layer's
/// family comes in front of the other layers at the end of the pass.
pub(crate) fn raise(ctx: &Context, output: &FloatingGroupOutput, asked: bool) {
    let host = WindowHost::of(ctx);
    match host.viewport_of(output.response.id) {
        Some(viewport) => {
            let began = output.placed.is_some_and(|change| change.phase == GesturePhase::Begin);
            if asked || began {
                host.act(viewport, WindowAction::Focus);
            }
        }
        None if asked => overlay::raise(ctx, output.response.id),
        None => {}
    }
}

/// Fades the native window of the group that `output` reports on while its drag highlights a drop target, and makes
/// it opaque again otherwise: over empty space, for a move that cannot dock and while Ctrl or Cmd keeps the drop
/// floating (the target then takes no drop and shows no mark). Every way a drag ends brings the opacity back, because
/// this runs in each pass of the group. The group runs in its parent's pass, so the window is the group's own, not the
/// running viewport.
pub(crate) fn fade(ctx: &Context, output: &FloatingGroupOutput) {
    let host = WindowHost::of(ctx);
    let Some(viewport) = host.viewport_of(output.response.id) else { return };
    let highlighted = drag::moves(ctx, viewport) && drag::mark(ctx).is_some();
    host.act(viewport, WindowAction::SetOpacity(if highlighted { craft_theme::Opacity::MOVING } else { 1.0 }));
}
