//! `PointPicker`: a point on a well, over an image or a checkerboard. A press on the well jumps the point there, a drag
//! on the point or the well follows the pointer, and the arrow keys and the wheel move it along one axis each; Page Up
//! and Page Down move it a tenth of the height, Home and End to the left and right edges. The X and Y fields are
//! `NumberField`s the caller shows beside it, bound to the same value.

use super::track;
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, DisabledLook, Edit as _, EditResponse, Focus as _, Input, MeasureCx, Numeric, PaintUi, PartsCx,
    Pointer as _, Props as _, Remember as _, Role, WordSetCx as _,
};
use crate::primitives::{ContentPainterCx, Marker, PaintShape};
use crate::runtime::access::Name;
use crate::runtime::focus::{ActivateKeys, KeepKeys, KeyUse};
use crate::runtime::keys;
use crate::style::{ComponentStyle, FocusLook, MarkerLook, StyleColor, StyleCx};
use craft_behavior::GesturePhase;
use craft_behavior::nav::{LARGE_STEPS, STEP_SHARE, StepResult, ValueAxes, ValueSteps, snap_to_step, step_until_changed, step_value};
use craft_behavior::{
    AccessAction, Axis, CursorIcon, HitLevel, HitPriority, Metrics, Mixed, MoveMods, NavMove, PartKey, PointerButton, PressPhase, Proposal, Sense,
    ValueDrag, Wheel, decimals_for_step, wheel_step,
};
use craft_keymap::{Chord, Key};
use craft_theme::PlotHeight;
use craft_theme::variant::Tone;
use egui::{Pos2, Rect, Vec2, pos2};
use std::ops::RangeInclusive;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The point: a drag on it follows the pointer.
const THUMB: PartKey = PartKey::new("thumb");

/// The accessible sub-node of the x value.
const AXIS_X: PartKey = PartKey::new("axis_x");
/// The accessible sub-node of the y value.
const AXIS_Y: PartKey = PartKey::new("axis_y");
const AXES: [PartKey; 2] = [AXIS_X, AXIS_Y];

/// The value of a picker whose point is not shown: every axis mixed.
const ALL_MIXED: [Mixed<f64>; 2] = [Mixed::Mixed, Mixed::Mixed];

craft_ui::words! {
    /// The words of point pickers.
    pub struct PointPickerWords {
        axis_x: "pointPicker.axisX" = "X";
        axis_y: "pointPicker.axisY" = "Y";
        named_axis_x: template "pointPicker.namedAxisX" = "{name} X";
        named_axis_y: template "pointPicker.namedAxisY" = "{name} Y";
        value: template "pointPicker.value" = "{x}, {y}";
    }
}

/// The style of a point picker.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PointPickerStyle {
    /// The padding around the well, and the least size with it: a plot, or where the well narrows ([`PointPickerLeast`],
    /// [`PointPicker::least`]) how far it does.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The length of the cross at the point ([`PointMark::Cross`]).
    pub thumb: f32,
    /// The ring at the point ([`PointMark::Ring`], [`PointMark::Puck`]).
    pub marker: MarkerLook,
    /// The fill of the puck: the accent, the colour a value under the hand reads in.
    pub puck: StyleColor,
    /// How far a puck's travel stands in from the plot's edge, so it stays whole at the ends: `space.pad.control`. It stands in
    /// further by what `marker` is larger than the tokens make it.
    pub puck_inset: f32,
    /// How far the ring at the point reaches from its middle by the tokens.
    #[style(closed = "it is what `marker` starts from, which tells a ring an adjustment enlarged")]
    own_reach: f32,
    /// The side of the square that grabs the point.
    pub hit: f32,
    /// The well narrows in a row too short for a plot (a `least` side asked for, or [`PointPickerLeast::Grab`]);
    /// otherwise it stays a plot wide and high.
    #[style(closed = "`metrics.min_size` is a plot or the narrowest side by it; an app sets it with `PointPickerLeast`")]
    narrows: bool,
}

/// How far a marker of `look` reaches from its middle: its ring and the halo around it.
fn reach(look: &MarkerLook) -> f32 {
    look.radius + look.ring_width + look.halo_width
}

