//! Native dock windows: a floating dock group that shows in an OS window of its own.
//!
//! A native group is a [`FloatingGroup`](super::FloatingGroup) mounted in a viewport. The container does the window
//! work: its title row moves the window, its grips resize it, its limits are the window's, and the OS close is the
//! group's Close action. What is left is policy, in these functions: whether a window of the dock model gets an
//! OS window, what kind of window it is, where it opens on the connected monitors, and what the dock model records
//! when the OS moves or resizes it. `DockArea` and `FloatingGroup` call them. A native window keeps the
//! [`Placement`] app windows keep, and opens where [`place`] puts it.

use super::{DockConfig, FloatingGroupOutput, PanelSpec, WindowColumn};
use crate::runtime::frame::{PerViewport, Stored};
use crate::runtime::windows::{WindowAction, WindowHost, WindowSpec};
use crate::runtime::{drag, memory, overlay, pointer};
use craft_behavior::dock::{Action, Floating};
use craft_behavior::placement::{Defaults, Placement, monitor_of, place};
use craft_behavior::{Buttons, GesturePhase, Monitor, MonitorKey};
use craft_host::target::{Os, WindowKind};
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
    /// The height of the work area of the monitor an OS window opens on, in desktop points, when the window opens at
    /// a size its content sets ([`opening`]'s `shown`) and the platform lists that monitor. `None` otherwise.
    pub room: Option<f32>,
    /// The scale of the placement an OS window with [`room`](Self::room) opens from: its pixels per desktop point.
    /// `None` otherwise.
    pub scale: Option<f32>,
}

