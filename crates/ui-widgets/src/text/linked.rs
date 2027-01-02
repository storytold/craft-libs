//! `LinkedFields`: number fields joined by a link toggle that keeps their values in proportion (width and height) or
//! equal (four sides).

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::{NumberField, NumberOutput};
use crate::buttons::ToggleButton;
use crate::contract::{
    Bind, BindMut, ColumnLead, Common, Component, Cx, Edit as _, EditResponse, FieldLayout, GlyphLabel, LabelKind, LabelStyle, MeasureCx, Outcome,
    PaintUi, Props as _, Remember as _, Role, Show, SideLabel, WordSetCx as _,
};
use crate::form::slider_field::grown_caption;
use crate::form::{FieldDecimals, SliderField, SliderFieldLayout, SliderFieldOutput};
use crate::pickers::hover_preview;
use crate::runtime::env::{Label, LengthUnits, UnitKind};
use crate::style::{ComponentStyle, StyleCx};
use craft_behavior::{EditEvent, EditEvents, Flow, IconId, Metrics, Mixed, Proposal, Sense};
use craft_i18n::Format;
use egui::{Rect, Response, Vec2, pos2};
use std::ops::{Deref, RangeInclusive};
use std::sync::Arc;

craft_ui::words! {
    /// The words of the link toggle.
    pub struct LinkedWords {
        keep_ratio: "linkedFields.keepRatio" = "Maintain aspect ratio";
        same_values: "linkedFields.sameValues" = "Make all settings the same";
        /// A field with no caption: `{group}` is the group's label and `{n}` the field's place, counted from 1.
        field_name: template "linkedFields.fieldName" = "{group} {n}";
    }
}

/// What the link keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LinkMode {
    /// A value typed into one field scales the others by the same factor: width and height.
    #[default]
    Ratio,
    /// A value typed into one field is copied to the others: four sides, X and Y offsets.
    Equal,
}

impl LinkMode {
    /// The link toggle's tooltip and accessible name for this mode.
    pub fn label(self, words: &LinkedWords) -> Label {
        match self {
            LinkMode::Ratio => words.keep_ratio.clone(),
            LinkMode::Equal => words.same_values.clone(),
        }
    }
}

/// How the fields and the link are placed in the room offered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LinkedLayout {
    /// The fields in one row, the link after the first.
    #[default]
    Row,
    /// The fields stacked, the link beside them, centred on their height.
    Column,
    /// Two columns of fields (the first half, the second half) with the link between them, centred on their height.
    Columns,
    /// Each field a slider line, a track and then its number field (`SliderField`'s `Inline` layout), the lines
    /// stacked and the link at the end of the last line. Every line keeps the link's room at its end, so the tracks end
    /// together, also on a pair shown without its link ([`linkable`](LinkedFields::linkable)) under a linked one. While
    /// a `LinkMode::Equal` link is on, the fields show as one line named by the group's label, whose edit sets every
    /// field. The track spans [`track`](LinkedFields::track) and typing reaches the fields' range, which may be wider;
    /// a value past the track puts the thumb at its nearer end. With `Sizing::FillWidth` the tracks take the width the
    /// row offers.
    Sliders,
    /// The fields stacked, the link before their captions, centred on their height: in a field group the link and the
    /// captions share the group's label column (`PaintUi::labelled_in_column_after`), each caption against its field,
    /// so the fields start at the group's control edge, as an inspector shows width and height.
    Gutter,
}

/// The chain toggle as a `ToggleButton` face: an unlinked chain while off, a linked chain while on, named by `label`
/// (`LinkMode::label`). `LinkedFields` shows it between its fields; a transform bar or form that keeps its own fields
/// shows the same toggle beside them and applies `follow_ratio` or `follow_equal` to its edits.
pub fn link_toggle<'a>(label: impl Into<Label>, linked: Bind<'a, bool>) -> ToggleButton<'a> {
    ToggleButton::new(label, linked).icon(IconId::new("unlink")).on_icon(IconId::new("link")).icon_only()
}

/// The style of linked fields: the gap between the fields and the link.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LinkedFieldsStyle {
    /// The gap between the fields, their captions and the link, the padding around them, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The height of a caption beside its field where an adjustment made it higher than the tokens do, else 0.
    #[style(closed = "it is the label's; an `Adjust` of `LabelStyle` changes both")]
    caption_height: f32,
}

/// What linked fields remember between passes: the values a gesture began with, so every value it reports is built
/// from them, and the link state of the last passes, to see the link turn on.
#[derive(Clone, Default)]
struct Memo<const N: usize> {
    /// The target whose gesture and link history this memo holds.
    edit_target: Option<egui::IdSalt>,
    base: Option<Parts<N>>,
    /// The link state the last pass ended with, as the link child showed it.
    seen: Option<bool>,
    /// What `seen` held when the last pass began, to see the link turn on.
    before: Option<bool>,
}

/// The value of linked fields: each field's number, shared or mixed on its own.
type Parts<const N: usize> = [Mixed<Option<f64>>; N];

/// The output of linked fields: the values' edit, and the link's edit when the toggle was clicked.
#[derive(Debug)]
#[non_exhaustive]
pub struct LinkedOutput<const N: usize> {
    /// The edit of the values: every field's value after the link rule, one event per gesture.
    pub edit: EditResponse<Parts<N>>,
    /// The link toggle's edits.
    pub link: EditEvents<bool>,
    /// The field whose caption link was clicked in this pass (`caption_with` with a `Link` press), if any.
    pub caption_link: Option<usize>,
    /// The user deleted the text of a field and has not typed a number in its place ([`NumberOutput::empty_draft`]). An
    /// `Update` of `edit` then gives every field its value from before the typing, and a part that is mixed in it
    /// stands for each target's own number: a host that wrote a typed number to several targets gives each target its
    /// own numbers back. False in a pass in which another field is edited.
    pub empty_draft: bool,
}

