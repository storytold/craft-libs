//! Text columns: PowerPoint's Columns dialog (Number and Spacing for a text box), Word's More Columns dialog (presets
//! One, Two, Three, Left, Right; number; width and spacing per column; Equal column width; Line between) as one
//! [`TextColumnsDialog`], and Word's Layout > Columns menu ([`columns_menu`]).

use super::length::{DocUnit, length_field, shown};
use craft_behavior::{EditEvent, EditEvents, GestureId, Metrics, Mixed, NumberCodec};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{
    Bind, Common, Component, Cx, Entry, FieldLayout, MeasureCx, PaintUi, Pointer as _, Props as _, Role, Show as _, ShowContainer as _, SideLabel,
    Sizing, Validity,
};
use craft_ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, HeldAnswer, HeldOk, StackDialog, dialog_id};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Row;
use craft_ui::pickers::Select;
use craft_ui::primitives::{PaintShape, StrokeWidth, steps};
use craft_ui::runtime::env::{Env, Label, Message, Units};
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton, GroupBox};
use craft_ui::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, SurfaceKind, TypeRole};
use craft_ui::text::{NumberField, NumberOutput};
use egui::{Pos2, Rect, Ui, Vec2, pos2, vec2};
use std::cell::Cell;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The most columns PowerPoint takes; the
/// dialog's limit without [`word`](TextColumnsDialog::word) and the default for a host that
/// sets none.
pub const MAX_COLUMNS: u32 = 16;

/// The most columns Word takes; the
/// dialog's limit with [`word`](TextColumnsDialog::word).
pub const MAX_COLUMNS_WORD: u32 = 12;

/// The narrowest column of Word's dialog, points: the engine refuses narrower ones.
pub const MIN_COLUMN_WIDTH: f32 = 18.0;

/// The largest spacing, points (22 in, PowerPoint).
pub const MAX_SPACING: f32 = 1584.0;

/// The OK footer button's index, in the order the buttons are given.
const OK: usize = 0;
/// The spacing between columns Word gives a preset and a new section's columns, points: Word's
/// 0.5 in.
const DEFAULT_SPACING: f32 = 0.5 * 72.0;
/// The Left and Right presets' narrow column is this share of the text width less one spacing,
/// the wide one the rest.
const NARROW_SHARE: f32 = 1.0 / 3.0;

craft_ui::words! {
    /// The dialog's and menu's words (PowerPoint's and Word's strings).
    pub struct TextColumnsWords {
        title: "columns.title" = "Columns";
        number: "columns.number" = "Number:";
        spacing: "columns.spacing" = "Spacing:";
        number_range: template "columns.numberRange" = "Number must be a whole number from {min} to {max}";
        spacing_range: template "columns.spacingRange" = "Spacing must be from {min} to {max}";
        presets: "columns.presets" = "Presets";
        one: "columns.one" = "One";
        two: "columns.two" = "Two";
        three: "columns.three" = "Three";
        left: "columns.left" = "Left";
        right: "columns.right" = "Right";
        width_and_spacing: "columns.widthAndSpacing" = "Width and spacing";
        column: template "columns.columnN" = "Col {n}:";
        width: "columns.width" = "Width:";
        equal_width: "columns.equalWidth" = "Equal column width";
        line_between: "columns.lineBetween" = "Line between";
        more_columns: "columns.more" = "More Columns…";
        preview: "columns.preview" = "Preview";
        apply_to: "columns.applyTo" = "Apply to:";
        this_section: "columns.thisSection" = "This section";
        whole_document: "columns.wholeDocument" = "Whole document";
        this_point_forward: "columns.thisPointForward" = "This point forward";
        selected_text: "columns.selectedText" = "Selected text";
    }
}

/// Column settings; `None` where the selected text boxes or sections differ (a field left as
/// shown is left out of the result, so each keeps its own value).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextColumns {
    /// Number of columns.
    pub count: Option<u32>,
    /// The space between columns, points (all of them, with equal width).
    pub spacing: Option<f32>,
    /// Word: each column's width and the spacing after it, points; empty with equal width.
    pub widths: Vec<(f32, f32)>,
    /// Whether all columns have the same width.
    pub equal_width: Option<bool>,
    /// Whether a line is drawn between columns.
    pub line_between: Option<bool>,
    /// Word: where the columns apply. `Some` only for a dialog with [`apply_to`](TextColumnsDialog::apply_to),
    /// which always returns it with the changes (WordCraft sends it with every `layout.columns`).
    pub apply: Option<ColumnsApply>,
}

/// Word's Apply to: the part of the document the columns apply to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColumnsApply {
    /// The section the caret is in (offered when the document has more than one).
    Section,
    /// The whole document.
    Document,
    /// From the caret to the end: a new section starts here.
    Forward,
    /// The selected text, as a section of its own.
    Selection,
}

/// Word's Layout › Columns presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColumnsPreset {
    /// One.
    One,
    /// Two.
    Two,
    /// Three.
    Three,
    /// Two columns, the left one narrower.
    Left,
    /// Two columns, the right one narrower.
    Right,
}

impl ColumnsPreset {
    /// The number of columns, and for Left and Right whether the narrow one is first.
    fn shape(self) -> (u32, Option<bool>) {
        match self {
            ColumnsPreset::One => (1, None),
            ColumnsPreset::Two => (2, None),
            ColumnsPreset::Three => (3, None),
            ColumnsPreset::Left => (2, Some(true)),
            ColumnsPreset::Right => (2, Some(false)),
        }
    }
}

