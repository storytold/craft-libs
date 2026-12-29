//! The motion of zooming: the ease of an animated zoom, the Zoom tool's held press and its drag.
//!
//! [`ZoomAnimation`] holds no clock. The `Canvas` that shows the animated view drives a 0 to 1 progress with
//! `Animate::anim` (so reduced motion and the motion table's duration apply) and asks the animation for the view to
//! draw. Each canvas runs one, under its id: its own zoom commands start it, and the tool host and the Navigator
//! start it through [`ease`].

use super::ViewZoom;
use super::frame_step;
use super::navigate::{PanRest, TouchpadGlide, WheelNavigation};
use crate::runtime::frame;
use crate::runtime::memory::{global, with_session};
use crate::runtime::motion::{MotionSpec, spec};
use craft_behavior::canvas::zoom;
use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_behavior::{CanvasView, ZoomScheme};
use egui::{Context, Id, Pos2, Rect, Vec2};
use std::ops::RangeInclusive;

/// One ease a tool asked for ([`ToolContext::ease_view`](super::ToolContext::ease_view)): no other ease on the same
/// canvas has the same token, so the tool tells its own ease from one that replaced it toward the same view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EaseToken(u64);

impl EaseToken {
    /// The token of the canvas's ease number `n`: the tool host counts the eases its tools asked for.
    pub(crate) fn numbered(n: u64) -> Self {
        EaseToken(n)
    }
}

/// How far the app's view may differ from the zoom anchor, in document units, before the anchor is dropped.
const ANCHOR_TOLERANCE: f64 = 0.01;

/// A zoom easing from the view drawn last pass to the app's new view.
///
/// The canvas calls [`begin`](Self::begin) when a zoom starts, feeds [`target`](Self::target) to
/// `Animate::anim("zoom", target, self.spec())` every pass and passes the answer to [`shown`](Self::shown), which
/// returns the view to draw. A new zoom while one runs starts from the view in between.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZoomAnimation {
    /// One more for every zoom begun: the value the progress runs toward.
    generation: u32,
    run: Option<Run>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Run {
    from: CanvasView,
    /// A document point and the screen point it stays at, for a zoom about the pointer.
    anchor: Option<(Point, Pos2)>,
    /// The progress when the run started.
    base: f32,
    /// The app's zoom and centre the ease heads for; `None` until the first pass after `begin`.
    goal: Option<(f64, Point)>,
    /// The view drawn last pass: where an ease restarts from.
    shown: CanvasView,
    /// The token of the tool's ease this is, if a tool asked for it.
    token: Option<EaseToken>,
    /// A zoom step (a Zoom tool click, Zoom In, Zoom Out, 100%): it runs on [`spec::ZOOM_STEP`], not [`spec::MOVE`].
    step: bool,
}

impl ZoomAnimation {
    /// The value the owner's progress animation runs toward: it grows by one for every zoom begun.
    pub fn target(&self) -> f32 {
        self.generation as f32
    }

    /// Starts easing from `from` (the view drawn last pass) toward whatever the app's view is on the next pass, with
    /// `anchor` (a document point and the screen point it stays at) for a zoom about the pointer. `progress` is the
    /// owner's current progress value. While a zoom runs, the new one starts from the view it drew last.
    pub fn begin(&mut self, from: &CanvasView, anchor: Option<(Point, Pos2)>, progress: f32) {
        let from = self.run.map_or(*from, |run| run.shown);
        self.generation = self.generation.wrapping_add(1);
        self.run = Some(Run { from, anchor, base: progress, goal: None, shown: from, token: None, step: false });
    }

