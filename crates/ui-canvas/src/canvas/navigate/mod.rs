//! Navigation over a canvas, as in Photoshop: the wheel, trackpad pinch, the page keys, a Hand drag's flick,
//! touchpad momentum and autoscroll during a tool drag. The user's choices are [`NavigationOptions`].
//!
//! Each piece is a pure rule over a [`CanvasView`]: the app (or the canvas's body) reads the pass's input from the
//! runtime, asks the rule for the new view and copies it back into its own view. Zooms go through
//! `craft_behavior::canvas::zoom` and clamp to the [`ZoomScheme`](craft_behavior::ZoomScheme). With Overscroll off
//! the caller clamps the result with the canvas's scroll limits.

pub(crate) mod autoscroll;
pub(crate) mod bar;
mod birds_eye;
mod keys;
mod options;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod turn;
mod wheel;

pub(crate) use autoscroll::{MiddleAutoscroll, paint_mark};
pub use bar::{NavigateBar, NavigateBarOutput};
pub use birds_eye::BirdsEyeView;
pub use keys::PageKey;
pub use options::{MiddleAutoscrollFeel, MiddleButton, MiddlePress, NavigationOptions, WheelScheme};
pub use turn::{TurnAxis, wheel_turn};
pub use wheel::{WheelAction, WheelInput, WheelNavigation};

use super::{CanvasScrollbars, CanvasSpace, ViewTarget, ViewTurn, clamped, frame_step};
use craft_behavior::geometry::crop::normalized_angle;
use craft_behavior::kurbo::{Point, Rect as DocRect, Size, Vec2 as DocVec};
use craft_behavior::{CanvasView, Wheel, WheelPhase, WheelUnit};
use egui::{Pos2, Rangef, Rect, Vec2};

/// Moves `view` by `delta` screen points (a Hand drag, a scroll): the document follows the pointer, in any rotation
/// or mirror.
pub fn pan(view: &mut CanvasView, delta: Vec2) {
    let d = view.unmap_vec(delta);
    if d.x.is_finite() && d.y.is_finite() {
        view.center -= d;
    }
}

/// Turns `view` by `degrees` clockwise on screen, keeping the document point under `at` where it is. A mirrored view's
/// angle changes the other way.
pub(crate) fn turn_about(view: &mut CanvasView, at: Pos2, degrees: f64) {
    let still = view.to_doc(at);
    view.rotation = normalized_angle(view.rotation + ViewTurn::screen_delta(degrees, view.flip_x));
    let moved = still - view.to_doc(at);
    if moved.x.is_finite() && moved.y.is_finite() {
        view.center += moved;
    }
}

/// `delta` screen points as the nearest whole number of device pixels at `pixels_per_point` device pixels a point, in
/// points. A pan by it moves the picture by whole device pixels, so a host that keeps the last frame can shift it
/// instead of drawing the whole frame again. `delta` is returned as it is when it or `pixels_per_point` is not finite,
/// or `pixels_per_point` is not above zero.
pub(crate) fn whole_device_pixels(delta: Vec2, pixels_per_point: f32) -> Vec2 {
    if !(delta.is_finite() && pixels_per_point.is_finite() && pixels_per_point > 0.0) {
        return delta;
    }
    Vec2::new((delta.x * pixels_per_point).round() / pixels_per_point, (delta.y * pixels_per_point).round() / pixels_per_point)
}

/// The part of a device pixel that whole-pixel pans ([`pan`](Self::pan)) have not moved yet. Each step moves the view
/// by whole device pixels and keeps the rest for the next step, so steps under half a pixel (a glide slowing down, an
/// eased wheel line, a trackpad) still add up. The rest is dropped when anything but the view's center changed since
/// the last step (a zoom, a turn, a resize) or the device pixels a point did, and along a screen axis the center moved
/// along since (a scroll limit, a view the app placed).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PanRest {
    /// Device pixels along the screen's axes, at most half a pixel each.
    owed: Vec2,
    /// The view the last step left, and the device pixels a point it ran at.
    after: Option<(CanvasView, f32)>,
}

impl PanRest {
    /// Moves `view` by `delta` screen points plus the rest the last step left, in whole device pixels at
    /// `pixels_per_point`, and keeps what is left of a pixel. Without a usable `pixels_per_point` the view moves by
    /// `delta` as it is. Returns the step taken, in points: zero while the rest is under half a pixel.
    pub(crate) fn pan(&mut self, view: &mut CanvasView, delta: Vec2, pixels_per_point: f32) -> Vec2 {
        let step = self.take(view, delta, pixels_per_point);
        pan(view, step);
        self.left(view, pixels_per_point);
        step
    }

