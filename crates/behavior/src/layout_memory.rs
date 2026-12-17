//! The tolerance rule of layout memory: when a measured size asks for a discard pass.

use emath::Vec2;

/// The tolerance in points under which a measured size equals the one placement used: half a physical pixel.
pub fn measure_tolerance(pixels_per_point: f32) -> f32 {
    0.5 / pixels_per_point
}

/// Whether a measured size asks for a discard pass. `recorded` is the size placement used this frame
/// (`None` on a block's first appearance), `real` the size the block measured, `changed_last_frame` whether
/// the block's size also changed in the previous frame, `tolerance` the size under which two sizes are equal
/// ([`measure_tolerance`]). A first appearance, or a change after a settled
/// frame, asks for a discard pass. A change that follows a change is placed from last frame's value and
/// asks for none, so a size that changes every frame runs one pass.
pub fn measured_change_asks_for_discard(recorded: Option<Vec2>, real: Vec2, changed_last_frame: bool, tolerance: f32) -> bool {
    match recorded {
        None => true,
        Some(placed) => (placed - real).abs().max_elem() > tolerance && !changed_last_frame,
    }
}

/// Whether a repeat change asks for a discard pass, given the last time the same key changed (`None`
/// when it never did) and the current time. A first change, and a change more than 60 ms
/// after the last one, asks. A change sooner asks for none: a transcript mismatch invalidates the kept
/// transcript, the following passes run fresh and then served again across nested bodies, so content
/// that changes every frame is checked only in bursts several passes apart — a time window covers that
/// cycle at any pass rate, and a nap longer than the window re-arms the ask. The placement path's rule is
/// [`measured_change_asks_for_discard`], the same rule with the stamp read as a boolean (its callers
/// stamp every frame a size differs, so one frame suffices there).
pub fn repeat_change_asks(last_changed_time: Option<f64>, time: f64) -> bool {
    last_changed_time.is_none_or(|last| time - last > 0.06)
}

/// A size that moves from one value to another over a duration, evaluated at the reader's clock.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SizeTween {
    /// The size at `start`.
    pub from: Vec2,
    /// The size at `start + duration` and after.
    pub to: Vec2,
    /// The clock reading, in seconds, when the tween began.
    pub start: f64,
    /// How long it runs, in seconds.
    pub duration: f64,
}

impl SizeTween {
    /// A tween from `from` to `to` that begins at `start` and runs for `duration`.
    pub const fn new(from: Vec2, to: Vec2, start: f64, duration: f64) -> Self {
        SizeTween { from, to, start, duration }
    }

    /// The size at clock reading `now`, eased in and out.
    pub fn at(&self, now: f64) -> Vec2 {
        if self.duration <= 0.0 {
            return self.to;
        }
        let t = ((now - self.start) / self.duration).clamp(0.0, 1.0) as f32;
        self.from + (self.to - self.from) * (t * t * (3.0 - 2.0 * t))
    }

    /// Whether the tween has reached its end at `now`.
    pub fn is_done(&self, now: f64) -> bool {
        now >= self.start + self.duration
    }
}

#[cfg(test)]
mod tests {
    use super::repeat_change_asks;

    #[test]
    fn a_first_change_and_a_change_after_settled_time_asks() {
        assert!(repeat_change_asks(None, 10.0));
        assert!(repeat_change_asks(Some(9.8), 10.0), "a settled 60 ms asks again");
    }

    #[test]
    fn a_change_following_a_change_asks_for_none() {
        assert!(!repeat_change_asks(Some(10.0), 10.0), "the same moment");
        assert!(!repeat_change_asks(Some(9.95), 10.0), "checked fresh in between");
        assert!(!repeat_change_asks(Some(9.96), 10.0), "still inside the window");
    }
}
