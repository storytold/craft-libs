//! Slice rectangles and the rules that size them: [`fixed_ratio_pixels`] (a Fixed Ratio slice
//! from a drag), [`resized_rect`] (a handle drag) and [`resized_rect_keep_ratio`] (a corner drag
//! with Shift). No egui. Normal and Fixed Size slices use the
//! marquee's rules (`craft_behavior::geometry::{Constraint::corners, marquee_pixels, fixed_size_pixels}`).
//!
//! Slices are whole document pixels: every rectangle these return has integer edges.

use kurbo::{Point, Rect, Vec2};

/// The handles of a rectangle in hit order, corners first, then edge middles: each is the
/// direction from the centre per axis (−1 the low edge, 0 the middle, 1 the high edge).
/// PhotoCraft's slice handles and the artboard handles use this order.
pub const HANDLES: [[i8; 2]; 8] = [[-1, -1], [1, -1], [-1, 1], [1, 1], [0, -1], [0, 1], [-1, 0], [1, 0]];

/// The Fixed Ratio slice drawn from `start` to `end` with the ratio `(w, h)`: the largest rectangle
/// of the ratio that fits inside the drag, so a 60 × 100 drag at 3 : 1 is 60 × 20 and a 200 × 50
/// one is 150 × 50. Its longer side is rounded to whole pixels and the shorter side takes the
/// ratio from it, rounded to whole pixels (at least 1). The slice sits on the pixel the press is
/// in: drawn right or down it starts at that pixel's top-left edge, drawn left or up at its far
/// edge, so it holds that pixel either way.
///
/// A drag so thin that the fitted rectangle is under one pixel on a side is sized by the drag's
/// longer reach instead (the ratio's rectangle that covers the drag), and one shorter than half a
/// pixel along the ratio's longer side that way is a click: a slice of no size.
///
/// `Constraint::Ratio` is not used: rounding each edge of a fractional drag apart turns 2 : 1
/// into 5 × 3 (PhotoCraft test `fixed_ratio_slices_keep_their_ratio_from_a_fractional_drag`).
pub fn fixed_ratio_pixels(start: Point, end: Point, ratio: (f64, f64)) -> Rect {
    // pc: crates/ui-egui/src/tools/slice_ui.rs:113-148 `new_rect` ("fixedRatio": `k = |end.x -
    // start.x| / w` after `marquee_end`, `follow(long, short)` with `l = (k * long).round()` and
    // `(l * short / long).round().max(1.0)`; the corner on the press's pixel at :143-147).
    let (w, h) = ratio;
    if w <= 0.0 || h <= 0.0 {
        return pixels(start, end);
    }
    let (dx, dy) = (end.x - start.x, end.y - start.y);
    let (kx, ky) = (dx.abs() / w, dy.abs() / h);
    // The ratio's rectangle inside the drag; one under a pixel on a side keeps the covering rule.
    let fitted = kx.min(ky);
    let k = if fitted * w.min(h) < 1.0 { kx.max(ky) } else { fitted };
    // A drag shorter than half a pixel along the longer side is a click: no size.
    let follow = |long: f64, short: f64| {
        let l = (k * long).round();
        [l, if l > 0.0 { (l * short / long).round().max(1.0) } else { 0.0 }]
    };
    let size = if w >= h {
        follow(w, h)
    } else {
        let [l, s] = follow(h, w);
        [s, l]
    };
    let sign = |d: f64| if d < 0.0 { -1.0 } else { 1.0 };
    let dir = [sign(dx), sign(dy)];
    let s = [start.x, start.y];
    let corner = [0, 1].map(|i| if dir[i] < 0.0 { s[i].ceil() } else { s[i].floor() });
    pixels(Point::new(corner[0], corner[1]), Point::new(corner[0] + dir[0] * size[0], corner[1] + dir[1] * size[1]))
}

