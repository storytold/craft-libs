//! Flipping a laid-out chart: mirroring it along the value axis, so columns hang from the top
//! and bars grow leftward. Text is moved, not mirrored: an anchor on the mirrored side turns into
//! the one opposite. A label (or the box it is drawn on) longer than the frame along that axis
//! stays starting at the frame's edge, as the layout placed it, rather than being pushed
//! out of the frame by the mirror.

use super::frame::size_of;
use crate::spec::Orientation;
use crate::{Anchor, Area, Prim, Seg, TextMeasurer};

/// The axis a chart is mirrored along: y for columns (their values run up), x for bars.
pub(super) enum Along {
    /// Mirror top to bottom in a frame this tall.
    Y(f64),
    /// Mirror left to right in a frame this wide.
    X(f64),
}

impl Along {
    /// The value axis of a chart of `orientation` in a `w` × `h` frame.
    pub fn of(orientation: Orientation, w: f64, h: f64) -> Self {
        match orientation {
            Orientation::Columns => Along::Y(h),
            Orientation::Bars => Along::X(w),
        }
    }

    /// A point.
    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        match *self {
            Along::Y(h) => (x, h - y),
            Along::X(w) => (w - x, y),
        }
    }

    /// A box, by its top-left corner and size: the new top-left corner.
    fn corner(&self, x: f64, y: f64, w: f64, h: f64) -> (f64, f64) {
        match *self {
            Along::Y(fh) => (x, fh - y - h),
            Along::X(fw) => (fw - x - w, y),
        }
    }

    /// How far along the mirrored axis.
    fn limit(&self) -> f64 {
        match *self {
            Along::Y(h) | Along::X(h) => h,
        }
    }

    /// The move along the mirrored axis that brings a box starting at `start` and `len` long
    /// back to the frame's edge, when it is at least as long as the frame (the layout starts such
    /// a box at the edge, and the mirror would end it there instead).
    fn refit(&self, start: f64, len: f64) -> Option<f64> {
        (len >= self.limit() && start != 0.0).then_some(-start)
    }

    /// A box's start and length along the mirrored axis: `(x, y)` is its anchor point.
    fn span(&self, x: f64, y: f64, anchor: Anchor, (w, h): (f64, f64)) -> (f64, f64) {
        match *self {
            Along::Y(_) => {
                let off = match anchor {
                    Anchor::TopLeft | Anchor::TopCenter => 0.0,
                    Anchor::Center | Anchor::LeftCenter | Anchor::RightCenter => h / 2.0,
                    Anchor::BottomCenter => h,
                };
                (y - off, h)
            }
            Along::X(_) => {
                let off = match anchor {
                    Anchor::TopLeft | Anchor::LeftCenter => 0.0,
                    Anchor::TopCenter | Anchor::Center | Anchor::BottomCenter => w / 2.0,
                    Anchor::RightCenter => w,
                };
                (x - off, w)
            }
        }
    }

    /// Moves a point by `d` along the mirrored axis.
    fn shift(&self, x: &mut f64, y: &mut f64, d: f64) {
        match *self {
            Along::Y(_) => *y += d,
            Along::X(_) => *x += d,
        }
    }

    /// An anchor, as seen in the mirror.
    fn anchor(&self, a: Anchor) -> Anchor {
        match (self, a) {
            (Along::Y(_), Anchor::TopCenter) => Anchor::BottomCenter,
            (Along::Y(_), Anchor::BottomCenter) => Anchor::TopCenter,
            (Along::X(_), Anchor::LeftCenter) => Anchor::RightCenter,
            (Along::X(_), Anchor::RightCenter) => Anchor::LeftCenter,
            (_, a) => a,
        }
    }

    /// The plot area.
    pub fn area(&self, a: Area) -> Area {
        let (x, y) = self.corner(a.x, a.y, a.w, a.h);
        Area { x, y, ..a }
    }

    /// Mirrors every primitive in place. A `TopLeft` text keeps its box where the mirror puts
    /// it; a text that can't be measured keeps its anchor point mirrored. A label box moved back
    /// to the frame's edge takes the text drawn on it (the next primitive) along.
    pub fn prims(&self, prims: &mut [Prim], measure: &dyn TextMeasurer) {
        // The move given to a label box, for the text drawn on it.
        let mut carried: Option<f64> = None;
        for p in prims.iter_mut() {
            let on_box = carried.take();
            match p {
                Prim::Rect { x, y, w, h, series, .. } => {
                    (*x, *y) = self.corner(*x, *y, *w, *h);
                    let (start, len) = self.span(*x, *y, Anchor::TopLeft, (*w, *h));
                    if let Some(d) = self.refit(start, len) {
                        self.shift(x, y, d);
                        if series.is_none() {
                            carried = Some(d);
                        }
                    }
                }
                Prim::Line { x1, y1, x2, y2, .. } => {
                    (*x1, *y1) = self.point(*x1, *y1);
                    (*x2, *y2) = self.point(*x2, *y2);
                }
                Prim::Marker { x, y, .. } => (*x, *y) = self.point(*x, *y),
                Prim::Path { d, .. } => {
                    for seg in d.iter_mut() {
                        *seg = match *seg {
                            Seg::MoveTo(x, y) => {
                                let (x, y) = self.point(x, y);
                                Seg::MoveTo(x, y)
                            }
                            Seg::LineTo(x, y) => {
                                let (x, y) = self.point(x, y);
                                Seg::LineTo(x, y)
                            }
                            Seg::QuadTo(a, b, x, y) => {
                                let ((a, b), (x, y)) = (self.point(a, b), self.point(x, y));
                                Seg::QuadTo(a, b, x, y)
                            }
                            Seg::CubicTo(a, b, c, d, x, y) => {
                                let (a, b) = self.point(a, b);
                                let (c, d) = self.point(c, d);
                                let (x, y) = self.point(x, y);
                                Seg::CubicTo(a, b, c, d, x, y)
                            }
                            Seg::Close => Seg::Close,
                        };
                    }
                }
                Prim::Text { x, y, anchor, text, role, .. } => {
                    let size = size_of(measure, text, *role);
                    match (*anchor, size) {
                        (Anchor::TopLeft, Some((w, h))) => (*x, *y) = self.corner(*x, *y, w, h),
                        _ => {
                            (*x, *y) = self.point(*x, *y);
                            *anchor = self.anchor(*anchor);
                        }
                    }
                    let own = || {
                        let (start, len) = self.span(*x, *y, *anchor, size?);
                        self.refit(start, len)
                    };
                    if let Some(d) = on_box.or_else(own) {
                        self.shift(x, y, d);
                    }
                }
            }
        }
    }
}
