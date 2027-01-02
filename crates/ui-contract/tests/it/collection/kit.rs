//! Collections for the trials, written with the derives and nothing else of the library.

use craft_behavior::{DisplayOrder, ItemSource, NavMove, ScrollPos, Selection, SpanLayout};
use craft_ui::contract::{
    Bind, BindMut, Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, DropKind, Focus as _, ItemOutput,
    ListDrag, Outcome, Role, SelectMode,
};
use craft_ui::style::StyleCx;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Rect, Response, Ui, Vec2};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};

/// Row height of every list of the trials.
pub const ROW_H: f32 = 20.0;

#[non_exhaustive]
/// Words in display order; rows with children and their open state come from the tree fields.
pub struct Words {
    pub words: Vec<&'static str>,
    /// `(depth, has children)` per row; empty for a flat list.
    pub tree: Vec<(usize, bool)>,
    pub open: RefCell<Vec<bool>>,
    /// Rows that are section stops: they hold the lead and report presses, and are never selected.
    pub sections: Vec<usize>,
}

impl Words {
    pub fn flat(words: &[&'static str]) -> Self {
        Words { words: words.to_vec(), tree: Vec::new(), open: RefCell::new(Vec::new()), sections: Vec::new() }
    }
}

impl DisplayOrder<usize> for Words {
    fn len(&self) -> usize {
        self.words.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.words.len()).then_some(*key)
    }

    fn depth(&self, at: usize) -> usize {
        self.tree.get(at).map_or(0, |row| row.0)
    }

    fn has_children(&self, at: usize) -> bool {
        self.tree.get(at).is_some_and(|row| row.1)
    }

    fn open(&self, at: usize) -> bool {
        self.open.borrow().get(at).copied().unwrap_or(false)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.words[at]))
    }

    fn is_section(&self, at: usize) -> bool {
        self.sections.contains(&at)
    }

    fn section_stop(&self, at: usize) -> bool {
        self.sections.contains(&at)
    }

    fn section_stops_before(&self, at: usize) -> usize {
        self.sections.iter().filter(|&&section| section < at).count()
    }
}

impl ItemSource<usize> for Words {}

/// `n` rows with no text.
#[non_exhaustive]
pub struct Count(pub usize);

impl DisplayOrder<usize> for Count {
    fn len(&self) -> usize {
        self.0
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0).then_some(*key)
    }
}

impl ItemSource<usize> for Count {}

/// Rows of which some are disabled and some are section headers.
#[non_exhaustive]
pub struct Marked {
    /// How many rows there are.
    pub len: usize,
    /// The positions of the disabled rows.
    pub disabled: Vec<usize>,
    /// The positions of the section headers.
    pub headers: Vec<usize>,
    /// Whether a move stops on a section header.
    pub stops: bool,
}

impl DisplayOrder<usize> for Marked {
    fn len(&self) -> usize {
        self.len
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.len).then_some(*key)
    }

    fn is_section(&self, at: usize) -> bool {
        self.headers.contains(&at)
    }

    fn section_stop(&self, at: usize) -> bool {
        self.stops && self.headers.contains(&at)
    }

    fn enabled(&self, at: usize) -> bool {
        !self.disabled.contains(&at)
    }
}

impl ItemSource<usize> for Marked {}

/// What an item reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Dismissed {}

/// The output of a row: its response and the item event it raised.
#[non_exhaustive]
pub struct RowOut {
    pub response: Response,
    pub event: Option<Dismissed>,
}

impl Outcome for RowOut {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ItemOutput<Dismissed> for RowOut {
    fn into_event(self) -> Option<Dismissed> {
        self.event
    }
}

/// A row that records its rect.
#[derive(craft_ui::contract::Component)]
pub struct Row {
    #[common]
    common: Common,
    seen: Option<&'static Cell<Rect>>,
    scroll_owner: Option<&'static Cell<Option<Id>>>,
    toggles: Option<fn(&egui::Context, Id, Rect)>,
}

impl Row {
    pub fn new() -> Self {
        Row { common: Common::new(), seen: None, scroll_owner: None, toggles: None }
    }

    /// The row records its rect in `seen` each run.
    pub fn record_rect(mut self, seen: &'static Cell<Rect>) -> Self {
        self.seen = Some(seen);
        self
    }