/// The events of a number field, lengths in points, and whether its text is deleted.
type Typed = (EditEvents<Option<f64>>, bool);

/// One running gesture of a number field: the columns and the field's number from before it, and both as the gesture last
/// left them.
#[derive(Clone, Debug)]
struct FieldRun {
    id: GestureId,
    before: (TextColumns, Option<f64>),
    left: (TextColumns, Option<f64>),
}

/// The Columns dialog: only what changed comes back.
///
/// - [`word`](Self::word) off (PowerPoint): Number (1 to [`MAX_COLUMNS`]) and Spacing (0 to [`MAX_SPACING`] points);
///   values out of range mark their fields invalid, with the range messages under them, and keep the dialog open.
/// - On (Word): the presets row, Number, the width and spacing grid (one row per column, Col 1 to n; width fields
///   disabled after the first with Equal column width), Equal column width, Line between, and the page's text width for
///   the grid's sums.
#[derive(craft_ui::contract::Pattern)]
pub struct TextColumnsDialog {
    shown: TextColumns,
    edited: TextColumns,
    word: Option<f32>,
    max_columns: Option<u32>,
    apply_choices: Vec<ColumnsApply>,
    unit: DocUnit,
    /// The running gestures of the number fields: a cancel or deleted text takes back what its own gesture changed.
    runs: Vec<FieldRun>,
    /// Whether OK files its result for the app to judge instead of closing.
    hold: bool,
    held: HeldAnswer<Option<TextColumns>>,
}

impl TextColumnsDialog {
    /// A dialog editing `columns`, with lengths in points.
    pub fn new(columns: TextColumns) -> Self {
        TextColumnsDialog {
            shown: columns.clone(),
            edited: columns,
            word: None,
            max_columns: None,
            apply_choices: Vec::new(),
            unit: DocUnit::default(),
            runs: Vec::new(),
            hold: false,
            held: HeldAnswer::new(),
        }
    }

    /// Word's dialog, over a text width of `width` points.
    #[must_use]
    pub fn word(mut self, width: f32) -> Self {
        self.word = Some(width);
        self
    }

    /// The most columns Number takes, in place of the family's: [`MAX_COLUMNS_WORD`] with [`word`](Self::word),
    /// [`MAX_COLUMNS`] without. At least 1.
    #[must_use]
    pub fn max_columns(mut self, max: u32) -> Self {
        self.max_columns = Some(max.max(1));
        self
    }

    /// Word's Apply to: the parts of the document the columns can apply to, in the order the list shows them, and the
    /// one chosen when the dialog opens (added to the list when it is missing). The answer carries the choice in
    /// [`TextColumns::apply`], changed or not.
    #[must_use]
    pub fn apply_to(mut self, choices: &[ColumnsApply], current: ColumnsApply) -> Self {
        self.apply_choices = choices.to_vec();
        if !self.apply_choices.contains(&current) {
            self.apply_choices.push(current);
        }
        self.shown.apply = Some(current);
        self.edited.apply = Some(current);
        self
    }

    /// Sets the unit the length fields show.
    #[must_use]
    pub fn unit(mut self, unit: DocUnit) -> Self {
        self.unit = unit;
        self
    }

    /// The fields that differ from what the dialog showed; `None` when none does.
    pub fn changes(&self) -> Option<TextColumns> {
        let (shown, edited) = (&self.shown, &self.edited);
        fn kept<T: Clone + PartialEq>(a: &Option<T>, b: &Option<T>) -> Option<T> {
            if a != b { b.clone() } else { None }
        }
        let changes = TextColumns {
            count: kept(&shown.count, &edited.count),
            spacing: kept(&shown.spacing, &edited.spacing),
            widths: if shown.widths != edited.widths { edited.widths.clone() } else { Vec::new() },
            equal_width: kept(&shown.equal_width, &edited.equal_width),
            line_between: kept(&shown.line_between, &edited.line_between),
            apply: edited.apply.filter(|_| !self.apply_choices.is_empty()),
        };
        (changes != TextColumns::default()).then_some(changes)
    }

    /// The most columns Number takes.
    pub fn most_columns(&self) -> u32 {
        self.max_columns.unwrap_or(if self.word.is_some() { MAX_COLUMNS_WORD } else { MAX_COLUMNS })
    }

    fn count_ok(&self, count: u32) -> bool {
        (1..=self.most_columns()).contains(&count)
    }

    /// Whether the typed count is within one and the most the text width fits.
    pub fn count_in_range(&self) -> bool {
        self.edited.count.is_none_or(|n| self.count_ok(n))
    }

    /// Whether the typed spacing is within the allowed range.
    pub fn spacing_in_range(&self) -> bool {
        self.edited.spacing.is_none_or(|s| (0.0..=MAX_SPACING).contains(&s))
    }

    /// Whether the columns are of equal width.
    pub fn equal(&self) -> bool {
        self.edited.equal_width == Some(true)
    }

    /// The spacing the columns have for the arithmetic: the edited one, else the first column's.
    fn spacing_now(&self) -> f32 {
        self.edited.spacing.or(self.edited.widths.first().map(|w| w.1)).unwrap_or(DEFAULT_SPACING)
    }

    /// `count` equal columns of `spacing` filling `width`, each at least [`MIN_COLUMN_WIDTH`]: the
    /// spacing gives way when the columns would be narrower (WordCraft `even_out`).
    pub fn even_rows(width: f32, spacing: f32, count: u32) -> Vec<(f32, f32)> {
        let room = (width - MIN_COLUMN_WIDTH * count as f32).max(0.0);
        let spacing = if count > 1 { spacing.clamp(0.0, room / (count - 1) as f32) } else { spacing };
        let each = ((width - spacing * (count - 1) as f32) / count as f32).max(0.0);
        (0..count).map(|i| (each, if i + 1 < count { spacing } else { 0.0 })).collect()
    }