/// Whether the groups of panels with `specs` open OS windows: the dock's `config` turns them on, the platform opens
/// them over the dock's window this pass (the rule the group's mount falls back to a layer by) and reports where they
/// are, and every panel allows it.
pub(crate) fn allowed(ctx: &Context, config: &DockConfig, specs: &[PanelSpec]) -> bool {
    opens_os_windows(ctx, config) && specs.iter().all(|spec| spec.allow_native)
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

/// Where `window` opens on the desktop, in desktop points: its saved placement [`place`]d against the connected
/// monitors, with the main window's monitor as the home of a window whose position is unknown. A window with no
/// position, and one never shown in an OS window, opens where its group sits in the main window.
pub fn restore<P>(ctx: &Context, window: &Floating<P>) -> Rect {
    restored(ctx, window, None, None, None).0
}

/// [`restore`], for a window that shows at `shown` when its content sets its size (a column with steps), else at
/// its placement's size: placed for that size, and moved the least that puts it fully in the work area of the monitor
/// it lands on. With the rect, that work area's height. A window taller than the work area keeps its top there.
/// With `chosen_at`, the window lands where it would at that size instead, and shows at `shown` there. With the
/// height, the placement's scale, where the window opens at a saved place. `group` is the id of the group that shows
/// the window, under which a window with no saved place keeps the monitor it wrapped to fit.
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
    let home = main.and_then(|facts| {
        let (scale, outer) = (facts.scale?, facts.outer.unwrap_or(facts.inner));
        let on = monitor_of(&monitors, Rect::from_min_max(outer.min * scale, outer.max * scale))?;
        monitors.iter().position(|monitor| monitor == on)
    });
    let mut saved = window.native.clone();
    if let (Some(saved), Some(size)) = (saved.as_mut(), chosen_at.or(shown)) {
        saved.normal.size = size.into();
    }
    let size = shown.unwrap_or(window.rect.size());
    let mut placed = place(saved.as_ref(), &monitors, home, &Defaults::new(size.into(), [1.0; 2]));
    // A window placed on its saved monitor at `chosen_at` starts from its saved place there, in pixels at the scale
    // the placement chose, which the work area below moves only as far as `shown` needs.
    if chosen_at.is_some()
        && let Some(own) = window.native.as_ref().filter(|own| own.position().is_some() && own.monitor.is_some() && own.monitor == placed.monitor)
    {
        placed.normal.pos = own.normal.pos;
        placed.position_px = own.position_px;
    }
    let at = placed.position().map(Pos2::from).or_else(|| main.map(|facts| facts.inner.min + window.rect.min.to_vec2()));
    let rect = Rect::from_min_size(at.unwrap_or(window.rect.min), shown.unwrap_or(Vec2::from(placed.normal.size)));
    let Some(size) = shown else { return (rect, None, None) };
    // The scale that takes the rect to a monitor's desktop pixels: a saved place's is the placement's scale. A place in
    // the main window's points is at the interface zoom and, on macOS, where points are shared desktop points, at that
    // monitor's own scale; elsewhere at the main window's scale. A placement with no place can name another monitor,
    // whose scale is not the one the main window's points are in.
    let zoom = ctx.zoom_factor();
    let saved_place = placed.position().is_some();
    let positive = |scale: f32| (scale.is_finite() && scale > 0.0).then_some(scale);
    let main_scale = main.and_then(|facts| facts.scale).and_then(positive).unwrap_or(placed.scale);
    let mac = host.shell().os == Os::Mac;
    let scale_on = |monitor: &Monitor| {
        if saved_place {
            placed.scale
        } else if mac {
            positive(monitor.scale).unwrap_or(main_scale) * zoom
        } else {
            main_scale * zoom
        }
    };
    // A saved place is on its saved monitor. A window with none is on the monitor under its top-left corner, which a
    // wrap to more steps does not move, else on the one that shows most of it.
    let by_key = placed.monitor.as_ref().filter(|_| saved_place).and_then(|key| monitors.iter().find(|monitor| monitor.key == *key));
    let under_corner = || {
        monitors.iter().find(|monitor| {
            let (bounds, corner) = (monitor.rect_px(), rect.min * scale_on(monitor));
            bounds.min.x <= corner.x && corner.x < bounds.max.x && bounds.min.y <= corner.y && corner.y < bounds.max.y
        })
    };
    // On macOS a window with no saved place is measured on each monitor at that monitor's own scale, and is on the one
    // that shows most of it in desktop points; when none shows it, it is on the nearest at the main window's scale. A
    // window that wrapped after it opened at `chosen_at` is measured at that size, and keeps that monitor in later
    // passes and wraps, where it shows at the wrapped size, until it is at a recorded placement.
    let picked = Rect::from_min_size(rect.min, chosen_at.unwrap_or(size));
    let at_scale = |scale: f32| Rect::from_min_max(picked.min * scale, picked.max * scale);
    let kept_id = group.filter(|_| !saved_place).map(wrapped_on_id);
    let kept = || {
        let key = memory::with_session(ctx, kept_id?, |kept: &mut Option<MonitorKey>| kept.clone())?;
        monitors.iter().find(|monitor| monitor.key == key)
    };
    let shown_on = |monitor: &Monitor| {
        let scale = scale_on(monitor);
        let overlap = at_scale(scale).intersect(monitor.rect_px());
        overlap.width().max(0.0) * overlap.height().max(0.0) / (scale * scale)
    };
    let most = || {
        let shown = (mac && !saved_place)
            .then(|| {
                monitors
                    .iter()
                    .filter(|monitor| monitor.size_px.iter().all(|v| *v > 0))
                    .map(|monitor| (monitor, shown_on(monitor)))
                    .filter(|(_, area)| *area > 0.0)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(monitor, _)| monitor)
            })
            .flatten();
        shown.or_else(|| monitor_of(&monitors, at_scale(if saved_place { placed.scale } else { main_scale * zoom })))
    };
    let rewrap = chosen_at.is_some();
    let Some(on) = by_key.or_else(under_corner).or_else(kept).or_else(most) else {
        return (rect, None, None);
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
    (Rect::from_min_size(min, size), Some(room), saved_place.then_some(placed.scale))
}

/// How `window` shows: in an OS window where `config`, the platform and its panels allow one, else in the app window
/// at its own rect. `specs` are its panels' specs; `group` is the id of the group that shows it. A window that opens
/// opens at its [`restore`]d rect; an open window stays at the placement the dock model recorded for it, so the
/// monitor fit of `restore` never sends back a place the user gave it.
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
    rewrapped(ctx, config, window, specs, (group, continues), shown, None)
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
    let layer = Opening { rect: window.rect, spec: None, waits: false, room: None, scale: None };
    if !allowed(ctx, config, specs) {
        return layer;
    }
    let open = WindowHost::of(ctx).viewport_of(group).is_some();
    if !open {
        let takes_over = continues && window.native.is_none() && pointer::frame(ctx).buttons.contains(Buttons::PRIMARY);
        if takes_over || pointer::pressed_part(ctx, group).is_some() || drag::sourced_by(ctx, group) {
            return Opening { waits: true, ..layer };
        }
    }
    let recorded = window.native.as_ref().filter(|_| open).and_then(|native| {
        let at = native.position()?;
        Some(Rect::from_min_size(Pos2::from(at), Vec2::from(native.normal.size)))
    });
    let (rect, room, scale) = match recorded {
        Some(rect) => {
            memory::with_session(ctx, wrapped_on_id(group), |kept: &mut Option<MonitorKey>| *kept = None);
            (rect, None, None)
        }
        None => restored(ctx, window, shown, chosen_at, Some(group)),
    };
    Opening { rect, spec: Some(spec_for(specs)), waits: false, room, scale: room.and(scale) }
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
    let panel = window.panels().next()?;
    let next = keeping(WindowHost::of(ctx).placement(viewport, window.native.clone())?, kept);
    let settled = window.native.as_ref().is_some_and(|saved| {
        let near = (0..2).all(|i| (saved.normal.size[i] - next.normal.size[i]).abs() <= SETTLED);
        let mut next = next.clone();
        next.normal = saved.normal;
        near && next == *saved
    });
    (!settled).then(|| Action::set_native(panel.clone(), Some(next)))
}

