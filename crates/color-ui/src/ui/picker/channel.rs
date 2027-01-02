//! The channel row: on one line, a label that scrubs, a slider whose track shows the channel's colours, and a number
//! field after it. Shared with the panels that show channels.

use std::ops::RangeInclusive;

use craft_behavior::press::MULTI_CLICK_TIME;
use craft_behavior::{Axis, Metrics, PartKey, PressPhase, Sense};
use craft_i18n::Format;
use craft_theme::{Channel, ChannelPrecision, ColorModel, Srgba};
use craft_ui::contract::{
    Access, Accessible as _, Bind, Common, Component, Cx, DisabledLook, EditResponse, Focus as _, Gap, GlyphLabel, LabelKind, MeasureCx, Name,
    NoValue, Outcome, PartsCx, Pointer as _, Politeness, Remember as _, Role, Show as _, ShowContainer as _, SideLabel, Sizing,
};
use craft_ui::form::{Field, FieldDecimals, SliderField, SliderFieldLayout};
use craft_ui::layout_components::Row;
use craft_ui::primitives::{PaintShape, StrokeWidth};
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::runtime::memory::sub;
use craft_ui::runtime::pointer;
use craft_ui::style::{ComponentStyle, DataColor, FocusLook, StyleColor, StyleCx};
use craft_ui::value_drag::{SliderThumb, TrackFace};
use egui::{Color32, CornerRadius, Ui, Vec2};

use super::ColorPickerWords;

/// How a channel's value steps and settles: a channel's or the alpha's.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ChannelRule {
    /// The values the channel takes, from its least to its greatest.
    pub range: RangeInclusive<f64>,
    /// One arrow key's step.
    pub step: f64,
    /// The decimals the number field shows.
    pub decimals: u8,
    /// The most decimals the number field shows and a typed value keeps, trailing zeros dropped ("75", "74.6", "74.61"
    /// for 2), at most 12, in place of `decimals`; `None` (the built-in rules) shows `decimals` and snaps typed values to
    /// the step.
    /// The keys, the wheel and a slider drag keep their whole steps, and Alt gives the number field no tenth of one; a
    /// drag on the row's label keeps the value's decimals, and with Alt moves by a tenth. A rule with `round_trip_f32`
    /// keeps every digit and ignores it.
    pub typed_decimals: Option<u8>,
    /// Whether number edits keep exact finite f32 values; false for the built-in rules.
    pub round_trip_f32: bool,
    /// An explicit visual track range; numeric edits still use `range`.
    pub track_range: Option<RangeInclusive<f64>>,
}

/// How many decimals the ink channels show and take: the C, M, Y and K of a CMYK model and the K of Grayscale, in the
/// Color panel, the Color Picker dialog and every [`ColorPicker`](super::ColorPicker). An app sets it once at its root
/// (`RootEnv::values`). A row the app builds itself takes it from [`ChannelRule::in_scope`]. RGB, HSB, Lab, OKLCH and
/// opacity rows do not read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum InkDecimals {
    /// Whole percents ("75"): a typed value goes to the nearest one.
    #[default]
    Whole,
    /// Up to two decimals, trailing zeros dropped ("75", "74.6", "74.61"), shown and typed. The keys, the wheel and
    /// slider drags keep their whole steps, and Alt gives the number field no tenth of one.
    Hundredths,
}

impl InkDecimals {
    /// The [`ChannelRule::typed_decimals`] of `channel` of `model`: set for an ink percent only.
    fn typed(self, model: &dyn ColorModel, channel: &Channel) -> Option<u8> {
        let ink = matches!(model.id(), "cmyk" | "gray") && channel.unit == "%";
        match self {
            InkDecimals::Hundredths if ink => Some(2),
            InkDecimals::Whole if ink => Some(0),
            _ => None,
        }
    }
}

impl ChannelRule {
    /// The alpha row's rule: 0 to 100 %, whole percents.
    pub const ALPHA: ChannelRule = ChannelRule {
        range: RangeInclusive::new(0.0, 100.0),
        step: 1.0,
        decimals: 0,
        typed_decimals: None,
        round_trip_f32: false,
        track_range: None,
    };

    /// The rule of `model`'s channel where `ui` shows it: [`ChannelRule::in_model`] with the scope's [`InkDecimals`].
    pub fn in_scope(ui: &Ui, model: &dyn ColorModel, channel: &Channel) -> Self {
        Self { typed_decimals: Env::of(ui).get::<InkDecimals>().typed(model, channel), ..Self::in_model(model, channel) }
    }

