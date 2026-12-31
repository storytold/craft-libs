//! `Rule`: dividers, edges, grid lines and drop marks, with one pixel-snap rule.

use crate::style::{PanelRuleLook, RULE_GLOW_REACH, RuleLook};
use egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke, Vec2};

pub use crate::style::RuleKind;

/// The parts a glowing line is split in along its length, where its strength changes.
const GLOW_STOPS: u32 = 12;

/// The share of the ink in a glow at even steps from the line outward, at the middle of the line.
const GLOW_SHARES: [f32; 4] = [0.27, 0.17, 0.08, 0.0];

/// The rule painter.
pub struct Rule;

/// A side of a rect, on screen: left and right stay put under right-to-left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RectSide {
    /// The top edge.
    Top,
    /// The bottom edge.
    Bottom,
    /// The left edge.
    Left,
    /// The right edge.
    Right,
}

impl RectSide {
    /// The start side in reading order: left, or right under right-to-left.
    pub const fn start(rtl: bool) -> RectSide {
        if rtl { RectSide::Right } else { RectSide::Left }
    }

    /// The end side in reading order: right, or left under right-to-left.
    pub const fn end(rtl: bool) -> RectSide {
        if rtl { RectSide::Left } else { RectSide::Right }
    }

    /// The side of a pane at `edge` that faces the window's centre, mirrored for a start or end pane under
    /// right-to-left; none for the centre.
    pub const fn toward_centre(edge: crate::contract::PaneEdge, rtl: bool) -> Option<RectSide> {
        use crate::contract::PaneEdge;
        match edge {
            PaneEdge::Start => Some(RectSide::end(rtl)),
            PaneEdge::End => Some(RectSide::start(rtl)),
            PaneEdge::Top => Some(RectSide::Bottom),
            PaneEdge::Bottom => Some(RectSide::Top),
            PaneEdge::Center => None,
        }
    }
}

/// `v` (points) snapped for a line `physical` pixels wide: an odd width on a physical pixel centre, an even one on a
/// pixel edge.
fn snap(v: f32, physical: f32, pixels_per_point: f32) -> f32 {
    let px = v * pixels_per_point;
    let snapped = if physical % 2.0 == 1.0 { px.floor() + 0.5 } else { px.round() };
    snapped / pixels_per_point
}

impl Rule {
    /// The line from `from` to `to`, snapped across its direction: a line whose physical width is odd sits on a
    /// pixel centre, an even one on a pixel edge, and no line is thinner than one physical pixel.
    pub fn shapes(look: &RuleLook, from: Pos2, to: Pos2, pixels_per_point: f32) -> Vec<Shape> {
        let physical = look.width.pixels(pixels_per_point);
        let snap = |v: f32| snap(v, physical, pixels_per_point);
        let (from, to) = if (from.y - to.y).abs() <= (from.x - to.x).abs() {
            (Pos2::new(from.x, snap(from.y)), Pos2::new(to.x, snap(to.y)))
        } else {
            (Pos2::new(snap(from.x), from.y), Pos2::new(snap(to.x), to.y))
        };
        vec![Shape::line_segment([from, to], Stroke::new(physical / pixels_per_point, look.color))]
    }

    /// The line between two parts of a panel in `look`, from `from` to `to`. A level line with a glow is one mesh: the
    /// line snapped as [`shapes`](Self::shapes) snaps it, and the glow above and below it, at most `room` and
    /// [`RULE_GLOW_REACH`] points far. Any other line is the plain `look.line`. Room of zero or less leaves only the
    /// line in the mesh.
    pub fn panel(look: &PanelRuleLook, from: Pos2, to: Pos2, room: f32, pixels_per_point: f32) -> Vec<Shape> {
        let level = (from.y - to.y).abs() <= f32::EPSILON;
        let Some(glow) = look.glow.filter(|_| level) else { return Self::shapes(&look.line, from, to, pixels_per_point) };
        let physical = look.line.width.pixels(pixels_per_point);
        let half = physical / pixels_per_point.max(f32::EPSILON) / 2.0;
        let y = snap(from.y, physical, pixels_per_point);
        let reach = room.clamp(0.0, RULE_GLOW_REACH);
        let mut mesh = Mesh::default();
        // Each band runs between two edges, with the share of its color at the line's middle and how much of it the ends
        // keep: the ink's in the glow, and the line's own color over the panel, `base`, in the line.
        let mut band = |[near, far]: [f32; 2], [near_share, far_share]: [f32; 2], ends: f32, base: Option<Color32>| {
            let first = mesh.vertices.len() as u32;
            for stop in 0..=GLOW_STOPS {
                let along = stop as f32 / GLOW_STOPS as f32;
                let middle = 1.0 - (2.0 * along - 1.0).powi(2);
                let x = egui::lerp(from.x..=to.x, along);
                for (y, share) in [(near, near_share), (far, far_share)] {
                    let share = share * (ends + (1.0 - ends) * middle);
                    let color = match base {
                        Some(base) => base.lerp_to_gamma(glow.line, share),
                        None => glow.ink.gamma_multiply(share),
                    };
                    mesh.colored_vertex(Pos2::new(x, y), color);
                }
                if stop < GLOW_STOPS {
                    let at = first + 2 * stop;
                    mesh.add_triangle(at, at + 1, at + 2);
                    mesh.add_triangle(at + 1, at + 2, at + 3);
                }
            }
        };
        if reach > 0.0 {
            let steps = GLOW_SHARES.len() - 1;
            for (step, shares) in GLOW_SHARES.windows(2).enumerate() {
                let [near, far] = [step, step + 1].map(|step| half + reach * step as f32 / steps as f32);
                for side in [-1.0, 1.0] {
                    band([y + side * near, y + side * far], [shares[0], shares[1]], 0.3, None);
                }
            }
        }
        band([y - half, y + half], [1.0, 1.0], 0.3125, Some(glow.panel));
        vec![Shape::mesh(mesh)]
    }

