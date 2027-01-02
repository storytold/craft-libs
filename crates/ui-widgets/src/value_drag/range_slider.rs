//! `RangeSlider`: a lower and an upper value on one track, with a thumb for each. The thumbs never cross. A press on a
//! thumb grabs it and a drag moves it by the pointer's travel; a press on the track moves the nearer thumb there.
//! Where the thumbs meet, the direction of the drag picks the one that moves. Each end is mixed or not on its own.
//! The Span form drags the filled interval or its end; Axis shows only the groove and labelled marks.

use super::track::{self, Along, Fill, MarkInk, MarkSpace, Marks, Press, Scale, SliderScale, ThumbRing, TrackFace, Travel};
use super::words::ValueDragWords;
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, Input, MeasureCx, Name, Numeric, PaintUi, PartsCx,
    Pointer as _, Props, Remember as _, Role, Styled as _, WordSetCx as _,
};
use crate::primitives::PaintShape;
use crate::runtime::env::Label;
use crate::runtime::focus::{ActivateKeys, FocusShape, KeepKeys, KeyUse};
use crate::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, SurfaceStyle, TextLook, TrackLook, grown};
use craft_behavior::{
    AccessAction, Flow, HitLevel, HitPriority, Metrics, Mixed, MoveMods, NavMove, PartKey, PressPhase, PressState, Sense, same_in_f32,
};
use craft_theme::Stateful;
use egui::{Pos2, Rect, Vec2};
use std::ops::RangeInclusive;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The track both thumbs ride on.
pub(crate) const TRACK: PartKey = PartKey::new("track");
/// The lower thumb.
pub(crate) const LOWER: PartKey = PartKey::new("lower");
/// The upper thumb.
pub(crate) const UPPER: PartKey = PartKey::new("upper");

/// The style of a range slider.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct RangeSliderStyle {
    /// The padding around the slider, and the least size: a control high, and none for an axis.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The labels under labelled marks.
    #[style(text)]
    pub mark_text: TextLook,
    /// The track and the part of it between the thumbs.
    pub track: TrackLook,
    /// The room marks keep.
    pub space: MarkSpace,
    /// A thumb: a flat handle.
    pub handle: Stateful<SurfaceStyle>,
    /// The ring round a thumb while a press at the pointer would move it.
    pub ring: ThumbRing,
    /// The width of a drawn thumb.
    pub thumb_width: f32,
    /// The height of a drawn thumb; a span's end handle is as high as its bar.
    pub thumb_height: f32,
    /// The length a slider asks for along its axis.
    pub length: f32,
    /// The span bar's thickness.
    pub bar_height: f32,
    /// Categorical fills, including the disabled control state.
    pub series: [Stateful<StyleColor>; 8],
}

/// The range's form: two thumbs, a filled span with an end handle, or a labelled axis without input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RangeSliderForm {
    /// Two thumbs.
    #[default]
    Thumbs,
    /// A filled bar with one end handle.
    Span,
    /// A groove and labelled marks, with no input.
    Axis,
}

/// The two ends of the range, each mixed or not.
type Pair = (Mixed<f64>, Mixed<f64>);

/// The running drag: the pair when it began and what the press moves; and the thumb moved last, which the wheel moves
/// when no thumb has focus.
#[derive(Clone, Default)]
struct Held {
    drag: Option<(Pair, Press)>,
    upper_last: bool,
}

/// The number of `end`: `None` while it is mixed or not finite.
fn number(end: &Mixed<f64>) -> Option<f64> {
    track::finite(end.same())
}

/// Whether two ends are both mixed or hold the same number at `f32` precision.
fn same_mixed_in_f32(proposed: &Mixed<f64>, host: &Mixed<f64>) -> bool {
    match (proposed, host) {
        (Mixed::Same(proposed), Mixed::Same(host)) => same_in_f32(*proposed, *host),
        _ => proposed == host,
    }
}

/// The thumbs as drawn, in order and inside the range. An end with no number sits at its end of the range, so both
/// thumbs stay free to move.
fn placed(scale: &Scale, (lower, upper): &Pair) -> (f64, f64) {
    match (number(lower), number(upper)) {
        (Some(a), Some(b)) => {
            let (a, b) = (scale.place(a), scale.place(b));
            if a <= b { (a, b) } else { (b, a) }
        }
        (a, b) => (a.map_or(scale.min, |a| scale.place(a)), b.map_or(scale.max, |b| scale.place(b))),
    }
}

