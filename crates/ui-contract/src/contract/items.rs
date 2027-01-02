//! The item step (17.3): the collection's side of steps 4 to 17 and its content sub-steps I1 to I5.

pub(super) mod rows;

use super::collection::{CollectionEvent, ColumnLayout, LeadSource, ShownRow};
use super::{Collection, ItemFn};
use crate::runtime::egui::areas;
use crate::runtime::memory::Resting;
use craft_behavior::{Axis, CellAt, GestureId, Insets, ItemSource, ScrollPos, TypeAhead};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

/// Runs `body` with the item facts of the item at `at` of a set installed and the id that position gives the item, so
/// measuring and showing an item see one id and one environment.
fn with_item_facts<R>(ui: &mut Ui, at: crate::runtime::access::SetPosition, body: impl FnOnce(&mut Ui, egui::Id) -> R) -> R {
    use crate::runtime::env::{Env, ItemFacts};
    // The id comes from the position so two items of one set never share one, and an item keeps its id while its
    // position holds.
    let id = ui.scope_id().with(("shown item", at.index));
    let facts = ItemFacts {
        item: id,
        flags: crate::style::Flags::empty(),
        position: at,
        columns: Vec::new(),
        column_row: None,
        toggles: Vec::new(),
        toggle_keys: Vec::new(),
        closed_toggles: Vec::new(),
        aligns: Vec::new(),
        pressed: None,
        menu_open: false,
        view: egui::Rect::EVERYTHING,
    };
    let env = Env::of(ui).derive_local(|scoped| {
        scoped.item_facts = Some(Arc::new(facts));
        scoped.sweep_group = None;
    });
    let installed = Env::install_for(ui, env);
    let shown = body(ui, id);
    Env::restore(ui.ctx(), installed);
    shown
}

/// Measures `item` as the item at `at` of a set, under the id and the item facts [`show_item`] shows it with.
///
/// The item is measured as it is. One built for this call goes to [`measure_built_item`], which runs an app's
/// `Change`s on it, as showing it does. One its owner shows afterwards takes them from
/// [`Props::with_changes`](super::Props::with_changes) before it is measured. An item that took neither is measured
/// without the changes it is shown with, and a debug build stops there; where no scope changes its type nothing differs.
pub fn measure_item<C>(ui: &mut Ui, item: &mut C, at: crate::runtime::access::SetPosition, proposal: craft_behavior::Proposal) -> Vec2
where
    C: super::Component + super::Props + super::Show,
{
    with_item_facts(ui, at, |ui, id| super::run::measure_under(item, ui, Some(id), proposal, None))
}

/// [`measure_item`] for an item built for this call: it is measured with the changes the app makes to it (`Change`), as
/// [`show_item`] shows it.
pub fn measure_built_item<C>(ui: &mut Ui, item: C, at: crate::runtime::access::SetPosition, proposal: craft_behavior::Proposal) -> Vec2
where
    C: super::Component + super::Props + super::Show,
{
    let mut item = super::Props::with_changes(item, ui);
    measure_item(ui, &mut item, at, proposal)
}

/// Shows `item` in `rect` as the item at `at` of a set, with the item facts a collection installs.
pub fn show_item<C>(ui: &mut Ui, rect: Rect, item: C, at: crate::runtime::access::SetPosition) -> C::Output
where
    C: super::Component + super::Props + super::Show,
{
    with_item_facts(ui, at, |ui, id| super::Props::id(item, id).show_at(ui, rect))
}

/// Shows `item` in the flow of `ui` as the item at `at` of a set, taking the room the flow gives it.
pub fn show_item_in_flow<C>(ui: &mut Ui, item: C, at: crate::runtime::access::SetPosition) -> C::Output
where
    C: super::Component + super::Props + super::Show,
{
    with_item_facts(ui, at, |ui, id| super::Props::id(item, id).show(ui))
}

