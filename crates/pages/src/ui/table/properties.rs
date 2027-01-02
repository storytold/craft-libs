//! `TableProperties`: InDesign's Table panel (and the Table section of Properties): rows and columns, row height (At
//! Least or Exactly) and column width, Distribute Rows Evenly, cell text alignment and insets, merge and unmerge,
//! insert and delete rows and columns, the table's direction, alternating row fills, header and footer rows. Every
//! change goes out as one [`TableChange`]; the table stays the app's.

use craft_behavior::{EditEvents, Mixed, Value};
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Entry, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::sections::GroupBox;
use craft_ui::text::NumberField;
use egui::{Response, Ui};

/// Points in an inch: the unit lengths are kept in.
const POINTS_PER_INCH: f64 = 72.0;

craft_ui::words! {
    /// The panel's words (DesignCraft's strings).
    #[non_exhaustive]
    pub struct TablePropertiesWords {
        /// The name of the panel's group of fields.
        table: "tableProperties.table" = "Table";
        rows: "tableProperties.rows" = "Rows";
        columns: "tableProperties.columns" = "Columns";
        row_height_mode: "tableProperties.rowHeightMode" = "Row Height";
        /// The row height's length field (the select above it is "Row Height").
        row_height: "tableProperties.rowHeight" = "Height";
        at_least: "tableProperties.atLeast" = "At Least";
        exactly: "tableProperties.exactly" = "Exactly";
        column_width: "tableProperties.columnWidth" = "Column Width";
        distribute_rows: "tableProperties.distributeRows" = "Distribute Rows Evenly";
        distribute_rows_tip: "tableProperties.distributeRowsTip" = "Equal fixed heights for the selected rows; cell text may become overset.";
        cell_text: "tableProperties.cellText" = "Cell Text";
        cell_align: "tableProperties.cellAlign" = "Vertical Alignment";
        align_top: "tableProperties.alignTop" = "Top";
        align_center: "tableProperties.alignCenter" = "Center";
        align_bottom: "tableProperties.alignBottom" = "Bottom";
        align_justify: "tableProperties.alignJustify" = "Justify";
        inset_top: "tableProperties.insetTop" = "Top";
        inset_left: "tableProperties.insetLeft" = "Left";
        inset_bottom: "tableProperties.insetBottom" = "Bottom";
        inset_right: "tableProperties.insetRight" = "Right";
        merge: "tableProperties.merge" = "Merge Cells";
        unmerge: "tableProperties.unmerge" = "Unmerge";
        insert_row: "tableProperties.insertRow" = "Insert Row";
        insert_column: "tableProperties.insertColumn" = "Insert Column";
        delete_row: "tableProperties.deleteRow" = "Delete Row";
        delete_column: "tableProperties.deleteColumn" = "Delete Column";
        direction: "tableProperties.direction" = "Direction";
        left_to_right: "tableProperties.leftToRight" = "Left to Right";
        right_to_left: "tableProperties.rightToLeft" = "Right to Left";
        alternating_fills: "tableProperties.alternatingFills" = "Alternating Row Fills";
        repeat_header: "tableProperties.repeatHeader" = "Repeat Header Rows";
        header_rows: "tableProperties.headerRows" = "Header Rows";
        footer_rows: "tableProperties.footerRows" = "Footer Rows";
    }
}

/// How a row's height is set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RowHeight {
    /// The row is at least this tall.
    #[default]
    AtLeast,
    /// The row is exactly this tall.
    Exactly,
}

/// Cell text's vertical justification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CellAlign {
    /// At the top.
    #[default]
    Top,
    /// In the middle.
    Center,
    /// At the bottom.
    Bottom,
    /// Spread over the cell's height.
    Justify,
}

/// Which way a cell's text runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TextDirection {
    /// Left to right.
    #[default]
    LeftToRight,
    /// Right to left.
    RightToLeft,
}

