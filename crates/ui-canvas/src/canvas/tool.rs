//! `CanvasTool` (8.3): the tool a canvas hands its background presses to, with what a call reads.
//!
//! A tool holds its own state between passes and reads nothing from `egui`. [`ToolHost`](super::ToolHost) maps the
//! canvas's press, hover and keys to the trait's calls; pointer positions are screen points, and the tool maps
//! them to document units with the canvas's view ([`ToolContext::space`]), so it holds no copy of the view.

use super::{CanvasSpace, EaseToken, MARCH_SECONDS, MARCH_TICK, NavigationOptions, Snap, ToolPath, ViewCommands, ViewTarget, march_shift};
use crate::canvas_controls::Measure;
use crate::contract::{DragPreview, Pattern, PatternKind, PatternProbe, Politeness, Tooltip, style_of};
use crate::primitives::{ContentPainterCx, Draw};
use crate::runtime::Waker;
use crate::runtime::env::{Direction, Env, Label, MotionPolicy, PointSize, UnitWords, Units, WordSet, Words};
use crate::runtime::keys::HeldKeys;
use crate::runtime::motion::loop_phase;
use crate::style::StyleCx;
use craft_behavior::geometry::{SnapKinds, SnapLine};
use craft_behavior::kurbo::{self, Point};
use craft_behavior::{Axis, CancelReason, CanvasView, Cursor, CursorIcon, GestureId, PointerButton, PointerKind, PointerSample};
use craft_i18n::{Digits, Format, Region};
use craft_keymap::{Chord, Key, Mods};
use egui::{Pos2, Rect, Vec2};
use std::any::Any;
use std::sync::{Arc, OnceLock};

/// A pointer sample delivered to a tool, in screen points, with the pen's reading. A mouse reports pressure 1, no
/// tilt and no eraser.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ToolPointer {
    /// The pointer on screen.
    pub pos: Pos2,
    /// The modifiers held when the sample was taken.
    pub mods: Mods,
    /// Pressure, tilt, rotation and the eraser end.
    pub sample: PointerSample,
    /// The button the gesture runs with; the primary for a hover.
    pub button: PointerButton,
    /// How many presses make up the click run the gesture began with: 1 for a lone press, 2 for a double press.
    /// 0 for a sample with no press (a hover).
    pub clicks: u32,
    /// The time of the sample, in seconds: the pass that took it. A press carries the time the button went down,
    /// and a drag or release sample the time of the pass it arrived in.
    pub time: f64,
    /// Mouse, pen or touch, from the pass's pointer frame.
    pub kind: PointerKind,
    /// The platform's verified device kind; unknown when the input route cannot distinguish it.
    /// Unlike `kind`, this never infers a mouse from absent tablet data.
    pub verified_kind: Option<PointerKind>,
}

impl ToolPointer {
    /// A mouse sample of `button` at `pos` and `time`, with no modifiers and no press.
    pub const fn new(pos: Pos2, button: PointerButton, time: f64) -> Self {
        ToolPointer { pos, mods: Mods::NONE, sample: PointerSample::new(1.0), button, clicks: 0, time, kind: PointerKind::Mouse, verified_kind: None }
    }

    /// The modifiers held.
    #[must_use]
    pub const fn mods(mut self, mods: Mods) -> Self {
        self.mods = mods;
        self
    }

    /// The pen's reading.
    #[must_use]
    pub const fn sample(mut self, sample: PointerSample) -> Self {
        self.sample = sample;
        self
    }

    /// The device kind of the sample.
    #[must_use]
    pub const fn kind(mut self, kind: PointerKind) -> Self {
        self.kind = kind;
        self
    }

    /// Sets a device kind explicitly established by the input route, or leaves it unknown.
    #[must_use]
    pub const fn verified_kind(mut self, kind: Option<PointerKind>) -> Self {
        self.verified_kind = kind;
        self
    }

    /// The length of the click run.
    #[must_use]
    pub const fn clicks(mut self, clicks: u32) -> Self {
        self.clicks = clicks;
        self
    }
}

/// What a tool does with a press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolAction {
    /// The tool owns the gesture: it gets the drags and the release.
    Claimed,
    /// A click the tool handled whole (a Zoom step, an eyedropper sample): no drag follows.
    Done,
    /// The press is not the tool's: the host drops the whole press.
    Ignored,
}

/// A key the host passes to the tool while the canvas has the keyboard and no text part keeps it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ToolKey {
    /// An arrow key: a unit direction on screen (not mirrored in a right-to-left interface), the modifiers and the
    /// keys held with it.
    #[non_exhaustive]
    Nudge {
        /// The direction.
        direction: Vec2,
        /// The modifiers held.
        mods: Mods,
        /// The keys down when the arrow went down, the arrow not among them ([`Intents::nudge_held`]): a key held
        /// with the arrow (Backtick, to move only a fill's pattern), read in the order of the frame's events, where
        /// [`ToolContext::held`] is the state after them.
        ///
        /// [`Intents::nudge_held`]: crate::runtime::keys::Intents::nudge_held
        held: Vec<Key>,
    },
    /// Delete (`forward`) or Backspace, while the tool claims the deletes ([`ToolClaims::deletes`]).
    #[non_exhaustive]
    Delete {
        /// Delete toward the reading end.
        forward: bool,
    },
    /// Enter, with Alt or Shift held or not ([`ToolContext::mods`] says which).
    Submit,
    /// Escape with no gesture running.
    Cancel,
    /// A key press the tool kept with [`ToolClaims::keyboard`]: every key without Ctrl or Cmd, so the app's chords
    /// still run, but Enter, Escape, Delete and Backspace, which arrive as `Submit`, `Cancel` and `Delete`. Under a
    /// host with a momentary set ([`ToolHost::momentary`](super::ToolHost::momentary)) Space, with or without Shift,
    /// is also left out between presses: it stays the momentary Hand's, and arrives as `Kept` only while the tool's
    /// own press is down. It carries no release; [`ToolContext::held`] says whether the key is still down.
    Kept(Chord),
    /// Alt (Option) pressed and let go with nothing between, while the tool claims it ([`ToolClaims::alt_tap`]).
    AltTap,
}

impl ToolKey {
    /// An arrow key: a unit direction on screen and the modifiers held, with no other key held; what the host passes
    /// for an arrow, built by a test of a tool.
    pub fn nudge(direction: Vec2, mods: Mods) -> Self {
        ToolKey::Nudge { direction, mods, held: Vec::new() }
    }

    /// Delete (`forward`) or Backspace.
    pub fn delete(forward: bool) -> Self {
        ToolKey::Delete { forward }
    }
}

/// How a view change eases to its target instead of jumping, as a zoom click does under Animated Zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ViewEase {
    /// A document point and the screen point it stays at while the change eases, for a zoom about the pointer.
    pub anchor: Option<(Point, Pos2)>,
    /// The ease's own token: [`CanvasSpace::ease_token`](super::CanvasSpace::ease_token) names it while it runs.
    pub token: EaseToken,
}