    /// The width and the spacing after each column, as the grid shows them.
    /// Each column's width and the spacing after it, in points.
    pub fn rows(&self) -> Vec<(f32, f32)> {
        let (Some(width), Some(count)) = (self.word, self.edited.count.filter(|n| self.count_ok(*n))) else {
            return Vec::new();
        };
        if !self.equal() && self.edited.widths.len() == count as usize {
            return self.edited.widths.clone();
        }
        Self::even_rows(width, self.spacing_now(), count)
    }

    /// Sets the number of columns.
    pub fn set_count(&mut self, count: u32) {
        self.edited.count = Some(count);
        if self.word.is_some() && self.count_ok(count) && !self.equal() {
            self.edited.widths = self.rows_for(count);
        }
    }

    fn rows_for(&self, count: u32) -> Vec<(f32, f32)> {
        Self::even_rows(self.word.unwrap_or(0.0), self.spacing_now(), count)
    }

    /// Applies a preset to the edited columns.
    pub fn apply_preset(&mut self, preset: ColumnsPreset) {
        let Some(width) = self.word else { return };
        let spacing = DEFAULT_SPACING;
        self.edited.spacing = Some(spacing);
        let (count, narrow_first) = preset.shape();
        self.edited.count = Some(count);
        match narrow_first {
            None => {
                self.edited.equal_width = Some(true);
                self.edited.widths.clear();
            }
            Some(left) => {
                let room = (width - spacing).max(0.0);
                let narrow = room * NARROW_SHARE;
                let wide = room - narrow;
                let (first, second) = if left { (narrow, wide) } else { (wide, narrow) };
                self.edited.equal_width = Some(false);
                self.edited.widths = vec![(first, spacing), (second, 0.0)];
            }
        }
    }

    /// Column `row`'s width becomes `value`: with equal widths the spacing takes the difference,
    /// else the neighbouring column does.
    pub fn set_width(&mut self, row: usize, value: f32) {
        let (Some(width), Some(count)) = (self.word, self.edited.count) else { return };
        let value = value.clamp(MIN_COLUMN_WIDTH.min(width), width);
        if self.equal() {
            if count > 1 {
                self.edited.spacing = Some(((width - count as f32 * value) / (count - 1) as f32).clamp(0.0, MAX_SPACING));
            }
            return;
        }
        let mut rows = self.rows();
        let Some(old) = rows.get(row).map(|r| r.0) else { return };
        let other = if row + 1 < rows.len() { row + 1 } else { row.saturating_sub(1) };
        rows[row].0 = value;
        if other != row {
            // The neighbour gives the difference up to its minimum; the edited column takes back
            // what the neighbour could not give (WordCraft `rebalance`).
            let wanted = rows[other].0 - (value - old);
            let short = (MIN_COLUMN_WIDTH - wanted).max(0.0);
            rows[other].0 = wanted.max(MIN_COLUMN_WIDTH);
            if short > 0.0 {
                let from_width = short.min((rows[row].0 - MIN_COLUMN_WIDTH).max(0.0));
                rows[row].0 -= from_width;
                rows[row].1 = (rows[row].1 - (short - from_width)).max(0.0);
            }
        }
        self.edited.widths = rows;
    }

    /// The spacing after column `row` becomes `value`: with equal widths it is every column's;
    /// else the next column's width takes the difference.
    pub fn set_spacing_after(&mut self, row: usize, value: f32) {
        let value = value.clamp(0.0, MAX_SPACING);
        if self.equal() {
            self.edited.spacing = Some(value);
            return;
        }
        let mut rows = self.rows();
        let Some(old) = rows.get(row).map(|r| r.1) else { return };
        // The next column keeps its minimum width: the spacing stops growing there.
        let value = rows.get(row + 1).map_or(value, |next| value.min(old + (next.0 - MIN_COLUMN_WIDTH).max(0.0)));
        rows[row].1 = value;
        if let Some(next) = rows.get_mut(row + 1) {
            next.0 = (next.0 - (value - old)).max(MIN_COLUMN_WIDTH);
        }
        self.edited.widths = rows;
    }
}

impl TextColumnsDialog {
    /// Applies a field's events: every `Update` shows in the dialog. Escape, an end without a number and deleted text take
    /// back what the gesture changed. A gesture that ends because something else changed its number leaves the columns as
    /// they are. `get` reads the field's number from the columns, and `set` writes it into them. The number is `None` where
    /// the columns of the selection differ.
    fn edit(&mut self, (events, is_empty): Typed, get: impl Fn(&Self) -> Option<f64>, set: impl Fn(&mut Self, Option<f64>)) {
        for (at, event) in events.iter().enumerate() {
            let is_emptied = is_empty && at + 1 == events.len();
            let running = self.runs.iter().position(|run| event.id() == Some(run.id)).map(|at| self.runs.remove(at));
            let previous = self.edited.clone();
            let now = (previous.clone(), get(self));
            match event {
                EditEvent::Begin { id, .. } => self.runs.push(FieldRun { id: *id, before: now.clone(), left: now }),
                EditEvent::Update { id, value, .. } => {
                    let mut run = running.unwrap_or_else(|| FieldRun { id: *id, before: now.clone(), left: now });
                    if self.edited != run.left.0 {
                        // Another field changed the columns: its change belongs to what a later cancel leaves.
                        self.put_back(&run, &get, &set);
                        run.before = (self.edited.clone(), get(self));
                    }
                    match value {
                        Some(number) if !is_emptied => self.write(&previous, *number, &get, &set),
                        _ => self.put_back(&run, &get, &set),
                    }
                    run.left = (self.edited.clone(), get(self));
                    self.runs.push(run);
                }
                EditEvent::Commit { after: Some(number), .. } | EditEvent::Set { after: Some(number), .. } => {
                    self.write(&previous, *number, &get, &set);
                }
                // The columns changed under the gesture, and a revert would take that change back too.
                EditEvent::Cancel { reason, before, .. } if before.is_none() || reason.document_moved() => {}
                EditEvent::Commit { .. } | EditEvent::Cancel { .. } => {
                    if let Some(run) = running {
                        self.put_back(&run, &get, &set);
                    }
                }
                _ => {}
            }
        }
    }

