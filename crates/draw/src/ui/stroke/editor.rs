//! [`StrokeEditor`]: the stroke editor's body, the one a popover or a docked panel hosts.

use std::borrow::Cow;
use std::ops::RangeInclusive;

use craft_behavior::{CancelReason, ColumnWidth, DisplayOrder, EditEvent, EditEvents, IconId, ItemSource, Mixed, Selection, Value};
use craft_theme::variant::Tone;
use craft_ui::choice::{Checkbox, Segmented};
use craft_ui::contract::{
    Bind, Entry, NoValue, Outcome, Props as _, Remember as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
};
use craft_ui::display::{Divider, Shade, Text};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::{Grid, Stack};
use craft_ui::list::{List, ListRow, ThumbAspect, ThumbSize};
use craft_ui::pickers::Select;
use craft_ui::primitives::{ContentPainterCx, IconSpec};
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::style::TypeRole;
use craft_ui::text::NumberField;
use egui::{Rect, Response, Ui};
use std::sync::Arc;

use super::{
    DashAlign, DashUnit, LineCap, LineJoin, LineStyle, StrokeAlign, StrokeChoiceRow, StrokeField, StrokeMixed, StrokePreview, StrokeSections,
    StrokeStyle, StrokeWords,
};

/// The width of a preset row's line sample as a multiple of its height.
const PRESET_ASPECT: (u16, u16) = (8, 1);
/// The dash and gap fields in a row: Illustrator's six in two rows, so each field keeps the width of its widest value.
const DASH_FIELDS: usize = 3;
/// The dash and gap fields the editor always shows (Illustrator's Stroke panel).
const DASH_SHOWN: usize = 6;
/// The columns of a row of dash and gap fields.
const DASH_COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content; DASH_FIELDS];

/// The preset rows, in list order.
const PRESETS: [LineStyle; 3] = [LineStyle::Solid, LineStyle::Dashed, LineStyle::Dotted];

/// What the stroke editor reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the editor's event"]
pub struct StrokeEditorOutput {
    /// The editor's whole area.
    pub response: Response,
    /// The valid changes, in order, each the whole new style: a preset row, a select, a segmented button and the check
    /// are `Set`s; a number field's typed value is a `Set` and its scrub a gesture (Escape cancels). A number field left
    /// empty keeps its value, except that a dash or gap field after the first ends the pattern there. A style that fails
    /// [`StrokeStyle::validate`] is never reported. A binding that writes through has them already.
    pub events: EditEvents<StrokeStyle>,
    /// The control the first event came from, so the host coalesces one field's edits into one undo step.
    /// [`event_fields`](Self::event_fields) has the control of every event.
    pub field: Option<StrokeField>,
    /// The control each of the [`events`](Self::events) came from, in the same order and as many. Several controls can
    /// report in one pass, for example when an assistive tool sets one while another is edited. Each edit then starts
    /// from the style that the edit before it leaves.
    pub event_fields: Vec<StrokeField>,
    /// The number field whose text the user deleted, until a number is typed in its place or the edit ends
    /// ([`NumberOutput::empty_draft`](craft_ui::text::NumberOutput::empty_draft)). An `Update` from that field
    /// ([`event_fields`](Self::event_fields)) then has the number from before the typing. A host that edits several
    /// strokes gives each stroke its own number back instead of writing this one to all of them.
    pub empty_draft: Option<StrokeField>,
    /// A pick in a [`StrokeChoiceRow`]: the row's id and the choice's id.
    pub choice: Option<(String, String)>,
}

