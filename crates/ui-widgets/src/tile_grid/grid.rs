//! `TileGrid`: a collection of `Tile`s in wrapped cards or justified rows, under optional group headers. The item step
//! does the work: virtualisation, lead and selection rules, arrow, Home, End and page keys over the layout, type-ahead,
//! drag with drop marks, OS file drops, the rename lifecycle and the context-menu request. The grid adds the layout,
//! the pinned group headers and the tail rows after the tiles, which are rows of the grid's outline (section rows of
//! the item step that hold the lead), the insert gaps between tiles and the rating keys. It owns what its cards have
//! in common: where the caption goes, whether a detail line is reserved, where the hover actions sit, and the zoom.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::headers::Outline;
use super::layout::{
    Around, ArrangeSpacing, GridLayout, HeaderScroll, Slot, TailRow, TileGroup, Tiling, arrange, aspects_of, columns_in, fit_candidates,
    normalize_columns, slot_at,
};
use super::{CaptionPlace, CaptionType, CardMark, CardText, PictureEdge, Tile, TileActionPlace, TilePartEvent, TileZoom, ZoomStep};
use crate::contract::{
    Access, Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, ColumnKind, ColumnSpec, Common, Component,
    ContainerProps, Cx, DragPayload, DragPreview, DropKind, DropMark, DropTarget, EditResponse, Focus as _, ListDrag, Meta as _, NoValue, Notch,
    Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Role, RowState, SelectMode, Show as _, Sizing, SpaceAction, SweepApply, SweepStep,
    ToggleColumn, section_part, style_of,
};
use crate::controls::disclosure::Disclosure;
use crate::list::{DropTest, ListRow, ListRowStyle, RowNameCheck, RowTest, ThumbSize, ToggleState};
use crate::primitives::{IconSpec, PaintShape, RectSide, StrokeWidth};
use crate::runtime::access::{Name, OutlineLevel};
use crate::runtime::commands::FireSource;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, Flags, FocusLook, RuleKind, StyleColor, StyleCx, SurfaceLook};
use craft_behavior::{
    ColumnKey, ColumnWidth, DisplayOrder as _, DropOperation, EditEvent, HitLevel, HitPriority, Intent, ItemLayout as _, ItemSource, Metrics, Mixed,
    NavShape, PartKey, PointerButton, PressPhase, Roving, Selection, Sense,
};
use craft_keymap::{Chord, Key, Mods};
use egui::{CornerRadius, Pos2, Rect, Response, Ui, Vec2, pos2, vec2};
use std::borrow::Cow;
use std::cell::RefCell;
use std::hash::Hash;
use std::sync::Arc;

/// The heading level of a group header: the grid's groups are its top-level sections.
const GROUP_LEVEL: OutlineLevel = OutlineLevel::from_one(1);
const TOGGLE: PartKey = PartKey::new("group_toggle");
/// An insert gap, indexed by the display position it inserts before.
const GAP: PartKey = PartKey::new("insert_gap");
/// The keyboard path of the header parts: the header is a row of the outline, and the lead on it takes these keys.
const HEADER_KEYS: &str = "Up and Down move to a group header; Enter picks it and Left and Right close and open it";
/// The keyboard path of a tail row's part: the row is a row of the outline, and the lead on it takes Enter.
const TAIL_KEYS: &str = "Down from the last line of tiles moves to the row; Enter activates it";
/// The toggle column that carries the tiles' check boxes, so Space toggles the lead tile's check.
const CHECKS: ColumnKey = ColumnKey::new("check");

/// Which keys rate the selected tiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RatingKeys {
    /// No key rates.
    #[default]
    None,
    /// The digits 1 to 5 rate and 0 clears. Other typed text still moves by type-ahead.
    Digits,
    /// Cmd/Ctrl with 1 to 5 rates and with 0 clears (Bridge).
    CommandDigits,
}

/// The size of a grid's tiles.
#[non_exhaustive]
pub enum GridZoom<'a> {
    /// A picture side factor the host holds; the grid takes no zoom keys or wheel.
    Fixed(f64),
    /// A factor the grid steps itself: Cmd/Ctrl `=` and `+`, `-` and `0` through `TileZoom::step`, and Ctrl/Cmd with
    /// the wheel or a pinch by the gesture's factor, inside the zoom's range, keeping the tile under the pointer in
    /// place. Cmd/Ctrl+0 is a rating key under `RatingKeys::CommandDigits`, so it clears the rating there instead of
    /// resetting the size. A binding that holds no single value reads as the zoom's default.
    Bound(Bind<'a, f64>, TileZoom),
}

impl Default for GridZoom<'_> {
    fn default() -> Self {
        GridZoom::Fixed(1.0)
    }
}

/// How equal cards make their columns; justified tiles ignore this rule. Columns that share the width share what the
/// scroll bar leaves of it while the grid scrolls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ColumnRule {
    /// Size cards at the current zoom.
    #[default]
    Zoom,
    /// Columns that fit at the zoomed card width share the width from the start edge.
    FillRow,
    /// Exactly this many columns share the width; zero asks for one.
    Exactly(usize),
    /// Centre the largest pictures that fit the view; fixed headers and tails that exceed it scroll normally.
    /// [`ColumnRule::fit_to_view`] makes one.
    #[non_exhaustive]
    FitToView {
        /// The most columns allowed.
        most_columns: usize,
    },
}

impl ColumnRule {
    /// The rule that centres the largest pictures that fit the view, in at most `most_columns` columns.
    pub const fn fit_to_view(most_columns: usize) -> Self {
        ColumnRule::FitToView { most_columns }
    }
}

/// What the grid reports besides the collection's events.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum GridEvent<K> {
    /// A group title was committed, trimmed, non-empty and changed.
    #[non_exhaustive]
    GroupRenamed {
        /// The group whose title changed.
        group: usize,
        /// The new title.
        title: String,
    },
    /// A released header drag changed the order of groups.
    #[non_exhaustive]
    GroupMoved {
        /// The moved group.
        group: usize,
        /// The destination counted without the moved group.
        to: usize,
    },
    /// A click on a tile's stars or an assistive technology `Increment`, `Decrement`, or `SetValue` request on them
    /// rates the selected tiles when the tile is one of them, or that tile alone. A rating key rates the selected tiles,
    /// or the lead when none is selected. A rating of 0 clears it. The grid reports ratings through this event and
    /// consumes the tile's `TilePartEvent::Rate` before returning the collection's events.
    #[non_exhaustive]
    Rate {
        /// The tiles to rate.
        keys: Vec<K>,
        /// The rating.
        rating: u8,
    },
    /// A group header was clicked or took Enter.
    #[non_exhaustive]
    GroupPicked {
        /// The group's index in the list the grid was given.
        group: usize,
        /// The modifiers held.
        mods: Mods,
    },
    /// The disclosure, Enter on a selectable group, or AccessKit Expand or Collapse asks for a state.
    GroupOpen {
        /// The group's index.
        group: usize,
        /// The state asked for.
        open: bool,
    },
    /// The insert gap before display position `at` was activated ([`TileGrid::insert_gaps`]).
    #[non_exhaustive]
    Insert {
        /// The display position the insertion goes before.
        at: usize,
    },
    /// A group header asks for its context menu: a secondary click, the context-menu key or Shift+F10.
    #[non_exhaustive]
    GroupMenu {
        /// The group's index.
        group: usize,
        /// Where the menu opens: the header's bottom start corner.
        at: Pos2,
    },
}

/// What a `TileGrid` reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the grid's events"]
pub struct TileGridOutput<K> {
    /// The collection's response and events.
    pub response: CollectionResponse<K, TilePartEvent>,
    /// The grid's own events, in the order they happened.
    pub events: Vec<GridEvent<K>>,
    /// The group headers this pass shows, each as its group's index and its rect in the grid's layer space (a pinned
    /// header where it is pinned): a menu the app opens for a group without a gesture hangs from it.
    pub headers: Vec<(usize, Rect)>,
}

impl<K> Outcome for TileGridOutput<K> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.response.story_facts()
    }
}

/// The look of the pinned group headers and of the insert gaps. The headers themselves are heading rows (`ListRowStyle`).
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TileGridStyle {
    /// Padding around the headers and the tiles and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// A surface under the whole grid: a frame round it, a fill. The `metrics` padding keeps the tiles off a frame.
    #[style(surface)]
    pub surface: Option<SurfaceLook>,
    /// The fill of a header pinned over its group's tiles, and of the disc under an insert gap's plus.
    pub pinned: StyleColor,
    /// The style of a group header, a heading row, which places the disclosure the grid declares.
    #[style(closed = "it only places the headers' disclosures; an `Adjust` of `ListRowStyle` changes the headers and this alike")]
    header: ListRowStyle,
    /// The line down the middle of an insert gap under the pointer.
    pub insert: StyleColor,
    /// The plus of an insert gap at rest, before the pointer reaches it: muted, so the gaps do not compete with the tiles.
    pub insert_idle: StyleColor,
    /// The width of an insert gap, centred on the edge of the tile it precedes.
    pub insert_width: f32,
}