impl<const N: usize> Outcome for LinkedOutput<N> {
    type Value = Parts<N>;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        let facts = self.edit.story_facts();
        crate::testing::StoryOutput { clicked: facts.clicked || self.caption_link.is_some(), ..facts }
    }
}

impl<const N: usize> Deref for LinkedOutput<N> {
    type Target = EditResponse<Parts<N>>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

/// `N` number fields joined by a link toggle. An edit of one field moves the others with it while linked: in
/// `LinkMode::Ratio` by its factor, kept inside each field's range; in `LinkMode::Equal` to the same value. The value
/// is one `[Option<f64>; N]`, so a linked edit is one gesture and one event. Every value a gesture reports is built from
/// the values at its start, so a scrub or a value typed digit by digit keeps the starting ratio. Unlinked, a field
/// moves alone. While a field is open with its text deleted, every field has its value from before the typing
/// ([`LinkedOutput::empty_draft`]). When two fields report an edit in one pass, both edits apply.
///
/// Turning the link on in `LinkMode::Equal` sets every field to the first one's value in one step; in
/// `LinkMode::Ratio` it changes no value. A field that is blank or mixed takes no part in a ratio. A field is blank
/// only while its own part is mixed (or empty); an edit reports the fields it changes as shared and the others as
/// mixed, so on a selection where only the height differs, typing a width commits `[Same(width), Mixed]` and the
/// app writes the width alone to every target.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(probe(LinkedFields<'static, 2>))]
pub struct LinkedFields<'a, const N: usize> {
    #[common]
    common: Common,
    values: Bind<'a, Parts<N>>,
    link: Bind<'a, bool>,
    /// The link child's event of this pass and the state it showed, kept from `paint` to `finish`.
    link_event: EditEvents<bool>,
    link_shown: Option<bool>,
    /// The parts that the running edit of a field is built from, kept from `paint` to `finish`. `None` in a pass without
    /// an event of such an edit.
    gesture_base: Option<Parts<N>>,
    /// The field whose caption link was clicked, kept from `paint` to `finish`.
    caption_link: Option<usize>,
    /// Whether any dimension or percentage child has a draft that cannot be accepted.
    unparsed: bool,
    /// Whether the text of a dimension or percentage child is deleted, kept from `paint` to `finish`.
    empty_draft: bool,
    /// The width of the link's room without its gap, from this pass's measure, which runs before `paint`. Read only
    /// where the layout keeps that room (`link_room`).
    link_side: f32,
    /// What each caption takes besides its layout's side label (`caption_with`).
    sides: [Option<SideLabel>; N],
    /// What the link keeps.
    #[prop]
    mode: LinkMode,
    /// How the fields and the link are placed.
    #[prop]
    layout: LinkedLayout,
    captions: Option<[Label; N]>,
    /// Opening dimensions and captions for percentage views of the same value.
    scales: Option<([f64; N], [Label; N])>,
    /// Each field's own range.
    #[prop]
    ranges: Option<[RangeInclusive<f64>; N]>,
    /// Makes every field a length field (`NumberField::length`): the values are kept in `units.stored` and shown in
    /// `units.shown`. `range` is then in the stored unit.
    #[prop]
    lengths: Option<LengthUnits>,
    /// Every field without `lengths` shows its numbers in this unit (`NumberField::unit_kind`); `lengths` wins when both
    /// are set.
    #[prop]
    unit_kind: Option<crate::runtime::env::UnitKind>,
    /// The span of every field's track in the `Sliders` layout, in the fields' units; the range (`range`, `ranges`)
    /// holds typed values and may reach past it. Unset, the track spans each field's range, which must then be finite.
    /// Other layouts have no track.
    #[prop]
    track: Option<RangeInclusive<f64>>,
    /// The decimals every field shows and rounds a typed value to, zeros included ("0.50"): the value's own precision,
    /// such as two for a tiling and none for centimetres. A length field (`lengths`) keeps its shown unit's decimals.
    #[prop]
    decimals: Option<usize>,
    /// The target of the fields' edits ([`NumberField::edit_target`]), set by [`edit_target`](Self::edit_target).
    edit_target: Option<egui::IdSalt>,
    /// Whether the fields show their link toggle (the default). Without it they are never linked: each field moves
    /// alone, whatever `link` holds, and the output reports no link edit. In the `Sliders` layout the lines keep the
    /// link's room, so their tracks end where a linked pair's do.
    #[prop(must_use)]
    linkable: bool,
}

impl<'a, const N: usize> LinkedFields<'a, N> {
    /// Adds percentage fields in dimension order, measured against immutable opening `base` dimensions. Their edits
    /// share the dimension gesture and its current starting ratio and ranges. Output remains dimensions; a base that
    /// is not positive and finite leaves its percentage field disabled and blank.
    #[must_use]
    pub fn scales(mut self, base: [f64; N], captions: [Label; N]) -> Self {
        self.scales = Some((base, captions));
        self
    }