mod drag;
mod edge;
pub(super) mod empty_text;
pub(crate) mod header;
mod marquee;
mod request;

pub use drag::{SweepApply, SweepStep};
pub use empty_text::EmptyTextStyle;
pub(crate) use header::HeaderFacts;
pub use header::{ColumnCommands, HeaderTextStyle};
#[doc(hidden)]
pub use header::{RowToggle, put_toggle_names};
pub use press::item_part_open;
pub use request::{cancel_rename, commit_rename, rename_pending, request_rename};
#[doc(hidden)]
pub use request::{lead_position, lead_slack};

use drag::Drags;
use header::Header;

mod access;
mod geometry;
mod hooks;
mod keys;
mod lead;
mod measure;
mod members;
#[doc(hidden)]
pub use members::count_item_press;
pub use members::{item_node, item_node_in};
mod output;
mod press;
mod rename;
mod retained;
mod reveal;

/// The rows the item step builds in a pass and where it puts them: what `PartsCx::rect_of`, `offset` and `rows_view`
/// read.
pub(super) struct Rows<K> {
    pub(super) rects: Vec<(K, Rect)>,
    pub(super) offset: ScrollPos,
    /// The rows' rect less the scroll bar's track while the bar shows.
    pub(super) view: Rect,
}

const SCROLL_X: craft_behavior::PartKey = craft_behavior::PartKey::new("items_scroll_x");
const SCROLL: craft_behavior::PartKey = craft_behavior::PartKey::new("items_scroll");
const SECTION: craft_behavior::PartKey = craft_behavior::PartKey::new("section");
/// The band of the line between two rows that an edge press takes (`Collection::edge_press`).
const EDGE: craft_behavior::PartKey = craft_behavior::PartKey::new("items_edge");
/// The sub-node of a toggle cell of an item row; the index is the hash of the row's item hash (`members::item_hash`)
/// and the column.
const TOGGLE_CELL: craft_behavior::PartKey = craft_behavior::PartKey::new("toggle_cell");
/// The hover-only part over an item row's rect; the index is the row's item hash. The parts under the pointer
/// (`pointer::parts_under`) name the row it is over, under the row's own shapes, so a memoized view around the
/// collection replays while the pointer moves within one row.
const ROW: craft_behavior::PartKey = craft_behavior::PartKey::new("items_row");
/// The part an item row's own access node stands for in the collection: AccessKit requests on the row's node reach
/// the collection under this part, the index being the row's item hash.
pub(crate) use crate::runtime::keys::ITEM_NODE;

/// The part of a collection that stands for the section row `key` (`ItemSource::section_stop`): the item step builds
/// no row for it, so the access node that AccessKit focus goes to while the section holds the lead, and the pointer
/// part over it, are this part of the collection. A component that senses and reports its own section headers
/// declares them as this part, so the lead, the pointer and the access tree treat them as the collection's section
/// rows. One that only paints them paints each as the face of a sense-less part of its own over `PartsCx::rect_of`,
/// and the collection keeps their press, keys and node.
pub fn section_part<K: std::hash::Hash>(key: &K) -> craft_behavior::PartRef {
    SECTION.at(key_hash(key))
}

#[derive(Clone, Default)]
struct Scrolled {
    y: f64,
    x: f64,
    /// The same position named by content: the offset follows it while the heights of rows before its row change.
    anchor: Option<crate::runtime::lazy::Anchor>,
}

/// Whether an end-anchored collection's offset was left short of its end, so it no longer follows the end, whether
/// the framework or the app holds the offset; and the offset of the end at the last pass, where a bound distance from
/// the end (`ContentAlign::End`) stands until the pass knows its view.
#[derive(Clone, Default)]
struct LeftEnd {
    left: bool,
    end: Option<f64>,
}