/// How narrow a point picker's well may get in a row that cannot give it a plot. An app sets it once at its root
/// (`RootEnv::values`). A picker that asks for its own least side ([`PointPicker::least`]) narrows to it either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum PointPickerLeast {
    /// A plot (`size.plot.width` by `size.plot.height`): the well never narrows below it, and the fields beside it
    /// keep their room.
    #[default]
    Plot,
    /// The square that grabs the point: the well takes the width the fields beside it leave, down to that square.
    /// FilmCraft's.
    Grab,
}

/// How a point picker marks its point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PointMark {
    /// A cross, for a point over an image.
    #[default]
    Cross,
    /// A ring that leaves the colour under the point in view, for a colour field.
    Ring,
    /// A filled disc in the accent, for a plot that shows no colour of its own: a surround panner's puck among its
    /// speakers.
    Puck,
}

/// Whether two points are the same value to the caller: `PointPicker::same`.
pub struct SamePoint<'a>(SameFn<'a>);

type SameFn<'a> = Box<dyn Fn([f64; 2], [f64; 2]) -> bool + 'a>;

impl<'a> SamePoint<'a> {
    /// The test that runs `same`.
    pub fn new(same: impl Fn([f64; 2], [f64; 2]) -> bool + 'a) -> Self {
        SamePoint(Box::new(same))
    }
}

/// Paints the image under the point into the plot rect through the content painter: `PointPicker::backdrop`.
pub struct Backdrop<'a>(BackdropFn<'a>);

type BackdropFn<'a> = Box<dyn FnOnce(&ContentPainterCx, Rect) + 'a>;

impl<'a> Backdrop<'a> {
    /// The backdrop that runs `paint`.
    pub fn new(paint: impl FnOnce(&ContentPainterCx, Rect) + 'a) -> Self {
        Backdrop(Box::new(paint))
    }
}

/// A point `[x, y]` picked on a well: x grows to the right and y downwards, as image coordinates do, in either
/// reading direction. Each axis can be mixed on its own: an arrow key or a wheel notch on a mixed axis starts from
/// where the point sits on it (the middle of its range) and leaves the other axis as it is.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(content_painter)]
pub struct PointPicker<'a> {
    #[common]
    common: Common,
    value: Bind<'a, [Mixed<f64>; 2]>,
    /// Keeps an ongoing primary point edit when bare Escape is pressed. The release still commits the picked point.
    #[prop]
    keep_primary_drag_on_escape: bool,
    /// Each axis's range with its smaller bound first.
    x: RangeInclusive<f64>,
    y: RangeInclusive<f64>,
    /// Whether the axis runs from its larger bound at the start edge (left, top) to its smaller one.
    flipped: [bool; 2],
    /// The step the point snaps to and one arrow key moves it on each axis; the default is a hundredth of the range
    /// with no snapping.
    #[prop(quantity = "step")]
    step: Option<f64>,
    /// The step of each axis, for axes that step differently (a colour area over chroma and hue); it replaces `step`.
    #[prop(quantity = "step")]
    steps: Option<[f64; 2]>,
    /// The width over the height of the image the well shows; the plot is the image fitted in the well.
    #[prop(quantity = "aspect ratio")]
    aspect: Option<f32>,
    /// The well's least side, as a plot of this height ([`PlotHeight`], in control heights) stands: a pad beside a
    /// strip's fields keeps a short plot's side rather than the room they leave; the well narrows to it in a row too
    /// short for a plot. Without one, the well stays a plot, or under [`PointPickerLeast::Grab`] narrows to the square
    /// that grabs the point.
    #[style_key]
    #[prop]
    least: Option<PlotHeight>,
    /// Hide the marker while this picker's well or thumb owns a held primary press.
    #[prop]
    hide_marker_while_pressed: bool,
    /// Paints the image under the point; without one the well shows a checkerboard.
    #[prop(func = "FnOnce(&ContentPainterCx, Rect)")]
    backdrop: Option<Backdrop<'a>>,
    /// Whether two points are the same value to the caller (two points of a quantised colour field that give the same
    /// colour). A relative move (an arrow, Page Up or Down, a wheel notch, an assistive step) that lands on a point
    /// the same as the one it started from moves on until the point differs or the axis can go no further. Without
    /// it, every distinct point differs.
    #[prop(func = "Fn([f64; 2], [f64; 2]) -> bool")]
    same: Option<SamePoint<'a>>,
    /// Whether the host's settled point acknowledges the last gesture proposal. Defaults to `same`.
    #[prop(func = "Fn([f64; 2], [f64; 2]) -> bool")]
    host_same: Option<SamePoint<'a>>,
    /// How the point is marked.
    #[prop]
    mark: PointMark,
    /// What a drag does: `Jump` moves the point to the pointer; `Relative` leaves it on a press and moves it by the
    /// pointer's travel.
    #[prop]
    drag: PointDrag,
    /// How far the point's travel stands in from the plot's edge: a puck's room (`PointPickerStyle::puck_inset`),
    /// taken from the style each pass the picker lays out, input or paints; none for the other marks.
    inset: f32,
    /// Whether wheel notches step the two axes. Enabled by default.
    #[prop]
    wheel_steps: bool,
    /// Marks the point the pointer last picked rather than the value, as long as the value stays the one the host gave
    /// back for that pick (a quantised colour field marks the click, not the centre of the snapped colour's cell). Any
    /// other value (a key step, a typed value) and a picker shown again are marked where the value is.
    #[prop]
    mark_at_pointer: bool,
    /// What else the host's value depends on besides the point (a colour area's other channels, hashed): a change of
    /// it after the pick also forgets the marked point, as a change of the point's value does.
    #[prop]
    mark_context: u64,
}