    /// Fields named after `label`, showing `values`, joined by a link toggle that edits `link`.
    pub fn new(label: impl Into<Label>, values: Bind<'a, Parts<N>>, link: Bind<'a, bool>) -> Self {
        LinkedFields {
            common: Common::new(),
            values,
            link,
            link_event: EditEvents::new(),
            link_shown: None,
            gesture_base: None,
            caption_link: None,
            unparsed: false,
            empty_draft: false,
            link_side: 0.0,
            sides: std::array::from_fn(|_| None),
            mode: LinkMode::Ratio,
            layout: LinkedLayout::Row,
            captions: None,
            scales: None,
            ranges: None,
            lengths: None,
            unit_kind: None,
            track: None,
            decimals: None,
            edit_target: None,
            linkable: true,
        }
        .label(label)
    }

    /// Shows the link toggle at `rect`, keeping its edit and shown state for `finish`, and returns whether it shows
    /// the link on. Without its toggle the group is never linked: each field moves alone.
    fn show_link(&mut self, ui: &mut PaintUi<'_>, rect: Rect, words: &LinkedWords) -> bool {
        if !self.linkable {
            return false;
        }
        let link = ui.child("link", rect, link_toggle(self.mode.label(words), self.link.reborrowed()));
        let is_on = |shown: &Mixed<Arc<bool>>| matches!(shown, Mixed::Same(on) if **on);
        self.link_shown = link.shown.as_ref().map(is_on);
        self.link_event = link.edit.events;
        self.link_shown == Some(true)
    }

    /// Adopts the edits that the shown fields `children` report in this pass. The first is built from `base`, and each
    /// later one from the parts that the one before it left in the binding. A field whose text is deleted comes first, so
    /// that the edits of the others stay. The others follow in the order of [`EditOutcome`]. An edit that goes on after
    /// the pass comes last, so its later values are built from the parts of the others. `lines` is the number of value
    /// fields that show.
    fn adopt_edits(&mut self, cx: &Cx<'_, Self>, children: &[Part], base: Parts<N>, linked: bool, lines: usize) {
        let mode = self.mode;
        let ranges: [RangeInclusive<f64>; N] = std::array::from_fn(|i| self.range_of(i));
        let mut ordered: Vec<(usize, &Part)> = children.iter().enumerate().filter(|(_, child)| child.edited()).collect();
        ordered.sort_by_key(|(_, child)| (!child.empty_draft(), child.outcome()));
        let mut held = base;
        for (at, child) in ordered {
            // A field whose text is deleted reports its value from before the typing. Every other field goes back with it.
            let emptied = child.empty_draft();
            let (changed, scale) = self.view(lines, at);
            let unscaled = |value: f64| scale.map_or(value, |(base, _)| base * value / 100.0);
            let start = held;
            let parts = |value: Option<f64>| {
                if emptied { start } else { follow(mode, linked, start, changed, value.map(unscaled), &ranges) }
            };
            let left = match child {
                Part::Number(out) => {
                    cx.adopt(&out.edit, &start, |value: &Option<f64>, mine| *mine = parts(*value));
                    landed_parts(&out.edit.events, start, |value| parts(*value))
                }
                Part::Slider(out) => {
                    cx.adopt(&out.edit, &start, |value: &f64, mine| *mine = parts(Some(*value)));
                    landed_parts(&out.edit.events, start, |value| parts(Some(*value)))
                }
            };
            if child.outcome() == EditOutcome::Running {
                self.gesture_base = Some(start);
            }
            held = if child.outcome() == EditOutcome::Canceled {
                // The binding takes back the parts of a canceled edit without a check.
                left
            } else {
                // The binding can replace or refuse the parts. Refused ones leave the parts from before the edit.
                hover_preview::accepted(&mut self.values, left).unwrap_or(start)
            };
        }
    }

    /// Whether the fields show as one slider line: the `Sliders` layout with a `LinkMode::Equal` link that is on.
    fn joined(&self) -> bool {
        self.layout == LinkedLayout::Sliders && self.mode == LinkMode::Equal && self.linkable && self.link.value() == Some(&true)
    }

    /// How many value fields show: one while joined, else every field.
    fn lines(&self) -> usize {
        if self.joined() { 1 } else { N }
    }

    /// Whether the link takes room in the layout: always in `Sliders`, so the tracks end together, else while it shows.
    fn link_room(&self) -> bool {
        self.linkable || self.layout == LinkedLayout::Sliders
    }

