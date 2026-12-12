//! Saved window placement: reading, writing and recording it in the placement store, and what the runtime still does
//! for a root window opened at a saved placement once the window shows.

use super::host::{monitors, scale_of};
use super::{Geometry, Record, WindowAction, act, shared};
use crate::runtime::egui::{pass, viewports};
use crate::runtime::frame::PerViewport;
use craft_behavior::placement::{Placement, monitor_of};
use craft_host::target::{Backend, Os, ShellInfo};
use egui::{Context, Pos2, Rect, Vec2, ViewportId};

/// The least a restored window can come out off its saved size or corner, in points, that is not the rounding of its
/// size to whole pixels.
const SHORT_LEAST: f32 = 1.0;

/// How long the window manager has to maximize a root window the runtime maximizes again on X11 before the request
/// counts as refused, in seconds: it answers within a few frames.
const MAXIMIZE_WAIT: f64 = 2.0;

/// What the runtime still does for a root window opened at a saved placement (`InstallSpec::restored`) once the window
/// shows ([`follow_restore`]). Until it is done, the root window's placement is not recorded, so the store keeps the
/// placement the window opened at.
pub(super) enum Restore {
    /// macOS: AppKit opens a window that nearly fills its screen smaller than asked, and lets it grow once it shows, so
    /// the saved size is asked again ([`regrow`]). `asked` keeps the request frame from recording the smaller size.
    Regrow { saved: Placement, asked: bool },
    /// X11: eframe shows the root window after its first frame, and the window manager ignores a maximize asked of a
    /// hidden window, so the window is maximized again once it shows ([`maximize`]). `size` is the saved normal size,
    /// in points at zoom 1; `asked` the pass time the maximize was asked at.
    Maximize { size: [f32; 2], asked: Option<f64> },
}

impl Restore {
    /// What a root window opened at `placed` on `shell` still needs once it shows; `None` where it opens as asked. A
    /// full-screen placement opens at the system's size. On macOS a maximized window takes the system's size too, and
    /// one with no saved position opens where the system puts it.
    pub(super) fn of(shell: &ShellInfo, placed: Placement) -> Option<Restore> {
        if placed.fullscreen {
            return None;
        }
        if shell.os == Os::Mac {
            return (!placed.maximized && placed.position_px.is_some()).then_some(Restore::Regrow { saved: placed, asked: false });
        }
        (shell.backend == Backend::X11 && placed.maximized).then_some(Restore::Maximize { size: placed.normal.size, asked: None })
    }
}

/// The placement saved under `key`.
pub(crate) fn saved_placement(ctx: &Context, key: &str) -> Option<Placement> {
    let store = shared(ctx, |shared| shared.store.clone())?;
    let store = store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    store.get(key)
}

/// Saves `placement` under `key`; the end hook writes the file.
pub(crate) fn save_placement(ctx: &Context, key: &str, placement: &Placement) {
    let Some(store) = shared(ctx, |shared| shared.store.clone()) else { return };
    store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).set(key, placement);
}

/// The interface zoom of the running pass, when the frame's window facts were measured at it: egui-winit measures them
/// before the frame, at the zoom then in force, and a zoom the frame sets applies from its first pass. `None` in the
/// frame of a change of zoom.
fn settled_zoom(ctx: &Context) -> Option<f32> {
    let zoom = ctx.zoom_factor();
    let measured = shared(ctx, |shared| shared.facts_zoom).unwrap_or(zoom);
    (measured == zoom).then_some(zoom)
}

/// The interface zoom the running frame's window facts were measured at, read in `set_input`: egui-winit measures them
/// before the frame, at the zoom then in force, so in the frame of a change of zoom it is the zoom before.
fn measured_zoom(ctx: &Context) -> f32 {
    shared(ctx, |shared| shared.facts_zoom).unwrap_or_else(|| ctx.zoom_factor())
}