/// The card thumbnail's side at zoom 1, from the style in the env of `ui`: what a grid with no thumbnail size and no
/// content cells takes as its picture side, whatever its other settings and its key type.
pub fn card_picture_side(ui: &Ui) -> f32 {
    let env = crate::runtime::env::Env::of(ui);
    GridSizes::card_side(&StyleCx::of_env(ui.ctx(), &env))
}

/// The sizes the grid lays its tiles out with.
#[derive(Clone, Copy, Debug, PartialEq)]
struct GridSizes {
    /// The picture side of a card at zoom 1 when a grid names no thumbnail size: the card thumbnail.
    card: f32,
    /// The picture side of a card at zoom 1 for each thumbnail size.
    thumbs: [f32; 3],
    /// What a tile adds around its picture in the grid's caption arrangement.
    around: Around,
    /// The gaps of the arrangement and the height of a group header (a heading row, as high as the grid's rows: the
    /// collection's row height), for captioned tiles and for bare ones.
    spacing: ArrangeSpacing,
    bare_spacing: ArrangeSpacing,
}

impl GridSizes {
    fn of<K: Clone + Eq + Hash + Send + Sync + 'static>(cx: &StyleCx<'_>, grid: &TileGrid<'_, K>) -> GridSizes {
        let card = grid.card;
        let spacing = ArrangeSpacing::new(
            if card { cx.tokens.space.gap.section } else { cx.tokens.space.gap.stack },
            cx.tokens.space.gap.inline,
            grid.items.row_height.of(cx),
        );
        GridSizes {
            card: Self::card_side(cx),
            thumbs: [cx.tokens.size.thumb.sm, cx.tokens.size.thumb.md, cx.tokens.size.thumb.lg],
            around: grid.arranged(Tile::new(Label::default())).caption(grid.caption).around_in_grid(cx, grid.detail_line),
            spacing,
            // Bare tiles sit with no gap between them: the room around each picture keeps them apart.
            bare_spacing: if card { spacing } else { ArrangeSpacing { gap: 0.0, ..spacing } },
        }
    }

    /// The picture side of a card at zoom 1 when a grid names no thumbnail size: the one source of [`GridSizes::card`],
    /// and of the grid-independent [`card_picture_side`].
    fn card_side(cx: &StyleCx<'_>) -> f32 {
        cx.tokens.size.thumb.card
    }

    /// The spacing of a grid whose tiles have their caption in `place`.
    fn spacing(&self, place: CaptionPlace) -> ArrangeSpacing {
        if place == CaptionPlace::None { self.bare_spacing } else { self.spacing }
    }

    /// The side of a picture at `zoom`, a factor on the thumbnail of `size`, or on the card thumbnail for `None`.
    fn picture_side(&self, zoom: f32, size: Option<ThumbSize>) -> f32 {
        size.map_or(self.card, |size| size.pick(self.thumbs)) * zoom.max(f32::EPSILON)
    }

    /// An equal card: a picture `side` wide with the aspect `aspect`, and what the tile adds around it.
    fn card(&self, side: f32, aspect: f32, around: Around) -> egui::Vec2 {
        vec2(side, side / aspect) + around.size()
    }
}

/// The share of the grid's view one wheel notch scrolls (LightCraft's filmstrip).
const WHEEL_SHARE: f32 = 1.0 / 3.0;

/// A grid of tiles: one Tab stop, the selection rules of the collection contract, type-ahead on the tiles' names (with
/// `type_ahead`), rename in place (F2, or a slow second click on the caption of the only selected tile), drag to reorder, files dropped from the OS, and the request for the app's context
/// menu. A double click on the background reports `CollectionEvent::EmptyActivated` (an import, in FilmCraft). One wheel
/// notch scrolls a third of the grid's view.
///
/// The picture side is `zoom` times the thumbnail side (the card thumbnail unless `thumb_size` names one): a factor the
/// app holds, or one the grid steps itself through a binding (`GridZoom`). A card is the
/// picture plus what the tile adds around it, whatever the layout. Pictures are `aspect` wide over high; with
/// `justified` the tiles keep their own aspects (the source's `ItemSource::size_hint` as `SizeHint::Aspect`) and fill
/// rows. `groups` put headers over runs of tiles; a header stays pinned at the top while its group scrolls, unless
/// `header_scroll` has the headers scroll with their tiles. The grid
/// decides where every tile's caption goes and whether the cards hold a detail line.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(collection, probe(TileGrid<'static, usize>))]
pub struct TileGrid<'a, K: Clone + Eq + Hash + Send + Sync + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    #[collection]
    items: CollectionProps,
    /// The selection the caller owns.
    #[prop]
    selection: Option<Bind<'a, Selection<K>>>,
    /// Scrolls the tile of `key` into view once.
    #[prop]
    reveal: Option<K>,
    justified: bool,
    /// The app asked for one row (`one_row`); the overflow axis of `items` says whether the grid is one.
    one_row: bool,
    /// How equal cards make their columns; justified tiles ignore this rule.
    #[prop]
    column_rule: ColumnRule,
    /// Group headers rename in place; Enter or focus loss commits, Escape cancels.
    #[prop(flag)]
    can_rename_groups: bool,
    /// A drag starting on a header moves the group, with a drop line between groups.
    #[prop(flag)]
    can_move_groups: bool,
    /// The width of a card over its picture's height.
    #[prop(quantity = "aspect ratio")]
    aspect: f32,
    /// The picture side as a multiple of the thumbnail side the grid sizes from; 1 is that side.
    zoom: GridZoom<'a>,
    /// The zoom's factor as this pass was built with it: the layout of the pass reads it, and a step the pass takes
    /// shows in the next pass's layout, so the anchor is named against the layout the step changes from.
    factor: f64,
    /// Where the pointer was when `update` took a zoom chord in this pass: the point a key zoom keeps in place.
    chord_at: Option<Pos2>,
    /// Where every tile's hover actions sit.
    #[prop]
    action_place: TileActionPlace,
    /// Insert gaps between tiles, keyed by display position; `label` names the gap before a position. None show
    /// while a drag is held. A press on one reports [`GridEvent::Insert`].
    ///
    /// The gap before position `at` sits on the reading-start edge of tile `at`, between tiles `at - 1` and `at`; the
    /// gap `at` = the tile count sits on the end edge of the last tile. A gap shows while its tile is in view, so the
    /// end gap shows only with the last tile in view.
    #[prop]
    insert_gaps: Option<&'a dyn Fn(usize) -> Label>,
    /// The thumbnail size the zoom is a factor of; `None` is the card thumbnail.
    #[prop]
    thumb_size: Option<ThumbSize>,
    /// Cards are as large as the largest tile measures (a non-card icon tile measures its icon), instead of the zoomed
    /// thumbnail side; `zoom` and `thumb_size` do not apply.
    #[prop(flag)]
    content_cells: bool,
    /// The columns of cards a grid that takes its width from its content asks for: its width holds this many cards and
    /// their gaps. 0 asks for one card, and the content decides the rest.
    #[prop]
    card_columns: usize,
    /// Where every tile's caption goes; `CaptionPlace::None` keeps no room for one.
    #[prop]
    caption: CaptionPlace,
    /// Cards keep a line under the name for the tile's detail, whether a tile has one or not.
    #[prop(flag)]
    detail_line: bool,
    /// Tiles are framed cards: the picture inset in a raised surface with the name and detail under it as `card_text` sets them.
    #[prop(flag)]
    card: bool,
    /// How framed cards set their name and detail: the strong, start-aligned name of a file, or the centred regular
    /// name of a preset.
    #[prop]
    card_text: CardText,
    /// The type of every tile's name when the tiles are not cards: small print by default, or body text.
    #[prop]
    caption_type: CaptionType,
    /// Framed cards use the theme's regular padding around their picture and caption.
    #[prop(flag)]
    regular_card_padding: bool,
    /// The lines each plain tile's name wraps onto under its picture ([`Tile::name_lines`]); one by default.
    #[prop]
    name_lines: u8,
    /// How the edge of every picture shows when the tiles are not cards: open, or framed as slides or pages.
    #[prop]
    picture_edge: PictureEdge,
    /// Where a card shows that it is selected or current: a ring round its picture, or an outline round the card.
    #[prop]
    card_mark: CardMark,
    groups: &'a [TileGroup<K>],
    /// Group headers show a disclosure that opens and closes their group.
    #[prop(flag)]
    collapsible: bool,
    /// Whether a titled header pins at the top while its group scrolls, or scrolls with its tiles.
    #[prop]
    header_scroll: HeaderScroll,
    tail: &'a [TailRow<K>],
    /// Which keys rate the selected tiles.
    rating_keys: RatingKeys,
    /// Tiles show a check box and Space toggles the lead tile's check.
    checks: bool,
    /// Which tiles may be renamed; a rename request on another tile does nothing.
    #[prop(func = "Fn(&K) -> bool")]
    can_rename: Option<RowTest<'a, K>>,
    /// A refusal for the proposed name in the inline editor.
    #[prop(func = "Fn(&K, &str) -> Option<Label>")]
    rename_check: Option<RowNameCheck<'a, K>>,
    /// Which tiles may be dragged.
    #[prop(func = "Fn(&K) -> bool")]
    can_drag: Option<RowTest<'a, K>>,
    /// What the grid takes from drags that did not start in it, in order.
    drops: Vec<DropKind<'a, K>>,
    /// Where the grid's own drag may land: the test gets the drag, the tile under the pointer and the position before which the
    /// dragged tiles would go.
    #[prop(func = "Fn(&ListDrag<K>, Option<&K>, usize) -> bool")]
    accepts: Option<DropTest<'a, K>>,
    /// How the groups are set apart: `Rule` starts every group after the first below a full-width divider row in place
    /// of its titled head.
    #[prop]
    group_heads: GroupHeads,
    /// Bare tiles (`CaptionPlace::None`, not cards) end with a divider along the bottom edge of their cells, as the rows
    /// of a list do: each row of tiles has one under it, and the first row has none above it. Bare rows touch, so a
    /// fill across the cell (`PictureEdge::Fill`, or a band tile's) runs from the divider of the row above to its own,
    /// with square corners. A tile paints its divider over its fill and under its focus ring; a band tile's selection
    /// outline stands in for its divider while it shows. In a grid of several columns the dividers of a row's cells
    /// join into one line under the tiles. A `GroupHeads::Rule` head takes no height and draws no line, so the last
    /// row of a group ends on the divider that sets the groups apart; the tail rows draw no divider of their own under
    /// a row of tiles. Grids of captioned tiles or cards ignore this. The dividers are decoration: no node, no focus
    /// stop.
    #[prop(flag)]
    row_rules: bool,
    /// The layout of this pass, kept for the headers' parts and paint.
    laid: RefCell<Option<GridLayout>>,
    /// The headers this pass shows, in the grid's layer space: the group, its rect and whether it is pinned.
    placed: Vec<Placed>,
    /// The tail rows this pass shows, in the grid's layer space: the row's index and its rect.
    placed_tail: Vec<(usize, Rect)>,
    /// Under `row_rules`, a row of tiles ends right above the first tail row, so the tail draws no divider of its own.
    tail_under_row: bool,
    /// The insert gaps this pass shows, in the grid's layer space: the display position and the gap's rect.
    placed_gaps: Vec<(usize, Rect)>,
    group_gaps: Vec<[Pos2; 2]>,
    /// The tail rows clicked this pass, in order.
    tail_clicked: Vec<K>,
    /// The section editor placed by the collection in this pass.
    renaming_group: Option<usize>,
    events: Vec<GridEvent<K>>,
    /// The body below the last tile and tail row (`tail_body`).
    tail_body: Option<TailBody<'a>>,
}

