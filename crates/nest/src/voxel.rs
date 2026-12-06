//! Voxel skyline nesting: rasterise each rotated piece to a cell mask and pack the masks by
//! column heights. Unlike the bounding-box skyline, a concave piece can settle over a gap.
//!
//! From StencilCraft's Nesting panel (storytold/stencilcraft#199), by Jorge Robles.

use kurbo::{Affine, BezPath, PathEl, Rect, Shape};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// A part to pack: its paths and the tight bounds they occupy in the document.
pub struct Part<'a> {
    pub paths: &'a [BezPath],
    pub bounds: Rect,
}

pub struct Packed {
    pub index: usize,
    pub deg: f64,
    /// Top-left of the rotated piece's bounds, from the area origin, in the caller's units.
    pub x: f64,
    pub y: f64,
}

pub struct Outcome {
    pub placed: Vec<Packed>,
    pub unplaced: Vec<usize>,
}

struct Solid {
    w: usize,
    h: usize,
    cells: Vec<bool>,
    area: usize,
}

struct Column {
    dx: usize,
    r_min: i32,
    r_max: i32,
}

struct Inflated {
    w: usize,
    h: usize,
    columns: Vec<Column>,
}

struct Angle {
    deg: f64,
    area: usize,
    inflated: Inflated,
}

struct Prepared {
    angles: Vec<Angle>,
    area: usize,
}