/// Keeps the window's placement in the store, as [`placement_of`] records it, in the store's points at zoom 1
/// (`craft_behavior::placement`): egui's rects are points at the interface zoom. A frame whose window facts were
/// measured at another zoom than its own (the frame of a change of zoom) records nothing; the next one does. A
/// minimized window keeps the last placement it was shown at: Windows reports it as 0 × 0 far off screen, which would
/// reopen at egui's size floor. Where the platform tells no window position (Wayland), egui reports no window rect:
/// the size is then the pass's content rect, and the size and state are recorded while the position stays as it was.
pub(super) fn record_placement(ctx: &Context, viewport: ViewportId, key: &str, facts: &viewports::Facts) {
    if facts.minimized {
        return;
    }
    let Some(zoom) = settled_zoom(ctx) else { return };
    let mut facts = *facts;
    if facts.inner.is_none() {
        let content = ctx.input(|input| input.content_rect());
        facts.inner = Some(content).filter(|rect| rect.is_finite() && rect.width() > 0.0 && rect.height() > 0.0);
        facts.outer = None;
    }
    let Some(inner) = facts.inner else { return };
    let geometry = Geometry { inner, outer: facts.outer, scale: facts.native_scale, zoom, maximized: facts.maximized, fullscreen: facts.fullscreen };
    let unchanged = PerViewport::<Record>::with(ctx, viewport, |record| record.placed.replace(geometry) == Some(geometry));
    if unchanged {
        return;
    }
    let at_zoom_1 = viewports::Facts { inner: Some(inner * zoom), outer: facts.outer.map(|outer| outer * zoom), ..facts };
    if let Some(mut next) = placement_of(ctx, &at_zoom_1, saved_placement(ctx, key)) {
        next.zoom = zoom;
        save_placement(ctx, key, &next);
    }
}

/// `previous` (or a new record) updated to where the window with `facts` is: its scale, its state, its size and
/// outer position unless it is maximized or full screen (which keep the last normal ones), and the monitor showing
/// most of it, all in the points of `facts`. App windows record their placement with this at zoom 1
/// ([`record_placement`]); the dock model keeps its native windows' placements in egui points
/// (`WindowHost::placement`). `None` before the window has an inner rect and a scale.
pub(super) fn placement_of(ctx: &Context, facts: &viewports::Facts, previous: Option<Placement>) -> Option<Placement> {
    let inner = facts.inner?;
    let scale = scale_of(ctx, facts)?;
    let mut next = previous.unwrap_or_else(|| Placement::new(inner.size().into(), scale));
    next.scale = scale;
    next.maximized = facts.maximized;
    next.fullscreen = facts.fullscreen;
    if !facts.maximized && !facts.fullscreen {
        next.normal.size = inner.size().into();
        if let Some(outer) = facts.outer {
            next.normal.pos = [outer.min.x, outer.min.y];
            next.position_px = Some([(outer.min.x * scale).round() as i32, (outer.min.y * scale).round() as i32]);
            let outer_px = Rect::from_min_max(outer.min * scale, outer.max * scale);
            if let Some(monitor) = monitor_of(&monitors(ctx), outer_px) {
                next.monitor = Some(monitor.key.clone());
            }
        }
    }
    Some(next)
}

/// Finishes the restore of a root window opened at a saved placement ([`Restore`]), in the root's end hook before its
/// placement is recorded. Returns whether the restore still runs, so the record waits. A frame's later passes have
/// its first pass's facts, so only the first decides.
pub(super) fn follow_restore(ctx: &Context) -> bool {
    if !pass::first_of_frame(ctx) {
        return shared(ctx, |shared| shared.restore.is_some());
    }
    let Some(mut restore) = shared(ctx, |shared| shared.restore.take()) else { return false };
    let done = match &mut restore {
        Restore::Regrow { saved, asked } => regrow(ctx, saved, asked),
        Restore::Maximize { size, asked } => maximize(ctx, *size, asked),
    };
    if !done {
        shared(ctx, |shared| shared.restore = Some(restore));
    }
    !done
}