    /// Writes `number` with `set`, which can limit it. The number that `get` then reads also goes into the columns that a
    /// cancel of each other running gesture gives back, so that such a cancel keeps it. `previous` are the columns from
    /// before the event. A gesture that something else changed the columns after is left alone.
    fn write(&mut self, previous: &TextColumns, number: f64, get: &impl Fn(&Self) -> Option<f64>, set: &impl Fn(&mut Self, Option<f64>)) {
        set(self, Some(number));
        let stored = get(self).unwrap_or(number);
        let mut runs = std::mem::take(&mut self.runs);
        for run in &mut runs {
            let left = TextColumns { line_between: previous.line_between, apply: previous.apply, ..run.left.0.clone() };
            if left == *previous {
                let now = std::mem::replace(&mut self.edited, run.before.0.clone());
                set(self, Some(stored));
                run.before.0 = std::mem::replace(&mut self.edited, now);
                run.left.0 = self.edited.clone();
            }
        }
        self.runs = runs;
    }

    /// Takes back what the gesture `run` changed. Columns whose count, spacing and widths only number fields changed are
    /// again the ones from before it, with the numbers that the other fields wrote. Line between and Apply to stay as they
    /// are now. After another change, only the number of the gesture's own field goes back, unless that change wrote it
    /// too.
    fn put_back(&mut self, run: &FieldRun, get: impl Fn(&Self) -> Option<f64>, set: impl Fn(&mut Self, Option<f64>)) {
        // `columns` with the choices that no number field edits.
        let with_choices =
            |columns: &TextColumns| TextColumns { line_between: self.edited.line_between, apply: self.edited.apply, ..columns.clone() };
        if self.edited == with_choices(&run.left.0) {
            self.edited = with_choices(&run.before.0);
        } else if get(self) == run.left.1 {
            set(self, run.before.1);
        }
    }

    /// The number of columns as Number shows it.
    fn count_number(&self) -> Option<f64> {
        self.edited.count.map(f64::from)
    }

    /// The message under Number when it is out of range, its bounds in the locale's digits.
    pub fn number_message(words: &TextColumnsWords, units: &Units, max: u32) -> String {
        let bound = |n: u32| units.number(f64::from(n), 0..=0);
        words.number_range.fill(&[("min", &bound(1)), ("max", &bound(max))])
    }

    /// The Number field's events. A field left empty keeps the columns.
    pub fn edit_count(&mut self, events: EditEvents<Option<f64>>) {
        self.edit_number((events, false));
    }

    fn edit_number(&mut self, typed: Typed) {
        self.edit(typed, Self::count_number, |me, count| match count {
            Some(count) => me.set_count(count.max(0.0) as u32),
            None => me.edited.count = None,
        });
    }

    /// The columns as edited so far.
    pub fn edited(&self) -> &TextColumns {
        &self.edited
    }

    /// Whether the number and spacing are in range, which OK waits for.
    pub fn is_valid(&self) -> bool {
        self.count_in_range() && self.spacing_in_range()
    }

    fn spacing_message(&self, words: &TextColumnsWords, units: &Units) -> String {
        let show = |points: f32| units.show(self.unit.kind, shown(units, self.unit, f64::from(points)));
        words.spacing_range.fill(&[("min", &show(0.0)), ("max", &show(MAX_SPACING))])
    }