/// The values at the cell selection; `None` where the selected cells differ (the field shows
/// mixed).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TableValues {
    /// Number of rows in the table.
    pub rows: usize,
    /// Number of columns in the table.
    pub columns: usize,
    /// How row heights are set.
    pub row_height_mode: Option<RowHeight>,
    /// Points.
    pub row_height: Option<f64>,
    /// Column width in points.
    pub column_width: Option<f64>,
    /// The cell text's vertical justification.
    pub cell_align: Option<CellAlign>,
    /// Top, left, bottom, right, points.
    pub insets: [Option<f64>; 4],
    /// The table's direction.
    pub direction: TextDirection,
    /// Alternating row fills are on.
    pub alternating_fills: bool,
    /// Header rows repeat on every page.
    pub repeat_header: bool,
    /// Number of header rows.
    pub header_rows: usize,
    /// Number of footer rows.
    pub footer_rows: usize,
    /// More than one cell is selected (Merge Cells is enabled).
    pub several_cells: bool,
    /// The selection holds a merged cell (Unmerge is enabled).
    pub merged: bool,
}

/// One change the user made.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TableChange {
    /// Set the number of rows.
    Rows(usize),
    /// Set the number of columns.
    Columns(usize),
    /// Set how row heights are set.
    RowHeightMode(RowHeight),
    /// Row height in points.
    RowHeight(f64),
    /// Column width in points.
    ColumnWidth(f64),
    /// Make the selected rows equally tall.
    DistributeRows,
    /// Set the cell text's vertical justification.
    CellAlign(CellAlign),
    /// Inset `index` (top, left, bottom, right) in points.
    Inset(usize, f64),
    /// Merge the selected cells.
    Merge,
    /// Split the selected merged cell.
    Unmerge,
    /// Insert a row.
    InsertRow,
    /// Insert a column.
    InsertColumn,
    /// Delete a row.
    DeleteRow,
    /// Delete a column.
    DeleteColumn,
    /// Set the table's direction.
    Direction(TextDirection),
    /// Turn alternating row fills on or off.
    AlternatingFills(bool),
    /// Turn repeating header rows on or off.
    RepeatHeader(bool),
    /// Number of header rows.
    HeaderRows(usize),
    /// Number of footer rows.
    FooterRows(usize),
}

/// What the panel reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct TablePropertiesOutput {
    /// The panel's response.
    pub response: Response,
    /// The change the user made this pass: a value a field proposed, committed or set, or a button pressed. A field's
    /// scrub or typing run reports a change on every step; the app applies each to the table. When several controls
    /// report in one pass, this is the first of [`changes`](Self::changes).
    pub change: Option<TableChange>,
    /// Every change of this pass, in the order of the controls. An app that applies these does not read
    /// [`change`](Self::change).
    pub changes: Vec<TableChange>,
    /// The edits of the length fields in this pass, in the order of the fields. [`changes`](Self::changes) has the
    /// lengths that they write. An app whose selected cells can differ applies these for the lengths, so that it can
    /// give each cell its own length back. For each length it keeps an [`EditedPart`](craft_behavior::EditedPart) of
    /// every cell's own value and calls [`EditedPart::land`](craft_behavior::EditedPart::land) with the events and with
    /// whether [`empty_draft`](Self::empty_draft) is that length. The selected cells are the panel's
    /// [`edit_target`](TableProperties::edit_target), so that an edit ends when the user selects other cells.
    pub length_edits: Vec<TableLengthEdit>,
    /// The length field whose text the user deleted or whose text Enter refused, until a number is typed in its place or
    /// the edit ends ([`NumberOutput::empty_draft`](craft_ui::text::NumberOutput::empty_draft)). An `Update` of that
    /// field then has the value from before the typing. An app gives each cell its own length back instead of writing
    /// this one to all of them.
    pub empty_draft: Option<TableLength>,
}

/// A length that a field of the panel edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TableLength {
    /// The row height.
    RowHeight,
    /// The column width.
    ColumnWidth,
    /// Inset `index` (top, left, bottom, right).
    Inset(usize),
}

impl TableLength {
    /// The change that sets this length to `points`.
    fn change(self, points: f64) -> TableChange {
        match self {
            TableLength::RowHeight => TableChange::RowHeight(points),
            TableLength::ColumnWidth => TableChange::ColumnWidth(points),
            TableLength::Inset(index) => TableChange::Inset(index, points),
        }
    }
}

/// What a length field reported in one pass.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TableLengthEdit {
    /// The length that the field edits.
    pub length: TableLength,
    /// The field's events, in points. The value is `None` for a field without a number: the selected cells differ, or
    /// the text is deleted.
    pub events: EditEvents<Option<f64>>,
}

