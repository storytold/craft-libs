//! `Slider`: a thumb on a track over an `f64` range. A press on the thumb grabs it and a drag moves it by the pointer's
//! travel. Track presses follow [`TrackPress`], including when a mixed value has no thumb. Arrows, the wheel and
//! AccessKit step the value; a double click or the reset intent restores the binding's reset value. The vertical wheel
//! steps it while it is focused or armed, so a panel scrolls over it; inside a `WheelScope::Free` scope (an adjustment
//! dialog) without focus too. The track maps positions to values through a [`SliderScale`], linear by default.

use super::track::{self, Along, Committed, Fill, MarkInk, MarkSpace, Marks, Press, Scale, SliderScale, ThumbRing, TrackFace, Travel};
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, Input, MeasureCx, Numeric, PaintUi, PartsCx, Pointer as _,
    Props, Remember as _, Role, Styled as _, Tooltip, Validity,
};
use crate::pickers::hover_preview;
use crate::primitives::PaintShape;
use crate::runtime::env::Label;
use crate::runtime::focus::{ActivateKeys, KeepKeys, KeyUse};
use crate::runtime::keys::{ScalarKeyPolicy, ScalarRow, register_scalar};
use crate::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, SurfaceStyle, TextLook, TrackLook};
use crate::text::NumberStepper;
use crate::text::number::{MOST_WHEEL_NOTCHES, ladder_steps, walk_notches};
use craft_behavior::intent::{MoveMods, NavMove};
use craft_behavior::nav::{StepResult, ValueAxes, WheelRule, step_value, wheel_notches};
use craft_behavior::{Axis, Flow, HitLevel, HitPriority, Metrics, PartKey, PressPhase, Proposal, Sense, WheelPhase};
use craft_theme::{KnobShape, Rgba, Stateful};
use egui::{Pos2, Rect, Vec2};
use std::ops::RangeInclusive;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The track the thumb rides on.
pub(crate) const TRACK: PartKey = PartKey::new("track");

/// The style of a slider.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SliderStyle {
    /// The padding around the slider, and the least size: a control high.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The labels under labelled marks.
    #[style(text)]
    pub mark_text: TextLook,
    /// The track and the part of it from the start edge to the thumb.
    pub track: TrackLook,
    /// The hairline around a recessed fader groove, outside the groove's measured span: its colour and width.
    pub rail_edge: Option<(StyleColor, f32)>,
    /// The room marks keep.
    pub space: MarkSpace,
    /// The thumb: the theme's knob. A cap or a tab takes `cap`.
    pub knob: Stateful<SurfaceStyle>,
    /// Whether a line crosses the middle of the thumb, as on a tab: the theme's knob, round for a dot over a picture.
    /// The size is `thumb`, and the corners and the edge are `knob`'s. A cap or a tab always has the line.
    pub shape: KnobShape,
    /// The ring round the thumb while a press at the pointer would move it.
    pub ring: ThumbRing,
    /// The size of the drawn thumb.
    pub thumb: Vec2,
    /// The size of the drawn thumb by the tokens.
    #[style(closed = "it is what `thumb` starts from, which tells a thumb an adjustment enlarged")]
    own_thumb: Vec2,
    /// Extra room on either end of a short cap for grabbing it.
    pub grab: Vec2,
    /// The thickness of a colour channel's band, the track face over a triangle pointer: `size.ramp.bar`.
    #[style(closed = "the slider is as high as a control, which has the room for the token's band and the pointer under it")]
    band: f32,
    /// The length a slider asks for along its axis. A horizontal one is shorter where a row shrinks it.
    pub length: f32,
    /// The lines at the ends of a trimmed span.
    pub trim: StyleColor,
    /// The knob of a `SliderThumb::Cap` or `SliderThumb::Tab`, filled in the accent while pressed.
    pub cap: Stateful<SurfaceStyle>,
    /// The three grip lines of a ridged cap ([`SliderCapLook`]); `None` draws a tab's centre line.
    pub grip: Option<track::CapGrip>,
}

/// The running drag: where the thumb was along the track when it began, and what the press moves.
#[derive(Clone, Default)]
struct Held {
    from: f64,
    press: Option<Press>,
}

/// The edit target of the last pass; `seen` is false before the first one. `dead` marks a press that was open when the
/// target changed, until it ends.
#[derive(Clone, Default)]
struct Target {
    seen: bool,
    key: Option<egui::IdSalt>,
    dead: bool,
}

/// The one zero-origin model grid both input policies land on: rounded to `step` from zero, then clamped to `bounds`.
/// A step that is not finite and positive selects no grid.
fn model_grid_landing(value: f64, step: f64, bounds: (f64, f64)) -> Option<f64> {
    if !(step.is_finite() && step > 0.0) {
        return None;
    }
    let ticks = value / step;
    // A quantum below the value's representable resolution need not produce an infinite intermediate.
    let landed = if ticks.is_finite() { ticks.round() * step } else { value };
    let landed = if landed.is_finite() { landed } else { value };
    // Overflow reaches the finite bound; NaN has the same deterministic minimum landing as the key policy.
    Some(if landed.is_nan() { bounds.0 } else { landed.clamp(bounds.0, bounds.1) })
}

/// How much of a slider's track is filled.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum SliderFill {
    /// No fill.
    None,
    /// From the start edge to the thumb.
    #[default]
    Start,
    /// From a value to the thumb, with a mark at the value; from the bottom on a vertical track.
    From(f64),
}