/// What a drag on a [`PointPicker`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PointDrag {
    /// The point moves to the pointer.
    #[default]
    Jump,
    /// A press does not move the point; a drag anywhere moves it by the pointer's travel.
    Relative,
}

/// The point the pointer last picked and the value the host gave back for it, for `mark_at_pointer`.
#[derive(Clone, Copy, Debug, Default)]
struct PointerMark {
    point: Option<[f64; 2]>,
    /// The value and context the host gave back for the pick.
    value: Option<([Mixed<f64>; 2], u64)>,
}

impl PointerMark {
    /// The point to mark for `value` in `context`.
    fn point_for(&self, value: &[Mixed<f64>; 2], context: u64) -> Option<[f64; 2]> {
        self.point.filter(|_| self.value.is_some_and(|(kept, key)| key == context && same_point(&kept, value)))
    }
}

/// Exact equality on each axis, with two NaNs treated as equal.
fn same_point(a: &[Mixed<f64>; 2], b: &[Mixed<f64>; 2]) -> bool {
    a.iter().zip(b).all(|(a, b)| a == b || matches!((a, b), (Mixed::Same(a), Mixed::Same(b)) if a.is_nan() && b.is_nan()))
}

impl<'a> PointPicker<'a> {
    /// The value pair at `pos` in `rect`, the picker's rect less the padding of its style, on the step grid: the plot, the two `ValueDrag`s and the settle in one
    /// function, which the drag calls, so the picker and a host that maps its own pointer (the colour HUD) share one
    /// mapping. Modifiers change nothing: the point is where the pointer is. `None` when the picker has no area.
    pub fn value_at(&self, rect: Rect, pos: Pos2) -> Option<[f64; 2]> {
        let point = self.point_at(rect, pos)?;
        Some([0, 1].map(|axis| self.settle(axis, point[axis], self.grid(axis, false))))
    }

    /// The point at `pos` in `rect`, kept in the ranges but not put on the step grid: where `mark_at_pointer` marks.
    fn point_at(&self, rect: Rect, pos: Pos2) -> Option<[f64; 2]> {
        let plot = self.plot(rect);
        let drags = [
            ValueDrag::absolute(plot.left()..plot.right(), self.along(0)),
            ValueDrag::absolute(plot.top()..plot.bottom(), self.along(1)).axis(Axis::Y),
        ];
        Some([drags[0].at(pos, false)?, drags[1].at(pos, false)?])
    }

    /// The well: a press on it moves the point there, and a drag from it follows the pointer.
    pub const WELL: PartKey = PartKey::new("well");

    /// A picker of `value` over `x` and `y`. A range written from its larger bound to its smaller (`100..=0`) puts the
    /// larger bound at the left or top edge: `0..=100` over `100..=0` is a plot with y up. An axis bound to NaN or infinity
    /// has no number to show and is treated as a mixed one.
    pub fn new(value: Bind<'a, [Mixed<f64>; 2]>, x: RangeInclusive<f64>, y: RangeInclusive<f64>) -> Self {
        let order = |range: RangeInclusive<f64>| {
            let (start, end) = (*range.start(), *range.end());
            if start > end { (end..=start, true) } else { (range, false) }
        };
        let ((x, flip_x), (y, flip_y)) = (order(x), order(y));
        PointPicker {
            common: Common::new(),
            value,
            keep_primary_drag_on_escape: false,
            x,
            y,
            flipped: [flip_x, flip_y],
            step: None,
            steps: None,
            aspect: None,
            least: None,
            hide_marker_while_pressed: false,
            backdrop: None,
            same: None,
            host_same: None,
            mark: PointMark::Cross,
            drag: PointDrag::default(),
            inset: 0.0,
            wheel_steps: true,
            mark_at_pointer: false,
            mark_context: 0,
        }
        .ltr_axis()
    }

