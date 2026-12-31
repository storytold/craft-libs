//! The header row (17.1, 17.3 I0): column widths, order and hidden columns, sort presses, resize grips, column moves,
//! the header commands and the header menu's request, in one roving group of focusable parts.

use super::ItemsHooks;
use crate::contract::collection::{
    CollectionEvent, CollectionProps, ColumnAlign, ColumnEvent, ColumnKind, ColumnLayout, ColumnRequest, ColumnSort, ColumnSpec, HeaderMenuRequest,
    ToggleColumn,
};
use crate::contract::cx::CxCore;
use crate::contract::reorder::{self, Gap};
use crate::contract::{
    Collection, Common, Component, Cx, DragPreview, DropMark, DropTarget, Focus as _, MeasureCx, PaintUi, PartsCx, Pointer as _, Props as _, Role,
    Show as _, Styled as _, WordSetCx as _,
};
use crate::primitives::{DataMode, DataWidth, PaintShape, Wrap};
use crate::primitives::{IconSpec, TextRun, draws_icon};
use crate::runtime::access::items::{HeaderCell, report_header};
use crate::runtime::access::{Name, SubDecl, SubNode, part_key, report_sub};
use crate::runtime::commands::{self, CommandRef, CommandSet, CommandState};
use crate::runtime::egui::{alloc, child};
use crate::runtime::env::{Env, Label};
use crate::runtime::frame::{PerViewport, Stamped, Stored};
use crate::runtime::layout_memory;
use crate::runtime::memory::{MemoryStage, sub};
use crate::runtime::words::HeaderWords;
use crate::style::{
    ComponentStyle, ResizeLineLook, StateSet, Stateful, States, StyleColor, StyleCx, TypeRole, held, resize_line_look, scroll_bar_thickness, within,
};
use craft_behavior::grid::resolve_columns;
use craft_behavior::{
    Axis, ColumnKey, ColumnWidth, CursorIcon, DropOperation, Flow, HitLevel, HitPriority, IconId, Insets, Intent, Metrics, NavMove, NavShape,
    PartKey, PartRef, PointerButton, PressPhase, Proposal, Roving, Sense,
};
use egui::{Align, Context, Id, Pos2, Rect, Response, Ui, UiBuilder, Vec2};

/// The type role of a header label.
const HEADER_ROLE: TypeRole = TypeRole::Label;
const HEADER: PartKey = PartKey::new("header");
const GRIP: PartKey = PartKey::new("header_grip");
/// The empty header after the last column: a secondary click on it asks for the header menu.
const ROOM: PartKey = PartKey::new("header_room");
/// A column's remove control at the end of its header cell.
const REMOVE: PartKey = PartKey::new("header_remove");
/// The narrowest a resized column gets, in control heights.
const MIN_COLUMN: f32 = 2.0;

/// The commands of a column header (17.1): resize works from the keyboard through them, and the header menu lists
/// them for the column it was opened from. `commands::fire` routes them to the collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "column", scope = "column")]
#[non_exhaustive]
pub enum ColumnCommands {
    /// Resize the focused column with the arrow keys.
    #[command(label = "Resize Column…")]
    Resize,
    /// Move the focused column toward the left edge.
    #[command(label = "Move Column Left")]
    MoveLeft,
    /// Move the focused column toward the right edge.
    #[command(label = "Move Column Right")]
    MoveRight,
}

impl ColumnCommands {
    /// Every header command, in menu order.
    pub const ALL: [ColumnCommands; 3] = [ColumnCommands::Resize, ColumnCommands::MoveLeft, ColumnCommands::MoveRight];
}

/// A column resize in progress: the column and its width before the drag.
#[derive(Clone, Debug, PartialEq)]
struct Grab {
    key: ColumnKey,
    from: f32,
}

/// The payload of a header drag: the column it moves, in the collection `table`.
#[derive(Clone, Debug)]
struct ColumnDrag {
    table: Id,
    key: ColumnKey,
}

/// Where a column drop lands: the gap among the header cells nearest the pointer, in display order.
struct ColumnGap(Option<Gap>);

impl DropTarget<ColumnDrag> for ColumnGap {
    type Drop = Gap;

    fn accept(&self, _: &ColumnDrag, _: Pos2, op: DropOperation) -> Option<Gap> {
        if matches!(op, DropOperation::Copy) { None } else { self.0 }
    }

    fn mark(&self, drop: &Gap) -> DropMark {
        drop.mark
    }
}

/// One toggle cell of a row as the row records it for the collection's node of that cell.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct RowToggle {
    /// The cell's column.
    pub column: ColumnKey,
    /// The accessible name, `{row}` filled; empty when the cell gives none.
    pub name: String,
    /// The cell shows the mixed state.
    pub mixed: bool,
    /// The cell is announced as a check box.
    pub check_box: bool,
    /// The row's node for the cell, which the collection's node for the cell goes under.
    pub cell: Id,
    /// The whole key the host gave the cell, in place of `<row key>.<part>`; `None` without one.
    pub key: Option<std::sync::Arc<str>>,
    /// Whether the row shows a tooltip over the cell: the collection's node for the cell is then hinted, as a part with
    /// a tooltip is.
    pub tipped: bool,
}

/// The toggle cells of one row this pass, by column.
pub(super) struct ToggleNames {
    names: Vec<RowToggle>,
    pub(super) band: Option<Rect>,
}

// The collection reads these after showing the row and any nested detail body.
// Explicitly empty rows suppress fallback cells, but should leave no per-item context slots.
#[derive(Default)]
struct ToggleRows(crate::runtime::egui::memory::FastMap<Id, ToggleNames>);

impl Stored for ToggleRows {}

fn with_toggle_rows<R>(ctx: &Context, f: impl FnOnce(&mut ToggleRows) -> R) -> R {
    let facts = crate::runtime::frame::facts(ctx);
    PerViewport::<Stamped<ToggleRows>>::with_pass(ctx, facts.viewport, facts.pass_nr, |rows, _| rows.0.clear(), f)
}

impl RowToggle {
    /// Records the row's toggle cells. A row that shares its columns between lines gives
    /// the band occupied by the switches, in the same coordinates as its cells.
    pub fn record(ctx: &Context, item: Id, names: Vec<Self>, band: Option<Rect>) {
        with_toggle_rows(ctx, |rows| {
            rows.0.insert(item, ToggleNames { names, band });
        });
    }
}

/// Records the toggle cells of the row `item`, for the collection's cell nodes of the same pass. A row that has none
/// records an empty list.
#[doc(hidden)]
pub fn put_toggle_names(ctx: &Context, item: Id, names: Vec<RowToggle>) {
    RowToggle::record(ctx, item, names, None);
}

pub(super) fn take_toggle_names(ctx: &Context, item: Id) -> Option<ToggleNames> {
    with_toggle_rows(ctx, |rows| rows.0.remove(&item))
}

/// The id the widest cell of the `Content` column `key` of the collection `id` is recorded under.
pub(super) fn content_id(id: Id, key: &ColumnKey) -> Id {
    sub(id, ("column_content", hash_of(key)))
}

/// The header row's facts for the collection that shows the header menu.
#[derive(Clone, Debug, Default)]
pub(crate) struct HeaderFacts {
    /// The menu was asked for in this pass.
    pub(crate) asked: bool,
    /// The header menu asked for, while it may be open.
    pub(crate) menu: Option<HeaderMenuRequest>,
    /// The columns the user hid.
    pub(crate) hidden: Vec<ColumnKey>,
    /// The header commands that can act on the menu's column.
    pub(crate) enabled: Vec<ColumnCommands>,
}

/// What the header keeps in session memory under the collection's id.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct HeaderMemory {
    /// The user's arrangement: the display order (empty until the user moves a column), the user widths of `Content`
    /// and `Fill` columns and the columns hidden from the header menu. Empty while the collection binds its layout.
    layout: ColumnLayout,
    /// The header menu the user asked for, whose column a command acts on when no header part holds focus, and the
    /// frame it was requested in. The menu is gone once no layer that takes keys is open a frame after its request.
    menu: Option<(HeaderMenuRequest, u64)>,
    /// The column the keyboard resize command works on.
    resizing: Option<ColumnKey>,
    grab: Option<Grab>,
}

