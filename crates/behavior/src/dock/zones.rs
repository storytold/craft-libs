//! The side zones of a group's body: the one function that divides a body into drop zones.

use super::DockSide;
use emath::{Pos2, Rect};

/// The most of a body that a side zone reaches into it, so a body always keeps a middle: of its width from the start and
/// end edges of a column's body, of its smaller side in a body with zones on all four sides.
pub const SIDE_ZONE_DEPTH_SHARE: f32 = 0.25;

/// The most of its height that the one zone at the foot of a column's body reaches.
const FOOT_ZONE_SHARE: f32 = 1.0 / 3.0;

/// How deep a [`ZoneSize::Frame`] zone is, as a share of the body's smaller side.
const FRAME_ZONE_SHARE: f32 = 0.2;

/// Which side zones a body has and how deep they are. The caller passes the depth as a theme size.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ZoneSize {
    /// Zones of this depth along all four edges, at most [`SIDE_ZONE_DEPTH_SHARE`] of the body's smaller side. The start
    /// and end zones run the full height.
    Depth(f32),
    /// Zones along all four edges, a fifth of the body's smaller side deep: at least this depth, at most twice it and at
    /// most [`SIDE_ZONE_DEPTH_SHARE`] of that side. They meet diagonally in the corners, where the nearer edge takes the
    /// point.
    Frame(f32),
    /// Zones of this depth along the start and end edges over the full height, at most [`SIDE_ZONE_DEPTH_SHARE`] of the
    /// width, and between them one at the bottom, at most a third of the height. None at the top.
    Column(f32),
    /// One zone of this depth along the bottom, at most a third of the height.
    Foot(f32),
}

/// A body divided into its side zones and the middle ([`zones`]). A drop hits the zone [`side_at`](Self::side_at) names,
/// and a mark that shows the zones draws them from the same value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zones {
    body: Rect,
    /// The middle.
    inner: Rect,
    /// The zones meet diagonally in the corners. Otherwise the start and end zones take them.
    diagonal: bool,
    rtl: bool,
}

/// The zones of `body`, the part of a group below its tab strip. `Start` is on the left, or on the right when `rtl`. The
/// zones do not overlap, and together with the middle they cover the body.
pub fn zones(body: Rect, size: ZoneSize, rtl: bool) -> Zones {
    let least = body.width().min(body.height());
    let most = least * SIDE_ZONE_DEPTH_SHARE;
    // How far the start and end, the top and the bottom zones reach.
    let (across, top, bottom) = match size {
        ZoneSize::Depth(depth) => {
            let depth = depth.min(most);
            (depth, depth, depth)
        }
        ZoneSize::Frame(depth) => {
            let depth = (least * FRAME_ZONE_SHARE).max(depth).min(depth * 2.0).min(most);
            (depth, depth, depth)
        }
        ZoneSize::Column(depth) => (depth.min(body.width() * SIDE_ZONE_DEPTH_SHARE), 0.0, depth.min(body.height() * FOOT_ZONE_SHARE)),
        ZoneSize::Foot(depth) => (0.0, 0.0, depth.min(body.height() * FOOT_ZONE_SHARE)),
    };
    let (across, top, bottom) = (across.max(0.0), top.max(0.0), bottom.max(0.0));
    let inner = Rect::from_min_max(Pos2::new(body.left() + across, body.top() + top), Pos2::new(body.right() - across, body.bottom() - bottom));
    Zones { body, inner, diagonal: matches!(size, ZoneSize::Frame(_)), rtl }
}

impl Zones {
    /// The zone at `at`: a side, or `Center` in the middle. `None` outside the body.
    pub fn side_at(&self, at: Pos2) -> Option<DockSide> {
        let (body, inner) = (self.body, self.inner);
        if !body.contains(at) {
            return None;
        }
        // The sides whose zone's depth holds the point, each with its distance from that edge of the body.
        let (left, right) = if self.rtl { (DockSide::End, DockSide::Start) } else { (DockSide::Start, DockSide::End) };
        let sides = [
            (at.x < inner.left(), left, at.x - body.left()),
            (at.x > inner.right(), right, body.right() - at.x),
            (at.y < inner.top(), DockSide::Top, at.y - body.top()),
            (at.y > inner.bottom(), DockSide::Bottom, body.bottom() - at.y),
        ];
        let mut held = sides.into_iter().filter(|(holds, ..)| *holds).map(|(_, side, depth)| (side, depth));
        let hit = if self.diagonal { held.min_by(|(_, a), (_, b)| a.total_cmp(b)) } else { held.next() };
        Some(hit.map_or(DockSide::Center, |(side, _)| side))
    }

    /// The bounds of the zone at `side`, empty for a side without a zone. Where the zones meet diagonally the bounds of two
    /// of them share a corner, which [`side_at`](Self::side_at) divides.
    pub fn rect(&self, side: DockSide) -> Rect {
        let (body, inner) = (self.body, self.inner);
        let across = if self.diagonal { body.x_range() } else { inner.x_range() };
        match side {
            DockSide::Start | DockSide::End if (side == DockSide::Start) != self.rtl => body.with_max_x(inner.left()),
            DockSide::Start | DockSide::End => body.with_min_x(inner.right()),
            DockSide::Top => Rect::from_x_y_ranges(across, body.top()..=inner.top()),
            DockSide::Bottom => Rect::from_x_y_ranges(across, inner.bottom()..=body.bottom()),
            DockSide::Center => inner,
        }
    }

