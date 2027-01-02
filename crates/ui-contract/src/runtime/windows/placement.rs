//! Saved window placement: reading, writing and recording it in the placement store.

use super::host::{monitor_showing, monitors, scale_of};
use super::shell::os_of;
use super::{Geometry, Record, shared};
use crate::runtime::egui::viewports;
use crate::runtime::frame::PerViewport;
use craft_behavior::Monitor;
use craft_behavior::placement::Placement;
use craft_host::target::Os;
use egui::{Context, Rect, ViewportId, ViewportInfo};

/// The root window's state just before it entered full screen, available at graceful shutdown.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct StandardRestart {
    /// Its most recent known unmaximized geometry. An app that launched maximized may have none.
    pub placement: Option<Placement>,
    /// Whether it reported maximized in Standard before entering full screen.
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

/// The root's input for the running pass, including changes since its last rendered frame.
fn root_standard_facts(ctx: &Context) -> Option<(bool, Option<bool>, Option<Placement>)> {
    let zoom = ctx.zoom_factor();
    // Read before `ctx.input`, which holds the context while the closure runs.
    let (monitors, mac) = (monitors(ctx), os_of(ctx) == Os::Mac);
    ctx.input(|input| {
        // A really minimized window has no rects. macOS keeps `minimized` set after a restore from the Dock, so the
        // flag alone does not drop a report that carries its inner rect.
        let info = input.raw.viewports.get(&ViewportId::ROOT).filter(|info| info.minimized != Some(true) || info.inner_rect.is_some())?;
        Some((info.fullscreen?, info.maximized, normal_placement(info, zoom, &monitors, mac)))
    })
}

fn normal_placement(info: &ViewportInfo, zoom: f32, monitors: &[Monitor], mac: bool) -> Option<Placement> {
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
        if let Some(monitor) = monitor_showing(monitors, mac, outer, (scale, zoom)) {
            normal.monitor = Some(monitor.key.clone());
        }
    }
    normal.repaired()
}

pub(super) fn observe_root_standard(ctx: &Context) {
    let Some((fullscreen, _, normal)) = root_standard_facts(ctx) else { return };
    shared(ctx, |shared| shared.standard_restart.observe(fullscreen, normal));
}

/// Whether the root has a placement as a window: one in the store, or one seen in this run.
pub(super) fn window_known(ctx: &Context) -> bool {
    saved_placement(ctx, craft_window::restore::MAIN).is_some() || shared(ctx, |shared| shared.standard_restart.normal.is_some())
}

/// Records that the root is out of full screen while it lies over the desktop. Its size and place there are not a
/// window's and are not recorded.
pub(super) fn left_full_screen_for_desktop(ctx: &Context) {
    let Some((false, ..)) = root_standard_facts(ctx) else { return };
    shared(ctx, |shared| shared.standard_restart.observe(false, None));
    if let Some(mut saved) = saved_placement(ctx, craft_window::restore::MAIN).filter(|saved| saved.fullscreen) {
        saved.fullscreen = false;
        save_placement(ctx, craft_window::restore::MAIN, &saved);
        // The entry is no longer what was last recorded, so the same full screen is recorded again when it returns.
        PerViewport::<Record>::with(ctx, ViewportId::ROOT, |record| record.placed = None);
    }
}

/// Keeps the pre-transition geometry before the accepted root OS action is processed.
pub(super) fn note_root_fullscreen_action(ctx: &Context, enter: bool) {
    // The exit hook is in place before there is a capture for it to make available.
    crate::runtime::egui::graceful_exit::ensure_plugin(ctx);
    let Some((fullscreen, maximized, normal)) = root_standard_facts(ctx) else { return };
    let over_desktop = super::stands_over_desktop(ctx);
    let normal = normal.filter(|_| !over_desktop);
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
/// most of it at the zoom of `facts`. The size and the position are in the points of `facts`. App windows record their placement with this at zoom 1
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
            let zoom = facts.zoom.unwrap_or_else(|| ctx.zoom_factor());
            if let Some(monitor) = monitor_showing(&monitors(ctx), os_of(ctx) == Os::Mac, outer, (scale, zoom)) {
                next.monitor = Some(monitor.key.clone());
            }
        }
    }
    Some(next)
}