    /// One width or spacing field, named `caption`.
    fn length_cell(&self, caption: &str, points: Option<f32>, enabled: bool, range: std::ops::RangeInclusive<f32>) -> NumberField<'static> {
        let points = points.map_or(Mixed::Mixed, |p| Mixed::Same(Some(f64::from(p))));
        length_field(self.unit, caption.to_owned(), points, f64::from(*range.start())..=f64::from(*range.end())).enabled(enabled)
    }

    fn body(&mut self, ui: &mut Ui, words: &TextColumnsWords, units: &Units, valid: &Cell<bool>) {
        if self.word.is_some() {
            GroupBox::new(words.presets.clone(), None).show(ui, |ui, _| self.presets(ui, words));
        }
        FieldGroup::new(words.title.clone()).show(ui, |ui, _| {
            let shown = self.edited.count.map_or(Mixed::Mixed, |n| Mixed::Same(Some(f64::from(n))));
            let codec = NumberCodec::new(units.reader(None), 0);
            let most = self.most_columns();
            let message = Self::number_message(words, units, most);
            let count_check = |(most, message): &(u32, &str), count: &Option<f64>| match count {
                Some(n) if !(1.0..=f64::from(*most)).contains(n) => Validity::Error(Message::new((*message).to_owned())),
                _ => Validity::Ok,
            };
            let edit = Field::new(words.number.clone())
                .show(ui, |ui, _| {
                    NumberField::new(words.number.clone(), Bind::given(shown).check_with((most, message.as_str()), count_check))
                        .codec(codec.clone())
                        .show(ui)
                })
                .inner;
            self.edit_number(edit.map(typed).unwrap_or_default());
            if self.word.is_none() {
                let points = self.edited.spacing.map_or(Mixed::Mixed, |p| Mixed::Same(Some(f64::from(p))));
                let range = 0.0..=f64::from(MAX_SPACING);
                let message = self.spacing_message(words, units);
                let spacing_check = |(range, message): &(std::ops::RangeInclusive<f64>, &str), spacing: &Option<f64>| match spacing {
                    Some(points) if !range.contains(points) => Validity::Error(Message::new((*message).to_owned())),
                    _ => Validity::Ok,
                };
                let lengths = self.unit.lengths();
                let edit = Field::new(words.spacing.clone())
                    .show(ui, |ui, _| {
                        let bind = Bind::given(points).check_with((range.clone(), message.as_str()), spacing_check);
                        let field = NumberField::length(words.spacing.clone(), bind, lengths).range(range.clone());
                        typed(field.show(ui))
                    })
                    .inner
                    .unwrap_or_default();
                self.edit(edit, |me| me.edited.spacing.map(f64::from), |me, spacing| me.edited.spacing = spacing.map(|points| points as f32));
            }
        });
        if self.word.is_some() {
            Row::new().show(ui, |ui, _| {
                GroupBox::new(words.width_and_spacing.clone(), None).show(ui, |ui, _| self.grid(ui, words, units));
                let text_width = self.word.unwrap_or(0.0);
                let line_between = self.edited.line_between == Some(true);
                Field::new(words.preview.clone()).layout(FieldLayout::Above).sizing(Sizing::Content).show(ui, |ui, _| {
                    ColumnsPreview::new(words.preview.clone(), self.rows(), text_width, line_between).show(ui);
                });
            });
            let equal = self.edited.equal_width.map_or(Mixed::Mixed, Mixed::Same);
            if let Some(on) = Checkbox::new(Bind::given(equal)).label(words.equal_width.clone()).show(ui).value().copied() {
                self.edited.equal_width = Some(on);
                if on {
                    self.edited.spacing = Some(self.spacing_now());
                    self.edited.widths.clear();
                } else if let Some(count) = self.edited.count.filter(|n| self.count_ok(*n)) {
                    self.edited.widths = self.rows_for(count);
                }
            }
        }
        let line = self.edited.line_between.map_or(Mixed::Mixed, Mixed::Same);
        if let Some(on) = Checkbox::new(Bind::given(line)).label(words.line_between.clone()).show(ui).value().copied() {
            self.edited.line_between = Some(on);
        }
        if !self.apply_choices.is_empty() {
            self.apply_select(ui, words);
        }
        valid.set(self.is_valid());
    }

    /// Word's Apply to list.
    fn apply_select(&mut self, ui: &mut Ui, words: &TextColumnsWords) {
        let entries: Vec<Entry<ColumnsApply>> = self
            .apply_choices
            .iter()
            .map(|choice| {
                let text = match choice {
                    ColumnsApply::Section => &words.this_section,
                    ColumnsApply::Document => &words.whole_document,
                    ColumnsApply::Forward => &words.this_point_forward,
                    ColumnsApply::Selection => &words.selected_text,
                };
                Entry::new(*choice, text.clone())
            })
            .collect();
        let current = self.edited.apply.map_or(Mixed::Mixed, Mixed::Same);
        let picked =
            Field::new(words.apply_to.clone()).show(ui, |ui, _| Select::new(words.apply_to.clone(), Bind::given(current), &entries).show(ui)).inner;
        if let Some(picked) = picked {
            picked.apply_to(&mut self.edited.apply, |apply, choice| *apply = Some(*choice));
        }
    }

    fn presets(&mut self, ui: &mut Ui, words: &TextColumnsWords) {
        let every = [
            (ColumnsPreset::One, &words.one),
            (ColumnsPreset::Two, &words.two),
            (ColumnsPreset::Three, &words.three),
            (ColumnsPreset::Left, &words.left),
            (ColumnsPreset::Right, &words.right),
        ];
        let mut chosen = None;
        let current = self.current_preset();
        Row::new().show(ui, |ui, _| {
            for (preset, label) in every {
                let tile = Field::new(label.clone()).layout(FieldLayout::Above).sizing(Sizing::Content).show(ui, |ui, _| {
                    ColumnsPresetTile::new(label.clone(), Self::preset_rows(preset)).selected(current == Some(preset)).show(ui).clicked
                });
                if tile.inner == Some(true) {
                    chosen = Some(preset);
                }
            }
        });
        if let Some(preset) = chosen {
            self.apply_preset(preset);
        }
    }

    /// The preset the edited columns match: the count, and for two columns of unequal width which one is narrow.
    /// `None` when they match none (or differ between the selected sections). Spacing is not compared.
    fn current_preset(&self) -> Option<ColumnsPreset> {
        let count = self.edited.count?;
        match (count, self.edited.equal_width) {
            (1, _) => Some(ColumnsPreset::One),
            (2, Some(true)) => Some(ColumnsPreset::Two),
            (3, Some(true)) => Some(ColumnsPreset::Three),
            (2, Some(false)) => {
                let &[(first, _), (second, _)] = self.edited.widths.as_slice() else { return None };
                let narrow = if first < second { first } else { second };
                // Within a point of the share the presets use.
                if (narrow - (first + second) * NARROW_SHARE).abs() > 1.0 {
                    return None;
                }
                Some(if first < second { ColumnsPreset::Left } else { ColumnsPreset::Right })
            }
            _ => None,
        }
    }

    /// The columns a preset draws as, over a text width of 1 and a spacing of a twelfth.
    pub(crate) fn preset_rows(preset: ColumnsPreset) -> Vec<(f32, f32)> {
        let (count, narrow_first) = preset.shape();
        let spacing = 1.0 / 12.0;
        match narrow_first {
            // Not `even_rows`: its minimum column width is in points and would close the gaps over a width of 1.
            None => {
                let each = (1.0 - spacing * (count - 1) as f32) / count as f32;
                (0..count).map(|i| (each, if i + 1 < count { spacing } else { 0.0 })).collect()
            }
            Some(left) => {
                let narrow = (1.0 - spacing) * NARROW_SHARE;
                let wide = 1.0 - spacing - narrow;
                let (first, second) = if left { (narrow, wide) } else { (wide, narrow) };
                vec![(first, spacing), (second, 0.0)]
            }
        }
    }

    /// One row per column: its number, then its width and the spacing after it, each behind its caption.
    fn grid(&mut self, ui: &mut Ui, words: &TextColumnsWords, units: &Units) {
        let rows = self.rows();
        let equal = self.equal();
        let mut width_edits: Vec<(usize, Typed)> = Vec::new();
        let mut spacing_edits: Vec<(usize, Typed)> = Vec::new();
        let (width_name, spacing_name) = (bare(words.width.as_str()), bare(words.spacing.as_str()));
        for (i, (width, spacing)) in rows.iter().enumerate() {
            let number = units.number(i as f64 + 1.0, 0..=0);
            let label = words.column.fill(&[("n", &number)]);
            let last = i + 1 == rows.len();
            Field::new(label).show(ui, |ui, _| {
                let (w, s) = Row::new()
                    .show(ui, |ui, cx| {
                        let width_field = self.length_cell(width_name, Some(*width), !equal || i == 0, 0.0..=MAX_SPACING);
                        let w = typed(cx.labelled(ui, "width", Label::from(width_name.to_owned()), SideLabel::new(), width_field));
                        let spacing_field = self.length_cell(spacing_name, (!last).then_some(*spacing), !last, 0.0..=MAX_SPACING);
                        let s = typed(cx.labelled(ui, "spacing", Label::from(spacing_name.to_owned()), SideLabel::new(), spacing_field));
                        (w, s)
                    })
                    .inner
                    .unwrap_or_default();
                // A run of a row without events leaves the events an earlier run of it reported alone.
                if !w.0.is_empty() {
                    width_edits.retain(|(row, _)| *row != i);
                    width_edits.push((i, w));
                }
                if !s.0.is_empty() {
                    spacing_edits.retain(|(row, _)| *row != i);
                    spacing_edits.push((i, s));
                }
            });
        }
        let cell = |me: &Self, row: usize| me.rows().get(row).copied();
        for (i, typed) in width_edits {
            self.edit(
                typed,
                |me| cell(me, i).map(|(width, _)| f64::from(width)),
                |me, width| {
                    if let Some(width) = width {
                        me.set_width(i, width as f32);
                    }
                },
            );
        }
        for (i, typed) in spacing_edits {
            self.edit(
                typed,
                |me| cell(me, i).map(|(_, spacing)| f64::from(spacing)),
                |me, spacing| {
                    if let Some(spacing) = spacing {
                        me.set_spacing_after(i, spacing as f32);
                    }
                },
            );
        }
    }
}