#[derive(Clone)]
struct Lead<K> {
    key: Option<K>,
    at: usize,
    /// A sheet's lead cell column.
    column: usize,
    /// Where the active cell of a sheet's selection was when the lead last went with it; `None` while the sheet does not
    /// show its row.
    active: Option<CellAt<K>>,
    /// The `CollectionProps.rows_stamp` of the pass that last set the lead.
    stamp: Option<u64>,
    /// The lead `CollectionEvent::Rested` was reported for: one report per lead change.
    rested: Option<K>,
    /// A key placed the lead on `key`.
    keyed: bool,
}

impl<K> Default for Lead<K> {
    fn default() -> Self {
        Lead { key: None, at: 0, column: 0, active: None, stamp: None, rested: None, keyed: false }
    }
}

impl<K: PartialEq> Lead<K> {
    /// Moves the lead to the item `key` at position `at`. No key placed a lead that so comes to another item.
    fn move_to(&mut self, key: K, at: usize) {
        self.keyed &= self.key.as_ref() == Some(&key);
        self.key = Some(key);
        self.at = at;
    }
}

#[derive(Clone)]
struct Renaming<K> {
    key: Option<K>,
    draft: String,
    /// The item's text when the editor opened, even if its displayed text changes during the edit.
    original: Option<String>,
    gesture: GestureId,
    focused: bool,
    /// The field has held the focus: losing it afterwards ends the rename.
    held: bool,
    /// The field opened with a draft the collection proposed that differs from the row's text.
    proposed: bool,
    /// The collection's label, which a rename's begin event carries.
    label: Arc<str>,
    /// The rename goes on after a Shift+Enter commit and its name has not changed since: its begin event is not reported.
    unbegun: bool,
    /// Whether the rename began from the keyboard, or with the focus ring showing (`focus::request_rings`): with
    /// `Some(false)` its end leaves the ring hidden, whatever was typed in the field. With no `key` it is the answer of
    /// the rename that ended, for the one that continues it. A start that replaces an open rename continues it too: the
    /// keys typed in the open field would otherwise count as a start from the keyboard. `Some(true)` does not turn the
    /// ring on: a press in the field hides it, as a press anywhere does, and it stays hidden at the end.
    ring: Option<bool>,
}

impl<K> Default for Renaming<K> {
    fn default() -> Self {
        Renaming {
            key: None,
            draft: String::new(),
            original: None,
            gesture: GestureId::default(),
            focused: false,
            held: false,
            proposed: false,
            label: Arc::default(),
            unbegun: false,
            ring: None,
        }
    }
}

impl<K> Renaming<K> {
    /// Closes the rename field. `ring` stays until the end of the pass, or until a rename asked for in it begins.
    fn close(&mut self) {
        *self = Renaming { ring: self.ring, ..Renaming::default() };
    }
}

#[derive(Clone, Default)]
struct Typing(TypeAhead);

impl Resting for Scrolled {
    fn at_rest(&self) -> bool {
        self.x == 0.0 && self.y == 0.0 && self.anchor.is_none()
    }
}

impl Resting for LeftEnd {
    fn at_rest(&self) -> bool {
        !self.left && self.end.is_none()
    }
}

impl<K> Resting for Lead<K> {
    fn at_rest(&self) -> bool {
        // Every field is named, here and below, so a new one has to say when it is at rest.
        let Lead { key, at, column, active, stamp, rested, keyed } = self;
        key.is_none() && *at == 0 && *column == 0 && active.is_none() && stamp.is_none() && rested.is_none() && !*keyed
    }
}

impl<K> Resting for Renaming<K> {
    fn at_rest(&self) -> bool {
        let Renaming { key, draft, original, gesture, focused, held, proposed, label, unbegun, ring } = self;
        key.is_none()
            && draft.is_empty()
            && original.is_none()
            && *gesture == GestureId::default()
            && !(*focused || *held || *proposed || *unbegun)
            && label.is_empty()
            && ring.is_none()
    }
}

impl<S: Default + PartialEq> Resting for Held<S> {
    fn at_rest(&self) -> bool {
        self.0 == S::default()
    }
}