/// `rect` with the edges `handle` grabs (one of [`HANDLES`]) moved by `by`, rounded to whole
/// pixels; an edge dragged past the opposite one turns the rectangle the right way round, which
/// stays at least 1 × 1.
pub fn resized_rect(rect: Rect, handle: [i8; 2], by: Vec2) -> Rect {
    // pc: crates/ui-egui/src/tools/slice_ui.rs:78-93 `resized` (`x0 + dx` for handle −1, `x1 + dx`
    // for 1; `(x0.min(x1), x0.max(x1).max(x0.min(x1) + 1))` per axis).
    let (dx, dy) = (by.x.round(), by.y.round());
    let (mut x0, mut y0, mut x1, mut y1) = (rect.x0, rect.y0, rect.x1, rect.y1);
    match handle[0] {
        -1 => x0 += dx,
        1 => x1 += dx,
        _ => {}
    }
    match handle[1] {
        -1 => y0 += dy,
        1 => y1 += dy,
        _ => {}
    }
    let (x0, x1) = (x0.min(x1), x0.max(x1).max(x0.min(x1) + 1.0));
    let (y0, y1) = (y0.min(y1), y0.max(y1).max(y0.min(y1) + 1.0));
    Rect::new(x0, y0, x1, y1)
}

/// `rect` with corner `handle` dragged by `by` (rounded to whole pixels), keeping the proportions it
/// had at the press (Shift on a corner): the opposite corner stays, and the slice scales by the
/// smaller of the two axes' factors, so it stays within the rectangle the drag spans; each side is
/// rounded to whole pixels and is at least 1. An edge handle (a 0 in `handle`), and a corner dragged
/// onto or past the opposite corner on either axis, resize as [`resized_rect`] does.
pub fn resized_rect_keep_ratio(rect: Rect, handle: [i8; 2], by: Vec2) -> Rect {
    // new: PhotoCraft #26574 (the reference application, measured: Shift + the bottom-right handle of
    // a 150 x 100 slice dragged by (+60, +10) gives 165 x 110 with the top-left corner kept).
    if handle[0] == 0 || handle[1] == 0 {
        return resized_rect(rect, handle, by);
    }
    let (dx, dy) = (by.x.round(), by.y.round());
    let (w, h) = (rect.width(), rect.height());
    if w <= 0.0 || h <= 0.0 {
        return resized_rect(rect, handle, by);
    }
    // The fixed corner, and the dragged corner's offset from it along the handle's directions.
    let (ax, ay) = (if handle[0] > 0 { rect.x0 } else { rect.x1 }, if handle[1] > 0 { rect.y0 } else { rect.y1 });
    let (px, py) = (if handle[0] > 0 { rect.x1 } else { rect.x0 } + dx, if handle[1] > 0 { rect.y1 } else { rect.y0 } + dy);
    let (dw, dh) = ((px - ax) * f64::from(handle[0]), (py - ay) * f64::from(handle[1]));
    if dw <= 0.0 || dh <= 0.0 {
        return resized_rect(rect, handle, by);
    }
    let k = (dw / w).min(dh / h);
    let (nw, nh) = ((w * k).round().max(1.0), (h * k).round().max(1.0));
    let span = |a: f64, len: f64, toward: i8| if toward < 0 { [a - len, a] } else { [a, a + len] };
    let ([x0, x1], [y0, y1]) = (span(ax, nw, handle[0]), span(ay, nh, handle[1]));
    Rect::new(x0, y0, x1, y1)
}

/// The handle of `rect` within `reach` document units of `point`, in [`HANDLES`] order (corners
/// win over edge middles), or `None`.
pub fn handle_at(rect: Rect, point: Point, reach: f64) -> Option<[i8; 2]> {
    // pc: crates/ui-egui/src/tools/slice_ui.rs:58-74 `handle_at` (a square reach per axis around each
    // handle; corners first).
    let (x0, y0, x1, y1) = (rect.x0, rect.y0, rect.x1, rect.y1);
    HANDLES.into_iter().find(|h| {
        let x = match h[0] {
            -1 => x0,
            1 => x1,
            _ => (x0 + x1) / 2.0,
        };
        let y = match h[1] {
            -1 => y0,
            1 => y1,
            _ => (y0 + y1) / 2.0,
        };
        (point.x - x).abs() <= reach && (point.y - y).abs() <= reach
    })
}

/// The whole pixels a drag between two corners covers, edges snapped outwards (the marquee's
/// rule; craft-ui's `marquee_pixels` is not reachable without the `ui` feature).
fn pixels(a: Point, b: Point) -> Rect {
    Rect::new(a.x.min(b.x).floor(), a.y.min(b.y).floor(), a.x.max(b.x).ceil(), a.y.max(b.y).ceil())
}
