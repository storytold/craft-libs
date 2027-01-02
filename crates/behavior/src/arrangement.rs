//! `Arrangement`: a custom placement for a body, in logical coordinates.

use emath::{Rect, Vec2};

/// A placement of keyed children measured by the caller. Logical: x runs from the start edge of `room`, so
/// `arrange` mirrors the output under RTL and no arrangement reads the direction.
pub trait Arrangement {
    /// Fills `out` with one rect per entry of `sizes`, in order, inside `room`; returns the size the placement
    /// takes.
    fn place(&self, room: Rect, sizes: &[Vec2], out: &mut Vec<Rect>) -> Vec2;

    /// As [`place`](Self::place), for a placement that offers a child less room than it measured: `fit(at, room)` is
    /// the size child `at` takes shown in `room`. A child that fills its room and scrolls (a panel) takes the room and
    /// scrolls its content; other content keeps its own size, so one larger than the room still does not fit it. The
    /// caller measures only the children asked for. By default the placement goes by the measured sizes alone.
    fn place_fitting(&self, room: Rect, sizes: &[Vec2], _fit: &mut dyn FnMut(usize, Vec2) -> Vec2, out: &mut Vec<Rect>) -> Vec2 {
        self.place(room, sizes, out)
    }

    /// False for a placement that must not mirror (a free-position board).
    fn mirrors(&self) -> bool {
        true
    }
}