    pub fn record_scroll_owner(mut self, owner: &'static Cell<Option<Id>>) -> Self {
        self.scroll_owner = Some(owner);
        self
    }

    pub fn record_toggles(mut self, record: fn(&egui::Context, Id, Rect)) -> Self {
        self.toggles = Some(record);
        self
    }
}

impl Component for Row {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: RowStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(10.0, 10.0))
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        if let Some(record) = self.toggles {
            record(cx.ui.ctx(), cx.resolved.id, rect);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(seen) = self.seen {
            seen.set(cx.rect);
        }
        if let Some(owner) = self.scroll_owner {
            owner.set(craft_ui::testing::layout::scroll_owner(&cx.env));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), event: None }
    }
}

/// A list of rows at the control height, or as tall as the source's size hints say, with the collection props and selection the trial gives.
#[derive(craft_ui::contract::Component)]
#[component(collection)]
pub struct List<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    selection: Option<Bind<'a, Selection<usize>>>,
    scroll: Option<Bind<'a, ScrollPos>>,
    tree: bool,
    nested_only: bool,
    sized: bool,
    on_empty: Option<&'a Cell<Rect>>,
    drops: Vec<DropKind<'a, usize>>,
    cursor: Option<&'a RefCell<Vec<NavMove>>>,
}

impl<'a> List<'a> {
    pub fn new(select: SelectMode) -> Self {
        List {
            common: Common::new(),
            props: ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill),
            items: CollectionProps::new().select(select),
            selection: None,
            scroll: None,
            tree: false,
            nested_only: false,
            sized: false,
            on_empty: None,
            drops: Vec::new(),
            cursor: None,
        }
    }

    pub fn docked(mut self) -> Self {
        self.items = self.items.docked_bar(true);
        self
    }

    /// The arrows move a cursor of the list's own (`ItemKeys::Cursor`): its `update` takes each arrow move into `moves`.
    pub fn cursor(mut self, moves: &'a RefCell<Vec<NavMove>>) -> Self {
        self.items = self.items.item_keys(craft_ui::contract::ItemKeys::Cursor);
        self.cursor = Some(moves);
        self
    }

    /// A row drag also carries `map` of it.
    pub fn drag_payload<P: Send + Sync + 'static>(mut self, map: impl Fn(&ListDrag<usize>) -> Option<P> + Send + Sync + 'static) -> Self {
        self.items = self.items.drag_payload(map);
        self
    }

    /// Takes the drops of `kind` from drags that did not start in the list.
    pub fn takes_drop(mut self, kind: DropKind<'a, usize>) -> Self {
        self.drops.push(kind);
        self
    }

    /// A drag of another source selects the unselected row it rests on.
    pub fn select_under_drag(mut self) -> Self {
        self.items = self.items.select_under_drag(true);
        self
    }

    pub fn reorder(mut self) -> Self {
        self.items = self.items.reorder(craft_ui::contract::ReorderRule::new());
        self
    }

    /// Reordering, where a drag with `keys` held copies.
    pub fn reorder_copying(mut self, keys: craft_behavior::CopyKeys) -> Self {
        self.items = self.items.reorder(craft_ui::contract::ReorderRule::new().copy_with(keys));
        self
    }

    /// `seen` takes the rect of the empty state.
    pub fn on_empty(mut self, seen: &'a Cell<Rect>) -> Self {
        self.on_empty = Some(seen);
        self
    }

    /// At least `min` rows tall, at most `max` rows shown; with no most, the natural height.
    pub fn rows(mut self, min: u16, max: Option<u16>) -> Self {
        self.items = self.items.min_rows(min);
        self.items = match max {
            Some(max) => self.items.max_rows(max),
            None => self.items.natural_height(true),
        };
        self
    }

    /// Reset the list's unbound scroll when its containing overlay opens.
    pub fn reset_scroll_on_open(mut self, on: bool) -> Self {
        self.items.reset_scroll_on_open = on;
        self
    }

    /// The end the offset follows, the end of the view short rows sit against, and whether a row's empty room lies
    /// before the first row inside the scroll range.
    pub fn placed(mut self, anchor: craft_ui::contract::ScrollAnchor, align: craft_ui::contract::ContentAlign, lead_room: bool) -> Self {
        self.items = self.items.scroll_anchor(anchor).content_align(align).lead_room(lead_room);
        self
    }

    /// The arrows move the lead only.
    pub fn arrows_move_only(mut self) -> Self {
        self.items = self.items.arrows_select(false);
        self
    }

    /// The arrows wrap at the ends.
    pub fn wrap(mut self) -> Self {
        self.items = self.items.arrows_wrap(true);
        self
    }

    /// What Space does.
    pub fn space(mut self, action: craft_ui::contract::SpaceAction) -> Self {
        self.items = self.items.space(action);
        self
    }

    /// Typed letters move the lead.
    pub fn type_ahead(mut self) -> Self {
        self.items = self.items.type_ahead(true);
        self
    }

    /// Reordering may land inside the groups of a tree.
    pub fn reorder_into_groups(mut self) -> Self {
        self.items = self.items.reorder(craft_ui::contract::ReorderRule::new().into_groups());
        self
    }

    /// Reordering into the groups of a tree, where a drag with Alt held copies.
    pub fn copy_into_groups(mut self) -> Self {
        self.items = self.items.reorder(craft_ui::contract::ReorderRule::new().into_groups().copy_with(craft_behavior::CopyKeys::Alt));
        self
    }

    /// Reordering between the siblings of the grabbed row, where a drag with Alt held copies.
    pub fn copy_among_siblings(mut self) -> Self {
        self.items = self.items.reorder(craft_ui::contract::ReorderRule::new().siblings_only().copy_with(craft_behavior::CopyKeys::Alt));
        self
    }

    /// No dragged row may lie at the top level.
    pub fn nested_only(mut self, on: bool) -> Self {
        self.nested_only = on;
        self
    }

    pub fn selection(mut self, selection: Bind<'a, Selection<usize>>) -> Self {
        self.selection = Some(selection);
        self
    }

    /// The trial holds the scroll.
    pub fn scrolled(mut self, scroll: Bind<'a, ScrollPos>) -> Self {
        self.scroll = Some(scroll);
        self
    }

    /// Deletable and renamable, taking `keys` under the pointer too.
    pub fn hover_keys(mut self, keys: craft_ui::contract::HoverKeys) -> Self {
        self.items = self.items.deletable(true).rename(true).hover_keys(keys);
        self
    }

    /// The host's current item.
    pub fn current(mut self, key: usize) -> Self {
        self.items = self.items.current(Some(key));
        self
    }

    pub fn tree(mut self) -> Self {
        self.tree = true;
        self
    }

    /// Rows take the heights the source's size hints give.
    pub fn sized(mut self) -> Self {
        self.sized = true;
        self
    }
}