impl Outcome for StrokeEditorOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The stroke editor's body (PhotoCraft's Stroke Options popover body; VectorCraft's and DesignCraft's stroke panels
/// with [`StrokeSections::PANEL`]). It edits the host's [`StrokeStyle`] and reports every valid change at once; there
/// is no OK button (lead call 21).
///
/// - Presets ([`StrokeSections::PRESETS`]): Solid, Dashed (`[4, 2]`), Dotted (`[0, 2]`, round caps) in a list, each
///   with a line sample drawn at opacity 1; the row matching [`StrokeStyle::line_style`] is selected, none for Custom.
///   Picking one applies [`StrokeStyle::with_line_style`].
/// - Rows: Alignment (Inside, Center, Outside; enabled only when [`closed`](Self::closed)); Caps (Butt / Flat, Round,
///   Square; disabled for a solid closed path unless [`caps_on_closed`](Self::caps_on_closed)); Corners (Miter, Round, Bevel; enabled only with
///   [`corners`](Self::corners)); the app's [`rows`](Self::rows); Miter limit (1–500, `×`; enabled only for Miter
///   corners); Opacity ([`StrokeSections::OPACITY`], 0–100 %, stored 0..=1). Choices are selects, or segmented icon
///   buttons with [`StrokeSections::ICONS`]. Under the rows of an open path: "Open paths use centered strokes".
/// - Dashes ([`StrokeSections::DASHES`]): a "Dashed line" check (setting it applies the Dashed preset, clearing it
///   Solid); while dashed, a hint by [`StrokeStyle::dash_unit`], then Illustrator's six fields in two rows of
///   three, dash, gap, dash / gap, dash, gap (0–10000, `×`, or `pt` for document units), each with its word under
///   it. A field shows its entry of [`StrokeStyle::dashes`] or is blank; typing in the blank after the pattern adds
///   an entry, the blanks after it are off, and clearing a field after the first ends the pattern there. A field's
///   tooltip says which dash or gap it sets and, while the pattern has an odd number of lengths, how it repeats
///   without its last gap. A pattern longer than six continues in further rows of three, up to the blank gap after a
///   last dash. Then "Dash offset" (±1,000,000) and, with
///   [`StrokeSections::DASH_ALIGN`], "Align dashes" (Exact, Corners).
/// - While the style fails [`StrokeStyle::validate`], the invalid word shows at the end and nothing is reported.
/// - [`mixed`](Self::mixed): a mixed field shows the mixed state and lights no button or preset; the first edit sets it
///   for all.
/// - [`host_labels`](Self::host_labels): shown in a host's [`FieldGroup`], the labeled rows read that group's label
///   column, so their controls start where the controls of the host's rows start.
///
/// ```ignore
/// let out = StrokeEditor::new("Stroke", Bind::bound(&mut style)).sections(StrokeSections::PANEL).show(ui);
/// ```
#[must_use = "show the editor with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct StrokeEditor<'a> {
    label: Label,
    value: Bind<'a, StrokeStyle>,
    sections: StrokeSections,
    closed: bool,
    caps_on_closed: bool,
    corners: bool,
    mixed: StrokeMixed,
    rows: &'a [StrokeChoiceRow<'a>],
    host_labels: bool,
    /// The target of the number fields' edits, set by [`edit_target`](Self::edit_target).
    edit_target: Option<egui::IdSalt>,
}