    /// The whole-device-pixel step, in points, for `delta` screen points on `view` with the rest owed to it; keeps the
    /// new rest. Call [`left`](Self::left) with the view after the move.
    pub(crate) fn take(&mut self, view: &CanvasView, delta: Vec2, pixels_per_point: f32) -> Vec2 {
        if !(delta.is_finite() && pixels_per_point.is_finite() && pixels_per_point > 0.0) {
            *self = Self::default();
            return delta;
        }
        let owed = self.owed_on(view, pixels_per_point);
        let total = owed + delta * pixels_per_point;
        // Exactly half a pixel waits: rounding it away from zero would leave half a pixel the other way, and an axis
        // with no new input would step back and forth.
        let nearest = |t: f32| t.signum() * (t.abs() - 0.5).ceil().max(0.0);
        let whole = Vec2::new(nearest(total.x), nearest(total.y));
        self.owed = total - whole;
        self.after = None;
        whole / pixels_per_point
    }

    /// The rest still owed to `view` at `pixels_per_point`: none when anything but the center changed since the last
    /// step, and none along a screen axis the center moved along since (a scroll limit stopped that axis).
    fn owed_on(&self, view: &CanvasView, pixels_per_point: f32) -> Vec2 {
        let Some((after, at)) = self.after else { return Vec2::ZERO };
        let mut moved_only = after;
        moved_only.center = view.center;
        if at != pixels_per_point || moved_only != *view {
            return Vec2::ZERO;
        }
        let shift = after.map_vec(view.center - after.center) * pixels_per_point;
        let kept = |owed: f32, shift: f32| if shift.abs() < 1e-3 { owed } else { 0.0 };
        Vec2::new(kept(self.owed.x, shift.x), kept(self.owed.y, shift.y))
    }

    /// Records `view` as the view the last step left, at `pixels_per_point`.
    pub(crate) fn left(&mut self, view: &CanvasView, pixels_per_point: f32) {
        self.after = Some((*view, pixels_per_point));
    }
}

/// Flick panning: releasing a Hand drag (the selected Hand, the Space Hand or a middle-button drag) while the pointer
/// still moves keeps the view gliding that way, slowing to a stop. A click, a new drag or a key stops it
/// ([`stop`](Self::stop)). The Hand tool or the app keeps one per view.
///
/// The glide follows the reference application's, measured with its GPU canvas (photocraft#16007): the speed halves
/// about every 0.33 s, so the glide runs on for about the release speed times 0.48 s, and a release at 5000 points per
/// second stops after about 1.85 s. A pointer that rests before the release glides much less: after 0.1 s of rest
/// only a small part of the glide is left, after 0.3 s none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlickPan {
    /// Recent drag steps: time, pass interval, delta.
    samples: Vec<(f64, f32, Vec2)>,
    dragging: bool,
    /// The glide's speed in points per second, while gliding.
    velocity: Option<Vec2>,
    last: Option<f64>,
}

impl FlickPan {
    /// Pointer movement this long (seconds) before the last move sets the release velocity.
    const WINDOW: f64 = 0.08;
    /// A release this soon (seconds) after the last move counts as one while moving: the release comes a pass or two
    /// after the last move.
    const GRACE: f64 = 0.05;
    /// Time constant (seconds) with which a rest before the release takes speed out of the flick: the reference
    /// application kept about an eighth of the glide after a 0.1 s rest and none after 0.3 s.
    const STILL: f64 = 0.025;
    /// Drag steps kept for the release: the window and the longest rest that can still glide.
    const KEEP: f64 = 0.4;
    /// Time constant of the exponential friction (seconds): the speed halves about every 0.33 s, as in the reference
    /// application.
    const TAU: f32 = 0.48;
    /// A release slower than this (points per second) does not glide.
    const MIN_START: f32 = 150.0;
    /// The glide stops below this speed: a release at 5000 points per second stops after about 1.85 s, as in the
    /// reference application.
    const MIN_SPEED: f32 = 100.0;
    /// Fastest glide; a glitchy delta cannot fling the view away.
    const MAX_SPEED: f32 = 6000.0;

    /// The frame step since the previous pass; records `now`.
    fn tick(&mut self, now: f64) -> f32 {
        let dt = self.last.map_or(0.0, |last| frame_step(now - last));
        self.last = Some(now);
        dt as f32
    }