impl Component for List<'_> {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Dismissed>;

    fn style(_: &StyleCx<'_>, _: ListStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn scroll(&mut self) -> Option<BindMut<'_, ScrollPos>> {
        self.scroll.as_mut().map(Bind::reborrow)
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(moves) = self.cursor else { return };
        let arrow = |mv: NavMove, _: craft_behavior::MoveMods| matches!(mv, NavMove::Back | NavMove::Forward | NavMove::Up | NavMove::Down);
        while let Some((mv, _)) = cx.intents().take_move_where(arrow) {
            moves.borrow_mut().push(mv);
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for List<'_> {
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Row;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<usize>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        let layout = if self.sized { SpanLayout::sized(source, width, ROW_H) } else { SpanLayout::new(source, width, ROW_H) };
        if self.tree { layout.tree() } else { layout }
    }

    fn top_level_takes(&self, _: &ListDrag<usize>) -> bool {
        !self.nested_only
    }

    fn drops(&self) -> &[DropKind<'_, usize>] {
        &self.drops
    }

    fn empty(&mut self, _ui: &mut Ui, cx: &mut craft_ui::contract::BodyCx<'_>) {
        if let Some(seen) = self.on_empty {
            seen.set(cx.rect);
        }
    }

    fn empty_height(&self, _: f32, _: &Ui, _: &StyleCx<'_>) -> f32 {
        ROW_H
    }
}
