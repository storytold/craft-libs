//! `MiddleAutoscroll`: the press, dead zone, mark and end of a middle-button autoscroll.

use super::{Autoscroll, MiddleAutoscrollFeel};
use crate::canvas::frame_step;
use crate::primitives::{Draw, PaintShape, StrokeWidth};
use crate::style::StyleColor;
use craft_behavior::CursorIcon;
use egui::{Pos2, Vec2, vec2};

/// The mark's art in points around its centre, drawn like an OS cursor bitmap, so these are data, not layout sizes:
/// the ring's radius, the dot's, and the up and down arrows' corners.
const RING: f32 = 13.0;
const DOT: f32 = 2.0;
const ARROWS: [[[f32; 2]; 3]; 2] = [[[-4.0, -6.0], [4.0, -6.0], [0.0, -10.0]], [[-4.0, 6.0], [4.0, 6.0], [0.0, 10.0]]];
const SIDE_ARROWS: [[[f32; 2]; 3]; 2] = [[[-6.0, 4.0], [-6.0, -4.0], [-10.0, 0.0]], [[6.0, -4.0], [6.0, 4.0], [10.0, 0.0]]];

/// Paints the autoscroll mark at `at`: a ring, a dot and vertical arrows, with side arrows when sideways scrolling is
/// available.
pub(crate) fn paint_mark(draw: &Draw<'_>, at: Pos2, fill: StyleColor, ink: StyleColor, sideways: bool) {
    let ring = PaintShape::Circle(at, RING);
    draw.fill(&ring, fill);
    draw.stroke(&ring, StrokeWidth::Thin, ink);
    draw.fill(&PaintShape::Circle(at, DOT), ink);
    let side_arrows = if sideways { SIDE_ARROWS.as_slice() } else { &[] };
    for arrow in ARROWS.iter().chain(side_arrows) {
        draw.fill(&PaintShape::Polygon(arrow.iter().map(|&[x, y]| at + vec2(x, y)).collect()), ink);
    }
}

/// A middle press's autoscroll: the press, the dead zone, the mark and the end. The speed is the canvas's one
/// autoscroll rule, `Autoscroll::step`.
///
/// The press starts it. A click leaves it running until the next press; a drag while the button is held scrolls the
/// same way, and letting go after a drag ends it.
///
/// It scrolls up and down by default. With sideways scrolling enabled, each axis has its own dead zone and speed.
#[derive(Clone, Debug, Default)]
pub(crate) struct MiddleAutoscroll {
    origin: Option<Pos2>,
    /// The press that started the run is still down.
    held: bool,
    /// The held press moved past the drag threshold.
    dragged: bool,
    /// A press ended the run: it and its release reach no tool and start nothing.
    swallow: bool,
    last: Option<f64>,
    /// Under [`MiddleAutoscrollFeel::Reader`], the stepped passes the held press rested past the dead zone.
    held_passes: u32,
}

impl MiddleAutoscroll {
    /// Pointer distance around the mark, in screen points, that does not scroll.
    pub(crate) const DEAD_ZONE: f32 = 15.0;
    /// Under [`MiddleAutoscrollFeel::Reader`], the held passes past the dead zone after which a release ends the run.
    const READER_HELD_PASSES: u32 = 2;
    /// Under [`MiddleAutoscrollFeel::Reader`], the power of the pointer's distance the speed grows with.
    const READER_EXPONENT: f32 = 2.2;
    /// Under [`MiddleAutoscrollFeel::Reader`], points per second per unit of the distance raised to the exponent.
    const READER_GAIN: f32 = 0.04;
    /// The farthest distance the reader's speed is computed from, so the power of a hostile pointer stays finite.
    const READER_MAX_DISTANCE: f32 = 1_000_000.0;

    /// Starts the autoscroll with the mark at `at`, the point of the press that is now held. A point that is not finite
    /// starts nothing.
    pub(crate) fn press(&mut self, at: Pos2) {
        if at.is_finite() {
            self.origin = Some(at);
            self.held = true;
            self.dragged = false;
            self.last = None;
            self.held_passes = 0;
        }
    }

    /// The held press moved past the drag threshold.
    pub(crate) fn drag(&mut self) {
        self.dragged |= self.held;
    }