/// The body a grid or a list shows below its tail rows.
pub(crate) type TailBody<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

/// How the groups of a grid or a list are set apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum GroupHeads {
    /// Every group has its titled head.
    #[default]
    Titled,
    /// Every group after the first starts below a full-width divider row with no title, no disclosure and no Tab
    /// stop; the group is always open.
    Rule,
}

/// A group header as it shows this pass.
#[derive(Clone, Copy, Debug)]
struct Placed {
    group: usize,
    rect: Rect,
    pinned: bool,
    /// The header has a disclosure part.
    toggle: bool,
}

/// A separate payload keeps header drags outside tile selection, marquee and tile reorder targets.
#[derive(Clone)]
struct GroupDrag<K> {
    list: egui::Id,
    key: K,
}

struct GroupDrop<K> {
    list: egui::Id,
    keys: Vec<K>,
    gaps: Vec<[Pos2; 2]>,
}

impl<K: PartialEq> DropTarget<GroupDrag<K>> for GroupDrop<K> {
    type Drop = (usize, usize, usize);

    fn accept(&self, payload: &GroupDrag<K>, at: Pos2, op: DropOperation) -> Option<Self::Drop> {
        if payload.list != self.list || op != DropOperation::Move {
            return None;
        }
        let from = self.keys.iter().position(|key| *key == payload.key)?;
        let insert = self.gaps.iter().enumerate().min_by(|(_, a), (_, b)| (a[0].y - at.y).abs().total_cmp(&(b[0].y - at.y).abs()))?.0;
        let to = insert - usize::from(insert > from);
        // Only a release that crosses a group boundary reports; a click and a drop back in place change nothing.
        (to != from).then_some((from, to, insert))
    }

