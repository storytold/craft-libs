//! `MetadataTable`: name and value rows in groups over a [`Table`], with a search field above and an optional
//! check column for the app's column picker.

use super::Table;
use super::words::MetadataWords;
use crate::contract::ActivateOn;
use crate::contract::{
    Bind, CollectionEvent, CollectionResponse, ColumnSpec, Gap, NoValue, Outcome, Pad, Pattern, Props, Remember as _, RowHeight, SelectMode,
    Show as _, ShowCollection as _, ShowContainer as _, Sizing, ToggleColumn,
};
use crate::layout_components::Stack;
use crate::list::{ListRow, RowEvent, ToggleCell, ToggleState};
use crate::runtime::env::{Env, Label};
use crate::text::TextField;
use craft_behavior::{ColumnKey, ColumnWidth, DisplayOrder, EditEvent, ItemSource, Mixed};
use craft_i18n::matcher::Matcher;
use craft_theme::ControlSize;
use egui::{Response, Ui};
use std::borrow::Cow;
use std::sync::Arc;

const SHOW: ColumnKey = ColumnKey::new("show");
const NAME: ColumnKey = ColumnKey::new("name");
const VALUE: ColumnKey = ColumnKey::new("value");
/// The name column is as wide as its widest name, at most this share of the table.
const NAME_SHARE: f32 = 1.0 / 3.0;

/// One field: its name and its value, as the app formats them.
#[derive(Clone, Debug, PartialEq, Eq, Props)]
#[non_exhaustive]
pub struct MetadataRow {
    /// "Exposure Time", "dc:creator".
    pub name: String,
    /// "1/250 s"; may run to several lines, which wrap.
    pub value: String,
    /// What the column picker stores for this field, when that is not the name (the name may be translated or
    /// renamed).
    #[prop(into)]
    pub key: Option<String>,
    /// The column picker shows the field checked and its check can't be changed.
    #[prop(flag)]
    pub locked: bool,
}

impl MetadataRow {
    /// A row showing `name` and `value`, unlocked and with no storage key.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self { name: name.into(), value: value.into(), key: None, locked: false }
    }

    /// What the column picker stores for this field: its key, else its name.
    pub fn picker_key(&self) -> &str {
        self.key.as_deref().unwrap_or(&self.name)
    }

    /// Whether the name or the value matches `matcher`.
    pub fn matches(&self, matcher: &Matcher) -> bool {
        matcher.score(&self.name).is_some() || matcher.score(&self.value).is_some()
    }
}

/// A titled group of fields ("Camera", "EXIF", "XMP"); a group with an empty name has no title row.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MetadataGroup {
    /// The group's title, or empty for a group without a title row.
    pub name: String,
    /// The group's fields, in display order.
    pub rows: Vec<MetadataRow>,
}

impl MetadataGroup {
    /// A group named `name` holding `rows`.
    pub fn new(name: impl Into<String>, rows: Vec<MetadataRow>) -> Self {
        Self { name: name.into(), rows }
    }
}

/// Where an entry of the table sits in the caller's groups; it does not change while the filter does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FieldKey {
    /// The title row of group `group`.
    Group(usize),
    /// Field `field` of group `group`.
    Field(usize, usize),
}

/// A field's check changed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Checked {
    /// The field's [`picker_key`](MetadataRow::picker_key).
    pub key: String,
    /// Whether it is chosen now.
    pub on: bool,
}

/// What the table reported this pass.
#[non_exhaustive]
pub struct MetadataTableOutput {
    /// The response of the whole: the search field and the table.
    pub response: Response,
    /// The table's response, its events and its visible range; `None` in a pass that did not show the rows.
    pub table: Option<CollectionResponse<FieldKey, RowEvent>>,
    /// The search text changed.
    pub filter_changed: bool,
    /// The checks the user changed this pass, in order; a bound chosen list already holds them.
    pub checked: Vec<Checked>,
}

impl MetadataTableOutput {}

impl Outcome for MetadataTableOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.table.as_ref().map_or_else(Default::default, Outcome::story_facts)
    }
}

/// A key and value table in groups: a search field over the rows keeps the fields whose name or value matches the
/// typed text, and a check column marks the keys the app shows as columns. The search field drives the rows: ArrowDown moves
/// the lead to the first row and Enter activates it, while focus stays in the field. The name column is as wide as its
/// widest name, at most a third of the table; the values take the rest and wrap. A table whose fields all have empty
/// values (a field picker) shows the names alone, the column as wide as the widest name. With the check column each
/// field is a row to pick from, an item row high (`size.row.item`); without it each row is a text line.
///
/// ```ignore
/// let out = MetadataTable::new("All metadata", &groups).filter(Bind::bound(&mut dialog.search)).show(ui);
/// ```
#[derive(Pattern, Props)]
pub struct MetadataTable<'a> {
    label: Label,
    groups: &'a [MetadataGroup],
    /// The search text; the search field shows above the rows while it is set.
    #[prop]
    filter: Option<Bind<'a, String>>,
    /// The keys of the chosen fields; a check column shows before each field while it is set. Checking appends the
    /// key and unchecking removes it; a plain click on a field's row flips its check, as a check box's label does. A
    /// locked field shows checked whatever the list holds.
    #[prop]
    choose: Option<Bind<'a, Vec<String>>>,
    /// The most rows the table shows: past them it is as tall as that many rows and scrolls the rest (the
    /// collection's `max_rows`). Unset, it is as tall as all its rows.
    #[prop]
    max_rows: Option<u16>,
    /// The whole keys the host gives field rows ([`MetadataTable::field_key`]).
    field_keys: Vec<(FieldKey, Arc<str>)>,
}