impl crate::runtime::memory::Resting for HeaderMemory {
    fn at_rest(&self) -> bool {
        *self == HeaderMemory::default()
    }
}

struct Cell {
    spec: usize,
    rect: Rect,
    hash: u64,
    grip: Option<Rect>,
    /// The remove control's rect inside the cell, for a column with one.
    remove: Option<Rect>,
    /// The tooltip the cell's part shows: the column's tip or the default words of what the cell does.
    tip: Option<Label>,
}

#[derive(Default)]
pub(super) struct Header {
    /// The header row's height, zero while no column has a header.
    pub(super) height: f32,
    /// The header row is off and some column is resizable: the cells are the columns over the rows, with only their
    /// resize grips as parts.
    headless: bool,
    memory: HeaderMemory,
    /// The collection binds its column layout (`column_layout`): the binding holds the arrangement, not the memory.
    bound: bool,
    specs: Vec<ColumnSpec>,
    /// The columns whose header cell the collection hosts a component in (`Collection::hosts_header`): they paint no
    /// label and are no sort target.
    hosted: Vec<ColumnKey>,
    /// The widest cell of each `Content` and `Fill` column among all rows, or its header label or its least width
    /// (`ColumnSpec::min_width`) when wider, from the items' measure of this pass (`content_id`); zero for the other
    /// columns and while unknown. A `Fill` column's is only its natural width (`natural_width`): it still fills.
    content: Vec<f32>,
    /// The widths this run's own measure of the items found for `content` (`note_cells`): a probe
    /// (`layout_memory::probing`) reads no record of them.
    cell_widths: Vec<(ColumnKey, f32)>,
    /// The column a double click on its edge fits to its widest cell in view, with its width as shown.
    pub(super) fit: Option<(ColumnKey, f32)>,
    /// The app's sort, drawn on the header and advanced by a press.
    sort: Option<ColumnSort>,
    /// `CollectionProps.header`: the row is built when some column has a header text.
    on: bool,
    /// The control height, the unit of `ColumnWidth::Controls`.
    unit: f32,
    /// The width of a toggle column (`ColumnWidth::Toggle`): a control and the inline gap.
    toggle: f32,
    cells: Vec<Cell>,
    events: Vec<ColumnEvent>,
    /// A header menu asked for in this pass.
    asked: bool,
    /// The hideable columns, shown or hidden.
    hideable: Vec<ColumnKey>,
    /// The empty header after the last column.
    room: Option<Rect>,
    /// The header row in view: cells that scroll past it are clipped to it.
    view: Option<Rect>,
    /// The narrowest a resized column gets, and the keyboard resize step.
    min: f32,
    step: f32,
    inset: f32,
    /// The strip before the first column, outside every column (`Collection::column_lead`): blank in the header, and
    /// the columns share the room past it.
    lead: f32,
}

fn hash_of(key: &ColumnKey) -> u64 {
    super::key_hash(key)
}

/// The part of `rect` inside `into` across: a span outside it keeps its place at the nearer edge with no width.
fn clamp_x(rect: Rect, into: Rect) -> Rect {
    let x = within(rect.min.x, into.min.x, into.max.x);
    Rect::from_x_y_ranges(x..=within(rect.max.x, x, into.max.x), rect.y_range())
}

impl Header {
    /// Step 4: the columns in their display order and the header's session memory. A `bound` layout (the
    /// collection's `column_layout`) is the arrangement; the session memory keeps the menu and the resizes.
    pub(super) fn read(&mut self, stage: &mut MemoryStage, id: Id, props: &CollectionProps, bound: Option<ColumnLayout>, hosted: Vec<ColumnKey>) {
        self.hosted = hosted;
        self.memory = stage.recall_session::<HeaderMemory>(sub(id, "columns"));
        self.bound = bound.is_some();
        if let Some(layout) = bound {
            self.memory.layout = layout;
        }
        self.sort = props.sort.clone();
        self.on = props.header;
        self.hideable = props.columns.iter().filter(|spec| spec.hideable).map(|spec| spec.key.clone()).collect();
        let hidden = &self.memory.layout.hidden;
        let mut specs: Vec<ColumnSpec> = props.columns.iter().filter(|spec| !(spec.hideable && hidden.contains(&spec.key))).cloned().collect();
        let order = &self.memory.layout.order;
        specs.sort_by_key(|spec| order.iter().position(|key| *key == spec.key).unwrap_or(usize::MAX));
        self.content = vec![0.0; specs.len()];
        self.specs = specs;
    }

    /// Step 5: the header takes the control height, or the line of its text when that is taller, and the strip `lead`
    /// wide before the first column (`Collection::column_lead`).
    pub(super) fn measure(&mut self, scx: &StyleCx<'_>, lead: f32) {
        self.lead = if self.specs.is_empty() { 0.0 } else { lead.max(0.0) };
        let control = scx.control();
        self.unit = control.height;
        self.toggle = control.height + control.gap;
        // The row shows only when the props ask for it and some column has a header to show (17.3).
        self.height = if !self.on || self.specs.iter().all(|spec| spec.header.as_str().is_empty()) {
            0.0
        } else {
            control.height.max(scx.tokens.typography.get(HEADER_ROLE).line_height)
        };
        self.min = control.height * MIN_COLUMN;
        self.step = control.height;
        self.inset = control.gap;
    }

    fn width_of(&self, spec: &ColumnSpec) -> ColumnWidth {
        let width = if spec.width == ColumnWidth::Toggle { ColumnWidth::Fixed(self.toggle) } else { spec.width.in_unit(self.unit) };
        match width {
            fixed @ ColumnWidth::Fixed(_) => fixed,
            _ => self.memory.layout.widths.iter().find(|(key, _)| *key == spec.key).map_or(spec.width, |(_, width)| ColumnWidth::Fixed(*width)),
        }
    }

    /// The width of each column, in display order, in a row `room` wide: a `Content` column its widest cell (capped by
    /// its `max_share` of `room`), and the `Fill` columns share what is left, none narrower than the least column
    /// width: a fill column whose share would be less takes the least and the others share the rest. A `Fill` column
    /// whose widest cell the items' measure recorded (its table takes its width from its rows, `natural_width`) is
    /// floored at that cell instead while `room` holds every column at its content's width, so the room the rows asked
    /// for reaches the column that asked for it. Columns wider together than `room` run past it, and the collection
    /// scrolls sideways. The strip before the first column (`lead`) comes off `room` first.
    fn widths(&self, room: f32) -> Vec<f32> {
        let room = (room - self.lead).max(0.0);
        let content: Vec<f32> = self.content.iter().map(|wide| wide.max(self.min)).collect();
        let mut kinds: Vec<ColumnWidth> = self
            .specs
            .iter()
            .zip(&content)
            .map(|(spec, wide)| match (self.width_of(spec), spec.max_share) {
                (ColumnWidth::Content, Some(share)) if room > 0.0 => ColumnWidth::Fixed(wide.min(share * room)),
                (kind, _) => kind,
            })
            .collect();
        let natural = room + self.lead >= self.natural_width();
        loop {
            let widths = resolve_columns(&kinds, &content, room, 0.0);
            let mut floored = false;
            for ((kind, width), wide) in kinds.iter_mut().zip(&widths).zip(&content) {
                let floor = if natural { *wide } else { self.min };
                if matches!(kind, ColumnWidth::Fill { .. }) && *width < floor {
                    *kind = ColumnWidth::Fixed(floor);
                    floored = true;
                }
            }
            if !floored {
                return widths;
            }
        }
    }

    /// Records the widest cell `wide` of the column `key` that a measure of the items of the collection `id` found in
    /// the room `room`, for `read_content` in this run and in the later runs of the pass.
    pub(super) fn note_cells(&mut self, ctx: &Context, id: Id, key: ColumnKey, (room, wide): (Vec2, f32)) {
        layout_memory::emit_record(ctx, content_id(id, &key), layout_memory::Measured::new(room, Vec2::new(wide, 0.0)));
        match self.cell_widths.iter_mut().find(|(held, _)| *held == key) {
            Some((_, held)) => *held = wide,
            None => self.cell_widths.push((key, wide)),
        }
    }