    /// The press that started the run came up (or was cancelled): after a drag that ends the run, after a click the run
    /// goes on.
    ///
    /// Under [`MiddleAutoscrollFeel::Reader`] the drag threshold does not count: the release ends the run after the held
    /// press rested past the dead zone for two stepped passes, and keeps it after a shorter hold.
    pub(crate) fn release(&mut self, feel: MiddleAutoscrollFeel) {
        let ends = match feel {
            MiddleAutoscrollFeel::Reader => self.held && self.held_passes >= Self::READER_HELD_PASSES,
            _ => self.held && self.dragged,
        };
        self.held = false;
        self.dragged = false;
        if ends {
            self.end();
        }
    }

    /// Whether the press that started the run is still down.
    pub(crate) fn held(&self) -> bool {
        self.held
    }

    /// The view's step this pass for the pointer at `pointer`, `clock` being the pass clock in seconds: screen points
    /// toward the pointer, zero inside the dead zone, while stopped and in the first pass after the press. Later passes
    /// of one frame share the clock, so they step zero.
    ///
    /// Under [`MiddleAutoscrollFeel::Reader`] the speed on each axis uses the pointer's whole distance on that axis,
    /// raised to the power 2.2, times 0.04, in points per second. A held press resting past either enabled axis's
    /// dead zone counts its stepped passes for [`release`](Self::release).
    pub(crate) fn step(&mut self, pointer: Pos2, clock: f64, feel: MiddleAutoscrollFeel, sideways: bool) -> Vec2 {
        let Some(origin) = self.origin else { return Vec2::ZERO };
        let dt = self.last.map_or(0.0, |last| frame_step(clock - last));
        if clock.is_finite() {
            self.last = Some(clock);
        }
        let dx = if sideways { pointer.x - origin.x } else { 0.0 };
        let dy = pointer.y - origin.y;
        let past = vec2(Self::past(dx), Self::past(dy));
        match feel {
            MiddleAutoscrollFeel::Reader => {
                if past == Vec2::ZERO || dt <= 0.0 {
                    return Vec2::ZERO;
                }
                // A frame's later passes take no time: counting them would count one frame's hold twice.
                if self.held {
                    self.held_passes = self.held_passes.saturating_add(1);
                }
                let axis = |distance: f32, past: f32| {
                    if past == 0.0 {
                        return 0.0;
                    }
                    let speed = distance.abs().min(Self::READER_MAX_DISTANCE).powf(Self::READER_EXPONENT) * Self::READER_GAIN;
                    let step = distance.signum() * speed * dt as f32;
                    if step.is_finite() { step } else { 0.0 }
                };
                vec2(axis(dx, past.x), axis(dy, past.y))
            }
            _ => Autoscroll::step(past, dt as f32),
        }
    }

    /// One axis's offset beyond the dead zone.
    fn past(distance: f32) -> f32 {
        if !distance.is_finite() || distance.abs() <= Self::DEAD_ZONE {
            return 0.0;
        }
        distance - distance.signum() * Self::DEAD_ZONE
    }

    /// Ends the autoscroll.
    pub(crate) fn end(&mut self) {
        self.origin = None;
        self.held = false;
        self.dragged = false;
        self.last = None;
        self.held_passes = 0;
    }

    /// The press that ended the run is still down: it is the autoscroll's to its release, so a stopping click cannot
    /// also move the caret or start a selection.
    pub(crate) fn swallow_press(&mut self) {
        self.swallow = true;
    }

    /// Whether a press that ended the run is still down.
    pub(crate) fn swallowing(&self) -> bool {
        self.swallow
    }

    /// The swallowed press came up.
    pub(crate) fn stop_swallowing(&mut self) {
        self.swallow = false;
    }

    /// The mark's position while the autoscroll runs.
    pub(crate) fn mark(&self) -> Option<Pos2> {
        self.origin
    }

    /// The four-way cursor when sideways scrolling is available, otherwise the arrow toward the vertical scroll.
    pub(crate) fn cursor(&self, pointer: Pos2, sideways: bool) -> CursorIcon {
        if sideways {
            return CursorIcon::AllScroll;
        }
        let past = self.origin.map_or(0.0, |origin| Self::past(pointer.y - origin.y));
        if past < 0.0 {
            CursorIcon::ResizeNorth
        } else if past > 0.0 {
            CursorIcon::ResizeSouth
        } else {
            CursorIcon::ResizeVertical
        }
    }
}