/// What a tool is to assistive technology this pass: one graphics object over the tool's drawing, with a child for
/// each anchor. The host emits it through the canvas's access path in [`ToolHost::run`](super::ToolHost::run), as
/// a hover-only node that is not a Tab stop. The texts are the tool's words in the app's language, with the live
/// size in the units of the document ([`ToolContext::units`]) as the value: `Rectangle` valued `120 x 80 px` while a
/// rectangle is dragged.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ToolAccess {
    /// The object's name.
    pub name: String,
    /// What the object is or does, beyond its name.
    pub description: Option<String>,
    /// The object's current value, such as the live size a drag reads out (`120 x 80 px`).
    pub value: Option<String>,
    /// The drawing's bounds in document units. `None` gives a node of no size at the canvas centre.
    pub bounds: Option<craft_behavior::kurbo::Rect>,
    /// The points of the drawing the user can grab or reach, in reading order.
    pub anchors: Vec<ToolAnchor>,
}

impl ToolAccess {
    /// An object named `name`, with no description, value, bounds or anchors.
    pub fn new(name: impl Into<String>) -> Self {
        ToolAccess { name: name.into(), description: None, value: None, bounds: None, anchors: Vec::new() }
    }

    /// The object's description.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The object's current value.
    #[must_use]
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// The drawing's bounds in document units.
    #[must_use]
    pub fn bounds(mut self, bounds: craft_behavior::kurbo::Rect) -> Self {
        self.bounds = Some(bounds);
        self
    }

    /// Adds an anchor after those already given.
    #[must_use]
    pub fn anchor(mut self, anchor: ToolAnchor) -> Self {
        self.anchors.push(anchor);
        self
    }
}

/// A point of a tool's drawing for assistive technology (a pen's anchor point, a crop corner).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ToolAnchor {
    /// The anchor's name.
    pub name: String,
    /// Where it lies, in document units.
    pub at: Point,
    /// What the anchor adds to its name, such as its coordinates.
    pub description: Option<String>,
}

impl ToolAnchor {
    /// An anchor named `name` at `at`.
    pub fn new(name: impl Into<String>, at: Point) -> Self {
        ToolAnchor { name: name.into(), at, description: None }
    }

    /// The anchor's description.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// What a tool asked the host for in a call; the host applies it after the call.
#[derive(Clone, Debug, Default)]
pub(crate) struct ToolRequests {
    /// URLs in call order, consumed by the host in the pass that receives their input.
    pub(crate) urls: Vec<String>,
    pub(crate) readout: Option<Vec<(Label, String)>>,
    pub(crate) repaint: bool,
    pub(crate) view: Option<CanvasView>,
    pub(crate) ease: Option<ViewEase>,
    pub(crate) snapped: Vec<SnapLine>,
    pub(crate) measures: Vec<Measure>,
    pub(crate) autoscroll_at: Option<Pos2>,
    /// The pan's scroll-all-windows choice, from [`ToolContext::pan_view`].
    pub(crate) pan: Option<bool>,
    /// An absolute angle produced by a Rotate View drag, from [`ToolContext::rotate_view`].
    pub(crate) rotation: Option<f64>,
    /// A valid discrete Zoom click, including a source view that is already at its limit.
    pub(crate) zoom_step: Option<super::ViewZoomStep>,
    /// What a Zoom tool press did to the view, from [`ToolContext::zoomed`].
    pub(crate) zoom: Option<super::ViewZoom>,
    /// Rows the Show Transformation Values gate never silences, from [`ToolContext::hud`] or [`ToolContext::hud_at`].
    pub(crate) hud: Option<HudRequest>,
    /// The content a tool handed to a drag session, from [`ToolContext::start_drag`].
    pub(crate) drag: Option<DragRequest>,
    /// The pointer tip, from [`ToolContext::tip`].
    pub(crate) tip: Option<Tooltip>,
    /// Announcements in call order, from [`ToolContext::announce`].
    pub(crate) announce: Vec<(String, Politeness)>,
}

/// A drag session a tool asked for: the payload, the extra content some targets read, and the ghost.
#[derive(Clone, Debug)]
pub(crate) struct DragRequest {
    pub(crate) payload: Arc<dyn Any + Send + Sync>,
    pub(crate) also: Option<Arc<dyn Any + Send + Sync>>,
    pub(crate) preview: DragPreview,
}

/// A hud's rows and the screen point they sit beside instead of the pointer, from [`ToolContext::hud_at`].
pub(crate) type HudRequest = (Vec<(Label, String)>, Option<Pos2>);

/// What a tool sees and may ask for during a call.
#[non_exhaustive]
pub struct ToolContext<'a> {
    /// The pointer's last sample this pass; `None` while the pointer is off the canvas and no gesture runs.
    pub pointer: Option<ToolPointer>,
    /// The modifiers held now.
    pub mods: Mods,
    /// The canvas on screen.
    pub rect: Rect,
    /// The pass time, in seconds.
    pub time: f64,
    /// The press arena's slop, in screen points: the least movement that makes a press a drag, and the least size a
    /// drawn rectangle has to count. 0 for a context built without one.
    pub slop: f32,
    /// Whether Caps Lock is on now (a brush shows its precise cursor): the platform's toggle state, read once per
    /// pass, not a count of key presses.
    pub caps_lock: bool,
    /// Whether the user inverts wheel zoom, provided only during [`CanvasTool::wheel`] callbacks.
    /// Other callbacks receive false. A viewless tool applies this only to wheel zoom, not to pan or drag zoom.
    pub invert_wheel_zoom: bool,
    space: Option<CanvasSpace>,
    view_target: Option<ViewTarget>,
    navigation: Option<NavigationOptions>,
    gesture: Option<GestureId>,
    down: Option<&'a HeldKeys>,
    painter: Option<&'a ContentPainterCx<'a>>,
    style: Option<StyleCx<'a>>,
    env: Option<&'a Env>,
    snap: Option<&'a Snap>,
    march: Option<March>,
    requests: ToolRequests,
    over_drop_target: bool,
    pointer_moved: bool,
    /// The context of the pass the host runs the call in, which [`waker`](ToolContext::waker) lends from.
    ctx: Option<&'a egui::Context>,
    /// How many eases the canvas's tools asked for before this call: the next ease's number.
    eases: u64,
}

/// What a paint call needs to march ants: the motion mode and the ants' dash length.
#[derive(Clone, Copy)]
pub(crate) struct March {
    pub(crate) policy: MotionPolicy,
    pub(crate) dash: f32,
}

impl<'a> ToolContext<'a> {
    /// Queues an ordered URL request for one delivery through the runtime output route.
    pub fn open_url(&mut self, url: impl Into<String>) {
        self.requests.urls.push(url.into());
    }

    /// Whether this pass received a pointer move or entry event. False on a rerun, for a held position,
    /// and for a press or key that causes rehover; defaults to false outside a host.
    pub fn pointer_moved(&self) -> bool {
        self.pointer_moved
    }

    /// Paints a marquee through the control painter with this tool paint context, space and style.
    /// Without a paint context or space, paints nothing.
    pub fn paint_marquee(&self, marquee: &crate::canvas_controls::Marquee) {
        let (Some(painter), Some(space), Some(style), Some(env)) = (self.painter, self.space, self.style.as_ref(), self.env) else { return };
        marquee.paint_in(painter, &space, &style_of(style, marquee), env);
    }