/// A slider over `range`.
///
/// A mixed value shows the track without a thumb or a fill until an edit gives it a value.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Slider<'a> {
    #[common]
    common: Common,
    value: Bind<'a, f64>,
    range: RangeInclusive<f64>,
    /// The change of one arrow press, and the stops the value snaps to; the default is a hundredth of the range and
    /// no stops.
    #[prop(quantity = "step")]
    step: Option<f64>,
    /// Where keys, accessibility actions and the wheel step from the current value. The direction is 1 or -1;
    /// the magnitude counts steps. A ladder steps in that direction without wrapping. The callback is also
    /// queried for the available accessibility actions.
    /// It takes precedence over the fixed key and wheel steps. Pointer placement, including snapping,
    /// still uses the track's scale.
    #[prop(func = "Fn(f64, i32, f64) -> f64")]
    stepper: Option<NumberStepper<'a>>,
    /// How positions along the track map to values.
    #[prop]
    scale: SliderScale,
    /// The axis the track runs along: `Y` runs it bottom to top (not mirrored by right-to-left), the thumb travels
    /// vertically and Up and Page Up raise the value.
    #[style_key]
    #[prop]
    axis: craft_behavior::flow::Axis,
    /// Which part of the track is filled: none, from the start edge to the thumb, or from a value to the thumb.
    #[prop]
    fill: SliderFill,
    /// The colour from data or channel that inks the fill, in place of the track's filled ink, for this slider over
    /// the app's `TrackFill`. A disabled slider keeps the disabled fill.
    #[prop]
    hue: Option<crate::style::Hue>,
    /// The shape of the thumb.
    #[style_key]
    #[prop]
    thumb: SliderThumb,
    /// The range's end and its start are the same value (a hue): a host that writes the end back as the start has not
    /// changed the value under a drag.
    #[prop(vis = "pub(crate)")]
    wraps: bool,
    marks: Marks,
    fallback_marks: Option<Marks>,
    /// The marks shown when the full set's labels overlap: the last `parts`' thinning.
    thinned: Option<Marks>,
    /// `parts` ran without a value this pass, so the pass has no thumb part, also after an edit gave the slider a value.
    thumbless: bool,
    /// The change of one wheel notch where it is coarser than the step (an offset of 0.0001 steps that wants 0.01 a
    /// notch); the step by default. Shift and Alt scale it as they scale the step. A logarithmic track with no step
    /// moves along the track and ignores it. A custom stepper also overrides it.
    #[prop(quantity = "step")]
    wheel_step: Option<f64>,
    /// Shift+Arrow steps finely like Alt+Arrow and Ctrl+Arrow (Command on macOS) takes a large step.
    /// Off by default. Only the regular value arrows change. An explicit step still snaps values to its grid.
    #[prop]
    shift_fine_arrows: bool,
    /// When a press on the track sets the value. The default is on release or drag.
    /// This leaves thumb, keyboard, wheel and editor input unchanged.
    #[prop]
    track_press: TrackPress,
    /// Optional independent vertical-key and accessibility nudges. None keeps the existing key behavior.
    #[prop]
    key_policy: Option<ScalarKeyPolicy>,
    /// Whether Page Up/Down step this slider. Numeric popup hosts may keep them inert.
    #[prop(vis = "pub(crate)")]
    page_keys: bool,
    /// A SliderField declares the full real row; its child must not register a competing track-only row.
    scalar_delegate: bool,
    /// What the value belongs to, from a SliderField's edit target. When the target changes during a drag, the drag
    /// ends with `CancelReason::HostChanged` and the rest of the press changes nothing, even when the two values are
    /// equal. A wheel run ends the same way, with the rest of its wheel gesture.
    #[prop(vis = "pub(crate)")]
    edit_target: Option<egui::IdSalt>,
    /// Reports a completed primary pointer interaction to the composite that owns this slider.
    #[prop(vis = "pub(crate)")]
    pointer_release: Option<&'a mut bool>,
    /// Reports to the composite that owns this slider that a key, a step or an assistive edit set the value in this pass.
    /// A set of the value that the slider already has counts, and one that the slider or its binding refuses does not.
    #[prop(vis = "pub(crate)")]
    value_set: Option<&'a mut bool>,
    /// Continuous pointer fine/coarse bindings. Keyboard, wheel and accessibility steps are independent.
    #[prop]
    pointer_modifiers: craft_behavior::DragModifiers,
    /// Whether pointer edits snap to nearby marks. Defaults to true.
    /// Set to false to keep the printed scale without attracting the thumb.
    #[prop]
    snap_to_marks: bool,
    /// Optional zero-origin model grid for thumb/track pointer values only. None keeps original track snapping.
    /// A non-positive or non-finite quantum is ignored. Keys, wheel, accessibility and editors are independent.
    #[prop(quantity = "step")]
    pointer_model_step: Option<f64>,
    /// The value as the caller words it ("50 %"), in place of the slider's own value text: the number in the step's
    /// decimals, in one decimal without a step, or at the local step's precision with a custom stepper. Assistive
    /// technology reads it, and so does a viewer that shows the value beside the slider.
    #[prop(into)]
    value_text: Option<Label>,
    /// The thumb's own tooltip, shown while the pointer rests on the thumb; none by default.
    #[prop(into)]
    thumb_tooltip: Option<Tooltip>,
    /// The most decimals the slider's own value text shows, trailing zeros dropped, in place of the step's: a slider
    /// with a number field that keeps finer typed values reads the number the field shows.
    #[prop(vis = "pub(crate)")]
    text_decimals: Option<usize>,
    /// The decimals a value typed into the number field beside the slider keeps, which tell a typed value next to a
    /// stop from the f32 rounding of that stop.
    #[prop(vis = "pub(crate)")]
    typed_decimals: Option<usize>,
    /// How the number field around the slider rounds a value before the host rounds it to `stored_decimals`. A key or a
    /// wheel notch goes past a stop that the two together round to the value.
    #[prop(vis = "pub(crate)")]
    committed: Option<Committed>,
    /// The decimals the host keeps of a value: a key or a wheel notch goes past a stop that they round to the value.
    #[prop(vis = "pub(crate)")]
    stored_decimals: Option<usize>,
    /// The value the first arrow, wheel notch or fine drag of a mixed slider counts from; the middle of the track
    /// without one. A custom stepper always starts from the middle.
    #[prop(quantity = "field value", vis = "pub(crate)")]
    mixed_start: Option<f64>,
    /// The look of the groove ([`Slider::track_face`]).
    track_face: Option<TrackFace<'a>>,
    /// The kept part of the range, its ends drawn across the track ([`Slider::trim`]).
    trim: Option<(f64, f64)>,
    /// The track asks for a short field's length (`size.length.short`) in place of a track's (`size.length.track`):
    /// a slider beside a number in a document dialog's line, as production's Opacity.
    #[style_key]
    #[prop]
    short: bool,
}

/// When a press on a slider's track sets the value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrackPress {
    /// The value jumps to the press when it ends as a click, or follows the pointer once the press starts a drag; a
    /// press held still changes nothing yet.
    #[default]
    OnRelease,
    /// The value lands where the primary button goes down, in the same pass, and a drag goes on from there: an
    /// editor whose preview should answer the first touch. A double click still restores the reset value.
    OnPress,
    /// A single click leaves the value alone, however long it is held. A drag still follows the pointer, and a double
    /// click still resets.
    DragOnly,
    /// Like `DragOnly`, but use at least the desktop click radius on both track and thumb.
    /// Once a drag starts, including one of the thumb after a long hold, the whole movement counts.
    DesktopDragOnly,
}