    /// The decimals a typed value keeps where the rule sets them: never over exact floats, and at most the 12 a number
    /// field shows.
    pub(super) fn kept_decimals(&self) -> Option<usize> {
        self.typed_decimals.filter(|_| !self.round_trip_f32).map(|decimals| usize::from(decimals).min(12))
    }

    /// The rule of `model`'s channel, including its opt-in numeric precision.
    pub fn in_model(model: &dyn ColorModel, channel: &Channel) -> Self {
        Self {
            round_trip_f32: model.channel_precision() == ChannelPrecision::Float32,
            track_range: model.channel_track_range().map(|(low, high)| f64::from(low)..=f64::from(high)),
            ..Self::of(channel)
        }
    }

    /// The rule of `channel`.
    pub fn of(channel: &Channel) -> ChannelRule {
        ChannelRule {
            range: f64::from(channel.min)..=f64::from(channel.max),
            step: f64::from(channel.step),
            decimals: channel.decimals,
            typed_decimals: None,
            round_trip_f32: false,
            track_range: None,
        }
    }
}

/// What a channel's number counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChannelUnit {
    /// No unit.
    None,
    /// Percent.
    Percent,
    /// Degrees.
    Degrees,
    /// Any other unit text a model declares.
    Text(&'static str),
}

impl ChannelUnit {
    /// The unit a model declares as text.
    pub fn of(unit: &'static str) -> ChannelUnit {
        match unit {
            "" => ChannelUnit::None,
            "%" => ChannelUnit::Percent,
            "°" => ChannelUnit::Degrees,
            other => ChannelUnit::Text(other),
        }
    }
}

/// Channel `channel` of `model`'s accessible name: the channel's name, or its qualified name ("OKLCH hue") when
/// another of the `visible` models has a channel of that name.
pub(crate) fn channel_name(model: &dyn ColorModel, channel: usize, visible: &[&dyn ColorModel]) -> Label {
    let ch = model.channels()[channel];
    let clash = visible.iter().any(|m| m.id() != model.id() && m.channels().iter().any(|other| other.name == ch.name));
    Label::from(if clash { ch.qualified } else { ch.name })
}

/// The style of a track ramp: the line round its edge.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TrackRampStyle {
    /// The least size of a ramp that stands on its own. It fills its rect: padding only makes it larger.
    #[style(metrics)]
    pub metrics: craft_behavior::Metrics,
    /// The line round the ramp: `line.control_edge`.
    pub edge: StyleColor,
    /// The width of a ramp that stands on its own, `size.length.track`; a slider's track sets its ramp's.
    pub length: f32,
    /// The height of a ramp that stands on its own, `size.ramp.bar`; a slider's track sets its ramp's.
    pub thickness: f32,
}

/// The look of a slider's track that shows colours: stops spread evenly from the start to the end, over the
/// transparency checkerboard where `checker` is set.
#[derive(Clone, craft_ui::contract::Component)]
#[component(content_painter)]
pub struct TrackRamp {
    #[common]
    common: Common,
    stops: Vec<Srgba>,
    checker: bool,
}

impl TrackRamp {
    /// A ramp through `stops`, over the checkerboard where `checker` is set.
    pub fn new(stops: Vec<Srgba>, checker: bool) -> Self {
        TrackRamp { common: Common::new(), stops, checker }
    }
}

impl Component for TrackRamp {
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const ROLE: Role = Role::IMAGE;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = TrackRampStyle;
    type Output = egui::Response;