    /// Paints complete guides and measurements through the control painter in the scoped style.
    /// Without a paint context or space, paints nothing.
    pub fn paint_smart_guides(&self, guides: &crate::canvas_controls::SmartGuides<'_>) {
        let (Some(painter), Some(space), Some(style), Some(env)) = (self.painter, self.space, self.style.as_ref(), self.env) else { return };
        guides.paint_in(painter, &space, &style_of(style, guides), env);
    }

    /// A context over the canvas `rect`, which shows its document through `space` (`None` for a canvas without a
    /// view), with no key held: the host builds one per call; a test of a tool builds its own.
    pub fn new(rect: Rect, space: Option<CanvasSpace>) -> Self {
        ToolContext {
            pointer: None,
            mods: Mods::NONE,
            rect,
            time: 0.0,
            slop: 0.0,
            space,
            view_target: None,
            navigation: None,
            gesture: None,
            down: None,
            caps_lock: false,
            invert_wheel_zoom: false,
            painter: None,
            style: None,
            env: None,
            snap: None,
            march: None,
            requests: ToolRequests::default(),
            over_drop_target: false,
            pointer_moved: false,
            ctx: None,
            eases: 0,
        }
    }

    /// The pass's context, which [`waker`](Self::waker) lends from; the host sets it.
    #[must_use]
    pub(crate) fn in_pass(mut self, ctx: &'a egui::Context) -> Self {
        self.ctx = Some(ctx);
        self
    }

    /// Whether the root env's [`ShowReadouts`](super::ShowReadouts) gate allows value readouts to paint.
    pub(crate) fn readouts_shown(&self) -> bool {
        self.ctx.is_none_or(super::readout::shown)
    }

    /// A waker of the canvas's window, for work the tool started that ends outside a pass (a render on a worker, a
    /// stroke the engine applies later): the tool keeps the waker, never the context. `None` in a context built by
    /// hand.
    pub fn waker(&self) -> Option<Waker> {
        self.ctx.map(Waker::of_pass)
    }

    /// Announces `text` to assistive technology with `politeness`, after the call (a stroke the engine refused, the
    /// layer under the pointer). The same announcement made again in a frame is said once.
    pub fn announce(&mut self, text: impl Into<String>, politeness: Politeness) {
        self.requests.announce.push((text.into(), politeness));
    }

    /// Fit on Screen under this canvas's fit policy, margins and zoom scheme.
    pub fn fit_view(&self) -> Option<CanvasView> {
        let space = self.space?;
        let target = self.view_target.or_else(|| space.document_bounds().map(ViewTarget::over))?;
        let mut view = space.target();
        ViewCommands::FitOnScreen.apply(&mut view, &target, None, space.pixels_per_point, &space.zoom_scheme());
        Some(view)
    }

    pub(crate) fn view_target(mut self, target: Option<ViewTarget>) -> Self {
        self.view_target = target;
        self
    }

    /// The canvas's navigation choices, whose Overscroll [`limit_to_scroll_range`](Self::limit_to_scroll_range) reads.
    pub(crate) fn navigation(mut self, navigation: NavigationOptions) -> Self {
        self.navigation = Some(navigation);
        self
    }

    /// The pointer's last sample.
    #[must_use]
    pub fn pointer(mut self, pointer: Option<ToolPointer>) -> Self {
        self.pointer = pointer;
        self
    }

    /// How many eases the canvas's tools asked for before this call, so [`ease_view`](Self::ease_view) numbers the next.
    pub(crate) fn eases(mut self, asked: u64) -> Self {
        self.eases = asked;
        self
    }

    /// How many eases the canvas's tools asked for, this call's included.
    pub(crate) fn eases_asked(&self) -> u64 {
        self.eases
    }

    /// The host's event-derived movement fact for this pass, independent of hover and held position.
    pub(crate) fn pointer_motion(mut self, moved: bool) -> Self {
        self.pointer_moved = moved;
        self
    }

    /// The modifiers held now.
    #[must_use]
    pub fn mods(mut self, mods: Mods) -> Self {
        self.mods = mods;
        self
    }

    /// The pass time.
    #[must_use]
    pub fn time(mut self, time: f64) -> Self {
        self.time = time;
        self
    }

    /// The id of the gesture the host runs, which [`gesture_id`](Self::gesture_id) reads; the host sets it.
    #[must_use]
    pub(crate) fn gesture(mut self, gesture: Option<GestureId>) -> Self {
        self.gesture = gesture;
        self
    }

    /// The keys held now; a context built without them holds none.
    #[must_use]
    pub fn down(mut self, down: &'a HeldKeys) -> Self {
        self.down = Some(down);
        self
    }

    /// Whether Caps Lock is on now.
    #[must_use]
    pub fn caps_lock(mut self, on: bool) -> Self {
        self.caps_lock = on;
        self
    }

    /// Whether the tool shows its precise cursor now: the canvas's [`CanvasSpace::precise`]; never without a space.
    pub fn precise(&self) -> bool {
        self.space.is_some_and(|space| space.precise())
    }

    /// Whether a drag session the running gesture started has a target that would take it now; the host sets it from
    /// the session's mark.
    #[must_use]
    pub(crate) fn over_target(mut self, over: bool) -> Self {
        self.over_drop_target = over;
        self
    }

    /// The press arena's slop.
    #[must_use]
    pub fn slop(mut self, slop: f32) -> Self {
        self.slop = slop;
        self
    }

    /// The painter of a paint call; the host sets it.
    #[must_use]
    pub(crate) fn painter(mut self, painter: &'a ContentPainterCx<'a>, march: March) -> Self {
        self.painter = Some(painter);
        self.march = Some(march);
        self
    }

    /// The style context of a paint call; the host sets it.
    #[must_use]
    pub(crate) fn styled(mut self, style: StyleCx<'a>) -> Self {
        self.style = Some(style);
        self
    }

    /// The env of the pass, which [`units`](Self::units) and [`words`](Self::words) read; the host sets it. A test of
    /// a tool that formats values sets the env of its `Ui` (`Env::of`).
    #[must_use]
    pub fn env(mut self, env: &'a Env) -> Self {
        self.env = Some(env);
        self
    }

    /// The canvas's snapping, which [`snap`](Self::snap) applies; the host sets the one the canvas has.
    #[must_use]
    pub fn snapping(mut self, snap: &'a Snap) -> Self {
        self.snap = Some(snap);
        self
    }

    /// The canvas's view and interface scale this pass, to map screen points to document units and back at run
    /// time; `None` for a canvas without a view. After [`set_view`](Self::set_view) it shows the view the tool
    /// asked for, so the calls after it in the pass start from there.
    pub fn space(&self) -> Option<CanvasSpace> {
        self.space
    }

    /// Sets the canvas's view: the host reports it in [`ToolHostResponse::view`](super::ToolHostResponse::view) and
    /// the app copies it into its bound view. The last view set in a pass wins.
    pub fn set_view(&mut self, view: CanvasView) {
        self.requests.view = Some(view);
        self.requests.ease = None;
        self.requests.rotation = None;
        if let Some(space) = self.space.as_mut() {
            space.set_view(view);
        }
    }