    /// The view to draw this pass for the app's `target`, at the owner's `progress`. A target the anchor no longer
    /// fits (a clamp, a canvas resize, another camera command) drops the anchor: the target always wins.
    pub fn shown(&mut self, target: &CanvasView, progress: f32) -> CanvasView {
        let end = self.generation as f32;
        let Some(run) = self.run.as_mut() else { return *target };
        let goal = (target.zoom, target.center);
        if run.goal != Some(goal) {
            // The app's view moved while easing (or this is the first pass): ease on from what was drawn.
            if run.goal.is_some() {
                run.from = run.shown;
                run.base = progress;
            }
            run.goal = Some(goal);
        }
        if let Some((doc, screen)) = run.anchor {
            let at = target.to_doc(screen);
            if (at.x - doc.x).abs() > ANCHOR_TOLERANCE || (at.y - doc.y).abs() > ANCHOR_TOLERANCE {
                run.anchor = None;
            }
        }
        let span = end - run.base;
        let t = if span > 0.0 { f64::from(((progress - run.base) / span).clamp(0.0, 1.0)) } else { 1.0 };
        if t >= 1.0 {
            self.run = None;
            return *target;
        }
        let mut view = *target;
        view.zoom = run.from.zoom + (target.zoom - run.from.zoom) * t;
        view.center = run.from.center.lerp(target.center, t);
        if let Some((doc, screen)) = run.anchor
            && view.zoom.is_finite()
            && view.zoom > 0.0
        {
            view.center = doc - view.unmap_vec(screen - view.rect.center());
        }
        run.shown = view;
        view
    }

    /// Records the owner's constrained display view so input mapping and a restarted ease use what was drawn.
    pub(super) fn record_shown(&mut self, shown: Option<CanvasView>) {
        if let (Some(run), Some(shown)) = (self.run.as_mut(), shown) {
            run.shown = shown;
        }
    }

    /// Names the ease just begun with a tool's `token`.
    pub(crate) fn own(&mut self, token: Option<EaseToken>) {
        if let Some(run) = self.run.as_mut() {
            run.token = token;
        }
    }

    /// Marks the ease just begun as a zoom step, which speeds up and stops at its zoom, or as another ease.
    pub(crate) fn as_step(&mut self, step: bool) {
        if let Some(run) = self.run.as_mut() {
            run.step = step;
        }
    }

    /// The motion the owner's progress runs on: [`spec::ZOOM_STEP`] while a zoom step eases, else [`spec::MOVE`].
    pub fn spec(&self) -> MotionSpec {
        if self.run.is_some_and(|run| run.step) { spec::ZOOM_STEP } else { spec::MOVE }
    }

    /// While a tool's ease runs, its token.
    pub(crate) fn token(&self) -> Option<EaseToken> {
        self.run.and_then(|run| run.token)
    }

    /// Whether a zoom is easing.
    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    /// While a zoom eases, the view drawn last: the start of the ease until its first pass.
    pub fn drawn(&self) -> Option<CanvasView> {
        self.run.map(|run| run.shown)
    }

    /// Stops easing: the next [`shown`](Self::shown) is the target (a pan or a scroll took over).
    pub fn stop(&mut self) {
        self.run = None;
    }
}

/// What a view change asks of a canvas's zoom ease, from outside the canvas's own pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Steer {
    /// Ease from `from` (the view drawn when the change was asked for) to the canvas's next view, keeping the anchor;
    /// a zoom `step` speeds up and stops at its zoom.
    Ease { from: CanvasView, anchor: Option<(Point, Pos2)>, token: Option<EaseToken>, step: bool },
    /// The view jumped (a tool's pan): the ease stops at the next view.
    Stop,
}