impl TrackPress {
    fn sets_on_click(self) -> bool {
        matches!(self, Self::OnPress | Self::OnRelease)
    }
}

/// The face of a fader's [cap](SliderThumb::Cap). Set once at an app's root or on a scope of faders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum SliderCapLook {
    /// A tab with a single centre line.
    #[default]
    Tab,
    /// A solid face with three grip lines across the track and no outline.
    Ridged,
    /// A ridged cap picked out in the accent, for a primary fader in a bank.
    AccentRidged,
    /// A low, three-ridge face for short mixing desks. The pointer target keeps
    /// the normal cap length wherever the track has room for it.
    ShortRidged,
    /// The short ridged cap picked out in the accent, for a primary fader in a bank.
    AccentShortRidged,
}

/// The shape of a slider's thumb.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SliderThumb {
    /// A knob on the track.
    #[default]
    Round,
    /// A pointer under the track, as colour channel sliders draw it: a track face shows as a colour band
    /// (`size.ramp.bar`) over the pointer, not at the groove's thickness.
    Triangle,
    /// A fader's rectangular cap over the track, longer along the track than across it. The
    /// [cap look](SliderCapLook) sets the grip. Its face takes the accent while held.
    Cap,
    /// A tab knob in every theme, whatever the theme's knob shape: the tab's look and size, a small flat cap lying
    /// across the track, for a slider whose app draws its thumb as a tab (an equaliser band, a pace slider).
    Tab,
}

impl<'a> Slider<'a> {
    /// The thumb: a drag on it moves the value. A slider with no number to show does not declare this part, so read it with
    /// [`Pointer::part_if_declared`](crate::contract::Pointer::part_if_declared).
    pub const THUMB: PartKey = PartKey::new("thumb");

    /// A slider of `value` over `range`. A bound NaN or infinity is no number to show: the slider then looks and steps as
    /// a mixed one does, until an edit gives it a value.
    pub fn new(value: Bind<'a, f64>, range: RangeInclusive<f64>) -> Self {
        Slider {
            common: Common::new(),
            value,
            range,
            step: None,
            stepper: None,
            scale: SliderScale::Linear,
            axis: craft_behavior::flow::Axis::X,
            fill: SliderFill::Start,
            hue: None,
            thumb: SliderThumb::Round,
            wraps: false,
            marks: Marks::default(),
            fallback_marks: None,
            thinned: None,
            thumbless: false,
            wheel_step: None,
            shift_fine_arrows: false,
            track_press: TrackPress::OnRelease,
            key_policy: None,
            page_keys: true,
            scalar_delegate: false,
            edit_target: None,
            pointer_release: None,
            value_set: None,
            pointer_modifiers: craft_behavior::DragModifiers::default(),
            snap_to_marks: true,
            pointer_model_step: None,
            value_text: None,
            thumb_tooltip: None,
            text_decimals: None,
            typed_decimals: None,
            committed: None,
            stored_decimals: None,
            mixed_start: None,
            track_face: None,
            trim: None,
            short: false,
        }
    }

    /// The composite owns interest and consumes scalar moves; this child still paints its own real slider/AX node.
    pub(crate) fn delegated_scalar(mut self, policy: ScalarKeyPolicy) -> Self {
        self.key_policy = Some(policy);
        self.scalar_delegate = true;
        self
    }

    /// Adds in model units, then uses the explicitly selected model grid or the unchanged original track grid.
    pub(crate) fn scalar_nudged(&self, policy: ScalarKeyPolicy, value: Option<f64>, movement: NavMove, modifiers: MoveMods) -> Option<f64> {
        let scale = self.track_scale();
        let offset = policy.offset(movement, modifiers)?;
        let from = track::finite(value.as_ref()).unwrap_or_else(|| self.first_from(&scale));
        if let Some(step) = policy.model_quantum() {
            return model_grid_landing(from + offset, step, (scale.min, scale.max));
        }
        Some(scale.snap(from + offset))
    }

    /// The bound value as the slider shows it: `None` while it is mixed or not a finite number.
    fn number(cx: &Cx<'_, Self>) -> Option<f64> {
        track::finite(cx.value())
    }

    /// The value the first relative edit of a slider with no number counts from.
    fn first_from(&self, scale: &Scale) -> f64 {
        self.mixed_start.unwrap_or_else(|| scale.middle())
    }

    /// Values drawn as marks under the track. Drags and presses snap to nearby marks by default. A mark outside
    /// the range is ignored. Keys and the wheel use the step only, so with a step the marks should lie on it.
    pub fn marks(mut self, marks: &[f64]) -> Self {
        self.marks.set(marks);
        self
    }

    /// Paints the groove with `face`, a component shown as the look of the track (a colour gradient). The fill is not
    /// drawn over it. A face paints left to right in either direction, so the slider keeps its axis's left-to-right
    /// order under a right-to-left interface ([`Props::ltr_axis`]) and its thumb stays over the colour of its value.
    pub fn track_face(mut self, face: TrackFace<'a>) -> Self {
        self.track_face = Some(face);
        self.ltr_axis()
    }

    /// `count + 1` evenly spaced ticks under the track, none for 0. The thumb does not snap to them.
    pub fn ticks(mut self, count: usize) -> Self {
        self.marks.ticks = count;
        self
    }

    /// [`Slider::marks`] at the values, each with a caption centred under its mark and kept inside the slider. The
    /// slider is taller by one caption line, and at least as wide as the captions need to sit apart with a gap between
    /// them; captions that would overlap there move apart. Down a vertical track shorter than its scale, a mark whose
    /// caption would overlap one kept before it is left out, as a printed scale's is ([`Self::fallback_marks_labelled`]
    /// names the ones kept first). The captions are drawing only: assistive technology gets the value.
    pub fn marks_labelled<L: Into<Label>>(mut self, marks: impl IntoIterator<Item = (f64, L)>) -> Self {
        self.marks.set_labelled(marks);
        self
    }

    /// The marks kept first when the full set's labels overlap in the slider's room: the slider then shows these and
    /// every other mark whose label fits beside the ones already kept. Without them it keeps the marks in their order.
    pub fn fallback_marks_labelled<L: Into<Label>>(mut self, marks: impl IntoIterator<Item = (f64, L)>) -> Self {
        let mut fallback = Marks::default();
        fallback.set_labelled(marks);
        self.fallback_marks = Some(fallback);
        self
    }