    /// Identifies the target of the fields' edits, for fields reused across drawings or selections
    /// ([`NumberField::edit_target`]). Changing the key discards a value typed into a field and not yet committed,
    /// with its editor Undo/Redo and input-method composition, even when the new target has the same values, so a
    /// later Enter or blur does not commit it to the new target. The next edit is built from the new target's values.
    /// The new target's link state is recorded without treating it as a toggle click.
    /// The fields keep their identity and focus.
    #[must_use]
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    /// `field` with the edit target, when there is one.
    fn targeted(&self, field: NumberField<'static>) -> NumberField<'static> {
        match self.edit_target {
            Some(target) => field.edit_target(target),
            None => field,
        }
    }

    /// Shows a caption with each field that also scrubs it, and names the field: inside the field at its start in the
    /// `Row` layout, beside it in the others. A caption beside its field joins the label column of the field group
    /// around (`PaintUi::labelled_in_column`, after the link in the `Gutter` layout), so the fields start at the
    /// group's control edge. Without captions a field is named by the group's label and its position.
    #[must_use]
    pub fn captions(mut self, captions: [impl Into<Label>; N]) -> Self {
        self.captions = Some(captions.map(Into::into));
        self
    }

    /// Gives caption `i` the press and tooltip of `side`; its kind, layout and scrub stay those of the layout. A
    /// `Link` press needs the `Column` or `Columns` layout: in `Row` the caption is a glyph inside the field with no
    /// label of its own to click. `LinkedOutput::caption_link` reports the click. An index past the last field is
    /// ignored.
    #[must_use]
    pub fn caption_with(mut self, i: usize, side: SideLabel) -> Self {
        if let Some(slot) = self.sides.get_mut(i) {
            *slot = Some(side);
        }
        self
    }

    /// Every field's range.
    #[must_use]
    pub fn range(mut self, range: RangeInclusive<f64>) -> Self {
        self.ranges = Some(std::array::from_fn(|_| range.clone()));
        self
    }

    fn range_of(&self, i: usize) -> RangeInclusive<f64> {
        self.ranges.as_ref().map_or(f64::NEG_INFINITY..=f64::INFINITY, |ranges| ranges[i].clone())
    }

    /// How many fields show when `lines` value fields do: each with its percentage view under `scales`.
    fn field_count(&self, lines: usize) -> usize {
        if self.scales.is_some() { 2 * lines } else { lines }
    }

    /// Which value field the shown field `at` edits, and its percentage view's base and caption, when `lines` value
    /// fields show.
    fn view(&self, lines: usize, at: usize) -> (usize, Option<(f64, &Label)>) {
        if at < lines {
            (at, None)
        } else {
            let i = at - lines;
            (i, self.scales.as_ref().map(|(base, captions)| (base[i], &captions[i])))
        }
    }

    /// The captions the value fields show: none while joined, where the one line is named by the group's label.
    fn shown_captions(&self) -> Option<&[Label; N]> {
        self.captions.as_ref().filter(|_| !self.joined())
    }

    fn name(&self, i: usize, group: &Label, words: &LinkedWords, format: &Format) -> Label {
        if self.joined() {
            return group.clone();
        }
        match &self.captions {
            Some(captions) => captions[i].clone(),
            None => Label::from(words.field_name.fill(&[("group", group.as_str()), ("n", format.integer(i as u64 + 1).as_str())])),
        }
    }

    /// The side label of field `i`'s caption: a glyph inside the field in the `Row` layout, beside it in the others.
    fn caption_side(&self, i: Option<usize>, caption: &Label) -> SideLabel {
        let mut side = SideLabel::new().scrub(true);
        if let Some(given) = i.and_then(|i| self.sides[i].as_ref()) {
            side.press = given.press;
            side.tooltip = given.tooltip.clone();
        }
        match self.layout {
            LinkedLayout::Row => side.kind(LabelKind::Glyph(GlyphLabel::text(caption.clone()))).layout(FieldLayout::Inside),
            LinkedLayout::Column | LinkedLayout::Columns | LinkedLayout::Sliders | LinkedLayout::Gutter => side,
        }
    }

    fn field(&self, i: usize, group: &Label, words: &LinkedWords, format: &Format, value: Mixed<Option<f64>>) -> NumberField<'static> {
        let name = self.name(i, group, words, format);
        let field = match (self.lengths, self.unit_kind) {
            (Some(units), _) => NumberField::length(name, Bind::given(value), units),
            (None, Some(kind)) => NumberField::new(name, Bind::given(value)).unit_kind(kind),
            (None, None) => NumberField::new(name, Bind::given(value)),
        };
        let field = match self.decimals.filter(|_| self.lengths.is_none()) {
            Some(decimals) => field.commit_decimals(decimals.min(12)).fixed_decimals(decimals.min(12)),
            None => field,
        };
        self.targeted(field.range(self.range_of(i)))
    }

    /// Field `i` as a slider line of the `Sliders` layout: its track over `track` (each field's range when unset),
    /// typing held to its range.
    fn slider(&self, i: usize, group: &Label, words: &LinkedWords, format: &Format, value: Mixed<Option<f64>>) -> SliderField<'static> {
        let range = self.range_of(i);
        let track = self.track.clone().unwrap_or_else(|| range.clone());
        let line = SliderField::new(self.name(i, group, words, format), Bind::given(number_of(value)), track).typed_range(range);
        let line = match (self.lengths, self.unit_kind) {
            (Some(units), _) => line.lengths(units),
            (None, Some(kind)) => line.unit_kind(kind),
            (None, None) => line,
        };
        self.slider_line(line)
    }

    fn scale_field(&self, i: usize, base: f64, caption: &Label, value: Mixed<Option<f64>>) -> NumberField<'static> {
        let (value, range, usable) = self.scaled(i, base, value);
        self.targeted(NumberField::new(caption.clone(), Bind::given(value)).unit_kind(UnitKind::Percent).range(range).enabled(usable))
    }

    /// The percentage view of field `i` as a slider line of the `Sliders` layout, its track the field's track in
    /// percent of `base`.
    fn scale_slider(&self, i: usize, base: f64, caption: &Label, value: Mixed<Option<f64>>) -> SliderField<'static> {
        let (value, range, usable) = self.scaled(i, base, value);
        let track = match (&self.track, usable) {
            (Some(track), true) => percent_of(base, *track.start())..=percent_of(base, *track.end()),
            (None, true) => range.clone(),
            // An unusable base shows a blank, disabled line over a track that has room to draw.
            (_, false) => 0.0..=100.0,
        };
        let line = SliderField::new(caption.clone(), Bind::given(number_of(value)), track).typed_range(range).unit_kind(UnitKind::Percent);
        self.slider_line(line.enabled(usable))
    }

    /// `line` as every slider line of the layout has it: inline, at the fields' decimals, aimed at the edit target.
    fn slider_line(&self, line: SliderField<'static>) -> SliderField<'static> {
        let line = line.layout(SliderFieldLayout::Inline);
        let line = match self.decimals {
            Some(decimals) => line.typed_decimals(decimals).field_decimals(FieldDecimals::Fixed(decimals)),
            None => line,
        };
        match self.edit_target {
            Some(target) => line.edit_target(target),
            None => line,
        }
    }

    /// Field `i`'s value and range as a percentage of `base`, and whether `base` can be one (positive and finite).
    fn scaled(&self, i: usize, base: f64, value: Mixed<Option<f64>>) -> (Mixed<Option<f64>>, RangeInclusive<f64>, bool) {
        let usable = base.is_finite() && base > 0.0;
        let value = match value {
            Mixed::Same(value) if usable => Mixed::Same(value.map(|value| percent_of(base, value))),
            _ => Mixed::Mixed,
        };
        let range = self.range_of(i);
        let range = if usable { percent_of(base, *range.start())..=percent_of(base, *range.end()) } else { 0.0..=0.0 };
        (value, range, usable)
    }
}