impl<'a> StrokeEditor<'a> {
    /// The editor named `label` over `value`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, StrokeStyle>) -> Self {
        Self {
            label: label.into(),
            value,
            sections: StrokeSections::default(),
            closed: true,
            caps_on_closed: false,
            corners: true,
            mixed: StrokeMixed::default(),
            rows: &[],
            host_labels: false,
            edit_target: None,
        }
    }

    /// Which parts show; [`StrokeSections::POPOVER`] by default.
    pub fn sections(mut self, sections: StrokeSections) -> Self {
        self.sections = sections;
        self
    }

    /// Whether the stroked path is closed: alignment applies and caps need dashes, unless
    /// [`caps_on_closed`](Self::caps_on_closed) is set. True by default.
    pub fn closed(mut self, closed: bool) -> Self {
        self.closed = closed;
        self
    }

    /// Whether the Caps row stays enabled on a closed path without dashes. False by default: the row is then disabled
    /// for a solid closed path and enabled for an open or dashed one.
    pub fn caps_on_closed(mut self, enabled: bool) -> Self {
        self.caps_on_closed = enabled;
        self
    }

    /// Whether the path has corners for the Corners and Miter limit rows (an ellipse has none). True by default.
    pub fn corners(mut self, corners: bool) -> Self {
        self.corners = corners;
        self
    }

    /// The fields that differ across the host's selection.
    pub fn mixed(mut self, mixed: &StrokeMixed) -> Self {
        self.mixed = *mixed;
        self
    }

    /// The app's choice rows, after the Corners row.
    pub fn rows(mut self, rows: &'a [StrokeChoiceRow<'a>]) -> Self {
        self.rows = rows;
        self
    }

    /// Whether the editor's labeled rows read the label column of the [`FieldGroup`] the host shows the editor in, so
    /// their controls start where the controls of the host's rows in that group start. False by default: the rows
    /// then share a label column of their own.
    pub fn host_labels(mut self, on: bool) -> Self {
        self.host_labels = on;
        self
    }

    /// Identifies the target of the editor's edits, for an editor reused across drawings or selections
    /// ([`NumberField::edit_target`]). Changing the key discards a value typed into a number field (Miter limit,
    /// Opacity, the dash and gap fields, Dash offset) and not yet committed, with its editor Undo/Redo and
    /// input-method composition, even when the new target has the same style, so a later Enter or blur does not
    /// commit it to the new target. Changing the key also drops the invalid edit the editor shows. The fields keep
    /// their identity and focus.
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    /// Shows the editor.
    pub fn show(self, ui: &mut Ui) -> StrokeEditorOutput {
        let StrokeEditor { label, mut value, sections, closed, caps_on_closed, corners, mixed, rows, host_labels, edit_target } = self;
        let env = Env::of(ui);
        let words = env.words::<StrokeWords>();
        let name: Arc<str> = label.as_str().into();
        let mut found = Found::default();
        let shown = Stack::new().label(label).show(ui, |ui, cx| {
            found = Found::default();
            let held = match value.reborrow().read(cx) {
                Some(Mixed::Same(held)) => held,
                _ => StrokeStyle::default(),
            };
            let kept = cx.memory::<Pending>().clone();
            let style = match kept.0 {
                Some((target, _, _)) if target != edit_target => {
                    *cx.memory::<Pending>() = Pending(None);
                    held.clone()
                }
                Some((target, base, draft)) if target == edit_target && base == held => draft,
                _ => held.clone(),
            };
            let body = Body {
                words: &words,
                style: &style,
                sections,
                closed,
                caps_on_closed,
                corners,
                mixed,
                rows,
                host_labels,
                name: name.clone(),
                edit_target,
            };
            body.show(ui, &mut found);
            if !found.events.is_empty() {
                for event in &found.events {
                    let _ = value.reborrow().write(cx, event);
                }
                *cx.memory::<Pending>() = Pending(None);
            } else if let Some(draft) = found.invalid.take() {
                *cx.memory::<Pending>() = Pending(Some((edit_target, held, draft)));
            }
        });
        StrokeEditorOutput {
            response: shown.output,
            events: found.events,
            field: found.fields.first().copied(),
            event_fields: found.fields,
            empty_draft: found.empty_draft,
            choice: found.choice,
        }
    }
}

/// The invalid edit the user last made on `base` for the edit target: the fields show it and the message names it
/// while the host's value matches. Changing the edit target or making a valid edit clears it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Pending(Option<(Option<egui::IdSalt>, StrokeStyle, StrokeStyle)>);

/// What one pass found: the events of the controls, the field of each event, the picked line style, the number field
/// whose text is deleted, a choice pick and the last invalid edit.
#[derive(Default)]
struct Found {
    events: EditEvents<StrokeStyle>,
    fields: Vec<StrokeField>,
    line_style: Option<LineStyle>,
    empty_draft: Option<StrokeField>,
    choice: Option<(String, String)>,
    invalid: Option<StrokeStyle>,
}

impl Found {
    /// The style that the controls so far leave: `style` while none reported a valid one.
    fn left(&self, style: &StrokeStyle) -> StrokeStyle {
        self.events.landed().unwrap_or(style).clone()
    }