    /// Orient the vertical axis with increasing values toward the top of the plot.
    pub fn y_up(mut self) -> Self {
        self.flipped[1] = true;
        self
    }

    fn ranges(&self) -> [&RangeInclusive<f64>; 2] {
        [&self.x, &self.y]
    }

    fn middle(&self) -> [f64; 2] {
        self.ranges().map(|range| (range.start() + range.end()) / 2.0)
    }

    /// The step set for `axis`: its own, else the picker's.
    fn set_step(&self, axis: usize) -> Option<f64> {
        self.steps.map(|steps| steps[axis]).or(self.step)
    }

    /// The step of one arrow press on `axis`.
    fn small(&self, axis: usize) -> f64 {
        let range = self.ranges()[axis];
        self.set_step(axis).unwrap_or((range.end() - range.start()) * STEP_SHARE)
    }

    /// The steps of `axis` from `value`.
    fn value_steps(&self, axis: usize, value: f64) -> ValueSteps {
        let range = self.ranges()[axis];
        let small = self.small(axis);
        ValueSteps::new(value, *range.start(), *range.end(), small, small * LARGE_STEPS)
    }

    /// The grid values snap to on `axis`: its step, or a tenth of it for a fine move; none without a step.
    fn grid(&self, axis: usize, fine: bool) -> Option<f64> {
        self.set_step(axis).filter(|step| *step > 0.0).map(|step| if fine { step / LARGE_STEPS } else { step })
    }

    /// `value` on `axis` in its range, and on `grid`.
    fn settle(&self, axis: usize, value: f64, grid: Option<f64>) -> f64 {
        let (min, max) = (*self.ranges()[axis].start(), *self.ranges()[axis].end());
        grid.map_or(value.clamp(min, max), |step| snap_to_step(value, step, min, min..=max))
    }

    /// Where the point stands on each axis: an axis that is mixed or not a finite number stands in the middle of its
    /// range.
    fn placed(&self, value: &[Mixed<f64>; 2]) -> [f64; 2] {
        let middle = self.middle();
        [0, 1].map(|axis| track::finite(value[axis].same()).unwrap_or(middle[axis]))
    }

    /// The range of `axis` as the drag reads it: from the value at the start edge to the value at the end edge.
    fn along(&self, axis: usize) -> RangeInclusive<f64> {
        let range = self.ranges()[axis];
        if self.flipped[axis] { *range.end()..=*range.start() } else { range.clone() }
    }

    /// The value of `axis` after a key that goes `toward` the end edge (1) or the start edge (-1) on screen as far as
    /// `reach`.
    fn stepped(&self, axis: usize, from: f64, toward: f64, reach: Reach, mods: MoveMods) -> f64 {
        let raises = (toward > 0.0) != self.flipped[axis];
        let axes = if axis == 0 { ValueAxes::Horizontal } else { ValueAxes::Vertical };
        let mv = match (reach, axis, raises) {
            (Reach::Step, 0, true) => NavMove::Forward,
            (Reach::Step, 0, false) => NavMove::Back,
            (Reach::Step, _, true) => NavMove::Up,
            (Reach::Step, _, false) => NavMove::Down,
            (Reach::Page, _, true) => NavMove::PageUp,
            (Reach::Page, _, false) => NavMove::PageDown,
            (Reach::Edge, _, true) => NavMove::End,
            (Reach::Edge, _, false) => NavMove::Start,
        };
        let mut steps = self.value_steps(axis, from);
        if reach == Reach::Page {
            steps.large = (steps.max - steps.min) / LARGE_STEPS;
        }
        match step_value(&steps, axes, mv, mods) {
            StepResult::Set(next) => self.settle(axis, next, self.grid(axis, mods.fine && !mods.extend)),
            _ => from,
        }
    }