/// What a canvas keeps under its id between passes: the gesture state of its view, never a view of its own.
#[derive(Clone, Debug, Default)]
pub(crate) struct ViewMotion {
    /// The part of a ladder-step wheel notch a trackpad has not finished.
    pub(crate) wheel: WheelNavigation,
    /// The canvas's one zoom ease.
    pub(crate) animation: ZoomAnimation,
    /// What the tool host or the Navigator asked of the ease since the canvas's last pass.
    pub(crate) steer: Option<Steer>,
    /// The touchpad's glide after the fingers lift.
    pub(crate) glide: TouchpadGlide,
    /// The middle button's autoscroll, with the pass clock of its last step: gesture state, as the ease is.
    pub(crate) autoscroll: super::navigate::MiddleAutoscroll,
    /// The frame of the autoscroll's last pass: an autoscroll whose canvas missed a frame (another tab showed) ends.
    pub(crate) scrolled_in: Option<u64>,
    /// The wheel zoom still owed under `NavigationOptions::eased_wheel_zoom`.
    pub(crate) wheel_zoom: WheelZoomEase,
    /// The captured middle drag's press time and last applied pointer position in screen space.
    pub(crate) middle_drag: Option<(f64, Pos2)>,
    /// The owned middle press over content: press-time hits, screen origin and drag slop.
    pub(crate) middle_content: Option<MiddleContent>,
    /// The part of a device pixel the canvas's own pans (the wheel and its ease, the touchpad glide, a middle-button
    /// pan, autoscroll, a reveal) have not moved yet.
    pub(crate) pan_rest: PanRest,
}

/// An owned middle press kept until release, even when the pointer leaves the canvas or its content moves.
#[derive(Clone, Debug)]
pub(crate) struct MiddleContent {
    pub(crate) origin: egui::Pos2,
    pub(crate) last_drag_pos: Option<Pos2>,
    pub(crate) hit_owners: Vec<egui::Id>,
}

/// A wheel zoom paid out over the passes after its notch (`NavigationOptions::eased_wheel_zoom`), as egui eases the
/// wheel: each pass pays the part of what is owed that reaches 90% in a tenth of a second, by the pass clock, so a
/// later pass of the same frame pays nothing, and the last sliver is paid whole.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct WheelZoomEase {
    /// The zoom still owed, as the natural log of its factor.
    owed: f64,
    /// The screen point the zoom keeps still: the pointer of the latest notch.
    anchor: Pos2,
    /// The pass clock of the last payment.
    paid_at: f64,
}

impl WheelZoomEase {
    /// The owed zoom paid whole: one point of egui's default wheel zoom speed.
    const SLIVER: f64 = 0.005;
    /// The longest time one payment counts, in seconds, as egui caps its wheel's frame time.
    const LONGEST_STEP: f64 = 0.1;

    /// Adds a notch's `factor` about `anchor` at the pass clock `now`, keeping the owed factor within `limits`.
    /// An ease that owed nothing starts one frame (`frame_dt` seconds) back, so the notch's own pass pays its first
    /// part, as egui's wheel does.
    pub(crate) fn feed(&mut self, factor: f64, anchor: Pos2, now: f64, frame_dt: f64, limits: RangeInclusive<f64>) {
        let log = factor.ln();
        if !log.is_finite() || log == 0.0 {
            return;
        }
        if self.owed == 0.0 {
            let back = if frame_dt.is_finite() { frame_dt.clamp(0.0, Self::LONGEST_STEP) } else { 0.0 };
            self.paid_at = now - back;
        }
        self.owed = (self.owed + log).min(limits.end().ln()).max(limits.start().ln());
        if !self.owed.is_finite() {
            self.owed = 0.0;
        }
        self.anchor = anchor;
    }

    /// This pass's payment at the clock `now`: the factor to zoom by and the point it keeps still, if any.
    pub(crate) fn step(&mut self, now: f64) -> Option<(f64, Pos2)> {
        if self.owed == 0.0 {
            return None;
        }
        let dt = if (now - self.paid_at).is_finite() { (now - self.paid_at).clamp(0.0, Self::LONGEST_STEP) } else { 0.0 };
        self.paid_at = now;
        let pay = if self.owed.abs() < Self::SLIVER { self.owed } else { self.owed * (1.0 - 0.1_f64.powf(dt / Self::LONGEST_STEP)) };
        if pay == 0.0 || !pay.is_finite() {
            return None;
        }
        self.owed -= pay;
        Some((pay.exp(), self.anchor))
    }