    /// Takes the events of the control `field`.
    fn push(&mut self, field: StrokeField, events: impl Into<EditEvents<StrokeStyle>>) {
        for event in events.into() {
            if let Some(style) = event.value().filter(|style| style.validate().is_err()) {
                self.invalid = Some(style.clone());
            }
            if let Some(event) = checked(event) {
                // `push` can fold the event with the one before, which came from the same control.
                self.events.push(event);
                self.fields.resize(self.events.len(), field);
            }
        }
    }

    /// Whether the line style picked in this pass wrote the value of `field`, as [`StrokeStyle::with_line_style`] does.
    fn is_written(&self, field: StrokeField) -> bool {
        match field {
            StrokeField::Dash(_) | StrokeField::DashOffset => self.line_style.is_some(),
            StrokeField::Cap => self.line_style == Some(LineStyle::Dotted),
            _ => false,
        }
    }

    /// Takes the events of the control `field`: each value set by `set` in the style that the controls before it leave.
    /// A value from before an edit, which a cancel or deleted text gives back, does not replace one that a picked line
    /// style wrote.
    fn edit<T>(&mut self, field: StrokeField, style: &StrokeStyle, events: EditEvents<T>, set: impl Fn(&mut StrokeStyle, T)) {
        if events.is_empty() {
            return;
        }
        let base = self.left(style);
        let is_written = self.is_written(field);
        let is_empty = self.empty_draft == Some(field);
        let edits: EditEvents<StrokeStyle> = events
            .into_iter()
            .map(|event| {
                let gives_back = matches!(event, EditEvent::Cancel { .. }) || (is_empty && matches!(event, EditEvent::Update { .. }));
                event.map(|value| {
                    let mut next = base.clone();
                    if !(is_written && gives_back) {
                        set(&mut next, value);
                    }
                    next
                })
            })
            .collect();
        self.push(field, edits);
    }

    /// Notes that the text of the number field `field` is deleted, when `is_empty`.
    fn note_empty(&mut self, field: StrokeField, is_empty: bool) {
        if is_empty {
            self.empty_draft = Some(field);
        }
    }
}

/// The event as the editor reports it: a style that fails [`StrokeStyle::validate`] is never reported, so a gesture
/// whose value turns invalid ends in a cancel.
fn checked(event: EditEvent<StrokeStyle>) -> Option<EditEvent<StrokeStyle>> {
    let valid = |style: &StrokeStyle| style.validate().is_ok();
    match event {
        EditEvent::Update { ref value, .. } if !valid(value) => None,
        EditEvent::Set { ref after, .. } if !valid(after) => None,
        EditEvent::Commit { id, before, ref after, .. } if !valid(after) => Some(EditEvent::cancel(id, CancelReason::Refused, Some(before))),
        event => Some(event),
    }
}

/// The preset rows as the list's item source: the position is the key.
struct PresetRows;

impl DisplayOrder<usize> for PresetRows {
    fn len(&self) -> usize {
        PRESETS.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn text(&self, _at: usize) -> Option<Cow<'_, str>> {
        None
    }
}

impl ItemSource<usize> for PresetRows {}

/// One pass of the editor: what it draws from.
struct Body<'a> {
    words: &'a StrokeWords,
    /// The host's value, or the pending invalid edit made on it.
    style: &'a StrokeStyle,
    sections: StrokeSections,
    closed: bool,
    caps_on_closed: bool,
    corners: bool,
    mixed: StrokeMixed,
    rows: &'a [StrokeChoiceRow<'a>],
    /// The labeled rows read the label column of the group around the editor.
    host_labels: bool,
    /// The name of the edits, for the host's undo.
    name: Arc<str>,
    /// The target of the number fields' edits.
    edit_target: Option<egui::IdSalt>,
}

