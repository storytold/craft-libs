//! `LinkedFields`: number fields joined by a link toggle that keeps their values in proportion (width and height) or
//! equal (four sides).

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::NumberField;
use crate::buttons::ToggleButton;
use crate::contract::{
    Bind, BindMut, ColumnLead, Common, Component, Cx, Edit as _, EditResponse, FieldLayout, GlyphLabel, LabelKind, MeasureCx, Outcome, PaintUi,
    Props as _, Remember as _, Role, SideLabel, WordSetCx as _,
};
use crate::runtime::env::{Label, LengthUnits, UnitKind};
use crate::style::{ComponentStyle, StyleCx};
use craft_behavior::{EditEvents, Flow, IconId, Metrics, Mixed, Proposal, Sense};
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
    #[style(metrics)]
    metrics: Metrics,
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
/// moves alone.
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
    /// The field whose caption link was clicked, kept from `paint` to `finish`.
    caption_link: Option<usize>,
    /// Whether any dimension or percentage child has a draft that cannot be accepted.
    unparsed: bool,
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
    /// The target of the fields' edits ([`NumberField::edit_target`]), set by [`edit_target`](Self::edit_target).
    edit_target: Option<egui::IdSalt>,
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
            caption_link: None,
            unparsed: false,
            sides: std::array::from_fn(|_| None),
            mode: LinkMode::Ratio,
            layout: LinkedLayout::Row,
            captions: None,
            scales: None,
            ranges: None,
            lengths: None,
            unit_kind: None,
            edit_target: None,
        }
        .label(label)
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

    fn field_count(&self) -> usize {
        if self.scales.is_some() { 2 * N } else { N }
    }

    fn view(&self, at: usize) -> (usize, Option<(f64, &Label)>) {
        if at < N {
            (at, None)
        } else {
            let i = at - N;
            (i, self.scales.as_ref().map(|(base, captions)| (base[i], &captions[i])))
        }
    }

    fn name(&self, i: usize, group: &Label, words: &LinkedWords, format: &Format) -> Label {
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
            LinkedLayout::Column | LinkedLayout::Columns | LinkedLayout::Gutter => side,
        }
    }

    fn field(&self, i: usize, group: &Label, words: &LinkedWords, format: &Format, value: Mixed<Option<f64>>) -> NumberField<'static> {
        let name = self.name(i, group, words, format);
        let field = match (self.lengths, self.unit_kind) {
            (Some(units), _) => NumberField::length(name, Bind::given(value), units),
            (None, Some(kind)) => NumberField::new(name, Bind::given(value)).unit_kind(kind),
            (None, None) => NumberField::new(name, Bind::given(value)),
        };
        self.targeted(field.range(self.range_of(i)))
    }

    fn scale_field(&self, i: usize, base: f64, caption: &Label, value: Mixed<Option<f64>>) -> NumberField<'static> {
        let usable = base.is_finite() && base > 0.0;
        let scale = |value: f64| value / base * 100.0;
        let value = match value {
            Mixed::Same(value) if usable => Mixed::Same(value.map(scale)),
            _ => Mixed::Mixed,
        };
        let range = self.range_of(i);
        let range = if usable { scale(*range.start())..=scale(*range.end()) } else { 0.0..=0.0 };
        self.targeted(NumberField::new(caption.clone(), Bind::given(value)).unit_kind(UnitKind::Percent).range(range).enabled(usable))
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
        LinkedFieldsStyle { metrics: Metrics::new().gap(cx.control().gap) }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let shown = shown_of(cx.value());
        let group = cx.label();
        let words = cx.words::<LinkedWords>();
        let gap = cx.gap();
        // Each field's size and its caption beside it, if any (`None`: no caption, or one inside the field).
        let mut fields: Vec<(Vec2, Option<Beside<'_>>)> = Vec::with_capacity(self.field_count());
        for (i, value) in shown.iter().enumerate() {
            let mut field = self.field(i, &group, &words, cx.format(), *value);
            fields.push(match &self.captions {
                Some(captions) => {
                    let side = self.caption_side(Some(i), &captions[i]);
                    let size = cx.labelled(("field", i), &side, &mut field, Proposal::Ideal);
                    (size, (side.layout != FieldLayout::Inside).then_some((&captions[i], side, ("field", i))))
                }
                None => (cx.child(("field", i), &mut field, Proposal::Ideal), None),
            });
        }
        if let Some((base, captions)) = &self.scales {
            for (i, caption) in captions.iter().enumerate() {
                let mut field = self.scale_field(i, base[i], caption, shown[i]);
                let side = self.caption_side(None, caption);
                let size = cx.labelled(("scale", i), &side, &mut field, Proposal::Ideal);
                fields.push((size, (side.layout != FieldLayout::Inside).then_some((caption, side, ("scale", i)))));
            }
        }
        let link = cx.child("link", &mut link_toggle("", Bind::given(false)), Proposal::Ideal);
        let side = fields.iter().fold(link.y, |side, (size, _)| side.max(size.y));
        // In the gutter layout the link, as wide as a row is high, and the gap come before every caption.
        let lead = if self.layout == LinkedLayout::Gutter { side + gap } else { 0.0 };
        // A caption beside its field adds its label column and the gap; a field without one in the gutter, the lead.
        let cell = fields.iter().fold(Vec2::new(0.0, side), |cell, (size, caption)| {
            let room = match caption {
                Some((caption, label, key)) => cx.label_column(*key, caption, label, lead) + gap,
                None => lead,
            };
            cell.max(Vec2::new(size.x + room, size.y))
        });
        let count = self.field_count();
        let n = count as f32;
        match self.layout {
            LinkedLayout::Row => Vec2::new(n * cell.x + side + n * gap, cell.y),
            LinkedLayout::Column => Vec2::new(cell.x + gap + side, n * cell.y + (n - 1.0).max(0.0) * gap),
            LinkedLayout::Gutter => Vec2::new(cell.x, n * cell.y + (n - 1.0).max(0.0) * gap),
            LinkedLayout::Columns => {
                let rows = count.div_ceil(2) as f32;
                Vec2::new(2.0 * cell.x + 2.0 * gap + side, rows * cell.y + (rows - 1.0).max(0.0) * gap)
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
        let ranges: [RangeInclusive<f64>; N] = std::array::from_fn(|i| self.range_of(i));
        let mode = self.mode;
        let (cells, link_cell) = arrange(self.layout, self.field_count(), cx.rect.size(), cx.style.metrics.gap);
        let flow = Flow::new(cx.rect, cx.env.direction().is_rtl());
        let place = |logical: Rect| flow.to_physical(logical.translate(cx.rect.min.to_vec2()));
        // In the gutter layout every caption keeps the link and the gap free before it; a field without one starts past them.
        let lead = if self.layout == LinkedLayout::Gutter { link_cell.width() + cx.style.metrics.gap } else { 0.0 };
        let bare = |cell: Rect| Rect::from_min_max(pos2((cell.min.x + lead).min(cell.max.x), cell.min.y), cell.max);
        // Captions stacked in one column of cells share the widest one's width, so their fields start at one edge.
        let widths: Vec<f32> = (0..cells.len())
            .map(|at| {
                let (i, scale) = self.view(at);
                match (scale, &self.captions) {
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
                ColumnLead::new(lead).column(lead + stacked.fold(0.0, |widest: f32, (_, width)| widest.max(*width)))
            })
            .collect();

        // The fields are shown first, so the Tab order is the fields, then the link. The link's own pipeline reads,
        // applies and records its edit; the fields follow the state it shows after the pass, so their edits are
        // adopted once the link has been shown.
        let children: Vec<_> = cells
            .into_iter()
            .enumerate()
            .map(|(at, cell)| {
                let (i, scale) = self.view(at);
                if let Some((base, caption)) = scale {
                    let field = self.scale_field(i, base, caption, shown[i]);
                    ui.labelled_in_column_after(
                        ("scale", i),
                        place(cell),
                        leads[at],
                        caption.clone(),
                        self.caption_side(None, caption),
                        field.scrub_by_label(),
                    )
                } else {
                    let field = self.field(i, &group, &words, cx.format(), shown[i]);
                    match &self.captions {
                        Some(captions) => ui.labelled_in_column_after(
                            ("field", i),
                            place(cell),
                            leads[at],
                            captions[i].clone(),
                            self.caption_side(Some(i), &captions[i]),
                            field.scrub_by_label(),
                        ),
                        None => ui.child(("field", i), place(bare(cell)), field),
                    }
                }
            })
            .collect();
        let link = ui.child("link", place(link_cell), link_toggle(mode.label(&words), self.link.reborrowed()));
        let is_on = |shown: &Mixed<Arc<bool>>| matches!(shown, Mixed::Same(on) if **on);
        let linked = link.shown.as_ref().is_some_and(is_on);
        self.link_shown = link.shown.as_ref().map(is_on);
        self.link_event = link.edit.events;
        self.caption_link = children.iter().take(N).position(|child| child.link);
        self.unparsed = children.iter().any(|child| child.unparsed);
        for (i, child) in children.iter().enumerate() {
            let (changed, scale) = self.view(i);
            cx.adopt(child, &base, |value, mine| {
                let value = value.map(|value| scale.map_or(value, |(base, _)| base * value / 100.0));
                *mine = follow(mode, linked, base, changed, value, &ranges);
            });
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> LinkedOutput<N> {
        cx.memory::<Memo<N>>().seen = self.link_shown;
        let mut edit = cx.edit_response();
        edit.unparsed |= self.unparsed;
        LinkedOutput { edit, link: self.link_event, caption_link: self.caption_link }
    }
}

/// A caption beside its field, as the measure sizes it: its text, its side label and its key.
type Beside<'a> = (&'a Label, SideLabel, (&'static str, usize));

/// The rects of the `n` fields and of the link in a room of `size`, in logical coordinates from its start edge and top.
fn arrange(layout: LinkedLayout, n: usize, size: Vec2, gap: f32) -> (Vec<Rect>, Rect) {
    let rect = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), Vec2::new(w, h));
    let count = n.max(1) as f32;
    match layout {
        LinkedLayout::Row => {
            let side = size.y;
            let width = ((size.x - side - count * gap) / count).max(0.0);
            let mut cells = Vec::with_capacity(n);
            let mut link = rect(0.0, 0.0, side, side);
            let mut x = 0.0;
            for i in 0..n {
                cells.push(rect(x, 0.0, width, size.y));
                x += width + gap;
                if i == 0 {
                    link = rect(x, 0.0, side, size.y);
                    x += side + gap;
                }
            }
            (cells, link)
        }
        LinkedLayout::Column => {
            let height = ((size.y - (count - 1.0) * gap) / count).max(0.0);
            let width = (size.x - gap - height).max(0.0);
            let cells = (0..n).map(|i| rect(0.0, i as f32 * (height + gap), width, height)).collect();
            (cells, rect(width + gap, (size.y - height) / 2.0, height, height))
        }
        LinkedLayout::Gutter => {
            let height = ((size.y - (count - 1.0) * gap) / count).max(0.0);
            let cells = (0..n).map(|i| rect(0.0, i as f32 * (height + gap), size.x, height)).collect();
            (cells, rect(0.0, (size.y - height) / 2.0, height, height))
        }
        LinkedLayout::Columns => {
            let first = n.div_ceil(2);
            let rows = first.max(1) as f32;
            let height = ((size.y - (rows - 1.0) * gap) / rows).max(0.0);
            let width = ((size.x - 2.0 * gap - height) / 2.0).max(0.0);
            let second = width + gap + height + gap;
            let cells = (0..n)
                .map(|i| {
                    if i < first {
                        rect(0.0, i as f32 * (height + gap), width, height)
                    } else {
                        rect(second, (i - first) as f32 * (height + gap), width, height)
                    }
                })
                .collect();
            (cells, rect(width + gap, (size.y - height) / 2.0, height, height))
        }
    }
}

/// The value of the fields when the binding shows none: every part mixed.
fn shown_of<const N: usize>(shown: Option<&Parts<N>>) -> Parts<N> {
    shown.copied().unwrap_or([Mixed::Mixed; N])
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