    fn active_marks(&self) -> &Marks {
        self.thinned.as_ref().unwrap_or(&self.marks)
    }

    /// The kept part of the range, `kept`: a trimmed clip's In and Out on a seek track. Each end is a
    /// line across the track, a thumb high, in the warning colour; the thumb does not snap to them. An end outside
    /// the range is not drawn.
    pub fn trim(mut self, kept: std::ops::RangeInclusive<f64>) -> Self {
        self.trim = Some((*kept.start(), *kept.end()));
        self
    }

    fn track_scale(&self) -> Scale {
        Scale::new(&self.range, self.step, self.scale).places(self.typed_decimals, self.committed, self.stored_decimals)
    }

    fn key_value(&self, from: Option<f64>, scale: &Scale, movement: NavMove, mods: MoveMods, mac: bool) -> Option<f64> {
        let (movement, mods) = if self.shift_fine_arrows { super::fine_arrow_move(movement, mods, mac) } else { (movement, mods) };
        if !self.page_keys && matches!(movement, NavMove::PageUp | NavMove::PageDown) {
            return None;
        }
        let Some(stepper) = self.stepper.as_ref() else {
            return scale.stepped(from.unwrap_or_else(|| self.first_from(scale)), (scale.min, scale.max), movement, mods);
        };
        let StepResult::Set(steps) = step_value(&ladder_steps(), ValueAxes::Both, movement, mods) else {
            return None;
        };
        let next = match movement {
            NavMove::Start => Some(scale.min),
            NavMove::End => Some(scale.max),
            _ => ladder_value(stepper, scale, from, steps),
        };
        next.filter(|next| from != Some(*next))
    }

    /// Where the track face paints: the faced groove, or a colour band under a triangle pointer.
    fn face_rect(&self, style: &SliderStyle, along: Along) -> Rect {
        match self.thumb {
            SliderThumb::Triangle => {
                let span = along.span();
                let size = if self.axis == Axis::X { Vec2::new(span.width(), style.band) } else { Vec2::new(style.band, span.height()) };
                Rect::from_center_size(span.center(), size)
            }
            SliderThumb::Round | SliderThumb::Cap | SliderThumb::Tab => track::ramp_rect(&style.track, along),
        }
    }

    /// The drawn thumb's extent along the track and across it.
    fn thumb_extent(&self, style: &SliderStyle) -> (f32, f32) {
        if self.axis == Axis::Y { (style.thumb.y, style.thumb.x) } else { (style.thumb.x, style.thumb.y) }
    }

    /// What the thumb needs across the track where an adjustment enlarged it, else 0. The triangle hangs under the band it
    /// points at, half as deep as it is long, and the band is in the middle.
    fn grown_thumb(&self, style: &SliderStyle) -> f32 {
        let (thumb, own) = (style.thumb, style.own_thumb);
        let (along, across) = if self.axis == Axis::Y { ((thumb.y, own.y), (thumb.x, own.x)) } else { ((thumb.x, own.x), (thumb.y, own.y)) };
        match self.thumb {
            SliderThumb::Round => track::grown_thumb(&style.knob, across.0, across.1),
            SliderThumb::Cap | SliderThumb::Tab => track::grown_thumb(&style.cap, across.0, across.1),
            SliderThumb::Triangle => {
                let band = if self.track_face.is_some() { style.band } else { style.track.thickness };
                let thumb = crate::style::grown(along.0, along.1);
                if thumb > 0.0 { band + thumb } else { 0.0 }
            }
        }
    }

    /// The track in `rect` for a thumb of `style`, less the room of the mark labels.
    fn along(&self, rect: Rect, style: &SliderStyle, flow: Flow) -> Along {
        let (thumb, across) = self.thumb_extent(style);
        Along { area: self.active_marks().area(rect, &style.track, self.axis, flow.is_rtl()), flow, thumb, across, axis: self.axis }
    }

    /// Tells the host's release flag whether a primary press completed this pass.
    fn report_release(&mut self, released: bool) {
        if let Some(report) = &mut self.pointer_release {
            **report = released;
        }
    }

    /// Sets the value for a key, a step or an assistive edit, and tells the host's set flag when the slider and its
    /// binding take `next`.
    fn set_at_once(&mut self, cx: &mut Cx<'_, Self>, next: f64) {
        if let Some(report) = &mut self.value_set
            && cx.resolved.enabled
            && !cx.resolved.read_only
            && hover_preview::accepted(&mut self.value, next).is_some()
        {
            **report = true;
        }
        cx.set(next);
    }

    /// Whether a part's primary press completed: read from the phase this pass starts with, before a retarget cancels it.
    fn primary_released(cx: &Cx<'_, Self>) -> bool {
        Self::phases(cx)
            .iter()
            .any(|phase| matches!(phase, PressPhase::Release { start, .. } if start.button == craft_behavior::PointerButton::Primary))
    }

    /// The press phases of the thumb and the track this pass. On a mixed slider the thumb reads idle, unless a press that
    /// began on it is still open.
    fn phases(cx: &Cx<'_, Self>) -> [PressPhase; 2] {
        [Self::THUMB, TRACK].map(|key| cx.part_if_declared(key).map_or(PressPhase::Idle, |part| part.press.phase))
    }

    /// Follows the edit target into this pass: a change drops the running edit ([`Cx::drop_edit`]). Returns whether this
    /// pass's press is dead: open when the target changed, or ending in that pass, it neither moves nor sets the value of
    /// the new target until it ends.
    fn follow_target(&mut self, cx: &mut Cx<'_, Self>) -> bool {
        let phases = Self::phases(cx);
        let pressed = phases.iter().any(PressPhase::is_press);
        let last = cx.memory::<Target>().clone();
        let changed = last.seen && last.key != self.edit_target;
        // A press whose button goes down in this pass starts on the new target.
        let carried = phases.iter().any(|phase| phase.is_press() && !matches!(phase, PressPhase::Down { .. }));
        let dead = (changed && carried) || (last.dead && pressed);
        // Only a press still held carries the mark to the next pass, so the next press starts live.
        let held = dead && phases.iter().any(PressPhase::button_down);
        *cx.memory::<Target>() = Target { seen: true, key: self.edit_target, dead: held };
        if changed {
            cx.drop_edit(self);
        }
        dead
    }
}

