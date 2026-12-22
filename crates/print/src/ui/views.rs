//! The hatches and dotted outlines the sheet preview draws over the sheet.

use craft_ui::primitives::{ContentPainterCx, PaintShape, StrokeWidth};
use craft_ui::style::{RuleLook, StyleColor};
use egui::{CornerRadius, Pos2, Rect, pos2};

/// The lines of a hatch over `area`, `step` apart: rising to the right, or falling with `falling`. Every line is one of
/// a set fixed on the screen, so the hatches of areas that touch run on into each other.
fn hatch_lines(area: Rect, step: f32, falling: bool) -> Vec<[Pos2; 2]> {
    if !(area.is_finite() && area.is_positive() && step > 0.0) {
        return Vec::new();
    }
    // Lines `step` apart stand this far apart along the x axis.
    let pace = step * std::f32::consts::SQRT_2;
    // A rising line is x + y = c on a screen whose y grows downwards, a falling one x - y = c.
    let (low, high) = if falling { (area.min.x - area.max.y, area.max.x - area.min.y) } else { (area.min.x + area.min.y, area.max.x + area.max.y) };
    let first = (low / pace).ceil();
    let count = ((high / pace).floor() - first + 1.0).max(0.0) as usize;
    (0..count)
        .map(|at| {
            let c = (first + at as f32) * pace;
            if falling {
                let (from, to) = (area.min.x.max(c + area.min.y), area.max.x.min(c + area.max.y));
                [pos2(from, from - c), pos2(to, to - c)]
            } else {
                let (from, to) = (area.min.x.max(c - area.max.y), area.max.x.min(c - area.min.y));
                [pos2(from, c - from), pos2(to, c - to)]
            }
        })
        .collect()
}

/// The parts of `paper` outside `printable`: above, below, left and right of it; the whole paper when the two do not
/// meet.
fn unprintable(paper: Rect, printable: Rect) -> Vec<Rect> {
    let inside = printable.intersect(paper);
    if !inside.is_positive() {
        return vec![paper];
    }
    vec![
        Rect::from_min_max(paper.min, pos2(paper.max.x, inside.min.y)),
        Rect::from_min_max(pos2(paper.min.x, inside.max.y), paper.max),
        Rect::from_min_max(pos2(paper.min.x, inside.min.y), pos2(inside.min.x, inside.max.y)),
        Rect::from_min_max(pos2(inside.max.x, inside.min.y), pos2(paper.max.x, inside.max.y)),
    ]
}

/// The edges of `area` inside `within`, each cut where it leaves it. An edge outside is left out rather than drawn along
/// the border, where the area does not end.
fn edges_within(area: Rect, within: Rect) -> Vec<[Pos2; 2]> {
    let seen = area.intersect(within);
    if !seen.is_positive() {
        return Vec::new();
    }
    let level = [area.min.y, area.max.y].into_iter().filter(|y| within.y_range().contains(*y));
    let upright = [area.min.x, area.max.x].into_iter().filter(|x| within.x_range().contains(*x));
    level.map(|y| [pos2(seen.min.x, y), pos2(seen.max.x, y)]).chain(upright.map(|x| [pos2(x, seen.min.y), pos2(x, seen.max.y)])).collect()
}

/// Hatches the band of `paper` outside `printable`, both in screen points, with lines `step` apart.
pub(super) fn paint_unprintable(painter: &ContentPainterCx<'_>, paper: Rect, printable: Rect, step: f32, color: StyleColor) {
    painter.with_draw(|draw| {
        for [from, to] in unprintable(paper, printable).into_iter().flat_map(|part| hatch_lines(part, step, false)) {
            draw.stroke_path(vec![from, to], StrokeWidth::Thin, color);
        }
    });
}

/// Outlines `area` in dots, as far as it lies on `paper`.
pub(super) fn paint_dotted(painter: &ContentPainterCx<'_>, area: Rect, paper: Rect, look: &RuleLook) {
    painter.with_draw(|draw| {
        let gap = draw.dashes().gap;
        for [from, to] in edges_within(area, paper) {
            draw.dotted_rule_with(look, from, to, gap);
        }
    });
}

/// How the areas that miss the paper look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct OverflowLook {
    /// The fill, which lets the page show through.
    pub(super) fill: StyleColor,
    /// The lines of the cross hatch.
    pub(super) line: StyleColor,
}

/// Fills and cross-hatches the part of `area` on `paper`, with lines `step` apart.
pub(super) fn paint_overflow(painter: &ContentPainterCx<'_>, area: Rect, paper: Rect, step: f32, look: OverflowLook) {
    let seen = area.intersect(paper);
    if !seen.is_positive() {
        return;
    }
    painter.with_draw(|draw| {
        draw.fill(&PaintShape::Rect(seen, CornerRadius::ZERO), look.fill);
        for [from, to] in [false, true].into_iter().flat_map(|falling| hatch_lines(seen, step, falling)) {
            draw.stroke_path(vec![from, to], StrokeWidth::Thin, look.line);
        }
    });
}