/// `pair` with the thumb `upper` set to `value`; the other end keeps what it was, mixed or not.
fn with((lower, upper_end): Pair, upper: bool, value: f64) -> Pair {
    if upper { (lower, Mixed::Same(value)) } else { (Mixed::Same(value), upper_end) }
}

/// The key of a thumb.
fn key_of(upper: bool) -> PartKey {
    if upper { UPPER } else { LOWER }
}

/// A range slider over `range`.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct RangeSlider<'a> {
    #[common]
    common: Common,
    value: Bind<'a, (Mixed<f64>, Mixed<f64>)>,
    range: RangeInclusive<f64>,
    /// The change of one arrow press, and the stops the values snap to; the default is a hundredth of the range and
    /// no stops.
    #[prop(quantity = "step")]
    step: Option<f64>,
    /// How positions along the track map to values.
    #[prop]
    scale: SliderScale,
    /// Whether the part of the track between the thumbs is filled.
    #[prop]
    fill: bool,
    marks: Marks,
    /// The look of the groove ([`RangeSlider::track_face`]).
    track_face: Option<TrackFace<'a>>,
    /// The range's form; two thumbs by default.
    #[prop]
    #[style_key]
    form: RangeSliderForm,
    /// The least distance between ends. A mixed or non-finite end counts as standing at its end of the range.
    /// An edit must keep the minimum distance from there. Infeasible edits leave the values unchanged.
    /// A feasible end edit can repair a short span. A minimum larger than the range permits no edit.
    #[prop(quantity = "span")]
    min_span: Option<f64>,
    /// Fills from the categorical data series.
    #[prop]
    series: Option<usize>,
    /// Tooltip and value text of the bar.
    #[prop(into)]
    readout: Option<Label>,
}

impl<'a> RangeSlider<'a> {
    /// A range slider of `value`, lower end first, over `range`. An end that is mixed shows a blank thumb at its end of
    /// the range; a key, the wheel or a drag on one thumb gives that end a number and leaves the other as it was. An end
    /// bound to NaN or infinity has no number to show and is treated as a mixed one. Dragging the body requires two
    /// finite ends.
    pub fn new(value: Bind<'a, (Mixed<f64>, Mixed<f64>)>, range: RangeInclusive<f64>) -> Self {
        RangeSlider {
            common: Common::new(),
            value,
            range,
            step: None,
            scale: SliderScale::Linear,
            fill: true,
            marks: Marks::default(),
            track_face: None,
            form: RangeSliderForm::Thumbs,
            min_span: None,
            series: None,
            readout: None,
        }
    }

    /// Paints the groove with `face`, a component shown as the look of the track. The fill is not drawn over it. A face
    /// paints left to right in either direction, so the slider keeps its axis's left-to-right order under a
    /// right-to-left interface ([`Props::ltr_axis`]) and its thumbs stay over the part of the face their values name.
    pub fn track_face(mut self, face: TrackFace<'a>) -> Self {
        self.track_face = Some(face);
        self.ltr_axis()
    }

    /// Values a thumb snaps to when a drag brings it near, drawn as marks under the track; see [`Slider::marks`].
    ///
    /// [`Slider::marks`]: super::Slider::marks
    pub fn marks(mut self, marks: &[f64]) -> Self {
        self.marks.set(marks);
        self
    }

    /// `count + 1` evenly spaced ticks under the track, none for 0. The thumb does not snap to them.
    pub fn ticks(mut self, count: usize) -> Self {
        self.marks.ticks = count;
        self
    }

    /// [`RangeSlider::marks`] at the values, each with a caption centred under its mark. The slider is taller by one
    /// caption line, and at least as wide as the captions need to sit apart with a gap between them.
    pub fn marks_labelled<L: Into<Label>>(mut self, marks: impl IntoIterator<Item = (f64, L)>) -> Self {
        self.marks.set_labelled(marks);
        self
    }

    fn track_scale(&self) -> Scale {
        Scale::new(&self.range, self.step, self.scale)
    }

    /// The track in `rect` for thumbs of `style`, less the room of the mark labels.
    fn along(&self, rect: Rect, style: &RangeSliderStyle, flow: Flow) -> Along {
        Along {
            area: self.marks.area(rect, &style.track, craft_behavior::Axis::X, flow.is_rtl()),
            flow,
            thumb: style.thumb_width,
            across: style.thumb_height,
            axis: craft_behavior::Axis::X,
        }
    }