    /// Reads the widest cell of each `Content`, `Even` and `Fill` column the items' measure recorded in this pass under
    /// the collection `id`, or found in this run where a probe reads no record; every `Even` column takes the widest of
    /// theirs.
    pub(super) fn read_content(&mut self, ctx: &Context, id: Id) {
        self.content = self
            .specs
            .iter()
            .map(|spec| {
                if !(spec.width.from_cells() || matches!(spec.width, ColumnWidth::Fill { .. })) {
                    return 0.0;
                }
                let found = || self.cell_widths.iter().find(|(key, _)| *key == spec.key).map(|(_, wide)| *wide);
                let recorded = layout_memory::measured(ctx, content_id(id, &spec.key)).map(|measured| measured.took.x);
                recorded.or_else(found).unwrap_or(0.0).max(spec.min_width)
            })
            .collect();
        let kinds: Vec<ColumnWidth> = self.specs.iter().map(|spec| spec.width).collect();
        craft_behavior::grid::even_out(&kinds, &mut self.content);
    }

    /// Whether some column takes its width from its cells (`Content` or `Even`).
    pub(super) fn has_content_columns(&self) -> bool {
        self.specs.iter().any(|spec| spec.width.from_cells())
    }

    /// The columns whose widest cell the items' measure records, `Content`, `Even` and `Fill`, with their keys, in
    /// display order.
    pub(super) fn measured_columns(&self) -> impl Iterator<Item = (usize, &ColumnKey)> + '_ {
        self.specs
            .iter()
            .enumerate()
            .filter(|(_, spec)| spec.width.from_cells() || matches!(spec.width, ColumnWidth::Fill { .. }))
            .map(|(at, spec)| (at, &spec.key))
    }

    /// The width of the header label of the column at display position `at`, its insets and sort mark included; zero
    /// while the header row is not shown.
    pub(super) fn label_width(&self, ui: &Ui, env: &crate::runtime::env::EnvView<'_>, at: usize) -> f32 {
        let Some(spec) = self.specs.get(at).filter(|_| self.height > 0.0) else { return 0.0 };
        let text = env.resolve(&spec.header).as_str().to_owned();
        let mut label = HeaderText::new(Label::from(text), self.inset, self.sort_of(&spec.key));
        label.header_icon = spec.header_icon.clone();
        crate::contract::Props::with_changes(label, ui).measure_in(ui, Proposal::Ideal).x
    }

    /// The width the columns take side by side with nothing to share: a fixed column its width, a `Content` column its
    /// widest cell, every other column its least width; the strip before the first column too.
    pub(super) fn content_width(&self) -> f32 {
        let columns: f32 = self
            .specs
            .iter()
            .zip(&self.content)
            .map(|(spec, wide)| match self.width_of(spec) {
                ColumnWidth::Fixed(width) => width,
                ColumnWidth::Content | ColumnWidth::Even => wide.max(self.min),
                _ => self.min,
            })
            .sum();
        self.lead + columns
    }

    /// The width the columns take side by side at their content's width, for a container that sizes to its content: a
    /// fixed column its width, an uncapped `Content` column or a `Fill` column its widest cell, every other column its
    /// least width; the strip before the first column too. A `Fill` column still fills when the container then gives
    /// it more.
    pub(super) fn natural_width(&self) -> f32 {
        let columns: f32 = self
            .specs
            .iter()
            .zip(&self.content)
            .map(|(spec, wide)| match self.width_of(spec) {
                ColumnWidth::Fixed(width) => width,
                ColumnWidth::Content if spec.max_share.is_none() => wide.max(self.min),
                ColumnWidth::Even | ColumnWidth::Fill { .. } => wide.max(self.min),
                _ => self.min,
            })
            .sum();
        self.lead + columns
    }

    /// The strip before the first column, outside every column (`Collection::column_lead`).
    pub(super) fn lead(&self) -> f32 {
        self.lead
    }

    /// Whether the collection declares columns.
    pub(super) fn has_columns(&self) -> bool {
        !self.specs.is_empty()
    }

    /// The toggle columns in display order.
    pub(super) fn toggle_columns(&self) -> impl Iterator<Item = (ColumnKey, ToggleColumn)> + '_ {
        self.specs.iter().filter_map(|spec| match spec.kind {
            ColumnKind::Toggle(toggle) => Some((spec.key.clone(), toggle)),
            _ => None,
        })
    }

    /// Each column's alignment, whether its figures are tabular, and how its text is cut, in display order.
    pub(super) fn aligns(&self) -> Vec<(ColumnKey, ColumnAlign, bool, Wrap)> {
        self.specs.iter().map(|spec| (spec.key.clone(), spec.align, spec.tabular, spec.elide)).collect()
    }

    /// The toggle columns that have a key, with the key.
    pub(super) fn toggle_keys(&self) -> Vec<(ColumnKey, craft_keymap::Chord)> {
        self.toggle_columns().filter_map(|(column, toggle)| Some((column, toggle.key?))).collect()
    }

    /// The cell of toggle column `key` in the row `item` as the row recorded it (`put_toggle_names`), else a cell under
    /// the row's node. Its name is the one the row's cell gave, else the column's header text, else its icon's name,
    /// resolved in `env`. `None` when the row recorded its toggle cells and has none in this column: the collection
    /// reports no node there.
    pub(super) fn toggle_cell(
        &self,
        recorded: Option<&ToggleNames>,
        item: Id,
        key: &ColumnKey,
        env: &crate::runtime::env::EnvView<'_>,
    ) -> Option<RowToggle> {
        let mut cell = match recorded {
            Some(cells) => cells.names.iter().find(|cell| cell.column == *key).cloned()?,
            None => RowToggle { column: key.clone(), name: String::new(), mixed: false, check_box: false, cell: item, key: None, tipped: false },
        };
        if !cell.name.is_empty() {
            return Some(cell);
        }
        let Some(spec) = self.specs.iter().find(|spec| spec.key == *key) else { return Some(cell) };
        let header = env.resolve(&spec.header);
        cell.name = match (header.as_str(), &spec.icon) {
            ("", Some(icon)) => icon.name().to_owned(),
            (text, _) => text.to_owned(),
        };
        Some(cell)
    }

    /// The key of the column at position `at`.
    pub(super) fn key_at(&self, at: usize) -> Option<&ColumnKey> {
        self.specs.get(at).map(|spec| &spec.key)
    }

    /// The columns with their widths for the item layout.
    pub(super) fn columns(&self, room: f32) -> Vec<(ColumnKey, f32)> {
        self.specs.iter().map(|spec| spec.key.clone()).zip(self.widths(room)).collect()
    }

    /// Step 7: one focusable part per column, a resize grip at the end edge of each resizable one, and the group. The
    /// cells scroll sideways with the rows, by `offset` from the reading start, and take the pointer only in view.
    pub(super) fn parts<C: Component>(&mut self, pcx: &mut PartsCx<'_, C>, offset: f32, lane: f32) {
        self.cells.clear();
        self.headless = false;
        if self.height <= 0.0 {
            self.headless_parts(pcx, offset, lane);
            return;
        }
        let area = pcx.content_rect;
        let view = Rect::from_min_size(area.min, Vec2::new(area.width(), self.height));
        self.view = Some(view);
        let grip = scroll_bar_thickness(pcx.tokens);
        let rtl = pcx.flow.is_rtl();
        let widths = self.widths(area.width());
        let wide = (self.lead + widths.iter().sum::<f32>()).max(area.width());
        let left = if rtl { area.max.x + offset - wide } else { area.min.x - offset };
        let flow = Flow::new(Rect::from_min_size(Pos2::new(left, area.min.y), Vec2::new(wide, self.height)), rtl);
        // The strip before the first column is blank: no column's cell, label or grip.
        let (_, mut flow) = flow.take_start(self.lead);
        // The part of `rect` in view: a cell scrolled out keeps its place in the header's roving group with no area.
        let shown = |rect: Rect| clamp_x(rect, view);
        let words = pcx.words::<HeaderWords>();
        for (at, (spec, width)) in self.specs.iter().zip(widths).enumerate() {
            let (rect, rest) = flow.take_start(width);
            flow = rest;
            let hash = hash_of(&spec.key);
            let hosted = self.hosted.contains(&spec.key);
            // A hosted cell is covered by its component, which takes every press and is the cell's keyboard stop (it
            // joins this group where it is shown): the cell's own part only hovers, so it has no pointer path to name.
            let mut sense = if hosted { Sense::empty() } else { Sense::CLICK | Sense::FOCUS };
            if spec.movable && !hosted {
                sense |= Sense::DRAG;
            }
            let part = pcx.part(HEADER.at(hash), shown(rect)).sense(sense);
            let part = if hosted { part } else { part.focusable() };
            let part = part.priority(HitPriority::new(HitLevel::Body, 0)).state_layer();
            // The default tooltip names only what this cell does: a hosted cell neither sorts nor moves.
            let tip = spec.tip.clone().or_else(|| words.tip(spec.sortable && !hosted, spec.movable && !hosted, spec.resizable));
            if let Some(tip) = tip.clone() {
                part.tooltip(tip);
            }
            let mut grip_rect = None;
            // The span from `start` to `end` kept inside the cell, so the grip and the remove control of a column
            // narrower than them stay out of the cell before it.
            let within = |start: f32, end: f32| clamp_x(Rect::from_x_y_ranges(start..=end, rect.y_range()), rect);
            // Every removable column keeps a strip at its end outside the remove control, at most half its width; a
            // resizable one's grip is that strip, so the two press areas do not overlap.
            let reserve = if spec.remove.is_some() { grip.min(rect.width() / 2.0) } else { grip };
            if spec.resizable {
                let grip = reserve;
                let edge = if rtl { within(rect.min.x, rect.min.x + grip) } else { within(rect.max.x - grip, rect.max.x) };
                grip_rect = Some(shown(edge));
                pcx.part(GRIP.at(hash), shown(edge))
                    .sense(Sense::DRAG | Sense::CLICK | Sense::HOLD_DRAGS)
                    .priority(HitPriority::new(HitLevel::Body, 1))
                    .cursor(CursorIcon::ResizeHorizontal)
                    .pointer_only("Resize Column… resizes from the keyboard");
            }
            let remove = spec.remove.as_ref().map(|remove| {
                let side = self.height.min(rect.width() - reserve);
                let end = if rtl { rect.min.x + reserve } else { rect.max.x - reserve };
                let place = if rtl { within(end, end + side) } else { within(end - side, end) };
                pcx.part(REMOVE.at(hash), shown(place))
                    .sense(Sense::CLICK | Sense::FOCUS)
                    .focusable()
                    .inactive(!remove.enabled)
                    .priority(HitPriority::new(HitLevel::Body, 2))
                    .state_layer()
                    .tooltip(remove.name.clone());
                place
            });
            self.cells.push(Cell { spec: at, rect, hash, grip: grip_rect, remove, tip });
        }
        let room = shown(flow.rect());
        self.room = (room.width() > 0.0).then_some(room);
        if let Some(room) = self.room {
            pcx.part(ROOM, room)
                .sense(Sense::CLICK)
                .priority(HitPriority::new(HitLevel::Body, 0))
                .pointer_only("the Menu key on a header opens the header menu");
        }
        // A keyboard resize reads Forward and Back itself, so the cells do not rove while it lasts. Ctrl or Cmd with
        // Left or Right reaches the header, which moves the focused column.
        if self.memory.resizing.is_none() {
            pcx.roving(Roving::new(NavShape::Flat).keeps_lead_moves());
        }
    }

    /// Step 7 with the header row off: a resizable column keeps its resize grip, a full-height one at its end edge
    /// over the rows, with the same part, drag and events as the header's. The columns have no header parts, so they
    /// take no focus; the `Resize` command works on the first resizable column while the collection holds focus.
    fn headless_parts<C: Component>(&mut self, pcx: &mut PartsCx<'_, C>, offset: f32, lane: f32) {
        self.view = None;
        self.room = None;
        if !self.specs.iter().any(|spec| spec.resizable) {
            return;
        }
        self.headless = true;
        let mut area = pcx.content_rect;
        area.max.y -= lane;
        let grip = scroll_bar_thickness(pcx.tokens);
        let rtl = pcx.flow.is_rtl();
        let widths = self.widths(area.width());
        let wide = (self.lead + widths.iter().sum::<f32>()).max(area.width());
        let left = if rtl { area.max.x + offset - wide } else { area.min.x - offset };
        let flow = Flow::new(Rect::from_min_size(Pos2::new(left, area.min.y), Vec2::new(wide, area.height())), rtl);
        let (_, mut flow) = flow.take_start(self.lead);
        let shown = |rect: Rect| clamp_x(rect, area);
        for (at, (spec, width)) in self.specs.iter().zip(widths).enumerate() {
            let (rect, rest) = flow.take_start(width);
            flow = rest;
            let hash = hash_of(&spec.key);
            let mut grip_rect = None;
            if spec.resizable {
                let edge = if rtl {
                    Rect::from_min_size(rect.min, Vec2::new(grip, rect.height()))
                } else {
                    Rect::from_min_max(Pos2::new(rect.max.x - grip, rect.min.y), rect.max)
                };
                grip_rect = Some(shown(edge));
                pcx.part(GRIP.at(hash), shown(edge))
                    .sense(Sense::DRAG | Sense::CLICK | Sense::HOLD_DRAGS)
                    .priority(HitPriority::new(HitLevel::Body, 1))
                    .cursor(CursorIcon::ResizeHorizontal)
                    .pointer_only("Resize Column… resizes from the keyboard");
            }
            self.cells.push(Cell { spec: at, rect, hash, grip: grip_rect, remove: None, tip: None });
        }
    }

    /// The column the `Resize` command works on with the header row off: the first resizable one.
    fn headless_target(&self) -> Option<usize> {
        self.cells.iter().position(|cell| self.headless && cell.grip.is_some())
    }

    /// Step 14 with the header row off, after the rows: each resize grip's line, the rows' separator at rest and the
    /// accent under the pointer and while dragged, or the focus line while the keyboard resizes the column.
    pub(super) fn paint_grips<C: Collection>(&self, ui: &Ui, cx: &Cx<'_, C>, env: &Env, rtl: bool) {
        if !self.headless {
            return;
        }
        let look = resize_line_look(&env.tokens);
        for cell in &self.cells {
            let Some(grip) = cell.grip else { continue };
            let spec = &self.specs[cell.spec];
            let (color, width) = if self.memory.resizing.as_ref() == Some(&spec.key) {
                (look.focus, look.focus_width)
            } else {
                let state = cx.core.part_state(GRIP.at(cell.hash));
                (state.resolve(&look.line), state.resolve(&look.width))
            };
            let x = if rtl { cell.rect.left() + width / 2.0 } else { cell.rect.right() - width / 2.0 };
            if x < grip.min.x || x > grip.max.x {
                continue;
            }
            ui.painter().line_segment([Pos2::new(x, grip.top()), Pos2::new(x, grip.bottom())], egui::Stroke::new(width, color.egui()));
        }
    }

    /// The header row in view, while the header shows.
    pub(super) fn view(&self) -> Option<Rect> {
        self.view.filter(|_| self.height > 0.0)
    }

    /// Whether `key` is the sorted column, and if so whether it sorts descending.
    fn sort_of(&self, key: &ColumnKey) -> Option<bool> {
        self.sort.as_ref().filter(|sort| sort.key == *key).map(|sort| sort.descending)
    }

    fn cell_at(&self, key: &ColumnKey) -> Option<usize> {
        self.cells.iter().position(|cell| self.specs[cell.spec].key == *key)
    }

    /// The full rect of the header cell whose part index is `hash`, in view or not.
    fn cell_rect(&self, hash: u64) -> Option<Rect> {
        self.cells.iter().find(|cell| cell.hash == hash).map(|cell| cell.rect)
    }

    /// How far a focus move to `part` moves the sideways offset the header and the rows share, so its whole cell
    /// shows in the header's view: `None` for a part that is no header cell, or a cell already in view.
    pub(super) fn reveal_x(&self, part: PartRef, rtl: bool) -> Option<f64> {
        if part.key != HEADER {
            return None;
        }
        let rect = self.cell_rect(part.index?)?;
        let (by, _) = crate::contract::steps::reveal_move(rect, self.view()?);
        // The offset runs from the reading start: in a right-to-left header a larger offset moves the cells right.
        let by = if rtl { -by.x } else { by.x };
        (by != 0.0).then_some(f64::from(by))
    }

    /// The full rect of the header cell `part`, in view or not, and the header's view: `None` for a part that is no
    /// header cell.
    pub(super) fn cell_and_view(&self, part: PartRef) -> Option<(Rect, Rect)> {
        if part.key != HEADER {
            return None;
        }
        Some((self.cell_rect(part.index?)?, self.view()?))
    }

    fn sort(&mut self, key: &ColumnKey) {
        let descending = match &self.sort {
            Some(sort) if sort.key == *key => !sort.descending,
            _ => self.specs.iter().any(|spec| spec.key == *key && spec.first_descending),
        };
        self.events.push(ColumnEvent::Sort { key: key.clone(), descending });
    }

    fn resize(&mut self, key: &ColumnKey, width: f32, shown: f32, settled: bool) {
        let width = width.max(self.min);
        if !settled && (width - shown).abs() <= f32::EPSILON {
            return;
        }
        let owned_by_app = self
            .specs
            .iter()
            .any(|spec| spec.key == *key && matches!(spec.width, ColumnWidth::Fixed(_) | ColumnWidth::Controls(_) | ColumnWidth::Toggle));
        if !owned_by_app {
            match self.memory.layout.widths.iter_mut().find(|(held, _)| held == key) {
                Some((_, held)) => *held = width,
                None => self.memory.layout.widths.push((key.clone(), width)),
            }
        }
        self.events.push(ColumnEvent::Resized { key: key.clone(), width, settled });
    }

    /// Fits the column a double click on its edge asked for (`fit`) to `widest`, the widest of its cells among the
    /// rows in view, or to its header label when that is wider.
    pub(super) fn apply_fit(&mut self, ui: &Ui, env: &crate::runtime::env::EnvView<'_>, widest: f32) {
        let Some((key, shown)) = self.fit.take() else { return };
        let Some(at) = self.specs.iter().position(|spec| spec.key == key) else { return };
        let label = self.label_width(ui, env, at) + self.remove_side(at);
        self.resize(&key, widest.max(label), shown, true);
    }

    /// The width the remove control of the column at `at` takes from its cell: the header's height, or nothing for a
    /// column without one.
    fn remove_side(&self, at: usize) -> f32 {
        if self.specs[at].remove.is_some() { self.height } else { 0.0 }
    }

    /// Moves `key` to display position `to`: the session order changes and the move is reported.
    fn move_to(&mut self, key: &ColumnKey, to: usize) {
        let mut order: Vec<ColumnKey> = self.specs.iter().map(|spec| spec.key.clone()).collect();
        let Some(from) = order.iter().position(|held| held == key) else { return };
        let to = to.min(order.len() - 1);
        if to == from {
            return;
        }
        let moved = order.remove(from);
        order.insert(to, moved);
        self.memory.layout.order = order;
        self.events.push(ColumnEvent::Moved { key: key.clone(), to });
    }

    /// The gap a column drag at `at` drops in, its `insert` in display order: the edge of the cell under the pointer on
    /// the side of its centre the pointer is on.
    fn gap_at(&self, at: Pos2, rtl: bool) -> Option<Gap> {
        let mut rects: Vec<Rect> = self.cells.iter().map(|cell| cell.rect).collect();
        if rtl {
            rects.reverse();
        }
        let gap = reorder::gap_at(&rects, Axis::X, at)?;
        Some(Gap { insert: if rtl { rects.len() - gap.insert } else { gap.insert }, ..gap })
    }

    /// Whether `command` can act on the column at display position `at`.
    fn allowed(&self, command: ColumnCommands, at: usize, rtl: bool) -> bool {
        let spec = &self.specs[self.cells[at].spec];
        let (toward_start, toward_end) = (at > 0, at + 1 < self.cells.len());
        match command {
            ColumnCommands::Resize => spec.resizable,
            // Without a header row the columns have no cells to move.
            ColumnCommands::MoveLeft | ColumnCommands::MoveRight if self.headless => false,
            ColumnCommands::MoveLeft => spec.movable && if rtl { toward_end } else { toward_start },
            ColumnCommands::MoveRight => spec.movable && if rtl { toward_start } else { toward_end },
        }
    }

    /// Step 9: presses on the header parts, the header's keys and its commands. Returns whether the header holds
    /// the keys this pass, so the rows take none.
    pub(super) fn update(&mut self, cx: &mut CxCore<'_>, id: Id, rtl: bool) -> bool {
        if self.cells.is_empty() {
            return false;
        }
        let ctx = cx.ctx.clone();
        commands::register_instance(&ctx, ColumnCommands::SCOPE, id);
        let active =
            cx.active_part().filter(|part| part.key == HEADER).and_then(|part| self.cells.iter().position(|cell| Some(cell.hash) == part.index));
        // A sort by key flips the order, so a held key sorts once.
        let keyed = active.is_some()
            && (cx.intents.take_press(&ctx, &Intent::Activate) || cx.activation().is_some_and(|activation| activation.by_key && !activation.repeat));
        let remove_at = cx.active_part().filter(|part| part.key == REMOVE).and_then(|part| part.index);
        let keyed_remove = remove_at.is_some() && (cx.intents.take(Intent::Activate) || cx.activation().is_some_and(|activation| activation.by_key));
        for at in 0..self.cells.len() {
            let (rect, hash, spec) = (self.cells[at].rect, self.cells[at].hash, self.cells[at].spec);
            let (key, sortable, movable, resizable) = {
                let spec = &self.specs[spec];
                (spec.key.clone(), spec.sortable && !self.hosted.contains(&spec.key), spec.movable, spec.resizable)
            };
            if self.headless {
                if resizable {
                    self.grip_drag(cx, &key, rect, hash, rtl);
                }
                continue;
            }
            let phase = cx.part(HEADER.at(hash)).press.phase;
            let primary = phase.start().is_some_and(|start| start.button == PointerButton::Primary);
            if sortable && ((phase.is_click() && primary) || (keyed && active == Some(at))) {
                self.sort(&key);
            }
            if self.specs[spec].remove.as_ref().is_some_and(|remove| remove.enabled) {
                let phase = cx.part(REMOVE.at(hash)).press.phase;
                let pressed = phase.start().is_some_and(|start| start.button == PointerButton::Primary);
                if (phase.is_click() && pressed) || (keyed_remove && remove_at == Some(hash)) {
                    self.events.push(ColumnEvent::Removed { key: key.clone() });
                }
            }
            if cx.part(HEADER.at(hash)).hovered && crate::runtime::pointer::frame_raw(&ctx).release == Some(PointerButton::Secondary) {
                self.ask_menu(&ctx, Some(key.clone()), crate::runtime::pointer::frame_raw(&ctx).pos.unwrap_or(rect.left_bottom()));
            }
            if movable && primary && matches!(phase, PressPhase::DragStart { .. }) {
                cx.start_drag(ColumnDrag { table: id, key: key.clone() }, DragPreview::None);
            }
            if resizable {
                self.grip_drag(cx, &key, rect, hash, rtl);
            }
            // The Menu key on the focused cell, or AccessKit's context-menu action on the cell's node.
            if (active == Some(at) && cx.intents.take(Intent::ContextMenu)) || cx.intents.take_access_context(HEADER.at(hash)) {
                self.ask_menu(&ctx, Some(key.clone()), rect.left_bottom());
            }
            if active == Some(at) {
                self.lead_moves(cx, at, rtl);
            }
        }
        if let Some(room) = self.room
            && cx.part(ROOM).hovered
            && crate::runtime::pointer::frame_raw(&ctx).release == Some(PointerButton::Secondary)
        {
            self.ask_menu(&ctx, None, crate::runtime::pointer::frame_raw(&ctx).pos.unwrap_or(room.left_bottom()));
        }
        self.column_drop(cx, id, rtl);
        self.keyboard_resize(cx);
        self.commands(cx, id, active, rtl);
        active.is_some() || remove_at.is_some() || self.memory.resizing.is_some()
    }

    /// A drag on column `key`'s resize grip, shown at `rect`: a double press fits the column, a drag resizes it
    /// from its width at the grab and a release settles it.
    fn grip_drag(&mut self, cx: &mut CxCore<'_>, key: &ColumnKey, rect: Rect, hash: u64, rtl: bool) {
        if cx.part(GRIP.at(hash)).press.double_pressed() {
            self.fit = Some((key.clone(), rect.width()));
        }
        match cx.part(GRIP.at(hash)).press.phase {
            PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } if start.button == PointerButton::Primary => {
                let from = match &self.memory.grab {
                    Some(Grab { key: held, from }) if *held == *key => *from,
                    _ => {
                        self.memory.grab = Some(Grab { key: key.clone(), from: rect.width() });
                        rect.width()
                    }
                };
                let travel = if rtl { start.origin.x - pos.x } else { pos.x - start.origin.x };
                self.resize(key, from + travel, rect.width(), false);
            }
            // The release settles the width the drag reached, from the grab's start: a host that rebuilds its
            // layout from stored widths each pass has not shown the drag's last width yet.
            PressPhase::Release { start, pos, .. } => {
                if let Some(Grab { key: held, from }) = self.memory.grab.take() {
                    if held == *key {
                        let travel = if rtl { start.origin.x - pos.x } else { pos.x - start.origin.x };
                        self.resize(key, from + travel, rect.width(), true);
                    } else {
                        self.memory.grab = Some(Grab { key: held, from });
                    }
                }
            }
            PressPhase::Cancel { .. } => {
                if let Some(Grab { key: held, from }) = self.memory.grab.take()
                    && held == *key
                {
                    self.resize(key, from, rect.width(), true);
                }
            }
            _ => {}
        }
    }

    /// Asks for the header menu at `at`, for `column` or for the empty header.
    fn ask_menu(&mut self, ctx: &Context, column: Option<ColumnKey>, at: Pos2) {
        self.memory.menu = Some((HeaderMenuRequest { column, at }, crate::runtime::egui::pass::root_frame_nr(ctx)));
        self.asked = true;
    }

    /// Ctrl or Cmd with Left or Right on the focused header at `at` moves its column one place that way, as the move
    /// commands do.
    fn lead_moves(&mut self, cx: &mut CxCore<'_>, at: usize, rtl: bool) {
        while let Some((mv, mods)) = cx.intents.take_move_where(|mv, mods| craft_behavior::lead_step(mv, mods).is_some()) {
            let command =
                if craft_behavior::lead_step(mv, mods) == Some(NavMove::Back) { ColumnCommands::MoveLeft } else { ColumnCommands::MoveRight };
            if self.allowed(command, at, rtl) {
                self.run(command, at, rtl);
            }
        }
    }

    /// Runs `command` on the column at display position `at`, which `allowed` let it act on.
    fn run(&mut self, command: ColumnCommands, at: usize, rtl: bool) {
        let key = self.specs[self.cells[at].spec].key.clone();
        match command {
            ColumnCommands::Resize => self.memory.resizing = Some(key),
            ColumnCommands::MoveLeft => self.move_to(&key, if rtl { at + 1 } else { at - 1 }),
            ColumnCommands::MoveRight => self.move_to(&key, if rtl { at - 1 } else { at + 1 }),
        }
    }

    /// The column the open header menu acts on, by display position.
    fn menu_target(&self) -> Option<usize> {
        self.memory.menu.as_ref().and_then(|(menu, _)| menu.column.as_ref()).and_then(|key| self.cell_at(key))
    }

    /// Applies the header menu's picks at the end of the pass: a column shown or hidden, the columns reset, a command
    /// run on the menu's column.
    pub(super) fn apply_requests(&mut self, ctx: &Context, requests: Vec<ColumnRequest>, rtl: bool) {
        for request in requests {
            match request {
                ColumnRequest::Shown(key, shown) => {
                    if !self.hideable.contains(&key) || shown != self.memory.layout.hidden.contains(&key) {
                        continue;
                    }
                    if shown {
                        self.memory.layout.hidden.retain(|held| *held != key);
                    } else {
                        self.memory.layout.hidden.push(key.clone());
                    }
                    let unsorted = !shown && self.sort.as_ref().is_some_and(|sort| sort.key == key);
                    self.events.push(ColumnEvent::Shown { key, shown });
                    if unsorted {
                        self.events.push(ColumnEvent::Unsorted);
                    }
                }
                ColumnRequest::Reset => {
                    let menu = self.memory.menu.take();
                    self.memory = HeaderMemory { menu, ..HeaderMemory::default() };
                    self.events.push(ColumnEvent::Reset);
                }
                ColumnRequest::Command(command) => {
                    if let Some(at) = self.menu_target().filter(|&at| self.allowed(command, at, rtl)) {
                        self.run(command, at, rtl);
                    }
                }
            }
            crate::runtime::egui::repaint::request_of(ctx, crate::runtime::egui::pass::current_viewport(ctx));
        }
    }

    /// What the collection's `update` and `overlay` read of the header this pass (`Cx::header_menu`).
    pub(super) fn facts(&self, rtl: bool) -> HeaderFacts {
        let target = self.menu_target();
        HeaderFacts {
            asked: self.asked,
            menu: self.memory.menu.as_ref().map(|(menu, _)| menu.clone()),
            hidden: self.memory.layout.hidden.clone(),
            enabled: ColumnCommands::ALL.into_iter().filter(|&command| target.is_some_and(|at| self.allowed(command, at, rtl))).collect(),
        }
    }

    /// The keyboard resize the `Resize` command starts: Forward widens, Back narrows, Enter or Escape ends it.
    /// The drop target of this collection's own header drag: the gap mark while the drag is over the header, the move
    /// on release.
    fn column_drop(&mut self, cx: &mut CxCore<'_>, id: Id, rtl: bool) {
        let Some((drag, at)) = cx.dragging::<ColumnDrag>().filter(|(drag, _)| drag.table == id) else { return };
        let target = ColumnGap(self.gap_at(at, rtl));
        if let Some(gap) = cx.drop_target::<ColumnDrag, _>(&target)
            && let Some(from) = self.cells.iter().position(|cell| self.specs[cell.spec].key == drag.key)
        {
            self.move_to(&drag.key, reorder::move_to(from, gap.insert));
        }
    }

    fn keyboard_resize(&mut self, cx: &mut CxCore<'_>) {
        let Some(key) = self.memory.resizing.clone() else { return };
        let Some(at) = self.cell_at(&key).filter(|_| cx.is_focused()) else {
            self.memory.resizing = None;
            return;
        };
        let shown = self.cells[at].rect.width();
        while let Some((step, _)) = cx.intents.take_move() {
            match step {
                NavMove::Forward => self.resize(&key, shown + self.step, shown, true),
                NavMove::Back => self.resize(&key, shown - self.step, shown, true),
                _ => {}
            }
        }
        if cx.intents.take(Intent::Submit) || cx.intents.take(Intent::Cancel) {
            self.memory.resizing = None;
        }
    }

    fn commands(&mut self, cx: &mut CxCore<'_>, id: Id, active: Option<usize>, rtl: bool) {
        let ctx = cx.ctx.clone();
        if let Some((_, asked)) = &self.memory.menu
            && crate::runtime::egui::pass::root_frame_nr(&ctx) > *asked + 1
            && !crate::runtime::overlay::any_open(&ctx, crate::runtime::overlay::OpenFilter::Keys)
        {
            self.memory.menu = None;
        }
        let target = active.or_else(|| self.menu_target()).or_else(|| self.headless_target());
        let chain = cx.env.command_chain().pushed(ColumnCommands::SCOPE, id);
        for command in ColumnCommands::ALL {
            let enabled = target.is_some_and(|at| self.allowed(command, at, rtl));
            commands::publish_for(&ctx, &chain, &CommandRef::from(command), CommandState::new().enabled(enabled));
        }
        while let Some((command, _)) = commands::take_for_instance(&ctx, Some(id), false, ColumnCommands::from_ref) {
            let Some(at) = target.filter(|&at| self.allowed(command, at, rtl)) else { continue };
            self.memory.menu = None;
            self.run(command, at, rtl);
        }
    }

    /// Step 14, I0: the header labels, with the sort mark on the sorted column.
    ///
    /// A hosted column's cell shows the collection's component (`Collection::header_cell`) in the part of the cell the
    /// remove control leaves, in the header's roving group. The cell's label component shows it from its own paint,
    /// where the `PaintUi` the hosting needs exists.
    pub(super) fn paint<C: Collection>(&self, ui: &mut Ui, cx: &Cx<'_, C>, comp: &mut C, env: &Env, id: Id, rtl: bool) {
        // With the header row off there are no labels; the grips paint after the rows (`paint_grips`).
        if self.headless {
            return;
        }
        let ctx = ui.ctx().clone();
        let group = crate::contract::steps::parts_group(&ctx, id, env.roving.filter(|_| cx.core.roving_member));
        for cell in &self.cells {
            let spec = &self.specs[cell.spec];
            let hosted = self.hosted.contains(&spec.key);
            let text = cx.core.env.resolve(&spec.header).as_str().to_owned();
            let sort = self.sort_of(&spec.key);
            let builder = UiBuilder::new().max_rect(cell.rect).layout(child::column_layout(rtl)).scope_id(sub(id, ("header_cell", cell.hash)));
            let mut cell_ui = alloc::child(ui, builder);
            cell_ui.set_clip_rect(self.view.map_or(cell.rect, |view| cell.rect.intersect(view)).intersect(ui.clip_rect()));
            let installed = Env::install_for(
                &cell_ui,
                env.derive_local(|scoped| {
                    scoped.arena = None;
                    if hosted {
                        scoped.sweep_group = None;
                        scoped.row = Some(group);
                    }
                }),
            );
            let edge = spec
                .resizable
                .then(|| HeaderEdge { state: cx.core.part_state(GRIP.at(cell.hash)), keyed: self.memory.resizing.as_ref() == Some(&spec.key) });
            let mut label = HeaderText::new(Label::from(text), self.inset, sort).id(sub(id, ("header_text", cell.hash)));
            label.header_icon = spec.header_icon.clone();
            label.lead = comp.header_lead(&spec.key, cx.style).max(0.0);
            label.edge = edge;
            label.align = spec.align;
            label.remove = cell.remove.zip(spec.remove.as_ref()).map(|(rect, remove)| RemoveMark { rect, enabled: remove.enabled });
            if hosted && let Some(declared) = comp.items().columns.iter().position(|held| held.key == spec.key) {
                let body = match cell.remove {
                    Some(remove) if rtl => Rect::from_min_max(Pos2::new(remove.max.x, cell.rect.min.y), cell.rect.max),
                    Some(remove) => Rect::from_min_max(cell.rect.min, Pos2::new(remove.min.x, cell.rect.max.y)),
                    None => cell.rect,
                };
                let column = spec.key.clone();
                let comp = &mut *comp;
                let field: HeaderField<'_> = Box::new(move |ui: &mut PaintUi<'_>| comp.header_cell(ui, &column, ("header", declared), body));
                label.field = Some(field);
            }
            label.show_at(&mut cell_ui, cell.rect);
            Env::restore(&ctx, installed);
        }
    }

    /// Step 16: the header cells as `ColumnHeader` sub-nodes.
    pub(super) fn report(&self, ctx: &Context, id: Id, cx: &CxCore<'_>) {
        let focused = self.focused(cx);
        let headers = if self.headless { &[][..] } else { &self.cells[..] };
        let names: Vec<String> = headers.iter().map(|cell| cx.env.resolve(&self.specs[cell.spec].header).as_str().to_owned()).collect();
        let tips: Vec<Option<String>> = headers.iter().map(|cell| cell.tip.as_ref().map(|tip| cx.env.resolve(tip).as_str().to_owned())).collect();
        let cells: Vec<HeaderCell<'_>> = headers
            .iter()
            .zip(names.iter().zip(&tips))
            .enumerate()
            .map(|(at, (cell, (name, tip)))| HeaderCell {
                part: HEADER.at(cell.hash),
                key_part: self.specs[cell.spec].key_part(),
                name,
                rect: cell.rect,
                clickable: self.specs[cell.spec].sortable && !self.hosted.contains(&self.specs[cell.spec].key),
                active: focused == Some(at),
                sort: self.sort_of(&self.specs[cell.spec].key),
                tip: tip.as_deref(),
            })
            .collect();
        // The cells and remove controls show only in the header's view, as `paint` clips them.
        let clip = self.view.map_or(cx.clip, |view| cx.clip.intersect(view));
        report_header(ctx, id, cx.resolved.automation_key, (cx.resolved.enabled, clip), &cells);
        for cell in &self.cells {
            let spec = &self.specs[cell.spec];
            if let Some(grip) = cell.grip {
                let mut node = SubNode::new(GRIP.at(cell.hash), Role::SPLITTER);
                let mut name = cx.env.resolve(&spec.header).as_str().to_owned();
                // A column with no header text, a list/lane divider's, still names its grip.
                if name.is_empty() {
                    name = cx.env.resolve(&cx.words::<HeaderWords>().divider).as_str().to_owned();
                }
                node.name = Name::Text(name.clone());
                // A keyed collection keys the grip `<key>.resize.<part>`; an unkeyed one by the column's host-named
                // `automation_part` alone, a host's own key for it.
                match (cx.resolved.automation_key, spec.automation_part) {
                    (Some(owner), _) => {
                        node.full_key(part_key(&part_key(owner, "resize"), &spec.key_part()));
                    }
                    (None, Some(part)) => {
                        node.full_key(part.to_owned());
                    }
                    (None, None) => {}
                }
                report_sub(
                    ctx,
                    &SubDecl {
                        owner: id,
                        component: "Collection",
                        node: &node,
                        rect: grip,
                        clip,
                        enabled: cx.resolved.enabled,
                        focusable: false,
                        clickable: false,
                        context_menu: false,
                        active: false,
                        face: None,
                        label: &name,
                        parent: id,
                    },
                );
            }
            let (Some(rect), Some(remove)) = (cell.remove, &self.specs[cell.spec].remove) else { continue };
            let name = cx.env.resolve(&remove.name).as_str().to_owned();
            let enabled = cx.resolved.enabled && remove.enabled;
            let part = REMOVE.at(cell.hash);
            let mut node = SubNode::new(part, Role::BUTTON);
            node.name = Name::Text(name.clone());
            report_sub(
                ctx,
                &SubDecl {
                    owner: id,
                    component: "Collection",
                    node: &node,
                    rect,
                    clip,
                    enabled,
                    focusable: enabled,
                    clickable: enabled,
                    context_menu: false,
                    active: cx.active_part() == Some(part),
                    face: None,
                    label: &name,
                    parent: id,
                },
            );
        }
    }

    /// The display position of the header part that holds focus.
    pub(super) fn focused(&self, cx: &CxCore<'_>) -> Option<usize> {
        cx.active_part().filter(|part| part.key == HEADER).and_then(|part| self.cells.iter().position(|cell| Some(cell.hash) == part.index))
    }

    /// The session memory this pass leaves. A bound layout stays the binding's alone: the memory keeps an empty one.
    pub(super) fn persist(&self) -> HeaderMemory {
        if self.bound { HeaderMemory { layout: ColumnLayout::default(), ..self.memory.clone() } } else { self.memory.clone() }
    }

    /// The user's column arrangement as this pass left it.
    pub(super) fn layout(&self) -> &ColumnLayout {
        &self.memory.layout
    }
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Step 9 for the header: its events join the collection's, in drawing order.
    pub(super) fn header_step(&mut self, cx: &mut Cx<'_, C>) -> bool {
        let (id, rtl) = (cx.core.id, cx.core.flow.is_rtl());
        self.header.asked = false;
        let held = self.header.update(cx.core, id, rtl);
        self.take_column_events();
        cx.core.header = self.header.facts(rtl);
        held
    }

    /// The header's column events join the collection's.
    pub(super) fn take_column_events(&mut self) {
        for event in self.header.events.drain(..) {
            self.events.push(CollectionEvent::Column(event));
        }
    }
}