    /// Keeps `view` inside the pasteboard range the scroll bars reach with Overscroll on, where a thumb at either end of
    /// its track leaves 100 screen points of the document in view: for a tool that scrolls the view itself (the
    /// Eyedropper's drag past the edge). With Overscroll off in the host it also applies the host's own clamp, so the
    /// view the tool samples through is the one the host keeps. A canvas without a document, and a turned view, are left
    /// as they are.
    pub fn limit_to_scroll_range(&self, view: &mut CanvasView) {
        if let Some(document) = self.space.and_then(|space| space.document_bounds()) {
            super::CanvasScrollbars::clamp_overscroll(view, document);
        }
        if let Some(navigation) = &self.navigation {
            *view = super::clamped(*view, self.view_target, navigation);
        }
    }

    /// Applies the ordinary scroll clamp that the host applies to a pan that moves the center.
    pub(crate) fn pan_clamped(&self, view: CanvasView) -> CanvasView {
        self.navigation.as_ref().map_or(view, |navigation| super::clamped_scroll_bounds(view, self.view_target, navigation))
    }

    /// [`set_view`](Self::set_view) for a change that eases to `view` as a zoom step
    /// ([`ZoomAnimation`](super::ZoomAnimation), [`spec::ZOOM_STEP`](crate::runtime::motion::spec::ZOOM_STEP)),
    /// keeping `anchor` (a document point and the screen point it stays at) fixed on the way.
    /// [`ease_view_token`](Self::ease_view_token) is the same call that returns the ease's token.
    pub fn ease_view(&mut self, view: CanvasView, anchor: Option<(Point, Pos2)>) {
        self.ease_view_token(view, anchor);
    }

    /// [`ease_view`](Self::ease_view) that returns the ease's token:
    /// [`CanvasSpace::ease_token`](super::CanvasSpace::ease_token) is it in the passes this ease runs, and no
    /// longer once another ease replaced it or it ended.
    pub fn ease_view_token(&mut self, view: CanvasView, anchor: Option<(Point, Pos2)>) -> EaseToken {
        self.set_view(view);
        let token = EaseToken::numbered(self.eases);
        self.eases += 1;
        self.requests.ease = Some(ViewEase { anchor, token });
        token
    }

    /// Records a valid discrete click of the built-in Zoom tool, including an unchanged bounded view.
    pub(crate) fn zoom_step(&mut self, out: bool) {
        self.requests.zoom_step = Some(super::ViewZoomStep { out });
    }

    /// Records what a press of the built-in Zoom tool did to the view.
    pub(crate) fn zoomed(&mut self, zoom: super::ViewZoom) {
        self.requests.zoom = Some(zoom);
    }

    /// Paints marching ants along `points` (closed when `closed`) in a paint call; it paints nothing in any other.
    /// The ants march on the runtime's pass clock, step by step, and the pass asks for its next repaint a step ahead
    /// only while some are painted; where motion is off they stand still.
    pub fn marching_ants(&self, points: &[Pos2], closed: bool) {
        let (Some(painter), Some(march)) = (self.painter, self.march) else { return };
        let turn = loop_phase(painter.painter.ctx(), march.policy, MARCH_SECONDS, Some(MARCH_TICK));
        painter.marching_ants(points, closed, march_shift(turn, march.dash));
    }

    /// Paints a swath `width` points wide along `points` in the theme's text-selection fill in a paint call; it paints
    /// nothing in any other.
    pub fn swath(&self, points: &[Pos2], width: f32) {
        if let Some(painter) = self.painter {
            painter.swath(points, width);
        }
    }

    /// `point`, a document point under the pointer, moved to what the canvas snaps it to (View > Snap To) with the
    /// modifiers held now; the point itself when the canvas has no snapping or the Control key suspends it
    /// ([`Snap::apply_point`] decides). The tool builds no snapping of its own.
    pub fn snap(&self, point: Point) -> Point {
        self.snap_to(point, SnapKinds::ALL)
    }

    /// [`snap`](Self::snap) to the targets of a kind in `kinds` only: a drawn marquee or shape corner that leaves out
    /// other layers' edges. Unlike [`snap_of`](Self::snap_of), a target's span does not limit it, as in `snap`.
    pub fn snap_to(&self, point: Point, kinds: SnapKinds) -> Point {
        self.snap.map_or(point, |snap| snap.apply_point(point, self.mods, kinds))
    }

    /// [`snap`](Self::snap) to the targets of a kind in `kinds` only, with no lines: a click that selects at the point
    /// leaves out the selection it replaces.
    pub fn snap_of(&self, point: Point, kinds: SnapKinds) -> Point {
        self.snap.map_or(point, |snap| snap.point(point, self.mods, super::GestureSnap::default().kinds(kinds)).0)
    }

    /// Whether the canvas snaps to the document bounds now: snapping on and not suspended by its key, with View > Snap
    /// To > Document Bounds on. A tool's own rule about the bounds follows it (a Perspective Crop box pressed beyond a
    /// document corner starts at that corner).
    pub fn snaps_to_document_bounds(&self) -> bool {
        self.snap.is_some_and(|snap| snap.options().document_bounds && snap.reach(self.mods, false).is_some())
    }

    /// The coordinate `position` across a guide that would run along `along`, snapped by [`Snap::apply`]:
    /// an x coordinate is across `Axis::Y`.
    pub fn snap_along(&self, along: Axis, position: f64) -> f64 {
        self.snap.map_or(position, |snap| snap.apply(along, position, self.mods))
    }

    /// The offset that moves `rect` (document units) onto a View > Snap To target with the modifiers held now; zero
    /// when Control suspends snapping or the canvas has no snap.
    pub fn snap_rect(&mut self, rect: kurbo::Rect) -> kurbo::Vec2 {
        self.snap_rect_of(rect, SnapKinds::ALL)
    }

    /// [`snap_rect`](Self::snap_rect) to the targets of a kind in `kinds` only: moving a selection leaves out the
    /// selection's own edges.
    pub fn snap_rect_of(&mut self, rect: kurbo::Rect, kinds: SnapKinds) -> kurbo::Vec2 {
        let Some(snap) = self.snap else { return kurbo::Vec2::ZERO };
        let (offset, lines) = snap.rect_of(rect, self.mods, kinds);
        self.requests.snapped.extend(lines);
        offset
    }

    /// [`snap_rect`](Self::snap_rect) by the rect's edges only, never its centre, and only to the lines that run along
    /// an axis in `along` (`Axis::Y` lines move it across x): a frame moved onto other layers' edges, or held to one
    /// direction with Shift. Zero when Control suspends snapping or the canvas has no snap.
    pub fn snap_rect_edges(&mut self, rect: kurbo::Rect, along: &[Axis]) -> kurbo::Vec2 {
        let Some(snap) = self.snap else { return kurbo::Vec2::ZERO };
        let (offset, lines) = snap.rect_edges_of(rect, self.mods, SnapKinds::ALL, along);
        self.requests.snapped.extend(lines);
        offset
    }

    /// Adds the lines of the edges and centre of `rect` (document units) that already sit on a View > Snap To target
    /// ([`Snap::aligned`]): a box the tool placed by its own snapping shows what it lines up with. Nothing when Control
    /// suspends snapping or the canvas has no snap.
    pub fn add_aligned(&mut self, rect: kurbo::Rect) {
        if let Some(snap) = self.snap {
            self.requests.snapped.extend(snap.aligned(rect, self.mods));
        }
    }