impl Component for Slider<'_> {
    const ROLE: Role = Role::SLIDER;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither);
    type Style = SliderStyle;
    type Output = EditResponse<f64>;

    fn style(cx: &StyleCx<'_>, key: SliderStyleKey) -> SliderStyle {
        let control = cx.control();
        let length = if key.short { cx.tokens.size.length.short } else { cx.tokens.size.length.track };
        // Over a picture the thumb is a small dot in the scrim's ink, so the picture reads round it.
        let (knob, thumb, shape) = if cx.env::<crate::buttons::ControlPlace>() == crate::buttons::ControlPlace::OverPicture {
            (track::dot(cx), Vec2::splat(cx.tokens.size.handle.md), KnobShape::Round)
        } else if key.thumb == SliderThumb::Cap {
            (track::knob(cx, KnobShape::Tab), track::cap_size(cx, key.axis), KnobShape::Tab)
        } else if key.thumb == SliderThumb::Tab {
            (track::knob(cx, KnobShape::Tab), track::tab_size(cx, key.axis), KnobShape::Tab)
        } else {
            let shape = cx.tokens.shape.knob;
            (track::knob(cx, shape), track::knob_size(cx, key.axis), shape)
        };
        let cap_look = cx.env::<SliderCapLook>();
        let (thumb, grab) = if key.thumb == SliderThumb::Cap
            && shape == KnobShape::Tab
            && matches!(cap_look, SliderCapLook::ShortRidged | SliderCapLook::AccentShortRidged)
        {
            let inset = if key.axis == Axis::X { Vec2::new(thumb.x * 0.25, 0.0) } else { Vec2::new(0.0, thumb.y * 0.25) };
            (thumb - inset * 2.0, inset)
        } else {
            (thumb, Vec2::ZERO)
        };
        let (cap, grip) = if key.thumb == SliderThumb::Cap && shape == KnobShape::Tab && cap_look != SliderCapLook::Tab {
            let (face, grip) = track::ridged_cap(cx, matches!(cap_look, SliderCapLook::AccentRidged | SliderCapLook::AccentShortRidged));
            (face, Some(grip))
        } else {
            let mut cap = knob.clone();
            cap.off.pressed.fill = cx.color(cx.tokens.color.accent.indicator).egui();
            (cap, None)
        };
        let mut track = cx.track();
        // A studio fader reads against a recessed rail. Its ridged cap alone marks the value.
        let rail_edge = if grip.is_some() && cx.contrast() == craft_theme::Contrast::Standard {
            track.unfilled = Stateful::new(cx.color(cx.tokens.color.surface.sunken));
            track.filled = track.unfilled.clone();
            Some((cx.color(cx.tokens.color.line.border), cx.tokens.stroke.thin))
        } else {
            None
        };
        SliderStyle {
            // Where a row shrinks it, the track narrows down to a square of the control's height.
            metrics: Metrics::new()
                .min_size(if key.axis == Axis::X { Vec2::new(0.0, control.height) } else { Vec2::new(control.height, 0.0) })
                .least_width(control.height),
            focus: cx.focus_look(),
            mark_text: track::mark_text(cx),
            track,
            rail_edge,
            space: MarkSpace::new(cx),
            knob,
            shape,
            ring: ThumbRing::new(cx),
            thumb,
            own_thumb: thumb,
            grab,
            band: cx.tokens.size.ramp.bar,
            length,
            trim: cx.color(cx.tokens.color.status.warn.text),
            cap,
            grip,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        self.marks.lay_out(&cx.style.mark_text, cx.style.space, |label| cx.env.resolve(label), |run| track::label_measure(&cx.layout(run)));
        let labels = if self.axis == Axis::X { self.marks.least_width(&self.track_scale()) } else { 0.0 };
        let along = if cx.proposal == Proposal::Min && self.axis == Axis::X { labels } else { cx.style.length.max(labels) };
        // Over its labels a slider keeps a control's height, so its groove lies on the line of a field beside it.
        let least = if self.axis == Axis::X { cx.style.thumb.y.max(cx.style.metrics.min_size.y) } else { cx.style.thumb.x };
        let groove = track::grown_groove(cx.tokens, &cx.style.track, self.track_face.is_some());
        let across = cx.icon().max(least).max(groove).max(self.grown_thumb(cx.style)) + self.marks.below(&cx.style.track, self.axis);
        if self.axis == Axis::X { Vec2::new(along, across) } else { Vec2::new(across, along) }
    }

    fn fills(&self) -> Option<Axis> {
        if self.axis == Axis::Y { Some(Axis::Y) } else { self.common.sizing_fill_axis() }
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS | Sense::WHEEL_Y
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let rect = cx.content_rect;
        self.marks.lay_out(&cx.style.mark_text, cx.style.space, |label| cx.env.resolve(label), |run| track::label_measure(&cx.layout(run)));
        if let Some(fallback) = &mut self.fallback_marks {
            fallback.lay_out(&cx.style.mark_text, cx.style.space, |label| cx.env.resolve(label), |run| track::label_measure(&cx.layout(run)));
        }
        self.thinned = None;
        let scale = self.track_scale();
        let along = self.along(rect, cx.style, cx.flow);
        // A horizontal track without a fallback list moves its captions apart instead (`paint_marks`), as wide as its
        // least width keeps them; a vertical track has no room to move them, so it leaves captions out.
        let thins = self.fallback_marks.is_some() || self.axis == Axis::Y;
        if thins && self.marks.overlaps(&scale, along, rect) {
            let none = Marks::default();
            self.thinned = Some(self.marks.thinned(self.fallback_marks.as_ref().unwrap_or(&none), &scale, along, rect));
        }
        let along = self.along(rect, cx.style, cx.flow);
        if self.track_face.is_some() {
            cx.part(track::GROOVE, self.face_rect(cx.style, along));
        }
        let mut drag = Sense::DRAG | Sense::TAKE_FOCUS;
        if self.track_press == TrackPress::DesktopDragOnly {
            drag |= Sense::DESKTOP_DRAG;
        }
        let sense = Sense::CLICK | drag;
        let sense = match self.track_press {
            TrackPress::OnPress => sense | Sense::SETS_ON_PRESS,
            // A drag of the track puts the thumb under the pointer, so a long hold starts none: where a click leaves the
            // value alone, a slow one would make it jump.
            TrackPress::OnRelease | TrackPress::DragOnly | TrackPress::DesktopDragOnly => sense,
        };
        cx.part(TRACK, along.area).sense(sense).value_part().pointer_only("the arrow keys step the value");
        // A value that is mixed or not finite has no thumb: the track takes every press.
        let Some(value) = track::finite(cx.value()) else {
            self.thumbless = true;
            return;
        };
        let thumb = along.thumb_rect(scale.position(value)).expand2(cx.style.grab).intersect(along.area);
        let thumb = cx
            .part(Self::THUMB, thumb)
            .sense(drag)
            .priority(HitPriority::new(HitLevel::Handle, 0))
            .value_part()
            .pointer_only("the arrow keys step the value");
        if let Some(tooltip) = &self.thumb_tooltip {
            thumb.tooltip(tooltip.clone());
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, f64>> {
        Some(self.value.reborrow())
    }

    /// A host that keeps the value in `f32` writes the proposal back rounded to it: that is the gesture's own value.
    fn same_value(&self, proposed: &f64, host: &f64) -> bool {
        craft_behavior::same_in_f32(*proposed, *host)
            || (self.wraps && craft_behavior::same_in_f32(*proposed, *self.range.end()) && craft_behavior::same_in_f32(*host, *self.range.start()))
    }

    /// A slider keeps the arrows along its track and leaves the two across it to a roving group around it, so Left and
    /// Right move along a row of vertical faders and Up and Down along a column of horizontal sliders. With no group
    /// to take them, the arrows across the track still step the value. Alt with an arrow is a fine move on either axis:
    /// the kept arrows tell that only of a slider that keeps Up and Down.
    fn keys(&self) -> KeyUse {
        let along = if self.axis == Axis::X { KeepKeys::InlineArrows } else { KeepKeys::VerticalArrows };
        Self::KEYS.with_keep(along).with_value(true).with_moves()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        let released = Self::primary_released(cx);
        let dead = self.follow_target(cx);
        self.report_release(!dead && released);
        let scale = self.track_scale();
        let bounds = (scale.min, scale.max);
        let along = self.along(cx.content_rect, cx.style, cx.flow);
        let rtl = cx.flow.is_rtl();
        let length = along.length().max(1.0);
        // The drag runs over positions along the track, so every scale shares the maths.
        let travel = Travel { track: along.travel().min..along.travel().max, units: 0.0..=1.0, rtl, axis: self.axis };
        let pick = along.pick(false);
        let marks = self.snap_to_marks.then(|| self.active_marks());
        let at = |position: f64| {
            let snapped = marks.and_then(|marks| marks.snapped(&scale, length, position));
            if let Some(next) =
                self.pointer_model_step.and_then(|step| model_grid_landing(snapped.unwrap_or_else(|| scale.at_position(position)), step, bounds))
            {
                return next;
            }
            snapped.unwrap_or_else(|| scale.snap(scale.at_position(position)))
        };
        let from_empty = self.first_from(&scale);
        let current = |cx: &Cx<'_, Self>| Self::number(cx).unwrap_or(from_empty);
        // With no number there is no thumb to grab, so every press follows the track policy.
        let press_at = |cx: &Cx<'_, Self>, point: Pos2| match Self::number(cx) {
            Some(value) => pick.press(&[along.at(scale.position(value))], along.coord(point)),
            None => Some(Press::Jump(0)),
        };
        // Multi-clicks keep the legacy track path: reset wins on Down, and a later drag
        // can still begin from the reset value through the existing DragStart handling.
        let follow_track_on_down = !dead
            && self.track_press == TrackPress::OnPress
            && cx.part(TRACK).press.phase.start().is_none_or(|start| start.button != craft_behavior::PointerButton::Primary || start.clicks < 2);
        if follow_track_on_down {
            let press = cx.part(TRACK).press;
            if let Some(start) = press.phase.start().filter(|start| start.button == craft_behavior::PointerButton::Primary) {
                if matches!(press.phase, PressPhase::Down { .. }) && cx.in_wheel_run() {
                    // The pending wheel End must close the old run before follow_press starts the press gesture.
                    cx.commit();
                }
                let track = if self.axis == Axis::Y { travel.track.end..travel.track.start } else { travel.track.clone() };
                let absolute = craft_behavior::ValueDrag::absolute(track, travel.units.clone()).axis(self.axis);
                if matches!(press.phase, PressPhase::Down { .. })
                    && let Some(position) = absolute.at(start.origin, travel.rtl)
                {
                    // Fine/coarse travel continues from this real snapped landing, not the value before the press.
                    *cx.memory::<Held>() = Held { from: scale.position(at(position)), press: Some(Press::Jump(0)) };
                }
                let held = cx.memory::<Held>().clone();
                // The existing shared primitive owns Begin/update/commit and the cancelled-held-release latch.
                cx.follow_press(TRACK, |pos| {
                    let next = if matches!(press.phase, PressPhase::Down { .. }) {
                        absolute.at(pos, travel.rtl)
                    } else {
                        held.press.and_then(|press_of| travel.value_with_modifiers(press_of, held.from, &press, true, self.pointer_modifiers))
                    };
                    next.map(at)
                });
            }
        }
        for key in [Self::THUMB, TRACK] {
            if dead || (key == TRACK && follow_track_on_down) {
                continue;
            }
            let Some(press) = cx.part_if_declared(key).map(|part| part.press) else { continue };
            match press.phase {
                PressPhase::DragStart { start, .. } => {
                    let held = Held { from: scale.position(current(&*cx)), press: press_at(&*cx, start.origin) };
                    let next = held.press.and_then(|press_of| travel.value_with_modifiers(press_of, held.from, &press, true, self.pointer_modifiers));
                    *cx.memory::<Held>() = held;
                    cx.begin();
                    // The move that crossed the slop is the drag's first move: it lands in this pass.
                    if let Some(next) = next {
                        cx.propose(at(next));
                    }
                }
                PressPhase::Drag { .. } => {
                    let held = cx.memory::<Held>().clone();
                    if let Some(next) =
                        held.press.and_then(|press_of| travel.value_with_modifiers(press_of, held.from, &press, true, self.pointer_modifiers))
                    {
                        cx.propose(at(next));
                    }
                }
                PressPhase::Release { start, click, .. } => {
                    if cx.gesture().is_some() {
                        let held = cx.memory::<Held>().clone();
                        if let Some(next) =
                            held.press.and_then(|press_of| travel.value_with_modifiers(press_of, held.from, &press, true, self.pointer_modifiers))
                        {
                            cx.propose(at(next));
                        }
                        cx.commit();
                    } else if click
                        && self.track_press.sets_on_click()
                        && start.clicks < 2
                        && let Some(jump @ Press::Jump(_)) = press_at(&*cx, start.origin)
                        && let Some(next) = travel.value(jump, 0.0, &press, false)
                    {
                        // A press on the track, or on a mixed slider, jumps to the pointer; a click on the thumb
                        // changes nothing. A second click is the reset, which the pipeline applies.
                        cx.set(at(next));
                    }
                }
                _ => {}
            }
        }
        // A drag a press of the thumb or the track carries is one edit: keys, the wheel and SetValue wait for it. A
        // run the wheel began holds nothing back; a key or SetValue commits it first, so no one-shot change lands
        // beside its open proposal.
        // The press check reads the gesture slot, which holds for the whole press whatever this pass's press phase is.
        let pressing = cx.in_press_gesture();
        let wheel = if pressing {
            let _ = cx.take_wheel();
            None
        } else {
            cx.take_value_wheel()
        };
        let set_value = cx.intents().take_set_value().filter(|_| !pressing);
        while let Some((mv, mods)) = cx.intents().take_move() {
            if pressing {
                continue;
            }
            if cx.in_wheel_run() {
                cx.commit();
            }
            if let Some(next) = self.key_value(Self::number(cx), &scale, mv, mods, cx.env.os().is_mac()) {
                self.set_at_once(cx, next);
            }
        }
        while let Some((movement, modifiers)) = cx.intents().take_scalar_move() {
            if pressing || !cx.resolved.enabled || cx.resolved.read_only {
                continue;
            }
            if let Some(policy) = self.key_policy.filter(|policy| policy.is_valid())
                && let Some(next) = self.scalar_nudged(policy, Self::number(cx), movement, modifiers)
            {
                if cx.in_wheel_run() {
                    cx.commit();
                }
                self.set_at_once(cx, next);
            }
        }
        if let Some(next) = set_value {
            if cx.in_wheel_run() {
                cx.commit();
            }
            self.set_at_once(cx, scale.snap(next));
        }
        if let Some(wheel) = wheel {
            // The end share carries no scroll: it closes the run.
            let next = if wheel.phase == WheelPhase::End {
                None
            } else if let Some(stepper) = self.stepper.as_ref() {
                // The ladder steps once per notch, each by the modifiers' scale, at most `MOST_WHEEL_NOTCHES` in all.
                wheel_notches(&ladder_steps(), ValueAxes::Both, &wheel, rtl, WheelRule::Scaled).and_then(|turn| {
                    let steps = turn.scale * f64::from(turn.direction);
                    let from = Self::number(cx);
                    let check = self.value.reborrow();
                    let checked = |value, last| {
                        if last {
                            value
                        } else {
                            match check.validity(&value) {
                                Validity::Fix(fixed) => fixed,
                                _ => value,
                            }
                        }
                    };
                    let first = ladder_value(stepper, &scale, from, steps)?;
                    let at = checked(first, turn.count < 2.0);
                    if from == Some(at) || at.is_nan() {
                        return Some(first);
                    }
                    let rest = walk_notches(at, turn.count.min(MOST_WHEEL_NOTCHES) - 1.0, |at, last| {
                        ladder_value(stepper, &scale, Some(at), steps).map(|value| (value, checked(value, last)))
                    });
                    Some(rest.unwrap_or(first))
                })
            } else {
                scale.wheeled(current(&*cx), bounds, &wheel, rtl, self.wheel_step)
            };
            cx.wheel_run(wheel.phase, next);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let scale = self.track_scale();
        let range = scale.min..=scale.max;
        let value = Self::number(cx);
        let numeric = match value {
            Some(value) => Numeric::new(value, range),
            None => Numeric::empty(range),
        };
        // A stepper's ladder decides which ways the row can step, and a fixed step would contradict it; otherwise a key
        // policy's own amount is the step the row reports, else the scale's small step.
        match &self.stepper {
            Some(stepper) => {
                let can_step = |steps| ladder_value(stepper, &scale, value, steps).is_some();
                access.numeric(numeric).variable_steps(can_step(1.0), can_step(-1.0));
            }
            None => {
                let step = self.key_policy.and_then(ScalarKeyPolicy::amount).unwrap_or_else(|| scale.small());
                access.numeric(numeric.step(step));
            }
        }
        // The key names the slider's own node, the one that takes focus. A keyed slider also names its track
        // `<key>.track`, where a script presses to set the value, and its thumb `<key>.thumb`, which a script grabs and
        // drags; the thumb reads the slider's value as the slider does. A slider with no number has no thumb to name, and
        // in the pass that gives it a value the thumb is not yet a part a press can grab.
        if cx.resolved.automation_key.is_some() {
            let node = access.node(TRACK, Role::GRAPHICS_OBJECT);
            node.name = crate::runtime::access::Name::Text(cx.resolved.label.to_owned());
            node.automation_key("track");
            if value.is_none() || self.thumbless {
                return;
            }
            let text = self.value_text(cx);
            let node = access.node(Self::THUMB, Role::GRAPHICS_OBJECT);
            node.name = crate::runtime::access::Name::Text(cx.resolved.label.to_owned());
            node.automation_key("thumb");
            if let Some(text) = text {
                node.value(text);
            }
        }
    }

    /// The app's words for the shown value when it gives them, else the value as the slider words it; `None` with no
    /// number to show.
    fn value_text(&self, cx: &Cx<'_, Self>) -> Option<String> {
        let value = Self::number(cx)?;
        match &self.value_text {
            Some(text) => Some(cx.env.resolve(text).as_str().to_owned()),
            None => self.word_value(&value, cx),
        }
    }

    fn word_value(&self, value: &f64, cx: &Cx<'_, Self>) -> Option<String> {
        let scale = self.track_scale();
        let units = cx.env.units();
        if let Some(decimals) = self.text_decimals {
            // Rounded as the number field's codec writes it, so a value on a rounding boundary reads the same in both.
            let rounded = format!("{value:.decimals$}").parse().unwrap_or(*value);
            return Some(units.number(rounded, 0..=decimals));
        }
        let Some(stepper) = &self.stepper else { return Some(scale.text(&units, *value)) };
        let step = [1.0, -1.0]
            .into_iter()
            .filter_map(|steps| ladder_value(stepper, &scale, Some(*value), steps))
            .map(|next| (next - *value).abs())
            .filter(|step| step.is_finite() && *step > 0.0)
            .reduce(f64::min);
        Some(if let Some(step) = step {
            // Keep simple fractional stops even when the ladder strides by whole units.
            // A widened f32 echo does not need its tail of rounding digits.
            let current_places = craft_behavior::decimals_for_step(*value).min(7);
            let step_places = (1.0 - step.log10().floor()).max(0.0) as usize;
            let nonzero_places = if *value != 0.0 { (-value.abs().log10().floor()).max(0.0) as usize } else { 0 };
            units.number(*value, 0..=current_places.max(step_places).max(nonzero_places))
        } else {
            let decimal = value.to_string();
            let places = decimal.split_once('.').map_or(0, |(_, fraction)| fraction.len());
            cx.env.format().number(*value, places)
        })
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if !self.scalar_delegate
            && cx.resolved.enabled
            && !cx.resolved.read_only
            && let Some(policy) = self.key_policy.filter(|policy| policy.is_valid())
        {
            register_scalar(&cx.core.ctx, ScalarRow::new(cx.id, cx.id, policy, cx.visible, cx.response.layer_id));
        }
        let style = cx.style;
        let flow = cx.flow;
        let scale = self.track_scale();
        let along = self.along(cx.content_rect, style, flow);
        let value = Self::number(cx);
        let faced = match &self.track_face {
            Some(face) => {
                face.paint(ui);
                true
            }
            None => false,
        };
        let unfilled = cx.resolve(&style.track.unfilled);
        // The hue is no style key (it has no `Eq` or `Hash`), so its ink is read here, against the groove it lies on.
        let filled = match self.hue.filter(|_| cx.resolved.enabled) {
            Some(hue) => ui.with_style(cx.resolved.variant, |scx| scx.hue_ink(hue, Rgba::from(unfilled.egui()))),
            None => cx.resolve(&style.track.filled),
        };
        let draw = ui.draw();
        // `None` while the value is mixed or not finite: the slider then paints neither a fill nor a thumb.
        let position = value.map(|value| scale.position(value));
        if !faced {
            let fill = position.map(|position| along.reach(position)).and_then(|reach| {
                let (from, to) = match self.fill {
                    SliderFill::None => return None,
                    SliderFill::Start => (0.0, reach),
                    SliderFill::From(origin) => {
                        let origin = along.reach(scale.position(scale.place(origin)));
                        (origin.min(reach), origin.max(reach))
                    }
                };
                Some(Fill { color: filled, from, to })
            });
            if let Some((ink, width)) = style.rail_edge {
                let groove = track::groove_rect(&style.track, along.span(), self.axis);
                draw.fill(&PaintShape::Rect(groove.expand(width), style.track.radius), ink);
            }
            track::paint(&draw, &style.track, along, unfilled, fill);
        }
        let ink = MarkInk { marks: cx.resolve(&style.track.mark_color), labels: cx.resolve(&style.mark_text.color), text: &style.mark_text };
        track::paint_marks(&draw, &style.track, self.active_marks(), &scale, along, cx.content_rect, &ink);
        let thumb_cross = self.thumb_extent(style).1;
        if let SliderFill::From(origin) = self.fill
            && (scale.min..=scale.max).contains(&origin)
        {
            track::cross_line(&draw, along, along.at(scale.position(origin)), thumb_cross, ink.marks);
        }
        if let Some(span) = self.trim {
            track::paint_trim(&draw, span, &scale, along, thumb_cross, style.trim);
        }
        let Some(centre) = position.map(|position| along.centre(position)) else { return };
        // A press anywhere on the slider moves the thumb, so hovering anywhere on it lights the thumb.
        let running = cx.gesture().and_then(|_| cx.recall::<Held>().press);
        let hovered = [Self::THUMB, TRACK]
            .into_iter()
            .find_map(|part| cx.hover_pos(part))
            .and_then(|at| along.pick(false).press(&[along.coord(centre)], along.coord(at)));
        let state = cx.core.part_state_lit(Self::THUMB.into(), track::lit(running, hovered, 0));
        let ring = state.resolve(&style.ring.color);
        let knob = state.resolve(if matches!(self.thumb, SliderThumb::Cap | SliderThumb::Tab) { &style.cap } else { &style.knob });
        match self.thumb {
            SliderThumb::Round => {
                let rect = Rect::from_center_size(centre, style.thumb);
                style.ring.paint_round(&draw, rect, knob.radius, ring);
                track::paint_knob(&draw, rect, &knob, style.shape, self.axis);
            }
            SliderThumb::Triangle => {
                // The pointer starts under the band it points at: the colour face, or the plain groove.
                let band = if faced { self.face_rect(style, along) } else { track::groove_rect(&style.track, along.area, self.axis) };
                let points = if self.axis == Axis::X {
                    let (half, top, x) = (style.thumb.x / 2.0, band.bottom(), centre.x);
                    vec![Pos2::new(x, top), Pos2::new(x + half, top + half), Pos2::new(x - half, top + half)]
                } else {
                    let half = style.thumb.y / 2.0;
                    let edge = if flow.is_rtl() { band.right() } else { band.left() };
                    let outer = if flow.is_rtl() { edge + half } else { edge - half };
                    vec![Pos2::new(edge, centre.y), Pos2::new(outer, centre.y - half), Pos2::new(outer, centre.y + half)]
                };
                style.ring.paint_pointer(&draw, &points, ring);
                track::paint_pointer(&draw, points, &knob);
            }
            SliderThumb::Cap | SliderThumb::Tab => {
                let rect = Rect::from_center_size(centre, style.thumb);
                style.ring.paint_round(&draw, rect, knob.radius, ring);
                if let Some(grip) = &style.grip {
                    draw.surface_styled(rect, &knob);
                    grip.paint(&draw, along, centre, state.resolve(&grip.ink));
                } else {
                    track::paint_knob(&draw, rect, &knob, KnobShape::Tab, self.axis);
                }
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<f64> {
        cx.edit_response()
    }
}

fn ladder_value(stepper: &NumberStepper<'_>, scale: &Scale, from: Option<f64>, steps: f64) -> Option<f64> {
    let start = scale.place(from.unwrap_or_else(|| scale.middle()));
    let direction = if steps > 0.0 { 1 } else { -1 };
    let next = stepper.next(start, direction, steps.abs()).clamp(scale.min, scale.max);
    let direction_matches = from.filter(|value| value.is_finite()).is_none_or(|value| if direction > 0 { next > value } else { next < value });
    (!next.is_nan() && direction_matches).then_some(next)
}
