//! `DisabledOutline`: the broken line that shows a control is disabled at high contrast.
//!
//! At high contrast the disabled ink must stay readable, so its color alone stands only a small step from the enabled
//! one. The line around a disabled control is dashed there, where an enabled control's is solid.

use super::PaintShape;
use crate::style::{Ink, StateSet, StyleColor, UiTokens, ink_color};
use craft_theme::Contrast;
use egui::emath::GuiRounding as _;
use egui::epaint::{RoundedRect, tessellator::path::rounded_rectangle};
use egui::{Pos2, Shape, Stroke, Vec2};

/// The most dashes one outline draws: a very large surface takes longer ones.
const MOST_DASHES: f32 = 512.0;
/// The sides of the polygon a circle's outline runs along.
const CIRCLE_SIDES: usize = 96;

/// The painter of the outline of a disabled control at high contrast.
pub(crate) struct DisabledOutline;

impl DisabledOutline {
    /// Whether a look in `state` draws its edge broken: disabled, at high contrast.
    pub(crate) fn applies(tokens: &UiTokens, state: &StateSet) -> bool {
        tokens.contrast() == Contrast::High && state.is_disabled()
    }

    /// The color of the outline: `text.disabled`, the ink of the label inside it. On a picture, a scrim or an accent
    /// fill (`host`, the ink of the surface the control stands on) the panel's inks may not read, so it is the ink there.
    pub(crate) fn ink(tokens: &UiTokens, host: Ink) -> StyleColor {
        StyleColor(if host.on_fill() { ink_color(tokens, host) } else { crate::style::rgba_color(tokens.color.text.disabled) })
    }

    /// Whether `fill` lets through an accent fill or a picture that the ink `host` reads on, and the panel's inks may not.
    /// A fill that covers half of it or more is the ground itself.
    pub(crate) fn shows_host(fill: StyleColor, host: Ink) -> bool {
        host.on_fill() && fill.egui().a() < 128
    }

    /// [`ink`](Self::ink) where it reads on `fill`, moved off it where it does not: a box that stays dark in a light
    /// theme, over a picture. A translucent fill is read over the panel, or shows what is under it on a `host` fill.
    pub(crate) fn ink_on(tokens: &UiTokens, fill: StyleColor, host: Ink) -> StyleColor {
        if Self::shows_host(fill, host) {
            return Self::ink(tokens, host);
        }
        let colors = &tokens.color;
        let ground = craft_theme::over(fill.egui().into(), colors.surface.panel);
        let minimum = craft_theme::non_text_contrast_min(tokens.contrast());
        StyleColor(crate::style::rgba_color(craft_theme::ensure_contrast(colors.text.disabled, ground, minimum)))
    }

    /// The dashes of the outline just inside `shape`, a hairline wide, following its edge. A whole number of dashes goes
    /// around, so none is cut where the line closes. A shape with no room for the line, or an open one, draws nothing.
    pub(crate) fn shapes(tokens: &UiTokens, ink: StyleColor, shape: &PaintShape, pixels_per_point: f32) -> Vec<Shape> {
        let stroke = &tokens.stroke;
        let period = stroke.dash + stroke.dash_gap;
        let mut points = inside_edge(shape, stroke.thin / 2.0, pixels_per_point);
        if points.is_empty() || !(stroke.dash > 0.0 && period.is_finite()) {
            return Vec::new();
        }
        points.extend(points.first().copied());
        let length: f32 = points.windows(2).map(|pair| pair[0].distance(pair[1])).sum();
        let count = (length / period).round().clamp(1.0, MOST_DASHES);
        let (step, share) = (length / count, stroke.dash / period);
        let pen = Stroke::new(stroke.thin, ink.egui());
        (0..count as usize).map(|at| Shape::line(stretch(&points, at as f32 * step, (at as f32 + share) * step), pen)).collect()
    }
}

/// The corners of the line `inset` inside the edge of `shape`, a rect's on the pixel grid; none for a shape without room
/// for it.
fn inside_edge(shape: &PaintShape, inset: f32, pixels_per_point: f32) -> Vec<Pos2> {
    let points: Vec<Pos2> = match shape {
        PaintShape::Rect(rect, radius) => {
            let line = rect.round_to_pixels(pixels_per_point).shrink(inset);
            let mut points = Vec::new();
            if line.is_positive() && line.is_finite() {
                rounded_rectangle(&mut points, RoundedRect::new(line, super::surface::shrink_radius(*radius, inset)));
            }
            points
        }
        PaintShape::Circle(center, radius) if *radius > inset => {
            let turn = |at: usize| at as f32 / CIRCLE_SIDES as f32 * std::f32::consts::TAU;
            (0..CIRCLE_SIDES).map(|at| *center + Vec2::angled(turn(at)) * (radius - inset)).collect()
        }
        PaintShape::Polygon(corners) => inset_polygon(corners, inset),
        PaintShape::Circle(..) | PaintShape::Path(_) => Vec::new(),
    };
    if points.iter().all(|point| point.is_finite()) { points } else { Vec::new() }
}

/// `corners` with each edge moved `inset` into the polygon, whichever way round they go; none where the edges leave no
/// room. A sharp corner moves in by at most four times `inset`.
fn inset_polygon(corners: &[Pos2], inset: f32) -> Vec<Pos2> {
    let mut corners = corners.to_vec();
    corners.dedup();
    if corners.len() > 1 && corners.first() == corners.last() {
        corners.pop();
    }
    let count = corners.len();
    if count < 3 {
        return Vec::new();
    }
    let turn = signed_area(&corners).signum();
    // The unit normal, into the polygon, of the edge that starts at each corner.
    let normals: Vec<Vec2> = (0..count).map(|at| (corners[(at + 1) % count] - corners[at]).normalized().rot90() * -turn).collect();
    let moved = |at: usize| {
        let (before, after) = (normals[(at + count - 1) % count], normals[at]);
        let along = before + after;
        let shift = along * (inset / (1.0 + before.dot(after)).max(f32::EPSILON));
        corners[at] + if shift.length() > 4.0 * inset { along.normalized() * (4.0 * inset) } else { shift }
    };
    let line: Vec<Pos2> = (0..count).map(moved).collect();
    // Where there is no room every edge turns round.
    let edge = |points: &[Pos2], at: usize| points[(at + 1) % count] - points[at];
    let room = (0..count).any(|at| edge(&line, at).dot(edge(&corners, at)) > 0.0);
    if room { line } else { Vec::new() }
}

/// Twice the area of the polygon through `corners`, negative for one that goes the other way round.
fn signed_area(corners: &[Pos2]) -> f32 {
    let Some(&first) = corners.first() else { return 0.0 };
    corners
        .windows(2)
        .map(|pair| {
            let (from, to) = (pair[0] - first, pair[1] - first);
            from.x * to.y - from.y * to.x
        })
        .sum()
}

/// The part of the line along `points` from `from` to `to`, distances from its start.
fn stretch(points: &[Pos2], from: f32, to: f32) -> Vec<Pos2> {
    let mut out = Vec::new();
    let mut start = 0.0;
    for pair in points.windows(2) {
        let length = pair[0].distance(pair[1]);
        let end = start + length;
        if length > 0.0 && end > from && start < to {
            let at = |s: f32| pair[0].lerp(pair[1], ((s - start) / length).clamp(0.0, 1.0));
            if out.is_empty() {
                out.push(at(from));
            }
            out.push(at(to));
        }
        start = end;
    }
    out
}