    /// Adds the snap lines a canvas control the tool shows snapped this pass, handed to the host in the same pass.
    pub fn add_snapped(&mut self, lines: impl IntoIterator<Item = SnapLine>) {
        self.requests.snapped.extend(lines);
    }

    /// Adds distances the tool shows this pass (the equal gaps of a move, [`Measure::gap`]): the host paints them with
    /// the snapped lines, in the smart guide colour and only with Smart Guides on.
    pub fn add_measures(&mut self, measures: impl IntoIterator<Item = Measure>) {
        self.requests.measures.extend(measures);
    }

    /// Sets the view for a pan (as [`set_view`](Self::set_view)); the host reports it as [`ViewPan`](super::ViewPan).
    pub fn pan_view(&mut self, view: CanvasView, scroll_all: bool) {
        self.set_view(view);
        self.requests.pan = Some(scroll_all);
    }

    /// Sets the view during a Rotate View drag and reports its absolute angle to the app. Direct field edits,
    /// Escape and view commands use [`set_view`](Self::set_view), so apps can synchronize only tool drags.
    pub fn rotate_view(&mut self, view: CanvasView) {
        self.set_view(view);
        self.requests.rotation = Some(view.rotation);
    }

    /// A canvas control the tool shows asks the app to scroll: the host reports `past_edge` for `pointer` through the
    /// tool's drag rule.
    pub fn autoscroll_at(&mut self, pointer: Pos2) {
        self.requests.autoscroll_at = Some(pointer);
    }

    /// The scope's number format and unit words, to write the values of a readout in the document's units and the
    /// app's language. English with the system region's number format for a context built without an env.
    pub fn units(&self) -> Units {
        match self.env {
            Some(env) => env.units(),
            None => {
                let (format, words) = fallback();
                Units::new(Arc::clone(format), words.set::<UnitWords>(), Arc::clone(words), PointSize::default())
            }
        }
    }

    /// The word set `L` in the app's language: the tool's own words for its readout and its [`ToolAccess`]. English
    /// for a context built without an env.
    pub fn words<L: WordSet + Send + Sync + 'static>(&self) -> Arc<L> {
        match self.env {
            Some(env) => env.words::<L>(),
            None => fallback().1.set::<L>(),
        }
    }

    /// The one reach source for tool handles and hit tests: how far from a handle, point or edge a press still takes
    /// it, in screen points. The theme's `size.hit.target` for the pass; the default theme's for a context built
    /// without an env.
    pub fn reach(&self) -> f32 {
        match self.env {
            Some(env) => env.hit_reach(),
            None => crate::runtime::frame::resolved_hit(&craft_theme::AppSizes::default()).target,
        }
    }

    /// The icon size a tool draws its on-canvas icons at, in screen points: the theme's `size.icon.md` for the pass;
    /// the default theme's for a context built without an env.
    pub fn icon_side(&self) -> f32 {
        match self.env {
            Some(env) => env.tokens.size.icon.md,
            None => crate::runtime::frame::resolved_icon_side(&craft_theme::AppSizes::default()),
        }
    }

    /// How thick a document window's scroll bars are (`CanvasScrollbars::document_chrome`), in screen points: what a tool
    /// leaves out of the canvas along the right and bottom edges. [`icon_side`](Self::icon_side) for a context built
    /// without an env.
    pub fn document_bar(&self) -> f32 {
        match (self.ctx, self.env) {
            (Some(ctx), Some(env)) => super::scrollbars::CanvasScrollbars::strip(&StyleCx::of_env(ctx, env), true),
            _ => self.icon_side(),
        }
    }

    /// The interface's reading direction this pass: a tool mirrors what sits at a reading end (a handle on the end
    /// side, an arrow key's step along the text) by it. Left to right for a context built without an env.
    pub fn direction(&self) -> Direction {
        self.env.map_or(Direction::Ltr, |env| env.direction)
    }

    /// The id of the gesture the host runs, from the press the tool claimed through its release or cancel, for
    /// an edit the tool opens under the same id as the host's gesture report. `None` outside a gesture and in a
    /// context built by hand.
    pub fn gesture_id(&self) -> Option<GestureId> {
        self.gesture
    }

    /// The style context of a paint call, to pick the theme colours the tool draws its draft in
    /// ([`StyleCx::color`]) for [`Draw::fill`] and [`Draw::stroke`]; `None` in any other call.
    pub fn style(&self) -> Option<&StyleCx<'a>> {
        self.style.as_ref()
    }

    /// Whether `key` is down now, whatever the tool kept: a marquee that sizes from its centre while Space is held
    /// reads `held(Key::Space)` on every drag. The host withholds Space from the app's shortcuts while a gesture
    /// runs, so a momentary Hand does not take over mid-drag.
    pub fn held(&self, key: Key) -> bool {
        self.down.is_some_and(|down| down.contains(key))
    }

    /// Whether `chord` is held now, matched as a shortcut's press is: a rebindable hold (a chord with modifiers, a
    /// shifted symbol on the user's layout) reads it instead of [`held`](Self::held). The modifiers of `also` that
    /// `chord` lacks may be held too: a hold whose stroke Shift snaps passes `Mods::SHIFT`.
    pub fn held_chord(&self, chord: &Chord, also: Mods) -> bool {
        self.down.is_some_and(|down| down.holds(chord, also))
    }

    /// Labelled values to show beside the pointer this pass (a marquee's W and H). The last request of a pass wins.
    pub fn readout(&mut self, rows: Vec<(Label, String)>) {
        self.requests.readout = Some(rows);
    }

    /// Labelled values to show beside the pointer this pass, never gated by Show Transformation Values (brush size
    /// readouts). The last request of a pass wins. A hud asked for in the same pass as a readout replaces it.
    pub fn hud(&mut self, rows: Vec<(Label, String)>) {
        self.requests.hud = Some((rows, None));
    }

    /// [`hud`](Self::hud) beside the screen point `at` instead of the pointer: values tied to a place that stays put
    /// while the pointer moves, such as a brush resize's circle.
    pub fn hud_at(&mut self, at: Pos2, rows: Vec<(Label, String)>) {
        self.requests.hud = Some((rows, Some(at)));
    }

    /// Hands `payload` to a drag session shown with `preview`: the content of the gesture the tool runs. The gesture
    /// goes on; the tool keeps its `drag` calls until the gesture ends. When the app stops showing the canvas for a
    /// pass, the tool's gesture ends with a `CancelReason::Removed` cancel once the canvas shows again, and the session
    /// runs on past it, until its button is released. Escape, a blur, a disabled host, [`ToolHost::cancel`] and
    /// `primitives::cancel_press_of` for the canvas end the session before that, also after a `Removed` cancel.
    ///
    /// [`ToolHost::cancel`]: super::tool_host::ToolHost::cancel
    pub fn start_drag<P: Clone + Send + Sync + 'static>(&mut self, payload: P, preview: DragPreview) {
        self.requests.drag = Some(DragRequest { payload: Arc::new(payload), also: None, preview });
    }

    /// [`start_drag`](Self::start_drag) with `also`, extra content that some targets read beside the payload. The
    /// session ends as `start_drag` describes.
    pub fn start_drag_also<P: Clone + Send + Sync + 'static>(&mut self, payload: P, also: Arc<dyn Any + Send + Sync>, preview: DragPreview) {
        self.requests.drag = Some(DragRequest { payload: Arc::new(payload), also: Some(also), preview });
    }

    /// Once the running gesture has asked for a drag session, whether a target would take the running session at the
    /// pointer as of the last pass, also when that session is one another source started. The gesture's `release`
    /// and the host's own cancel of it still read it; [`ToolHost::cancel`](super::ToolHost::cancel) does not. After a
    /// `CancelReason::Removed` cancel ended the gesture, later passes read false while its session runs on, until
    /// another gesture asks for a session.
    pub fn over_drop_target(&self) -> bool {
        self.over_drop_target
    }

    /// A tip to show at the pointer where it rests (a link's address and the key that follows it), asked from
    /// [`CanvasTool::hover`]. The host shows it through the framework tooltip, with its look and delay, while no
    /// gesture runs, and drops it when the pointer leaves the canvas or a press starts. The last request of a pass
    /// wins, and a hover that asks for none drops the tip.
    pub fn tip(&mut self, tip: impl Into<Tooltip>) {
        self.requests.tip = Some(tip.into());
    }

    /// Asks for another pass (an animation, a held key that repeats).
    pub fn request_repaint(&mut self) {
        self.requests.repaint = true;
    }

    pub(crate) fn take_requests(&mut self) -> ToolRequests {
        std::mem::take(&mut self.requests)
    }
}