    /// Whether zoom is still owed.
    pub(crate) fn owes(&self) -> bool {
        self.owed != 0.0
    }

    /// Takes the full factor still owed, or 1 if none is owed.
    pub(crate) fn take_factor(&mut self) -> f64 {
        std::mem::take(&mut self.owed).exp()
    }

    /// Drops what is owed when `stop`.
    pub(crate) fn stop_if(&mut self, stop: bool) {
        if stop {
            self.owed = 0.0;
        }
    }
}

impl ViewMotion {
    fn id(canvas: Id) -> Id {
        global("craft-ui canvas view motion", canvas)
    }

    /// The motion of the canvas `canvas`, moved out of its slot for the canvas's pass.
    pub(crate) fn take(ctx: &Context, canvas: Id) -> Self {
        with_session(ctx, Self::id(canvas), std::mem::take::<ViewMotion>)
    }

    /// Puts the motion back after the canvas's pass, keeping a steer asked for during it.
    pub(crate) fn restore(self, ctx: &Context, canvas: Id) {
        with_session(ctx, Self::id(canvas), |slot: &mut ViewMotion| {
            let steer = slot.steer.take();
            *slot = self;
            slot.steer = steer.or(slot.steer);
        });
    }
}

/// While the zoom of the canvas `canvas` (its id, `CanvasOutput::response.id`) eases, the view on screen: the one its
/// ease drew in the canvas's latest pass. `None` while no zoom eases. For an app that maps through the canvas's view
/// outside the canvas's pass (its tool input before the canvas shows, a panel), so it lands where the picture is.
pub fn easing_view(ctx: &Context, canvas: Id) -> Option<CanvasView> {
    with_session(ctx, ViewMotion::id(canvas), |motion: &mut ViewMotion| motion.animation.drawn())
}

/// Whether a zoom of the canvas `canvas` eases from its next pass on: this pass still drew the view before it.
pub(crate) fn ease_waits(ctx: &Context, canvas: Id) -> bool {
    with_session(ctx, ViewMotion::id(canvas), |motion: &mut ViewMotion| matches!(motion.steer, Some(Steer::Ease { .. })))
}

/// Moves the canvas `to`, which shows the view of the canvas `from` in a rect `by` away, as `from` moves: an ease that
/// waits on `from` waits on `to` too, and one that ended or never ran on `from` ends on `to`.
pub(crate) fn share_ease(ctx: &Context, from: Id, to: Id, by: Vec2) {
    let (waiting, running) = with_session(ctx, ViewMotion::id(from), |motion: &mut ViewMotion| (motion.steer, motion.animation.running()));
    match waiting {
        Some(Steer::Ease { from, anchor, step, .. }) => {
            let anchor = anchor.map(|(doc, screen)| (doc, screen + by));
            steer(ctx, to, Steer::Ease { from, anchor, token: None, step });
        }
        None if running => {}
        _ if ease_waits(ctx, to) || easing_view(ctx, to).is_some() => steer(ctx, to, Steer::Stop),
        _ => {}
    }
}

/// Asks the canvas `canvas` (its id, `CanvasOutput::response.id`) to ease its next view or to stop easing: the
/// tool host for a tool's view, the Navigator for a preview zoom. The canvas applies it in its next pass.
pub(crate) fn steer(ctx: &Context, canvas: Id, steer: Steer) {
    with_session(ctx, ViewMotion::id(canvas), |slot: &mut ViewMotion| slot.steer = Some(steer));
    frame::request_repaint(ctx);
}

/// The Zoom tool's press held still: past [`DELAY`](Self::DELAY) it zooms in continuously about the press point (out
/// with Alt) until the button comes up, along the reference application's hold curve: barely at first, visibly from
/// about half a second, faster as the hold goes on, in wall time at any frame rate. The release is then no click
/// step. The tool drops a hold that has not started zooming when the press turns into a drag. Only with Animated
/// Zoom on; off, a hold is a click.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoldZoom {
    anchor: Pos2,
    doc: Point,
    pressed_at: f64,
    last: Option<f64>,
}