/// The style of a header label: the sort mark's size and its gap after the text, the label's ink (the sorted
/// column's reads stronger, and either is `text.disabled` in a disabled collection) and the column edge's line.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct HeaderTextStyle {
    /// Padding and the least size: none. The header row sets each cell's rect, and the label's inset is the list's.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The side of the sort arrow, of a column's icon and of its remove cross: `size.icon.sm`, at most the header's height.
    pub mark: f32,
    /// Between the label and the sort arrow: `space.gap.stack`.
    pub gap: f32,
    /// The label of a column the list is not sorted by: `text.muted`, `text.disabled` in a disabled collection.
    pub ink: Stateful<StyleColor>,
    /// The label of the column the list is sorted by: `text.normal`, `text.disabled` in a disabled collection.
    pub sorted: Stateful<StyleColor>,
    /// The line at a resizable column's end edge, under the pointer, while dragged and while the keyboard resizes the column.
    #[style(focus)]
    pub edge: ResizeLineLook,
}

/// The resize grip at a column's end edge, as the header cell paints it.
#[derive(Clone, Copy)]
struct HeaderEdge {
    /// The grip part's state: its line shows under the pointer and while dragged.
    state: StateSet,
    /// The keyboard resize works on the column.
    keyed: bool,
}

/// A column's remove control as the header cell paints it.
#[derive(Clone, Copy)]
struct RemoveMark {
    rect: Rect,
    enabled: bool,
}