    fn style(cx: &StyleCx<'_>, _: TrackRampStyleKey) -> TrackRampStyle {
        TrackRampStyle {
            metrics: craft_behavior::Metrics::new(),
            edge: cx.color(cx.tokens.color.line.control_edge),
            length: cx.tokens.size.length.track,
            thickness: cx.tokens.size.ramp.bar,
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(cx.style.length, cx.style.thickness)
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.rect;
        let painter = ui.content_painter(cx);
        if self.checker {
            painter.checker(rect);
        }
        let last = self.stops.len().saturating_sub(1).max(1) as f32;
        let stops: Vec<(f32, DataColor)> =
            self.stops.iter().enumerate().map(|(i, color)| (i as f32 / last, DataColor::new(Color32::from(*color)))).collect();
        painter.ramp(rect, egui::CornerRadius::ZERO, &stops, Axis::X);
        ui.draw().stroke(&PaintShape::Rect(rect, CornerRadius::ZERO), StrokeWidth::Thin, cx.style.edge);
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// The slider and number field of a channel, over `value`, with `track` colours on the groove. The field shows the
/// decimals the rule declares, a percent channel too ("67", not the percent look's "66.7"), or up to its
/// `typed_decimals`. Typed numbers apply when the field commits, in both cases.
pub(crate) fn channel_slider<'a>(
    name: Label,
    value: Bind<'a, f64>,
    rule: &ChannelRule,
    unit: ChannelUnit,
    track: Option<(Vec<Srgba>, bool)>,
) -> SliderField<'a> {
    let range = rule.track_range.as_ref().unwrap_or(&rule.range).clone();
    let field = SliderField::new(name, value, range).step(rule.step).round_trip_f32(rule.round_trip_f32);
    let field = match rule.kept_decimals() {
        Some(decimals) => field.typed_decimals(decimals).commit_typed(true).whole_steps(),
        None => field.field_decimals(FieldDecimals::Fixed(usize::from(rule.decimals))),
    };
    // A hue's 360° is written back as 0°, the same colour: that is not a change of the host's under a drag.
    let field = if unit == ChannelUnit::Degrees && rule.range == (0.0..=360.0) && rule.track_range.is_none() { field.wraps() } else { field };
    let field = if rule.track_range.is_some() { field.numeric_range(rule.range.clone()) } else { field };
    let field = match unit {
        ChannelUnit::None => field,
        ChannelUnit::Percent => field.unit_kind(UnitKind::Percent),
        ChannelUnit::Degrees => field.unit_kind(UnitKind::Degrees),
        ChannelUnit::Text(text) => field.unit(Label::from(text)),
    };
    match track {
        Some((stops, checker)) => field.track_face(TrackFace::new(TrackRamp::new(stops, checker))),
        None => field,
    }
}

/// One channel on one line, as Photoshop's Color panel draws it: the label at the start (the channel's short label
/// where one is given, "C"), which scrubs the value, the slider over the channel's colours with the pointer under its
/// track, and the number field with its unit at the end, as wide as its widest value, showing the channel's declared
/// decimals, or up to the rule's `typed_decimals`.
#[derive(craft_ui::contract::Pattern)]
pub struct ChannelRow<'a> {
    label: Label,
    /// The text shown in place of the label: the channel's short label.
    short: Option<&'static str>,
    value: Bind<'a, f64>,
    rule: ChannelRule,
    track: Option<Vec<Srgba>>,
    /// Whether the track shows over the transparency checkerboard.
    checker: bool,
    unit: ChannelUnit,
    marks: &'a [f64],
    /// The step the slider's pointer lands on, for a rule whose exact floats leave the slider without one.
    pointer_step: Option<f64>,
}

/// What [`ChannelRow::show_with_units`] reports.
#[non_exhaustive]
pub struct ChannelRowOutput {
    /// The edit of the slider or the field, `None` when the row did not run.
    pub edit: Option<EditResponse<f64>>,
    /// The units cell was double-clicked, or activated with the keyboard or by assistive technology, in this pass: the
    /// host switches the units the row counts in.
    pub units_double_clicked: bool,
}