/// What the user did with a number field.
fn typed(out: NumberOutput) -> Typed {
    (out.edit.events, out.empty_draft)
}

/// A caption without its trailing colon: the name of a field whose row label carries the colon.
fn bare(caption: &str) -> &str {
    caption.trim_end_matches([':', '\u{ff1a}'])
}

impl TextColumnsDialog {
    /// OK files its result for the app to accept or refuse before the dialog closes.
    #[must_use]
    pub fn held_ok(mut self) -> Self {
        self.hold = true;
        self
    }

    /// The result OK filed, once, for the app to judge.
    pub fn take_ok(&mut self) -> Option<Option<TextColumns>> {
        self.held.take()
    }

    /// The app's answer to the filed result: `Ok` closes the dialog with it, `Err` shows the reason and enables OK.
    pub fn answer_ok(&mut self, answer: Result<(), Label>) {
        self.held.answer(answer);
    }

    /// Files `changes` and keeps the dialog open when OK is held; a plain dialog closes with them.
    fn settle(&mut self, changes: Option<TextColumns>) -> Option<Option<TextColumns>> {
        if !self.hold {
            return Some(changes);
        }
        if !self.held.is_waiting() {
            self.held.file(changes);
        }
        None
    }
}

impl StackDialog for TextColumnsDialog {
    /// The fields that changed; `None` when none did (OK applies nothing).
    type Result = Option<TextColumns>;

