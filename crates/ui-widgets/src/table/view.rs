//! `Table`: a `List` with columns. The contract's header row draws the headers and reports sort presses, widths,
//! resizes, moves and hidden columns; the item step lays each row's cells out along the columns; the rows are
//! `ListRow`s that draw a value in each cell. The table shows the header menu. The app owns the sort order.

use super::words::TableWords;
use crate::contract::overlay::Anchor;
use crate::contract::{
    Bind, BindMut, Collection, CollectionProps, CollectionResponse, ColumnCommands, ColumnLayout, ColumnRequest, ColumnSpec, Common, Component,
    ContainerProps, Cx, DragPayload, DropKind, EditResponse, Hosted, HostedKey, Hosting, ListDrag, OverlayUi, Overlays as _, PaintUi, Props as _,
    Role, RowState, SelectMode, Show as _, ShowContainer as _, Sizing, WordSetCx as _,
};
use crate::display::Divider;
use crate::list::{DropTest, ListRow, RowEvent, RowTest, RowText};
use crate::menu::{Menu, MenuItem};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, FocusLook, StyleCx, SurfaceLook};
use craft_behavior::{ColumnKey, ItemSource, Metrics, Selection, SpanLayout};
use egui::{Rect, Ui};
use std::hash::Hash;

/// The header menu's popup.
const HEADER_MENU: &str = "header_menu";

/// Where a table's label chips stand (`Table::label_chip_column`), app-wide. An app sets it once at its root
/// (`RootEnv::values`); the default is `InColumn`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum LabelChips {
    /// In a leading column inside the label column's cell, before the tree indent; the column's header indents past it.
    #[default]
    InColumn,
    /// Centred in a strip of their own before the first column, outside every column: the header leaves the strip
    /// blank, the columns share the room past it, so the label column keeps its whole width for the name and a saved
    /// column width keeps meaning the column's own width. FilmCraft's Project panel.
    Strip,
}

/// The style of the table: the focus ring of its header cells, the surface an app gives it and its label column.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TableStyle {
    /// Padding around the header and the rows and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// A surface under the whole table: a frame round it, a fill. The `metrics` padding keeps the header and the rows off a frame.
    #[style(surface)]
    pub surface: Option<SurfaceLook>,
    /// The width of the leading label column (`label_chip_column`): a row's chip slot and the gap after it.
    #[style(closed = "it is the rows' `sizes.icon` and `sizes.gap` of `ListRowStyle`, which are open")]
    chip_column: f32,
}

/// A table: one Tab stop, a header row over the columns, the selection rules of the collection contract, type-ahead on
/// the rows' text (with `type_ahead`), rename in place, drag to reorder, and the requests for the app's row and header
/// menus.
///
/// The app sorts its rows and tells the table the order it used (`sort`); a press on a sortable header reports
/// `ColumnEvent::Sort` with the next order. A secondary click on a header, or on the empty header after the last
/// one, or the Menu key on a focused header, opens the header menu: "Columns" over a check per hideable column, which
/// shows or hides it and leaves the menu open, then Reset Columns (the app's order, every column shown, the app's
/// widths; the sort stays), and for a header the column commands (Resize Column…, Move Column Left and Right). Ctrl or
/// Cmd with Left or Right on a focused header moves its column. What the user changes is reported as `ColumnEvent`s
/// for the app to save. A table of groups and their children is a tree: the label column is
/// indented by depth and groups open and close as in a `List`.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(collection, overlay, probe(Table<'static, usize>))]
pub struct Table<'a, K: Clone + Eq + Hash + Send + Sync + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    #[collection]
    items: CollectionProps,
    /// The selection the caller owns.
    #[prop]
    selection: Option<Bind<'a, Selection<K>>>,
    /// The column arrangement the caller owns: the header starts each pass from it and writes each change into it.
    #[prop]
    column_layout: Option<Bind<'a, ColumnLayout>>,
    /// Scrolls the row of `key` into view once.
    #[prop]
    reveal: Option<K>,
    /// A tree: rows are indented by depth and groups open and close.
    #[prop]
    tree: bool,
    /// The header menu lists the column choices and Reset Columns only, without the column commands (Resize Column,
    /// Move Column Left and Right): a table whose columns the pointer arranges. With nothing to arrange (no column
    /// hideable, resizable, movable or removable, no bound `column_layout` and no `header_commands`) no menu opens.
    #[prop]
    plain_header_menu: bool,
    /// Which rows may be renamed; a rename request on another row does nothing.
    #[prop(func = "Fn(&K) -> bool")]
    can_rename: Option<RowTest<'a, K>>,
    /// The text a row's rename field opens with, `None` for the row's text: an empty draft when several rows are picked
    /// takes a name for all of them.
    #[prop(func = "Fn(&K) -> Option<String>")]
    rename_draft: Option<RowText<'a, K>>,
    /// Which rows may be dragged.
    #[prop(func = "Fn(&K) -> bool")]
    can_drag: Option<RowTest<'a, K>>,
    /// What the table takes from drags that did not start in it, in order.
    drops: Vec<DropKind<'a, K>>,
    /// Where the table's own drag may land: the test gets the drag, the row under the pointer and the position before which the
    /// dragged rows would go. A refused spot shows no drop mark.
    #[prop(func = "Fn(&ListDrag<K>, Option<&K>, usize) -> bool")]
    accepts: Option<DropTest<'a, K>>,
    /// The components hosted in header cells, by column; each is shown once, in the pass that draws its cell.
    header_fields: Vec<(ColumnKey, Option<HeaderField<'a, K>>)>,
    /// Rows first in the header menu, before Columns and Reset Columns and a divider; each runs its command.
    #[prop]
    header_commands: Vec<crate::runtime::commands::CommandRef>,
    /// A leading label column in this column, the rows' label column: every row's label chip stands at the cell's
    /// start, before the tree indent, rows without a chip keep its room, and the column's header indents past it.
    #[prop]
    label_chip_column: Option<ColumnKey>,
    /// The label chips stand in a strip before the first column (`LabelChips::Strip`), read from the scope in `update`.
    label_chip_strip: bool,
    /// Scale factor for row thumbnails.
    #[prop(quantity = "scale factor")]
    thumb_zoom: f32,
}