/// The hold curve, measured from 100 % in the reference application: (seconds since the press, doublings since the
/// press, doublings per second there), from [`HoldZoom::DELAY`] on. Between the points a monotone cubic (slopes by
/// Fritsch-Butland, level at the start); past the last point the zoom goes on at the last point's rate.
const HOLD_CURVE: [(f64, f64, f64); 6] =
    [(HoldZoom::DELAY, 0.0, 0.0), (0.6, 0.0841, 0.4010), (1.0, 0.3885, 0.9691), (1.5, 1.0752, 1.5384), (2.0, 1.9494, 1.3354), (3.0, 2.9804, 1.0310)];

/// The doublings (halvings zooming out) of a press held `held` seconds.
fn hold_doublings(held: f64) -> f64 {
    let (start, _, _) = HOLD_CURVE[0];
    let (end, at_end, rate_at_end) = HOLD_CURVE[HOLD_CURVE.len() - 1];
    if !held.is_finite() || held <= start {
        return 0.0;
    }
    if held >= end {
        return at_end + rate_at_end * (held - end);
    }
    let segment = HOLD_CURVE.windows(2).find(|pair| held <= pair[1].0);
    let Some(&[(x0, y0, m0), (x1, y1, m1)]) = segment else { return at_end };
    let h = x1 - x0;
    let t = (held - x0) / h;
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * t3 - 3.0 * t2 + 1.0) * y0 + (t3 - 2.0 * t2 + t) * h * m0 + (3.0 * t2 - 2.0 * t3) * y1 + (t3 - t2) * h * m1
}

impl HoldZoom {
    /// Seconds a press is held still before it zooms: a release before it is a click step.
    pub const DELAY: f64 = 0.3;

    /// A press at `screen` over document point `doc` at `time`.
    pub fn press(screen: Pos2, doc: Point, time: f64) -> Self {
        Self { anchor: screen, doc, pressed_at: time, last: None }
    }

    /// Advances the hold for the pass at `time`: once past the delay, zooms `view` about the press point (out when
    /// `out`). Returns `true` while the hold zooms, so the tool skips its scrub and its click step.
    pub fn advance(&mut self, view: &mut CanvasView, time: f64, out: bool, size: Size, pixels_per_point: f32, scheme: &ZoomScheme) -> bool {
        if self.last.is_none() {
            let begin = self.pressed_at + Self::DELAY;
            if time < begin {
                return false;
            }
            self.last = Some(begin);
        }
        // The curve runs on wall time; a stalled pass zooms only its capped step, then the curve goes on where it is.
        let dt = frame_step(time - self.last.unwrap_or(time));
        let current = zoom::device(view, pixels_per_point);
        let next = Self::zoom_after(current, time - self.pressed_at, dt, out, size, scheme);
        // At a limit the view stays as it is.
        if (next / current - 1.0).abs() > 1e-12 {
            zoom::anchor(view, self.anchor, self.doc, next, pixels_per_point);
        }
        self.last = Some(time);
        true
    }

    /// Whether the hold has started zooming (the release is then no click step).
    pub fn zooming(&self) -> bool {
        self.last.is_some()
    }

    /// Whether the press still waits out the delay and may start zooming at `time`.
    pub fn waiting(&self, time: f64) -> bool {
        self.last.is_none() && time < self.pressed_at + Self::DELAY
    }

    /// The zoom at `zoom` after a frame step of `dt` seconds that ends `held` seconds into the hold, within the
    /// document's range. A non-finite or negative `dt` changes nothing, and `dt` is capped at
    /// [`FRAME_STEP_MAX`](super::FRAME_STEP_MAX).
    pub fn zoom_after(zoom: f64, held: f64, dt: f64, out: bool, size: Size, scheme: &ZoomScheme) -> f64 {
        let dt = frame_step(dt);
        let step = hold_doublings(held) - hold_doublings(held - dt);
        let doublings = if out { -step } else { step };
        scheme.clamp(zoom * doublings.exp2(), size)
    }
}