    fn id(&self) -> DialogId {
        dialog_id("text-columns")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<Option<TextColumns>>> {
        if let Some(changes) = self.held.finish() {
            return Some(DialogResult::Ok(changes));
        }
        let env = Env::of(ui);
        let words = env.words::<TextColumnsWords>();
        let common = env.words::<CommonWords>();
        let units = env.units();
        let valid = Cell::new(self.is_valid());
        let waiting = self.held.is_waiting();
        let refused = self.held.refusal().map(|(reason, changes)| (reason.clone(), changes.clone()));
        let unchanged = Cell::new(true);
        let buttons = [
            FooterButton::new(common.ok.clone(), DialogRole::Accept).stays_open(self.hold),
            FooterButton::new(common.cancel.clone(), DialogRole::Cancel),
        ];
        let shown = Dialog::new(words.title.clone())
            .buttons(buttons)
            .settle_buttons(|_, buttons| {
                if let Some(ok) = buttons.first_mut() {
                    ok.set_enabled(valid.get() && !waiting);
                }
            })
            .refusal(|| refused.as_ref().filter(|_| unchanged.get()).map(|(reason, _)| reason.clone()))
            .show(ui, |ui, _| {
                self.body(ui, &words, &units, &valid);
                if let Some((_, changes)) = &refused {
                    unchanged.set(self.changes() == *changes);
                }
            });
        if refused.is_some() && !unchanged.get() {
            self.held.clear_refusal();
        }
        // A held OK stays open: its pick files the answer, and only Cancel closes.
        if self.hold && shown.output.picked == Some(OK) {
            if !valid.get() {
                return None;
            }
            let changes = self.changes();
            return self.settle(changes).map(DialogResult::Ok);
        }
        match shown.output.result(|| self.changes()) {
            Some(DialogResult::Ok(changes)) if valid.get() => self.settle(changes).map(DialogResult::Ok),
            Some(DialogResult::Cancel) => Some(DialogResult::Cancel),
            _ => None,
        }
    }

    fn confirm(&mut self, _: &egui::Context) -> Option<Option<TextColumns>> {
        if let Some(changes) = self.held.finish() {
            return Some(changes);
        }
        if !self.is_valid() {
            return None;
        }
        let changes = self.changes();
        self.settle(changes)
    }

    fn confirms_accepted(&self) -> bool {
        true
    }

    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }
}

/// The preview's style: a sunken well holding a raised page with the columns' text lines. The preview and the preset
/// tiles share it, so an app's change runs on both.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ColumnsPreviewStyle {
    /// The least size. The preview draws over its whole rect: a padding only makes it larger.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The page.
    pub page: StyleColor,
    /// The page's edge.
    pub edge: StyleColor,
    /// A text line.
    pub line: StyleColor,
    /// The line between columns.
    pub separator: StyleColor,
    /// The side of the pane: smaller in a preset tile, so a change that multiplies it keeps the two apart.
    pub pane: f32,
    /// The distance between text lines: half as much in a preset tile.
    pub pitch: f32,
    /// The heavy edge round a preset tile that matches the settings.
    pub ring: StyleColor,
    /// The focus ring of a preset tile.
    #[style(focus)]
    pub focus: FocusLook,
}

impl ColumnsPreviewStyle {
    /// The preview's look; a preset thumbnail takes the same with a smaller pane.
    fn at(cx: &StyleCx<'_>) -> Self {
        let colors = &cx.tokens.color;
        ColumnsPreviewStyle {
            metrics: Metrics::new(),
            page: cx.color(colors.surface.raised),
            edge: cx.color(colors.line.border),
            line: cx.color(colors.text.faint),
            separator: cx.color(colors.text.normal),
            pane: cx.tokens.size.thumb.sample.lg,
            pitch: cx.tokens.typography.get(TypeRole::Body).line_height * LINE_PITCH,
            ring: cx.color(colors.accent.indicator),
            focus: cx.focus_look(),
        }
    }
}

/// The page preview: the columns and the line between them on a page, as Word's dialog draws it.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub struct ColumnsPreview {
    #[common]
    common: Common,
    rows: Vec<(f32, f32)>,
    text_width: f32,
    line_between: bool,
}

impl ColumnsPreview {
    /// A preview named `label` of `rows` (each column's width and the spacing after it, points) over a text width of
    /// `text_width` points.
    pub fn new(label: impl Into<Label>, rows: Vec<(f32, f32)>, text_width: f32, line_between: bool) -> Self {
        ColumnsPreview { common: Common::new(), rows, text_width, line_between }.label(label)
    }
}

impl Component for ColumnsPreview {
    const ROLE: Role = Role::IMAGE;
    const OVERLAYS: bool = false;
    type Style = ColumnsPreviewStyle;
    type Output = egui::Response;

    fn style(cx: &StyleCx<'_>, _: ColumnsPreviewStyleKey) -> ColumnsPreviewStyle {
        ColumnsPreviewStyle::at(cx)
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.style.pane)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        paint_columns(
            ui,
            [cx.style.page, cx.style.edge, cx.style.line, cx.style.separator],
            cx.style.pitch,
            cx.rect,
            &self.rows,
            self.text_width,
            self.line_between,
        );
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// Draws the page of `rows` over `text_width` in `pane`.
fn paint_columns(ui: &mut PaintUi<'_>, inks: [StyleColor; 4], pitch: f32, pane: Rect, rows: &[(f32, f32)], text_width: f32, line_between: bool) {
    let height = pane.height().min(pane.width() / PAGE_ASPECT);
    let page = Rect::from_center_size(pane.center(), vec2(height * PAGE_ASPECT, height));
    let draw = ui.draw();
    draw.surface(pane, SurfaceKind::Sunken, craft_ui::style::Corners::None);
    let [page_ink, edge, text, separator] = inks;
    draw.fill(&PaintShape::Rect(page, egui::CornerRadius::ZERO), page_ink);
    draw.stroke(&PaintShape::Rect(page, egui::CornerRadius::ZERO), StrokeWidth::Thin, edge);
    let plan = preview_plan(rows, text_width, line_between, page);
    let line = |a: Pos2, b: Pos2, color: StyleColor| draw.stroke(&PaintShape::Path(vec![a, b]), StrokeWidth::Thin, color);
    for &(left, right) in &plan.columns {
        for y in steps(plan.text.top(), f32::INFINITY, pitch).take_while(|y| y + pitch / 2.0 <= plan.text.bottom()) {
            line(pos2(left, y), pos2(right, y), text);
        }
    }
    for &x in &plan.separators {
        line(pos2(x, plan.text.top()), pos2(x, plan.text.bottom()), separator);
    }
}

/// A preset's thumbnail: a small page with the preset's columns, a button named by the label.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub struct ColumnsPresetTile {
    #[common]
    common: Common,
    rows: Vec<(f32, f32)>,
    clicked: bool,
}