/// The number format and English words of a context built without an env.
fn fallback() -> &'static (Arc<Format>, Arc<Words>) {
    static FALLBACK: OnceLock<(Arc<Format>, Arc<Words>)> = OnceLock::new();
    FALLBACK.get_or_init(|| (Arc::new(Format::new(&Region::system(), Digits::Locale)), Arc::new(Words::english())))
}

/// The keys a tool takes from the app's shortcuts in its current state, read by the host at the end of every pass
/// ([`CanvasTool::claims`]) and held for the next. A key the tool does not claim stays the app's: a plain Delete
/// with nothing to delete runs Edit > Clear, and Alt+Backspace fills with the foreground colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ToolClaims {
    /// The canvas's plain keys: every key without Ctrl or Cmd, with Shift or not, arrives as [`ToolKey::Kept`] and the
    /// app's single-key shortcuts leave it. Enter and Escape stay `Submit` and `Cancel`; the deletes are
    /// [`deletes`](Self::deletes). Under a host with a momentary set ([`ToolHost::momentary`](super::ToolHost::momentary))
    /// Space stays the momentary Hand's between presses; while a momentary tool runs, the tool's other keys stay from the
    /// app and its drawing stays on screen. While the held Hand runs, the keys of its scope (`canvasHand`, Photoshop's
    /// Space+F) run their commands.
    pub keyboard: bool,
    /// The plain Delete and Backspace arrive as [`ToolKey::Delete`] (a path's selected anchor, an open outline's last
    /// point). With [`keyboard`](Self::keyboard) they are also claimed with Alt held: a polygonal lasso removes its
    /// last point while Alt holds the straight-segment switch. Shift, Cmd and Ctrl deletes stay the app's (Fill).
    pub deletes: bool,
    /// The arrows move something the tool holds (a ruler line, selected boards): the host declares Increment and
    /// Decrement on the tool's node and turns them into [`ToolKey::Nudge`], so a tool that claims the nudges
    /// describes what they move in [`CanvasTool::access`]. The arrows reach [`CanvasTool::key`] either way.
    pub nudges: bool,
    /// An active gesture owns the view and suppresses canvas wheel navigation.
    pub(crate) freeze_wheel: bool,
    /// On a canvas with a view, the wheel turned with Shift, Ctrl or Cmd held reaches [`CanvasTool::wheel`] instead
    /// of moving the view (a brush's size and hardness); an unmodified wheel still moves the view. Unclaimed, the
    /// view takes every share.
    pub modified_wheel: bool,
    /// The tool takes a lone Alt tap, delivered as [`ToolKey::AltTap`].
    pub alt_tap: bool,
    /// Single chords the tool takes while the rest of the keyboard stays the app's, delivered as [`ToolKey::Kept`].
    pub keys: &'static [Chord],
}

impl ToolClaims {
    /// No keys: every key stays the app's.
    pub const NONE: ToolClaims =
        ToolClaims { keyboard: false, deletes: false, nudges: false, alt_tap: false, freeze_wheel: false, modified_wheel: false, keys: &[] };

    /// The same claims with the modified wheel on a canvas with a view.
    #[must_use]
    pub const fn modified_wheel(mut self) -> Self {
        self.modified_wheel = true;
        self
    }

    /// The same claims with the single chords `keys`.
    #[must_use]
    pub const fn keys(mut self, keys: &'static [Chord]) -> Self {
        self.keys = keys;
        self
    }

    /// The same claims with the canvas's plain keys.
    #[must_use]
    pub const fn keyboard(mut self) -> Self {
        self.keyboard = true;
        self
    }

    /// The same claims with the deletes.
    #[must_use]
    pub const fn deletes(mut self) -> Self {
        self.deletes = true;
        self
    }

    /// The same claims with the nudges.
    #[must_use]
    pub const fn nudges(mut self) -> Self {
        self.nudges = true;
        self
    }

    /// The same claims with the lone Alt tap.
    #[must_use]
    pub const fn alt_tap(mut self) -> Self {
        self.alt_tap = true;
        self
    }
}

/// An area of the canvas where the active tool takes a press over every canvas control
/// ([`CanvasTool::regions`]): a polygon in document units.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ToolRegion {
    /// The corners in order, in document units.
    pub points: Vec<Point>,
    /// A recorded primary-button qualifier. Hover follows held modifiers; presses use button-down modifiers.
    pub primary_modifiers: Option<Mods>,
}

impl ToolRegion {
    /// Qualifies this predeclared region for primary presses with exactly `mods`. Its geometry is recorded
    /// before a press arrives; a same-batch modifier release cannot give that press to a canvas control.
    /// Hover uses held modifiers. Other buttons and nonmatching presses keep the ordinary controls.
    #[must_use]
    pub fn primary_modifiers(mut self, mods: Mods) -> Self {
        self.primary_modifiers = Some(mods);
        self
    }

    /// The polygon with the corners `points`, in document units.
    pub fn polygon(points: Vec<Point>) -> Self {
        ToolRegion { points, primary_modifiers: None }
    }
}

/// A tool on the canvas. The app owns the value and hands it to [`ToolHost::run`](super::ToolHost::run) each
/// pass; a tool with a gesture in progress keeps its state in itself. One `Begin`...`Commit` makes a drag: `press`
/// returning [`ToolAction::Claimed`] begins it, `drag` updates it, `release` commits it, `cancel` ends it.
pub trait CanvasTool {
    /// Called first in every pass, whatever the pointer does: the tool takes this pass's app state and advances
    /// what runs without the pointer (an animation). Default: nothing.
    fn each_pass(&mut self, _cx: &mut ToolContext<'_>) {}

    /// Called first in every pass a momentary tool stands in for this selected tool, in place of
    /// [`each_pass`](Self::each_pass): the tool may end what it started before the lend once its keys say so. Default:
    /// nothing.
    fn each_pass_lent(&mut self, _cx: &mut ToolContext<'_>) {}

    /// A button the tool takes went down on the canvas away from every canvas control.
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction;

    /// The pointer moved while the tool owns the gesture.
    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>);

    /// The button came up: commit the gesture.
    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>);