/// A component the collection hosts in a header cell, shown from the label's paint.
type HeaderField<'a> = Box<dyn FnOnce(&mut PaintUi<'_>) + 'a>;

/// A header cell's label.
#[derive(crate::contract::Component)]
#[component(sample = HeaderText::sample)]
struct HeaderText<'a> {
    #[common]
    common: Common,
    inset: f32,
    /// The room before the label past `inset`, at the reading start edge (`Collection::header_lead`).
    lead: f32,
    /// Whether the column is the sorted one, and if so whether it sorts descending.
    sort: Option<bool>,
    /// The column's resize grip, for a resizable column.
    edge: Option<HeaderEdge>,
    /// Whether the label is its own AccessKit node. The header row's label is not: its `ColumnHeader` sub-node carries
    /// the name.
    node: bool,
    /// An optional icon shown instead of the header text when available.
    header_icon: Option<IconId>,
    /// The column's alignment: an end-aligned column's label and sort mark end at the cell's end, over its cells.
    align: ColumnAlign,
    /// The collection's own component for the cell: the cell shows it in place of a label and a sort mark.
    field: Option<HeaderField<'a>>,
    /// The column's remove control.
    remove: Option<RemoveMark>,
}

impl HeaderText<'static> {
    fn sample() -> Self {
        HeaderText { node: true, ..HeaderText::new(Label::from("Name"), 0.0, Some(false)) }
    }
}