/// What a preset tile reports.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ColumnsPresetTileOutput {
    /// The tile's response.
    pub response: egui::Response,
    /// A click, Space or Enter reached the enabled tile.
    pub clicked: bool,
}

impl craft_ui::contract::Outcome for ColumnsPresetTileOutput {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &egui::Response {
        &self.response
    }
}

impl ColumnsPresetTile {
    /// A tile named `label` drawing `rows` (each column's width and the spacing after it).
    pub fn new(label: impl Into<Label>, rows: Vec<(f32, f32)>) -> Self {
        ColumnsPresetTile { common: Common::new(), rows, clicked: false }.label(label)
    }
}

impl Component for ColumnsPresetTile {
    const ROLE: Role = Role::BUTTON;
    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ColumnsPreviewStyle;
    type Output = ColumnsPresetTileOutput;

    fn style(cx: &StyleCx<'_>, _: ColumnsPresetTileStyleKey) -> ColumnsPreviewStyle {
        let mut style = ColumnsPreviewStyle::at(cx);
        style.pane = cx.tokens.size.thumb.lg;
        style.pitch /= 2.0;
        style
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.style.pane)
    }

    fn sense(&self) -> craft_behavior::Sense {
        craft_behavior::Sense::CLICK | craft_behavior::Sense::FOCUS
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.clicked = cx.activation().is_some() && cx.resolved.enabled;
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        paint_columns(ui, [cx.style.page, cx.style.edge, cx.style.line, cx.style.separator], cx.style.pitch, cx.rect, &self.rows, 1.0, false);
        if cx.resolved.selected == Some(true) {
            // A heavy edge inside the pane: the shape, not only the colour, marks the current preset.
            ui.draw().stroke(&PaintShape::Rect(cx.rect.shrink(1.0), egui::CornerRadius::ZERO), StrokeWidth::Heavy, cx.style.ring);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> ColumnsPresetTileOutput {
        ColumnsPresetTileOutput { response: cx.response.clone(), clicked: self.clicked }
    }
}

/// A choice from the Columns menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColumnsChoice {
    /// One of the column presets.
    Preset(ColumnsPreset),
    /// More Columns...: open the dialog.
    More,
}

/// Layout > Columns as menu entries: One, Two, Three, Left, Right with the matching one checked, a separator and
/// More Columns.... The app shows them with `Menu::pick` from its ribbon button or menu bar and applies the chosen
/// value.
pub fn columns_menu(current: Option<ColumnsPreset>, words: &TextColumnsWords) -> Vec<Entry<ColumnsChoice>> {
    let presets = [
        (ColumnsPreset::One, &words.one),
        (ColumnsPreset::Two, &words.two),
        (ColumnsPreset::Three, &words.three),
        (ColumnsPreset::Left, &words.left),
        (ColumnsPreset::Right, &words.right),
    ];
    let mut entries: Vec<Entry<ColumnsChoice>> = presets
        .into_iter()
        .map(|(preset, label)| Entry::new(ColumnsChoice::Preset(preset), label.clone()).checked(current == Some(preset)))
        .collect();
    entries.push(Entry::separator());
    entries.push(Entry::new(ColumnsChoice::More, words.more_columns.clone()));
    entries
}

/// A page's width over its height.
const PAGE_ASPECT: f32 = 84.0 / 110.0;
/// The margin around the preview's text, as a share of the page's width.
const PAGE_MARGIN: f32 = 9.0 / 84.0;
/// The distance between the preview's text lines, as a share of a text row's height.
const LINE_PITCH: f32 = 0.5;

/// Where the preview draws: the text area, each column's left and right edge and the x of the
/// line between each two columns (when [`line_between`](TextColumns::line_between) is on).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PreviewPlan {
    /// The text area on the page.
    pub text: Rect,
    /// The left and right edge of each column.
    pub columns: Vec<(f32, f32)>,
    /// The x of the line between each two columns.
    pub separators: Vec<f32>,
}

/// The preview of `rows` (each column's width and the spacing after it, points) over a text width
/// of `text_width` points on `page`.
pub fn preview_plan(rows: &[(f32, f32)], text_width: f32, line_between: bool, page: Rect) -> PreviewPlan {
    let text = page.shrink(page.width() * PAGE_MARGIN);
    let scale = text.width() / text_width.max(f32::EPSILON);
    let mut x = text.left();
    let mut columns = Vec::new();
    let mut separators = Vec::new();
    for (i, (width, spacing)) in rows.iter().enumerate() {
        let right = (x + width * scale).min(text.right());
        columns.push((x, right));
        x = right;
        if i + 1 < rows.len() {
            let gap = spacing * scale;
            if line_between {
                separators.push(x + gap / 2.0);
            }
            x += gap;
        }
    }
    PreviewPlan { text, columns, separators }
}