/// The search field's text and whether it changed, which the header leaves for the body.
#[derive(Clone, Default)]
struct Typed {
    query: String,
    changed: bool,
}

/// One entry of the table: a title row or a field.
enum Entry<'a> {
    Group(&'a MetadataGroup),
    Field(&'a MetadataRow),
}

/// The visible entries as the table's source.
struct Fields<'a> {
    keys: Vec<FieldKey>,
    entries: Vec<Entry<'a>>,
    chosen: Option<&'a [String]>,
}

impl DisplayOrder<FieldKey> for Fields<'_> {
    fn is_section(&self, at: usize) -> bool {
        matches!(self.entries[at], Entry::Group(_))
    }

    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> FieldKey {
        self.keys[at]
    }

    fn index_of(&self, key: &FieldKey) -> Option<usize> {
        self.keys.iter().position(|candidate| candidate == key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(match &self.entries[at] {
            Entry::Group(group) => group.name.as_str(),
            Entry::Field(row) => row.name.as_str(),
        }))
    }
}

impl ItemSource<FieldKey> for Fields<'_> {
    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        match (&self.entries[at], self.chosen) {
            (Entry::Field(row), Some(chosen)) if *column == SHOW => row.locked || chosen.iter().any(|key| key == row.picker_key()),
            _ => false,
        }
    }

    fn toggle_enabled(&self, at: usize, _: &ColumnKey) -> bool {
        matches!(&self.entries[at], Entry::Field(row) if !row.locked)
    }
}

impl<'a> MetadataTable<'a> {
    /// A table of `groups` named `label`, with no search field and no check column.
    pub fn new(label: impl Into<Label>, groups: &'a [MetadataGroup]) -> Self {
        MetadataTable { label: label.into(), groups, filter: None, choose: None, max_rows: None, field_keys: Vec::new() }
    }

    /// Keys the row of `field` (a [`FieldKey::Field`]) with the whole key `key`, as a host keys a list row's parts
    /// (`ListRow::thumb_key`). A later key for the same field replaces the earlier one; a title row takes none.
    #[must_use]
    pub fn field_key(mut self, field: FieldKey, key: impl Into<Arc<str>>) -> Self {
        let key = key.into();
        match self.field_keys.iter_mut().find(|(at, _)| *at == field) {
            Some((_, held)) => *held = key,
            None => self.field_keys.push((field, key)),
        }
        self
    }