/// A Zoom tool drag. With Scrubby Zoom on (Photoshop's default) the drag zooms continuously, right in and left out,
/// [`DOUBLING`](Self::DOUBLING) points per doubling, about the press point. The scrub starts at the first move
/// [`START`](Self::START) points from the press on either axis; that move zooms nothing and later moves count from its
/// horizontal offset. At a zoom limit it counts on from the limit, and [`snap`](Self::snap) puts it on the nearest
/// rung. Off, it draws a rectangle, which Space moves as a marquee ([`shift`](Self::shift)), and the release zooms to
/// fit it (Alt: out, so the view steps one rung out about the press point). Whether a press is a drag or a click is the
/// host's call (`drag` reached the tool or not) and, for a scrub, [`starts`](Self::starts).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomDrag {
    anchor: Pos2,
    doc: Point,
    zoom0: f64,
    /// The horizontal offset of the move that started the scrub; `None` until a move reaches [`START`](Self::START).
    scrub_start: Option<f32>,
    scrub_limit: Option<(f32, f64)>,
    left_first_scrub_limit: bool,
    corner: Option<Pos2>,
    /// The view the rectangle was last placed on.
    placed: CanvasView,
    fill: bool,
}

impl ZoomDrag {
    /// Horizontal drag in screen points that doubles (or halves) the zoom.
    pub const DOUBLING: f32 = 50.0;

    /// How far from the press, in screen points on either axis, a move must reach to start a scrub. Moves short of it
    /// leave the zoom, so the press is still a click or a press-and-hold zoom.
    pub const START: f32 = 12.0;

    /// A drag pressed at `screen` on `view`. `scrubby` is the Zoom tool's Scrubby Zoom option.
    pub fn begin(view: &CanvasView, screen: Pos2, scrubby: bool, pixels_per_point: f32) -> Self {
        Self {
            anchor: screen,
            doc: view.to_doc(screen),
            zoom0: zoom::device(view, pixels_per_point),
            scrub_start: None,
            scrub_limit: None,
            left_first_scrub_limit: false,
            corner: (!scrubby).then_some(screen),
            placed: *view,
            fill: false,
        }
    }

    /// The pointer moved to `pointer`: a scrub zooms `view` about the press point; a rectangle moves its corner (the
    /// view is unchanged). On a view that moved since the last call (the edge scroll) the rectangle's other corner stays
    /// on its document point, so the rectangle grows.
    pub fn drag(&mut self, view: &mut CanvasView, pointer: Pos2, size: Size, pixels_per_point: f32, scheme: &ZoomScheme) {
        self.follow(view);
        match self.corner.as_mut() {
            Some(corner) => *corner = pointer,
            None => {
                if !self.starts(pointer) {
                    return;
                }
                // The move that starts the scrub zooms nothing, also from a zoom outside the document's range.
                let Some(start) = self.scrub_start else {
                    self.scrub_start = Some(pointer.x - self.anchor.x);
                    return;
                };
                // From the start the scrub counts the offset past it; from a limit it counts on from the limit.
                let next = match self.scrub_limit {
                    Some((origin_x, limit)) => scheme.clamp(limit * Self::doublings(pointer.x - origin_x).exp2(), size),
                    None => Self::scrub_zoom(self.zoom0, pointer.x - self.anchor.x - start, size, scheme),
                };
                if !self.left_first_scrub_limit && pointer.x.is_finite() {
                    match self.scrub_limit {
                        // Follow the pointer while it stays at the first limit. The zoom anchor stays fixed.
                        Some((_, limit)) if next == limit => self.scrub_limit = Some((pointer.x, limit)),
                        Some(_) => self.left_first_scrub_limit = true,
                        None if next == scheme.min(size) || next == scheme.max_device() => {
                            self.scrub_limit = Some((pointer.x, next));
                        }
                        None => {}
                    }
                }
                if (next / zoom::device(view, pixels_per_point) - 1.0).abs() > 1e-12 {
                    zoom::anchor(view, self.anchor, self.doc, next, pixels_per_point);
                }
            }
        }
    }