impl HeaderText<'_> {
    fn new(text: Label, inset: f32, sort: Option<bool>) -> Self {
        HeaderText {
            common: Common::new(),
            inset,
            lead: 0.0,
            sort,
            edge: None,
            node: false,
            header_icon: None,
            align: ColumnAlign::Start,
            field: None,
            remove: None,
        }
        .label(text)
    }

    /// The label on one line, cut with an ellipsis when its column is narrower than the text.
    fn run<'t>(&self, text: &'t str) -> TextRun<'t> {
        TextRun::new(text).role(HEADER_ROLE).elide()
    }

    /// The remove control's mark, dimmed while the control is disabled.
    fn paint_remove(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(mark) = self.remove else { return };
        let draw = ui.draw();
        let draw = if mark.enabled { draw } else { draw.data(DataMode::Inactive) };
        let side = cx.style.mark.min(mark.rect.width()).min(mark.rect.height());
        let icon = IconSpec::svg(IconId::new("close")).color(cx.resolve(&cx.style.sorted));
        draw.icon(Rect::from_center_size(mark.rect.center(), Vec2::splat(side)), &icon);
    }

    /// The line of the column's end edge, inside the cell `rect`: the grip's line under the pointer and while dragged,
    /// the focus line while the keyboard resizes the column.
    fn paint_edge(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, rtl: bool) {
        let Some(edge) = self.edge else { return };
        let look = &cx.style.edge;
        let (color, width) =
            if edge.keyed { (look.focus, look.focus_width) } else { (edge.state.resolve(&look.edge), edge.state.resolve(&look.width)) };
        if color.egui().a() == 0 {
            return;
        }
        let rect = cx.rect;
        let x = if rtl { rect.left() + width / 2.0 } else { rect.right() - width / 2.0 };
        let ends = vec![Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())];
        ui.draw().stroke(&PaintShape::Path(ends), DataWidth::points(width), color);
    }
}