/// `next`, the placement of a native window where the OS shows it, with the rect `kept` gives for that rect (outer
/// top-left corner and inner size, in desktop points), as [`reported`] records it.
fn keeping(mut next: Placement, kept: impl FnOnce(Rect) -> Rect) -> Placement {
    if let (false, false, Some(at)) = (next.maximized, next.fullscreen, next.position()) {
        let rect = kept(Rect::from_min_size(Pos2::from(at), Vec2::from(next.normal.size)));
        next.normal.size = rect.size().into();
        next.normal.pos = rect.min.into();
        next.position_px = Some([(rect.min.x * next.scale).round() as i32, (rect.min.y * next.scale).round() as i32]);
    }
    next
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
    /// The root frame in which the pass runs.
    frame: u64,
    /// The placement the dock model holds at the start of the pass.
    before: Option<Placement>,
    /// Native action revision before the pass and after its report is applied.
    revisions: (u64, u64),
    /// The most recent runtime placement returned before the app's pending edit, used as its baseline.
    read: Option<Placement>,
    /// The placement the dock model holds for the window once the pass's actions are applied.
    after: Option<Placement>,
    /// The runtime placement immediately after the pass, used as an edit baseline until the app reads its placement.
    seen: Option<Placement>,
}

impl Drawn {
    /// The rect `kept` gives for `shown`, the rect the OS shows the window at.
    fn kept(&self, shown: Rect) -> Rect {
        self.column.kept(shown, self.rect, self.chrome, self.rtl)
    }