impl Outcome for TablePropertiesOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// InDesign's Table panel body (look InDesign; behaviour Photoshop's panel fields, then DesignCraft).
///
/// - Counts are `NumberField`s and lengths `NumberField`s in the document's unit, empty where [`TableValues`] has
///   `None`; row height mode, cell alignment and direction are `Select`s; Merge, Unmerge, Insert and Delete are
///   `Button`s, enabled from `several_cells` and `merged`.
/// - The number fields have no upper bound (counts from 1, or 0 for header and footer rows; lengths from 0), as
///   DesignCraft's table panel; the app refuses what its table can't take.
/// - Keys: Tab moves through the fields in reading order; each control's own keys.
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct TableProperties<'a> {
    values: &'a TableValues,
    unit: UnitKind,
    edit_target: Option<egui::IdSalt>,
}

impl<'a> TableProperties<'a> {
    /// A panel showing `values`, with lengths in `unit`, a length unit.
    pub fn new(values: &'a TableValues, unit: UnitKind) -> Self {
        TableProperties { values, unit, edit_target: None }
    }

    /// Identifies what the panel edits, such as the table and its selected cells, for a panel reused across selections
    /// ([`NumberField::edit_target`]). Changing the key ends the edit of a number field and discards its text, even when
    /// the new cells have the same values, so a later Enter or Escape changes nothing in them. The fields keep their
    /// identity and focus.
    #[must_use]
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    /// `points` in `unit`.
    pub fn in_unit(points: f64, unit: UnitKind) -> f64 {
        unit.per_inch(POINTS_PER_INCH).map_or(points, |per_inch| points / POINTS_PER_INCH * per_inch)
    }

    /// `value` of `unit` in points.
    pub fn in_points(value: f64, unit: UnitKind) -> f64 {
        unit.per_inch(POINTS_PER_INCH).map_or(value, |per_inch| value / per_inch * POINTS_PER_INCH)
    }

    // designcraft: crates/ui-egui/src/panels/table.rs:11 `show`.
    /// Shows the panel and returns the changes the user made.
    pub fn show(self, ui: &mut Ui) -> TablePropertiesOutput {
        let words = Env::of(ui).words::<TablePropertiesWords>();
        let v = self.values;
        let mut changes = Vec::new();
        let target = self.edit_target;
        let mut lengths = Lengths { unit: self.unit, target, edits: Vec::new(), empty_draft: None };
        let shown = FieldGroup::new(words.table.clone()).show(ui, |ui, _| {
            let mut set = |next: Option<TableChange>| changes.extend(next);
            set(count(ui, &words.rows, v.rows, 1, target, TableChange::Rows));
            set(count(ui, &words.columns, v.columns, 1, target, TableChange::Columns));
            let modes = [Entry::new(RowHeight::AtLeast, words.at_least.clone()), Entry::new(RowHeight::Exactly, words.exactly.clone())];
            set(choose(ui, &words.row_height_mode, v.row_height_mode, &modes, TableChange::RowHeightMode));
            set(lengths.show(ui, &words.row_height, v.row_height, TableLength::RowHeight));
            set(lengths.show(ui, &words.column_width, v.column_width, TableLength::ColumnWidth));
            let distribute = Button::new(words.distribute_rows.clone()).tooltip(words.distribute_rows_tip.clone()).show(ui);
            set(clicked(&distribute).then_some(TableChange::DistributeRows));
            GroupBox::new(words.cell_text.clone(), None).show(ui, |ui, _| {
                let aligns = [
                    Entry::new(CellAlign::Top, words.align_top.clone()),
                    Entry::new(CellAlign::Center, words.align_center.clone()),
                    Entry::new(CellAlign::Bottom, words.align_bottom.clone()),
                    Entry::new(CellAlign::Justify, words.align_justify.clone()),
                ];
                set(choose(ui, &words.cell_align, v.cell_align, &aligns, TableChange::CellAlign));
                let insets = [&words.inset_top, &words.inset_left, &words.inset_bottom, &words.inset_right];
                for (index, caption) in insets.into_iter().enumerate() {
                    set(lengths.show(ui, caption, v.insets[index], TableLength::Inset(index)));
                }
            });
            set(button(ui, &words.merge, v.several_cells, TableChange::Merge));
            set(button(ui, &words.unmerge, v.merged, TableChange::Unmerge));
            set(button(ui, &words.insert_row, true, TableChange::InsertRow));
            set(button(ui, &words.insert_column, true, TableChange::InsertColumn));
            set(button(ui, &words.delete_row, true, TableChange::DeleteRow));
            set(button(ui, &words.delete_column, true, TableChange::DeleteColumn));
            let directions = [
                Entry::new(TextDirection::LeftToRight, words.left_to_right.clone()),
                Entry::new(TextDirection::RightToLeft, words.right_to_left.clone()),
            ];
            set(choose(ui, &words.direction, Some(v.direction), &directions, TableChange::Direction));
            set(check(ui, &words.alternating_fills, v.alternating_fills, TableChange::AlternatingFills));
            set(check(ui, &words.repeat_header, v.repeat_header, TableChange::RepeatHeader));
            set(count(ui, &words.header_rows, v.header_rows, 0, target, TableChange::HeaderRows));
            set(count(ui, &words.footer_rows, v.footer_rows, 0, target, TableChange::FooterRows));
        });
        let Lengths { edits: length_edits, empty_draft, .. } = lengths;
        TablePropertiesOutput { response: shown.output, change: changes.first().cloned(), changes, length_edits, empty_draft }
    }
}