/// A component and its output taker, hosted in a header cell.
type HeaderField<'a, K> = Box<dyn for<'r> Hosted<Table<'r, K>> + 'a>;

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> Table<'a, K> {
    /// A table named `label` over `columns`, with multiple selection.
    pub fn new(label: impl Into<Label>, columns: Vec<ColumnSpec>) -> Self {
        Table {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill),
            items: CollectionProps::new().select(SelectMode::Multi).columns(columns),
            selection: None,
            column_layout: None,
            reveal: None,
            tree: false,
            plain_header_menu: false,
            can_rename: None,
            rename_draft: None,
            can_drag: None,
            drops: Vec::new(),
            accepts: None,
            header_fields: Vec::new(),
            header_commands: Vec::new(),
            thumb_zoom: 1.0,
            label_chip_column: None,
            label_chip_strip: false,
        }
        .label(label)
    }

    /// Hosts `field` in the header cell of `column`, in place of its label; `output` gets what the field returns, once
    /// per pass.
    #[must_use]
    pub fn header_field<C: crate::contract::Show + 'a>(mut self, column: ColumnKey, field: C, output: impl FnOnce(C::Output) + 'a) -> Self {
        self.header_fields.retain(|(held, _)| *held != column);
        self.header_fields.push((column, Some(Box::new(Hosting::new(field, output)))));
        self
    }

    /// Adds a payload to a row drag.
    pub fn carry(mut self, payload: DragPayload) -> Self {
        self.items = self.items.carry(payload);
        self
    }

    /// Takes the drops of `kind` from drags that did not start in the table; kinds given earlier come first.
    #[must_use]
    pub fn takes_drop(mut self, kind: DropKind<'a, K>) -> Self {
        self.drops.push(kind);
        self
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Component for Table<'_, K> {
    const ROLE: Role = Role::TABLE;
    const PARTS: bool = false;
    type Style = TableStyle;
    type Output = CollectionResponse<K, RowEvent>;

    fn style(cx: &StyleCx<'_>, _: TableStyleKey<K>) -> TableStyle {
        TableStyle { metrics: Metrics::default(), focus: cx.focus_look(), surface: None, chip_column: crate::list::chip_column_width(cx) }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.label_chip_strip = self.label_chip_column.is_some() && cx.env.get::<LabelChips>() == LabelChips::Strip;
        cx.popup(HEADER_MENU);
    }

    /// The header menu: the item step's header asks for it after `update`, so it opens here.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup(HEADER_MENU);
        let arranges = |spec: &ColumnSpec| spec.hideable || spec.resizable || spec.movable || spec.remove.is_some();
        // A plain menu would hold only a Reset Columns with nothing to reset.
        if self.plain_header_menu && self.header_commands.is_empty() && self.column_layout.is_none() && !self.items.columns.iter().any(arranges) {
            return;
        }
        let Some((_, asked)) = cx.header_menu() else { return };
        if asked {
            popup.open(cx);
        }
        let Some((menu, _)) = cx.header_menu() else { return };
        let (at, for_column) = (menu.at, menu.column.is_some());
        let hidden = cx.hidden_columns().to_vec();
        let columns = &self.items.columns;
        let has_hideable = columns.iter().any(|spec| spec.hideable);
        let commands =
            (for_column && !self.plain_header_menu).then(|| ColumnCommands::ALL.map(|command| (command, cx.column_command_enabled(command))));
        let ctx = cx.core.ctx.clone();
        let words = cx.words::<TableWords>();
        let mut picks = Vec::new();
        let layer = crate::menu::layer(false).anchor(Anchor::Point(at));
        ui.show(popup, layer, |ui, _| {
            Menu::inline(words.columns.clone()).show(ui, |ui, _| {
                if !self.header_commands.is_empty() {
                    for command in &self.header_commands {
                        MenuItem::command(command.clone()).show(ui);
                    }
                    Divider::horizontal().show(ui);
                }
                if has_hideable {
                    MenuItem::new(words.columns.clone()).enabled(false).show(ui);
                    for spec in columns.iter().filter(|spec| spec.hideable) {
                        let shown = !hidden.contains(&spec.key);
                        if MenuItem::new(spec.header.clone()).check(shown).keep_open(true).show(ui).ran {
                            picks.push(ColumnRequest::Shown(spec.key.clone(), !shown));
                        }
                    }
                    Divider::horizontal().show(ui);
                }
                if MenuItem::new(words.reset_columns.clone()).show(ui).ran {
                    picks.push(ColumnRequest::Reset);
                }
                if commands.is_some() {
                    Divider::horizontal().show(ui);
                }
                for (command, enabled) in commands.iter().flatten() {
                    let label = crate::runtime::commands::resolve(&ctx, *command).label.clone();
                    if MenuItem::new(label.to_string()).enabled(*enabled).show(ui).ran {
                        picks.push(ColumnRequest::Command(*command));
                    }
                }
            });
        });
        for pick in picks {
            cx.column_request(pick);
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Collection for Table<'_, K> {
    type Key = K;
    type ItemLayout = SpanLayout;
    type Selection = Selection<K>;
    type Item<'r> = ListRow<'r>;
    type ItemEvent = RowEvent;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<K>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    fn column_layout(&mut self) -> Option<BindMut<'_, ColumnLayout>> {
        self.column_layout.as_mut().map(Bind::reborrow)
    }

    fn reveal(&self) -> Option<&K> {
        self.reveal.as_ref()
    }

    /// Column widths come from the specs and the header's memory; a row is as tall as `CollectionProps::row_height`.
    fn item_layout(&self, source: &dyn ItemSource<K>, width: f32, cx: &StyleCx<'_>) -> SpanLayout {
        let layout = SpanLayout::sized(source, width, self.items.row_height.of(cx));
        if self.tree { layout.tree() } else { layout }
    }

    fn dress<'r>(&self, row: Self::Item<'r>, _: &RowState) -> Self::Item<'r> {
        let row = row.rows(self.items.row_height).thumb_scale(self.thumb_zoom);
        match () {
            _ if self.label_chip_strip => row.chip_strip(),
            _ if self.label_chip_column.is_some() => row.chip_column(),
            _ => row,
        }
    }

    fn header_lead(&self, column: &ColumnKey, style: &TableStyle) -> f32 {
        if !self.label_chip_strip && self.label_chip_column.as_ref() == Some(column) { style.chip_column } else { 0.0 }
    }

    fn column_lead(&self, cx: &StyleCx<'_>) -> f32 {
        let strip = self.label_chip_column.is_some() && cx.env::<LabelChips>() == LabelChips::Strip;
        if strip { crate::list::chip_strip_width(cx) } else { 0.0 }
    }

    fn rename_draft(&self, key: &K) -> Option<String> {
        self.rename_draft.as_ref().and_then(|draft| draft.text(key))
    }

    fn can_rename(&self, key: &K) -> bool {
        self.can_rename.as_ref().is_none_or(|test| test.passes(key))
    }

    fn can_drag(&self, key: &K) -> bool {
        self.can_drag.as_ref().is_none_or(|test| test.passes(key))
    }

    fn drops(&self) -> &[DropKind<'_, K>] {
        &self.drops
    }

    fn accepts(&self, drag: &ListDrag<K>, over: Option<&K>, insert: usize) -> bool {
        self.accepts.as_ref().is_none_or(|test| test.passes(drag, over, insert))
    }

    fn rename_editor(&mut self, ui: &mut Ui, draft: Bind<'_, String>, label: Rect, name: &str) -> Option<EditResponse<String>> {
        let field = crate::text::rename_field(draft, name);
        let field = if self.items.rename_selects_name { field.select_name_on_focus() } else { field };
        Some(field.show_at(ui, label))
    }

    fn hosts_header(&self, column: &ColumnKey) -> bool {
        self.header_fields.iter().any(|(held, _)| held == column)
    }

    fn header_cell(&mut self, ui: &mut PaintUi<'_>, column: &ColumnKey, key: HostedKey, rect: Rect) {
        let field = self.header_fields.iter_mut().find(|(held, _)| held == column).and_then(|(_, field)| field.take());
        if let Some(field) = field {
            Hosted::show(field, ui, key, rect);
        }
    }
}