    /// Moves a rectangle by `by` on `view`, keeping its size, as Space held during the drag moves a marquee. A rectangle
    /// with no size yet stays at the press point, so the drag sizes it; a scrub has no rectangle to move. On a view that
    /// moved since the last call the rectangle keeps its place on screen, also with no `by`.
    pub fn shift(&mut self, view: &CanvasView, by: Vec2) {
        if self.sized() {
            self.anchor += by;
            self.doc = view.to_doc(self.anchor);
            self.placed = *view;
        }
    }

    /// Whether the rectangle's corner has left the press point.
    fn sized(&self) -> bool {
        self.corner.is_some_and(|corner| corner != self.anchor)
    }

    /// Brings a rectangle to `view`, which may have moved under it: the corner under the press stays on its document
    /// point. A rectangle with no size yet stays under the pointer.
    fn follow(&mut self, view: &CanvasView) {
        if self.corner.is_none() || *view == self.placed {
            return;
        }
        if self.sized() {
            self.anchor = view.to_screen(self.doc);
        } else {
            self.doc = view.to_doc(self.anchor);
        }
        self.placed = *view;
    }

    /// Whether the release fills the view with the rectangle instead of fitting it (Shift held at the release): its
    /// shorter side, not its longer one, meets the view's edges and the rest of it is cut off. Only a rectangle that lies
    /// on the document fills; one that runs onto the pasteboard still fits, and `out` at the release wins.
    pub fn fill(&mut self, fill: bool) {
        self.fill = fill;
    }

    /// The button came up: a rectangle zooms `view` to fit it (or to fill the view, see [`fill`](Self::fill)), or with
    /// `out` steps the zoom out about the press point; a scrub has nothing left to do. A rectangle narrower or shorter than `least` points is too small to zoom to:
    /// the view stays.
    pub fn release(self, view: &mut CanvasView, out: bool, size: Size, pixels_per_point: f32, least: f32, scheme: &ZoomScheme) {
        self.release_in(view, out, DocRect::new(0.0, 0.0, size.width, size.height), pixels_per_point, least, scheme);
    }

    /// [`release`](Self::release) for a document that covers `document`, which may start anywhere.
    pub fn release_in(self, view: &mut CanvasView, out: bool, document: DocRect, pixels_per_point: f32, least: f32, scheme: &ZoomScheme) {
        let size = document.size();
        let Some(rect) = self.sized_rect(least) else { return };
        let current = zoom::device(view, pixels_per_point);
        if out {
            let next = scheme.step(current, -1, size);
            zoom::anchor(view, self.anchor, self.doc, next, pixels_per_point);
            return;
        }
        // The ratio of two screen lengths scales the zoom in any unit.
        let (across, down) = (view.rect.width() / rect.width(), view.rect.height() / rect.height());
        let k = f64::from(if self.fills(view, rect, document) { across.max(down) } else { across.min(down) });
        let next = scheme.clamp(current * k, size);
        let target = view.to_doc(rect.center());
        let middle = view.rect.center();
        zoom::anchor(view, middle, target, next, pixels_per_point);
    }

    /// The rectangle, unless it is narrower or shorter than `least` points or there is none.
    fn sized_rect(&self, least: f32) -> Option<Rect> {
        self.rect().filter(|rect| rect.width() >= least && rect.height() >= least && rect.width() > 0.0 && rect.height() > 0.0)
    }