impl Component for HeaderText<'_> {
    const ROLE: Role = Role::LABEL;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = HeaderTextStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: HeaderTextStyleKey) -> HeaderTextStyle {
        let text = &cx.tokens.color.text;
        let off = cx.color(text.disabled);
        let ink = |rest: StyleColor| Stateful::new(rest).off(States::new(rest, rest, rest, off));
        HeaderTextStyle {
            metrics: Metrics::new(),
            mark: cx.tokens.size.icon.sm,
            gap: cx.tokens.space.gap.stack,
            ink: ink(cx.color(text.muted)),
            sorted: ink(cx.color(text.normal)),
            edge: resize_line_look(cx.tokens),
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn access(&self, access: &mut crate::contract::Access, _: &Cx<'_, Self>) {
        if !self.node {
            access.role(Role::None);
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let line = cx.layout(&self.run(cx.resolved.label)).size();
        let tokens = cx.env.shared_tokens();
        let width = self.header_icon.as_ref().filter(|icon| draws_icon(&tokens, icon)).map_or(line.x, |_| cx.style.mark);
        let mark = if self.sort.is_some() { cx.style.mark + cx.style.gap } else { 0.0 };
        Vec2::new(self.lead + width + mark + 2.0 * self.inset, line.y)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rtl = cx.core.env.direction().is_rtl();
        if let Some(field) = self.field.take() {
            self.paint_remove(ui, cx);
            self.paint_edge(ui, cx, rtl);
            field(ui);
            return;
        }
        let padded = Flow::new(cx.rect, rtl).inset(Insets::horizontal(self.inset));
        let lead = self.lead.min(padded.width());
        let inner = Flow::new(Flow::new(padded, rtl).span(lead, padded.width() - lead), rtl);
        let ink = cx.resolve(if self.sort.is_some() { &cx.style.sorted } else { &cx.style.ink });
        let run = self.run(cx.core.resolved.label).color(ink);
        let tokens = cx.core.env.shared_tokens();
        let header_icon = self.header_icon.as_ref().filter(|icon| draws_icon(&tokens, icon));
        // The mark follows the label's end; a label too long for the cell is cut to leave the mark its room. An
        // end-aligned column puts the two at the cell's end.
        let own = ui.with_style(cx.core.resolved.variant, |scx| scx.tokens.size.icon.sm);
        let mark = self.sort.map(|descending| (descending, held(cx.style.mark, own, cx.rect.height()), cx.style.gap));
        // The remove control sits at the cell's end: the label and the mark keep clear of it.
        let width = inner.rect().width() - self.remove.map_or(0.0, |remove| remove.rect.width());
        let room = (width - mark.map_or(0.0, |(_, side, gap)| side + gap)).max(0.0);
        let label = if header_icon.is_some() { cx.style.mark.min(room) } else { ui.draw().layout(&run, room).size().x.min(room) };
        let lead = if self.align == ColumnAlign::End { room - label } else { 0.0 };
        let (text, rest) = Flow::new(inner.span(lead, width - lead), rtl).take_start(label);
        if let Some(icon) = header_icon {
            ui.draw().icon(text, &IconSpec::svg(icon.clone()).color(ink));
        } else {
            ui.draw().text(text, &run);
        }
        if let Some((descending, side, gap)) = mark {
            let slot = Flow::new(rest.span(gap, side), rtl);
            let id = IconId::new(if descending { "arrow_down" } else { "arrow_up" });
            ui.draw().icon(slot.align(Vec2::splat(side), Align::Min, Align::Center), &IconSpec::svg(id).color(ink));
        }
        self.paint_remove(ui, cx);
        self.paint_edge(ui, cx, rtl);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.core.response.clone()
    }
}