    /// `axis` of `from` after `step`, stepped again while the point is the same as `from` to the caller (`same`).
    fn moved(&self, from: [f64; 2], axis: usize, step: impl Fn(f64) -> f64) -> f64 {
        let Some(SamePoint(same)) = &self.same else { return step(from[axis]) };
        step_until_changed(from[axis], step, |value| {
            let mut to = from;
            to[axis] = value;
            same(from, to)
        })
    }

    /// The axis a wheel turn steps and its new value: vertical scroll steps y and horizontal scroll x. Scrolling up
    /// moves the point up, as the Up key does, and right moves it right.
    fn wheeled(&self, wheel: &Wheel, placed: [f64; 2]) -> Option<(usize, f64)> {
        let (axis, scroll) = if wheel.scroll.y != 0.0 {
            let up = if self.flipped[1] { 1.0 } else { -1.0 };
            (1, Vec2::new(0.0, wheel.scroll.y * up))
        } else {
            let right = if self.flipped[0] { -1.0 } else { 1.0 };
            (0, Vec2::new(wheel.scroll.x * right, 0.0))
        };
        let mut turned = *wheel;
        turned.scroll = scroll;
        let notch = |from: f64| match wheel_step(&self.value_steps(axis, from), ValueAxes::Both, &turned, false) {
            StepResult::Set(next) => Some(self.settle(axis, next, self.grid(axis, wheel.mods.alt && !wheel.mods.shift))),
            _ => None,
        };
        notch(placed[axis])?;
        Some((axis, self.moved(placed, axis, |from| notch(from).unwrap_or(from))))
    }

    /// The image fitted in `well`, the picker's rect less the padding of its style, else the well; a puck's travel stands in from it by the puck's room.
    pub fn plot(&self, well: Rect) -> Rect {
        let plot = match self.aspect.filter(|aspect| aspect.is_finite() && *aspect > 0.0) {
            Some(aspect) => {
                let width = well.width().min(well.height() * aspect);
                Rect::from_center_size(well.center(), Vec2::new(width, width / aspect))
            }
            None => well,
        };
        plot.shrink(self.inset)
    }

    /// Takes the puck's room from `style` for this pass.
    fn take_inset(&mut self, style: &PointPickerStyle) {
        self.inset = if self.mark == PointMark::Puck { style.puck_inset + (reach(&style.marker) - style.own_reach).max(0.0) } else { 0.0 };
    }

    /// Where `value` stands in `plot`.
    pub fn position(&self, value: [f64; 2], plot: Rect) -> Pos2 {
        let at = |axis: usize| {
            let range = self.ranges()[axis];
            let span = range.end() - range.start();
            let share = if span > 0.0 { ((value[axis] - range.start()) / span).clamp(0.0, 1.0) as f32 } else { 0.0 };
            if self.flipped[axis] { 1.0 - share } else { share }
        };
        pos2(plot.left() + at(0) * plot.width(), plot.top() + at(1) * plot.height())
    }
}

/// How far a key moves the point along its axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// One step: an arrow.
    Step,
    /// A tenth of the range: Page Up and Page Down.
    Page,
    /// To the edge: Home and End.
    Edge,
}

/// The axis a key moves, the way on screen (1 towards the end edge, right or bottom; -1 towards the start edge) and
/// how far. The arrows step their axis, Page Up and Page Down page y, and Home and End take x to the left and right
/// edges. The picker keeps its axis order (`ltr_axis`), so its moves are the physical keys.
fn key_move(mv: NavMove) -> Option<(usize, f64, Reach)> {
    match mv {
        NavMove::Forward => Some((0, 1.0, Reach::Step)),
        NavMove::Back => Some((0, -1.0, Reach::Step)),
        NavMove::Down => Some((1, 1.0, Reach::Step)),
        NavMove::Up => Some((1, -1.0, Reach::Step)),
        NavMove::PageDown => Some((1, 1.0, Reach::Page)),
        NavMove::PageUp => Some((1, -1.0, Reach::Page)),
        NavMove::End => Some((0, 1.0, Reach::Edge)),
        NavMove::Start => Some((0, -1.0, Reach::Edge)),
        _ => None,
    }
}

/// `value` with `axis` set to `to`; the other axis stays as it is, mixed or not.
fn with_axis(value: &[Mixed<f64>; 2], axis: usize, to: f64) -> [Mixed<f64>; 2] {
    let mut next = *value;
    next[axis] = Mixed::Same(to);
    next
}