    fn mark(&self, &(_, _, gap): &Self::Drop) -> DropMark {
        let [from, to] = self.gaps[gap];
        DropMark::line(from, to)
    }
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> TileGrid<'a, K> {
    /// `tile` with what this grid sets on every tile's arrangement: all its style key holds but the caption's place and
    /// the rules round it.
    #[inline]
    fn arranged<'t>(&self, tile: Tile<'t>) -> Tile<'t> {
        let tile = tile.caption_type(self.caption_type).name_lines(self.name_lines).picture_edge(self.picture_edge).action_place(self.action_place);
        if self.card { tile.card().card_text(self.card_text).regular_card_padding(self.regular_card_padding).card_mark(self.card_mark) } else { tile }
    }

    /// Projects full-outline reorder positions to tiles after removing moved keys; headers and tails are refused.
    pub fn tile_reorder(&self, source: &dyn ItemSource<K>, movement: &crate::contract::ReorderMove<K>) -> Option<crate::contract::ReorderMove<K>> {
        let outline = Outline::new(source, &self.shown_groups(), self.tail, self.collapses(), self.group_heads);
        let tile = |key: &K| {
            source.index_of(key).is_some() && !self.groups.iter().any(|group| group.key == *key) && !self.tail.iter().any(|row| row.key == *key)
        };
        if movement.keys.is_empty() || !tile(&movement.key) || !movement.keys.iter().all(tile) {
            return None;
        }
        // `to` counts the remaining outline, including for copy; remove every moved key before projecting its prefix.
        let remaining = (0..outline.len()).filter(|&at| !movement.keys.contains(&outline.key(at)));
        let to = remaining.take(movement.to).filter(|&at| tile(&outline.key(at))).count();
        Some(crate::contract::ReorderMove::new(movement.key.clone(), movement.keys.clone(), to, movement.copy).in_group(movement.parent.clone()))
    }

    /// Queries the grid arrangement in the supplied room, the grid's own padding (`TileGridStyle::metrics`) taken off
    /// it, through the same style and column rule. It takes the whole width of what is left: a grid that scrolls lays
    /// columns that share the width out in what its scroll bar leaves.
    pub fn layout_in(&self, source: &dyn ItemSource<K>, room: Vec2, env: &crate::runtime::env::Env, ctx: &egui::Context) -> GridLayout {
        let cx = StyleCx::of_env(ctx, env);
        self.laid_out(source, room - self.padding_room(&cx), None, &cx)
    }

    /// What the padding of the grid's style takes of its width and height.
    fn padding_room(&self, cx: &StyleCx<'_>) -> Vec2 {
        let padding = style_of(cx, self).metrics.padding;
        vec2(padding.start + padding.end, padding.top + padding.bottom)
    }

    /// A grid named `label`, with multiple selection and equal square cards of the card thumbnail. Space picks the lead and
    /// no key rates or zooms; Bridge's keys are `rating_keys(RatingKeys::CommandDigits)`, `space(SpaceAction::Preview)`
    /// and a `GridZoom::Bound` zoom.
    pub fn new(label: impl Into<Label>) -> Self {
        TileGrid {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill),
            items: CollectionProps::new().select(SelectMode::Multi).slow_click_rename(true).notch(Notch::ViewShare(WHEEL_SHARE)),
            selection: None,
            reveal: None,
            justified: false,
            one_row: false,
            column_rule: Default::default(),
            can_rename_groups: Default::default(),
            can_move_groups: Default::default(),
            aspect: 1.0,
            zoom: GridZoom::Fixed(1.0),
            factor: 1.0,
            chord_at: None,
            action_place: TileActionPlace::Corner,
            insert_gaps: None,
            thumb_size: None,
            content_cells: false,
            card_columns: 0,
            caption: CaptionPlace::Below,
            detail_line: false,
            card: false,
            card_text: CardText::File,
            caption_type: CaptionType::Small,
            regular_card_padding: false,
            name_lines: 1,
            picture_edge: PictureEdge::Open,
            card_mark: CardMark::Picture,
            groups: &[],
            collapsible: false,
            header_scroll: HeaderScroll::Pinned,
            tail: &[],
            rating_keys: RatingKeys::None,
            checks: false,
            can_rename: None,
            rename_check: None,
            can_drag: None,
            drops: Vec::new(),
            accepts: None,
            group_heads: GroupHeads::Titled,
            row_rules: false,
            laid: RefCell::new(None),
            placed: Vec::new(),
            placed_tail: Vec::new(),
            tail_under_row: false,
            placed_gaps: Vec::new(),
            group_gaps: Vec::new(),
            tail_clicked: Vec::new(),
            renaming_group: None,
            events: Vec::new(),
            tail_body: None,
        }
        .label(label)
    }

    /// The side of a card's picture at the grid's zoom, from its style in the env of `ui`: the side a host asks its
    /// pictures at, so a thumbnail is made at the size the cells show it. In a scope an app may change components in
    /// (`Change`), ask the grid `with_changes(ui)`: as it is shown.
    pub fn cell_picture_side(&self, ui: &Ui) -> f32 {
        let style = self.sizes_in(ui);
        self.picture_side(&style, None, style.around)
    }

    /// The width the grid takes to show one column of its cards at their size, its padding included, from its style in the
    /// env of `ui`: the least width of a pane that holds the grid, under which its cards shrink. In a scope an app may
    /// change components in (`Change`), ask the grid `with_changes(ui)`: as it is shown.
    pub fn column_width(&self, ui: &Ui) -> f32 {
        let env = crate::runtime::env::Env::of(ui);
        let cx = StyleCx::of_env(ui.ctx(), &env);
        let style = GridSizes::of(&cx, self);
        let aspect = if self.aspect.is_finite() && self.aspect > 0.0 { self.aspect } else { 1.0 };
        let around = style.around;
        style.card(self.picture_side(&style, None, around), aspect, around).x + 2.0 * style.spacing(self.caption).inset + self.padding_room(&cx).x
    }

    /// The grid's sizes in the env of `ui`.
    fn sizes_in(&self, ui: &Ui) -> GridSizes {
        let env = crate::runtime::env::Env::of(ui);
        let cx = StyleCx::of_env(ui.ctx(), &env);
        GridSizes::of(&cx, self)
    }

    /// The size of the tiles: a factor the host holds, or one the grid steps itself through a binding.
    #[must_use]
    pub fn zoom(mut self, mut zoom: GridZoom<'a>) -> Self {
        self.factor = match &mut zoom {
            GridZoom::Fixed(factor) => *factor,
            GridZoom::Bound(bind, steps) => Self::bound_factor(bind, *steps),
        };
        self.zoom = zoom;
        self
    }

    /// The value a bound zoom holds; the zoom's default while the binding holds no single value.
    fn bound_factor(bind: &mut Bind<'_, f64>, steps: TileZoom) -> f64 {
        match bind.reborrow().get() {
            Some(Mixed::Same(factor)) if factor.is_finite() => factor,
            _ => steps.default_value(),
        }
    }

    /// Writes a bound zoom's next factor, `to` of its value and the zoom, inside the zoom's range, as a `Set` named
    /// `label`. A fixed zoom is the host's: it takes nothing. Several steps in one pass chain on the written value.
    fn step_zoom(&mut self, label: &Arc<str>, to: impl FnOnce(f64, TileZoom) -> f64) {
        let GridZoom::Bound(bind, steps) = &mut self.zoom else { return };
        let steps = *steps;
        let before = Self::bound_factor(bind, steps);
        let range = steps.range();
        let after = to(before, steps).clamp(*range.start(), *range.end());
        if !after.is_finite() || after == before {
            return;
        }
        bind.reborrow().apply(&EditEvent::set(Mixed::Same(before), after, label.clone(), None));
    }

    /// Which keys rate the selected tiles. Digit keys reach the grid as digits only while this is on.
    #[must_use]
    pub fn rating_keys(mut self, keys: RatingKeys) -> Self {
        self.rating_keys = keys;
        self.items = self.items.digit_keys(keys == RatingKeys::Digits);
        self
    }

    /// The cards stand in one row, however many there are, and the grid scrolls sideways along it: the row runs past
    /// the grid's width, the wheel, a bar under the row and the arrow, Home and End keys move along it, a tile brought
    /// into view (`reveal`, the lead) scrolls the row to it, and only the cards in view are built. For a grid of equal
    /// cards: `column_rule` has no effect on it, and tiles in `groups`, `justified` tiles and a grid with `tail` rows or
    /// a `tail_body` below the tiles wrap as they do without it.
    #[must_use]
    pub fn one_row(mut self, on: bool) -> Self {
        self.one_row = on;
        self.items = self.items.overflow(craft_behavior::Axis::Y);
        self.along()
    }

    /// Tiles keep their own aspect and fill rows, instead of equal cards.
    #[must_use]
    pub fn justified(mut self) -> Self {
        self.justified = true;
        self.along()
    }

    /// The headers over runs of tiles, in display order.
    #[must_use]
    pub fn groups(mut self, groups: &'a [TileGroup<K>]) -> Self {
        self.groups = groups;
        self.along()
    }

    /// Full-width rows after the tiles, below a divider: actions such as "Create preset". A click or Enter on one
    /// reports `CollectionEvent::Activate` with its key.
    #[must_use]
    pub fn tail(mut self, tail: &'a [TailRow<K>]) -> Self {
        self.tail = tail;
        self.along()
    }

    /// Shows `body` below the last tile and tail row inside the grid's scroll (`Collection::show_tail_body`).
    #[must_use]
    pub fn tail_body(mut self, body: impl FnMut(&mut Ui) + 'a) -> Self {
        self.tail_body = Some(Box::new(body));
        self.along()
    }

    /// A grid asked for one row overflows along x while it is one, else along y.
    fn along(mut self) -> Self {
        if self.one_row {
            let axis = if self.fits_one_row() { craft_behavior::Axis::X } else { craft_behavior::Axis::Y };
            self.items = self.items.overflow(axis);
        }
        self
    }

    /// Whether the grid is equal cards alone, which can stand in one row: a header, a tail row or a body below the tiles
    /// needs the grid to scroll down.
    fn fits_one_row(&self) -> bool {
        !self.justified && self.groups.is_empty() && self.tail.is_empty() && self.tail_body.is_none()
    }

    /// Tiles show a check box (`Tile::check`) and Space toggles the lead tile's check. A toggle of a check reports
    /// `CollectionEvent::Item` with `TilePartEvent::Check`, as a click on the check box does.
    #[must_use]
    pub fn checks(mut self, on: bool) -> Self {
        self.checks = on;
        let columns = if on {
            vec![ColumnSpec::new(CHECKS, Label::default(), ColumnWidth::Fixed(0.0)).kind(ColumnKind::Toggle(ToggleColumn::default()))]
        } else {
            Vec::new()
        };
        self.items = self.items.columns(columns).header(!on);
        if on {
            self.items = self.items.space(SpaceAction::ToggleCell);
        } else if self.items.space == SpaceAction::ToggleCell {
            self.items = self.items.space(SpaceAction::default());
        }
        self
    }

    /// A tile drag carries `map` of it, for the drop targets of type `P`; a tile the map gives `None` for does not drag
    /// unless a reorder rule is set. The drag stays one session with one ghost.
    #[must_use]
    pub fn drag_payload<P: Send + Sync + 'static>(mut self, map: impl Fn(&ListDrag<K>) -> Option<P> + Send + Sync + 'static) -> Self {
        self.items = self.items.drag_payload(map);
        self
    }

    /// A tile drag carries `payload` of it too, beside the payloads given before (`CollectionProps::carry`).
    #[must_use]
    pub fn carry(mut self, payload: DragPayload) -> Self {
        self.items = self.items.carry(payload);
        self
    }

    /// Takes the drops of `kind` from drags that did not start in the grid; kinds given earlier come first.
    #[must_use]
    pub fn takes_drop(mut self, kind: DropKind<'a, K>) -> Self {
        self.drops.push(kind);
        self
    }

    /// The selected tiles, or the lead when none is selected: what a rating key rates. The caller's binding when it
    /// holds one, else the selection the item step keeps.
    fn rated(&mut self, cx: &Cx<'_, Self>) -> Vec<K> {
        let held = self.selection.as_mut().map(Bind::reborrow).and_then(|bind| bind.get());
        let selection = match held {
            Some(Mixed::Same(selection)) => Some(selection),
            Some(_) => None,
            None => cx.collection_selection().cloned(),
        };
        match selection {
            Some(selection) if !selection.items.is_empty() => selection.items,
            Some(selection) => selection.lead.into_iter().collect(),
            None => Vec::new(),
        }
    }

    /// A card is the picture plus what the tile adds around it in every tiling.
    fn laid_out(&self, source: &dyn ItemSource<K>, room: Vec2, item: Option<Vec2>, cx: &StyleCx<'_>) -> GridLayout {
        let width = room.x.max(1.0);
        let style = GridSizes::of(cx, self);
        let mut spacing = self.arrange_spacing(&style);
        let around = style.around;
        // A card never outgrows the grid: in a column narrower than a card the card takes the column.
        let mut side = self.picture_side(&style, item, around).min(width - 2.0 * spacing.inset - around.size().x).max(1.0);
        let aspect = self.picture_aspect(item, around);
        let tail_height = self.items.row_height.of(cx);
        let groups = self.shown_groups();
        let one_row = self.scrolls_along_row();
        let rule = if self.justified || one_row { ColumnRule::Zoom } else { self.column_rule };
        let arranged = self.justified || !self.groups.is_empty() || !self.tail.is_empty() || rule != ColumnRule::Zoom;
        let aspects = if arranged { aspects_of(source) } else { Vec::new() };
        let mut columns = None;
        let mut fitted = false;
        match rule {
            ColumnRule::Zoom => {}
            ColumnRule::FillRow | ColumnRule::Exactly(_) => {
                let count = match rule {
                    ColumnRule::Exactly(count) => normalize_columns(count),
                    _ => columns_in(width, side + around.width(), spacing.gap),
                };
                side = ((width - (count - 1) as f32 * spacing.gap) / count as f32 - around.width()).max(1.0);
                spacing.inset = 0.0;
                columns = Some(count);
            }
            ColumnRule::FitToView { most_columns } => {
                spacing.inset = 0.0;
                let (count, fit) = fit_candidates(aspects.len(), most_columns, |count| {
                    let mut minimum = arrange(&aspects, &groups, width, Tiling::columns(1.0, aspect, count), spacing, around);
                    minimum.add_tail(self.tail.len(), tail_height, width, spacing);
                    let rows = minimum.rows.len();
                    let fixed = minimum.height - rows as f32 / aspect;
                    let across = (width - (count - 1) as f32 * spacing.gap) / count as f32 - around.width();
                    let down = if room.y < fixed {
                        0.0
                    } else if rows == 0 {
                        across
                    } else {
                        (room.y - fixed) * aspect / rows as f32
                    };
                    across.min(down)
                });
                if fit >= 1.0 && room.y.is_finite() {
                    side = fit;
                    columns = Some(count);
                    fitted = true;
                } else {
                    // Fixed headers and tails can exceed the room; ordinary scrolling keeps them reachable.
                    spacing = self.arrange_spacing(&style);
                }
            }
        }
        if self.justified || !self.groups.is_empty() || !self.tail.is_empty() || columns.is_some() {
            let tiling = if self.justified {
                Tiling::justified(side)
            } else if let Some(columns) = columns {
                Tiling::columns(side, aspect, columns)
            } else {
                Tiling::cards(side, aspect)
            };
            let mut arrangement = arrange(&aspects, &groups, width, tiling, spacing, around);
            arrangement.add_tail(self.tail.len(), tail_height, width, spacing);
            // A rule has nothing to pin.
            arrangement.header_scroll = if self.group_heads == GroupHeads::Rule { HeaderScroll::WithTiles } else { self.header_scroll };
            if fitted {
                let occupied = columns.unwrap_or(1) as f32 * (side + around.width()) + columns.unwrap_or(1).saturating_sub(1) as f32 * spacing.gap;
                let by = vec2((width - occupied).max(0.0) / 2.0, (room.y - arrangement.height).max(0.0) / 2.0);
                for picture in &mut arrangement.tiles {
                    if *picture != Rect::NOTHING {
                        *picture = picture.translate(by);
                    }
                }
                for row in &mut arrangement.rows {
                    row.top += by.y;
                }
                for rect in arrangement.headers.iter_mut().chain(&mut arrangement.tails) {
                    *rect = rect.translate(vec2(0.0, by.y));
                }
                arrangement.height += by.y;
            }
            GridLayout::arranged(arrangement, width, around).shared_by(columns.filter(|_| !fitted))
        } else if one_row {
            GridLayout::row(source, spacing.inset, style.card(side, aspect, around), spacing.gap)
        } else {
            GridLayout::equal(source, width, spacing.inset, style.card(side, aspect, around), spacing.gap)
        }
    }

    /// The side of a card's picture: the largest tile's (`item`, as the items step measured it) less what a tile adds
    /// around its picture, with `content_cells`; else the zoomed thumbnail side.
    fn picture_side(&self, style: &GridSizes, item: Option<Vec2>, around: Around) -> f32 {
        match item.filter(|_| self.content_cells) {
            Some(item) => (item.x - around.size().x).max(1.0),
            None => style.picture_side(self.factor as f32, self.thumb_size),
        }
    }

    /// Content cells preserve the measured picture's shape as well as its width.
    fn picture_aspect(&self, item: Option<Vec2>, around: Around) -> f32 {
        if let Some(item) = item.filter(|_| self.content_cells) {
            let picture = item - around.size();
            if picture.x > 0.0 && picture.y > 0.0 {
                return picture.x / picture.y;
            }
        }
        if self.aspect.is_finite() && self.aspect > 0.0 { self.aspect } else { 1.0 }
    }

    /// The row that holds the lead while the grid has focus, when the grid has an arrangement.
    fn lead_slot(&self, cx: &Cx<'_, Self>) -> Option<Slot> {
        if !cx.is_focused() {
            return None;
        }
        let at = cx.collection_lead()?;
        let laid = self.laid.borrow();
        let arrangement = laid.as_ref()?.arrangement()?;
        Some(slot_at(&arrangement.starts, arrangement.tiles.len(), at))
    }

    /// The outline position of the first tail row in this pass's layout, when the grid has one.
    fn tail_from(&self) -> Option<usize> {
        self.laid.borrow().as_ref().and_then(|layout| layout.arrangement().map(|arrangement| arrangement.tail_from()))
    }

    /// The groups as they show: under `Rule` every group is open, whatever the app declared.
    fn shown_groups(&self) -> Cow<'a, [TileGroup<K>]> {
        match self.group_heads {
            GroupHeads::Titled => Cow::Borrowed(self.groups),
            GroupHeads::Rule => Cow::Owned(self.groups.iter().map(|group| group.clone().open(true)).collect()),
        }
    }

    /// Every tile ends on a divider: `row_rules`, for bare tiles only.
    fn ruled_rows(&self) -> bool {
        self.row_rules && !self.card && self.caption == CaptionPlace::None
    }

    /// The spacing of this grid's arrangement: a divider head under ruled rows takes no height, since the row above
    /// it already ends on a divider.
    fn arrange_spacing(&self, style: &GridSizes) -> ArrangeSpacing {
        let ruled = self.group_heads == GroupHeads::Rule;
        let spacing = style.spacing(self.caption).ruled(ruled);
        if ruled && self.ruled_rows() { ArrangeSpacing { group_header: 0.0, ..spacing } } else { spacing }
    }

    /// Group headers open and close their group: only titled heads do.
    fn collapses(&self) -> bool {
        self.collapsible && self.group_heads == GroupHeads::Titled
    }

    fn group_rect(rect: Rect, view: Rect, rtl: bool) -> Rect {
        if rtl {
            Rect::from_min_max(pos2(view.min.x + view.max.x - rect.max.x, rect.min.y), pos2(view.min.x + view.max.x - rect.min.x, rect.max.y))
        } else {
            rect
        }
    }

    /// Declares the insert gaps of the tiles in view, none while the grid's own drag is held: the gap before each tile
    /// in view, and the end gap with the last tile in view. The gaps are named by display position, so rows scrolled
    /// out of view change no position.
    fn place_gaps(&mut self, clip: Rect, cx: &mut PartsCx<'_, Self>) {
        let dragging = crate::runtime::drag::active::<ListDrag<K>>(cx.ui.ctx()).is_some_and(|drag| drag.list == cx.id);
        if self.insert_gaps.is_none() || dragging {
            return;
        }
        let gaps = {
            let laid = self.laid.borrow();
            let Some(layout) = laid.as_ref() else { return };
            let (view, offset) = (cx.content_rect, cx.offset());
            let mut shown = Vec::new();
            layout.visible(offset, view.size(), &mut shown);
            let tiles: Vec<usize> = shown.into_iter().filter_map(|at| layout.tile_at(at)).collect();
            let count = layout.tiles();
            let end = (count > 0 && tiles.last() == Some(&(count - 1))).then_some(count);
            let width = cx.style.insert_width;
            let rtl = cx.flow.is_rtl();
            tiles
                .into_iter()
                .chain(end)
                .filter_map(|at| layout.gap(at, offset, width).map(|gap| (at, Self::group_rect(gap.translate(view.min.to_vec2()), view, rtl))))
                .filter(|(_, rect)| rect.intersects(clip))
                .collect::<Vec<_>>()
        };
        let priority = HitPriority::new(HitLevel::Edge, 0);
        for &(at, rect) in &gaps {
            cx.part(GAP.at(at as u64), rect).sense(Sense::CLICK | Sense::FOCUS).priority(priority).over().focusable().state_layer();
        }
        if !gaps.is_empty() {
            cx.roving(Roving::new(NavShape::Flat));
        }
        self.placed_gaps = gaps;
    }

    /// The header row of `group`: a heading at the group's depth, with its icon and its detail at the end, and a
    /// disclosure column the grid owns when the groups open and close.
    fn header_row(&self, group: &TileGroup<K>, state: RowState) -> ListRow<'static> {
        let mut row = ListRow::new(group.title.clone()).heading().rows(self.items.row_height).node(false).depth(group.depth).state(state);
        if self.collapses() {
            row = row.group(group.open).disclosure_by_host();
        }
        if let Some(icon) = &group.icon {
            row = row.icon(IconSpec::svg(icon.clone()));
        }
        if !group.detail.is_empty() {
            row = row.trailing(group.detail.clone());
        }
        row
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Component for TileGrid<'_, K> {
    const ROLE: Role = Role::LIST_BOX;
    const OVERLAYS: bool = false;
    type Style = TileGridStyle;
    type Output = TileGridOutput<K>;

    fn style(cx: &StyleCx<'_>, _: TileGridStyleKey<K>) -> TileGridStyle {
        TileGridStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            surface: None,
            pinned: cx.color(cx.tokens.color.surface.panel),
            header: cx.adjusted_style(ListRow::style(cx, ListRow::new(Label::default()).heading().style_key())),
            insert: cx.color(cx.tokens.color.accent.indicator),
            insert_idle: cx.color(cx.tokens.color.text.muted),
            insert_width: cx.tokens.size.icon.lg,
        }
    }

    /// One pointer part per header in view, over the tiles, and a disclosure part in it when headers collapse; one
    /// pointer part per tail row in view; one focusable part per insert gap in view.
    fn parts(&mut self, area: Rect, cx: &mut PartsCx<'_, Self>) {
        self.placed.clear();
        self.placed_tail.clear();
        self.tail_under_row = false;
        self.placed_gaps.clear();
        self.group_gaps.clear();
        self.place_gaps(area, cx);
        let Some(arrangement) = self.laid.borrow().as_ref().and_then(|layout| layout.arrangement().cloned()) else { return };
        let (view, offset, rtl) = (cx.content_rect, cx.offset(), cx.flow.is_rtl());
        let rule = self.group_heads == GroupHeads::Rule;
        let pinned = arrangement.pinned(offset.y as f32);
        let shift = view.min.to_vec2() - vec2(offset.x as f32, offset.y as f32);
        if self.can_move_groups && !rule {
            self.group_gaps.extend(arrangement.headers.iter().map(|header| {
                let y = header.top() + shift.y;
                [pos2(view.left(), y), pos2(view.right(), y)]
            }));
            let bottom = arrangement.tails.first().map_or(arrangement.height, Rect::top) + shift.y;
            self.group_gaps.push([pos2(view.left(), bottom), pos2(view.right(), bottom)]);
        }
        let clip = area;
        // Headers and tail rows end at the scroll bar while it shows, so a header's detail stays clear of it.
        let clear = cx.rows_view().unwrap_or(view);
        let clear_of_bar = |rect: Rect| Rect::from_x_y_ranges(rect.min.x.max(clear.min.x)..=rect.max.x.min(clear.max.x), rect.y_range());
        for (group, header) in arrangement.headers.iter().enumerate() {
            let (rect, held) = match pinned {
                Some((at, lifted)) if at == group => (lifted, true),
                _ => (*header, false),
            };
            let rect = clear_of_bar(Self::group_rect(rect.translate(shift), view, rtl));
            let Some(declared) = self.groups.get(group) else { continue };
            // A view narrower than the header's inset and the bar leaves the header no width, and it takes no part.
            if rect.width() <= 0.0 || !rect.intersects(clip) {
                continue;
            }
            if rule {
                // A divider takes no press and no stop: its part only carries the heading node.
                self.placed.push(Placed { group, rect, pinned: false, toggle: false });
                cx.part(section_part(&declared.key), rect);
                continue;
            }
            let column = self
                .header_row(declared, RowState::default())
                .disclosure_at(&cx.style.header, rect, rtl, &|run| cx.layout_at(run, f32::INFINITY).size().x);
            self.placed.push(Placed { group, rect, pinned: held, toggle: column.is_some() });
            if self.renaming_group == Some(group) {
                cx.part(section_part(&declared.key), rect);
                continue;
            }
            let priority = HitPriority::new(HitLevel::Edge, 0);
            let sense = Sense::CLICK | Sense::TAKE_FOCUS | if self.can_move_groups { Sense::DRAG } else { Sense::empty() };
            cx.part(section_part(&declared.key), rect).sense(sense).priority(priority).over().pointer_only(HEADER_KEYS);
            if let Some(column) = column {
                cx.part(TOGGLE.at(group as u64), column).sense(Sense::CLICK).priority(priority).over().pointer_only(HEADER_KEYS);
            }
        }
        for (at, (row, rect)) in self.tail.iter().zip(&arrangement.tails).enumerate() {
            let rect = clear_of_bar(Self::group_rect(rect.translate(shift), view, rtl));
            if rect.width() <= 0.0 || !rect.intersects(clip) {
                continue;
            }
            self.placed_tail.push((at, rect));
            let priority = HitPriority::new(HitLevel::Edge, 0);
            cx.part(section_part(&row.key), rect).sense(Sense::CLICK | Sense::TAKE_FOCUS).priority(priority).over().pointer_only(TAIL_KEYS);
        }
        if self.ruled_rows() {
            let last_row_end = arrangement.rows.last().map(|row| row.top + row.height);
            self.tail_under_row = last_row_end.zip(arrangement.tails.first()).is_some_and(|(end, tail)| (tail.top() - end).abs() < 0.5);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.can_move_groups && self.group_heads == GroupHeads::Titled {
            for placed in &self.placed {
                let group = &self.groups[placed.group];
                if cx
                    .part_if_declared(section_part(&group.key))
                    .is_some_and(|part| matches!(part.press.phase, PressPhase::DragStart { start, .. } if start.button == PointerButton::Primary))
                {
                    // DragStart starts the drag once; a rerun receives only its own input.
                    cx.start_drag(GroupDrag { list: cx.core.id, key: group.key.clone() }, DragPreview::Named(group.title.clone().into()));
                }
            }
            let target = (!self.group_gaps.is_empty()).then(|| GroupDrop {
                list: cx.core.id,
                keys: self.groups.iter().map(|group| group.key.clone()).collect(),
                gaps: self.group_gaps.clone(),
            });
            if let Some(target) = target
                && let Some((group, to, _)) = cx.drop_target::<GroupDrag<K>, _>(&target)
            {
                // A drop is taken once; Escape cancels before targets run.
                self.events.push(GridEvent::GroupMoved { group, to });
            }
        }
        for rating in 0..=MAX_RATING {
            let mut pressed = 0;
            match self.rating_keys {
                RatingKeys::None => {}
                RatingKeys::Digits => {
                    while cx.intents().take_exact(&Intent::Digit(rating)) {
                        pressed += 1;
                    }
                }
                RatingKeys::CommandDigits => {
                    let chord = Chord::new(Mods::CMD, DIGITS[usize::from(rating)]);
                    cx.claim(chord);
                    while cx.take_claimed(chord) {
                        pressed += 1;
                    }
                }
            }
            for _ in 0..pressed {
                let keys = self.rated(cx);
                if !keys.is_empty() {
                    self.events.push(GridEvent::Rate { keys, rating });
                }
            }
        }
        if self.zooms() {
            // A chord is input: a second pass of the frame takes none, so it neither steps again nor names a point.
            let reset = (self.rating_keys != RatingKeys::CommandDigits).then_some((Key::Num0, ZoomStep::Reset));
            let label = cx.core.label_arc();
            for (key, step) in [(Key::Equals, ZoomStep::In), (Key::Plus, ZoomStep::In), (Key::Minus, ZoomStep::Out)].into_iter().chain(reset) {
                let chord = Chord::new(Mods::CMD, key);
                cx.claim(chord);
                while cx.take_claimed(chord) {
                    self.step_zoom(&label, |value, steps| steps.step(value, step));
                    self.chord_at = crate::runtime::pointer::frame(&cx.core.ctx).pos;
                }
            }
        }
        for (at, _) in self.placed_gaps.clone() {
            if cx.part_activated(GAP.at(at as u64)).is_some() {
                self.events.push(GridEvent::Insert { at });
            }
        }
        let placed = if self.group_heads == GroupHeads::Rule { Vec::new() } else { self.placed.clone() };
        for Placed { group, .. } in placed {
            let Some(declared) = self.groups.get(group) else { continue };
            let part = section_part(&declared.key);
            let toggle = TOGGLE.at(group as u64);
            let open = declared.open;
            if let Some(result) = cx.part_if_declared(part)
                && let PressPhase::Release { start, click: true, .. } = result.press.phase
            {
                if start.button == PointerButton::Primary && start.clicks == 2 && self.can_rename_section(&declared.key) {
                    crate::contract::request_rename(&cx.core.ctx, cx.core.id, &declared.key);
                    continue;
                }
                let mods = crate::runtime::pointer::frame(&cx.core.ctx).pick_mods;
                if start.button == PointerButton::Primary {
                    self.events.push(GridEvent::GroupPicked { group, mods });
                }
            } else if cx.part_activated(part) == Some(FireSource::Access) {
                self.events.push(GridEvent::GroupPicked { group, mods: Mods::NONE });
            }
            if self.collapses() && cx.part_activated(toggle).is_some() {
                self.events.push(GridEvent::GroupOpen { group, open: !open });
            }
        }
        for (at, _) in self.placed_tail.clone() {
            let key = &self.tail[at].key;
            let part = section_part(key);
            let clicked = cx.part_if_declared(part).is_some_and(
                |result| matches!(result.press.phase, PressPhase::Release { start, click: true, .. } if start.button == PointerButton::Primary),
            );
            if clicked || cx.part_activated(part) == Some(FireSource::Access) {
                self.tail_clicked.push(key.clone());
            }
        }
        if self.collapses() {
            // The collection handles selection of a selectable section. Take only disclosure requests here.
            while let Some(request) = cx
                .intents()
                .take_access_where(|request| matches!(request.action, craft_behavior::AccessAction::Expand | craft_behavior::AccessAction::Collapse))
            {
                let Some(target) = request.target else { continue };
                let wanted = request.action == craft_behavior::AccessAction::Expand;
                let owner = self
                    .placed
                    .iter()
                    .map(|placed| placed.group)
                    .find(|group| section_part(&self.groups[*group].key) == target || TOGGLE.at(*group as u64) == target);
                if let Some(group) = owner {
                    self.events.push(GridEvent::GroupOpen { group, open: wanted });
                }
            }
        }
    }

    /// A heading node per header, a list item node per tail row and a button per insert gap in view.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(label) = self.insert_gaps {
            for &(at, _) in &self.placed_gaps {
                access.node(GAP.at(at as u64), Role::BUTTON).name = Name::Text(cx.env.resolve(&label(at)).as_str().to_owned());
            }
        }
        let headers = self.placed.iter().map(|placed| Slot::Header(placed.group));
        let tails = self.placed_tail.iter().map(|&(at, _)| Slot::Tail(at));
        for slot in headers.chain(tails) {
            match slot {
                Slot::Header(group) => {
                    let Some(group) = self.groups.get(group) else { continue };
                    let selectable = self.group_heads == GroupHeads::Titled && group.selectable;
                    let role = if selectable { Role::LIST_BOX_OPTION } else { Role::HEADING };
                    let node = access.node(section_part(&group.key), role);
                    if selectable {
                        let selected = cx.collection_selection().is_some_and(|held| held.contains(&group.key));
                        node.flags.set(Flags::SELECTED, selected);
                    } else {
                        node.level(GROUP_LEVEL);
                    }
                    node.name = Name::Text(if group.detail.is_empty() { group.title.clone() } else { format!("{}, {}", group.title, group.detail) });
                    if self.collapses() {
                        node.expanded = Some(group.open);
                    }
                }
                Slot::Tail(at) => {
                    let row = &self.tail[at];
                    let node = access.node(section_part(&row.key), Role::LIST_ITEM);
                    node.name = Name::Text(cx.env.resolve(&row.label).as_str().to_owned());
                    // A tail row the host's selection names is the chosen row, as a selected header is.
                    if cx.collection_selection().is_some_and(|held| held.contains(&row.key)) {
                        node.flags.set(Flags::SELECTED, true);
                    }
                }
                Slot::Tile(_) => {}
            }
        }
    }

    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let lead = self.lead_slot(cx);
        for placed in &self.placed {
            let Some(group) = self.groups.get(placed.group) else { continue };
            if self.renaming_group == Some(placed.group) {
                continue;
            }
            let rect = placed.rect;
            if self.group_heads == GroupHeads::Rule {
                // The divider runs through the middle of its row, as a list's rule head draws it, so the rows above
                // and below it sit the same distance away.
                if placed.group > 0 && !self.ruled_rows() {
                    let y = rect.center().y;
                    ui.draw().rule(RuleKind::Divider, pos2(rect.left(), y), pos2(rect.right(), y));
                }
                continue;
            }
            if placed.pinned {
                let draw = ui.draw();
                draw.fill(&PaintShape::Rect(rect, CornerRadius::ZERO), style.pinned);
                draw.edge_rule(RuleKind::Divider, rect, RectSide::Bottom);
            }
            let selected = group.selectable && cx.collection_selection().is_some_and(|held| held.contains(&group.key));
            let state = RowState { emphasized: lead == Some(Slot::Header(placed.group)), ..RowState::default() };
            let header = self.header_row(group, state);
            // The header's text is cut at its end, which stops at the scroll bar while the bar shows.
            ui.clipped(rect, |ui| {
                ui.face(section_part(&group.key), if selected { header.selected(true) } else { header });
                if placed.toggle {
                    let disclosure = Disclosure::new(Bind::given(group.open)).node(false).label(group.title.clone());
                    ui.face(TOGGLE.at(placed.group as u64), disclosure);
                }
            });
        }
        for &(at, rect) in &self.placed_tail {
            let row = &self.tail[at];
            if at == 0 && !self.tail_under_row {
                ui.draw().edge_rule(RuleKind::Divider, rect, RectSide::Top);
            }
            let state = RowState { emphasized: lead == Some(Slot::Tail(at)), ..RowState::default() };
            let selected = cx.collection_selection().is_some_and(|held| held.contains(&row.key));
            ui.clipped(rect, |ui| {
                ui.face(
                    section_part(&row.key),
                    ListRow::new(row.label.clone()).rows(self.items.row_height).node(false).state(state).selected(selected),
                );
            });
        }
        // The gap under the pointer shows where an insertion lands; the part's state layer shows hover and focus.
        for &(at, rect) in &self.placed_gaps {
            let hovered = cx.part_if_declared(GAP.at(at as u64)).is_some_and(|result| result.hovered);
            if hovered {
                let line = PaintShape::Path(vec![rect.center_top(), rect.center_bottom()]);
                ui.draw().stroke(&line, StrokeWidth::Thick, style.insert);
            }
            let ink = if hovered { style.insert } else { style.insert_idle };
            // The insertion target must be discoverable before the pointer is over it.
            let center = rect.center();
            let radius = (rect.width() * 0.4).min(9.0);
            let arm = radius * 0.45;
            let draw = ui.draw();
            draw.fill(&PaintShape::Circle(center, radius), style.pinned);
            draw.stroke(&PaintShape::Circle(center, radius), StrokeWidth::Thin, ink);
            draw.stroke(&PaintShape::Path(vec![center - vec2(arm, 0.0), center + vec2(arm, 0.0)]), StrokeWidth::Medium, ink);
            draw.stroke(&PaintShape::Path(vec![center - vec2(0.0, arm), center + vec2(0.0, arm)]), StrokeWidth::Medium, ink);
        }
    }

    /// The grid's events are the digits' and the stars' ratings, in that order, besides the collection's own. The
    /// collection's events on a header row are the group events instead: Enter picks the group, the context-menu
    /// key asks for its menu, Left and Right open and close it, and the lead on it is not reported. A tail row keeps its
    /// Enter and the lead on it, and adds its click as `CollectionEvent::Activate`; it has no menu. A bound zoom takes
    /// the wheel's and the pinch's `CollectionEvent::Zoom` here, after `content` named the point it keeps in place, and
    /// the event is not reported.
    fn finish(mut self, mut cx: Cx<'_, Self>) -> TileGridOutput<K> {
        let selected = self.rated(&cx);
        let mut response = cx.collection_response();
        let label = cx.core.label_arc();
        for event in &response.events {
            if let CollectionEvent::Zoom { factor, .. } = event {
                self.step_zoom(&label, |value, _| value * f64::from(*factor));
            }
        }
        if matches!(self.zoom, GridZoom::Bound(..)) {
            response.events.retain(|event| !matches!(event, CollectionEvent::Zoom { .. }));
        }
        let collapses = self.collapses();
        let mut events = self.events;
        // Only a pass with events reads the pointer, so a pass without one does not depend on it.
        let mods = if response.events.is_empty() { Mods::NONE } else { crate::runtime::pointer::frame(&cx.core.ctx).pick_mods };
        let group_of = |key: &K| self.groups.iter().position(|group| group.key == *key);
        let is_tail = |key: &K| self.tail.iter().any(|row| row.key == *key);
        let mut kept = Vec::with_capacity(response.events.len());
        for event in std::mem::take(&mut response.events) {
            let tail_menu = matches!(&event, CollectionEvent::ContextMenu(request) if is_tail(&request.key));
            if tail_menu {
                continue;
            }
            let header = match &event {
                CollectionEvent::Activate(key) => group_of(key),
                CollectionEvent::ContextMenu(request) => group_of(&request.key),
                CollectionEvent::Open(change) => group_of(&change.key),
                CollectionEvent::Rename(edit) => match edit {
                    EditEvent::Begin { before: Mixed::Same(rename), .. } => group_of(&rename.key),
                    _ => edit.landed().and_then(|rename| group_of(&rename.key)),
                },
                _ => None,
            };
            if let Some(group) = header {
                match event {
                    CollectionEvent::Activate(_) if self.groups[group].selectable && collapses => {
                        events.push(GridEvent::GroupOpen { group, open: !self.groups[group].open });
                    }
                    CollectionEvent::Activate(_) => events.push(GridEvent::GroupPicked { group, mods }),
                    CollectionEvent::ContextMenu(request) => events.push(GridEvent::GroupMenu { group, at: request.at }),
                    CollectionEvent::Open(change) => events.push(GridEvent::GroupOpen { group, open: change.open }),
                    CollectionEvent::Rename(EditEvent::Commit { before: Mixed::Same(before), after, .. }) => {
                        let title = after.name.trim();
                        if !title.is_empty() && title != before.name {
                            events.push(GridEvent::GroupRenamed { group, title: title.to_owned() });
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match event {
                CollectionEvent::Item(key, TilePartEvent::Rate(rating)) => {
                    // Stars on a selected tile rate the whole selection.
                    let keys = if selected.contains(&key) { selected.clone() } else { vec![key] };
                    events.push(GridEvent::Rate { keys, rating });
                }
                CollectionEvent::Toggle(edit) if self.checks => {
                    // The check column does not sweep, so each flip arrives whole as a `Set`.
                    if let Some(SweepStep::Flip(toggle)) = SweepApply::default().feed(&edit) {
                        kept.push(CollectionEvent::Item(toggle.key, TilePartEvent::Check { mods: Mods::NONE }));
                    }
                }
                other => kept.push(other),
            }
        }
        for key in self.tail_clicked {
            let reported = kept.iter().any(|event| matches!(event, CollectionEvent::Activate(done) if *done == key));
            if !reported {
                kept.push(CollectionEvent::Activate(key));
            }
        }
        response.events = kept;
        // A tail row has no menu: its request is dropped above, and so is the request the grid would carry for it.
        response.menu = response.menu.filter(|request| !is_tail(&request.key));
        let headers = self.placed.iter().map(|placed| (placed.group, placed.rect)).collect();
        TileGridOutput { response, events, headers }
    }
}

/// The highest rating a digit key sets.
const MAX_RATING: u8 = 5;
/// The keys of the digits 0 to `MAX_RATING`.
const DIGITS: [Key; 6] = [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5];

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Collection for TileGrid<'_, K> {
    type Key = K;
    type ItemLayout = GridLayout;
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

    /// One row of equal cards (`one_row`).
    fn scrolls_along_row(&self) -> bool {
        self.items.overflow == craft_behavior::Axis::X && self.fits_one_row()
    }

    /// A bound zoom takes the wheel's zoom share; a fixed one is the host's. Cards fitted to the view have no zoom, but
    /// justified tiles and one row do not follow the column rule.
    fn zooms(&self) -> bool {
        let fitted = matches!(self.column_rule, ColumnRule::FitToView { .. }) && !self.justified && !self.scrolls_along_row();
        matches!(self.zoom, GridZoom::Bound(..)) && !fitted
    }

    /// While the zoom is bound: the point of this pass's wheel or pinch zoom, else the pointer a zoom chord was taken
    /// at in this pass's `update`; `None` keeps the first row in view.
    fn zoom_anchor(&self, wheel: Option<Pos2>) -> Option<Pos2> {
        if self.zooms() { wheel.or(self.chord_at) } else { None }
    }

    /// The tiles with a header row before each group, then the tail rows: the rows the item step walks and the layout
    /// places.
    fn filtered<'s>(&self, source: &'s dyn ItemSource<K>, _: &crate::runtime::env::Env, _: Option<&K>) -> Option<Box<dyn ItemSource<K> + 's>> {
        (!self.groups.is_empty() || !self.tail.is_empty()).then(|| {
            Box::new(Outline::new(source, &self.shown_groups(), self.tail, self.collapses(), self.group_heads)) as Box<dyn ItemSource<K> + 's>
        })
    }

    fn item_layout(&self, source: &dyn ItemSource<K>, width: f32, cx: &StyleCx<'_>) -> GridLayout {
        let layout = self.laid_out(source, vec2(width, f32::INFINITY), None, cx);
        *self.laid.borrow_mut() = Some(layout.clone());
        layout
    }

    fn measures_items(&self) -> bool {
        self.content_cells
    }

    /// Thumbnail cards take their size from the zoom, not from their tiles: the grid asks for its card columns.
    fn width_from_items(&self) -> bool {
        self.content_cells
    }

    /// The caption place, the detail line, the card look, the picture edge, the row rules, the actions' place and whether checks show, which `dress`
    /// gives every tile.
    fn dress_inputs(&self) -> u64 {
        use std::hash::{Hash as _, Hasher as _};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (
            self.caption,
            self.detail_line,
            self.card,
            self.card_text,
            self.caption_type,
            self.regular_card_padding,
            self.picture_edge,
            self.card_mark,
            self.row_rules,
            self.action_place,
            self.checks,
            self.name_lines,
        )
            .hash(&mut hasher);
        hasher.finish()
    }

    /// The width of the requested card columns, their gaps and the content inset.
    fn ideal_width(&self, item: Option<Vec2>, line: crate::contract::Line, cx: &StyleCx<'_>) -> f32 {
        // Content cells take their side from their tiles: with no tiles there is no card to ask room for, and the empty
        // text decides the width.
        if self.content_cells && line.run == 0.0 {
            return 0.0;
        }
        let style = GridSizes::of(cx, self);
        let around = style.around;
        let aspect = self.picture_aspect(item, around);
        let card = style.card(self.picture_side(&style, item, around), aspect, around).x;
        // At least one card: in a narrower column the cards shrink, and the grid would measure shorter than it shows
        // in the wider column it is given.
        let columns = self.card_columns.max(1) as f32;
        // Half a point over, so the division that counts the columns back never rounds below `columns`.
        let spacing = style.spacing(self.caption);
        columns * card + (columns - 1.0) * spacing.gap + 2.0 * spacing.inset + 0.5
    }

    fn item_layout_in_room(
        &self,
        _previous: Option<GridLayout>,
        source: &dyn ItemSource<K>,
        room: Vec2,
        item: Option<Vec2>,
        cx: &StyleCx<'_>,
    ) -> GridLayout {
        let layout = self.laid_out(source, room, item, cx);
        *self.laid.borrow_mut() = Some(layout.clone());
        layout
    }

    /// Columns that share the width reach the grid's end edge, where the scroll bar shows. Every other tiling keeps an
    /// inset from it.
    fn layout_beside_bar(&self, layout: &GridLayout, bar: f32) -> Option<GridLayout> {
        layout.narrower(bar)
    }

    fn layout_settled(&self, layout: &GridLayout) {
        *self.laid.borrow_mut() = Some(layout.clone());
    }

    /// Every tile gets the grid's caption place, detail line, picture edge, row rules and actions' place, the card look, and its
    /// row's rename state. Under `checks` a tile's check is its own selection, so the app keeps no second copy of it.
    fn dress<'r>(&self, tile: Self::Item<'r>, row: &RowState) -> Self::Item<'r> {
        let tile = self
            .arranged(tile)
            .caption(self.caption)
            .detail_line(self.detail_line)
            .ruled_row(self.ruled_rows())
            .renaming(row.renaming)
            .selected(row.selected);
        if self.checks { tile.check(if row.selected { ToggleState::On } else { ToggleState::Off }) } else { tile }
    }

    fn rename_problem(&self, key: &K, name: &str) -> Option<Label> {
        self.rename_check.as_ref()?.problem(key, name)
    }

    fn can_rename(&self, key: &K) -> bool {
        self.can_rename.as_ref().is_none_or(|test| test.passes(key))
    }

    fn can_rename_section(&self, key: &K) -> bool {
        self.can_rename_groups
            && self.group_heads == GroupHeads::Titled
            && self.can_rename(key)
            && self.groups.iter().any(|group| group.key == *key && !group.title.trim().is_empty())
    }

    fn rename_draft(&self, key: &K) -> Option<String> {
        self.groups.iter().find(|group| group.key == *key).map(|group| group.title.clone())
    }

    fn renaming_section(&mut self, key: &K) {
        self.renaming_group = self.groups.iter().position(|group| group.key == *key);
    }

    fn drag_scroll_pointer(&self, cx: &Cx<'_, Self>) -> Option<Pos2> {
        cx.dragging::<GroupDrag<K>>().filter(|(drag, _)| drag.list == cx.core.id).map(|(_, point)| point)
    }

    fn can_drag(&self, key: &K) -> bool {
        self.can_drag.as_ref().is_none_or(|test| test.passes(key))
    }

    fn drops(&self) -> &[DropKind<'_, K>] {
        &self.drops
    }

    /// No drop lands on a tail row or after one; the app's test decides the rest.
    fn accepts(&self, drag: &ListDrag<K>, over: Option<&K>, insert: usize) -> bool {
        let on_tail = over.is_some_and(|key| self.tail.iter().any(|row| row.key == *key));
        let past_tail = self.tail_from().is_some_and(|from| !self.tail.is_empty() && insert > from);
        !on_tail && !past_tail && self.accepts.as_ref().is_none_or(|test| test.passes(drag, over, insert))
    }

    fn has_tail_body(&self) -> bool {
        self.tail_body.is_some()
    }

    fn show_tail_body(&mut self, ui: &mut Ui) {
        if let Some(body) = self.tail_body.as_mut() {
            body(ui);
        }
    }

    fn rename_editor(&mut self, ui: &mut Ui, draft: Bind<'_, String>, label: Rect, name: &str) -> Option<EditResponse<String>> {
        let field = crate::text::collection_rename_field(draft, name, &self.items);
        Some(field.show_at(ui, label))
    }
}
