//! `FreeBin`: a collection of `Tile`s at positions the host stores, with the flow of unplaced cards, moves of the
//! selection together with its stacks, the marquee, spatial arrow keys and drops of foreign drags.
//!
//! The item step does the pointer and key work of a free layout: selection, the lead, arrows over the cards, Home and
//! End, the marquee, the move gesture, rename, delete and the context menu. `FreeBin` adds the placement and turns the
//! move gesture into the cards' new positions.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use craft_behavior::{GesturePhase, ItemSource, Metrics, PressPhase, Selection};
use craft_ui::contract::{
    Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, DragPayload, DropAt,
    DropKind, DropMark, DropPlace, DropTarget, EditResponse, ListDrag, NoValue, OsFiles, Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Role,
    RowState, SelectMode, Show as _, Sizing,
};
use craft_ui::primitives::textures::TextureKey;
use craft_ui::primitives::{GridInk, GridLines};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, DataColor, StyleCx};
use craft_ui::tile_grid::{Around, CaptionPlace, Tile, TilePartEvent};
use egui::{Id, Pos2, Rect, Response, Ui, Vec2, pos2, vec2};

/// The units of the positions a [`FreeBin`]'s host stores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FreePlacement {
    /// Positions are view points.
    #[default]
    View,
    /// Positions are canvas units at zoom 1: a card shows at `pos × zoom`, and moves are reported as `by / zoom`.
    Canvas,
}

/// A card in the free bin, where the host stores it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FreeformCard<K> {
    /// The item or bin.
    pub key: K,
    /// Its top-left corner from the reading start edge, in view points or canvas units according to the placement.
    pub pos: Vec2,
    /// The stack it belongs to: the cards of one stack move together.
    pub stack: Option<u32>,
}

impl<K> FreeformCard<K> {
    /// A card for `key` at `pos`, in no stack.
    pub fn new(key: K, pos: Vec2) -> Self {
        FreeformCard { key, pos, stack: None }
    }

    /// The card in the stack `stack`.
    #[must_use]
    pub fn in_stack(mut self, stack: u32) -> Self {
        self.stack = Some(stack);
        self
    }
}

/// The cards a drag is carrying and how far, while the pointer holds them. The output gives it each pass; the host
/// hands it back with `FreeBin::moving` so the cards show where the drag has them, and stops when the output gives
/// none.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FreeBinMove<K> {
    /// The cards that move: the selection and the stacks of its cards.
    pub keys: Vec<K>,
    /// How far they have moved from the host's positions, in points from the reading start edge.
    pub by: Vec2,
}

/// Where a card sits before any drag: its place in the host's list or in the flow.
#[derive(Clone, Debug)]
struct Slot<K> {
    key: K,
    pos: Vec2,
    stack: Option<u32>,
}

/// The test for whether a card takes a drop.
type Takes<'a, K> = Rc<dyn Fn(&K) -> bool + 'a>;

/// The sizes of a card and the space between cards.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FreeBinStyle {
    /// Padding and the least size; the cards' own `gap` spaces them.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The picture side of a card at zoom 1: the card thumbnail.
    #[style(closed = "the cards are laid out from the same tokens before the bin resolves its style; a `TokenAdjust` changes both")]
    thumb: f32,
    /// What a tile adds around its picture.
    #[style(closed = "the cards are laid out from the same tokens before the bin resolves its style; a `TokenAdjust` changes both")]
    around: Around,
    /// The space between flowed cards and from the view's edges.
    #[style(closed = "the cards are laid out from the same tokens before the bin resolves its style; a `TokenAdjust` changes both")]
    gap: f32,
    /// The grid lines: a quiet separator on the view's surface, under the cards, not an overlay grid over a picture.
    pub grid: DataColor,
}

impl FreeBinStyle {
    fn build(cx: &StyleCx<'_>, caption: CaptionPlace) -> FreeBinStyle {
        FreeBinStyle {
            metrics: Metrics::new(),
            // The card thumbnail, as a card `TileGrid` sizes its pictures at the same zoom.
            thumb: cx.tokens.size.thumb.card,
            around: Tile::around_picture(cx, caption, false),
            gap: cx.tokens.space.gap.inline,
            grid: DataColor::new(cx.color(cx.tokens.color.line.divider).egui()),
        }
    }