    /// The pointer moved over the canvas with no gesture running (hover outlines, a pen's rubber band). Default:
    /// nothing.
    fn hover(&mut self, _pointer: &ToolPointer, _cx: &mut ToolContext<'_>) {}

    /// The gesture ends without a commit; `reason` says why ([`CancelReason::Escape`] for Escape). The tool drops
    /// its drag state and reports `reason` on the gesture's events.
    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>);

    /// The keys the tool takes in its state at the end of this pass, after its pointer events and keys: the host
    /// holds them from the app's shortcuts for the next pass, so a release that opens a draft has its deletes in the
    /// frame after. Claim only what the tool takes in that state; a claimed key the tool refuses reaches no one.
    /// Default: none.
    fn claims(&self) -> ToolClaims {
        ToolClaims::NONE
    }

    /// The areas where the tool takes a press over every canvas control in the coming pass, in its state before the
    /// pass (a type tool's other text while an edit is open, where a press is the tool's and not the edit's move
    /// reach). The app asks it before it shows the canvas and hands the result to
    /// [`Canvas::tool_regions`](super::Canvas::tool_regions); a press there is the canvas's background press. A tool
    /// that runs a gesture from a press in a region keeps claiming that region until the release: a region that is
    /// gone in the next pass takes the press with it. For a modifier-dependent override, predeclare the geometry
    /// with [`ToolRegion::primary_modifiers`] instead of adding it only after a modifier event arrives. Default: none.
    fn regions(&self) -> Vec<ToolRegion> {
        Vec::new()
    }

    /// A key while the canvas has the keyboard and no text part keeps it. Return `true` to take it from the app's
    /// shortcuts. Escape during a gesture never reaches here: it cancels. Default: `false`.
    fn key(&mut self, _key: &ToolKey, _cx: &mut ToolContext<'_>) -> bool {
        false
    }

    /// Draws the tool's feedback over the document (a marquee in progress, pen segments). Runs after the canvas
    /// controls.
    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>);

    /// The cursor over the canvas. Default: the system arrow.
    fn cursor(&self, _cx: &ToolContext<'_>) -> Cursor {
        Cursor::System(CursorIcon::Default)
    }

    /// A raw wheel share over a canvas without a view, at `pointer` in the canvas's space; true when the tool used it.
    /// Use `cx.invert_wheel_zoom` to invert a zoom gesture, keeping panning direction intact. A canvas with a view
    /// moves its view with the wheel and calls this only for a share turned with Shift, Ctrl or Cmd held while the
    /// tool claims it ([`ToolClaims::modified_wheel`]). Default: `false`.
    fn wheel(&mut self, wheel: &craft_behavior::Wheel, pointer: Pos2, cx: &mut ToolContext<'_>) -> bool {
        let _ = (wheel, pointer, cx);
        false
    }

    /// Whether a press of `button` with `mods` held starts a gesture with this tool. A gesture keeps its button
    /// until that button comes up. A brush takes the primary button, and the secondary while Alt is held (the
    /// resize chord). On a canvas with a view the middle button never reaches `takes`: the canvas turns every middle
    /// press into a pan or an autoscroll before the host asks, unless its navigation leaves the middle button to the
    /// tool ([`MiddlePress::Tool`](super::MiddlePress::Tool)). On a canvas without a view a middle press is a tool
    /// press and reaches `takes` like any other. Default: the primary button.
    fn takes(&self, button: PointerButton, _mods: Mods) -> bool {
        button == PointerButton::Primary
    }

    /// As a stand-in ([`ToolHost::stand_in`](super::ToolHost::stand_in)): whether it takes over a running drag of the
    /// selected tool, pressed with no modifier and held with `button`, once its key goes down mid-drag with `mods`
    /// held (a 3D view's Ctrl+Alt camera pan during a brush stroke). The host ends the selected tool's gesture where the
    /// pointer is, as its release does, and starts the stand-in's there with a press of `button`; the stand-in keeps
    /// the gesture until the button comes up, whatever keys are let go meanwhile. A canvas opts in through the stand-in
    /// it hands the host. Default: `false`.
    fn takes_over(&self, _button: PointerButton, _mods: Mods) -> bool {
        false
    }

    /// Whether a secondary press with `mods` held that this tool takes only moves the view (the momentary Hand's pan, a
    /// 3D view's right-drag orbit): its drag is the tool's, and a release within the click distance still asks for the
    /// canvas menu ([`ToolHostResponse::context`](super::ToolHostResponse::context)), as a secondary click the tool does
    /// not take does. A secondary press the tool takes for its own work (a Polygonal Lasso's retract, a dropper's pick)
    /// asks for no menu. Default: `false`.
    fn secondary_navigates(&self, _mods: Mods) -> bool {
        false
    }

    /// With a stand-in's key held ([`ToolHost::stand_in`](super::ToolHost::stand_in)) and no gesture running, whether
    /// this tool, though it takes the primary press, lends hover, cursor and paint at `cx.pointer` to the stand-in:
    /// where it would answer the press [`ToolAction::Ignored`], so the pointer shows what a press there does (the
    /// Eyedropper takes a Command press on a colour sampler and leaves the rest to the Move stand-in). Asked once a
    /// pass, after [`each_pass`](Self::each_pass), and only of a tool that takes the press; one that does not lends
    /// always. While lent, the keys go to the stand-in too (Escape, Enter, the arrows and claimed chords), as for a tool
    /// that does not take the press: a key the stand-in declines does not reach this tool. Default: `false`.
    fn lends(&self, _cx: &ToolContext<'_>) -> bool {
        false
    }

    /// Whether a drag into the band inside the canvas edge or past it asks the app to scroll the view (marquees,
    /// lassos, brushes, crop: yes; the Hand and Zoom tools: no). Default: `true`.
    fn autoscrolls(&self) -> bool {
        true
    }

    /// The image area for drag autoscroll on pointer moves and release, instead of on the pass clock.
    /// The host steps outside this area and delivers the drag with the resulting view, including a final drag if
    /// release scrolls. Default: no event-driven autoscroll.
    fn pointer_autoscroll_area(&self, _view: Rect, _env: &Env) -> Option<Rect> {
        None
    }

    /// Whether, in its state after [`each_pass`](Self::each_pass), the tool asks the app to scroll the view while the
    /// pointer hovers near the canvas edge with no button down (a Polygonal Lasso with its outline open, whose rubber band
    /// follows the pointer). While it does, the host calls `hover` in every pass the pointer stays in the edge band,
    /// since the view scrolls under it. Default: `false`.
    fn autoscrolls_on_hover(&self) -> bool {
        false
    }

    /// Whether the tool changes only the view: its primary gestures pass under a modal that keeps the canvas.
    /// Default: `false`.
    fn view_only(&self) -> bool {
        false
    }

    /// Whether, in its state after the press, the host calls `drag` once per pointer move from the press on, the moves
    /// inside the click distance included, instead of once at the latest position past it: the freehand family, and a
    /// gesture that moves content (a selection drag, a layer move), so a move of a pixel or two moves. The host's click
    /// distance does not apply to such a gesture and the tool never reads the release's click: it decides its click
    /// itself, and only there. A brush has none (it paints from where it went down); a content move is a click while
    /// its pointer never left the press ([`MoveGesture::left_press`](craft_behavior::geometry::MoveGesture::left_press)).
    /// `each_pass` runs before the pass's `drag` calls, so a tool that takes every move updates its live stroke once
    /// per pass after `run` returns, never per `drag` call. Default: `false`.
    fn takes_every_move(&self) -> bool {
        false
    }

    /// What the tool is to assistive technology this pass: its drawing as one object with its anchors (a rectangle
    /// being dragged: `Rectangle 120 x 80 px`), or `None` for a tool with nothing to describe. The host emits it
    /// after [`paint`](Self::paint), with the same context. Default: `None`.
    fn access(&self, _cx: &ToolContext<'_>) -> Option<ToolAccess> {
        None
    }

    /// How the tool is reached without a pointer: a tool that creates or selects geometry names the command whose
    /// form takes the same numbers; a freehand tool is `ToolPath::Freehand` with its reason.
    fn command_form(&self) -> ToolPath;
}

