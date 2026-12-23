//! The drop mark above a window a drag moves, on Windows and X11: a window the window system fills itself ([`RectsWindow`])
//! shows the mark's opaque rects over the target's window. [`super::lift`] decides which mark shows, as on macOS, where the
//! mark is in a window of egui's.
//!
//! An egui window is no choice there. On Windows it is opaque where it paints nothing. On X11 whether it is see-through
//! depends on the graphics driver. Cut to a shape, it shows a new mark's shape a frame or more before its paint on Windows, and
//! the compositors that show XWayland windows whole ignore the shape.

use super::host::WindowHost;
use super::lift::{lifted_mark, mark_place};
use super::shared;
use super::shell::{SeeThrough, base_shell, see_through};
use crate::runtime::drag;
use crate::runtime::egui::pass;
use craft_window::system::{FilledRect, RectsWindow};
use egui::{Color32, Context, Rect, ViewportId};

/// The window of the drop mark and what it follows.
#[derive(Default)]
pub(super) struct MarkWindow {
    /// The window a drag moves, with the root frame it last showed in.
    moving: Option<(ViewportId, u64)>,
    /// The opaque rects of the mark a window last painted, with that window and the root frame.
    painted: Option<(ViewportId, u64, Vec<FilledRect>)>,
    open: Option<Box<dyn RectsWindow>>,
    /// The drag, by the root frame it began in, for which the window system gave no window or failed it.
    refused: Option<u64>,
}

/// Whether this window shows the drop marks of the platform.
pub(super) fn is_used(ctx: &Context) -> bool {
    see_through(ctx) != SeeThrough::Always && base_shell(ctx).window_positions()
}

/// The window `window` showed in this frame, and a drag may be moving it.
pub(super) fn note_moving(ctx: &Context, window: ViewportId) {
    if !drag::moves(ctx, window) {
        return;
    }
    let frame = pass::root_frame_nr(ctx);
    shared(ctx, |shared| shared.mark_window.moving = Some((window, frame)));
}

/// The left, top, right and bottom of `rect`, in points, on whole physical pixels.
fn pixels_of(rect: Rect, pixels_per_point: f32) -> [i32; 4] {
    [rect.min.x, rect.min.y, rect.max.x, rect.max.y].map(|at| (at * pixels_per_point).round() as i32)
}

/// The running window painted the mark of its drop target: `rects` are the opaque ones, in points, each over the ones before
/// it.
pub(crate) fn note_mark(ctx: &Context, rects: impl Iterator<Item = (Rect, Color32)>) {
    if !is_used(ctx) {
        return;
    }
    let (viewport, frame, scale) = (pass::current_viewport(ctx), pass::root_frame_nr(ctx), ctx.pixels_per_point());
    let rects = rects.map(|(rect, color)| FilledRect { rect: pixels_of(rect, scale), color: color.to_array() }).collect();
    shared(ctx, |shared| shared.mark_window.painted = Some((viewport, frame, rects)));
}

/// Shows the mark of this frame, or none, and closes the window once no drag moves a window. It runs as the root's pass
/// ends. Every other window's pass runs inside the root's, also one that paints in the move loop of Windows, so each frame
/// comes here. The main window, which may hold the target, has painted its mark then, and a moved window that is gone since
/// ends the mark as well.
pub(super) fn settle(ctx: &Context) {
    if !is_used(ctx) || crate::runtime::measure::active(ctx) {
        return;
    }
    let frame = pass::root_frame_nr(ctx);
    let moving = shared(ctx, |shared| shared.mark_window.moving).filter(|(_, shown)| *shown == frame);
    let Some((drag, marked)) = moving.and_then(|(moving, _)| lifted_mark(ctx, moving)) else {
        let closed = shared(ctx, |shared| shared.mark_window.open.take());
        drop(closed);
        return;
    };
    let mark = marked.and_then(|target| {
        let place = mark_place(ctx, target)?;
        let (scale, _) = WindowHost::of(ctx).pixels_per_point_of(target)?;
        let painted = shared(ctx, |shared| shared.mark_window.painted.clone());
        let (_, _, rects) = painted.filter(|(window, painted, _)| (*window, *painted) == (target, frame))?;
        let [left, top, right, bottom] = pixels_of(place.inner, scale);
        Some(([left, top], [right.abs_diff(left), bottom.abs_diff(top)], rects))
    });
    let (open, refused, system) = shared(ctx, |shared| {
        let state = &mut shared.mark_window;
        (state.open.take(), state.refused == Some(drag), shared.system.clone())
    });
    if refused || (open.is_none() && mark.is_none()) {
        return;
    }
    let window = open.or_else(|| system?.open_rects()).and_then(|mut window| {
        let served = match &mark {
            Some((origin, size, rects)) => window.show(*origin, *size, rects),
            None => window.hide(),
        };
        served.then_some(window)
    });
    shared(ctx, |shared| {
        if window.is_none() {
            shared.mark_window.refused = Some(drag);
        }
        shared.mark_window.open = window;
    });
}