/// `value` as a percentage of `base`.
fn percent_of(base: f64, value: f64) -> f64 {
    value / base * 100.0
}

/// A field's part as a slider line's value: a blank part shows as mixed, with no thumb and an empty field.
fn number_of(value: Mixed<Option<f64>>) -> Mixed<f64> {
    match value {
        Mixed::Same(Some(value)) => Mixed::Same(value),
        _ => Mixed::Mixed,
    }
}

/// What one field of the group reported: a number field, or a slider line in the `Sliders` layout.
enum Part {
    Number(Box<NumberOutput>),
    Slider(Box<SliderFieldOutput>),
}

impl Part {
    /// Whether the field's caption link was clicked in this pass; a slider line's caption is no link.
    fn link(&self) -> bool {
        match self {
            Part::Number(out) => out.link,
            Part::Slider(_) => false,
        }
    }

    fn unparsed(&self) -> bool {
        match self {
            Part::Number(out) => out.edit.unparsed,
            Part::Slider(out) => out.edit.unparsed,
        }
    }

    /// Whether the field's text is deleted and no number is typed in its place ([`NumberOutput::empty_draft`]).
    fn empty_draft(&self) -> bool {
        match self {
            Part::Number(out) => out.empty_draft,
            Part::Slider(out) => out.empty_draft,
        }
    }

    /// Whether the field reported an edit in this pass.
    fn edited(&self) -> bool {
        match self {
            Part::Number(out) => !out.edit.events.is_empty(),
            Part::Slider(out) => !out.edit.events.is_empty(),
        }
    }

    /// How the field's edits stand at the end of the pass.
    fn outcome(&self) -> EditOutcome {
        match self {
            Part::Number(out) => EditOutcome::of(&out.edit.events),
            Part::Slider(out) => EditOutcome::of(&out.edit.events),
        }
    }
}

/// How a field's edits stand at the end of a pass, in the order in which the group adopts the fields. The end of a
/// gesture comes before a one-shot edit, which ends the group's gesture, and before a gesture that goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum EditOutcome {
    Canceled,
    Committed,
    Set,
    Running,
}

impl EditOutcome {
    fn of<V>(events: &EditEvents<V>) -> Self {
        match events.last() {
            Some(EditEvent::Cancel { .. }) => EditOutcome::Canceled,
            Some(EditEvent::Commit { .. }) => EditOutcome::Committed,
            Some(EditEvent::Set { .. }) => EditOutcome::Set,
            _ => EditOutcome::Running,
        }
    }
}

