//! The drop mark above a window a drag moves, on Windows and X11: a window the window system fills itself ([`RectsWindow`])
//! shows the mark's opaque rects over the target's window. [`super::lift`] decides which mark shows, as on macOS, where the
//! mark is in a window of egui's.
//!
//! The rects have one source in a frame: the target's window leaves them out while this window shows them
//! ([`takes_lines`]). This one changes at once and the target's a few frames later, once the graphics card has drawn it, so
//! two sources would show an old mark beside a new one.
//!
//! An egui window is no choice there. On Windows it is opaque where it paints nothing. On X11 whether it is see-through
//! depends on the graphics driver. Cut to a shape, it shows a new mark's shape a frame or more before its paint on Windows,
//! and the compositors that show XWayland windows whole ignore the shape.

use super::host::WindowHost;
use super::lift::{lifted_mark, mark_place};
use super::shared;
use super::shell::{SeeThrough, base_shell, see_through};
use crate::runtime::drag;
use crate::runtime::egui::{pass, repaint};
use craft_window::system::{FilledRect, RectsWindow};
use egui::{Color32, Context, Rect, ViewportId};

/// The window of the drop mark and what it follows.
#[derive(Default)]
pub(super) struct MarkWindow {
    /// The window a drag moves, with the root frame it last showed in.
    moving: Option<(ViewportId, u64)>,
    /// The opaque rects of the mark a target's window last left to this one, with that window and the root frame.
    left: Option<(ViewportId, u64, Vec<FilledRect>)>,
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

/// While a drag moves a window: the root frame the drag began in, and the window, if any, whose mark this window shows in
/// this frame. That is [`lifted_mark`]'s, while the window system serves the drag.
fn shown_mark(ctx: &Context) -> Option<(u64, Option<ViewportId>)> {
    let (frame, at_root) = (pass::root_frame_nr(ctx), pass::current_viewport(ctx) == ViewportId::ROOT);
    // The root's pass ends last. In another window's the moved one may still be to come in this frame.
    let shows = |shown: u64| shown == frame || (!at_root && shown + 1 == frame);
    let (moving, _) = shared(ctx, |shared| shared.mark_window.moving).filter(|(_, shown)| shows(*shown))?;
    let (drag, marked) = lifted_mark(ctx, moving)?;
    let served = shared(ctx, |shared| shared.system.is_some() && shared.mark_window.refused != Some(drag));
    Some((drag, marked.filter(|_| served)))
}

/// Takes over the opaque rects of the mark of the running window's drop target, in points, each over the ones before it.
/// Returns whether this window shows them in this frame. Otherwise the running window paints them.
pub(crate) fn takes_lines(ctx: &Context, rects: impl Iterator<Item = (Rect, Color32)>) -> bool {
    let viewport = pass::current_viewport(ctx);
    if !is_used(ctx) || shown_mark(ctx).and_then(|(_, marked)| marked) != Some(viewport) {
        return false;
    }
    let (frame, scale) = (pass::root_frame_nr(ctx), ctx.pixels_per_point());
    let rects = rects.map(|(rect, color)| FilledRect { rect: pixels_of(rect, scale), color: color.to_array() }).collect();
    shared(ctx, |shared| shared.mark_window.left = Some((viewport, frame, rects)));
    true
}

/// Shows the mark of this frame, or none, and closes the window once no drag moves a window. It runs as the root's pass
/// ends. Every other window's pass runs inside the root's, also one that paints in the move loop of Windows, so each frame
/// comes here. The main window, which may hold the target, has left its mark then, and a moved window that is gone since
/// ends the mark as well. A target's window that left its lines to this one in vain paints them, or no mark, in the frame
/// this asks for.
pub(super) fn settle(ctx: &Context) {
    if !is_used(ctx) || crate::runtime::measure::active(ctx) {
        return;
    }
    let frame = pass::root_frame_nr(ctx);
    let left = shared(ctx, |shared| shared.mark_window.left.clone()).filter(|(_, left, _)| *left == frame);
    let awaited = left.is_some();
    if !show(ctx, left.map(|(window, _, rects)| (window, rects))) && awaited {
        repaint::request_of(ctx, ViewportId::ROOT);
    }
}

/// Shows the mark of this frame with the rects `left` by a target's window in it. Returns whether the mark shows.
fn show(ctx: &Context, left: Option<(ViewportId, Vec<FilledRect>)>) -> bool {
    let Some((drag, marked)) = shown_mark(ctx) else {
        let closed = shared(ctx, |shared| shared.mark_window.open.take());
        drop(closed);
        return false;
    };
    let mark = marked.and_then(|target| {
        let place = mark_place(ctx, target)?;
        let (scale, _) = WindowHost::of(ctx).pixels_per_point_of(target)?;
        let (_, rects) = left.filter(|(window, _)| *window == target)?;
        let [left, top, right, bottom] = pixels_of(place.inner, scale);
        Some(([left, top], [right.abs_diff(left), bottom.abs_diff(top)], rects))
    });
    let (open, system) = shared(ctx, |shared| (shared.mark_window.open.take(), shared.system.clone()));
    if open.is_none() && mark.is_none() {
        return false;
    }
    let window = open.or_else(|| system?.open_rects()).and_then(|mut window| {
        let served = match &mark {
            Some((origin, size, rects)) => window.show(*origin, *size, rects),
            None => window.hide(),
        };
        served.then_some(window)
    });
    let shows = window.is_some() && mark.is_some();
    shared(ctx, |shared| {
        if window.is_none() {
            shared.mark_window.refused = Some(drag);
        }
        shared.mark_window.open = window;
    });
    shows
}