impl Body<'_> {
    /// Shows `body`'s labeled rows as a group named `label`: a [`FieldGroup`] with a label column of its own, or with
    /// `host_labels` a stack as wide, whose rows read the label column of the group around the editor.
    fn group(&self, ui: &mut Ui, label: &Label, salt: Option<&'static str>, mut body: impl FnMut(&mut Ui)) {
        if self.host_labels {
            let stack = Stack::new().label(label.clone()).sizing(Sizing::FillWidth);
            match salt {
                Some(salt) => stack.id_salt(salt),
                None => stack,
            }
            .show(ui, |ui, _| body(ui));
        } else {
            let group = FieldGroup::new(label.clone());
            match salt {
                Some(salt) => group.id_salt(salt),
                None => group,
            }
            .show(ui, |ui, _| body(ui));
        }
    }

    /// Reports the one-step change to the line style `preset`.
    fn set_line_style(&self, found: &mut Found, field: StrokeField, preset: LineStyle) {
        let before = found.left(self.style);
        let next = before.with_line_style(preset);
        found.line_style = Some(preset);
        found.push(field, EditEvent::set(Mixed::Same(before), next, self.name.clone(), None));
    }

    fn show(&self, ui: &mut Ui, found: &mut Found) {
        if self.sections.contains(StrokeSections::PRESETS) {
            self.presets(ui, found);
            Divider::horizontal().show(ui);
        }
        self.grid(ui, found);
        if !self.closed {
            Text::new(self.words.open_paths.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        }
        if self.sections.contains(StrokeSections::DASHES) {
            Divider::horizontal().show(ui);
            self.dashes(ui, found);
        }
        if found.invalid.is_some() || self.style.validate().is_err() {
            Text::new(self.words.invalid.clone()).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
        }
    }

    fn preset_name(&self, preset: LineStyle) -> Label {
        match preset {
            LineStyle::Solid => self.words.solid.clone(),
            LineStyle::Dashed => self.words.dashed.clone(),
            LineStyle::Dotted => self.words.dotted.clone(),
            LineStyle::Custom => self.words.custom.clone(),
        }
    }

    fn presets(&self, ui: &mut Ui, found: &mut Found) {
        let current = if self.mixed.dashes { None } else { PRESETS.iter().position(|preset| *preset == self.style.line_style()) };
        // The rows show their pattern whatever the opacity is.
        let samples: Vec<StrokeStyle> = PRESETS
            .iter()
            .map(|preset| {
                let mut sample = self.style.with_line_style(*preset);
                sample.opacity = 1.0;
                sample
            })
            .collect();
        let mut selection = current.map_or_else(Selection::default, Selection::single);
        List::new(self.words.title.clone())
            .id_salt("presets")
            .select(SelectMode::Single)
            .natural_height(true)
            .selection(Bind::bound(&mut selection))
            .show_items(ui, &PresetRows, &mut |at, _| {
                let sample = &samples[*at];
                ListRow::new(self.preset_name(PRESETS[*at])).thumb_aspect(
                    ThumbSize::Small,
                    ThumbAspect::new(PRESET_ASPECT.0, PRESET_ASPECT.1),
                    move |cx, rect| StrokePreview::sized(sample, rect).paint(cx, rect),
                )
            });
        let picked = selection.items.first().copied().filter(|at| Some(*at) != current);
        if let Some(at) = picked {
            self.set_line_style(found, StrokeField::Preset, PRESETS[at]);
        }
    }

    fn grid(&self, ui: &mut Ui, found: &mut Found) {
        let (style, mixed, words) = (self.style, self.mixed, self.words);
        let solid_closed = self.closed && !self.caps_on_closed && style.dashes.is_empty() && !mixed.dashes;
        let icons = self.sections.contains(StrokeSections::ICONS);
        self.group(ui, &words.title, None, |ui| {
            let align = [
                (StrokeAlign::Inside, "stroke_align_inside", &words.inside),
                (StrokeAlign::Center, "stroke_align_center", &words.center),
                (StrokeAlign::Outside, "stroke_align_outside", &words.outside),
            ];
            let cap = [
                (LineCap::Butt, "stroke_cap_butt", &words.butt),
                (LineCap::Round, "stroke_cap_round", if icons { &words.round_cap_icon } else { &words.round_cap }),
                (LineCap::Square, "stroke_cap_square", &words.square),
            ];
            let join = [
                (LineJoin::Miter, "stroke_join_miter", &words.miter),
                (LineJoin::Round, "stroke_join_round", if icons { &words.round_join_icon } else { &words.round_join }),
                (LineJoin::Bevel, "stroke_join_bevel", &words.bevel),
            ];
            let event = choice(ui, &words.alignment, "align", held(mixed.align, style.align), &align, self.closed, icons);
            found.edit(StrokeField::Align, style, event, |next, align| next.align = align);
            let event = choice(ui, &words.caps, "cap", held(mixed.cap, style.cap), &cap, !solid_closed, icons);
            found.edit(StrokeField::Cap, style, event, |next, cap| next.cap = cap);
            let event = choice(ui, &words.corners, "join", held(mixed.join, style.join), &join, self.corners, icons);
            found.edit(StrokeField::Join, style, event, |next, join| next.join = join);
            self.app_rows(ui, found);
            let miter = self.corners && (mixed.join || style.join == LineJoin::Miter);
            let (event, is_empty) = number(
                ui,
                &words.miter_limit,
                "miter-limit",
                f64::from(style.miter_limit),
                mixed.miter_limit,
                wide(StrokeStyle::MITER_LIMIT_RANGE),
                UnitKind::Times,
                miter,
                self.edit_target,
            );
            found.note_empty(StrokeField::MiterLimit, is_empty);
            found.edit(StrokeField::MiterLimit, style, event, |next, v| next.miter_limit = v as f32);
            if self.sections.contains(StrokeSections::OPACITY) {
                let opacity = f64::from(style.opacity) * 100.0;
                let (event, is_empty) =
                    number(ui, &words.opacity, "opacity", opacity, mixed.opacity, 0.0..=100.0, UnitKind::Percent, true, self.edit_target);
                found.note_empty(StrokeField::Opacity, is_empty);
                found.edit(StrokeField::Opacity, style, event, |next, v| next.opacity = (v / 100.0) as f32);
            }
        });
    }

    /// The app's rows: each a select of the row's choices with painted previews.
    fn app_rows(&self, ui: &mut Ui, found: &mut Found) {
        for row in self.rows {
            let current = match row.selected {
                Some(Mixed::Same(id)) => Mixed::Same(id.to_owned()),
                Some(Mixed::Mixed) => Mixed::Mixed,
                None => Mixed::Same(String::new()),
            };
            let entries: Vec<Entry<String>> = row.choices.iter().map(|choice| Entry::new(choice.id.clone(), choice.label.clone())).collect();
            let mut picked = None;
            Field::new(row.label.clone()).id_salt(("row", row.id.as_str())).show(ui, |ui, _| {
                let mut select = Select::new(row.label.clone(), Bind::given(current.clone()), &entries);
                if let Some(painter) = &row.paint {
                    select = select.picture(move |id: &String, cx: &ContentPainterCx, rect: Rect| {
                        if let Some(choice) = row.choices.iter().find(|choice| &choice.id == id) {
                            painter.paint(cx, rect, choice);
                        }
                    });
                }
                picked = select.show(ui).landed().cloned();
            });
            if let Some(id) = picked
                && found.choice.is_none()
            {
                found.choice = Some((row.id.clone(), id));
            }
        }
    }

    fn dash_unit(&self) -> UnitKind {
        match self.style.dash_unit {
            DashUnit::Widths => UnitKind::Times,
            DashUnit::Document => UnitKind::Points,
        }
    }

    fn dashes(&self, ui: &mut Ui, found: &mut Found) {
        let (style, words) = (self.style, self.words);
        let state = if self.mixed.dashes { Mixed::Mixed } else { Mixed::Same(!style.dashes.is_empty()) };
        if let Some(on) = Checkbox::new(Bind::given(state)).label(words.dashed_line.clone()).id_salt("dashed").show(ui).value().cloned() {
            let preset = if on { LineStyle::Dashed } else { LineStyle::Solid };
            self.set_line_style(found, StrokeField::Dashed, preset);
        }
        if self.mixed.dashes || style.dashes.is_empty() {
            return;
        }
        let hint = match style.dash_unit {
            DashUnit::Widths => &words.dash_widths,
            DashUnit::Document => &words.dash_document,
        };
        Text::new(hint.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        // A pattern that ends with a dash also shows the blank gap after it.
        let count = style.dashes.len().next_multiple_of(2).max(DASH_SHOWN).div_ceil(DASH_FIELDS) * DASH_FIELDS;
        for (line, first) in (0..count).step_by(DASH_FIELDS).enumerate() {
            Grid::new(DASH_COLUMNS).id_salt(("dashes", line)).show(ui, |ui, _| {
                for index in first..first + DASH_FIELDS {
                    let (caption, name) = if index % 2 == 0 { (&words.dash, &words.dash_number) } else { (&words.gap, &words.gap_number) };
                    let name = Label::from(name.fill(&[("n", &(index / 2 + 1).to_string())]));
                    Stack::new().id_salt(("dash", index)).show(ui, |ui, _| {
                        let shown = style.dashes.get(index).map(|length| f64::from(*length));
                        let field = NumberField::new(name.clone(), Bind::<Option<f64>>::given(shown))
                            .id_salt("field")
                            .tooltip(dash_tip(words, index, style))
                            .range(wide(StrokeStyle::DASH_RANGE))
                            .unit_kind(self.dash_unit())
                            .enabled(index <= style.dashes.len() && index < StrokeStyle::MAX_DASHES)
                            .sizing(Sizing::Content);
                        let out = targeted(field, self.edit_target).show(ui);
                        let lengths: EditEvents<Option<f64>> = out.edit.events.into_iter().filter_map(still_blank).collect();
                        // The first field left empty keeps its length.
                        let events = lengths.filter_map_or_cancel(|v| (v.is_some() || index > 0).then_some(v));
                        found.note_empty(StrokeField::Dash(index), out.empty_draft);
                        found.edit(StrokeField::Dash(index), style, events, |next, v| next.dashes = dashes_with(&next.dashes, index, v));
                        Text::new(caption.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                    });
                }
            });
        }
        self.group(ui, &words.dash_offset, Some("offset"), |ui| {
            let range = -f64::from(StrokeStyle::DASH_OFFSET_MAX)..=f64::from(StrokeStyle::DASH_OFFSET_MAX);
            let (offset, mixed, unit) = (f64::from(style.dash_offset), self.mixed.dash_offset, self.dash_unit());
            let (event, is_empty) = number(ui, &words.dash_offset, "dash-offset", offset, mixed, range, unit, true, self.edit_target);
            found.note_empty(StrokeField::DashOffset, is_empty);
            found.edit(StrokeField::DashOffset, style, event, |next, v| next.dash_offset = v as f32);
        });
        if self.sections.contains(StrokeSections::DASH_ALIGN) {
            let align = [(DashAlign::Exact, "dash_align_exact", &words.dash_exact), (DashAlign::Corners, "dash_align_corners", &words.dash_corners)];
            let icons = self.sections.contains(StrokeSections::ICONS);
            let event = choice(ui, &words.dash_align, "dash-align", held(self.mixed.dash_align, style.dash_align), &align, true, icons);
            found.edit(StrokeField::DashAlign, style, event, |next, dash_align| next.dash_align = dash_align);
        }
    }
}

/// The event of a dash or gap field. The edit of a blank field that is left blank ends as a cancel: it neither adds a
/// length nor ends the pattern.
fn still_blank(event: EditEvent<Option<f64>>) -> Option<EditEvent<Option<f64>>> {
    match event {
        EditEvent::Commit { id, before: before @ Mixed::Same(None), after: None, .. } => {
            Some(EditEvent::cancel(id, CancelReason::Unchanged, Some(before)))
        }
        EditEvent::Set { before: Mixed::Same(None), after: None, .. } => None,
        event => Some(event),
    }
}

/// The tooltip of dash field `index` of `style`: which dash or gap the field sets and, on a second line while a valid
/// pattern has an odd number of lengths, how the pattern repeats without its last gap.
fn dash_tip(words: &StrokeWords, index: usize, style: &StrokeStyle) -> String {
    let place = if index.is_multiple_of(2) { &words.dash_tip } else { &words.gap_tip };
    let place = place.fill(&[("n", &(index / 2 + 1).to_string())]);
    match style.dashes.len() {
        _ if style.validate().is_err() => place,
        1 => format!("{place}\n{}", words.one_length_tip.as_str()),
        set if set.is_multiple_of(2) => place,
        set => format!("{place}\n{}", words.odd_lengths_tip.fill(&[("n", &(set / 2 + 1).to_string())])),
    }
}

/// `dashes` with dash field `index` set to `value`: a number sets that entry, or adds it after the last; a cleared field
/// after the first ends the pattern there. A first field without a number leaves `dashes` as they are: it never clears
/// (the "Dashed line" check turns dashes off).
pub(super) fn dashes_with(dashes: &[f32], index: usize, value: Option<f64>) -> Vec<f32> {
    let mut next = dashes.to_vec();
    match value {
        Some(length) if index < next.len() => next[index] = length as f32,
        Some(length) if index == next.len() => next.push(length as f32),
        None if index > 0 => next.truncate(index),
        _ => {}
    }
    next
}

/// `value` as a field's binding value: mixed while the field is.
fn held<T: Value>(mixed: bool, value: T) -> Mixed<T> {
    if mixed { Mixed::Mixed } else { Mixed::Same(value) }
}

fn wide(range: RangeInclusive<f32>) -> RangeInclusive<f64> {
    f64::from(*range.start())..=f64::from(*range.end())
}

/// A row of choices as a select, or as a segmented set with icons; the event of a pick. A mixed field lights nothing.
fn choice<T: Value + 'static>(
    ui: &mut Ui,
    label: &Label,
    salt: &'static str,
    current: Mixed<T>,
    items: &[(T, &'static str, &Label)],
    enabled: bool,
    icons: bool,
) -> EditEvents<T> {
    let entries: Vec<Entry<T>> = items
        .iter()
        .map(|(item, icon, name)| {
            let entry = Entry::new(item.clone(), (*name).clone());
            if icons { entry.icon(IconSpec::svg(IconId::new(icon))) } else { entry }
        })
        .collect();
    let mut event = EditEvents::new();
    Field::new(label.clone()).id_salt(salt).enabled(enabled).show(ui, |ui, _| {
        let bind = Bind::given(current.clone());
        event = if icons {
            Segmented::new(label.clone(), bind, &entries).show(ui).events
        } else {
            Select::new(label.clone(), bind, &entries).show(ui).events
        };
    });
    event
}

/// `field` with the editor's edit target, when it has one.
fn targeted(field: NumberField<'_>, target: Option<egui::IdSalt>) -> NumberField<'_> {
    match target {
        Some(target) => field.edit_target(target),
        None => field,
    }
}

/// A number row; the event of an edit, in the field's own units, and whether the field's text is deleted
/// ([`NumberOutput::empty_draft`](craft_ui::text::NumberOutput::empty_draft)). A field left empty keeps its value. A mixed
/// field shows the mixed state. `target` is the editor's edit target.
#[expect(clippy::too_many_arguments, reason = "one call per field")]
fn number(
    ui: &mut Ui,
    label: &Label,
    salt: &'static str,
    value: f64,
    mixed: bool,
    range: RangeInclusive<f64>,
    kind: UnitKind,
    enabled: bool,
    target: Option<egui::IdSalt>,
) -> (EditEvents<f64>, bool) {
    let mut edit = (EditEvents::new(), false);
    Field::new(label.clone()).id_salt(salt).enabled(enabled).show(ui, |ui, _| {
        let bind = if mixed { Bind::<Option<f64>>::given(Mixed::Mixed) } else { Bind::<Option<f64>>::given(Some(value)) };
        let field = NumberField::new(label.clone(), bind).id_salt("field").range(range.clone()).unit_kind(kind);
        let out = targeted(field, target).show(ui);
        edit = (out.edit.events.filter_map_or_cancel(|number| number), out.empty_draft);
    });
    edit
}