/// Packs `parts` into `area` with `cell`-sized voxels and `spacing` between solids (both in the
/// caller's units).
/// Returns `None` when the page/cell grid is too large to be useful; callers fall back to the
/// bounding-box skyline.
pub fn pack(
    parts: &[Part<'_>],
    angles: &[f64],
    area: Rect,
    cell: f64,
    spacing: f64,
) -> Option<Outcome> {
    if cell <= 0.0 || !cell.is_finite() {
        return None;
    }
    let cols_f = (area.width() / cell + 1e-9).floor();
    let rows_f = (area.height() / cell + 1e-9).floor();
    if cols_f < 1.0 || rows_f < 1.0 {
        return None;
    }
    if cols_f * rows_f > MAX_CELLS as f64 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let cols = cols_f as usize;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let rows = rows_f as usize;
    let radius = if spacing > 0.0 {
        (spacing / (2.0 * cell)).ceil() as usize
    } else {
        0
    };
    let part_budget = MAX_PREP_CELLS / parts.len().max(1);
    let prepared: Vec<Option<Prepared>> = parts
        .iter()
        .map(|part| {
            let mut budget = part_budget;
            prepare(part, angles, cell, radius, &mut budget)
        })
        .collect();
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by(|&a, &b| {
        let area = |i: usize| {
            prepared
                .get(i)
                .and_then(Option::as_ref)
                .map_or(0, |p| p.area)
        };
        area(b).cmp(&area(a)).then(a.cmp(&b))
    });

    let mut heights = vec![0_i32; cols];
    let mut placed = Vec::new();
    let mut unplaced = Vec::new();
    for index in order {
        let Some(part) = prepared.get(index).and_then(Option::as_ref) else {
            unplaced.push(index);
            continue;
        };
        let mut best: Option<(i32, usize, i32, usize)> = None;
        for (ai, angle) in part.angles.iter().enumerate() {
            let inf = &angle.inflated;
            if inf.w > cols || inf.h > rows || inf.columns.is_empty() {
                continue;
            }
            let max_x = cols - inf.w;
            for x in 0..=max_x {
                let mut y = 0_i32;
                let mut fits = true;
                for c in &inf.columns {
                    let Some(&h) = heights.get(x + c.dx) else {
                        fits = false;
                        break;
                    };
                    y = y.max(h - c.r_min);
                    if y + inf.h as i32 > rows as i32 {
                        fits = false;
                        break;
                    }
                }
                if !fits {
                    continue;
                }
                let top = y + inf.h as i32;
                let better = best.is_none_or(|(bt, bx, ..)| top < bt || (top == bt && x < bx));
                if better {
                    best = Some((top, x, y, ai));
                }
            }
        }
        let Some((_, x, y, ai)) = best else {
            unplaced.push(index);
            continue;
        };
        let Some(angle) = part.angles.get(ai) else {
            unplaced.push(index);
            continue;
        };
        for c in &angle.inflated.columns {
            if let Some(h) = heights.get_mut(x + c.dx) {
                *h = (*h).max(y + c.r_max + 1);
            }
        }
        placed.push(Packed {
            index,
            deg: angle.deg,
            x: (x as f64 + radius as f64) * cell,
            y: (y as f64 + radius as f64) * cell,
        });
    }
    Some(Outcome { placed, unplaced })
}

const MAX_CELLS: usize = 8_000_000;
/// Total mask cells, inflated cells and dilation writes allowed across one pack attempt, split
/// evenly between parts so preparation does not depend on input order.
const MAX_PREP_CELLS: usize = 64_000_000;

fn prepare(
    part: &Part<'_>,
    angles: &[f64],
    cell: f64,
    radius: usize,
    budget: &mut usize,
) -> Option<Prepared> {
    if *budget == 0 {
        return None;
    }
    let mut out = Vec::new();
    for &deg in angles {
        let rot = Affine::rotate_about(deg.to_radians(), part.bounds.center());
        let mut rotated = Vec::with_capacity(part.paths.len());
        let mut bounds: Option<Rect> = None;
        for path in part.paths {
            let path = rot * path.clone();
            let b = path.bounding_box();
            bounds = Some(bounds.map_or(b, |a| a.union(b)));
            rotated.push(path);
        }
        let Some(rb) = bounds else {
            continue;
        };
        let (pw, ph) = ((rb.width() / cell).ceil(), (rb.height() / cell).ceil());
        if !(pw >= 1.0 && ph >= 1.0) {
            continue;
        }
        let Ok(w) = u32::try_from(pw as usize) else {
            continue;
        };
        let Ok(h) = u32::try_from(ph as usize) else {
            continue;
        };
        let cells = (w as usize).saturating_mul(h as usize);
        if cells > MAX_CELLS || cells > *budget {
            continue;
        }
        // Charge rasterisation and extraction before doing the work, so the budget bounds the
        // pixel passes even when a later step rejects this angle.
        *budget -= cells;
        let Some(mut pixmap) = Pixmap::new(w, h) else {
            continue;
        };
        let transform = Transform::from_scale(1.0 / cell as f32, 1.0 / cell as f32);
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        paint.set_color_rgba8(0, 0, 0, 255);
        for path in &rotated {
            draw(&mut pixmap, &paint, path, rb, cell, transform);
        }
        let Some(solid) = solid(&pixmap) else {
            continue;
        };
        let rim = radius.saturating_mul(2);
        let inflated_w = solid.w.saturating_add(rim);
        let inflated_h = solid.h.saturating_add(rim);
        let Some(inflated_cells) = inflated_w.checked_mul(inflated_h) else {
            continue;
        };
        if inflated_cells > MAX_CELLS || inflated_cells > *budget {
            continue;
        }
        *budget -= inflated_cells;
        // The dilation pass writes `span * span` cells per solid cell; charge it before inflate.
        let span = rim.saturating_add(1);
        let dilation = solid.area.saturating_mul(span.saturating_mul(span));
        if dilation > *budget {
            continue;
        }
        *budget -= dilation;
        let area = solid.area;
        let inflated = inflate(&solid, radius);
        out.push(Angle {
            deg,
            area,
            inflated,
        });
    }
    if out.is_empty() {
        return None;
    }
    let area = out.iter().map(|a| a.area).max().unwrap_or(0);
    Some(Prepared { angles: out, area })
}

fn draw(
    pixmap: &mut Pixmap,
    paint: &Paint,
    path: &BezPath,
    rb: Rect,
    cell: f64,
    transform: Transform,
) {
    let mut closed = PathBuilder::new();
    let mut open = PathBuilder::new();
    let mut group: Vec<PathEl> = Vec::new();
    let mut group_closed = false;
    let flush = |group: &mut Vec<PathEl>,
                 closed: &mut bool,
                 target_closed: &mut PathBuilder,
                 target_open: &mut PathBuilder| {
        if let Some(first) = group.first() {
            let target = if *closed { target_closed } else { target_open };
            for el in std::iter::once(first).chain(group.iter().skip(1)) {
                push(target, *el, rb);
            }
        }
        group.clear();
        *closed = false;
    };
    for el in path.elements() {
        match el {
            PathEl::MoveTo(_) => {
                flush(&mut group, &mut group_closed, &mut closed, &mut open);
                group.push(*el);
            }
            PathEl::ClosePath => {
                group_closed = true;
                group.push(*el);
            }
            _ => group.push(*el),
        }
    }
    flush(&mut group, &mut group_closed, &mut closed, &mut open);
    if let Some(path) = closed.finish() {
        pixmap.fill_path(&path, paint, FillRule::Winding, transform, None);
    }
    if let Some(path) = open.finish() {
        let stroke = Stroke {
            width: (cell as f32).max(0.1),
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, paint, &stroke, transform, None);
    }
}

fn push(builder: &mut PathBuilder, el: PathEl, rb: Rect) {
    let x = |p: kurbo::Point| (p.x - rb.x0) as f32;
    let y = |p: kurbo::Point| (p.y - rb.y0) as f32;
    match el {
        PathEl::MoveTo(p) => builder.move_to(x(p), y(p)),
        PathEl::LineTo(p) => builder.line_to(x(p), y(p)),
        PathEl::QuadTo(q, p) => builder.quad_to(x(q), y(q), x(p), y(p)),
        PathEl::CurveTo(a, b, p) => builder.cubic_to(x(a), y(a), x(b), y(b), x(p), y(p)),
        PathEl::ClosePath => builder.close(),
    }
}

fn solid(pixmap: &Pixmap) -> Option<Solid> {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    let data = pixmap.data();
    let mut cells = Vec::with_capacity(w * h);
    let mut area = 0;
    let (pixels, _) = data.as_chunks::<4>();
    for pixel in pixels {
        let on = pixel.get(3).is_some_and(|a| *a > 0);
        if on {
            area += 1;
        }
        cells.push(on);
    }
    if area == 0 {
        return None;
    }
    Some(Solid { w, h, cells, area })
}

fn inflate(solid: &Solid, radius: usize) -> Inflated {
    let w = solid.w + radius * 2;
    let h = solid.h + radius * 2;
    let mut cells = vec![false; w * h];
    for y in 0..solid.h {
        for x in 0..solid.w {
            if !solid.cells.get(y * solid.w + x).copied().unwrap_or(false) {
                continue;
            }
            for dy in 0..=radius * 2 {
                for dx in 0..=radius * 2 {
                    if let Some(c) = cells.get_mut((y + dy) * w + x + dx) {
                        *c = true;
                    }
                }
            }
        }
    }
    let mut columns = Vec::new();
    for x in 0..w {
        let mut r_min = None;
        let mut r_max = 0;
        for y in 0..h {
            if cells.get(y * w + x).copied().unwrap_or(false) {
                r_min.get_or_insert(y);
                r_max = y;
            }
        }
        if let Some(r_min) = r_min {
            columns.push(Column {
                dx: x,
                r_min: r_min as i32,
                r_max: r_max as i32,
            });
        }
    }
    Inflated { w, h, columns }
}
