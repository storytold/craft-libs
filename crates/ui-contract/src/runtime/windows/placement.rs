//! Saved window placement: reading, writing and recording it in the placement store, and what the runtime still does
//! for a root window opened at a saved placement once the window shows.

use super::host::{monitors, scale_of};
use super::{Geometry, Record, WindowAction, act, os_of, shared};
use crate::runtime::egui::{pass, repaint, viewports};
use crate::runtime::frame::PerViewport;
use craft_behavior::Monitor;
use craft_behavior::placement::{Placement, monitor_of};
use craft_host::target::{Backend, Os, ShellInfo};
use egui::{Context, Rect, Vec2, ViewportId, ViewportInfo};

/// The least a window's size can change, in points, that is not the rounding of its size to whole pixels.
const SHORT_LEAST: f32 = 1.0;

/// How long the window manager has to maximize a root window the runtime maximizes again on X11 before the request
/// counts as refused, in seconds: it answers within a few frames.
const MAXIMIZE_WAIT: f64 = 2.0;

/// What the runtime still does for a root window opened at a saved placement (`InstallSpec::restored`) once the window
/// shows ([`follow_restore`]). Until it is done, the root window's placement is not recorded, so the store keeps the
/// placement the window opened at.
pub(super) enum Restore {
    /// X11: eframe shows the root window after its first frame, and the window manager ignores a maximize asked of a
    /// hidden window, so the window is maximized again once it shows ([`maximize`]). `asked` is the pass time the
    /// maximize was asked of the shown window at, and the window's first known size from then on, in points at zoom 1.
    Maximize { asked: Option<(f64, Option<Vec2>)> },
}

impl Restore {
    /// What a root window opened at `placed` on `shell` still needs once it shows: a window opened maximized is
    /// maximized again on X11. A full-screen placement opens at the system's size, and so does a maximized window on
    /// macOS.
    pub(super) fn of(shell: &ShellInfo, placed: Placement) -> Option<Restore> {
        if placed.fullscreen || shell.os == Os::Mac {
            return None;
        }
        (shell.backend == Backend::X11 && placed.maximized).then_some(Restore::Maximize { asked: None })
    }
}

/// The root window's state just before it entered full screen, available at graceful shutdown.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct StandardRestart {
    /// Its most recent known unmaximized geometry. An app that launched maximized may have none.
    pub placement: Option<Placement>,
    /// Whether it reported maximized in Standard before entering full screen, or was still being restored maximized.
    pub maximized: bool,
}

/// The root's most recent normal geometry and its active full-screen entry, held only for this run.
#[derive(Default)]
pub(super) struct RootStandardRestart {
    normal: Option<Placement>,
    fullscreen: Option<FullscreenEntry>,
    pub(super) graceful: bool,
}

struct FullscreenEntry {
    standard: Option<StandardRestart>,
    observed: bool,
    leaving: bool,
}

impl RootStandardRestart {
    fn observe(&mut self, fullscreen: bool, normal: Option<Placement>) {
        if fullscreen {
            if let Some(entry) = &mut self.fullscreen {
                entry.observed = true;
            }
            return;
        }
        // An old Standard frame can arrive after the entry command. Once full screen was seen,
        // or an exit was requested, a Standard frame ends this entry.
        if self.fullscreen.as_ref().is_some_and(|entry| entry.observed || entry.leaving) {
            self.fullscreen = None;
        }
        if self.fullscreen.is_none()
            && let Some(normal) = normal
        {
            self.normal = Some(normal);
        }
    }

    pub(super) fn for_graceful_restart(&self) -> Option<StandardRestart> {
        if !self.graceful {
            return None;
        }
        self.fullscreen.as_ref()?.standard.clone()
    }
}

/// The root's input for the running pass, including changes since its last rendered frame. While the X11 restore runs
/// ([`Restore::Maximize`]) the window counts as maximized, as it was saved, with no normal place, whatever it reports.
fn root_standard_facts(ctx: &Context) -> Option<(bool, Option<bool>, Option<Placement>)> {
    let zoom = ctx.zoom_factor();
    // Read before `ctx.input`, which holds the context while the closure runs.
    let monitors = monitors(ctx);
    let restoring = shared(ctx, |shared| matches!(shared.restore, Some(Restore::Maximize { .. })));
    ctx.input(|input| {
        // A really minimized window has no rects. macOS keeps `minimized` set after a restore from the Dock, so the
        // flag alone does not drop a report that carries its inner rect.
        let info = input.raw.viewports.get(&ViewportId::ROOT).filter(|info| info.minimized != Some(true) || info.inner_rect.is_some())?;
        if restoring {
            return Some((info.fullscreen?, Some(true), None));
        }
        Some((info.fullscreen?, info.maximized, normal_placement(info, zoom, &monitors)))
    })
}

fn normal_placement(info: &ViewportInfo, zoom: f32, monitors: &[Monitor]) -> Option<Placement> {
    if info.fullscreen != Some(false) || info.maximized != Some(false) {
        return None;
    }
    let scale = info.native_pixels_per_point.filter(|scale| scale.is_finite() && *scale > 0.0)?;
    // Winit reports the rects in egui points, after dividing by both native scale and UI zoom.
    let mut normal = Placement::new((info.inner_rect?.size() * zoom).into(), scale);
    normal.zoom = zoom;
    if let Some(outer) = info.outer_rect.filter(|outer| outer.min.x.is_finite() && outer.min.y.is_finite()) {
        let pos = outer.min * zoom;
        normal.normal.pos = [pos.x, pos.y];
        normal.position_px = Some([(pos.x * scale).round() as i32, (pos.y * scale).round() as i32]);
        // The monitor showing most of the window, as `placement_of` records it.
        let outer_px = Rect::from_min_max(outer.min * zoom * scale, outer.max * zoom * scale);
        if let Some(monitor) = monitor_of(monitors, outer_px) {
            normal.monitor = Some(monitor.key.clone());
        }
    }
    normal.repaired()
}