    /// The dotted form of the line from `from` to `to`: square dots as wide as the line, `gap` points apart, the run
    /// of whole dots centred between the ends (a dotted guide or grid line). The gap is whole physical pixels, at least
    /// one, and each dot's centre is snapped on both axes by the rule `shapes` snaps across with, so every dot covers
    /// whole physical pixels and dots on a level or upright line are evenly spaced. The dots are one mesh.
    pub fn dotted(look: &RuleLook, from: Pos2, to: Pos2, gap: f32, pixels_per_point: f32) -> Vec<Shape> {
        let side = look.width.points(pixels_per_point);
        Self::ticks(look, from, to, gap, side, pixels_per_point)
    }

    /// The line from `from` to `to` as a run of ticks: marks as wide as the line along it and `across` points long
    /// across it, `gap` points apart, the run of whole marks centred between the ends (a grip's row of upright ticks).
    /// With `across` the line's width the marks are the square dots of [`dotted`](Self::dotted). The gap and both
    /// sides of a mark are whole physical pixels, at least one, and each mark's centre is snapped on both axes, so every
    /// mark covers whole physical pixels. A mark stands across a level line and lies across an upright one; a slanted
    /// line takes the level form. The marks are one mesh.
    pub fn ticks(look: &RuleLook, from: Pos2, to: Pos2, gap: f32, across: f32, pixels_per_point: f32) -> Vec<Shape> {
        let ppp = pixels_per_point.max(f32::EPSILON);
        let side = look.width.pixels(ppp);
        let long = (across * ppp).round().max(1.0);
        let gap = (gap * ppp).round().max(1.0);
        let length = (to - from).length() * ppp;
        // The run leaves at least a physical pixel of the line free, so snapping, which moves a mark at most half a
        // pixel, keeps every mark between the ends.
        let count = ((length - 1.0 + gap) / (side + gap)).floor();
        if !count.is_finite() || count < 1.0 {
            return Vec::new();
        }
        let direction = (to - from).normalized();
        let level = direction.x.abs() >= direction.y.abs();
        // The mark's physical size on the x and y axes.
        let (wide, tall) = if level { (side, long) } else { (long, side) };
        let first = (length - (count * side + (count - 1.0) * gap)) / 2.0 + side / 2.0;
        let mark = Vec2::new(wide / ppp, tall / ppp);
        // One mesh of plain quads: a filled rect two pixels wide or less is tessellated as a line segment, whose ends
        // the tessellator rounds inward, and a one-pixel mark drawn that way vanishes.
        let mut mesh = Mesh::default();
        for i in 0..count as usize {
            let centre = from + direction * ((first + i as f32 * (side + gap)) / ppp);
            let centre = Pos2::new(snap(centre.x, wide, ppp), snap(centre.y, tall, ppp));
            mesh.add_colored_rect(Rect::from_center_size(centre, mark), look.color);
        }
        vec![Shape::mesh(mesh)]
    }

    /// The line along the `side` edge of `rect`, on the physical pixels just inside it: a row's bottom rule or a
    /// cell's gridline, which a line centred on the edge would put on the first pixel outside, under the next row's
    /// clip or the next cell's fill.
    pub fn edge(look: &RuleLook, rect: Rect, side: RectSide, pixels_per_point: f32) -> Vec<Shape> {
        let half = look.width.points(pixels_per_point) / 2.0;
        let (from, to) = match side {
            RectSide::Top => (Pos2::new(rect.left(), rect.top() + half), Pos2::new(rect.right(), rect.top() + half)),
            RectSide::Bottom => (Pos2::new(rect.left(), rect.bottom() - half), Pos2::new(rect.right(), rect.bottom() - half)),
            RectSide::Left => (Pos2::new(rect.left() + half, rect.top()), Pos2::new(rect.left() + half, rect.bottom())),
            RectSide::Right => (Pos2::new(rect.right() - half, rect.top()), Pos2::new(rect.right() - half, rect.bottom())),
        };
        Self::shapes(look, from, to, pixels_per_point)
    }
}