    /// One pass of a Hand drag at `now`: the pointer moved by `delta` screen points. Stops a glide.
    pub fn drag(&mut self, now: f64, delta: Vec2) {
        let dt = self.tick(now);
        self.velocity = None;
        self.dragging = true;
        if delta.is_finite() {
            self.samples.push((now, dt, delta));
        }
        self.samples.retain(|sample| now - sample.0 <= Self::KEEP);
    }

    /// The drag ended at `now`. With `enabled` (Enable Flick Panning) and a release still moving, a glide starts.
    pub fn release(&mut self, now: f64, enabled: bool) {
        if !self.dragging {
            return;
        }
        self.dragging = false;
        let v = self.release_velocity(now);
        self.samples.clear();
        self.velocity = (enabled && v.length() >= Self::MIN_START).then_some(v);
    }

    /// Pointer velocity over the `WINDOW` seconds up to the last move, less what a rest from that move to `now`
    /// takes out of it.
    fn release_velocity(&self, now: f64) -> Vec2 {
        let Some(&(moved_at, _, _)) = self.samples.iter().rev().find(|sample| sample.2 != Vec2::ZERO) else {
            return Vec2::ZERO;
        };
        let (mut moved, mut seconds) = (Vec2::ZERO, 0.0f32);
        for &(at, dt, delta) in &self.samples {
            if at <= moved_at && moved_at - at <= Self::WINDOW {
                moved += delta;
                seconds += dt;
            }
        }
        if seconds <= 1e-4 {
            return Vec2::ZERO;
        }
        let rest = (now - moved_at - Self::GRACE).max(0.0);
        let v = moved / seconds * (-rest / Self::STILL).exp() as f32;
        if !v.is_finite() {
            return Vec2::ZERO;
        }
        let speed = v.length();
        if speed > Self::MAX_SPEED { v * (Self::MAX_SPEED / speed) } else { v }
    }

    /// The distance the glide covers in the pass at `now` (the exact integral of the decaying speed), in screen
    /// points; `None` when nothing glides.
    pub fn advance(&mut self, now: f64) -> Option<Vec2> {
        let dt = self.tick(now);
        let v = self.velocity?;
        let decay = (-dt / Self::TAU).exp();
        let moved = v * (Self::TAU * (1.0 - decay));
        let next = v * decay;
        self.velocity = (next.is_finite() && next.length() >= Self::MIN_SPEED).then_some(next);
        moved.is_finite().then_some(moved)
    }

    /// Whether a glide runs: the app keeps passes coming while it does.
    pub fn gliding(&self) -> bool {
        self.velocity.is_some()
    }

    /// Ends the glide along the screen's x axis, its y axis or both: the view hit its limit there. What is left goes
    /// on, unless it is slower than a glide ends at.
    pub(crate) fn stop_axes(&mut self, x: bool, y: bool) {
        self.velocity =
            self.velocity.map(|v| Vec2::new(if x { 0.0 } else { v.x }, if y { 0.0 } else { v.y })).filter(|v| v.length() >= Self::MIN_SPEED);
    }

    /// Stops a glide and forgets the drag (the view hit a limit, a click, a key).
    pub fn stop(&mut self) {
        self.velocity = None;
        self.samples.clear();
        self.dragging = false;
    }
}

/// Touchpad momentum where the platform leaves it to the app (Wayland, which reports a lift as the end of the
/// scroll): a two-finger swipe keeps gliding after the fingers lift. A canvas runs one under Touchpad Glide
/// ([`NavigationOptions::touchpad_glide`]), which an app turns on only on a platform that sends no momentum of its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TouchpadGlide {
    samples: Vec<(f64, Vec2)>,
    /// The glide's speed in points per second, or zero.
    velocity: Vec2,
    /// When the glide last moved.
    at: f64,
}

impl TouchpadGlide {
    /// Seconds of the gesture the lift speed is measured over.
    const WINDOW: f64 = 0.1;
    /// The glide slows by `e` every this many seconds.
    const TAU: f32 = 0.35;
    /// Below this speed (points per second) a lift does not glide.
    const START_SPEED: f32 = 150.0;
    /// A glide stops below this speed.
    const STOP_SPEED: f32 = 10.0;
    /// Fastest glide, so a lift measured over a hiccup cannot throw the document to its end.
    const MAX_SPEED: f32 = 8000.0;
    /// A pass this long after the last one (the view was hidden, the app stalled) ends a glide.
    const STALE: f64 = 0.1;

