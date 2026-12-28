//! Optional, direction-sensitive timing for control feedback. An app sets this once on its root.
//! The role, focus and input state are never delayed, only their painted values.

use super::{Tween, note_unsettled, wake_at};
use crate::runtime::frame;
use egui::Context;

/// A duration in milliseconds and the two control points of a unit cubic Bézier, in percentages.
/// The endpoints are (0, 0) and (1, 1). Coordinates outside the unit square are clamped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Transition {
    millis: u16,
    points: [u8; 4],
}

impl Transition {
    /// A cubic Bézier with control points [x1, y1, x2, y2].
    pub const fn new(millis: u16, points: [u8; 4]) -> Self {
        Self { millis, points }
    }

    fn progress(self, elapsed: f64) -> f32 {
        if self.millis == 0 || elapsed * 1000.0 >= f64::from(self.millis) {
            return 1.0;
        }
        if elapsed <= 0.0 {
            return 0.0;
        }
        let time = (elapsed * 1000.0 / f64::from(self.millis)) as f32;
        let [x1, y1, x2, y2] = self.points.map(|p| f32::from(p.min(100)) / 100.0);
        let sample = |t: f32, a: f32, b: f32| {
            let u = 1.0 - t;
            t * (3.0 * u * (u * a + t * b) + t * t)
        };
        // Solve x(t) = time before reading y(t). Subdivision also handles a flat tangent.
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..14 {
            let mid = (lo + hi) * 0.5;
            if sample(mid, x1, x2) < time {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        sample((lo + hi) * 0.5, y1, y2)
    }
}

/// Paint timing for controls and overlays. An absent profile preserves the theme's motion tokens.
/// With a profile, reduced and disabled motion skip delays and transitions, including fades.
/// Hover and press delays apply only when starting from zero. Reversing a fade starts immediately.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ControlMotion {
    /// Timing for gaining a state.
    pub enter: Transition,
    /// Timing for losing a state or closing a disclosure.
    pub exit: Transition,
    /// Timing for expanding a collapsed section.
    pub expand: Transition,
    /// Minimum pointer dwell in milliseconds before a hover starts.
    pub hover_delay: u16,
    /// Minimum hold in milliseconds before a pressed face appears.
    pub press_delay: u16,
}

impl ControlMotion {
    /// Use the same entrance for disclosure and feedback, with no input dwell.
    pub const fn new(enter: Transition, exit: Transition) -> Self {
        Self { enter, exit, expand: enter, hover_delay: 0, press_delay: 0 }
    }

    /// Set the opening curve for disclosures.
    pub const fn with_expand(mut self, expand: Transition) -> Self {
        self.expand = expand;
        self
    }

    /// Set the hover and press dwell in milliseconds.
    pub const fn with_delays(mut self, hover: u16, press: u16) -> Self {
        self.hover_delay = hover;
        self.press_delay = press;
        self
    }

    /// Drive an app-painted part on the same clock as its component. The caller owns the tween
    /// and skips this method during measurement. Call it only for full motion. For reduced or off
    /// motion, set the tween directly to the current value with [`Tween::at`] to avoid replaying
    /// stale feedback when full motion resumes.
    pub fn feedback(self, ctx: &Context, tween: &mut Tween<f32>, active: bool, delay: u16) -> f32 {
        self.advance(ctx, tween, active, delay, frame::clock(ctx), false);
        tween.shown()
    }

    pub(super) fn advance(self, ctx: &Context, tween: &mut Tween<f32>, active: bool, delay: u16, now: f64, peek: bool) {
        let target = f32::from(u8::from(active));
        // Selecting a hovered card or opening a pressed popup supersedes a pending dwell.
        if tween.target() != target || (active && delay == 0 && now < tween.started) {
            let dwell = if active && tween.shown() == 0.0 { delay } else { 0 };
            tween.retarget(target, now + f64::from(dwell) / 1000.0);
        }
        if tween.is_settled() {
            return;
        }
        if now < tween.started {
            if !peek {
                wake_at(ctx, tween.started);
            }
            return;
        }
        tween.transition(now, if active { self.enter } else { self.exit });
        if !peek {
            if tween.is_settled() {
                crate::runtime::replay::note_unsettled(ctx);
            } else {
                note_unsettled(ctx);
            }
        }
    }
}

impl<T: super::Interpolate> Tween<T> {
    pub(super) fn transition(&mut self, now: f64, timing: Transition) {
        let t = timing.progress(now - self.started);
        self.shown = if t >= 1.0 { self.to } else { T::lerp(self.from, self.to, t) };
    }
}