impl Resting for craft_behavior::MiddleScroll {
    fn at_rest(&self) -> bool {
        *self == Self::default()
    }
}

/// The full-width item layout of the last pass, kept in the collection's shown memory: the next pass reuses its room.
#[derive(Clone)]
struct LastLayout<L>(Option<Arc<L>>);

impl<L> Default for LastLayout<L> {
    fn default() -> Self {
        LastLayout(None)
    }
}

#[derive(Clone)]
struct Held<S>(S);

impl<S: Default> Default for Held<S> {
    fn default() -> Self {
        Held(S::default())
    }
}

/// The rows for this pass. A filtered source holds the view and the caller's source. When the view supplies no
/// position, an indexed auto-row source looks up the key directly. Other sources build a map from keys to their
/// first positions on the first lookup.
enum Source<'s, K> {
    Given(&'s dyn ItemSource<K>),
    Filtered { given: &'s dyn ItemSource<K>, view: Box<dyn ItemSource<K> + 's>, positions: OnceCell<HashMap<K, usize>> },
}

impl<K: Clone + Eq + Hash> Source<'_, K> {
    /// A hash of the view's caller positions in row order, or `None` for an unfiltered source.
    /// Skips section stops because they build no items.
    fn caller_positions_hash(&self) -> Option<u64> {
        let Source::Filtered { view, .. } = self else {
            return None;
        };
        let mut hash = DefaultHasher::new();
        for at in 0..view.len() {
            if !view.section_stop(at) {
                self.caller_at(at, None).hash(&mut hash);
            }
        }
        Some(hash.finish())
    }

    /// The position `ItemCx::at` reads. Uses `given_at` when supplied. Otherwise, it looks up the key with
    /// `index_of` on an indexed auto-row source or with the position map on other sources. Reads the view's key
    /// if the lookup needs it and `key` is absent. Falls back to the view index when the key is missing.
    fn caller_at(&self, at: usize, key: Option<&K>) -> usize {
        match self {
            Source::Given(_) => at,
            Source::Filtered { given, view, positions } => view.given_at(at).unwrap_or_else(|| {
                let index_of = |key: &K| {
                    if given.indexed_auto_rows() {
                        return given.index_of(key);
                    }
                    let positions = positions.get_or_init(|| {
                        let len = given.len();
                        let mut positions = HashMap::with_capacity(len);
                        for at in 0..len {
                            positions.entry(given.key(at)).or_insert(at);
                        }
                        positions
                    });
                    positions.get(key).copied()
                };
                key.map_or_else(|| index_of(&view.key(at)), index_of).unwrap_or(at)
            }),
        }
    }
}

impl<'s, K> std::ops::Deref for Source<'s, K> {
    type Target = dyn ItemSource<K> + 's;

    fn deref(&self) -> &(dyn ItemSource<K> + 's) {
        match self {
            Source::Given(given) => *given,
            Source::Filtered { view, .. } => &**view,
        }
    }
}