    /// Stops a glide (the view hit a limit, a press, a key move, a zoom, a view command).
    pub(crate) fn stop(&mut self) {
        self.samples.clear();
        self.velocity = Vec2::ZERO;
    }

    /// Whether a glide runs: the canvas keeps passes coming while it does.
    pub(crate) fn gliding(&self) -> bool {
        self.velocity != Vec2::ZERO
    }

    fn push(&mut self, now: f64, delta: Vec2) {
        if !delta.is_finite() {
            return;
        }
        match self.samples.last_mut() {
            // Several events in one pass are one sample.
            Some((at, sum)) if *at == now => *sum += delta,
            _ => self.samples.push((now, delta)),
        }
        // A sample's delta covers the interval since its predecessor. Keep the start of the interval
        // that crosses the window boundary, even if a single frame took longer than the window.
        let expired = self.samples.partition_point(|(at, _)| now - at > Self::WINDOW);
        self.samples.drain(..expired.saturating_sub(1));
    }

    /// The finger's speed as it lifted at `now`, or zero when it should not glide.
    fn lift_velocity(&self, now: f64) -> Vec2 {
        let Some(&(first, _)) = self.samples.first() else { return Vec2::ZERO };
        let start = first.max(now - Self::WINDOW);
        if now <= start {
            return Vec2::ZERO;
        }
        // Average over the time up to lift, including time spent still. Count only the part of
        // each frame's motion inside the window, so a long frame is neither lost nor counted in full.
        let mut moved = Vec2::ZERO;
        for pair in self.samples.windows(2) {
            let (from, _) = pair[0];
            let (to, delta) = pair[1];
            if to > start && to > from {
                moved += delta * ((to - from.max(start)) / (to - from)) as f32;
            }
        }
        let v = moved / (now - start) as f32;
        if !v.is_finite() || v.length() < Self::START_SPEED {
            return Vec2::ZERO;
        }
        if v.length() > Self::MAX_SPEED { v * (Self::MAX_SPEED / v.length()) } else { v }
    }

    /// Reads the pass's wheel share at `now`; any wheel input stops a glide, a touchpad gesture's end may start one.
    /// `glide` is false where the view must not glide this pass (Touchpad Glide off, a zoom, a dialog).
    pub(crate) fn read(&mut self, wheel: &Wheel, now: f64, glide: bool) {
        self.velocity = Vec2::ZERO;
        // Zooming, a mouse wheel and sideways Shift scrolling never glide.
        if wheel.unit != WheelUnit::Point || wheel.mods.cmd || wheel.mods.ctrl || wheel.mods.shift || wheel.zoom != 1.0 {
            self.samples.clear();
            return;
        }
        match wheel.phase {
            WheelPhase::Start => {
                self.samples.clear();
                self.push(now, wheel.scroll);
            }
            WheelPhase::Move => self.push(now, wheel.scroll),
            WheelPhase::End => {
                if glide {
                    // This pass can contain the final moves and the zero-distance lift together.
                    if wheel.scroll != Vec2::ZERO {
                        self.push(now, wheel.scroll);
                    }
                    self.velocity = self.lift_velocity(now);
                    self.at = now;
                }
                self.samples.clear();
            }
            _ => self.samples.clear(),
        }
    }

    /// The scroll this pass at `now`, in points; zero once stopped, and zero in a later pass of the same frame, which
    /// reads the same `now`.
    pub(crate) fn step(&mut self, now: f64) -> Vec2 {
        if self.velocity == Vec2::ZERO {
            return Vec2::ZERO;
        }
        let dt = now - self.at;
        if !(0.0..=Self::STALE).contains(&dt) {
            self.stop();
            return Vec2::ZERO;
        }
        self.at = now;
        let decay = (-(dt as f32) / Self::TAU).exp();
        let moved = self.velocity * Self::TAU * (1.0 - decay);
        self.velocity *= decay;
        if self.velocity.length() < Self::STOP_SPEED {
            self.stop();
        }
        moved
    }

    /// Whether the view moved in the pass of the last [`step`](Self::step) that moved: a pass that left it where it
    /// was (the edge clamp) stops the glide.
    pub(crate) fn moved(&mut self, moved: bool) {
        if !moved {
            self.stop();
        }
    }
}