impl<'a> ChannelRow<'a> {
    /// A row named `label` over `value`, ruled by `rule`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, f64>, rule: ChannelRule) -> Self {
        ChannelRow {
            label: label.into(),
            short: None,
            value,
            rule,
            track: None,
            checker: false,
            unit: ChannelUnit::None,
            marks: &[],
            pointer_step: None,
        }
    }

    /// Shows `short` at the line's start in place of the label, which stays the row's name.
    pub fn short(mut self, short: &'static str) -> Self {
        self.short = Some(short).filter(|short| !short.is_empty());
        self
    }

    /// The colours of the track, from the channel's start to its end.
    pub fn track(mut self, stops: Vec<Srgba>) -> Self {
        self.track = Some(stops);
        self
    }

    /// The track over the transparency checkerboard, for the colours that carry alpha.
    pub fn checker(mut self, on: bool) -> Self {
        self.checker = on;
        self
    }

    /// What the number counts.
    pub fn unit(mut self, unit: ChannelUnit) -> Self {
        self.unit = unit;
        self
    }

    /// The ticks under the track, passed to `SliderField::marks`; not the labelled form, whose caption line has no room
    /// in a channel row.
    #[must_use]
    pub fn marks(mut self, marks: &'a [f64]) -> Self {
        self.marks = marks;
        self
    }

    /// Lands a press or drag of the slider on multiples of `step`, passed to `SliderField::pointer_model_step`. The
    /// number field stays as the rule has it.
    pub(crate) fn pointer_step(mut self, step: Option<f64>) -> Self {
        self.pointer_step = step;
        self
    }

    /// Shows the row; the edit of the slider or the field, `None` when the row did not run.
    pub fn show(self, ui: &mut Ui) -> Option<EditResponse<f64>> {
        self.show_row(ui, false).edit
    }

    /// Shows the row with a blank units cell after the number field, for a row whose host can switch the units the
    /// value counts in: the edit of the slider or the field, and whether the cell was double-clicked or activated. The
    /// cell is highlighted under the pointer and is a button after the number field in the focus order, named
    /// `<row> units` with the row's units as its value; Enter, Space and an assistive-technology click activate it.
    /// A switch made while the cell does not hold the focus is announced with the units the row shows on the next
    /// pass. In a disabled container it reports neither. The slider gives up the cell's width, so the row keeps its width.
    pub fn show_with_units(self, ui: &mut Ui) -> ChannelRowOutput {
        self.show_row(ui, true)
    }

    fn show_row(self, ui: &mut Ui, units_cell: bool) -> ChannelRowOutput {
        let ChannelRow { label, short, mut value, rule, track, checker, unit, marks, pointer_step } = self;
        let side = match short {
            Some(short) => SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text(Label::from(short)))),
            None => SideLabel::new(),
        };
        let mut field = |ui: &mut Ui| {
            Field::new(label.clone())
                .side(side.clone().scrub(true))
                .show(ui, |ui, _| {
                    let slider = channel_slider(label.clone(), value.reborrowed(), &rule, unit, track.clone().map(|stops| (stops, checker)));
                    let slider = match pointer_step {
                        Some(step) => slider.pointer_model_step(step),
                        None => slider,
                    };
                    slider.marks(marks).layout(SliderFieldLayout::Inline).field_sizing(Sizing::Content).thumb(SliderThumb::Triangle).show(ui).edit
                })
                .inner
        };
        if !units_cell {
            return ChannelRowOutput { edit: field(ui), units_double_clicked: false };
        }
        let (range, decimals) = (rule.range.clone(), rule.decimals);
        let shown = Row::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
            let edit = field(ui);
            let cell = UnitsCell::new(label.clone(), unit, (range.clone(), decimals)).show(ui);
            (edit, cell.switched)
        });
        let (edit, units_double_clicked) = shown.inner.unwrap_or((None, false));
        ChannelRowOutput { edit, units_double_clicked }
    }
}

/// The units cell's one part, which takes the pointer; the cell's own node holds the focus stop.
const UNITS: PartKey = PartKey::new("units");

/// The style of a units cell: its size and its focus ring.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct UnitsCellStyle {
    /// The least size. The cell has no content for padding and a gap to space.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The cell's size: `size.icon.glyph_sm` wide, a control high, so it fills the row's line.
    pub size: Vec2,
}

/// The blank cell after a channel row's number field ([`ChannelRow::show_with_units`]): highlighted under the pointer, it
/// reports a double click. It is a button in the focus order, named after its row with the row's units as its value,
/// and Enter, Space or an assistive-technology click switch the units as the double click does.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(sample = UnitsCell::sample)]
struct UnitsCell {
    #[common]
    common: Common,
    /// The row's name.
    channel: Label,
    /// What the row's number counts.
    unit: ChannelUnit,
    /// The row's range and the decimals its field shows: the value read while the row counts plain numbers.
    range: (RangeInclusive<f64>, u8),
    switched: bool,
}

impl UnitsCell {
    fn new(channel: Label, unit: ChannelUnit, range: (RangeInclusive<f64>, u8)) -> Self {
        UnitsCell { common: Common::new(), channel, unit, range, switched: false }
    }

    fn sample() -> Self {
        Self::new(Label::from("Red"), ChannelUnit::None, (0.0..=255.0, 0))
    }

    /// The units the row counts in, as assistive technology reads them, with the range's ends in `format`'s digits.
    fn units_text(&self, words: &ColorPickerWords, format: &Format) -> String {
        match self.unit {
            ChannelUnit::Percent => words.units_percent.as_str().to_owned(),
            ChannelUnit::Degrees => words.units_degrees.as_str().to_owned(),
            ChannelUnit::Text(text) => text.to_owned(),
            ChannelUnit::None => {
                let (range, decimals) = (&self.range.0, usize::from(self.range.1));
                let min = range_text(*range.start(), decimals, format);
                let max = range_text(*range.end(), decimals, format);
                words.units_range.fill(&[("min", &min), ("max", &max)])
            }
        }
    }