/// A borrowed tool is the tool: an app hands a tool it keeps (`&mut tool`) to the host with no wrapper. Every method
/// forwards, the defaults included, so the tool's own overrides hold.
impl<T: CanvasTool + ?Sized> CanvasTool for &mut T {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        (**self).each_pass(cx);
    }

    fn each_pass_lent(&mut self, cx: &mut ToolContext<'_>) {
        (**self).each_pass_lent(cx);
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        (**self).press(pointer, cx)
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        (**self).drag(pointer, cx);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        (**self).release(pointer, cx);
    }

    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        (**self).hover(pointer, cx);
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        (**self).cancel(reason, cx);
    }

    fn claims(&self) -> ToolClaims {
        (**self).claims()
    }

    fn regions(&self) -> Vec<ToolRegion> {
        (**self).regions()
    }

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        (**self).key(key, cx)
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        (**self).paint(draw, cx);
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        (**self).cursor(cx)
    }

    fn wheel(&mut self, wheel: &craft_behavior::Wheel, pointer: Pos2, cx: &mut ToolContext<'_>) -> bool {
        (**self).wheel(wheel, pointer, cx)
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        (**self).takes(button, mods)
    }

    fn takes_over(&self, button: PointerButton, mods: Mods) -> bool {
        (**self).takes_over(button, mods)
    }

    fn secondary_navigates(&self, mods: Mods) -> bool {
        (**self).secondary_navigates(mods)
    }

    fn lends(&self, cx: &ToolContext<'_>) -> bool {
        (**self).lends(cx)
    }

    fn autoscrolls(&self) -> bool {
        (**self).autoscrolls()
    }

    fn pointer_autoscroll_area(&self, view: Rect, env: &Env) -> Option<Rect> {
        (**self).pointer_autoscroll_area(view, env)
    }

    fn autoscrolls_on_hover(&self) -> bool {
        (**self).autoscrolls_on_hover()
    }

    fn view_only(&self) -> bool {
        (**self).view_only()
    }

    fn takes_every_move(&self) -> bool {
        (**self).takes_every_move()
    }

    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        (**self).access(cx)
    }

    fn command_form(&self) -> ToolPath {
        (**self).command_form()
    }
}

/// The suite's probe of the canvas tool `T`: `#[pattern(tool)]` registers through it, so only a `CanvasTool` takes
/// the attribute.
#[doc(hidden)]
pub const fn tool_probe<T: CanvasTool + Pattern + 'static>(
    crate_name: &'static str,
    crate_target: &'static str,
    module: &'static str,
    purpose: &'static str,
) -> PatternProbe {
    PatternProbe::kinded::<T>(PatternKind::Tool, crate_name, crate_target, module, purpose)
}

/// The tool of a canvas that has none: it takes no press and paints nothing, and its keyboard path is freehand.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoTool;

impl CanvasTool for NoTool {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the canvas has no tool, so there is nothing to do by keyboard")
    }
}

#[cfg(feature = "suite")]
pub(crate) mod rotation_request_trials {
    use super::ToolContext;
    use crate::testing::trial;
    use craft_behavior::CanvasView;
    use craft_behavior::kurbo::Point;
    use egui::{Pos2, Rect};

    #[trial]
    fn a_local_view_supersedes_the_drag_angle_requested_in_the_same_call() {
        let view = CanvasView::new(Rect::NOTHING, Point::ZERO, 1.0);
        let mut cx = ToolContext::new(Rect::NOTHING, None);
        cx.rotate_view(view.rotation(30.0));
        cx.set_view(view);
        let asked = cx.take_requests();
        assert_eq!(asked.view.map(|view| view.rotation), Some(0.0));
        assert_eq!(asked.rotation, None, "the local view supersedes the earlier shared drag angle");

        cx.set_view(view);
        cx.rotate_view(view.rotation(-45.0));
        let asked = cx.take_requests();
        assert_eq!(asked.view.map(|view| view.rotation), Some(-45.0));
        assert_eq!(asked.rotation, Some(-45.0), "a later drag still reports its absolute angle");
    }

    #[trial]
    fn ease_view_returns_nothing_and_ease_view_token_numbers_each_ease() {
        let view = CanvasView::new(Rect::NOTHING, Point::ZERO, 1.0);
        // `ease_view` returns `()`: a function pointer of that type accepts it.
        let old: fn(&mut ToolContext<'static>, CanvasView, Option<(Point, Pos2)>) = ToolContext::ease_view;
        let mut cx = ToolContext::new(Rect::NOTHING, None);
        old(&mut cx, view, None);
        let first = cx.take_requests().ease.map(|ease| ease.token);
        assert!(first.is_some(), "`ease_view` asks for an ease");
        let second = cx.ease_view_token(view, None);
        assert_ne!(first, Some(second), "each ease gets its own token, also one asked for with `ease_view`");
        assert_eq!(cx.take_requests().ease.map(|ease| ease.token), Some(second));
    }

    #[trial]
    fn local_rotation_overrides_and_zoom_click_receipts_remain_independent() {
        let view = CanvasView::new(Rect::NOTHING, Point::ZERO, 1.0);
        let mut cx = ToolContext::new(Rect::NOTHING, None);
        cx.zoom_step(true);
        cx.rotate_view(view.rotation(30.0));
        cx.set_view(view);
        let asked = cx.take_requests();
        assert_eq!(asked.rotation, None, "the later local view replaces shared rotation");
        assert_eq!(asked.zoom_step.map(|step| step.out), Some(true), "a valid discrete click stays a receipt");

        cx.rotate_view(view.rotation(-45.0));
        cx.zoom_step(false);
        let asked = cx.take_requests();
        assert_eq!(asked.rotation, Some(-45.0), "a receipt alone does not replace the view");
        assert_eq!(asked.zoom_step.map(|step| step.out), Some(false));
    }
}