impl<const N: usize> Component for LinkedFields<'_, N> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = LinkedFieldsStyle;
    type Output = LinkedOutput<N>;

    fn style(cx: &StyleCx<'_>, _: LinkedFieldsStyleKey<N>) -> LinkedFieldsStyle {
        LinkedFieldsStyle { metrics: Metrics::new().gap(cx.control().gap), caption_height: grown_caption(cx, &LabelStyle::caption(cx)) }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let shown = shown_of(cx.value());
        let group = cx.label();
        let words = cx.words::<LinkedWords>();
        let gap = cx.gap();
        let sliders = self.layout == LinkedLayout::Sliders;
        let lines = self.lines();
        // Each field's size and its caption beside it, if any (`None`: no caption, or one inside the field).
        let mut fields: Vec<(Vec2, Option<Beside<'_>>)> = Vec::with_capacity(self.field_count(lines));
        for (i, value) in shown.iter().enumerate().take(lines) {
            fields.push(match self.shown_captions() {
                Some(captions) => {
                    let side = self.caption_side(Some(i), &captions[i]);
                    let key = ("field", i);
                    if sliders {
                        measure_captioned(cx, key, &captions[i], side, self.slider(i, &group, &words, cx.format(), *value))
                    } else {
                        measure_captioned(cx, key, &captions[i], side, self.field(i, &group, &words, cx.format(), *value).scrub_by_label())
                    }
                }
                None if sliders => (cx.built_child(("field", i), self.slider(i, &group, &words, cx.format(), *value), Proposal::Ideal), None),
                None => (cx.built_child(("field", i), self.field(i, &group, &words, cx.format(), *value), Proposal::Ideal), None),
            });
        }
        if let Some((base, captions)) = &self.scales {
            for (i, caption) in captions.iter().enumerate().take(lines) {
                let side = self.caption_side(None, caption);
                let key = ("scale", i);
                fields.push(if sliders {
                    measure_captioned(cx, key, caption, side, self.scale_slider(i, base[i], caption, shown[i]))
                } else {
                    measure_captioned(cx, key, caption, side, self.scale_field(i, base[i], caption, shown[i]).scrub_by_label())
                });
            }
        }
        // Measured also where only its room is kept, so that room is as wide as beside a link that shows.
        let link = if self.link_room() { cx.built_child("link", link_toggle("", Bind::given(false)), Proposal::Ideal).y } else { 0.0 };
        // Every line is as high as the highest field, caption or shown link.
        let line = fields.iter().fold(if self.linkable { link } else { 0.0 }, |line, (size, caption)| {
            let caption = if caption.is_some() { cx.style.caption_height } else { 0.0 };
            line.max(size.y).max(caption)
        });
        // The link's square is as wide as its line is high here. A least height or a higher rect stretches the lines, not
        // the link, so the label column hears of one room in both runs.
        let side = line.max(link);
        let gutter = self.layout == LinkedLayout::Gutter;
        // The link's square room and the gap before it, where the layout keeps it: before every caption in the gutter
        // layout (`lead`), at the end of the fields in the others (`room`).
        let link_room = if self.link_room() { side + gap } else { 0.0 };
        let (lead, room) = if gutter { (link_room, 0.0) } else { (0.0, link_room) };
        let column = in_cells(self.layout, ColumnLead::new(lead), link_room, gap);
        // A caption beside its field adds its label column and the gap; a field without one in the gutter, the lead.
        let width = fields.iter().fold(0.0_f32, |width, (size, caption)| {
            let beside = match caption {
                Some((caption, label, key, least)) => cx.label_column_with_control_min(*key, caption, label, column, *least) + gap,
                None => lead,
            };
            width.max(size.x + beside)
        });
        self.link_side = side;
        let cell = Vec2::new(width, line);
        let count = self.field_count(lines);
        let n = count as f32;
        let gaps = |fields: f32| (fields - 1.0).max(0.0) * gap;
        match self.layout {
            LinkedLayout::Row => Vec2::new(n * cell.x + gaps(n) + room, cell.y),
            LinkedLayout::Column | LinkedLayout::Sliders | LinkedLayout::Gutter => Vec2::new(cell.x + room, n * cell.y + gaps(n)),
            LinkedLayout::Columns => {
                let rows = count.div_ceil(2) as f32;
                Vec2::new(2.0 * cell.x + gap + room, rows * cell.y + gaps(rows))
            }
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, Parts<N>>> {
        Some(self.values.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let target_changed = cx.recall::<Memo<N>>().edit_target != self.edit_target;
        if target_changed {
            // The new target starts with no link history, so its link state is not read as a toggle.
            *cx.memory::<Memo<N>>() = Memo { edit_target: self.edit_target, ..Memo::default() };
        }
        let shown = cx.value().copied();
        let running = cx.gesture().is_some();
        let memo = cx.memory::<Memo<N>>();
        if target_changed || !running {
            memo.base = Some(shown_of(shown.as_ref()));
        }
        let was = std::mem::replace(&mut memo.before, memo.seen);
        // The link showed on in the last pass and not before it; a host that has turned it off again since keeps its values.
        let turned_on = memo.seen == Some(true) && was == Some(false) && self.link.value() != Some(&false);
        if let (true, LinkMode::Equal, Some(values)) = (turned_on, self.mode, shown)
            && let Mixed::Same(Some(first)) = values[0]
            && values.iter().any(|value| *value != Mixed::Same(Some(first)))
        {
            cx.set([Mixed::Same(Some(first)); N]);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let shown = shown_of(cx.value());
        let base = cx.recall::<Memo<N>>().base.unwrap_or(shown);
        let group = cx.label();
        let words = cx.words::<LinkedWords>();
        // Read once: the link child below may write the link's binding.
        let lines = self.lines();
        let link = self.link_room().then_some(self.link_side);
        let (cells, link_cell) = arrange(self.layout, self.field_count(lines), link, cx.content_rect.size(), cx.style.metrics.gap);
        let flow = Flow::new(cx.content_rect, cx.flow.is_rtl());
        let place = |logical: Rect| flow.to_physical(logical.translate(cx.content_rect.min.to_vec2()));
        // In the gutter layout every caption keeps the link and the gap free before it; a field without one starts past them.
        let link_room = link.map_or(0.0, |side| side + cx.style.metrics.gap);
        let lead = if self.layout == LinkedLayout::Gutter { link_room } else { 0.0 };
        let bare = |cell: Rect| Rect::from_min_max(pos2((cell.min.x + lead).min(cell.max.x), cell.min.y), cell.max);
        // Captions stacked in one column of cells share the widest one's width, so their fields start at one edge.
        let widths: Vec<f32> = (0..cells.len())
            .map(|at| {
                let (i, scale) = self.view(lines, at);
                match (scale, self.shown_captions()) {
                    (Some((_, caption)), _) => ui.label_width(("scale", i), caption, &self.caption_side(None, caption)),
                    (None, Some(captions)) => ui.label_width(("field", i), &captions[i], &self.caption_side(Some(i), &captions[i])),
                    (None, None) => 0.0,
                }
            })
            .collect();
        let leads: Vec<ColumnLead> = cells
            .iter()
            .map(|cell| {
                let stacked = cells.iter().zip(&widths).filter(|(other, _)| other.min.x == cell.min.x);
                let column = ColumnLead::new(lead).column(lead + stacked.fold(0.0, |widest: f32, (_, width)| widest.max(*width)));
                in_cells(self.layout, column, link_room, cx.style.metrics.gap).report_control_min()
            })
            .collect();

        // The fields are shown first, so the Tab order is the fields, then the link. The link's own pipeline reads,
        // applies and records its edit; the fields follow the state it shows after the pass, so their edits are
        // adopted once the link has been shown.
        let sliders = self.layout == LinkedLayout::Sliders;
        let children: Vec<Part> = cells
            .into_iter()
            .enumerate()
            .map(|(at, cell)| {
                let (i, scale) = self.view(lines, at);
                if let Some((base, caption)) = scale {
                    let side = self.caption_side(None, caption);
                    if sliders {
                        let line = self.scale_slider(i, base, caption, shown[i]);
                        Part::Slider(Box::new(ui.labelled_in_column_after(("scale", i), place(cell), leads[at], caption.clone(), side, line)))
                    } else {
                        let field = self.scale_field(i, base, caption, shown[i]).scrub_by_label();
                        Part::Number(Box::new(ui.labelled_in_column_after(("scale", i), place(cell), leads[at], caption.clone(), side, field)))
                    }
                } else {
                    match (self.shown_captions(), sliders) {
                        (Some(captions), true) => {
                            let line = self.slider(i, &group, &words, cx.format(), shown[i]);
                            let side = self.caption_side(Some(i), &captions[i]);
                            Part::Slider(Box::new(ui.labelled_in_column_after(("field", i), place(cell), leads[at], captions[i].clone(), side, line)))
                        }
                        (Some(captions), false) => {
                            let field = self.field(i, &group, &words, cx.format(), shown[i]).scrub_by_label();
                            let side = self.caption_side(Some(i), &captions[i]);
                            Part::Number(Box::new(ui.labelled_in_column_after(
                                ("field", i),
                                place(cell),
                                leads[at],
                                captions[i].clone(),
                                side,
                                field,
                            )))
                        }
                        (None, true) => {
                            Part::Slider(Box::new(ui.child(("field", i), place(bare(cell)), self.slider(i, &group, &words, cx.format(), shown[i]))))
                        }
                        (None, false) => {
                            Part::Number(Box::new(ui.child(("field", i), place(bare(cell)), self.field(i, &group, &words, cx.format(), shown[i]))))
                        }
                    }
                }
            })
            .collect();
        let linked = self.show_link(ui, place(link_cell), &words);
        self.caption_link = children.iter().take(lines).position(Part::link);
        self.unparsed = children.iter().any(Part::unparsed);
        // The edit of another field in this pass is not the empty field's.
        self.empty_draft = children.iter().any(Part::empty_draft) && !children.iter().any(|child| child.edited() && !child.empty_draft());
        self.adopt_edits(cx, &children, base, linked, lines);
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> LinkedOutput<N> {
        let memo = cx.memory::<Memo<N>>();
        memo.seen = self.link_shown;
        if self.gesture_base.is_some() {
            memo.base = self.gesture_base;
        }
        let mut edit = cx.edit_response();
        edit.unparsed |= self.unparsed;
        LinkedOutput { edit, link: self.link_event, caption_link: self.caption_link, empty_draft: self.empty_draft }
    }
}

/// A caption beside its field, as the measure sizes it: its text, side label, key and the field's least width.
type Beside<'a> = (&'a Label, SideLabel, (&'static str, usize), f32);

fn measure_captioned<'a>(
    cx: &MeasureCx<'_, impl Component>,
    key: (&'static str, usize),
    caption: &'a Label,
    side: SideLabel,
    child: impl Show,
) -> (Vec2, Option<Beside<'a>>) {
    let mut child = cx.with_changes(child);
    let least = (side.layout == FieldLayout::Beside).then(|| cx.labelled(key, &side, &mut child, Proposal::Min).x);
    let size = cx.labelled(key, &side, &mut child, Proposal::Ideal);
    (size, least.map(|least| (caption, side, key, least)))
}

/// `column` for captions in the cells `arrange` makes: `link_room` is the link's side and the gap before it, 0 without
/// room for the link.
fn in_cells(layout: LinkedLayout, column: ColumnLead, link_room: f32, gap: f32) -> ColumnLead {
    match layout {
        LinkedLayout::Column | LinkedLayout::Sliders => column.cells(1, link_room),
        LinkedLayout::Columns => column.cells(2, gap + link_room),
        // A gutter's cells are as wide as the row, and a row's captions are inside their fields.
        LinkedLayout::Gutter | LinkedLayout::Row => column,
    }
}

/// The rects of the `n` fields and of the link in a room of `size`, in logical coordinates from its start edge and top.
/// `link` is the link's side as measured: the link stays centred on its line or lines however high they are, and takes
/// the height of a line lower than it. Without `link` the fields take the link's room, and the link's rect is empty.
fn arrange(layout: LinkedLayout, n: usize, link: Option<f32>, size: Vec2, gap: f32) -> (Vec<Rect>, Rect) {
    let rect = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), Vec2::new(w, h));
    let count = n.max(1) as f32;
    // The link's side and the room it takes with the gap before it.
    let (side, room) = link.map_or((0.0, 0.0), |side| (side, side + gap));
    // The link at `x`, in lines `line` high, centred between `top` and `top + within`.
    let link_at = |x: f32, line: f32, top: f32, within: f32| {
        let height = side.min(line);
        rect(x, top + (within - height) / 2.0, side, height)
    };
    match layout {
        LinkedLayout::Row => {
            let width = ((size.x - room - (count - 1.0) * gap) / count).max(0.0);
            let mut cells = Vec::with_capacity(n);
            let mut link = link_at(0.0, size.y, 0.0, size.y);
            let mut x = 0.0;
            for i in 0..n {
                cells.push(rect(x, 0.0, width, size.y));
                x += width + gap;
                if i == 0 {
                    link = link_at(x, size.y, 0.0, size.y);
                    x += room;
                }
            }
            (cells, link)
        }
        LinkedLayout::Column => {
            let height = ((size.y - (count - 1.0) * gap) / count).max(0.0);
            let width = (size.x - room).max(0.0);
            let cells = (0..n).map(|i| rect(0.0, i as f32 * (height + gap), width, height)).collect();
            (cells, link_at(width + gap, height, 0.0, size.y))
        }
        LinkedLayout::Sliders => {
            // Every line keeps the link's room, so the tracks end together; the link stands at the last line's end.
            let height = ((size.y - (count - 1.0) * gap) / count).max(0.0);
            let width = (size.x - room).max(0.0);
            let top = |i: usize| i as f32 * (height + gap);
            let cells = (0..n).map(|i| rect(0.0, top(i), width, height)).collect();
            (cells, link_at(width + gap, height, top(n.max(1) - 1), height))
        }
        LinkedLayout::Gutter => {
            let height = ((size.y - (count - 1.0) * gap) / count).max(0.0);
            let cells = (0..n).map(|i| rect(0.0, i as f32 * (height + gap), size.x, height)).collect();
            (cells, link_at(0.0, height, 0.0, size.y))
        }
        LinkedLayout::Columns => {
            let first = n.div_ceil(2);
            let rows = first.max(1) as f32;
            let height = ((size.y - (rows - 1.0) * gap) / rows).max(0.0);
            let width = ((size.x - gap - room) / 2.0).max(0.0);
            let second = width + gap + room;
            let cells = (0..n)
                .map(|i| {
                    if i < first {
                        rect(0.0, i as f32 * (height + gap), width, height)
                    } else {
                        rect(second, (i - first) as f32 * (height + gap), width, height)
                    }
                })
                .collect();
            (cells, link_at(width + gap, height, 0.0, size.y))
        }
    }
}

/// The value of the fields when the binding shows none: every part mixed.
fn shown_of<const N: usize>(shown: Option<&Parts<N>>) -> Parts<N> {
    shown.copied().unwrap_or([Mixed::Mixed; N])
}

/// The parts after `events` of one field, which started from `start`. `parts` gives the parts for a value of the field, and
/// a canceled edit leaves `start`.
fn landed_parts<V, const N: usize>(events: &EditEvents<V>, start: Parts<N>, parts: impl Fn(&V) -> Parts<N>) -> Parts<N> {
    events.iter().fold(start, |now, event| match event {
        EditEvent::Cancel { .. } => start,
        _ => event.value().map_or(now, &parts),
    })
}

/// The parts after field `changed` became `new`, under the link: `base` are the parts the gesture began with. The
/// edit's mixed parts are the ones it leaves alone. Unlinked, or with a blank `new`, only the field changes. A blank
/// or mixed field takes no part in a ratio, and a mixed field has no number to scale; an equal link sets every field.
fn follow<const N: usize>(
    mode: LinkMode,
    linked: bool,
    base: Parts<N>,
    changed: usize,
    new: Option<f64>,
    ranges: &[RangeInclusive<f64>; N],
) -> Parts<N> {
    let mut alone = base;
    alone[changed] = Mixed::Same(new);
    let (true, Some(new)) = (linked, new) else { return alone };
    let numbers = base.map(|part| part.same().copied().flatten().unwrap_or(0.0));
    match mode {
        LinkMode::Ratio => {
            let Mixed::Same(Some(_)) = base[changed] else { return alone };
            let scaled = follow_ratio(numbers, changed, new, ranges);
            std::array::from_fn(|i| if i == changed || matches!(base[i], Mixed::Same(Some(_))) { Mixed::Same(Some(scaled[i])) } else { base[i] })
        }
        LinkMode::Equal => {
            let equal = follow_equal(numbers, changed, new);
            std::array::from_fn(|i| Mixed::Same(Some(equal[i].max(*ranges[i].start()).min(*ranges[i].end()))))
        }
    }
}

/// The values after field `changed` became `new` under a ratio link: every value scaled by `new / values[changed]`,
/// the factor lowered so no value leaves its range in `ranges`. An old value of zero scales nothing: only `changed`
/// moves. A gesture passes the values at its start, so the ratio never drifts.
pub fn follow_ratio<const N: usize>(values: [f64; N], changed: usize, new: f64, ranges: &[RangeInclusive<f64>; N]) -> [f64; N] {
    let old = values[changed];
    if old == 0.0 || !old.is_finite() || !new.is_finite() {
        let mut out = values;
        out[changed] = new;
        return out;
    }
    let wanted = new / old;
    let mut factor = wanted;
    for (value, range) in values.iter().zip(ranges) {
        if *value == 0.0 {
            continue;
        }
        let (a, b) = (range.start() / value, range.end() / value);
        let (low, high) = if *value > 0.0 { (a, b) } else { (b, a) };
        factor = factor.max(low).min(high);
    }
    // Multiplying before dividing keeps `100 * 200 / 500`-style results free of rounding noise.
    let mut out = values.map(|value| if factor == wanted { value * new / old } else { value * factor });
    out[changed] = if factor == wanted { new } else { old * factor };
    out
}

/// The values after field `changed` became `new` under an equal link: all `new`.
pub fn follow_equal<const N: usize>(values: [f64; N], _changed: usize, new: f64) -> [f64; N] {
    values.map(|_| new)
}