    /// An equal card: a picture `side` wide with the aspect `aspect`, and what the tile adds around it.
    fn card(&self, side: f32, aspect: f32) -> Vec2 {
        vec2(side, side / aspect) + vec2(self.around.width(), self.around.height())
    }
}

/// A collection of cards at stored positions. A card without a position takes the next free cell of a flow, and with
/// `flow_all` every card does.
///
/// The picture side is `zoom` times the bin's `card_size`, else the card thumbnail side, and pictures are `aspect` wide over high, as for
/// `TileGrid`. Dragging a selected card moves the selection and the stacks of its cards; the output reports the new
/// positions when the drag ends, and Escape leaves the cards where the host has them.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(collection, probe(FreeBin<'static, usize>))]
pub struct FreeBin<'a, K: TextureKey + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    #[collection]
    items: CollectionProps,
    /// The selection the caller owns.
    #[prop]
    selection: Option<Bind<'a, Selection<K>>>,
    /// Scrolls the card of `key` into view once.
    #[prop]
    reveal: Option<K>,
    /// The picture side as a multiple of the card thumbnail side; 1 is the card thumbnail.
    #[prop(quantity = "zoom factor")]
    zoom: f32,
    /// The picture side of every card at zoom 1, for a host whose bin sets its own card size; without it the card
    /// thumbnail. One size for the whole bin.
    #[prop(quantity = "points")]
    card_size: Option<f32>,
    /// The width of a card's picture over its height.
    #[prop(quantity = "aspect ratio")]
    aspect: f32,
    /// Committed positions round to multiples of this step.
    #[prop(quantity = "snap step")]
    snap: Option<f32>,
    /// The units of the stored positions.
    #[prop]
    placement: FreePlacement,
    /// Grid lines every step, `step × zoom` points under [`FreePlacement::Canvas`], behind the cards.
    #[prop(quantity = "grid step")]
    grid: Option<f32>,
    /// Every card is placed by the flow, whatever the host stores.
    #[prop]
    flow_all: bool,
    /// Where each card's caption sits: under its picture by default, `BelowInline` for a bin whose tiles caption the
    /// name and the detail on one line, as its icon view's do.
    #[style_key]
    #[prop]
    caption: CaptionPlace,
    /// The drag in progress, as the last pass's output gave it.
    #[prop]
    moving: Option<FreeBinMove<K>>,
    /// Which cards take a drop of a foreign drag.
    drop_into: Option<Takes<'a, K>>,
    /// The drop onto the cards `drop_into` takes.
    drops: Vec<DropKind<'a, K>>,
    cards: &'a [FreeformCard<K>],
    /// The cards of this pass in display order with their places before any drag.
    slots: RefCell<Vec<Slot<K>>>,
    /// The rects of the cards that take a foreign drop, from the item step of this pass.
    takers: Vec<Rect>,
    /// Where the positions' origin shows this pass, scrolled with the cards: their top-left corner, or under
    /// right-to-left their top-right one (`grid_origin`).
    origin: Option<Pos2>,
    /// A foreign drag released off the cards that take it.
    background: Option<ListDrag<K>>,
}