impl Component for PointPicker<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither);
    const DISABLED: DisabledLook = DisabledLook::Faded;
    type Style = PointPickerStyle;
    type Output = EditResponse<[Mixed<f64>; 2]>;

    fn style(cx: &StyleCx<'_>, key: PointPickerStyleKey) -> PointPickerStyle {
        let hit = cx.tokens.size.hit.target;
        let least = key.least.map_or(hit, |plot| (cx.control().height * plot.controls()).max(hit));
        let narrows = key.least.is_some() || cx.env::<PointPickerLeast>() == PointPickerLeast::Grab;
        let plot = Vec2::new(cx.tokens.size.plot.width, cx.tokens.size.plot.height);
        PointPickerStyle {
            // A well that narrows is at its least the square that grabs the point, or the plot side asked for, and asks
            // for a plot (`measure`); one that does not is a plot at its least.
            metrics: Metrics::new().min_size(if narrows { Vec2::splat(least) } else { plot }),
            focus: cx.focus_look(),
            thumb: cx.tokens.size.icon.md,
            marker: cx.marker(),
            puck: cx.tone(Tone::Accent),
            puck_inset: cx.tokens.space.pad.control,
            own_reach: reach(&cx.marker()),
            hit,
            narrows,
        }
    }

    /// The well takes the width its row leaves after the fields beside it, and all the room where it is alone.
    fn fills(&self) -> Option<craft_behavior::Axis> {
        Some(craft_behavior::Axis::X)
    }

    /// A host that settles a pick on a point that is the same to it (`same`: a web colour's own point for a pick inside
    /// its cell) has not changed the value under the gesture, so the drag runs on.
    fn same_value(&self, proposed: &[Mixed<f64>; 2], host: &[Mixed<f64>; 2]) -> bool {
        if same_point(proposed, host) {
            return true;
        }
        let points = (proposed.each_ref().map(Mixed::same), host.each_ref().map(Mixed::same));
        let (Some(SamePoint(same)), ([Some(px), Some(py)], [Some(hx), Some(hy)])) = (self.host_same.as_ref().or(self.same.as_ref()), points) else {
            return false;
        };
        same([*px, *py], [*hx, *hy])
    }

    /// With an aspect the well is as tall as its image at the width its row leaves it.
    fn height_follows_width(&self) -> bool {
        self.aspect.is_some_and(|aspect| aspect.is_finite() && aspect > 0.0)
    }

    /// A plot. A well that narrows (a `least` side, or [`PointPickerLeast::Grab`]) is a plot when it has the room, down
    /// to its least side (the square that grabs the point, or `least`), so a narrow column (a mixer strip's panner)
    /// takes it at the width it leaves; with an aspect it is as tall as its image at the width it is given, never taller
    /// than a plot.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // A well that does not narrow is its least size, a plot.
        if !cx.style.narrows {
            return Vec2::ZERO;
        }
        // The least size holds the padding, which the pipeline adds to what this returns.
        let padding = cx.style.metrics.padding;
        let around = Vec2::new(padding.start + padding.end, padding.top + padding.bottom);
        let least = (cx.style.metrics.min_size - around).max(Vec2::ZERO);
        let plot = Vec2::new(cx.tokens.size.plot.width, cx.tokens.size.plot.height).max(least);
        let tall_at = |width: f32| match self.aspect.filter(|aspect| aspect.is_finite() && *aspect > 0.0) {
            Some(aspect) => (width / aspect).min(plot.y),
            None => plot.y,
        };
        match cx.proposal {
            Proposal::Min => least,
            Proposal::Width(width) => {
                let width = (width - around.x).clamp(least.x, plot.x);
                Vec2::new(width, tall_at(width).max(least.y))
            }
            Proposal::Size(room) => {
                let width = (room.x - around.x).clamp(least.x, plot.x);
                Vec2::new(width, tall_at(width).max(least.y))
            }
            _ => plot,
        }
    }

    fn sense(&self) -> Sense {
        if self.wheel_steps { Sense::FOCUS | Sense::WHEEL_X | Sense::WHEEL_Y } else { Sense::FOCUS }
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        self.take_inset(cx.style);
        let rect = cx.content_rect;
        let placed = self.placed(cx.value().unwrap_or(&ALL_MIXED));
        let thumb = Rect::from_center_size(self.position(placed, self.plot(rect)), Vec2::splat(cx.style.hit));
        let sense = Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS;
        // A click on a relative picker leaves its point alone and a drag moves it by the pointer's travel, so a long hold
        // may start the drag.
        let sense = sense | if self.drag == PointDrag::Jump { Sense::SETS_ON_PRESS } else { Sense::HOLD_DRAGS };
        cx.part(Self::WELL, rect).sense(sense).value_part().cursor(CursorIcon::Crosshair).pointer_only("the arrow keys move the point");
        let thumb_sense = if self.drag == PointDrag::Jump { Sense::DRAG | Sense::SETS_ON_PRESS | Sense::TAKE_FOCUS } else { sense };
        cx.part(THUMB, thumb)
            .sense(thumb_sense)
            .priority(HitPriority::new(HitLevel::Handle, 0))
            .value_part()
            .pointer_only("the arrow keys move the point");
    }

    fn bind(&mut self) -> Option<BindMut<'_, [Mixed<f64>; 2]>> {
        Some(self.value.reborrow())
    }

    fn is_finite(value: &[Mixed<f64>; 2]) -> bool {
        value.iter().all(|value| !matches!(value, Mixed::Same(value) if !value.is_finite()))
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.take_inset(cx.style);
        let rect = cx.content_rect;
        let mut picked = None;
        for key in [THUMB, Self::WELL] {
            if self.drag == PointDrag::Jump {
                cx.follow_press(key, |pos| {
                    picked = self.point_at(rect, pos).or(picked);
                    self.value_at(rect, pos).map(Mixed::each)
                });
                continue;
            }
            let press = cx.part(key).press;
            if matches!(press.phase, PressPhase::DragStart { .. }) {
                let start = self.placed(cx.value().unwrap_or(&ALL_MIXED));
                *cx.memory::<[f64; 2]>() = start;
                cx.begin();
            }
            // A second pass sees no press event, so it cannot repeat this proposal.
            if matches!(press.phase, PressPhase::DragStart { .. } | PressPhase::Drag { .. } | PressPhase::Release { .. }) && cx.gesture().is_some() {
                let start = *cx.memory::<[f64; 2]>();
                let plot = self.plot(rect);
                let extents = [plot.width(), plot.height()];
                let next = std::array::from_fn(|axis| {
                    let range = self.ranges()[axis];
                    let sign = if self.flipped[axis] { -1.0 } else { 1.0 };
                    let sign = if axis == 1 { -sign } else { sign };
                    let rate = sign * (range.end() - range.start()) / f64::from(extents[axis].max(1.0));
                    let drag = ValueDrag::relative(rate, range.clone()).coarse(LARGE_STEPS).axis(if axis == 0 { Axis::X } else { Axis::Y });
                    Mixed::Same(drag.value(start[axis], &press, false).unwrap_or(start[axis]))
                });
                cx.propose(next);
                if matches!(press.phase, PressPhase::Release { .. }) {
                    cx.commit();
                }
            }
        }
        if self.mark_at_pointer {
            let (value, running, appeared) = (cx.value().map(|value| (*value, self.mark_context)), cx.gesture().is_some(), cx.appeared());
            // A cancelled drag puts the value back; the point it rejected is not the pointer's pick.
            let cancelled = matches!(cx.gesture(), Some(GesturePhase::Cancel));
            let mark = cx.memory::<PointerMark>();
            if appeared || cancelled {
                *mark = PointerMark::default();
            }
            if picked.is_some() && !cancelled {
                *mark = PointerMark { point: picked, value: None };
            } else if mark.point.is_some() {
                // The first value after the pick is the host's answer to it; any later change forgets the point.
                match mark.value {
                    None if !running => mark.value = value,
                    Some((kept, key)) if value.is_none_or(|(current, context)| key != context || !same_point(&kept, &current)) => {
                        *mark = PointerMark::default();
                    }
                    _ => {}
                }
            }
        }
        let phase = cx.gesture();
        let running = phase.is_some();
        if self.keep_primary_drag_on_escape {
            // Claimed Escapes belong to the held field and have no action of their own.
            while cx.take_claimed(Chord::plain(Key::Escape)) {}
            let held = [THUMB, Self::WELL].into_iter().filter_map(|part| cx.part_if_declared(part)).any(|part| {
                let phase = part.press.phase;
                phase.button_down() && phase.start().is_some_and(|start| start.button == craft_behavior::PointerButton::Primary)
            });
            if matches!(phase, Some(GesturePhase::Begin | GesturePhase::Update)) && held {
                keys::claim_primary_drag_escape(&cx.ctx, cx.id);
            }
        }
        let mut now = cx.value().cloned().unwrap_or(ALL_MIXED);
        // While a drag runs, keys, the wheel and screen-reader requests change nothing; they are still taken.
        while let Some((mv, mods)) = cx.intents().take_move() {
            let Some((axis, toward, reach)) = key_move(mv).filter(|_| !running) else { continue };
            let next = self.moved(self.placed(&now), axis, |from| self.stepped(axis, from, toward, reach, mods));
            now = with_axis(&now, axis, next);
            cx.set(now);
        }
        if self.wheel_steps {
            if running {
                let _ = cx.take_wheel();
            } else if let Some(wheel) = cx.take_value_wheel()
                && let Some((axis, next)) = self.wheeled(&wheel, self.placed(&now))
            {
                now = with_axis(&now, axis, next);
                cx.set(now);
            }
        }
        for (axis, key) in AXES.into_iter().enumerate() {
            if let Some(next) = cx.intents().take_set_value_at(key).filter(|_| !running) {
                now = with_axis(&now, axis, self.settle(axis, next, self.grid(axis, false)));
                cx.set(now);
            }
        }
        while let Some(request) = cx.intents().take_access() {
            let Some(axis) = AXES.iter().position(|key| request.target == Some((*key).into())) else { continue };
            let steps = match request.action {
                AccessAction::Increment => 1.0,
                AccessAction::Decrement => -1.0,
                _ => continue,
            };
            if !running {
                let next = self.moved(self.placed(&now), axis, |from| self.settle(axis, from + steps * self.small(axis), self.grid(axis, false)));
                now = with_axis(&now, axis, next);
                cx.set(now);
            }
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<PointPickerWords>();
        let value = cx.value().unwrap_or(&ALL_MIXED);
        let number = |axis: usize| track::finite(value[axis].same()).map(|n| cx.format().number(n, decimals_for_step(self.small(axis))));
        if let (Some(x), Some(y)) = (number(0), number(1)) {
            access.value(words.value.fill(&[("x", x.as_str()), ("y", y.as_str())]));
        }
        let label = cx.resolved.label;
        for (axis, key) in AXES.into_iter().enumerate() {
            let range = self.ranges()[axis].clone();
            let numeric = match (value[axis].same(), number(axis)) {
                (Some(n), Some(text)) => Numeric::new(*n, range).text(text),
                _ => Numeric::empty(range),
            };
            let (plain, named) = if axis == 0 { (&words.axis_x, &words.named_axis_x) } else { (&words.axis_y, &words.named_axis_y) };
            let node = access.node(key, Role::SLIDER);
            node.name = Name::Text(if label.is_empty() { plain.as_str().to_owned() } else { named.fill(&[("name", label)]) });
            node.numeric = Some(numeric.step(self.small(axis)));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        self.take_inset(cx.style);
        let painter = ui.content_painter(cx);
        let inside = painter.plot_frame(cx.content_rect);
        let plot = self.plot(cx.content_rect);
        match self.backdrop.take() {
            Some(Backdrop(paint)) => paint(&painter, plot),
            None => painter.checker(plot.intersect(inside)),
        }
        let hide_marker = self.hide_marker_while_pressed
            && [THUMB, Self::WELL].into_iter().any(|part| {
                let phase = &cx.part(part).press.phase;
                phase.button_down() && phase.start().is_some_and(|press| press.button == PointerButton::Primary)
            });
        if let Some(value) = cx.value().filter(|_| !hide_marker) {
            let pointer = cx.recall::<PointerMark>().point_for(value, self.mark_context).filter(|_| self.mark_at_pointer);
            let (center, arm) = (self.position(pointer.unwrap_or_else(|| self.placed(value)), plot), cx.style.thumb / 2.0);
            match self.mark {
                PointMark::Cross => {
                    for (from, to) in [(Vec2::new(arm, 0.0), Vec2::new(-arm, 0.0)), (Vec2::new(0.0, arm), Vec2::new(0.0, -arm))] {
                        painter.outline(&PaintShape::Path(vec![center + from, center + to]));
                    }
                }
                PointMark::Ring => ui.draw().marker(&cx.style.marker, &Marker::hollow(center)),
                PointMark::Puck => ui.draw().marker(&cx.style.marker, &Marker::filled(center, cx.style.puck.egui())),
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<[Mixed<f64>; 2]> {
        cx.edit_response()
    }
}