pub(super) struct ItemsHooks<'s, 'r, C: Collection> {
    /// The rows of the pass: the read step applies the collection's filter once (`Collection::filtered`).
    source: Source<'s, C::Key>,
    item: &'s mut ItemFn<'r, C>,
    /// The collection's axis keeps its left-to-right order (`Props::ltr_axis`), read before step 1 takes its `Common`.
    ltr_axis: bool,
    layout: Option<Arc<C::ItemLayout>>,
    /// The full-width rows, kept while `layout` holds the rows beside the scroll bar.
    across: Option<Arc<C::ItemLayout>>,
    /// The layout's column count this pass, which a row pick's whole-row cells span.
    columns: u32,
    /// The layout of the last pass, which `Collection::item_layout_in_room` may reuse.
    previous: Option<Arc<C::ItemLayout>>,
    content: Vec2,
    room: Vec2,
    /// One level of a sub-row's indent (`Collection::sub_row_indent`).
    indent_step: f32,
    /// The axes (x, y) the collection takes from its content under a body sized from its content: the height in every
    /// run, the width in every run except the real run of a collection held in a content-sized column, which shows
    /// across the width the column settles on.
    from_content: (bool, bool),
    /// The largest row and the rows side by side as this run measured them, for a probe, which reads no record
    /// (`ItemsHooks::largest`).
    rows_measured: Option<(Vec2, super::collection::Line)>,
    scrolls: bool,
    /// The collection senses the wheel itself (a tab strip stepping its tabs): the wheel is its own, not the rows'
    /// scroll.
    own_wheel: bool,
    /// The collection is in the body of a view (a canvas): the view takes the wheel over it.
    in_view: bool,
    /// The collection shows at most `max_rows` rows: its height is bounded by its rows, whatever its sizing.
    capped: bool,
    /// The room the style's padding takes around the header and rows, less what the collection counts itself
    /// (`Collection::padding_in_layout`). `inner_room` takes it off, and step 5 adds the style's padding back.
    style_pad: Insets,
    /// The least height of a collection that fills along its rows: its header and `min_rows` rows, with its padding.
    least_height: f32,
    /// The distance one wheel notch scrolls the rows, from `CollectionProps::notch`.
    notch: craft_behavior::WheelNotch,
    /// The axis the rows overflow along.
    overflow: Axis,
    selection: C::Selection,
    /// The selection as step 4 read it, which the rows were measured with.
    selection_at_read: C::Selection,
    /// The selection that the component's own keys wrote to the bind after the read. `None` while they wrote none.
    own_selection: Option<C::Selection>,
    /// Whether the collection selects cells, as step 4 read it. One that selects rows can hold them in a selection of
    /// cells too.
    sheet: bool,
    events: Vec<CollectionEvent<C::Key, C::ItemEvent>>,
    /// The click count of the press behind this pass's pointer activation, 0 when no pointer activated.
    activation_clicks: u8,
    /// The row a primary press went down on this pass, and the press.
    row_press: Option<(C::Key, craft_behavior::PressStart)>,
    /// The press whose release picked a row this pass.
    row_pick: Option<craft_behavior::PressStart>,
    /// The row the activation key activated this pass, which reads it as `RowState::activated_by_key`.
    keyed_activation: Option<C::Key>,
    visible: Range<usize>,
    /// The rows built this pass with their rects, for `collection_response`.
    shown: Vec<ShownRow<C::Key>>,
    /// The row under the pointer this pass, for `collection_response`.
    hovered: Option<C::Key>,
    offset: f64,
    offset_at_read: f64,
    offset_x: f64,
    offset_x_at_read: f64,
    /// The empty room before the first row, inside the scroll range (`CollectionProps::lead_room`): the rows' offset
    /// runs from minus it.
    lead_room: f32,
    /// The ends of the scroll bar's thumb zoom the rows, so the bar always shows (`CollectionProps::bar_zooms`).
    bar_zooms: bool,
    /// The scroll bar has a gutter of its own, which cuts the rows (`CollectionProps::docked_bar`).
    docked_bar: bool,
    /// The columns have widths of their own, as a sheet's do, and do not share the view's width (`take_extent`).
    own_columns: bool,
    /// Lane included in the measured height before the parent assigns a width.
    measured_bar: f32,
    /// Height reserved below the rows when table columns overflow.
    horizontal_bar: f32,
    /// The scroll bars and edge marks, from step 2 (`ShapeHooks::shared_looks`).
    scroll_look: Option<std::sync::Arc<crate::style::ScrollStyle>>,
    /// The offset follows the end of the rows while they change (`CollectionProps::scroll_anchor`).
    end_anchor: bool,
    /// Rows shorter than the view sit against its end (`CollectionProps::content_align`).
    end_align: bool,
    /// The bound scroll of rows aligned to their end, as the distance from the end: `Some` from the read step until
    /// `geometry` places it as an offset in the view it then knows (`place_from_end`).
    from_end: Option<f64>,
    /// The distance from the end the binding held at the read step; `None` for an offset from the start.
    from_end_at_read: Option<f64>,
    /// The offset sits at the end this pass: the collection is end-anchored and the user did not leave the end.
    follows_end: bool,
    /// The scroll position named by content, kept with an offset the framework holds (`Scrolled`).
    anchor: Option<crate::runtime::lazy::Anchor>,
    anchor_at_read: Option<crate::runtime::lazy::Anchor>,
    /// The bound column layout as the read step found it; `None` while the header keeps its own memory.
    column_layout_at_read: Option<ColumnLayout>,
    lead: Lead<C::Key>,
    /// The lead row and the renaming row as step 4 read them: a row's measure at step 5 reads them
    /// (`known_row`).
    lead_at_read: Option<C::Key>,
    renaming_at_read: Option<C::Key>,
    renaming: Renaming<C::Key>,
    ended_rename: bool,
    /// How many events the pass held once the lead followed its source: a `LeadMoved` after them is the user's move, not
    /// the lead settling on the rows the host changed.
    user_events_from: usize,
    /// The rename that ended was left by Tab from row `.0`, forward when `.1`: the rename continues on the next shown
    /// renamable row once the rows are drawn.
    tab_rename: Option<(usize, bool)>,
    /// The editor of the rename that ended still held focus, so focus goes back to the collection.
    refocus: bool,
    /// The mapping between the screen and the rows when `ContainerProps.transform` zooms them.
    xf: Option<areas::LayerMap>,
    header: Header,
    drags: Drags<C::Key>,
    /// What a key move brought to the lead in a collection without its own scroll: the page's scroll owner shows it.
    /// With it, when that was asked.
    page_reveal: Option<(Spot, crate::runtime::moment::Moment)>,
    /// When what this pass's input asks of the rows was asked (`input_moment`).
    input_at: crate::runtime::moment::Moment,
    /// What this pass scrolls into view, placed before the rows are built (`place_reveal`).
    revealing: Option<Revealing>,
    /// What was brought into the collection's own view this pass, and when that was asked: once placed, its visible piece
    /// goes to the scroll owner around the collection (`content`), as a scroll body passes a reveal on.
    reveal_around: Option<(Spot, crate::runtime::moment::Moment)>,
    /// The row the collection's own press is held on this pass, and where on it.
    pressed: Option<(usize, crate::contract::collection::RowPressed)>,
    /// The rows above and below the edge-press band declared this pass.
    edge: Option<(C::Key, C::Key)>,
    /// The item rows that declare their `ROW` part this pass: the hash of the row's key, the row and its rect in the
    /// rows' view.
    row_parts: Vec<(u64, usize, Rect)>,
}