impl<'a, K: TextureKey> FreeBin<'a, K> {
    /// A bin named `label` showing the cards placed by `cards`, with multiple selection, the marquee, rename and delete.
    pub fn new(label: impl Into<Label>, cards: &'a [FreeformCard<K>]) -> Self {
        FreeBin {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill),
            items: CollectionProps::new().select(SelectMode::Multi).marquee(true).rename(true).deletable(true),
            selection: None,
            reveal: None,
            zoom: 1.0,
            card_size: None,
            aspect: 1.0,
            snap: None,
            placement: FreePlacement::View,
            grid: None,
            flow_all: false,
            caption: CaptionPlace::Below,
            moving: None,
            drop_into: None,
            drops: Vec::new(),
            cards,
            slots: RefCell::new(Vec::new()),
            takers: Vec::new(),
            origin: None,
            background: None,
        }
        .label(label)
    }

    /// The cards that take a drop of a foreign drag: it lands in the card, and a release off them lands on the
    /// background.
    #[must_use]
    pub fn drop_into(mut self, takes: impl Fn(&K) -> bool + 'a) -> Self {
        let takes: Takes<'a, K> = Rc::new(takes);
        let onto = Rc::clone(&takes);
        let files_onto = Rc::clone(&takes);
        self.drops = vec![
            DropKind::new(DropPlace::Onto, move |_: &ListDrag<K>, at: &DropAt<K>| matches!(at, DropAt::Onto(card) if onto(card))),
            DropKind::new(DropPlace::Onto, move |_: &OsFiles, at: &DropAt<K>| matches!(at, DropAt::Onto(card) if files_onto(card))),
        ];
        self.drop_into = Some(takes);
        self
    }

    /// Adds a payload to a card drag.
    pub fn carry(mut self, payload: DragPayload) -> Self {
        self.items = self.items.carry(payload);
        self
    }

    /// Whether a drag of an unselected card selects it: by default it does, as a click would; under
    /// `DragSelection::Preserve` the selection stays and the drag moves that card alone.
    pub fn drag_selection(mut self, selection: craft_ui::contract::DragSelection) -> Self {
        self.items = self.items.drag_selection(selection);
        self
    }

    /// The layout of this pass: every card at its stored place, else in the next cell of the flow, shifted by the drag
    /// in progress. Rects count from the screen's left, so a right-to-left view mirrors the positions.
    fn laid_out(&self, source: &dyn ItemSource<K>, width: f32, cx: &StyleCx<'_>) -> craft_behavior::FreeLayout {
        let style = FreeBinStyle::build(cx, self.caption);
        let scale = self.position_scale();
        let aspect = if self.aspect.is_finite() && self.aspect > 0.0 { self.aspect } else { 1.0 };
        let side = self.card_size.filter(|side| side.is_finite() && *side > 0.0).unwrap_or(style.thumb);
        let cell = style.card(side * self.zoom.max(f32::EPSILON), aspect);
        let columns = (((width - style.gap) / (cell.x + style.gap)).floor() as usize).max(1);
        let stored: HashMap<&K, &FreeformCard<K>> =
            if self.flow_all { HashMap::new() } else { self.cards.iter().map(|card| (&card.key, card)).collect() };
        let rtl = cx.direction.is_rtl();
        // A card without a place takes the next cell of the flow that no placed card covers (Finder).
        let occupied: Vec<Rect> = stored.values().map(|card| Rect::from_min_size(pos2(card.pos.x * scale, card.pos.y * scale), cell)).collect();
        let flow_cell = |place: usize| {
            vec2(style.gap + (place % columns) as f32 * (cell.x + style.gap), style.gap + (place / columns) as f32 * (cell.y + style.gap))
        };
        let mut next_cell = 0usize;
        let mut slots = Vec::with_capacity(source.len());
        let mut rects = Vec::with_capacity(source.len());
        for at in 0..source.len() {
            let key = source.key(at);
            let card = stored.get(&key).copied();
            let pos = match card {
                Some(card) => card.pos * scale,
                None => loop {
                    let at = flow_cell(next_cell);
                    next_cell += 1;
                    if !occupied.iter().any(|taken| taken.intersects(Rect::from_min_size(pos2(at.x, at.y), cell))) {
                        break at;
                    }
                },
            };
            let shown = match &self.moving {
                Some(live) if live.keys.contains(&key) => pos + live.by * scale,
                _ => pos,
            };
            let x = if rtl { width - shown.x - cell.x } else { shown.x };
            rects.push(Rect::from_min_size(pos2(x, shown.y), cell));
            slots.push(Slot { key, pos: pos / scale, stack: card.and_then(|card| card.stack) });
        }
        *self.slots.borrow_mut() = slots;
        craft_behavior::FreeLayout::new(rects)
    }

    /// The cards a drag of `selection` moves, in display order: the selected cards and the cards of their stacks.
    fn carried(&self, selection: &Selection<K>, lead: Option<usize>) -> Vec<Slot<K>> {
        let slots = self.slots.borrow();
        let lead = lead.and_then(|index| slots.get(index)).map(|slot| &slot.key);
        let selected = |key: &K| match lead {
            Some(lead) if !selection.items.contains(lead) => key == lead,
            _ => selection.items.contains(key),
        };
        let stacks: Vec<u32> = slots.iter().filter(|slot| selected(&slot.key)).filter_map(|slot| slot.stack).collect();
        slots.iter().filter(|slot| selected(&slot.key) || slot.stack.is_some_and(|stack| stacks.contains(&stack))).cloned().collect()
    }

    /// How far the carried cards move for a pointer offset `raw` in screen space: the grabbed card snaps to the grid
    /// and the rest keep their distance from it. Positions count from the reading start edge, so a right-to-left
    /// view flips the horizontal offset.
    fn displacement(&self, grabbed: Vec2, raw: Vec2, rtl: bool) -> Vec2 {
        let by = if rtl { vec2(-raw.x, raw.y) } else { raw } / self.position_scale();
        // A click without travel must not snap an off-grid card.
        if by == Vec2::ZERO {
            return by;
        }
        match self.snap {
            Some(step) if step > 0.0 => {
                let target = grabbed + by;
                vec2((target.x / step).round() * step, (target.y / step).round() * step) - grabbed
            }
            _ => by,
        }
    }

    /// Where the positions' origin shows this pass: read off a card the drag does not carry, whose place maps to its
    /// rect as every card's does, else from the rows' view and offset.
    fn grid_origin(&self, cx: &PartsCx<'_, Self>) -> Option<Pos2> {
        let rtl = cx.flow.is_rtl();
        let scale = self.position_scale();
        let carried = |key: &K| self.moving.as_ref().is_some_and(|live| live.keys.contains(key));
        let card = self.slots.borrow().iter().filter(|slot| !carried(&slot.key)).find_map(|slot| {
            let rect = cx.rect_of(&slot.key)?;
            let at = slot.pos * scale;
            Some(if rtl { pos2(rect.right() + at.x, rect.top() - at.y) } else { rect.min - at })
        });
        card.or_else(|| {
            let (view, offset) = (cx.rows_view()?, cx.offset());
            let shift = vec2(offset.x as f32, offset.y as f32);
            Some(if rtl { view.right_top() - shift } else { view.min - shift })
        })
    }

    fn position_scale(&self) -> f32 {
        match self.placement {
            FreePlacement::View => 1.0,
            FreePlacement::Canvas => {
                if self.zoom.is_finite() {
                    self.zoom.max(f32::EPSILON)
                } else {
                    1.0
                }
            }
        }
    }
}