    /// Whether the release fills `view` with `rect`: asked for ([`fill`](Self::fill)) and `rect` lies on the document.
    fn fills(&self, view: &CanvasView, rect: Rect, document: DocRect) -> bool {
        self.fill
            && [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()].into_iter().all(|at| {
                let at = view.to_doc(at);
                (document.x0..=document.x1).contains(&at.x) && (document.y0..=document.y1).contains(&at.y)
            })
    }

    /// What [`release_in`](Self::release_in) does to `view`, the view before it: a step for `out`, else the part of the
    /// document the rectangle frames. `None` for a scrub and for a rectangle too small to zoom to.
    pub(super) fn released(&self, view: &CanvasView, out: bool, document: DocRect, least: f32) -> Option<ViewZoom> {
        let rect = self.sized_rect(least)?;
        if out {
            return Some(ViewZoom::Step { out: true });
        }
        // Each screen side through the view's inverse mapping, so the pixel aspect, the turn and the flip count.
        let side = |along: Vec2| view.unmap_vec(along).hypot();
        let size = Size::new(side(Vec2::new(rect.width(), 0.0)), side(Vec2::new(0.0, rect.height())));
        Some(ViewZoom::Rectangle { center: view.to_doc(rect.center()), size, fill: self.fills(view, rect, document) })
    }

    /// Whether this is a scrub that has begun to zoom.
    pub(super) fn scrubbing(&self) -> bool {
        self.scrub_start.is_some()
    }

    /// Shift at the release of a scrub: the zoom goes to the nearest Zoom In / Zoom Out rung within the document's
    /// range (nearest by ratio), about the press point. A rectangle, or a zoom with no rung in range, is left as it is.
    pub fn snap(&self, view: &mut CanvasView, size: Size, pixels_per_point: f32, scheme: &ZoomScheme) {
        if self.corner.is_some() {
            return;
        }
        let current = zoom::device(view, pixels_per_point);
        if !(current.is_finite() && current > 0.0) {
            return;
        }
        let range = scheme.min(size)..=scheme.max_device();
        let distance = |rung: f64| (rung / current).ln().abs();
        let nearest = scheme
            .rungs
            .iter()
            .map(|rung| rung * scheme.hundred)
            .filter(|rung| range.contains(rung))
            .min_by(|a, b| distance(*a).total_cmp(&distance(*b)));
        if let Some(next) = nearest.filter(|next| (next / current - 1.0).abs() > 1e-12) {
            zoom::anchor(view, self.anchor, self.doc, next, pixels_per_point);
        }
    }

    /// Whether the pointer at `pointer` has made this a drag: a rectangle at any move the host passes on, a scrub once a
    /// move has reached [`START`](Self::START) points from the press on either axis (the larger of the two offsets).
    pub fn starts(&self, pointer: Pos2) -> bool {
        if self.corner.is_some() || self.scrub_start.is_some() {
            return true;
        }
        let offset = (pointer - self.anchor).abs();
        offset.is_finite() && offset.x.max(offset.y) >= Self::START
    }

    /// The zoom rectangle on screen while it is drawn (Scrubby Zoom off).
    pub fn rect(&self) -> Option<Rect> {
        self.corner.map(|corner| Rect::from_two_pos(self.anchor, corner))
    }

    /// The scrubby zoom for a horizontal drag of `dx` points past the scrub's start from a press at `zoom0`, within the
    /// document's range: one doubling per [`DOUBLING`](Self::DOUBLING).
    pub fn scrub_zoom(zoom0: f64, dx: f32, size: Size, scheme: &ZoomScheme) -> f64 {
        scheme.clamp(zoom0 * Self::doublings(dx).exp2(), size)
    }

    /// The doublings in `dx` points at the plain rate. 40 doublings already span far more than the zoom range; the bound
    /// keeps the power finite.
    fn doublings(dx: f32) -> f64 {
        if dx.is_finite() { f64::from(dx / Self::DOUBLING).clamp(-40.0, 40.0) } else { 0.0 }
    }
}