pub(super) fn observe_root_standard(ctx: &Context) {
    let Some((fullscreen, _, normal)) = root_standard_facts(ctx) else { return };
    shared(ctx, |shared| shared.standard_restart.observe(fullscreen, normal));
}

/// Keeps the pre-transition geometry before the accepted root OS action is processed.
pub(super) fn note_root_fullscreen_action(ctx: &Context, enter: bool) {
    // The exit hook is in place before there is a capture for it to make available.
    crate::runtime::egui::graceful_exit::ensure_plugin(ctx);
    let Some((fullscreen, maximized, normal)) = root_standard_facts(ctx) else { return };
    shared(ctx, |shared| {
        let restart = &mut shared.standard_restart;
        restart.observe(fullscreen, normal);
        if !enter {
            if let Some(entry) = &mut restart.fullscreen {
                entry.leaving = true;
            }
        } else if let Some(entry) = &mut restart.fullscreen {
            entry.leaving = false;
        } else if !fullscreen {
            let standard = maximized.map(|maximized| StandardRestart { placement: restart.normal.clone(), maximized });
            restart.fullscreen = Some(FullscreenEntry { standard, observed: false, leaving: false });
        }
    });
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
    let measured = shared(ctx, |shared| shared.input_zoom).unwrap_or(zoom);
    (measured == zoom).then_some(zoom)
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
        facts.inner = content_room(ctx);
        facts.outer = None;
    }
    let Some(inner) = facts.inner else { return };
    let geometry = Geometry { inner, outer: facts.outer, scale: facts.native_scale, zoom, maximized: facts.maximized, fullscreen: facts.fullscreen };
    let unchanged = PerViewport::<Record>::with(ctx, viewport, |record| record.placed.replace(geometry) == Some(geometry));
    if unchanged {
        return;
    }
    // `zoom` tells `scale_of` the rects are at zoom 1 already, so a window with no scale of its own finds its monitor
    // from them as they are.
    let at_zoom_1 = viewports::Facts { inner: Some(inner * zoom), outer: facts.outer.map(|outer| outer * zoom), zoom: Some(1.0), ..facts };
    if let Some(mut next) = placement_of(ctx, &at_zoom_1, saved_placement(ctx, key)) {
        next.zoom = zoom;
        save_placement(ctx, key, &next);
    }
}

/// The running pass's content rect, when the window gave it room: what a window that reports no rect (Wayland) is
/// known by.
pub(super) fn content_room(ctx: &Context) -> Option<Rect> {
    Some(ctx.input(|input| input.content_rect())).filter(|rect| rect.is_finite() && rect.width() > 0.0 && rect.height() > 0.0)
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
        Restore::Maximize { asked } => maximize(ctx, asked),
    };
    if !done {
        shared(ctx, |shared| shared.restore = Some(restore));
    }
    !done
}

/// The X11 restore: maximizes the root window again in the second frame, after eframe's hidden first one, and once more
/// in the first frame in which it shows, unless it shows maximized. The second frame can come before the window manager
/// has shown the window, which can then take the request, so that the window comes up maximized, or ignore it. Done when
/// the window reports maximized, or when the window manager refused it: no answer within [`MAXIMIZE_WAIT`] seconds, or a
/// window whose size the user changed first, whose placement is recorded from then on. The user changes it from the size
/// it showed at, not from the saved one: a window too large for the screen is cut to it as it opens and shows. Entering
/// full screen is no such change. Until the window manager has maximized it, X11 can report the window where its
/// contents were before the window manager's frame went round them, which would record its normal place a title bar
/// lower. Returns whether it is done.
fn maximize(ctx: &Context, asked: &mut Option<(f64, Option<Vec2>)>) -> bool {
    let facts = viewports::current(ctx);
    if facts.maximized {
        return true;
    }
    let now = pass::now(ctx);
    // Not known in the frame of a change of zoom, and in full screen it is the screen's.
    let size = settled_zoom(ctx).filter(|_| !facts.fullscreen).zip(facts.inner).map(|(zoom, inner)| inner.size() * zoom);
    let Some((at, shown_at)) = asked else {
        let shown = match ctx.input(|input| input.viewport().occluded) {
            Some(covered) => !covered,
            // X11 tells as soon as the window shows. Windows never does: there it shows after the first frame.
            None => os_of(ctx) == Os::Windows && pass::root_frame_nr(ctx) > 0,
        };
        if shown {
            *asked = Some((now, size));
        }
        if shown || pass::root_frame_nr(ctx) == 1 {
            act(ctx, ViewportId::ROOT, WindowAction::SetMaximized(true));
        }
        return false;
    };
    let resized = size.is_some_and(|size| (size - *shown_at.get_or_insert(size)).abs().max_elem() > SHORT_LEAST);
    resized || now - *at > MAXIMIZE_WAIT
}

/// Asks for the frame in which the X11 restore takes an unanswered maximize as refused ([`MAXIMIZE_WAIT`]): an idle app
/// draws none of its own. Every pass of the wait asks, as eframe drops a request once a later pass has run, one of the
/// same frame included.
pub(super) fn wake_restore(ctx: &Context) {
    let asked = shared(ctx, |shared| match shared.restore {
        Some(Restore::Maximize { asked }) => asked,
        _ => None,
    });
    if let Some((at, _)) = asked {
        repaint::request_after(ctx, ViewportId::ROOT, at + MAXIMIZE_WAIT - pass::now(ctx));
    }
}