/// Autoscroll while a tool drag (marquee, lasso, brush, crop), or a hover of a tool that autoscrolls on hover (a
/// Polygonal Lasso's rubber band), runs in the band inside the canvas edge or past it: the view scrolls toward the
/// pointer, faster the further toward the edge, and stops at the image's edge (an image that fits is never scrolled
/// into empty pasteboard). The tool host reports each pass's step in
/// [`ToolHostResponse::scroll`](crate::canvas::ToolHostResponse); the app runs `Autoscroll::scroll(&mut view, step,
/// size)` and asks for the next pass while the view moves.
pub struct Autoscroll;

impl Autoscroll {
    /// The view for one pointer event outside the image area, before the tool reads the document below it.
    pub(crate) fn at_pointer(
        space: CanvasSpace,
        target: ViewTarget,
        navigation: &NavigationOptions,
        image_area: Rect,
        pointer: Pos2,
    ) -> Option<CanvasView> {
        let mut view = if space.easing() { space.view } else { space.target() };
        let scale = space.pixels_per_point;
        if target.is_unbounded() || !image_area.is_positive() || !pointer.is_finite() || !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let past = pointer - image_area.clamp(pointer);
        if past == Vec2::ZERO {
            return None;
        }
        let axis = |distance: f32| {
            if distance == 0.0 { 0.0 } else { distance.signum() * (distance.abs() * scale / 2.0).clamp(1.0, 32.0) / scale }
        };
        let step = Vec2::new(axis(past.x), axis(past.y));
        // The scroll bars have no pasteboard range for a turned view: stop at the image's edge, as the edge scroll does.
        if navigation.overscroll && view.rotation.abs() >= 1e-8 {
            return Self::scroll_in(&mut view, step, target.bounds()).map(|_| view);
        }
        let delta = view.unmap_vec(step);
        if !delta.x.is_finite() || !delta.y.is_finite() {
            return None;
        }
        let before = view.center;
        view.center += delta;
        if navigation.overscroll {
            CanvasScrollbars::clamp_overscroll(&mut view, DocRect::from_origin_size(Point::ZERO, target.document));
        } else {
            view = clamped(view, Some(target), navigation);
        }
        (view.center != before).then_some(view)
    }

    /// Slowest scroll, points per second.
    pub const MIN_SPEED: f32 = 120.0;
    /// Fastest scroll, points per second.
    pub const MAX_SPEED: f32 = 2400.0;
    /// Extra speed per point the pointer is past the edge.
    pub const GAIN: f32 = 12.0;

    /// The screen points to scroll over a pass step of `dt` seconds ([`frame_step`]) with the pointer `past` the edge:
    /// each axis toward the pointer, at [`MIN_SPEED`](Self::MIN_SPEED) plus [`GAIN`](Self::GAIN) per point past, up to
    /// [`MAX_SPEED`](Self::MAX_SPEED).
    pub(crate) fn step(past: Vec2, dt: f32) -> Vec2 {
        if !past.is_finite() || !dt.is_finite() || dt <= 0.0 {
            return Vec2::ZERO;
        }
        let axis = |d: f32| if d == 0.0 { 0.0 } else { d.signum() * (Self::MIN_SPEED + Self::GAIN * d.abs()).min(Self::MAX_SPEED) * dt };
        Vec2::new(axis(past.x), axis(past.y))
    }

    /// Moves `view` by `step` screen points, never past the image's on-screen bounds in the direction of travel (a
    /// view already past a limit is not pulled back). Returns the move in document units, or `None` when the view did
    /// not move.
    pub fn scroll(view: &mut CanvasView, step: Vec2, size: Size) -> Option<DocVec> {
        Self::scroll_in(view, step, DocRect::new(0.0, 0.0, size.width, size.height))
    }