/// What a pass scrolls into the collection's own view (`ItemsHooks::place_reveal`).
#[derive(Clone, Copy, Debug)]
enum Revealing {
    /// A row, a column or a cell.
    Spot(Spot),
    /// A span of the body below the rows (`Collection::show_tail_body`) that a control in it asked to show.
    Tail(TailSpan),
}

/// What a reveal brings into view: the row at one position, the column of a sheet at another, or with both the cell
/// where they meet. The way that has no position does not scroll.
#[derive(Clone, Copy, Debug)]
struct Spot {
    row: Option<usize>,
    column: Option<usize>,
}

impl Spot {
    const fn row(at: usize) -> Self {
        Spot { row: Some(at), column: None }
    }

    const fn cell(at: usize, column: usize) -> Self {
        Spot { row: Some(at), column: Some(column) }
    }

    /// This spot, with the row or the column of `other` where it has none.
    fn or(self, other: Self) -> Self {
        Spot { row: self.row.or(other.row), column: self.column.or(other.column) }
    }
}

/// A span of the body below the rows, its top and bottom down from the body's top, and when a control in the body asked
/// to show it.
#[derive(Clone, Copy, Debug)]
struct TailSpan {
    top: f32,
    bottom: f32,
    asked: crate::runtime::moment::Moment,
}

