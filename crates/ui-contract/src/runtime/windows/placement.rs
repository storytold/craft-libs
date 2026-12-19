//! Saved window placement: reading, writing and recording it in the placement store.

use super::host::{monitors, scale_of};
use super::native::{WindowAction, act};
use super::shell::base_shell;
use super::{Geometry, Record, StateRead, shared};
use crate::runtime::egui::viewports;
use crate::runtime::frame::PerViewport;
use craft_behavior::Monitor;
use craft_behavior::placement::{Defaults, Placement, monitor_of, place, reachable};
use egui::{Context, Pos2, Rect, ViewportId, ViewportInfo};

/// The root frames the platform's reading of the root window's state is kept for: a state that changes without the
/// window's rect changing (a minimize on macOS) reaches the record within this many frames, and no frame enumerates the
/// app's windows for nothing.
const STATE_READ_EVERY: u32 = 30;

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
    let monitors = monitors(ctx);
    ctx.input(|input| {
        // A really minimized window has no rects. macOS keeps `minimized` set after a restore from the Dock, so the
        // flag alone does not drop a report that carries its inner rect.
        let info = input.raw.viewports.get(&ViewportId::ROOT).filter(|info| info.minimized != Some(true) || info.inner_rect.is_some())?;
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
pub(super) fn record_placement(ctx: &Context, viewport: ViewportId, key: &str, facts: &viewports::Facts) -> viewports::Facts {
    let mut facts = platform_facts(ctx, viewport, facts);
    if facts.minimized {
        return facts;
    }
    let Some(zoom) = settled_zoom(ctx) else { return facts };
    if facts.inner.is_none() {
        facts.inner = content_room(ctx);
        facts.outer = None;
    }
    let Some(inner) = facts.inner else { return facts };
    let geometry = Geometry { inner, outer: facts.outer, scale: facts.native_scale, zoom, maximized: facts.maximized, fullscreen: facts.fullscreen };
    let unchanged = PerViewport::<Record>::with(ctx, viewport, |record| record.placed.replace(geometry) == Some(geometry));
    if unchanged {
        return facts;
    }
    // `zoom` tells `scale_of` the rects are at zoom 1 already, so a window with no scale of its own finds its monitor
    // from them as they are.
    let at_zoom_1 = viewports::Facts { inner: Some(inner * zoom), outer: facts.outer.map(|outer| outer * zoom), zoom: Some(1.0), ..facts };
    if let Some(mut next) = placement_of(ctx, &at_zoom_1, saved_placement(ctx, key)) {
        next.zoom = zoom;
        save_placement(ctx, key, &next);
    }
    facts
}

/// `facts` with the state the platform reports where egui's is stale: on macOS `ViewportInfo` reports `maximized` and
/// `minimized` only in a window's first frame (egui#3494), so a window zoomed after start-up reports itself as a normal
/// window — the maximized rectangle would be recorded as the normal one, unmaximizing after a relaunch would give back
/// a screen-sized window, and a window moved before the maximize would come back where it was before the move
/// (filmcraft#2156) — and a minimized window reports itself as shown, with no rect, which the recording fills with the
/// pass's content rect instead of the place it was last shown at (filmcraft#5057). Elsewhere, and where the platform
/// cannot say (no window of that title), the reported state stands.
///
/// The platform is asked only when its answer can have changed: when the window's rect changed since the last reading,
/// or [`STATE_READ_EVERY`] root frames have passed. Only the root window is asked about: its placement is the app's
/// `main` entry, and the platform finds a window by its title, which the root's frames report.
pub(super) fn platform_facts(ctx: &Context, viewport: ViewportId, facts: &viewports::Facts) -> viewports::Facts {
    let mut facts = *facts;
    if viewport != ViewportId::ROOT {
        return facts;
    }
    // A zoom, an unzoom, a move and a resize all change the window's rect: while it stands still the reading is kept.
    let rect = facts.outer.or(facts.inner);
    let kept = shared(ctx, |shared| match &mut shared.window_states {
        Some(read) if read.rect == rect && read.age < STATE_READ_EVERY => {
            read.age += 1;
            Some(read.states)
        }
        _ => None,
    });
    let states = kept.unwrap_or_else(|| {
        let system = shared(ctx, |shared| shared.system.clone());
        let title = ctx.input(|input| input.viewport().title.clone());
        let states = system.zip(title).and_then(|(system, title)| system.window_states(&title));
        shared(ctx, |shared| shared.window_states = Some(StateRead { rect, age: 0, states }));
        states
    });
    if let Some(states) = states {
        facts.maximized = states.maximized.unwrap_or(facts.maximized);
        facts.minimized = states.minimized.unwrap_or(facts.minimized);
    }
    facts
}

/// The running pass's content rect, when the window gave it room: what a window that reports no rect (Wayland) is
/// known by.
pub(super) fn content_room(ctx: &Context) -> Option<Rect> {
    Some(ctx.input(|input| input.content_rect())).filter(|rect| rect.is_finite() && rect.width() > 0.0 && rect.height() > 0.0)
}

/// Keeps the root window on a connected monitor. The monitors are listed for the first time, or change (a display
/// plugged in, unplugged, moved or rescaled) — the moment a window can end up on no display at all: the placement
/// recorded under `key` is then checked for reach, and a window whose title bar no display shows is moved back onto one
/// with [`place`]. So a placement saved on a display that is gone, and one diagonally off every display, come back onto
/// one of them.
///
/// Nothing else is acted on. A window the window manager accepted at its size keeps that size — the runtime does not
/// clamp it to one display, which would shrink a window the user laid across two — and a change to a work area alone (a
/// taskbar appearing) moves nothing while the title bar stays reachable. A minimized, maximized or full-screen window
/// keeps its normal place, as the store does: the OS moves or restores it, not this.
pub(super) fn follow_monitors(ctx: &Context, key: &str, facts: &viewports::Facts) {
    if !base_shell(ctx).window_positions() || facts.minimized || facts.maximized || facts.fullscreen {
        return;
    }
    // A pass whose zoom has not settled measures the window at another zoom, so neither the monitor list nor the
    // placement it would judge is trustworthy yet: the next settled frame does both (#7294 review).
    let Some(zoom) = settled_zoom(ctx) else { return };
    let listed = monitors(ctx);
    let changed = shared(ctx, |shared| {
        let changed = shared.monitors_seen.as_ref() != Some(&listed);
        if changed {
            shared.monitors_seen = Some(listed.clone());
        }
        changed
    });
    if !changed {
        return;
    }
    let Some(saved) = saved_placement(ctx, key) else { return };
    // A display still shows the window's title bar, so the user can reach it: where it is and how big it is are theirs.
    if reachable(&saved, &listed) {
        return;
    }
    // The app's own defaults are the ones the window opened with, and the runtime keeps none of them: the window's own
    // size is what a first launch would use, and no room is reserved for a taskbar, so a window that moves keeps its
    // size rather than shrinking to guess at one. The window manager keeps it inside the work area either way.
    let defaults = Defaults::new(saved.normal.size, [1.0; 2]).with_screen_room([0.0; 2]);
    let placed = place(Some(&saved), &listed, None, &defaults);
    if placed.position_px == saved.position_px {
        return;
    }
    // A window command is in points at the root's own pixels per point, its native scale times the zoom settled above,
    // which is what the integration turns it back into pixels with. The placement's scale is its new display's, which
    // can differ from the root's while the root recovers from a display that went (#7294 review).
    let scale = scale_of(ctx, facts).unwrap_or(placed.scale).max(f32::EPSILON);
    let per_point = scale * zoom.max(f32::EPSILON);
    if let Some([x, y]) = placed.position_px {
        act(ctx, ViewportId::ROOT, WindowAction::SetOuterPosition(Pos2::new(x as f32, y as f32) / per_point));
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
    // A full-screen window's maximized state is the platform's to answer for, and it is not the state the user chose:
    // the last record's stands, and `Defaults::restore_fullscreen` decides what the next start does with the full screen.
    if !facts.fullscreen {
        next.maximized = facts.maximized;
    }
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