    /// [`scroll`](Self::scroll) for a document that covers `document`, which may start anywhere.
    pub fn scroll_in(view: &mut CanvasView, step: Vec2, document: DocRect) -> Option<DocVec> {
        if !step.is_finite() || step == Vec2::ZERO || !view.zoom.is_finite() || view.zoom <= 0.0 {
            return None;
        }
        let image = document_bounds(view, document)?;
        let canvas = view.rect;
        // Screen axes are compared before unrotating: a document axis that fits before rotation may be clipped
        // afterwards, and a vertical screen drag stays vertical at any angle.
        let axis = |step: f32, lo: f32, hi: f32, v0: f32, v1: f32| {
            if hi - lo <= v1 - v0 {
                0.0
            } else if step > 0.0 {
                step.min((hi - v1).max(0.0))
            } else {
                step.max((lo - v0).min(0.0))
            }
        };
        let step = Vec2::new(
            axis(step.x, image.left(), image.right(), canvas.left(), canvas.right()),
            axis(step.y, image.top(), image.bottom(), canvas.top(), canvas.bottom()),
        );
        let d = view.unmap_vec(step);
        // What is left of the step counts in screen points, so a deep zoom, where a point covers very little of the
        // document, still scrolls.
        if !d.x.is_finite() || !d.y.is_finite() || (step.x.abs() <= 1e-3 && step.y.abs() <= 1e-3) {
            return None;
        }
        let from = view.center;
        let nearest = from + d;
        // Far from the origin the center rounds to numbers that are points apart on screen: where the nearest one draws
        // the image's edge inside the canvas, the first of the numbers before it that does not serves, or the center
        // stays; the other axis still moves.
        let xs = short_of(nearest.x, from.x);
        let ys = short_of(nearest.y, from.y);
        let mut rounded = xs.into_iter().flat_map(|x| ys.map(|y| Point::new(x, y)));
        // On a turned view one document axis moves both screen axes: neither goes against the step, or moves without one,
        // by more than the center's own spacing there.
        let spacing = |v: f64| v.abs().next_up() - v.abs();
        let grain = SLACK + view.map_vec(DocVec::new(spacing(from.x), spacing(from.y))).length();
        let along = |by: f32, step: f32| by * step > 0.0 || by.abs() <= grain;
        let center = rounded.find(|&center| {
            let by = view.map_vec(center - from);
            let mut next = *view;
            next.center = center;
            let Some(next) = document_bounds(&next, document) else { return false };
            along(by.x, step.x)
                && along(by.y, step.y)
                && keeps_edges(image.x_range(), next.x_range(), canvas.x_range())
                && keeps_edges(image.y_range(), next.y_range(), canvas.y_range())
        })?;
        // A step that rounds away has not moved the view.
        if center == from {
            return None;
        }
        view.center = center;
        Some(center - from)
    }
}

/// What the rounding of screen points may take from an autoscroll step, in points.
const SLACK: f32 = 0.1;

/// `to`, the three numbers before it on the way from `from`, and `from`. The view's own offset rounds as the center does,
/// so the drawn edge is off by up to about three of them.
fn short_of(to: f64, from: f64) -> [f64; 5] {
    let before = |v: f64| {
        if v > from {
            v.next_down()
        } else if v < from {
            v.next_up()
        } else {
            v
        }
    };
    let (one, two) = (before(to), before(before(to)));
    [to, one, two, before(two), from]
}

/// Whether an image that covered `before` along a screen axis and covers `after` still reaches each end of `canvas` that
/// it reached. An image that fits the canvas along the axis has no edge to keep.
fn keeps_edges(before: Rangef, after: Rangef, canvas: Rangef) -> bool {
    before.span() <= canvas.span()
        || ((before.min > canvas.min || after.min <= canvas.min + SLACK) && (before.max < canvas.max || after.max >= canvas.max - SLACK))
}

/// The document's bounds on screen as `view` draws it (the bounding box of the turned quad).
fn document_bounds(view: &CanvasView, document: DocRect) -> Option<Rect> {
    if !(document.width() > 0.0 && document.height() > 0.0) {
        return None;
    }
    let quad = view.quad(document);
    let bounds = quad.iter().skip(1).fold(Rect::from_min_max(quad[0], quad[0]), |r, &p| r.union(Rect::from_min_max(p, p)));
    (bounds.is_finite() && view.rect.is_finite()).then_some(bounds)
}

#[cfg(feature = "suite")]
pub(crate) mod trials {
    use super::TouchpadGlide;
    use crate::testing::trial;
    use egui::Vec2;

    /// One sample of a touchpad swipe upward, in points: the glide's input, not a size of anything drawn.
    const SWIPE: Vec2 = Vec2::new(0.0, -30.0);

    #[trial]
    fn stopping_a_touchpad_glide_clears_its_lift_samples() {
        let mut glide = TouchpadGlide::default();
        glide.push(0.0, SWIPE);
        glide.push(0.01, SWIPE);
        assert_ne!(glide.lift_velocity(0.02), Vec2::ZERO);
        glide.velocity = glide.lift_velocity(0.02);

        glide.stop();

        assert!(!glide.gliding());
        assert!(glide.samples.is_empty());
        glide.push(0.03, Vec2::new(0.0, -1.0));
        assert_eq!(glide.lift_velocity(0.04), Vec2::ZERO);
    }
}