    /// The ends the next interaction starts from: the binding's, each mixed or not; both mixed without one.
    fn current(cx: &Cx<'_, Self>) -> Pair {
        cx.value().cloned().unwrap_or((Mixed::Mixed, Mixed::Mixed))
    }

    /// Constrained ends keep their own identity even when their supplied ordering violates the minimum.
    fn shown(&self, scale: &Scale, pair: &Pair) -> (f64, f64) {
        if self.min_span.is_some() {
            (number(&pair.0).map_or(scale.min, |value| scale.place(value)), number(&pair.1).map_or(scale.max, |value| scale.place(value)))
        } else {
            placed(scale, pair)
        }
    }

    /// A feasible interval for one end. The stationary end must itself be in range: editing one end cannot repair
    /// the other. A stationary end with no number counts from its end of the range, and the minimum span still applies.
    /// Without a requested minimum, mixed and unordered values keep the two-thumb placement policy.
    fn bounds(&self, scale: &Scale, pair: &Pair, upper: bool) -> Option<(f64, f64)> {
        let Some(minimum) = self.min_span else {
            let pair = placed(scale, pair);
            return Some(if upper { (pair.0, scale.max) } else { (scale.min, pair.1) });
        };
        let minimum = minimum.max(0.0);
        let fixed = if upper { number(&pair.0).unwrap_or(scale.min) } else { number(&pair.1).unwrap_or(scale.max) };
        if fixed < scale.min || fixed > scale.max || minimum > scale.span() {
            return None;
        }
        // Among large values the sum can round back onto the fixed end or near it: the next number is the least span then.
        // An error too small to matter stays, so a span of just the minimum is still one.
        let short = |limit: f64| (limit - fixed).abs() < minimum * 0.99;
        let bounds = if upper {
            let low = fixed + minimum;
            (if short(low) { low.next_up() } else { low }, scale.max)
        } else {
            let high = fixed - minimum;
            (scale.min, if short(high) { high.next_down() } else { high })
        };
        (bounds.0 <= bounds.1).then_some(bounds)
    }

    fn step_end(&self, cx: &mut Cx<'_, Self>, scale: &Scale, upper: bool, mv: NavMove, mods: MoveMods) {
        let pair = Self::current(cx);
        let shown = self.shown(scale, &pair);
        let value = if upper { shown.1 } else { shown.0 };
        if let Some(bounds) = self.bounds(scale, &pair, upper)
            && let Some(next) = scale.stepped(value, bounds, mv, mods)
        {
            cx.set(with(pair, upper, next));
        }
    }

    /// Applies the `SetValue` requests on both ends. One during a drag is dropped.
    fn take_set_values(&self, cx: &mut Cx<'_, Self>, scale: &Scale, running: bool) {
        for upper in [false, true] {
            let key = if self.form == RangeSliderForm::Span && !upper { TRACK } else { key_of(upper) };
            if let Some(next) = cx.intents().take_set_value_at(key).filter(|_| !running) {
                let pair = Self::current(cx);
                if let Some((low, high)) = self.bounds(scale, &pair, upper) {
                    cx.set(with(pair, upper, scale.snap(next).clamp(low, high)));
                }
            }
        }
    }

    /// Whether a body may translate two finite ends without repairing the span. End edits can still repair a short span.
    fn movable_span(&self, scale: &Scale, pair: &Pair) -> bool {
        let (Some(lower), Some(upper)) = (number(&pair.0), number(&pair.1)) else { return false };
        let (lower, upper) = if self.min_span.is_some() { (lower, upper) } else { placed(scale, pair) };
        self.bounds(scale, pair, true).is_some_and(|(low, high)| upper >= low && upper <= high)
            && self.bounds(scale, pair, false).is_some_and(|(low, high)| lower >= low && lower <= high)
    }
}