/// The Mac restore: asks again for the saved size of a root window that came out smaller. Only a window whose outer
/// corner is still the saved one, and only to a size whose outer frame fits its monitor: a window the system moved (a
/// monitor gone or smaller) stays where the system put it, because the monitor's place on the desktop is not known
/// here to check the saved frame against. The saved corner is sent again after the size, since winit places a Mac
/// window's frame from its current size. Decided once, in the first frame after eframe's hidden first one, before the
/// user can have resized the window it shows; that frame's window facts are taken at the zoom they were measured at,
/// so a change of zoom in the frame does not put the decision off. Nothing for a window that is maximized, full screen
/// or minimized by then. Returns whether recording can resume.
fn regrow(ctx: &Context, saved: &Placement, asked: &mut bool) -> bool {
    if *asked {
        // The request frame still had the old facts. Record what this frame reports, even if the size did not change.
        return true;
    }
    if pass::root_frame_nr(ctx) == 0 {
        // The next frame decides.
        ctx.request_repaint();
        return false;
    }
    let facts = viewports::current(ctx);
    if facts.maximized || facts.fullscreen || facts.minimized {
        return true;
    }
    let monitor = ctx.input(|input| input.viewport().monitor_size).filter(|monitor| monitor.is_finite());
    let (Some(inner), Some(monitor), Some(corner)) = (facts.inner.filter(|inner| inner.is_finite()), monitor, saved.position()) else {
        return true;
    };
    // The facts are points at the zoom they were measured at, the commands points at the frame's own zoom, and the
    // store keeps the outer corner and the inner size in points at zoom 1.
    let zoom = ctx.zoom_factor();
    let to_frame = measured_zoom(ctx) / zoom;
    let (inner, monitor) = (inner * to_frame, monitor * to_frame);
    let outer = facts.outer.filter(|outer| outer.is_finite()).map_or(inner, |outer| outer * to_frame);
    let corner = Pos2::from(corner) / zoom;
    let size = Vec2::from(saved.normal.size) / zoom;
    let frame = (outer.size() - inner.size()).max(Vec2::ZERO);
    let short = (size - inner.size()).max_elem() > SHORT_LEAST;
    let in_place = (outer.min - corner).abs().max_elem() <= SHORT_LEAST;
    let fits = size.x + frame.x <= monitor.x && size.y + frame.y <= monitor.y;
    if short && in_place && fits {
        *asked = act(ctx, ViewportId::ROOT, WindowAction::SetInnerSize(size));
        act(ctx, ViewportId::ROOT, WindowAction::SetOuterPosition(corner));
    }
    !*asked
}

/// The X11 restore: maximizes the root window again in the first frame after eframe's hidden first one, once. Done
/// when the window reports maximized, or when the window manager refused it: no answer within [`MAXIMIZE_WAIT`]
/// seconds, or a window whose size the user changed from the saved one first, whose placement is recorded from then
/// on. Until the window manager has maximized it, X11 can report the window where its contents were before the window
/// manager's frame went round them, which would record its normal place a title bar lower. Returns whether it is done.
fn maximize(ctx: &Context, size: [f32; 2], asked: &mut Option<f64>) -> bool {
    let facts = viewports::current(ctx);
    if facts.maximized {
        return true;
    }
    let now = pass::now(ctx);
    let Some(at) = *asked else {
        if pass::root_frame_nr(ctx) > 0 {
            *asked = Some(now);
            act(ctx, ViewportId::ROOT, WindowAction::SetMaximized(true));
        }
        return false;
    };
    let resized =
        settled_zoom(ctx).zip(facts.inner).is_some_and(|(zoom, inner)| (inner.size() * zoom - Vec2::from(size)).abs().max_elem() > SHORT_LEAST);
    resized || now - at > MAXIMIZE_WAIT
}