    /// Whether the app changed the placement the dock model holds for `window`, read in root frame `frame`: the model
    /// holds neither the placement and revision the pass recorded nor, in the frame of the pass, the ones it held
    /// before the pass (a host that has not applied the report). Applied actions distinguish an undo from that host.
    fn edited<P>(&self, window: &Floating<P>, frame: u64) -> bool {
        window.native.is_some()
            && (window.native != self.after || window.native_revision() != self.revisions.1)
            && (frame != self.frame || window.native != self.before || window.native_revision() != self.revisions.0)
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
/// OS: the window keeps what the app changed and takes the rest from its latest known placement, updated by changed
/// OS reports, and is sent there.
#[doc(hidden)]
pub fn recorded<P: Clone>(
    ctx: &Context,
    window: &Floating<P>,
    viewport: ViewportId,
    column: WindowColumn,
    (rect, chrome, rtl): (Rect, f32, bool),
    moving: bool,
) -> Option<Action<P>> {
    let last = PerViewport::<NativePlacement>::with(ctx, viewport, |kept| kept.0.take());
    let frame = WindowHost::of(ctx).root_frame();
    let revision = window.native_revision();
    let mut drawn = Drawn {
        column,
        rect,
        chrome,
        rtl,
        frame,
        before: window.native.clone(),
        after: window.native.clone(),
        seen: None,
        revisions: (revision, revision),
        read: None,
    };
    let action = if moving {
        None
    } else if let Some(base) = last.filter(|last| last.edited(window, frame)).and_then(|last| last.read.or(last.seen).or(last.after)) {
        merged(ctx, window, viewport, &drawn, &base)
    } else {
        reported(ctx, window, viewport, |shown| drawn.kept(shown))
    };
    if let Some(Action::SetNative { placement, .. }) = &action {
        drawn.after.clone_from(placement);
        drawn.revisions.1 = revision.wrapping_add(1);
    }
    drawn.seen = WindowHost::of(ctx).placement(viewport, drawn.after.clone()).map(|seen| keeping(seen, |shown| drawn.kept(shown)));
    PerViewport::<NativePlacement>::with(ctx, viewport, |kept| kept.0 = Some(drawn));
    action
}

/// Records the geometry the app changed from `base`, with the host's latest geometry on the other axes and window
/// state from the OS ([`reported`]). The window is sent to the merged position. When it shows at its rect, the window and the model
/// use the merged size within the window's size limits. The model records the merged expanded size for a
/// content-sized window.
fn merged<P: Clone>(ctx: &Context, window: &Floating<P>, viewport: ViewportId, drawn: &Drawn, base: &Placement) -> Option<Action<P>> {
    let panel = window.panels().next()?;
    let app = window.native.as_ref()?;
    let host = WindowHost::of(ctx);
    let mut next = keeping(host.observed_placement(viewport, window.native.clone())?, |shown| drawn.kept(shown));
    // A change of more than half a physical pixel, as the window host sends one.
    let scale = app.scale.max(1.0);
    let changed = |a: f32, b: f32| (a - b).abs() * scale > SETTLED;
    let mut at = next.position();
    match (app.position(), base.position(), at.as_mut()) {
        (Some(app_at), Some(base_at), Some(at)) => (0..2).filter(|&i| changed(app_at[i], base_at[i])).for_each(|i| at[i] = app_at[i]),
        (app_at, base_at, _) if app_at != base_at => at = app_at,
        _ => {}
    }
    for i in 0..2 {
        if changed(app.normal.size[i], base.normal.size[i]) {
            next.normal.size[i] = app.normal.size[i];
        }
    }
    if let Some(at) = at {
        next.normal.pos = at;
    }
    next.position_px = at.map(|at| at.map(|v| (v * next.scale).round() as i32));
    // A window whose content sets its size (collapsed, minimized or a column with steps) keeps the size it shows at.
    let column = drawn.column;
    let shows_rect = column.held.is_none() && column.collapsed.is_none() && column.fitted.is_none();
    let size = Vec2::from(next.normal.size);
    let pos = at.map(|at| {
        let rect = Rect::from_min_size(Pos2::from(at), size);
        column.shown(rect, drawn.chrome, drawn.rtl).unwrap_or(rect).min
    });
    if let Some(size) = host.keep_merged(viewport, pos, shows_rect.then_some(size)) {
        next.normal.size = size.into();
    }
    (Some(&next) != window.native.as_ref()).then(|| Action::set_native(panel.clone(), Some(next)))
}

/// The placement of the native window `window`, shown in `viewport` (`DockAreaOutput::windows`), as the dock knows it
/// before it next draws: a placement the app gave [`Floating::native`] since the dock last drew, else where the window
/// last saw itself or the dock last sent it, with the expanded size of a collapsed or minimized window. A report
/// reaches [`Floating::native`] only through the actions of the pass that reads it, so an app that changes part of a
/// native window's place (its width alone) takes the rest from here. The dock keeps the app's changes to position and
/// size and takes changed OS reports for the other geometry. The OS controls whether the window is maximized or full screen.
/// Apply placement changes through [`Action::SetNative`] so a same-frame restore can be distinguished from an
/// unapplied report. Returns `None` before the dock shows the window in `viewport` and after the runtime drops it.
pub fn native_place<P>(ctx: &Context, window: &Floating<P>, viewport: ViewportId) -> Option<Placement> {
    let drawn = PerViewport::<NativePlacement>::with_existing(ctx, viewport, |kept| kept.0.clone()).flatten()?;
    if drawn.edited(window, WindowHost::of(ctx).root_frame()) {
        return window.native.clone();
    }
    let next = WindowHost::of(ctx)
        .placement(viewport, window.native.clone())
        .map(|next| keeping(next, |shown| drawn.kept(shown)))
        .or_else(|| window.native.clone());
    let _ = PerViewport::<NativePlacement>::with_existing(ctx, viewport, |kept| {
        if let Some(drawn) = &mut kept.0 {
            drawn.read.clone_from(&next);
        }
    });
    next
}

/// The action that records the place a drop in the main window moves the native window `window` to: `rect`, the
/// window's rect in the main window's points the drop marked, at its place on the desktop, the window keeping its own
/// size. An open window stays at its recorded placement ([`opening`]), so a move of its rect alone would leave it where
/// it was. `None` for a window with no recorded placement, which opens at its rect ([`restore`]), and while the main
/// window has not reported its place.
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