impl Component for RangeSlider<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither);
    type Style = RangeSliderStyle;
    type Output = EditResponse<(Mixed<f64>, Mixed<f64>)>;

    fn style(cx: &StyleCx<'_>, key: RangeSliderStyleKey) -> RangeSliderStyle {
        let control = cx.control();
        let height = if key.form == RangeSliderForm::Axis { 0.0 } else { control.height };
        RangeSliderStyle {
            metrics: Metrics::new().min_size(Vec2::new(0.0, height)),
            focus: cx.focus_look(),
            mark_text: track::mark_text(cx),
            track: cx.track(),
            space: MarkSpace::new(cx),
            handle: track::handle(cx),
            ring: ThumbRing::new(cx),
            thumb_width: cx.tokens.size.handle.sm,
            thumb_height: track::knob_size(cx, craft_behavior::Axis::X).y,
            length: cx.tokens.size.length.track,
            bar_height: cx.tokens.size.handle.sm,
            series: std::array::from_fn(|i| cx.track_fill(cx.color(cx.tokens.color.data.series[i]))),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        self.marks.lay_out(&cx.style.mark_text, cx.style.space, |label| cx.env.resolve(label), |run| track::label_measure(&cx.layout(run)));
        // Over its labels a slider keeps a control's height, so its groove lies on the line of a field beside it.
        let style = cx.style;
        let groove = track::grown_groove(cx.tokens, &style.track, self.track_face.is_some());
        let height = match self.form {
            RangeSliderForm::Axis => style.track.thickness,
            RangeSliderForm::Span => cx.icon().max(style.metrics.min_size.y).max(grown(style.bar_height, cx.tokens.size.handle.sm)),
            RangeSliderForm::Thumbs => cx.icon().max(style.metrics.min_size.y).max(style.thumb_height).max(groove),
        };
        let labels = self.marks.least_width(&self.track_scale());
        Vec2::new(cx.style.length.max(labels), height + self.marks.below(&cx.style.track, craft_behavior::Axis::X))
    }

    /// The vertical wheel only while focused or armed (`Sense::WHEEL_Y_FOCUSED`), which no scope frees, since a wheel
    /// over the track has no one thumb to step: it steps the focused one.
    fn sense(&self) -> Sense {
        Sense::WHEEL_Y_FOCUSED
    }

    /// The track, and a thumb each that is its own Tab stop and takes the arrow keys.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        if self.form == RangeSliderForm::Axis {
            return;
        }
        self.marks.lay_out(&cx.style.mark_text, cx.style.space, |label| cx.env.resolve(label), |run| track::label_measure(&cx.layout(run)));
        let scale = self.track_scale();
        let along = self.along(cx.content_rect, cx.style, cx.flow);
        let pair = cx.value().cloned().unwrap_or((Mixed::Mixed, Mixed::Mixed));
        let (lower, upper) = self.shown(&scale, &pair);
        if self.form == RangeSliderForm::Span {
            let xs = [lower, upper].map(|value| along.at(scale.position(value)));
            let bar = Rect::from_x_y_ranges(xs[0].min(xs[1])..=xs[0].max(xs[1]), along.area.y_range());
            for (key, rect) in [(TRACK, bar), (UPPER, along.thumb_rect(scale.position(upper)))] {
                let part = cx.part(key, rect).sense(Sense::DRAG | Sense::TAKE_FOCUS).focus_shape(FocusShape::Rect).value_part().focusable();
                let part = if key == UPPER { part.priority(HitPriority::new(HitLevel::Handle, 0)) } else { part };
                if let Some(readout) = &self.readout {
                    part.tooltip(readout.clone());
                }
            }
            return;
        }
        if self.track_face.is_some() {
            cx.part(track::GROOVE, track::ramp_rect(&cx.style.track, along));
        }
        cx.part(TRACK, along.area).sense(Sense::CLICK | Sense::DRAG).value_part().pointer_only("the arrow keys step the focused thumb");
        for (key, value) in [(LOWER, lower), (UPPER, upper)] {
            cx.part(key, along.thumb_rect(scale.position(value)))
                .sense(Sense::DRAG | Sense::TAKE_FOCUS)
                .priority(HitPriority::new(HitLevel::Handle, 0))
                .focus_shape(FocusShape::Rect)
                .value_part()
                .focusable();
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, (Mixed<f64>, Mixed<f64>)>> {
        Some(self.value.reborrow())
    }

    /// A host that keeps the ends in `f32` writes the proposal back rounded to it: that is the gesture's own value.
    fn same_value(&self, proposed: &Pair, host: &Pair) -> bool {
        same_mixed_in_f32(&proposed.0, &host.0) && same_mixed_in_f32(&proposed.1, &host.1)
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.form == RangeSliderForm::Axis {
            return;
        }
        let scale = self.track_scale();
        let along = self.along(cx.content_rect, cx.style, cx.flow);
        let rtl = cx.flow.is_rtl();
        let length = along.length().max(1.0);
        let marks = &self.marks;
        let snap = |position: f64| marks.snapped(&scale, length, position);
        // Thumbs follow the pointer's position along the track, in positions 0 to 1.
        let travel = Travel { track: along.travel().min..along.travel().max, units: 0.0..=1.0, rtl, axis: craft_behavior::Axis::X };
        let pick = along.pick(true);
        let thumbs_at = |pair: &Pair| {
            let (lower, upper) = self.shown(&scale, pair);
            [lower, upper].map(|value| along.at(scale.position(value)))
        };
        let press_at = |pair: &Pair, x: f32| pick.press(&thumbs_at(pair), x);
        // The ends a press gives: the thumb it moves, kept between the other thumb and the end of the range, or both
        // thumbs of a span, which keep their distance inside the range.
        let moved = |from: &Pair, press: Press, state: &PressState, fine: bool| -> Option<Pair> {
            let (origin, pos) = track::pointer(state)?;
            let pair = self.shown(&scale, from);
            let value_at = |position: f64| scale.snap(scale.at_position(position));
            if press == Press::Span {
                if !self.movable_span(&scale, from) {
                    return None;
                }
                let position = travel.value(press, scale.position(pair.0), state, fine)?;
                let width = pair.1 - pair.0;
                let lower = value_at(position).min(scale.max - width).max(scale.min);
                return Some((Mixed::Same(lower), Mixed::Same((lower + width).min(scale.max))));
            }
            let upper = press.thumb(origin.x, pos.x)? == 1;
            let position = travel.value(press, scale.position(if upper { pair.1 } else { pair.0 }), state, fine)?;
            let value = snap(position).unwrap_or_else(|| value_at(position));
            let (low, high) = self.bounds(&scale, from, upper)?;
            Some(with(*from, upper, value.clamp(low, high)))
        };
        // Drag proposals are absolute from the captured pair and origin, including on a repeated pass.
        for key in [LOWER, UPPER, TRACK] {
            let Some(press) = cx.part_if_declared(key).map(|part| part.press) else { continue };
            match press.phase {
                PressPhase::DragStart { start, pos, .. } => {
                    let from = Self::current(cx);
                    let picked = if self.form == RangeSliderForm::Span {
                        match key {
                            TRACK => Some(Press::Span),
                            UPPER => Some(Press::Grab(1)),
                            _ => None,
                        }
                    } else {
                        press_at(&from, start.origin.x)
                    };
                    let begin = picked != Some(Press::Span) || self.movable_span(&scale, &from);
                    if let Some(picked) = picked {
                        let xs = thumbs_at(&from);
                        // A span focuses the thumb nearer the press.
                        let thumb = picked.thumb(start.origin.x, pos.x).or_else(|| {
                            (picked == Press::Span).then(|| usize::from((start.origin.x - xs[0]).abs() > (start.origin.x - xs[1]).abs()))
                        });
                        let held = cx.memory::<Held>();
                        held.drag = begin.then_some((from, picked));
                        if self.form == RangeSliderForm::Span {
                            held.upper_last = key == UPPER;
                            cx.focus_part(key);
                        } else if let Some(thumb) = thumb {
                            held.upper_last = thumb == 1;
                            cx.focus_part(key_of(thumb == 1));
                        }
                    }
                    if begin {
                        cx.begin();
                    }
                }
                PressPhase::Drag { .. } => {
                    if let Some((from, picked)) = cx.memory::<Held>().drag
                        && let Some(next) = moved(&from, picked, &press, true)
                    {
                        cx.propose(next);
                    }
                }
                PressPhase::Release { start, click, .. } => {
                    if cx.gesture().is_some() {
                        if let Some((from, picked)) = cx.memory::<Held>().drag
                            && let Some(next) = moved(&from, picked, &press, true)
                        {
                            cx.propose(next);
                        }
                        cx.commit();
                    } else if click && cx.part_presses(key) < 2 && self.form == RangeSliderForm::Thumbs {
                        // A press on the track moves the nearer thumb there; a click on a thumb or the span between
                        // them changes nothing, and one on the span focuses the nearer thumb.
                        let from = Self::current(cx);
                        match press_at(&from, start.origin.x) {
                            Some(jump @ Press::Jump(thumb)) => {
                                if let Some(next) = moved(&from, jump, &press, false) {
                                    cx.set(next);
                                    cx.focus_part(key_of(thumb == 1));
                                }
                            }
                            Some(Press::Span) => {
                                let xs = thumbs_at(&from);
                                cx.focus_part(key_of((start.origin.x - xs[0]).abs() > (start.origin.x - xs[1]).abs()));
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        // A running drag is one edit: keys, the wheel and SetValue wait for it.
        let running = cx.gesture().is_some();
        let focused = cx
            .active_part()
            .filter(|part| part.key == LOWER || part.key == UPPER || (self.form == RangeSliderForm::Span && part.key == TRACK))
            .map(|part| part.key == UPPER);
        let wheel = if running {
            let _ = cx.take_wheel();
            None
        } else {
            cx.take_value_wheel()
        };
        let lower_key = if self.form == RangeSliderForm::Span { TRACK } else { LOWER };
        while let Some(request) = cx.intents().take_access_where(|request| {
            matches!(request.action, AccessAction::Increment | AccessAction::Decrement)
                && (request.target == Some(lower_key.into()) || request.target == Some(UPPER.into()))
        }) {
            if !running {
                let upper = request.target == Some(UPPER.into());
                let mv = if request.action == AccessAction::Increment { NavMove::Forward } else { NavMove::Back };
                self.step_end(cx, &scale, upper, mv, MoveMods::PLAIN);
            }
        }
        while let Some((mv, mut mods)) = cx.intents().take_move() {
            if let (Some(upper), false) = (focused, running) {
                let upper = if self.form == RangeSliderForm::Span {
                    let upper = mods.extend;
                    // Shift chooses an end instead of enlarging the step.
                    mods.extend = false;
                    upper
                } else {
                    upper
                };
                self.step_end(cx, &scale, upper, mv, mods);
            }
        }
        if let Some(wheel) = wheel {
            let upper = focused.unwrap_or(cx.memory::<Held>().upper_last);
            let pair = Self::current(cx);
            let shown = self.shown(&scale, &pair);
            let value = if upper { shown.1 } else { shown.0 };
            if let Some(bounds) = self.bounds(&scale, &pair, upper)
                && let Some(next) = scale.wheeled(value, bounds, &wheel, rtl, None)
            {
                cx.set(with(pair, upper, next));
            }
        }
        self.take_set_values(cx, &scale, running);
    }

    fn value_text(&self, cx: &Cx<'_, Self>) -> Option<String> {
        if self.form == RangeSliderForm::Axis {
            return None;
        }
        self.readout.as_ref().map(|readout| cx.env.resolve(readout).as_str().to_owned()).or_else(|| self.word_value(&Self::current(cx), cx))
    }

    /// The pair as "from to to"; `None` while either end has no number.
    fn word_value(&self, pair: &Pair, cx: &Cx<'_, Self>) -> Option<String> {
        let (lower, upper) = (number(&pair.0)?, number(&pair.1)?);
        let scale = self.track_scale();
        let (from, to) = if self.min_span.is_some() { (lower, upper) } else { placed(&scale, pair) };
        let units = cx.env.units();
        let words = cx.words::<ValueDragWords>();
        Some(words.range.fill(&[("from", scale.text(&units, from).as_str()), ("to", scale.text(&units, to).as_str())]))
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if self.form == RangeSliderForm::Axis {
            return;
        }
        let scale = self.track_scale();
        let words = cx.words::<ValueDragWords>();
        let pair = Self::current(cx);
        let shown = self.shown(&scale, &pair);
        let label = cx.resolved.label;
        for (word, upper) in [(&words.lower, false), (&words.upper, true)] {
            let span = self.form == RangeSliderForm::Span;
            let key = if span && !upper { TRACK } else { key_of(upper) };
            let node = access.node(key, Role::SLIDER);
            node.name = if span {
                Name::Text(if upper { words.end.fill(&[("name", label)]) } else { label.to_owned() })
            } else if label.is_empty() {
                Name::Text(word.as_str().to_owned())
            } else {
                Name::Joined(vec![label.to_owned(), word.as_str().to_owned()])
            };
            let bounds = self.bounds(&scale, &pair, upper);
            let (low, high) = bounds.unwrap_or((scale.min, scale.max));
            let end = if upper { &pair.1 } else { &pair.0 };
            let mut numeric = match number(end) {
                Some(value) => Numeric::new(
                    if self.min_span.is_some() {
                        value
                    } else if upper {
                        shown.1
                    } else {
                        shown.0
                    },
                    low..=high,
                ),
                None => Numeric::empty(low..=high),
            };
            // An end with no place that keeps the least span cannot move, so it offers neither steps nor SetValue. One
            // whose only place is where it stands offers no SetValue either.
            let movable = bounds.is_some_and(|(low, high)| low < high || number(end).is_none_or(|value| value < low || value > high));
            if bounds.is_some() {
                numeric = numeric.step(scale.small());
            }
            numeric = numeric.settable(movable);
            if span && !upper {
                numeric.text = self.value_text(cx);
            }
            node.numeric = Some(numeric);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let flow = cx.flow;
        let scale = self.track_scale();
        let along = self.along(cx.content_rect, style, flow);
        let pair = Self::current(cx);
        let (lower, upper) = self.shown(&scale, &pair);
        let fill_color = self.series.map_or(&style.track.filled, |i| &style.series[i % style.series.len()]);
        if self.form != RangeSliderForm::Thumbs {
            let draw = ui.draw();
            if self.form == RangeSliderForm::Axis {
                track::paint(&draw, &style.track, along, cx.resolve(&style.track.unfilled), None);
            } else {
                let xs = [lower, upper].map(|value| along.at(scale.position(value)));
                let bar = Rect::from_center_size(
                    Pos2::new((xs[0] + xs[1]) / 2.0, along.area.center().y),
                    Vec2::new((xs[1] - xs[0]).abs(), style.bar_height),
                );
                draw.fill(&PaintShape::Rect(bar, style.track.radius), cx.resolve(fill_color));
                let state = cx.core.part_state_lit(UPPER.into(), cx.hover_pos(UPPER).is_some());
                let handle = state.resolve(&style.handle);
                let end = Rect::from_center_size(Pos2::new(xs[1], along.area.center().y), Vec2::new(style.thumb_width, style.bar_height));
                draw.surface_styled(end, &handle);
            }
            let ink = MarkInk { marks: cx.resolve(&style.track.mark_color), labels: cx.resolve(&style.mark_text.color), text: &style.mark_text };
            track::paint_marks(&draw, &style.track, &self.marks, &scale, along, cx.content_rect, &ink);
            return;
        }
        let faced = match &self.track_face {
            Some(face) => {
                face.paint(ui);
                true
            }
            None => false,
        };
        let draw = ui.draw();
        let thumbs = [(LOWER, lower, &pair.0), (UPPER, upper, &pair.1)]
            .map(|(key, value, end)| (key, along.centre(scale.position(value)), number(end).is_some()));
        if !faced {
            let reach = |value: f64| along.reach(scale.position(value));
            let both = thumbs[0].2 && thumbs[1].2;
            let fill = (both && self.fill).then(|| Fill { color: cx.resolve(fill_color), from: reach(lower), to: reach(upper) });
            track::paint(&draw, &style.track, along, cx.resolve(&style.track.unfilled), fill);
        }
        let ink = MarkInk { marks: cx.resolve(&style.track.mark_color), labels: cx.resolve(&style.mark_text.color), text: &style.mark_text };
        track::paint_marks(&draw, &style.track, &self.marks, &scale, along, cx.content_rect, &ink);
        let running = cx.gesture().and_then(|_| cx.recall::<Held>().drag.map(|(_, press)| press));
        let hovered = [LOWER, UPPER, TRACK]
            .into_iter()
            .find_map(|part| cx.hover_pos(part))
            .and_then(|at| along.pick(true).press(&thumbs.map(|(_, centre, _)| centre.x), at.x));
        for (i, (key, centre, _)) in thumbs.into_iter().enumerate() {
            let state = cx.core.part_state_lit(key.into(), track::lit(running, hovered, i));
            let (handle, ring) = (state.resolve(&style.handle), state.resolve(&style.ring.color));
            let drawn = Rect::from_center_size(centre, Vec2::new(style.thumb_width, style.thumb_height));
            style.ring.paint_round(&draw, drawn, handle.radius, ring);
            draw.surface_styled(drawn, &handle);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<(Mixed<f64>, Mixed<f64>)> {
        cx.edit_response()
    }
}