/// Where a foreign drag may drop off the cards: anywhere in the view outside the cards that take drops.
struct Background {
    own: Id,
    view: Rect,
    takers: Vec<Rect>,
}

impl<K> DropTarget<ListDrag<K>> for Background {
    type Drop = ();

    fn accept(&self, payload: &ListDrag<K>, at: Pos2, _: craft_ui::contract::DropOperation) -> Option<()> {
        (payload.list != self.own && !self.takers.iter().any(|rect| rect.contains(at))).then_some(())
    }

    fn mark(&self, _: &()) -> DropMark {
        DropMark::Into(self.view)
    }
}

/// What a `FreeBin` reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the bin's events"]
pub struct FreeBinOutput<K> {
    /// The collection's response and events: selection, activation, rename, delete, context menu, a drop on a card.
    pub response: CollectionResponse<K, TilePartEvent>,
    /// The cards a drag carries now and how far; `None` when no drag runs. Hand it back with `FreeBin::moving`.
    pub moving: Option<FreeBinMove<K>>,
    /// On a committed drag: every moved card with its new position.
    pub moved: Vec<(K, Vec2)>,
    /// Pointer release that committed the move, in screen coordinates.
    pub(super) move_release: Option<Pos2>,
    /// A foreign drag released off every card that takes it.
    pub dropped_on_background: Option<ListDrag<K>>,
}

impl<K> Outcome for FreeBinOutput<K> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.response.story_facts()
    }
}