    /// The cell's accessible name: "Red units".
    fn name(&self, cx: &Cx<'_, Self>, words: &ColorPickerWords) -> String {
        let channel = cx.env.resolve(&self.channel).as_str().to_owned();
        words.units.fill(&[("channel", &channel)])
    }
}

/// Formats an endpoint in the locale with at least the field's decimal places.
/// Uses the decimal places in its shortest round-trip display when it needs more.
fn range_text(value: f64, minimum: usize, format: &Format) -> String {
    let text = value.to_string();
    let decimals = text.split_once('.').map_or(0, |(_, fraction)| fraction.len());
    format.number_ungrouped(value, minimum.max(decimals))
}

/// Whether the units cell switched the units in the last pass without holding the focus, so this pass announces the
/// units the host now shows.
#[derive(Clone, Default)]
struct AnnounceUnits(bool);

/// What a units cell reports: its response and whether it was double-clicked or activated in this pass.
struct UnitsCellOutput {
    response: egui::Response,
    switched: bool,
}

impl Outcome for UnitsCellOutput {
    type Value = NoValue;

    fn response(&self) -> &egui::Response {
        &self.response
    }
}

impl Component for UnitsCell {
    const ROLE: Role = Role::BUTTON;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = UnitsCellStyle;
    type Output = UnitsCellOutput;

    fn style(cx: &StyleCx<'_>, _: UnitsCellStyleKey) -> UnitsCellStyle {
        UnitsCellStyle { metrics: Metrics::new(), focus: cx.focus_look(), size: Vec2::new(cx.tokens.size.icon.glyph_sm, cx.control().height) }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.style.size
    }

    /// The cell's node is its focus stop and offers the click; the part over the whole cell takes the pointer.
    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn parts(&mut self, rect: egui::Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(UNITS, rect).sense(Sense::CLICK).state_layer().pointer_only("the cell's own focus stop switches the units with Enter or Space");
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // A switch made while the cell did not hold the focus is announced with the units the host shows after it.
        if std::mem::take(&mut cx.memory::<AnnounceUnits>().0) {
            let words = cx.env.words::<ColorPickerWords>();
            let (name, units) = (self.name(cx, &words), self.units_text(&words, cx.env.format()));
            cx.announce(words.units_changed.fill(&[("name", &name), ("units", &units)]), Politeness::Polite);
        }
        // Enter, Space and an assistive-technology click switch the units; a single pointer click does not.
        if cx.activation().is_some_and(|activation| activation.by_key) {
            self.switched = true;
            cx.memory::<AnnounceUnits>().0 = !cx.is_focused();
            return;
        }
        let first = sub(cx.core.id, "units-first-click");
        // A press off the cell ends the cell's click run, even when it starts a new count that the next click on the
        // cell continues.
        if pointer::frame(&cx.response.ctx).press.is_some_and(|press| !cx.response.rect.contains(press.origin)) {
            *cx.core.memory.shown::<Option<(f64, u32)>>(first) = None;
        }
        let PressPhase::Release { start, click: true, .. } = cx.part(UNITS).press.phase else { return };
        // The click count also counts a press just beside the cell, on the number field, so a click is the second of a
        // double click only when the click just before it, by the count, was a click on this cell.
        let earlier = *cx.core.memory.shown::<Option<(f64, u32)>>(first);
        let follows = earlier.is_some_and(|(time, clicks)| start.clicks == clicks + 1 && start.time - time <= MULTI_CLICK_TIME);
        if start.clicks >= 2 && follows {
            self.switched = true;
            cx.memory::<AnnounceUnits>().0 = !cx.is_focused();
            *cx.core.memory.shown::<Option<(f64, u32)>>(first) = None;
        } else {
            *cx.core.memory.shown::<Option<(f64, u32)>>(first) = Some((start.time, start.clicks));
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.env.words::<ColorPickerWords>();
        access.name(Name::Text(self.name(cx, &words)));
        access.value(self.units_text(&words, cx.env.format()));
    }

    fn finish(self, cx: Cx<'_, Self>) -> UnitsCellOutput {
        UnitsCellOutput { response: cx.response.clone(), switched: self.switched }
    }
}