/// `field` with the panel's edit target, when it has one.
fn targeted(field: NumberField<'_>, target: Option<egui::IdSalt>) -> NumberField<'_> {
    match target {
        Some(target) => field.edit_target(target),
        None => field,
    }
}

/// A whole-number field from `least`, labelled `caption`. `target` is the panel's edit target.
fn count(
    ui: &mut Ui,
    caption: &Label,
    value: usize,
    least: usize,
    target: Option<egui::IdSalt>,
    change: fn(usize) -> TableChange,
) -> Option<TableChange> {
    let mut picked = None;
    Field::new(caption.clone()).show(ui, |ui, _| {
        let field = NumberField::new(caption.clone(), Bind::given(Some(value as f64))).range(least as f64..=f64::INFINITY).fixed_decimals(0);
        let edit = targeted(field, target).show(ui);
        picked = edit.edit.events.landed_number().map(|n| change(n.round().max(least as f64) as usize));
    });
    picked
}

/// The length fields of one pass, shown in the document's `unit`, and what they report. `target` is the panel's edit target.
struct Lengths {
    unit: UnitKind,
    target: Option<egui::IdSalt>,
    edits: Vec<TableLengthEdit>,
    empty_draft: Option<TableLength>,
}

impl Lengths {
    /// Shows `length` of `points`, empty while the selected cells differ, and keeps its edit.
    fn show(&mut self, ui: &mut Ui, caption: &Label, points: Option<f64>, length: TableLength) -> Option<TableChange> {
        let unit = self.unit;
        Field::new(caption.clone()).show(ui, |ui, _| {
            let shown = points.map(|p| TableProperties::in_unit(p, unit));
            let field = NumberField::new(caption.clone(), Bind::given(shown)).unit_kind(unit).range(0.0..=f64::INFINITY);
            let out = targeted(field, self.target).show(ui);
            if out.empty_draft {
                self.empty_draft = Some(length);
            }
            if !out.edit.events.is_empty() {
                let events = out.edit.events.map(|number| number.map(|value| TableProperties::in_points(value, unit)));
                // The body can run again in one pass. The events of its last run that has some count.
                self.edits.retain(|edit| edit.length != length);
                self.edits.push(TableLengthEdit { length, events });
            }
        });
        let edit = self.edits.last().filter(|edit| edit.length == length)?;
        edit.events.landed_number().map(|points| length.change(*points))
    }
}

/// A select over `entries`; mixed while the selected cells differ.
fn choose<T: Value + Copy>(
    ui: &mut Ui,
    caption: &Label,
    value: Option<T>,
    entries: &[Entry<T>],
    change: fn(T) -> TableChange,
) -> Option<TableChange> {
    let mut picked = None;
    Field::new(caption.clone()).show(ui, |ui, _| {
        let shown = value.map_or(Mixed::Mixed, Mixed::Same);
        picked = Select::new(caption.clone(), Bind::given(shown), entries).show(ui).landed().copied().map(change);
    });
    picked
}

fn check(ui: &mut Ui, caption: &Label, value: bool, change: fn(bool) -> TableChange) -> Option<TableChange> {
    Checkbox::new(Bind::given(value)).label(caption.clone()).show(ui).value().copied().map(change)
}

fn button(ui: &mut Ui, caption: &Label, enabled: bool, change: TableChange) -> Option<TableChange> {
    clicked(&Button::new(caption.clone()).enabled(enabled).show(ui)).then_some(change)
}