impl<K: TextureKey> Component for FreeBin<'_, K> {
    const ROLE: Role = Role::LIST_BOX;
    type Style = FreeBinStyle;
    type Output = FreeBinOutput<K>;

    fn style(cx: &StyleCx<'_>, key: FreeBinStyleKey<K>) -> FreeBinStyle {
        FreeBinStyle::build(cx, key.caption)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some(step) = self.grid.filter(|step| step.is_finite() && *step > 0.0) {
            let spacing = step * self.position_scale();
            let room = cx.content_rect;
            // The lines run through the positions' origin, as the cards do: they scroll with the cards and, under
            // right-to-left, count from the right edge as the cards' places do.
            let origin = self.origin.unwrap_or(if cx.flow.is_rtl() { room.right_top() } else { room.min });
            let aligned = |origin: f32, edge: f32| edge - (edge - origin).rem_euclid(spacing);
            let from = pos2(aligned(origin.x, room.left()), aligned(origin.y, room.top()));
            let lattice = if from.x.is_finite() && from.y.is_finite() { Rect::from_min_max(from, room.max) } else { room };
            let grid = GridLines::screen(lattice, Vec2::splat(spacing), room, ui.content_painter(cx).painter.ctx().pixels_per_point());
            ui.content_painter(cx).grid_lines(&grid, &GridInk::new().major(cx.style.grid));
        }
    }

    /// The rects of the cards that take a foreign drop.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        self.origin = self.grid.and(self.grid_origin(cx));
        self.takers.clear();
        let Some(test) = &self.drop_into else { return };
        for slot in self.slots.borrow().iter().filter(|slot| test(&slot.key)) {
            if let Some(rect) = cx.rect_of(&slot.key) {
                self.takers.push(rect);
            }
        }
    }

    /// A foreign drag released in the view off the cards that take it.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let target = Background { own: cx.id, view: cx.rect, takers: self.takers.clone() };
        if cx.drop_target::<ListDrag<K>, _>(&target).is_some()
            && let Some((payload, _)) = cx.dragging::<ListDrag<K>>()
        {
            self.background = Some((*payload).clone());
        }
    }

    /// The drag's carried cards and their positions from the collection's move gesture.
    fn finish(self, mut cx: Cx<'_, Self>) -> FreeBinOutput<K> {
        let rtl = cx.flow.is_rtl();
        let selection = cx.collection_selection().cloned().unwrap_or_default();
        let lead = cx.collection_lead();
        let response = cx.collection_response();
        let carried = self.carried(&selection, lead);
        let lead_key = lead.and_then(|index| self.slots.borrow().get(index).map(|slot| slot.key.clone()));
        let grabbed =
            lead_key.as_ref().and_then(|lead| carried.iter().find(|slot| slot.key == *lead)).or(carried.first()).map_or(Vec2::ZERO, |slot| slot.pos);
        let live = |raw: Vec2| FreeBinMove { keys: carried.iter().map(|slot| slot.key.clone()).collect(), by: self.displacement(grabbed, raw, rtl) };
        let mut moving = self.moving.clone();
        let mut moved = Vec::new();
        for event in &response.events {
            let CollectionEvent::Move(edit) = event else { continue };
            match edit.phase() {
                Some(GesturePhase::Begin) => moving = Some(live(Vec2::ZERO)),
                Some(GesturePhase::Update) => moving = edit.value().map(|raw| live(*raw)),
                Some(GesturePhase::Commit) => {
                    if let Some(raw) = edit.value() {
                        let by = self.displacement(grabbed, *raw, rtl);
                        moved = carried.iter().map(|slot| (slot.key.clone(), slot.pos + by)).collect();
                    }
                    moving = None;
                }
                Some(GesturePhase::Cancel) => moving = None,
                _ => {}
            }
        }
        let move_release = match cx.press().phase {
            PressPhase::Release { pos, .. } if !moved.is_empty() => Some(pos),
            _ => None,
        };
        FreeBinOutput { response, moving, moved, move_release, dropped_on_background: self.background }
    }
}

impl<K: TextureKey> craft_ui::contract::ContentPainter for FreeBin<'_, K> {}

impl<K: TextureKey> Collection for FreeBin<'_, K> {
    type Key = K;
    type ItemLayout = craft_behavior::FreeLayout;
    type Selection = Selection<K>;
    type Item<'r> = Tile<'r>;
    type ItemEvent = TilePartEvent;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<K>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    fn reveal(&self) -> Option<&K> {
        self.reveal.as_ref()
    }

    fn item_layout(&self, source: &dyn ItemSource<K>, width: f32, cx: &StyleCx<'_>) -> craft_behavior::FreeLayout {
        self.laid_out(source, width, cx)
    }

    /// Every tile gets the bin's caption place and its row's rename state.
    fn dress<'r>(&self, tile: Self::Item<'r>, row: &RowState) -> Self::Item<'r> {
        tile.caption(self.caption).renaming(row.renaming)
    }

    fn drops(&self) -> &[DropKind<'_, K>] {
        &self.drops
    }

    fn rename_editor(&mut self, ui: &mut Ui, draft: Bind<'_, String>, label: Rect, name: &str) -> Option<EditResponse<String>> {
        Some(craft_ui::text::rename_field(draft, name).show_at(ui, label))
    }
}