    /// Shows the table and returns what the user did this pass.
    pub fn show(self, ui: &mut Ui) -> MetadataTableOutput {
        let MetadataTable { label, groups, mut filter, mut choose, max_rows, field_keys } = self;
        let env = Env::of(ui);
        let words = env.words::<MetadataWords>();
        let rows = ui.scope_id().with("rows");
        let held: Option<Vec<String>> = choose.as_mut().map(|bind| match bind.reborrow().get() {
            Some(Mixed::Same(keys)) => keys,
            _ => Vec::new(),
        });
        let checks = choose.is_some();
        // The first group's row carries its own space above its name, so the filter sits on it with no gap.
        let mut stack = Stack::new().sizing(Sizing::Fill).gap(Gap::None);
        if let Some(text) = filter.as_mut() {
            // The header runs before the body in each run and leaves the field's text in the stack's memory, so the rows
            // follow this pass's typing.
            stack = stack
                .header(|ui, stack| {
                    let edit = TextField::search(words.filter.clone(), text.reborrowed()).placeholder(words.filter.clone()).drives(rows).show(ui);
                    let typed = stack.memory::<Typed>();
                    typed.changed = !edit.events.is_empty();
                    typed.query = match &edit.shown {
                        Some(Mixed::Same(shown)) => shown.trim().to_owned(),
                        _ => String::new(),
                    };
                })
                .header_inset(Pad::Control);
        }
        let shown = stack.show(ui, |ui, stack| {
            let Typed { query, changed } = stack.memory::<Typed>().clone();
            let matcher = (!query.is_empty()).then(|| Matcher::new(&env.folder(), query.as_str()));
            let mut keys = Vec::new();
            let mut entries = Vec::new();
            for (at, group) in groups.iter().enumerate() {
                let kept: Vec<usize> =
                    (0..group.rows.len()).filter(|&row| matcher.as_ref().is_none_or(|matcher| group.rows[row].matches(matcher))).collect();
                if kept.is_empty() {
                    continue;
                }
                if !group.name.is_empty() {
                    keys.push(FieldKey::Group(at));
                    entries.push(Entry::Group(group));
                }
                for row in kept {
                    keys.push(FieldKey::Field(at, row));
                    entries.push(Entry::Field(&group.rows[row]));
                }
            }
            let empty = if groups.iter().all(|group| group.rows.is_empty()) { words.none.clone() } else { words.no_match.clone() };

            // A table of names alone (a field picker, whose fields carry no values) has one names column as wide as its
            // widest name, uncapped: in a column sized from its content the table asks for that width, so no name is cut.
            let valued = groups.iter().any(|group| group.rows.iter().any(|row| !row.value.is_empty()));
            let mut columns = if valued {
                vec![
                    ColumnSpec::new(NAME, words.name.clone(), ColumnWidth::Content).at_most(NAME_SHARE),
                    ColumnSpec::new(VALUE, words.value.clone(), ColumnWidth::fill(1.0)),
                ]
            } else {
                vec![ColumnSpec::new(NAME, words.name.clone(), ColumnWidth::Content)]
            };
            if checks {
                columns.insert(0, ColumnSpec::toggle(SHOW, words.show.clone(), ToggleColumn::sweepable()));
            }
            let source = Fields { keys, entries, chosen: held.as_deref() };
            let table = Table::<FieldKey>::new(label.clone(), columns);
            let table = match max_rows {
                Some(most) => table.max_rows(most),
                None => table,
            };
            // A picker's row is its field's check box: each click on it flips the check (`choose`).
            let table = if checks { table.activate(ActivateOn::Click) } else { table };
            // A check column makes each field a row to pick from, an item row; a listing of values is read, a text row
            // apiece.
            let (size, row_height) = if checks { (ControlSize::Md, RowHeight::Control) } else { (ControlSize::Sm, RowHeight::Text) };
            let table = table
                .id(rows)
                .select(SelectMode::Single)
                .size(size)
                .row_height(row_height)
                .striped(true)
                .header(false)
                .rows_stamp(query_stamp(query.as_str()))
                .empty(empty)
                .show_items(ui, &source, &mut |_, icx| match &source.entries[icx.at] {
                    Entry::Group(group) => ListRow::new(group.name.clone()).cells(icx.cells()).section_heading().space_above(icx.at > 0),
                    Entry::Field(row) => {
                        let line = ListRow::new(row.name.clone())
                            .cells(icx.cells())
                            .striped(icx.row.striped)
                            .cell_muted(NAME)
                            .cell_lines(VALUE, row.value.clone())
                            .cell_selectable(VALUE);
                        let field = source.keys[icx.at];
                        let line = match field_keys.iter().find(|(at, _)| *at == field) {
                            Some((_, key)) => line.automation_key(key.clone()),
                            None => line,
                        };
                        if checks {
                            line.toggle(ToggleCell::check(SHOW, ToggleState::of(source.toggled(icx.at, &SHOW)), words.show_field.clone()))
                        } else {
                            line
                        }
                    }
                });
            (table, changed)
        });
        let (table, filter_changed) = shown.inner.map_or((None, false), |(table, changed)| (Some(table), changed));

        let mut checked = Vec::new();
        if let (Some(mut choose), Some(before), Some(table)) = (choose, held, &table) {
            let mut chosen = before.clone();
            // A field's check flips by its check cell, and by a plain click anywhere on its row, as a check box flips by
            // its label: the row is the field's check box. A click on the cell itself flips it once.
            let cells: Vec<FieldKey> = table
                .events
                .iter()
                .filter_map(|event| match event {
                    CollectionEvent::Toggle(edit) => edit.value().map(|toggle| toggle.key),
                    _ => None,
                })
                .collect();
            for event in &table.events {
                let toggle = match event {
                    CollectionEvent::Toggle(edit) => edit.value().map(|toggle| (toggle.key, Some(toggle.on))),
                    // Every primary click on a row activates it (`ActivateOn::Click`), as Enter on the lead does.
                    CollectionEvent::Activate(key) if !cells.contains(key) => Some((*key, None)),
                    _ => None,
                };
                let Some((FieldKey::Field(group, row), on)) = toggle else { continue };
                let row = &groups[group].rows[row];
                let key = row.picker_key();
                let at = chosen.iter().position(|candidate| candidate == key);
                let on = on.unwrap_or(at.is_none());
                if row.locked || at.is_some() == on {
                    continue;
                }
                match at {
                    Some(at) => {
                        chosen.remove(at);
                    }
                    None => chosen.push(key.to_owned()),
                }
                checked.push(Checked { key: key.to_owned(), on });
            }
            if chosen != before {
                let name: Arc<str> = Arc::from(label.as_str());
                choose.reborrow().apply(&EditEvent::set(Mixed::Same(before), chosen, name, None));
            }
        }
        MetadataTableOutput { response: shown.output, table, filter_changed, checked }
    }
}

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The rows stamp of a filter query: the same query keeps the layout, another one rebuilds it.
fn query_stamp(query: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    query.hash(&mut hasher);
    hasher.finish()
}