    /// The outline of the zone at `side`, the points [`side_at`](Self::side_at) gives it: a trapezoid between the edges of
    /// the body and of the middle where the zones meet diagonally, else a rect. Its corners go around it. `None` for a side
    /// without a zone.
    pub fn shape(&self, side: DockSide) -> Option<[Pos2; 4]> {
        let corners = |rect: Rect| [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
        let rect = self.rect(side);
        if !rect.is_positive() {
            return None;
        }
        // The edge of a rect that starts at this corner of `corners`.
        let edge = match side {
            DockSide::Top => 0,
            DockSide::Bottom => 2,
            DockSide::Start | DockSide::End if (side == DockSide::Start) == self.rtl => 1,
            DockSide::Start | DockSide::End => 3,
            DockSide::Center => return Some(corners(rect)),
        };
        if !self.diagonal {
            return Some(corners(rect));
        }
        let (body, inner, next) = (corners(self.body), corners(self.inner), (edge + 1) % 4);
        Some([body[edge], body[next], inner[next], inner[edge]])
    }

    /// The body and the middle, the two rects the zones are made of.
    pub fn rects(&self) -> [Rect; 2] {
        [self.body, self.inner]
    }

    /// The same zones between the rects `body` and `inner`: a view replayed at another place moves them.
    #[must_use]
    pub fn with_rects(self, [body, inner]: [Rect; 2]) -> Self {
        Zones { body, inner, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDES: [DockSide; 5] = [DockSide::Start, DockSide::End, DockSide::Top, DockSide::Bottom, DockSide::Center];

    /// Every point of a body lies in the bounds of the zone that takes it, for bodies of every shape down to a sliver.
    #[test]
    fn a_zone_takes_only_points_inside_its_bounds() {
        for size in [ZoneSize::Depth(24.0), ZoneSize::Frame(40.0), ZoneSize::Column(24.0), ZoneSize::Foot(24.0), ZoneSize::Depth(500.0)] {
            for (width, height) in [(300.0, 200.0), (30.0, 400.0), (400.0, 9.0), (0.0, 50.0)] {
                for rtl in [false, true] {
                    let body = Rect::from_min_size(Pos2::new(10.0, 20.0), emath::vec2(width, height));
                    let zones = zones(body, size, rtl);
                    for step in 0..=400 {
                        let at = body.min + emath::vec2(width * (step % 20) as f32 / 19.0, height * (step / 20) as f32 / 20.0);
                        let side = zones.side_at(at).expect("the point is in the body");
                        assert!(zones.rect(side).expand(0.001).contains(at), "{size:?} {width}x{height} rtl {rtl}: {side:?} at {at:?}");
                    }
                    assert!(SIDES.iter().all(|side| body.expand(0.001).contains_rect(zones.rect(*side))), "{size:?} {width}x{height}");
                }
            }
        }
    }

    /// A zone's outline holds the points the zone takes and no others: what a mark shows is what a drop hits.
    #[test]
    fn the_outline_of_a_zone_is_where_it_takes_a_drop() {
        // The side of the edge from `a` to `b` that `at` lies on; above 0 inside a shape whose corners go around clockwise.
        let inside = |[a, b]: [Pos2; 2], at: Pos2| (b.x - a.x) * (at.y - a.y) - (b.y - a.y) * (at.x - a.x);
        for size in [ZoneSize::Depth(24.0), ZoneSize::Frame(40.0), ZoneSize::Column(24.0), ZoneSize::Foot(24.0)] {
            for (width, height) in [(300.0, 200.0), (30.0, 400.0), (400.0, 90.0)] {
                for rtl in [false, true] {
                    let body = Rect::from_min_size(Pos2::new(10.0, 20.0), emath::vec2(width, height));
                    let zones = zones(body, size, rtl);
                    for step in 0..1600 {
                        // Off the borders, which belong to one of two zones.
                        let at = body.min + emath::vec2(width * ((step % 40) as f32 + 0.37) / 40.0, height * ((step / 40) as f32 + 0.71) / 40.0);
                        for side in SIDES {
                            let shape = zones.shape(side);
                            let depth = shape.map(|shape| (0..4).map(|n| inside([shape[n], shape[(n + 1) % 4]], at)).fold(f32::INFINITY, f32::min));
                            if depth.is_some_and(|depth| depth.abs() < 0.01) {
                                continue;
                            }
                            let shown = depth.is_some_and(|depth| depth > 0.0);
                            assert_eq!(shown, zones.side_at(at) == Some(side), "{size:?} {width}x{height} rtl {rtl}: {side:?} at {at:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_nearer_edge_takes_a_corner_of_a_frame_and_the_side_one_of_a_column() {
        let body = Rect::from_min_size(Pos2::ZERO, emath::vec2(300.0, 300.0));
        let (beside, below) = (Pos2::new(5.0, 280.0), Pos2::new(20.0, 295.0));
        for (rtl, side) in [(false, DockSide::Start), (true, DockSide::End)] {
            let frame = zones(body, ZoneSize::Frame(40.0), rtl);
            assert_eq!((frame.side_at(beside), frame.side_at(below)), (Some(side), Some(DockSide::Bottom)));
            let column = zones(body, ZoneSize::Column(24.0), rtl);
            assert_eq!((column.side_at(beside), column.side_at(below)), (Some(side), Some(side)));
        }
    }
}