/// The primary-ness, click counts, position in the layout's coordinates and scroll offset of a press on a row.
#[derive(Clone, Copy)]
struct RowPress {
    primary: bool,
    /// The press's place in the run of clicks, whatever the earlier ones went down on.
    clicks: u32,
    /// How many presses in a row went down on this row, this one included: 2 for the second press of a double click on
    /// it, 1 after a click on something else.
    on_row: u32,
    origin: Pos2,
    offset: ScrollPos,
    /// The press in the rows' layer space, where the items report their labels.
    layer: Pos2,
}

/// Where the rows sit in the collection's pass: the rows rect, the scroll offset and the reading direction.
#[derive(Clone, Copy)]
struct Placement {
    rect: Rect,
    offset: ScrollPos,
    rtl: bool,
}

impl<'s, 'r, C: Collection> ItemsHooks<'s, 'r, C> {
    pub(super) fn new(source: &'s dyn ItemSource<C::Key>, item: &'s mut ItemFn<'r, C>, ltr_axis: bool) -> Self {
        ItemsHooks {
            source: Source::Given(source),
            item,
            ltr_axis,
            layout: None,
            across: None,
            columns: 0,
            previous: None,
            content: Vec2::ZERO,
            room: Vec2::ZERO,
            indent_step: 0.0,
            from_content: (false, false),
            rows_measured: None,
            scrolls: true,
            own_wheel: false,
            in_view: false,
            capped: false,
            style_pad: Insets::default(),
            least_height: 0.0,
            notch: craft_behavior::WheelNotch::DEFAULT,
            overflow: Axis::Y,
            selection: C::Selection::default(),
            selection_at_read: C::Selection::default(),
            own_selection: None,
            sheet: false,
            events: Vec::new(),
            activation_clicks: 0,
            row_press: None,
            row_pick: None,
            keyed_activation: None,
            visible: 0..0,
            shown: Vec::new(),
            hovered: None,
            offset: 0.0,
            offset_at_read: 0.0,
            offset_x: 0.0,
            offset_x_at_read: 0.0,
            lead_room: 0.0,
            bar_zooms: false,
            docked_bar: false,
            own_columns: false,
            measured_bar: 0.0,
            horizontal_bar: 0.0,
            scroll_look: None,
            end_anchor: false,
            end_align: false,
            from_end: None,
            from_end_at_read: None,
            follows_end: false,
            anchor: None,
            anchor_at_read: None,
            column_layout_at_read: None,
            lead: Lead::default(),
            renaming: Renaming::default(),
            ended_rename: false,
            user_events_from: 0,
            tab_rename: None,
            refocus: false,
            xf: None,
            header: Header::default(),
            drags: Drags::default(),
            page_reveal: None,
            input_at: crate::runtime::moment::Moment::default(),
            revealing: None,
            reveal_around: None,
            lead_at_read: None,
            renaming_at_read: None,
            pressed: None,
            edge: None,
            row_parts: Vec::new(),
        }
    }
}

fn key_hash<K: Hash>(key: &K) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

// `StyleCx::face` sits here, with the measuring it calls, not in `style`: `style` is below `contract`.
impl crate::style::StyleCx<'_> {
    /// The size `face` has, measured from the `Ui` the collection hook fills this context from, so a collection's
    /// `item_layout` measures a button's label and icon in the pass it lays out in. Zero in a context no collection
    /// filled, which has nothing to measure in.
    pub fn face<S: crate::contract::Show>(&self, face: S) -> egui::Vec2 {
        let Some(ui) = self.measuring else { return egui::Vec2::ZERO };
        let mut face = crate::contract::Props::with_changes(face, ui);
        crate::contract::measure_under(&mut face, ui, None, craft_behavior::Proposal::Ideal, None)
    }
}
