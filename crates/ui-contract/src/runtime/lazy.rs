//! Out-of-view content: inside a scroll area, a child that is out of view does not run; it keeps what it last
//! showed: the extent it had in the last pass that showed it, at whatever room the scroll area has now, and the
//! stops it registered there, in their place in Tab order. A child no pass showed yet takes the estimate its user
//! gives (a `Lazy`'s argument, a collection's item layout). The kept extents are the one previous-pass state of the
//! run model, kept for every user in one store: `contract::Lazy` children and the rows of a collection. A scroll area
//! that does not run keeps its children's entries while it is among the last `PARKED` to leave the screen; one that runs
//! drops the entries it did not reach.
//!
//! The store also hands a scroll area, for the run that lays its content out, where its children start: the child
//! its scroll position names (`Anchor`) and the first child at or after the view's start, so the area keeps the
//! content in view in place when extents before it change.
//!
//! A memoized view (`contract::MemoView`) also keeps its last real run (`runtime::replay`): while it is settled, it
//! adds that run to the pass again in place of running, in view or not, inside a scroll area or not, in a later frame
//! or a later pass of the frame it ran in. It is settled when its props key is the one of that run and nothing else the
//! framework tracks has changed for it since (`settled`). Its entry outlives a few frames of absence.

use crate::runtime::egui::areas::Layer;
use crate::runtime::egui::{input as input_state, pass};
use crate::runtime::env::{Env, Flow};
use crate::runtime::focus::{self, Transcript};
use crate::runtime::frame::{self, PerViewport};
use crate::runtime::inputs::{self, Input};
use crate::runtime::layout_memory::{self, Handed};
use crate::runtime::reads::BindKey;
use crate::runtime::replay::{self, Record};
use crate::runtime::{Clip, Shift};
use crate::style::EnvKey;
use egui::emath::{GuiRounding as _, TSTransform};
use egui::epaint::text::FontCacheRevision;
use egui::{Context, Id, IdMap, IdSet, Layout, RecordShift, Rect, Ui, Vec2};
use smallvec::SmallVec;
use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// What a memoized view's run returned, kept for its replays.
pub(crate) type Output = Arc<dyn Any + Send + Sync>;

/// What a child's runs are keyed by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    /// Nothing: a `Lazy` child or collection row, which runs whenever it is in view.
    None,
    /// A memoized view's pre-run props and scope key, and the geometry its retained runs read.
    Memo(u128, u128),
}

impl Key {
    fn same_inputs(self, other: Self) -> bool {
        matches!((self, other), (Self::Memo(left, _), Self::Memo(right, _)) if left == right)
    }
}

/// The key of the geometry read by one retained run.
pub(crate) fn geometry_key(ctx: &Context, env: &Env, reads: &[TypeId]) -> u128 {
    let mut key = crate::contract::MemoKey::of_view(ctx);
    env.geometry_key(&mut key, reads);
    key.finish()
}

/// The view of the innermost scroll area, as the run that lays its content out sees it: the rect the pass shows,
/// placed where this run puts the content (a measuring run lays it out from offset zero).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct View {
    /// The scroll area; children's entries are kept under it.
    pub(crate) owner: Id,
    pub(crate) rect: Rect,
    /// The content's rect in this run: offset zero is its start edge (the right edge in a right-to-left flow).
    pub(crate) content: Rect,
    /// How far down this run lays the content out scrolled. It differs from the view's place in the content when the
    /// area's range shrinks in the pass: the view is then where the pass began, and the content where it ends.
    pub(crate) down: f32,
    /// The layer that owns the view and content rectangles.
    pub(crate) layer: Layer,
    /// The axes the area scrolls along (x, y).
    pub(crate) axes: (bool, bool),
    /// The view has scroll strips and only shows whole rows where they fit.
    pub(crate) whole_rows: bool,
    pub(crate) rtl: bool,
    /// The content runs in a unit its row counts in no room along x (`layout::counts_in_no_room`): what the view shows
    /// bounds nothing there.
    pub(crate) no_room_x: bool,
    /// How far past the view's end along x a child counts as in view: a shrinking row that scrolls counts the children
    /// its narrowing brings into view (`layout::body::run_shrinking`). 0 everywhere else.
    pub(crate) reach: f32,
}

/// The reveal geometry of a fitting strip row, kept across nested layout rooms.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StripRow {
    pub(crate) owner: Id,
    pub(crate) rect: Rect,
    pub(crate) layer: Layer,
    pub(crate) fits_width: bool,
}

impl View {
    /// Maps a rect from the UI's layer into the view's layer. Cross-layer reads require a fresh run.
    pub(crate) fn rect_from(self, ui: &Ui, rect: Rect) -> Rect {
        let from = ui.layer_id();
        if from == self.layer {
            return rect;
        }
        replay::scroll_map(ui.ctx(), from, self.layer) * rect
    }

    /// Whether the row fits between the strips vertically. The row is in the view's layer.
    pub(crate) fn fits_strip_row(self, row: Rect) -> bool {
        self.whole_rows && row.height() <= self.rect.height() + 0.5
    }

    /// Records a reveal row and whether its width fits, in this view's layer.
    pub(crate) fn reveal_row(self, row: Rect) -> Option<StripRow> {
        self.fits_strip_row(row).then_some(StripRow {
            owner: self.owner,
            rect: row,
            layer: self.layer,
            fits_width: row.width() <= self.rect.width() + 0.5,
        })
    }

    /// How far `rect` starts from the content's start edge, along each axis. The rect is in the view's layer.
    pub(crate) fn start_of(&self, rect: Rect) -> Vec2 {
        let x = if self.rtl { self.content.max.x - rect.max.x } else { rect.min.x - self.content.min.x };
        Vec2::new(x, rect.min.y - self.content.min.y)
    }

    /// The extent a child no pass showed yet takes when it is `along` long on the axes the area scrolls along. Across
    /// them it takes nothing: its content gives its width there once it ran, so a guess never widens the content.
    pub(crate) fn estimate(&self, along: f32) -> Vec2 {
        Vec2::new(if self.axes.0 { along } else { 0.0 }, if self.axes.1 { along } else { 0.0 })
    }

    /// How far past the view's end along x `rect` starts; negative when it starts before the end.
    pub(crate) fn past_end(&self, rect: Rect) -> f32 {
        if self.rtl { self.rect.min.x - rect.max.x } else { rect.min.x - self.rect.max.x }
    }

    /// The rect a child that meets it runs in: the view, with its `reach`.
    fn reached(&self) -> Rect {
        let mut rect = self.rect;
        if self.rtl {
            rect.min.x -= self.reach;
        } else {
            rect.max.x += self.reach;
        }
        rect
    }

    /// `rect` spanning the view across the axes the area does not scroll: a child no pass sized has no extent there
    /// yet, so only its place along the scrolled axes decides whether it meets the view.
    fn across(&self, rect: Rect) -> Rect {
        let x = if self.axes.0 { rect.x_range() } else { self.rect.x_range() };
        let y = if self.axes.1 { rect.y_range() } else { self.rect.y_range() };
        Rect::from_x_y_ranges(x, y)
    }

    /// The view moved by `offset`, with its area.
    fn moved(self, offset: Vec2) -> View {
        View { rect: self.rect.translate(offset), content: self.content.translate(offset), ..self }
    }
}

/// A scroll position named by content: the child `child` starts `at` from the view's start edge. The scroll area
/// keeps it with its offset (same memory, same lifetime) and derives the offset from it while the child is laid out
/// where the view can show it, so extents that change before the child do not move what is in view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Anchor {
    pub(crate) child: Id,
    pub(crate) at: Vec2,
    /// Named as the first child at or after the view's start ([`follow`]), not as a row a zoom or a reveal holds.
    pub(crate) edge: bool,
}

/// Where the children of a scroll area started in the real run that laid its content out, from the view's start.
#[derive(Clone, Debug, Default)]
pub(crate) struct Placed {
    /// The child the area's scroll position names, the child it glides to (`Lazy::reveal`) and the axes it scrolls
    /// along, as the area had them when the run began. They are the area's own state, not inputs of its children, so
    /// a replayed child reports against the area's current ones.
    names: (Option<Id>, Option<Id>, (bool, bool)),
    /// The view the run lays the content out for (`begin`), which a child's rect is placed from.
    view: Option<View>,
    /// The place and extent of the child the area's anchor names, when the run reached it.
    pub(crate) anchor: Option<(Vec2, Vec2)>,
    /// The first child, in flow order, that starts at or after the view's start, and its place.
    pub(crate) first: Option<(Id, Vec2)>,
    /// The place of the child the area glides to, when the run reached it.
    pub(crate) reveal: Option<Vec2>,
    /// The place of every child the run noted, run or not, in the order noted: what names the child holding the view's
    /// start edge (`BodyCx::child_at_view_start`) and the last child's start (`PastEnd`).
    pub(crate) starts: Arc<Vec<(Id, Vec2)>>,
    /// When the area is a bar's line, its rules and members in run order (`note_line`).
    pub(crate) line: Vec<LineItem>,
    /// The children that took a place, in run order, which the area keeps as its [`Siblings`] once its run ends.
    children: Vec<Child>,
}

/// How a child took its place in the real run that lays out its scroll area (`place`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Took {
    /// A `Lazy::mark`: no child, only a place to glide to.
    Mark,
    /// Out of view, at its kept extent: it did not run, so its stops have no bounds this pass.
    Skipped,
    /// It ran or replayed its last run.
    Ran,
}

crate::stays!(Took);

/// A child of a scroll area as the area's last real run placed it.
#[derive(Clone, Copy, Debug)]
struct Child {
    id: Id,
    rect: Rect,
    ran: bool,
}

/// The children of a scroll area that the last real run of its content placed, in run order: the neighbours a spatial
/// roving move looks past the built children for (`beside`).
#[derive(Clone, Debug, Default)]
struct Siblings {
    rtl: bool,
    children: Vec<Child>,
}

/// The neighbours of the child of a scroll area that holds a stop, where they did not run in the last pass: a spatial
/// roving move reaches into them as a collection's arrows reach rows it did not build (`focus::nav`).
#[derive(Clone, Debug)]
pub(crate) struct Beside {
    /// The stops the child holding the stop registered in its last run, in registration order.
    pub(crate) stops: Vec<crate::runtime::focus::StopKey>,
    /// Each neighbour before and after it that did not run, with how far its place lies from the child's, measured
    /// from the start edges of the flow.
    pub(crate) unbuilt: SmallVec<[(Id, Vec2); 2]>,
}

/// What a bar's line holds, in run order: a rule (`Component::RULE`) is the bar's to draw, and shows only when the member
/// after it shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LineItem {
    /// A rule: a line in `look` along `axis` through the middle of `rect`, in `clip`, both in its own `layer`.
    Rule { layer: Layer, rect: Rect, clip: Clip, axis: craft_behavior::Axis, look: crate::style::RuleLook },
    /// A member that is not a rule; `cut` when the bar's view shows it only in part, so it does not show.
    Member { cut: bool },
}

impl Shift for LineItem {
    fn shifted(&self, by: &RecordShift) -> Self {
        match self {
            LineItem::Rule { layer, rect, clip, axis, look } => {
                LineItem::Rule { layer: *layer, rect: rect.shifted(by), clip: clip.shifted(by), axis: *axis, look: *look }
            }
            LineItem::Member { cut } => LineItem::Member { cut: *cut },
        }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        match (self, to) {
            (LineItem::Rule { layer, rect, clip, axis, look }, LineItem::Rule { layer: to_layer, rect: to_rect, clip: to_clip, .. })
                if layer == to_layer =>
            {
                LineItem::Rule { layer: *layer, rect: rect.snapped(to_rect, within), clip: clip.snapped(to_clip, within), axis: *axis, look: *look }
            }
            _ => self.clone(),
        }
    }
}

impl Placed {
    /// No places yet, for an area that names `anchor` as its scroll position, glides to `reveal` and scrolls along
    /// `axes`.
    pub(crate) fn named(anchor: Option<Id>, reveal: Option<Id>, axes: (bool, bool)) -> Placed {
        Placed { names: (anchor, reveal, axes), ..Placed::default() }
    }

    /// Notes that the child `id` took a place `at` from the view's start and is `extent` long.
    pub(crate) fn note(&mut self, id: Id, at: Vec2, extent: Vec2) {
        self.note_at(id, at, extent, at);
    }

    /// Notes the anchor's place `at` and `extent`, with the child's actual `start` deciding whether it can be the
    /// first anchor. A centered grid cell tracks its row's top while starting inside the row.
    fn note_at(&mut self, id: Id, at: Vec2, extent: Vec2, start: Vec2) {
        let (anchor, reveal, axes) = self.names;
        if anchor == Some(id) {
            self.anchor = Some((at, extent));
        }
        if self.first.is_none() && (!axes.0 || start.x >= 0.0) && (!axes.1 || start.y >= 0.0) {
            self.first = Some((id, at));
        }
        if reveal == Some(id) {
            self.reveal = Some(at);
        }
        // Shared with the area's record only after the run, so a push never copies the list.
        Arc::make_mut(&mut self.starts).push((id, at));
    }

    /// The axes the area scrolls along, as it had them when the run began.
    pub(crate) fn axes(&self) -> (bool, bool) {
        self.names.2
    }
}

/// The id of the `Lazy` child whose key hashes to `key` (`lazy_key`) in the scroll area, or outside one the scope,
/// `owner`.
pub(crate) fn lazy_child(owner: Id, key: u64) -> Id {
    crate::runtime::memory::sub(owner, ("lazy", key))
}

/// The hash a `Lazy` child's key names it by.
pub(crate) fn lazy_key(key: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher as _;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

/// What a child of a scroll area does this pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Decision {
    /// A newly visible wrapped view also receives the footprint the sizing run planned for it.
    Run(Option<Vec2>),
    /// Out of view: it takes this extent and does not run.
    Skip(Vec2),
}

/// The most sizing measures a memoized view keeps (`Entry::measures`). A body measures a view in at most two layout
/// contexts in a pass (a capped body or a layer with a footer drafts it at its content height, then lays it out at its
/// room); the others keep a context that returns after a change of key or room.
const MEASURES: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct GridWidthTrack {
    pub(crate) grid: Id,
    pub(crate) column: usize,
    pub(crate) columns: usize,
    pub(crate) style: EnvKey,
}

#[derive(Clone, Copy)]
pub(crate) enum GridRun {
    Width { track: GridWidthTrack, least: bool },
    Layout(Id),
}

pub(crate) enum GridWidth {
    Unknown,
    Remembered(f32),
    Refresh,
}

#[derive(Clone)]
struct GridMinimum {
    track: GridWidthTrack,
    key: Key,
    fonts: FontCacheRevision,
    width: f32,
    refresh: bool,
}

impl GridMinimum {
    fn note_narrower(&mut self, run: GridRun, measured: Measured, previous: Option<Measured>) {
        let same_place = match run {
            GridRun::Width { track, .. } => track == self.track,
            GridRun::Layout(grid) => grid == self.track.grid,
        };
        let width = measured.content_width() + 0.5;
        if same_place && self.key == measured.key && width < self.width && previous.is_none_or(|before| width < before.content_width()) {
            // A fitted layout can report a smaller width than its content's least. Ask the original track
            // to measure again without replacing its least with a fitted width.
            self.refresh = true;
        }
    }
}

#[derive(Clone, Default)]
struct Entry {
    /// The scroll area the child is kept under.
    owner: Option<Id>,
    /// What the last measuring run and the last real run that showed the child measured. A run that skips the child
    /// takes the extent of its own kind: a content-sized scroll area is offered another room in its measuring run than
    /// in its real run, so each kind places the child as it last laid it out. Out of view the child keeps it at any
    /// room; it is measured again when it meets the reach.
    sizes: [Option<Measured>; 2],
    /// The pass of the last measuring run in `sizes`.
    measuring_pass: u64,
    /// The pass and content facts of the latest sizing result selected in it, whether measured or replayed.
    sizing_content_facts: Option<(u64, ContentFacts)>,
    /// What the sizing runs that showed a memoized view measured, one per layout context (the key of the content it
    /// showed, the flow of the body around it and the room's size), each with the last pass that measured or took it,
    /// the most recently used last, at most `MEASURES`. A sizing run in one of these contexts replays (`settled`). A
    /// draft taken back keeps them (`write`): a measure is a fact of its inputs, so a view a body drafts at its content
    /// height and then lays out at its room replays in both in the next pass. A real run keeps only the ones of its own
    /// pass (`ran`): it may show content its key does not name (a value it read was edited), which a measure of an
    /// earlier pass does not hold. Each keeps what its run handed forward (`layout_memory::handing_forward`), which a
    /// replay hands forward again.
    measures: SmallVec<[(Measured, u64, Handed); MEASURES]>,
    /// What the last sizing run or its replay handed forward. A real run keeps it, unlike `measures`, and the replay
    /// audit's run reads its texts and widths in a pass that measures nothing (`recall_handed`).
    #[cfg(feature = "testing")]
    handed: Option<LastHanded>,
    /// The minimum width a flexible Grid measured for this child in its original column.
    grid_minimum: Option<GridMinimum>,
    /// What the child registered with the focus service in the last real run that showed it. Out of view the
    /// child registers it again in its place, so Tab and F6 reach its stops; it runs while one of them holds focus
    /// or a focus request asks to reveal one.
    focus: Arc<Transcript>,
    /// Whether this pass skips the child, under the pass number that decided it.
    decided: Option<(u64, bool)>,
    /// Frame in which the view became visible and changed the footprint used for its wrapping line.
    measure_wrap_in: Option<u64>,
    /// The last real run of a memoized view.
    settled: Option<Arc<Settled>>,
    /// The last measuring run of a measure-only child (`measured`).
    measured: Option<MeasuredRun>,
    /// Whether this pass replays the memoized view's last run, as the first real run of the pass decided, under the pass
    /// number.
    replays: Option<(u64, bool)>,
    /// The pass a collection row's extent was last measured in (`remember`).
    measured_in: Option<u64>,
    /// The last frame that read or wrote the entry.
    touched: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CenteredChildren {
    pub(crate) x: egui::Rangef,
    pub(crate) height: f32,
}

/// What children cut to their room asked for past it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct AskedWidth {
    /// The widest child at the full width it asked for; 0 where none asked for more than its room.
    pub(crate) whole: f32,
    /// The most one child asked for past the width it took.
    pub(crate) past: f32,
    /// What the children together asked for past the widths they took, for children beside each other.
    pub(crate) past_in_row: f32,
}

impl AskedWidth {
    /// The request of a child that asked for `whole`, `past` of it beyond the width its parent counts for it.
    pub(crate) fn of(whole: f32, past: f32) -> Self {
        Self { whole, past, past_in_row: past }
    }

    pub(crate) fn join(&mut self, other: Self) {
        self.whole = self.whole.max(other.whole);
        self.past = self.past.max(other.past);
        self.past_in_row += other.past_in_row;
    }

    /// Whether it asks for a width: a finite one above zero.
    pub(crate) fn asks(self) -> bool {
        self.whole.is_finite() && self.past_in_row.is_finite() && self.whole > 0.0
    }
}

/// What the direct children of a memoized view's content did in one run.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ContentFacts {
    /// Every direct child sat on the content's first line; true for content with no direct children.
    pub(crate) one_line: bool,
    /// The cell contains only one direct child, which fills the grid row.
    pub(crate) single_grid_fill: bool,
    /// Bounds of the children centered on a wrapping line, relative to the content's left edge.
    pub(crate) centered: Option<CenteredChildren>,
    /// The content's height at its direct children's own heights, when they took the height of the wrapping row's line
    /// the view goes on and all stayed on that line; `None` when they kept their own heights, whose height the extent
    /// is.
    pub(crate) own_height: Option<f32>,
    /// What its direct children cut to their room asked for past it.
    pub(crate) asked_width: AskedWidth,
    /// The widest content of its direct children in a content column's cell, when each of them fills the column's width:
    /// the view then fills its cell, as such a child shown there directly does (`layout::fills_next_cell`).
    pub(crate) fills_cell: Option<f32>,
    /// The widths at which its collections, or the containers that hold them, measure in a grid column sized from its
    /// cells. `Rangef::NOTHING` when it holds a collection and stands in no such column.
    pub(crate) held_widths: Option<egui::Rangef>,
}

impl Default for ContentFacts {
    fn default() -> Self {
        Self {
            one_line: true,
            single_grid_fill: false,
            centered: None,
            own_height: None,
            asked_width: AskedWidth::default(),
            fills_cell: None,
            held_widths: None,
        }
    }
}

impl ContentFacts {
    /// The extent a real run of a view of extent `size` whose content did this reports to the layout memory
    /// (`layout_memory::backstop`): `size` at the content's own height, which is at most the extent's. A line taller
    /// than the content stretches the extent, which then stays the same when the content becomes shorter; the own
    /// height changes with it, and the pass whose kept transcript holds the old line is measured again.
    pub(crate) fn line_extent(self, size: Vec2) -> Vec2 {
        Vec2::new(size.x, self.own_height.map_or(size.y, |own| own.min(size.y)))
    }
}

/// What a run that showed a child measured: the extent it took, the key of the content it showed, the room it was
/// offered (`Rect::NOTHING` for a collection row, whose extent its collection reports), the flow of the body around
/// it (the default for a collection row) and the axis that body shares which a memoized view's content filled, with the
/// weights of its filling children, summed, which makes the view one of the children that fill the body
/// (`layout::fill_size`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Measured {
    pub(crate) size: Vec2,
    pub(crate) key: Key,
    pub(crate) room: Rect,
    pub(crate) flow: Flow,
    pub(crate) fills: Option<(craft_behavior::Axis, f32)>,
    /// The measuring axis filled by its content, independently of the shared axis.
    pub(crate) content_fills: Option<craft_behavior::Axis>,
    /// What the direct children of a memoized view's content did in the run.
    pub(crate) content_facts: ContentFacts,
}

impl Measured {
    /// Whether the measure is of the content keyed `key`, in `flow` and a room of the size `room`.
    fn of(&self, key: Key, flow: Flow, room: Vec2) -> bool {
        self.key == key && self.flow == flow && self.room.size() == room
    }

    /// The width its content takes: its extent, or more where it fills a content column that was narrower.
    fn content_width(&self) -> f32 {
        self.size.x.max(self.content_facts.fills_cell.unwrap_or(0.0))
    }
}

/// Where a memoized view ran: it replays only at a place with the same layout and interaction state, and its record
/// moves with the room's position (`Place::shift_to`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    /// The region its parent offered it.
    pub(crate) room: Rect,
    pub(crate) clip: Rect,
    pub(crate) layer: Layer,
    /// The id of the `Ui` the view is shown in: the record names it as the parent of the view's widgets and AccessKit
    /// nodes, and in a scroll area the view keeps its own id when the id of the container around it changes.
    pub(crate) parent: Id,
    pub(crate) layout: Layout,
    pub(crate) pixels_per_point: f32,
    /// The font atlas the run's text points into (`Fonts::atlas_generation`): egui clears the atlas when it fills up
    /// and rebuilds it for new text options, and a kept galley's glyphs then name other glyphs.
    pub(crate) atlas: u64,
    /// Whether the pass built AccessKit nodes (`access::builds_nodes`): a run with AccessKit off keeps no nodes, which a
    /// pass with it on must show, and AccessKit turns on mid-session (a screen reader starts, automation reads the tree).
    pub(crate) access: bool,
    /// While the pass builds AccessKit nodes, the mapping their bounds take out of a transformed body's layer
    /// (`areas::to_parent`): a pan or zoom of the body moves the bounds and nothing in the layer.
    pub(crate) access_map: Option<TSTransform>,
    /// The opacity everything painted in the room is faded to (`Ui::opacity`, a layer fading in or out): the run's
    /// colours hold it.
    pub(crate) opacity: f32,
    /// The same final opacity can come from a disabled fade or an ordinary layer fade. Only the former replaces
    /// the component's disabled veil.
    pub(crate) fades_disabled: bool,
    /// Exiting overlays do not register wheel takers. Reopening at the same opacity must register them again.
    pub(crate) overlay_exiting: bool,
    /// The scope's environment (`Env::key`): its tokens (theme, density), scale, direction, language and whether the
    /// window is active.
    pub(crate) env: EnvKey,
    /// The flow of the body around the view (`Scoped::flow`).
    pub(crate) flow: Flow,
}

/// How a memoized view is shown: in a real run at its place, or in a measuring run laid out by the flow of the body
/// around it, offered `room` in a sizing pass (`None` outside one).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Call {
    Real(Place),
    Measuring { room: Option<Rect>, flow: Flow },
}

/// How a kept run replays at another place, and whether nested lazy children must see the same scroll view.
#[derive(Clone, Copy, Debug)]
struct Moved {
    shift: RecordShift,
    needs_same_view: bool,
}

impl Place {
    /// The content's interactive bounds, including the grid cell's span when its direct children take that width.
    fn interactive_rect(&self, rect: Rect) -> Rect {
        let Some(width) = self.flow.cell_width() else { return rect };
        let left = if self.layout.prefer_right_to_left() { self.room.right() - width } else { self.room.left() };
        let cell = Rect::from_min_size(egui::pos2(left, rect.top()), Vec2::new(width, rect.height()));
        let cell = self.flow.grid_row(self.room.top()).map_or(cell, |row| Rect::from_x_y_ranges(cell.x_range(), row).union(cell));
        rect.union(cell)
    }

    /// How a run at this place that took `rect` replays at `now`, or `None` when it cannot. The room may have moved;
    /// its size, layer, parent, layout, scale, font atlas, AccessKit state and mapping, opacity, disabled fade, overlay exit state, flow,
    /// and environment match the run. A pinned record replays only at the room and clip of its run (`Record::pinned`). Any
    /// other record moves by the room's move when that keeps where a run places content (`keeps_placement`, so a moved record is what a run
    /// there gives) and, for a move, the record holds nothing a move cannot place (`Record::movable`: no paint
    /// callback) on an untransformed layer (`transformed`: egui's AccessKit bounds are layer space only there). Its
    /// clip rects follow the clip when:
    /// - the clip moved with the room: every rect and clip moves exactly, whatever the clip cut;
    /// - the clip moved with the room and only shrank outside the room and its interactive bounds: every cut
    ///   through the content stays in the same place and no culled paint or hit target can become visible;
    /// - the run lay wholly inside its clip: nothing of it was culled (widgets skip paint outside the clip, and every
    ///   nested `Lazy` child in the scroll view around it ran), and every clip set inside it lies within the run's clip,
    ///   so the run's clip becomes the clip now and inner clips move (`RecordShift::clip`), as long as the clip now
    ///   shows part of the moved interactive bounds.
    ///
    /// Otherwise it runs: a run cut by its clip lacks what was culled, and a run under a clip that hides it paints
    /// nothing. A record whose run or place has an empty clip always runs.
    fn shift_to(&self, rect: Rect, now: Place, record: &Record, transformed: bool) -> Option<Moved> {
        let offset = now.room.min - self.room.min;
        let same = now.room.size() == self.room.size()
            && now.layer == self.layer
            && now.parent == self.parent
            && now.layout == self.layout
            && now.pixels_per_point == self.pixels_per_point
            && now.atlas == self.atlas
            && now.access == self.access
            && now.access_map == self.access_map
            && now.opacity == self.opacity
            && now.fades_disabled == self.fades_disabled
            && now.overlay_exiting == self.overlay_exiting
            && now.env == self.env
            && now.flow == self.flow;

        // An empty clip can contain NaN coordinates
        if !same || !self.clip.is_positive() || !now.clip.is_positive() {
            return None;
        }

        let placeable = if record.pinned() {
            offset == Vec2::ZERO && now.clip == self.clip
        } else {
            offset == Vec2::ZERO || (keeps_placement(rect.union(self.room), offset, now.pixels_per_point) && record.movable() && !transformed)
        };
        if !placeable {
            return None;
        }

        let shift = RecordShift { offset, ran_clip: self.clip, clip: now.clip };
        let captured = shift.rect(self.clip);
        let needs_same_view = if now.clip == captured {
            true
        } else {
            let interactive = self.interactive_rect(rect);
            if !shift.rect(interactive).intersect(now.clip).is_positive() {
                return None;
            }

            let cut = !self.clip.contains_rect(interactive);
            if cut {
                // The removed strip must lie outside the moved panel and its hit area
                let bounds = shift.rect(self.room.union(interactive));
                if !captured.contains_rect(now.clip) || captured.intersect(bounds) != now.clip.intersect(bounds) {
                    return None;
                }
            }
            cut
        };

        Some(Moved { shift, needs_same_view })
    }
}

/// Whether content in `area` moved by `offset` lies where a run at the new place puts it: the move is a whole step of
/// egui's UI rounding, which every widget rect is rounded to, and a whole physical pixel, which paint snaps to
/// (`Surface`, text). A move between them leaves a rounded rect off the grid a run there rounds it to. Both roundings
/// take a half step away from zero (`f32::round`), so a coordinate on a half step rounds to the same place after the
/// move only on the same side of zero. An axis with no displacement keeps every rounded coordinate as it was.
pub(crate) fn keeps_placement(area: Rect, offset: Vec2, pixels_per_point: f32) -> bool {
    let moved = area.translate(offset);
    let one_side = |(min, max): (f32, f32), (to_min, to_max): (f32, f32)| (min >= 0.0 && to_min >= 0.0) || (max <= 0.0 && to_max <= 0.0);
    offset == offset.round_ui()
        && offset == offset.round_to_pixels(pixels_per_point)
        && (offset.x == 0.0 || one_side((area.min.x, area.max.x), (moved.min.x, moved.max.x)))
        && (offset.y == 0.0 || one_side((area.min.y, area.max.y), (moved.min.y, moved.max.y)))
}

/// The last measuring run of a measure-only child: content a pass measures and never shows, as a page `Pages` holds
/// out of view.
#[derive(Clone)]
struct MeasuredRun {
    /// The values it read.
    reads: Vec<BindKey>,
    /// The pass it ran in.
    pass: u64,
    size: Vec2,
}

/// What the last sizing run of a memoized view, or its replay, handed forward (`Entry::handed`).
#[cfg(feature = "testing")]
#[derive(Clone)]
struct LastHanded {
    /// The key of the content it sized.
    key: Key,
    /// The pass it ran in.
    pass: u64,
    /// The width of the room the view was shown in after it, in the same pass. A content column sizes a view in one
    /// room and shows it in another.
    shown_in: Option<f32>,
    handed: Handed,
}

/// The last real run of a memoized view.
struct Settled {
    record: Record,
    /// The frame it ran in.
    frame: u64,
    place: Place,
    /// The rect its content took.
    rect: Rect,
    /// What its content asked for past its room.
    asked_width: AskedWidth,
    /// The width of its content where it fills a content column's cell (`ContentFacts::fills_cell`).
    fills_cell: Option<f32>,
    /// A press held that started in it, or one of its stops was the target of a focus request: it runs again to show
    /// that they ended.
    engaged: bool,
    /// What pointer sensing gave it (`pointer::Sensed`) and the hover point, screen points, when it ran.
    sensed: crate::runtime::pointer::Sensed,
    pointer: Option<egui::Pos2>,
    /// What it ran for: its props key after the run.
    key: Key,
    /// The pass it ran in.
    pass: u64,
    /// The edit serial when it started (`note_edit`): a later pass of its frame replays it only if no value it read was
    /// edited after that.
    edits: u64,
    /// What a memoized view's run returned, which its replays return.
    output: Option<Output>,
    /// The generation of ended shown lives after the run (`memory::ended_generation`).
    lives: u64,
    /// The generation of each framework input when the run started (`runtime::inputs`): a memoized view whose run read
    /// one replays only while it is the same.
    seen: inputs::Seen,
    /// The view of the scroll area around it when it ran: a run that decided a nested `Lazy` child by it replays only
    /// while it is the same.
    view: Option<View>,
}

/// The bound values edited in the frame, which the memoized views that read them follow.
#[derive(Default)]
struct Changes {
    /// The values changed in a frame, each with the serial of its last edit, and the frame.
    edited: (u64, HashMap<BindKey, u64>),
    /// The values changed after the views of their pass ran (`note_late_edit`), each with the serial of its last edit,
    /// in whatever frame it was: a run that started before it is out of date until it runs again.
    late: HashMap<BindKey, u64>,
    /// The serial of the last edit (`note_edit`).
    serial: u64,
}

impl Changes {
    /// The values edited in `frame`, each with the serial of its last edit; `None` when there were none.
    fn edited_in(&self, frame: u64) -> Option<HashMap<BindKey, u64>> {
        (self.edited.0 == frame && !self.edited.1.is_empty()).then(|| self.edited.1.clone())
    }

    /// Whether a run that started at the edit serial `since` and found `facts` read a value changed late after it. It
    /// looks through the smaller of the run's reads and the values changed late.
    fn late_for(&self, facts: &replay::Facts, since: u64) -> bool {
        if facts.reads.len() < self.late.len() {
            facts.reads.iter().any(|key| self.late.get(key).is_some_and(|serial| *serial > since))
        } else {
            self.late.iter().any(|(key, serial)| *serial > since && facts.reads.contains(key))
        }
    }
}

/// Of the values `edited` in a frame, the ones whose last edit came after the edit serial `since`.
fn edited_since(edited: Option<&HashMap<BindKey, u64>>, since: u64) -> Option<HashSet<BindKey>> {
    edited.map(|edited| edited.iter().filter(|(_, serial)| **serial > since).map(|(key, _)| *key).collect())
}

#[derive(Default)]
pub(crate) struct Store {
    entries: IdMap<Entry>,
    changes: Changes,
    /// The last frame each scroll area reached one of its children in.
    reached: IdMap<u64>,
    /// The last frame a replay showed each collection in (`keep_area`): the collection did not run in it, so its rows
    /// are kept as they are.
    replayed: IdMap<u64>,
    /// What the real run that lays a scroll area's content out found, by area, from `begin` to `placed`.
    placed: IdMap<Placed>,
    /// The children each area's last real run placed, by area, from `placed` to the area's next.
    siblings: IdMap<Siblings>,
    /// The frame the entries were last pruned in.
    pruned: u64,
}

impl Entry {
    /// Whether the entry is shown: touched in this frame or the one before.
    fn shown(&self, frame: u64) -> bool {
        self.touched + 1 >= frame
    }

    /// Whether a scroll area that did not run (a tab switched away) keeps the entry: its extent places the content the
    /// area's kept offset shows. `reached` holds only the areas `drop_parked` left.
    fn parked(&self, frame: u64, reached: &IdMap<u64>) -> bool {
        self.owner.and_then(|owner| reached.get(&owner)).is_some_and(|ran| ran + 1 < frame)
    }

    /// Whether the entry keeps a memoized view's run.
    fn memo(&self) -> bool {
        self.settled.as_ref().is_some_and(|settled| matches!(settled.key, Key::Memo(..)))
    }

    /// Keeps the sizing measure `measured` of the pass `pass`, with what its run handed forward, as the most recently
    /// used, in place of the one of its layout context; the least recently used goes when `MEASURES` are kept.
    fn keep_measure(&mut self, measured: Measured, handed: Handed, pass: u64) {
        self.measures.retain(|(kept, ..)| !kept.of(measured.key, measured.flow, measured.room.size()));
        if self.measures.len() == MEASURES {
            self.measures.remove(0);
        }
        #[cfg(feature = "testing")]
        {
            self.handed = Some(LastHanded { key: measured.key, pass, shown_in: None, handed: handed.clone() });
        }
        self.measures.push((measured, pass, handed));
    }

    /// The sizing measure of the content keyed `key` in `flow` and a room of the size `room`, with what its run handed
    /// forward, taken in the pass `pass`: it becomes the most recently used.
    fn measure_in(&mut self, ctx: &Context, (key, env): (Key, &Env), flow: Flow, room: Vec2, pass: u64) -> Option<(Measured, Handed)> {
        let Key::Memo(inputs, _) = key else { return None };
        // Sizing and real runs may read different geometry. Check each retained measure against its own reads.
        let at =
            self.measures.iter().position(|(kept, _, handed)| kept.of(Key::Memo(inputs, geometry_key(ctx, env, &handed.app_values)), flow, room))?;
        let (measured, _, handed) = self.measures.remove(at);
        #[cfg(feature = "testing")]
        {
            self.handed = Some(LastHanded { key: measured.key, pass, shown_in: None, handed: handed.clone() });
        }
        self.measures.push((measured, pass, handed.clone()));
        Some((measured, handed))
    }
}

impl Store {
    /// The entry of the child `id` of the scroll area `owner`, touched in `frame`.
    fn touch(&mut self, owner: Option<Id>, id: Id, frame: u64) -> &mut Entry {
        if let Some(owner) = owner {
            self.reached.insert(owner, frame);
        }
        let entry = self.entries.entry(id).or_default();
        entry.owner = owner;
        entry.touched = frame;
        entry
    }

    /// Takes out entries nothing keeps and marks the frame pruned.
    fn prune(&mut self, frame: u64) -> Vec<Entry> {
        self.pruned = frame;
        // A child its scroll area did not reach in a frame the area ran is gone from it. An area that did not run (a tab
        // switched away) keeps its children while it is among the last areas that left the screen.
        self.drop_parked(frame);
        let reached = &self.reached;
        let dropped = |entry: &Entry| entry.owner.is_some_and(|owner| !reached.contains_key(&owner));
        let kept = |entry: &Entry| entry.shown(frame) || entry.parked(frame, reached) || entry.memo() && !dropped(entry);
        let mut gone: Vec<Entry> = self.entries.extract_if(|_, entry| !kept(entry)).map(|(_, entry)| entry).collect();
        // A memoized view's entry outlives its absence by the memo rule: a view shown again with the same props replays.
        let shown = self.entries.values().filter(|entry| entry.memo() && entry.shown(frame)).count();
        let absent =
            self.entries.iter().filter(|(_, entry)| !entry.shown(frame) && !entry.parked(frame, reached)).map(|(id, entry)| (entry.touched, *id));
        for id in absent_past_room(shown, absent) {
            gone.extend(self.entries.remove(&id));
        }
        let owners: IdSet = self.entries.values().filter_map(|entry| entry.owner).collect();
        self.reached.retain(|owner, _| owners.contains(owner));
        let reached = &self.reached;
        self.siblings.retain(|owner, _| reached.contains_key(owner));
        self.replayed.retain(|owner, _| reached.contains_key(owner));
        gone
    }

    /// Drops the scroll areas that do not show, except the last `PARKED` to leave the screen: an area under an id that
    /// never shows again (a closed document's panel) does not keep its children for good.
    fn drop_parked(&mut self, frame: u64) {
        if self.reached.len() <= PARKED {
            return;
        }
        let replayed = &self.replayed;
        let shown_in = |owner: &Id, ran: u64| replayed.get(owner).map_or(ran, |replayed| ran.max(*replayed));
        let mut left: Vec<u64> = self.reached.iter().map(|(owner, ran)| shown_in(owner, *ran)).filter(|shown| shown + 1 < frame).collect();
        left.sort_unstable_by(|a, b| b.cmp(a));
        left.dedup();
        if let Some(&oldest) = left.get(PARKED - 1) {
            self.reached.retain(|owner, ran| shown_in(owner, *ran) >= oldest);
        }
    }
}

/// How many scroll areas that do not show keep their children. The areas that showed last in the same frame left the
/// screen together (the nested areas of one tab) and count as one.
const PARKED: usize = 32;

/// How many children the running viewport's store keeps, and for how many scroll areas.
#[cfg(feature = "testing")]
pub(crate) fn kept_counts(ctx: &Context) -> (usize, usize) {
    PerViewport::<Store>::with(ctx, pass::current_viewport(ctx), |store| {
        let replayed_only = store.replayed.keys().filter(|id| !store.reached.contains_key(*id)).count();
        (store.entries.len(), store.reached.len() + replayed_only)
    })
}

/// The memo rule for absent entries, shared by every memo store (memoized views, `runtime::derived`): an entry
/// outlives its absence while the absent ones are at most twice as many as the shown ones, the longest absent dropped
/// first. Takes the absent entries as (frame last touched, id) and returns the ones to drop.
pub(crate) fn absent_past_room(shown: usize, absent: impl IntoIterator<Item = (u64, Id)>) -> Vec<Id> {
    let mut absent: Vec<(u64, Id)> = absent.into_iter().collect();
    let room = 2 * shown;
    if absent.len() <= room {
        return Vec::new();
    }
    absent.sort_unstable_by_key(|(touched, _)| *touched);
    absent.truncate(absent.len() - room);
    absent.into_iter().map(|(_, id)| id).collect()
}

/// Runs `f` on the store, dropping pruned entries before `f` and outside the borrow.
/// The first access outside a measuring run prunes the frame.
fn with<R>(ctx: &Context, f: impl FnOnce(&mut Store, u64, u64) -> R) -> R {
    let viewport = pass::current_viewport(ctx);
    let (pass_nr, frame) = (pass::pass_nr(ctx, viewport), pass::frame_nr(ctx, viewport));
    let first = PerViewport::<Store>::with(ctx, viewport, |store| {
        if store.pruned != frame && !crate::runtime::measure::active(ctx) { Err((store.prune(frame), f)) } else { Ok(f(store, pass_nr, frame)) }
    });
    match first {
        Ok(out) => out,
        Err((gone, f)) => {
            drop(gone);
            PerViewport::<Store>::with(ctx, viewport, |store| f(store, pass_nr, frame))
        }
    }
}

/// Runs `f` on the store as `with` does, for a write to the entry of the child `id`: inside a draft
/// (`layout_memory::draft`) the entry as it was goes to the draft, so a measuring run taken back leaves the entry, its
/// extents and this pass's decisions included, as it found it. It keeps the sizing measures the draft found
/// (`Entry::measures`) and Grid minimum widths: they are facts of their inputs, not state of the pass.
fn write<R>(ctx: &Context, id: Id, f: impl FnOnce(&mut Store, u64, u64) -> R) -> R {
    let drafting = layout_memory::drafting(ctx);
    let (out, before) = with(ctx, |store, pass_nr, frame| {
        let before = drafting.then(|| store.entries.get(&id).cloned());
        (f(store, pass_nr, frame), before)
    });
    if let Some(before) = before {
        let viewport = pass::current_viewport(ctx);
        layout_memory::note_undo(
            ctx,
            Box::new(move |ctx: &Context| {
                PerViewport::<Store>::with(ctx, viewport, |store| {
                    let now = store.entries.remove(&id);
                    let restored = match (before, now) {
                        (Some(entry), None) => Some(entry),
                        (Some(entry), Some(now)) => Some(Entry {
                            measures: now.measures,
                            grid_minimum: now.grid_minimum,
                            measure_wrap_in: now.measure_wrap_in.or(entry.measure_wrap_in),
                            ..entry
                        }),
                        (None, Some(now)) if !now.measures.is_empty() || now.grid_minimum.is_some() => Some(Entry {
                            owner: now.owner,
                            touched: now.touched,
                            measures: now.measures,
                            grid_minimum: now.grid_minimum,
                            ..Entry::default()
                        }),
                        (None, _) => None,
                    };
                    if let Some(entry) = restored {
                        store.entries.insert(id, entry);
                    }
                });
            }),
        );
    }
    out
}

/// Decides whether the child `id`, whose content may take any of the places `at` gives in this run, runs this pass. It
/// runs when its shown extent at one of those places meets the view, when one of its stops holds focus or is the
/// target of a focus request, or when a roving move awaits it (`focus::awaited_child`). Its shown extent is the one its last real run showed it at, else the one a measuring run
/// found, else `estimate`. The real run rechecks a top-aligned Grid cell when its row settles and lets a measured
/// wrapping line bring a previously skipped child into view.
pub(crate) fn decide(
    ctx: &Context,
    id: Id,
    view: &View,
    at: impl FnOnce(Vec2) -> [Option<Rect>; 3],
    (sizing, recheck): (bool, bool),
    estimate: Vec2,
    wrapping_line_visible: impl FnOnce(Option<(f32, CenteredChildren)>) -> bool,
) -> Decision {
    let targets = crate::runtime::focus::targets(ctx);
    let awaited = crate::runtime::focus::awaited_child(ctx) == Some(id);
    write(ctx, id, |store, pass_nr, frame| {
        let entry = store.touch(Some(view.owner), id, frame);
        let kind = usize::from(!sizing);
        // A skipped child takes this kind of run's extent in flow; one the other kind of run showed last takes that one.
        let size = entry.sizes[kind].or(entry.sizes[1 - kind]).map_or(estimate, |measured| measured.size);
        // A sweep that reaches past the view decides for itself alone: the children it brings in were skipped earlier in
        // the pass, and the sweeps after it decide where the row then places them.
        let reaches = view.reach > 0.0;
        let cached = entry.decided.filter(|(decided_in, _)| *decided_in == pass_nr && !recheck && !reaches).map(|(_, skip)| skip);
        let skip = cached.unwrap_or_else(|| {
            let known = entry.sizes[1].or(entry.sizes[0]).map(|measured| measured.size);
            let shown = known.unwrap_or(estimate);
            let focus = awaited || entry.focus.stop_ids().any(|stop| targets.contains(&Some(stop)));
            let remeasure = sizing && entry.measure_wrap_in.is_some_and(|requested| frame.saturating_sub(requested) <= 1);
            // A child no pass sized has no extent across the scrolled axes yet: only its place along them decides.
            let placed = |rect: Rect| if known.is_some() { rect } else { view.across(rect) };
            !remeasure && !focus && !at(shown).into_iter().flatten().any(|rect| placed(rect).intersects(view.reached()))
        });
        let centered = || {
            last_measurement(entry, pass_nr)
                .or(entry.sizes[0])
                .and_then(|result| result.content_facts.centered.map(|centered| (result.size.x, centered)))
        };
        let promoted = skip && wrapping_line_visible(centered());
        let skip = skip && !promoted;
        if reaches {
            entry.decided = None;
        } else if cached != Some(skip) {
            entry.decided = Some((pass_nr, skip));
        }
        if skip {
            Decision::Skip(size)
        } else {
            let footprint = || entry.sizes[0].or(entry.sizes[1]).map_or(size, |result| result.content_facts.line_extent(result.size));
            Decision::Run(promoted.then(footprint))
        }
    })
}

/// The previous minimum keeps an ordinary sweep short enough to ask for a least probe. Keep it as a
/// hint if the same keyed child moves within its grid. The probe measures it again in the new track.
pub(crate) fn grid_width(ctx: &Context, id: Id, key: Key, track: GridWidthTrack, least: bool) -> GridWidth {
    let cached = with(ctx, |store, _, _| store.entries.get(&id)?.grid_minimum.as_ref().filter(|minimum| minimum.track.grid == track.grid).cloned());
    let Some(minimum) = cached else { return GridWidth::Unknown };
    if least
        && (minimum.refresh
            || minimum.track != track
            || minimum.key != key
            || minimum.fonts != ctx.fonts_mut(|fonts| fonts.cache_revision_and_mark_used()))
    {
        if matches!(key, Key::Memo(..)) {
            with(ctx, |store, _, _| {
                if let Some(entry) = store.entries.get_mut(&id) {
                    entry.measures.clear();
                }
            });
        }
        GridWidth::Refresh
    } else {
        GridWidth::Remembered(minimum.width)
    }
}

/// The promoted view took a different footprint. Measure it on the wrapping row's replacement pass.
pub(crate) fn remeasure_wrap(ctx: &Context, id: Id) {
    write(ctx, id, |store, _, frame| {
        if let Some(entry) = store.entries.get_mut(&id) {
            entry.measure_wrap_in = Some(frame);
        }
    });
}

/// Records what a run that showed the child `id` found: what it measured in a run of this kind and, from a real run,
/// what it registered with the focus service, and from a memoized view's sizing run what it handed forward. A sizing
/// run also publishes its content facts for this pass's real run. A roving move that awaits the child (`focus::awaited_child`)
/// focuses its member among the stops a real run registered.
pub(crate) fn shown(
    ctx: &Context,
    owner: Option<Id>,
    id: Id,
    sizing: bool,
    (measured, handed): (Measured, Handed),
    registered: Option<Transcript>,
    grid: Option<GridRun>,
) {
    let minimum = match grid {
        Some(GridRun::Width { track, least: true }) => Some(GridMinimum {
            track,
            key: measured.key,
            fonts: ctx.fonts_mut(|fonts| fonts.cache_revision_and_mark_used()),
            width: measured.content_width(),
            refresh: false,
        }),
        _ => None,
    };
    if let Some(registered) = &registered {
        focus::arrive_in_child(ctx, id, registered);
    }
    write(ctx, id, |store, pass_nr, frame| {
        let entry = store.touch(owner, id, frame);
        let previous = entry.sizes[usize::from(!sizing)].replace(measured);
        if sizing {
            entry.measure_wrap_in = None;
            entry.measuring_pass = pass_nr;
            entry.sizing_content_facts = Some((pass_nr, measured.content_facts));
            if matches!(measured.key, Key::Memo(..)) {
                entry.keep_measure(measured, handed, pass_nr);
            }
        }
        if let Some(minimum) = minimum {
            entry.grid_minimum = Some(minimum);
        } else if let Some((run, minimum)) = grid.zip(entry.grid_minimum.as_mut()) {
            minimum.note_narrower(run, measured, previous);
        }
        if let Some(registered) = registered {
            entry.focus = Arc::new(registered);
        }
    });
}

/// The axis the content of the memoized view `id` filled in its last run of this kind (`sizing`), else of the other
/// kind, with the sum of its filling children's weights: the run of this pass once one ran, else the kept one. `None` before any run
/// showed it.
pub(crate) fn fills(ctx: &Context, id: Id, sizing: bool) -> Option<(craft_behavior::Axis, f32)> {
    let (own, other) = (usize::from(!sizing), usize::from(sizing));
    with(ctx, |store, _, _| store.entries.get(&id).and_then(|entry| entry.sizes[own].or(entry.sizes[other])).and_then(|measured| measured.fills))
}

/// Whether the latest measure used these props and this room width.
pub(crate) fn measured_at_width(ctx: &Context, id: Id, key: Key, width: f32) -> bool {
    with(ctx, |store, pass, _| {
        store
            .entries
            .get(&id)
            .and_then(|entry| last_measurement(entry, pass).or(entry.sizes[0]))
            .is_some_and(|measured| measured.key == key && measured.room.width() == width)
    })
}

/// What the direct children of the memoized view `id`'s content did. A sizing run takes the last sizing run's facts,
/// else the last real run's. A real run takes the facts of this pass's latest selected sizing result, whether measured
/// or replayed, else the last real run's facts, else the last sizing run's. Returns the default before any run showed it.
pub(crate) fn content_facts(ctx: &Context, id: Id, sizing: bool) -> ContentFacts {
    let (own, other) = (usize::from(!sizing), usize::from(sizing));
    with(ctx, |store, pass_nr, _| {
        store
            .entries
            .get(&id)
            .and_then(|entry| {
                let selected = entry.sizing_content_facts.filter(|(pass, _)| !sizing && *pass == pass_nr).map(|(_, facts)| facts);
                selected.or_else(|| entry.sizes[own].or(entry.sizes[other]).map(|measured| measured.content_facts))
            })
            .unwrap_or_default()
    })
}

/// Gives this pass the texts and widths the last sizing run of the memoized view `id` handed forward, for the run that
/// the replay audit compares with the view's replay, in a pass that has not measured the view
/// (`layout_memory::recall_handed`). They serve only content of the same `key` in a room of the `width` the view was
/// shown in after that sizing run (`show_handed`). Returns the ids given, for `layout_memory::forget_recalled`.
#[cfg(feature = "testing")]
pub(crate) fn recall_handed(ctx: &Context, id: Id, (key, env): (Key, &Env), width: f32) -> Vec<Id> {
    let Key::Memo(inputs, _) = key else { return Vec::new() };
    let Some(last) = with(ctx, |store, _, _| store.entries.get(&id).and_then(|entry| entry.handed.clone())) else { return Vec::new() };
    if last.shown_in == Some(width) && last.key == Key::Memo(inputs, geometry_key(ctx, env, &last.handed.app_values)) {
        return crate::runtime::layout_memory::recall_handed(ctx, &last.handed);
    }
    Vec::new()
}

/// Notes the `width` of the room the memoized view `id` is shown in, by a real run or its replay, for what a sizing run
/// of this pass handed forward (`recall_handed`).
#[cfg(feature = "testing")]
pub(crate) fn show_handed(ctx: &Context, id: Id, width: f32) {
    with(ctx, |store, pass_nr, _| {
        if let Some(last) = store.entries.get_mut(&id).and_then(|entry| entry.handed.as_mut()).filter(|last| last.pass == pass_nr) {
            last.shown_in = Some(width);
        }
    });
}

/// The extent the child `id` took in this pass's measuring run once it ran, else in the last real run that showed it,
/// at whatever room it had; `None` before any run showed it.
pub(crate) fn last_extent(ctx: &Context, id: Id) -> Option<Vec2> {
    with(ctx, |store, pass_nr, _| last_measurement(store.entries.get(&id)?, pass_nr).map(|measured| measured.size))
}

fn last_measurement(entry: &Entry, pass_nr: u64) -> Option<Measured> {
    let measured = entry.sizes[0].filter(|_| entry.measuring_pass == pass_nr);
    measured.or(entry.sizes[1])
}

/// The extent the child `id` took in its last sizing run, else its last real run; `None` before any run showed it.
/// A skipped sizing run takes this extent (`decide`), so a real skip on a wrapping line places by the same extent.
pub(crate) fn sizing_extent(ctx: &Context, id: Id) -> Option<Vec2> {
    with(ctx, |store, _, _| store.entries.get(&id).and_then(|entry| entry.sizes[0].or(entry.sizes[1])).map(|measured| measured.size))
}

/// Registers what the skipped child `id` registered with the focus service in the last real run that showed it, in
/// the real run that skips it.
pub(crate) fn replay(ctx: &Context, id: Id) {
    let registered = with(ctx, |store, _, _| store.entries.get(&id).map(|entry| Arc::clone(&entry.focus)));
    if let Some(registered) = registered {
        focus::replay(ctx, &registered);
    }
}

/// How a memoized view replays (`settled`).
pub(crate) struct Replay {
    /// The extent its kept run takes in a run of this kind.
    pub(crate) size: Vec2,
    /// The axis its content filled there, with the sum of its filling children's weights (`Measured::fills`).
    pub(crate) fills: Option<(craft_behavior::Axis, f32)>,
    /// The measuring axis filled by its content, independently of the shared axis.
    pub(crate) content_fills: Option<craft_behavior::Axis>,
    /// What the direct children of its content did in the run whose extent it takes (`Measured::content_facts`).
    pub(crate) content_facts: ContentFacts,
    /// What the sizing run whose measure a sizing run takes handed forward; nothing in another run.
    pub(crate) handed: Handed,
    /// The rect the kept real run takes now.
    pub(crate) rect: Rect,
    /// The shift its record moves by.
    pub(crate) shift: RecordShift,
}

/// Whether the memoized view `id` adds its last real run to this pass in place of running, and how (`Replay`). The
/// first real run of a pass decides from what changed since that run and from its key, and every later real run of the
/// pass takes its answer; a real run also needs a place the run can move to (`Place::shift_to`), which a measuring run
/// cannot tell. A measuring run asks the same each time, with its own key, and decides nothing for the pass: a call
/// that shows other content runs and leaves the decision to the calls after it. A sizing run takes the extent a sizing
/// run measured of the same props, with that measure's geometry reads unchanged, in a room of the size it offers now and in the same flow
/// (`Entry::measures`), and hands forward again what that run handed forward, which content outside the view reads in
/// the pass. Selecting that measure also publishes its content facts for this pass's real run. When none did, it runs
/// once as a measuring run, which keeps no record, so the real run still replays.
///
/// It replays when its last run was in an earlier pass, of this frame or an earlier one, and since then:
/// - nothing in it moves: no animation off its end value, no repaint asked from inside it, no texture it shows still
///   loading, no wake time reached;
/// - what pointer sensing gives it is what its run saw (`pointer::Sensed`: the hover, part and pointer-over facts of
///   the components whose shapes it registered and of its egui widgets), so a move within one part of it, a
///   collection's row among them, leaves it alone, and a move onto another part, in or out runs it; while it is under
///   the pointer, the modifiers are the ones its run saw; the pointer did not move in a rect its run follows the
///   pointer in (`pointer::follows_pointer`, which a hover position read marks), now or then; no wheel share or owed
///   ease of this pass goes to a taker it registered; no tap of this pass lies in it, outside a rect it left to content
///   shown after it (`replay::hole`); while a drag session runs, the pointer is not over it or an overlay layer it shows
///   (for a drag that started in another window, the desktop pointer, `drag::pointer_whatever_covers`);
/// - no press that is held started on it, outside such a rect, or on an overlay layer it shows, none of its widgets is
///   dragged, and none of that held in its last run;
/// - the focus is where its run left it (`replay::Held`: the same stop and egui widget of it, or none), and while the
///   focus is in it no key, text, IME, clipboard or AccessKit event came and the window kept the focus (`Input::Sent`,
///   which such a run reads);
/// - none of its stops is the target of a focus request, now or in its last run;
/// - no intent of this pass is routed to a component in it (an AccessKit request on one of its nodes), and no scroll
///   move waits for a component in it (`moving`, the targets the contract's scroll owners queued);
/// - no value it read (a bound value, an inspection record, a command's state) changed this frame (`note_edit`), or,
///   replaying a run of this frame, after that run started;
/// - the call's key matches its last run (the props from before it ran and the geometry it read), and its environment (theme, density,
///   scale, language, window active), the flow of the body around it (`Flow`) and whether the pass builds AccessKit
///   nodes the ones it ran in;
/// - the run did nothing a replay cannot repeat (`runtime::replay`) and asked for no discard pass: what it added is
///   what the pass was thrown away for;
/// - it read no cross-layer scroll mapping and holds no deferred rule on another layer;
/// - the shown life of no component it showed ended (`memory::ended_since`): a replay would show memory state that is
///   gone;
/// - no framework input its run read outside its props has moved (`runtime::inputs`), no shared column it read has
///   another width in this pass (`layout_memory::columns_moved`), the scroll view a nested `Lazy`
///   child of it decided by is the same (moved with it, `moved`), the viewport it read for whole scroll members is
///   unchanged, no command waits for a command scope instance of it, and no close waits for a layer it shows.
pub(crate) fn settled(
    ctx: &Context,
    owner: Option<Id>,
    id: Id,
    call: Call,
    view: Option<View>,
    (key, env): (Key, &Env),
    moving: &[Id],
) -> Option<Replay> {
    let (place, sizing, flow) = match call {
        Call::Real(place) => (Some(place), None, place.flow),
        Call::Measuring { room, flow } => (None, room, flow),
    };
    let real = place.is_some();
    let revealed = focus::targets(ctx)[1];
    let mut routed = crate::runtime::keys::routed_to(ctx);
    routed.extend_from_slice(moving);
    let now = frame::clock(ctx);
    let dragged = input_state::dragged(ctx);
    let focused = replay::Held::focused(ctx);
    let transformed = place.is_some_and(|place| ctx.layer_transform_to_global(place.layer).is_some());
    let settled = write(ctx, id, |store, pass_nr, frame| {
        let changes = &store.changes;

        // Only edits in this frame can invalidate a kept run
        let edited = changes.edited_in(frame);
        let kept = store.entries.get(&id).and_then(|entry| entry.settled.as_ref());
        let late = kept.is_some_and(|kept| changes.late_for(&kept.record.facts, kept.edits));
        let entry = store.touch(owner, id, frame);
        if sizing.is_some() && entry.measure_wrap_in.is_some_and(|requested| frame.saturating_sub(requested) <= 1) {
            // A changed wrapping footprint needs a fresh measurement
            return None;
        }

        if entry.settled.as_ref().is_some_and(|settled| settled.record.needs_cross_layer_run()) {
            return None;
        }

        let replays = match entry.replays.filter(|_| real) {
            Some((decided_in, replays)) if decided_in == pass_nr => replays,
            _ => {
                let replays = entry.settled.as_ref().is_some_and(|settled| {
                    let facts = &settled.record.facts;

                    // A run already saw edits made before it started
                    let edited = edited_since(edited.as_ref(), if settled.frame < frame { 0 } else { settled.edits });

                    // Check a dragged widget against its press origin outside the store
                    (settled.frame < frame || settled.pass < pass_nr)
                        && (settled.key == key || sizing.is_some() && settled.key.same_inputs(key))
                        && !settled.engaged
                        && !facts.blocked
                        && !facts.discards
                        && facts.quiet(now, edited.as_ref())
                        && !late
                        && !settled.record.focus.stop_ids().any(|stop| revealed == Some(stop) || routed.contains(&stop))
                        && !routed.iter().any(|id| settled.record.widgets.contains(id) || settled.record.facts.node_owners.contains(id))
                        && focused.within(&settled.record.focus, &settled.record.widgets) == settled.record.held
                });
                if real {
                    entry.replays = Some((pass_nr, replays));
                }
                replays
            }
        };

        // A measuring run replays at the original place
        let moved = |settled: &Settled| match place {
            Some(place) => settled.place.shift_to(settled.rect, place, &settled.record, transformed),
            None => Some(Moved { shift: RecordShift::none(settled.place.clip), needs_same_view: true }),
        };
        let settled = entry.settled.clone().filter(|_| replays).and_then(|settled| Some((moved(&settled)?, settled)));
        if real && replays && settled.is_none() {
            entry.replays = Some((pass_nr, false));
        }
        settled.and_then(|(moved, settled)| {
            // The extent depends on room size alone
            let (size, fills, content_fills, handed, content_facts) = match sizing {
                Some(room) => {
                    let (measured, handed) = entry.measure_in(ctx, (key, env), flow, room.size(), pass_nr)?;
                    entry.sizing_content_facts = Some((pass_nr, measured.content_facts));
                    (measured.size, measured.fills, measured.content_fills, handed, measured.content_facts)
                }
                None => {
                    let last = entry.sizes[1].or(entry.sizes[0]);
                    let fills = last.and_then(|measured| measured.fills);
                    let content_fills = last.and_then(|measured| measured.content_fills);
                    match entry.sizes[1].filter(|measured| measured.key == settled.key && measured.flow == flow) {
                        Some(measured) => (measured.size, fills, content_fills, Handed::default(), measured.content_facts),

                        // A measuring run must check the flow before using the kept rect
                        None => (
                            (settled.place.flow == flow).then(|| settled.rect.size())?,
                            fills,
                            content_fills,
                            Handed::default(),
                            ContentFacts { asked_width: settled.asked_width, fills_cell: settled.fills_cell, ..ContentFacts::default() },
                        ),
                    }
                }
            };
            Some((size, fills, content_fills, handed, content_facts, moved, settled))
        })
    });

    // Read interaction and owner state outside the store
    let (size, fills, content_fills, handed, content_facts, Moved { shift, needs_same_view }, settled) = settled?;
    let rect = shift.rect(settled.rect);

    // Whole-member clipping can change even within the old clip
    let whole_members = settled.record.facts.clips_whole_scroll_members
        || settled.view.is_some_and(|view| view.whole_rows)
        || view.is_some_and(|view| view.whole_rows);
    let views = place.and_then(|_| (needs_same_view || whole_members).then(|| (settled.view.map(|ran| ran.moved(shift.offset)), view)));
    let shown = shift.rect(settled.place.interactive_rect(settled.rect)).intersect(shift.clip);

    // Move holes with the record to preserve later hit targets
    let holes: Vec<Rect> = settled.record.facts.holes.iter().map(|hole| hole.rect.translate(shift.offset)).collect();

    // Even an uncut run can depend on the scroll offset
    if pressed(ctx, settled.place.layer, shown, &settled.record.facts.overlays, &holes)
        || dragged_widget(ctx, &settled, dragged, &holes)
        || pointer_reaches(ctx, &settled, shown, shift.offset, &holes)
        || crate::runtime::memory::ended_since(ctx, &settled.record.facts.owners, settled.lives)
        || (whole_members && views.is_some_and(|(before, after)| before != after))
        || (settled.record.facts.reads_scroll_offset && place.is_some() && settled.view.map(|ran| ran.down) != view.map(|now| now.down))
        || moved(ctx, &settled, views)
    {
        if real {
            write(ctx, id, |store, pass_nr, _| {
                if let Some(entry) = store.entries.get_mut(&id) {
                    entry.replays = Some((pass_nr, false));
                }
            });
        }
        return None;
    }

    Some(Replay { size, fills, content_fills, content_facts, handed, rect, shift })
}

/// Whether something a memoized view's run read outside its props moved since: a framework input it read has another
/// generation, a shared column it read has another width, the scroll view a nested `Lazy` child decided by is another than the one it needs (`view`: the view it
/// needs and the view now, in a real run whose record replays only in that view; a measuring run lays the content out
/// from offset zero, so its view is not the one the real run decided by), a command waits for one of its instances,
/// or a close waits for a layer it shows.
fn moved(ctx: &Context, settled: &Settled, view: Option<(Option<View>, Option<View>)>) -> bool {
    let facts = &settled.record.facts;
    inputs::moved(ctx, facts.inputs, &settled.seen)
        || layout_memory::columns_moved(ctx, &facts.columns)
        || (facts.inputs.contains(Input::Scroll) && view.is_some_and(|(needs, now)| needs != now))
        || crate::runtime::commands::queued_for(ctx, &facts.instances)
        || crate::runtime::overlay::close_queued(ctx, &facts.layers)
}

/// Whether a press that is held started in `rect` (shown) on `layer`, outside the rects `holes` (on `layer`) the run left
/// to content shown after it, or in one of the overlay layers `overlays` shown, with the layer the top layer at its
/// origin when the press went down, so a press on an overlay above the view leaves it alone even after that overlay
/// moves off the origin. A press that started in a hole is the later content's wherever it drags to: a stroke that
/// leaves a canvas is still the canvas's; a drag that started on the view (a tab) runs it wherever it goes, as before.
fn pressed(ctx: &Context, layer: Layer, rect: Rect, overlays: &[replay::ShownLayer], holes: &[Rect]) -> bool {
    let Some((origin, top)) = crate::runtime::pointer::egui_held_press(ctx) else { return false };
    (on_top_layer(ctx, layer, rect, origin, top) && !in_hole_on(ctx, layer, holes, origin, top))
        || overlays.iter().any(|shown| on_top_layer(ctx, shown.layer, shown.rect, origin, top))
}

/// Whether egui's dragged widget is one of the kept run `settled`'s, outside the rects `holes` (on the run's layer) the
/// run left to content shown after it: egui gives a drag to the widget under the press that takes one, and a press that
/// began in a hole over content that takes none lands on the run's widget around it, which shows nothing there.
fn dragged_widget(ctx: &Context, settled: &Settled, dragged: Option<Id>, holes: &[Rect]) -> bool {
    dragged.is_some_and(|widget| settled.record.widgets.contains(&widget))
        && !crate::runtime::pointer::egui_held_press(ctx).is_some_and(|(origin, top)| in_hole_on(ctx, settled.place.layer, holes, origin, top))
}

/// Whether `at` (screen points) lies in `rect` on `layer`, with `layer` matching `top`.
fn on_top_layer(ctx: &Context, layer: Layer, rect: Rect, at: egui::Pos2, top: Option<Layer>) -> bool {
    let screen = ctx.layer_transform_to_global(layer).map_or(rect, |transform| transform * rect);
    screen.contains(at) && top == Some(layer)
}

/// Whether `at` (screen points) lies in `rect` on `layer`, with the layer the top layer there.
fn on_layer(ctx: &Context, layer: Layer, rect: Rect, at: egui::Pos2) -> bool {
    on_top_layer(ctx, layer, rect, at, ctx.layer_id_at(at))
}

/// Whether `at` (screen points) lies in one of the rects `holes` on `layer` (`replay::hole`), with `layer` matching `top`.
fn in_hole_on(ctx: &Context, layer: Layer, holes: &[Rect], at: egui::Pos2, top: Option<Layer>) -> bool {
    holes.iter().any(|hole| on_top_layer(ctx, layer, *hole, at, top))
}

/// Whether `at` (screen points) lies in one of the rects `holes` on `layer` (`replay::hole`), with the layer the top
/// layer there: an overlay above the hole takes the point from it.
fn in_hole(ctx: &Context, layer: Layer, holes: &[Rect], at: egui::Pos2) -> bool {
    in_hole_on(ctx, layer, holes, at, ctx.layer_id_at(at))
}

/// Whether the pointer input of this pass reaches the kept run `settled`, which replays at `rect` (shown), moved by
/// `offset`, with `holes` the rects (moved) it left to content shown after it: the pointer rules of `settled`.
fn pointer_reaches(ctx: &Context, settled: &Settled, rect: Rect, offset: Vec2, holes: &[Rect]) -> bool {
    let facts = &settled.record.facts;
    let sensed = crate::runtime::pointer::sensed(ctx, &facts.sensors, &settled.record.widgets);
    let changed = |input: Input| inputs::generation(ctx, input) != settled.seen[input as usize];
    let hover = crate::runtime::pointer::hover_point(ctx);
    let follows = changed(Input::Pointer)
        && facts
            .follows
            .iter()
            .any(|ran| hover.is_some_and(|at| ran.translate(offset).contains(at)) || settled.pointer.is_some_and(|at| ran.contains(at)));
    let layer = settled.place.layer;
    // A drag that started in another window reaches this one only through the desktop pointer: the source window
    // holds the pointer, so egui sees none here.
    let elsewhere = crate::runtime::drag::pointer_whatever_covers(ctx, pass::current_viewport(ctx));
    let over = |layer: Layer, rect: Rect| ctx.rect_contains_pointer(layer, rect) || elsewhere.is_some_and(|at| on_layer(ctx, layer, rect, at));
    let dragged = crate::runtime::drag::running(ctx) && (over(layer, rect) || facts.overlays.iter().any(|shown| over(shown.layer, shown.rect)));
    let tapped = crate::runtime::pointer::with_frame(ctx, |frame, _| frame.and_then(|frame| frame.multi_tap)).is_some_and(|tap| {
        ctx.layer_transform_to_global(layer).map_or(rect, |transform| transform * rect).contains(tap.at) && !in_hole(ctx, layer, holes, tap.at)
    });
    sensed != settled.sensed
        || (!sensed.is_empty() && changed(Input::Modifiers))
        || follows
        || crate::runtime::toggle_sweep::reaches(ctx, &facts.swept_toggles, offset)
        || crate::runtime::wheel::reaches(ctx, &facts.takers)
        || dragged
        || tapped
}

/// Adds the last real run of the memoized view `id` to the running pass, in place of running it, at the place `shift`
/// names (`settled`), and returns what its run returned, as the run left it: the caller moves it.
pub(crate) fn replay_settled(ctx: &Context, id: Id, shift: &RecordShift) -> Option<Output> {
    let settled = with(ctx, |store, _, _| store.entries.get(&id).and_then(|entry| entry.settled.clone()))?;
    replay::replay(ctx, &settled.record, shift);
    settled.output.clone()
}

/// Compares the audit run of the memoized view `name` (`id`), which added `record`, took `rect` and returned `output`,
/// with its kept run replayed at the place `shift` names (`runtime::audit`).
#[cfg(feature = "testing")]
pub(crate) fn audit(
    ctx: &Context,
    name: &'static str,
    id: Id,
    run: crate::runtime::audit::Shown<'_>,
    same: Option<crate::runtime::audit::SameOutput>,
    shift: &RecordShift,
) {
    // A pass that turned to discard during the audit run paints nothing: its run is no shown run to compare with. A
    // discard layout memory asked for (a layout entry the run placed by was gone or moved) reaches egui only in the end
    // hook.
    if ctx.will_discard() || crate::runtime::layout_memory::discard_pending(ctx) {
        return;
    }
    let Some(kept) = with(ctx, |store, _, _| store.entries.get(&id).and_then(|entry| entry.settled.clone())) else { return };
    let kept_run = crate::runtime::audit::Shown { record: &kept.record, rect: kept.rect, output: kept.output.as_ref() };
    crate::runtime::audit::compare(name, id, (kept_run, shift), run, same);
}

/// What the last real run of the memoized view `id` returned, for a measuring run that takes its kept extent.
pub(crate) fn kept_output(ctx: &Context, id: Id) -> Option<Output> {
    with(ctx, |store, _, _| store.entries.get(&id).and_then(|entry| entry.settled.as_ref()?.output.clone()))
}

/// The scoped geometry the kept real run and sizing runs read.
pub(crate) fn app_value_reads(ctx: &Context, id: Id) -> crate::runtime::layout_memory::AppValueReads {
    with(ctx, |store, _, _| {
        let Some(entry) = store.entries.get(&id) else { return Default::default() };
        let mut reads = crate::runtime::layout_memory::AppValueReads::new();
        for (_, _, handed) in &entry.measures {
            crate::runtime::layout_memory::extend_app_value_reads(&mut reads, &handed.app_values);
        }
        if let Some(run) = &entry.settled {
            crate::runtime::layout_memory::extend_app_value_reads(&mut reads, &run.record.facts.app_values);
        }
        reads
    })
}

/// The bindings the last real run of the memoized view `id` read, and whether it read a framework input, for a
/// replay that layout memory records in place of the run.
pub(crate) fn kept_reads(ctx: &Context, id: Id) -> Option<(Vec<BindKey>, bool)> {
    with(ctx, |store, _, _| {
        let facts = &store.entries.get(&id)?.settled.as_ref()?.record.facts;
        let sensed = Input::ALL.into_iter().any(|input| facts.inputs.contains(input) && layout_memory::senses(input));
        Some((facts.reads.iter().copied().collect(), sensed))
    })
}

/// The values edited in the running frame (`note_edit`).
pub(crate) fn edited_in_frame(ctx: &Context) -> Vec<BindKey> {
    with(ctx, |store, _, frame| store.changes.edited_in(frame).map(|edited| edited.into_keys().collect()).unwrap_or_default())
}

/// The serial of the last edit (`note_edit`): a run notes it when it starts.
pub(crate) fn edits(ctx: &Context) -> u64 {
    with(ctx, |store, _, _| store.changes.serial)
}

/// Keeps the entry of the child `id` this frame: a replayed run does not reach the children inside it.
pub(crate) fn keep(ctx: &Context, owner: Option<Id>, id: Id) {
    with(ctx, |store, _, frame| {
        store.touch(owner, id, frame);
    });
}

/// Notes that the collection `owner` shows, for the replays of the runs around it: a replay reaches neither the
/// collection nor its rows, whose extents it keeps while the replays show it (`Store::drop_parked`).
pub(crate) fn keep_area(ctx: &Context, owner: Id) {
    replay::journal(
        ctx,
        || owner,
        |ctx, &owner| {
            with(ctx, |store, _, frame| {
                if store.reached.contains_key(&owner) {
                    store.replayed.insert(owner, frame);
                }
            });
        },
    );
}

/// Forgets runs containing an owner whose retained state changed outside their inputs. Nested records include the
/// inner owners too, so every containing view runs again; unrelated views keep their records and measures.
pub(crate) fn invalidate_owner(ctx: &Context, owner: Id) {
    let mut removed = Vec::new();
    let mut affected = Vec::new();
    PerViewport::<Store>::each_viewport(ctx, |viewport, store| {
        let before = removed.len();
        for entry in store.entries.values_mut() {
            if entry.settled.as_ref().is_some_and(|run| run.record.facts.owners.contains(&owner)) {
                removed.extend(entry.settled.take());
                entry.replays = None;
                entry.measures.clear();
            }
        }
        if removed.len() != before {
            affected.push(viewport);
        }
    });
    // A kept output can own values whose destruction reaches the runtime again.
    drop(removed);
    for viewport in affected {
        crate::runtime::egui::repaint::request_of(ctx, viewport);
    }
}

/// What a memoized view's real run found besides its record: what it ran for, the edit serial and the framework
/// inputs' generations when it started (`edits`, `inputs::seen`), the scroll view around it and what its
/// run returned.
pub(crate) struct Ran {
    pub(crate) key: Key,
    pub(crate) edits: u64,
    pub(crate) seen: inputs::Seen,
    pub(crate) view: Option<View>,
    pub(crate) output: Option<Output>,
    /// What the direct children of its content did, of which the kept run keeps what a grid counts.
    pub(crate) content_facts: ContentFacts,
}

/// Keeps the real run `record` of the memoized view `id`, which ran at `place` and took `rect`. A run in a pass egui
/// will discard keeps none: egui paints nothing of that pass (`Painter::is_visible` is false in it), so the run registers
/// invisible widgets and no nodes, which a shown pass's replay must not add. The kept record stays the last shown pass's.
/// The view keeps the sizing measures of this pass only (`Entry::measures`).
pub(crate) fn ran(ctx: &Context, id: Id, record: Record, place: Place, rect: Rect, Ran { key, edits, seen, view, output, content_facts }: Ran) {
    if ctx.will_discard() {
        return;
    }
    let revealed = focus::targets(ctx)[1];
    let engaged_now = record.focus.stop_ids().any(|stop| revealed == Some(stop));
    let lives = crate::runtime::memory::ended_generation(ctx);
    let sensed = crate::runtime::pointer::sensed(ctx, &record.facts.sensors, &record.widgets);
    let pointer = crate::runtime::pointer::hover_point(ctx);
    let mut settled = Settled {
        record,
        frame: 0,
        place,
        rect,
        asked_width: content_facts.asked_width,
        fills_cell: content_facts.fills_cell,
        engaged: engaged_now,
        sensed,
        pointer,
        key,
        pass: 0,
        edits,
        output,
        lives,
        seen,
        view,
    };
    let holes: Vec<Rect> = settled.record.facts.holes.iter().map(|hole| hole.rect).collect();
    settled.engaged |= pressed(ctx, place.layer, place.interactive_rect(rect).intersect(place.clip), &settled.record.facts.overlays, &holes);
    let replaced = with(ctx, |store, pass_nr, frame| {
        settled.frame = frame;
        settled.pass = pass_nr;
        let settled = Arc::new(settled);
        let Some(entry) = store.entries.get_mut(&id) else { return Some(settled) };
        entry.measures.retain(|(_, seen, _)| *seen == pass_nr);
        entry.settled.replace(settled)
    });
    // As in `with`: the output of the run before can reach the runtime when it is dropped.
    drop(replaced);
}

/// The size this pass's measuring run of the measure-only child `id` found, and the values it read: a later run in the
/// pass takes that size, whatever room it has, so the pass places by one size. The caller notes the values as read
/// again, so an edit of one later in the pass reruns it. A run of an earlier pass is not reused: the content's inputs
/// are not tracked, so it is measured again in each pass.
pub(crate) fn measured(ctx: &Context, id: Id) -> Option<(Vec2, Vec<BindKey>)> {
    with(ctx, |store, pass_nr, frame| {
        let run = store.touch(None, id, frame).measured.as_ref()?;
        (run.pass == pass_nr).then(|| (run.size, run.reads.clone()))
    })
}

/// Keeps the measuring run of the measure-only child `id` in this pass: the values it read and the size it took.
pub(crate) fn measured_run(ctx: &Context, id: Id, reads: Vec<BindKey>, size: Vec2) {
    write(ctx, id, |store, pass_nr, frame| {
        store.touch(None, id, frame).measured = Some(MeasuredRun { reads, pass: pass_nr, size });
    });
}

/// Notes that the value `key` changed in this frame: a memoized view that read it runs.
pub(crate) fn note_edit(ctx: &Context, key: BindKey) {
    with(ctx, |store, _, frame| {
        let changes = &mut store.changes;
        if changes.edited.0 != frame {
            changes.edited = (frame, HashMap::new());
        }
        changes.serial += 1;
        changes.edited.1.insert(key, changes.serial);
    });
}

/// [`note_edit`] for a value that changes after the views that read it ran, as a live room's size does
/// (`contract::LiveRoom`). A view that read it runs in the frame's discard pass, or in the next frame that shows the
/// view when the frame has none left.
pub(crate) fn note_late_edit(ctx: &Context, key: BindKey) {
    note_edit(ctx, key);
    with(ctx, |store, _, _| {
        let changes = &mut store.changes;
        changes.late.insert(key, changes.serial);
    });
}

/// Records the extent of a row of the collection `owner` that was measured this pass. The collection places the rows
/// it does not build by it (its item layout answers for rows it never built), and every run of the pass that reaches
/// the row takes it without measuring the row again.
pub(crate) fn remember(ctx: &Context, owner: Id, id: Id, size: Vec2) {
    write(ctx, id, |store, pass_nr, frame| {
        let entry = store.touch(Some(owner), id, frame);
        entry.sizes[1] = Some(Measured {
            size,
            key: Key::None,
            room: Rect::NOTHING,
            flow: Flow::default(),
            fills: None,
            content_fills: None,
            content_facts: ContentFacts::default(),
        });
        entry.measured_in = Some(pass_nr);
    });
}

/// Runs `f` with a reader of the extents the rows of the collection `owner` had in the last pass that measured them,
/// each with whether that pass is this one, for a collection that reads many entries at once.
pub(crate) fn reading<R>(ctx: &Context, owner: Id, f: impl FnOnce(&dyn Fn(Id) -> Option<(Vec2, bool)>) -> R) -> R {
    with(ctx, |store, pass_nr, frame| {
        store.reached.insert(owner, frame);
        let store = std::cell::RefCell::new(store);
        f(&|id| {
            let mut store = store.borrow_mut();
            let entry = store.entries.get_mut(&id)?;
            entry.touched = frame;
            let size = entry.sizes[1].or(entry.sizes[0]).map(|measured| measured.size)?;
            Some((size, entry.measured_in == Some(pass_nr)))
        })
    })
}

/// Starts the real run that lays out the content of the scroll area of `view`, which names `anchor` as its scroll
/// position and glides to `reveal`: the children it places report to it.
pub(crate) fn begin(ctx: &Context, view: View, anchor: Option<Id>, reveal: Option<Id>) {
    with(ctx, |store, _, _| {
        store.placed.insert(view.owner, Placed { view: Some(view), ..Placed::named(anchor, reveal, view.axes) });
    });
}

/// Reports, in the real run that lays out the content of `view`'s area, that the child `id` took `rect` as `took`
/// says. Its actual start decides whether it can anchor; `bounds` tracks the anchor's movement and extent.
pub(crate) fn place(ctx: &Context, view: &View, id: Id, (rect, bounds): (Rect, Rect), took: Took) {
    note_place(ctx, view.owner, id, (rect, bounds), took);
}

/// Reports that the child `id` of the area `owner` took `rect`, with anchor bounds `bounds`. A settled run around the
/// child that is replayed later reports both again, moved with the run, and the area takes their places from the view
/// it shows then; an area inside the replayed run does not lay out in that pass, and its places were taken (`placed`).
fn note_place(ctx: &Context, owner: Id, id: Id, (rect, bounds): (Rect, Rect), took: Took) {
    replay::journal(
        ctx,
        || (owner, id, rect, bounds, took),
        |ctx, &(owner, id, rect, bounds, took)| note_place(ctx, owner, id, (rect, bounds), took),
    );
    with(ctx, |store, _, _| {
        if let Some(placed) = store.placed.get_mut(&owner)
            && let Some(view) = placed.view
        {
            let start = view.start_of(view.rect);
            placed.note_at(id, view.start_of(bounds) - start, bounds.size(), view.start_of(rect) - start);
            if took != Took::Mark {
                placed.children.push(Child { id, rect, ran: took == Took::Ran });
            }
        }
    });
}

/// Notes, in the real run that lays out the bar line `owner`, its next rule or member `item`. A settled run around it
/// that is replayed later notes it again, moved with the run, so the bar draws the rules its replayed members hold; a
/// line inside the replayed run does not lay out in that pass, and its record holds the rules it drew.
pub(crate) fn note_line(ctx: &Context, owner: Id, item: LineItem) {
    let layer = match &item {
        LineItem::Rule { layer, .. } => Some(*layer),
        LineItem::Member { .. } => None,
    };
    replay::journal_on_layer(ctx, layer, || (owner, item.clone()), |ctx, (owner, item)| note_line(ctx, *owner, item.clone()));
    with(ctx, |store, _, _| {
        if let Some(placed) = store.placed.get_mut(&owner)
            && placed.view.is_some()
        {
            placed.line.push(item);
        }
    });
}

/// What the children of the area `owner` reported since `begin`. The area keeps the children it placed as its
/// siblings until its next real run.
pub(crate) fn placed(ctx: &Context, owner: Id) -> Placed {
    with(ctx, |store, _, _| {
        let mut placed = store.placed.remove(&owner).unwrap_or_default();
        if let Some(view) = placed.view {
            store.siblings.insert(owner, Siblings { rtl: view.rtl, children: std::mem::take(&mut placed.children) });
        }
        placed
    })
}

/// The neighbours of the innermost child of a scroll area whose last run registered `stop`, as the area's last real
/// run placed them, where one before or after it did not run (`Beside`). `None` when the child did not run in that
/// pass (its stops have no bounds to measure from) or both its neighbours ran.
pub(crate) fn beside(ctx: &Context, stop: crate::runtime::focus::StopKey) -> Option<Beside> {
    with(ctx, |store, _, _| {
        // A child inside another child of the same area registered a part of the outer one's stops.
        let (id, entry) = store.entries.iter().filter(|(_, entry)| entry.focus.holds(stop)).min_by_key(|(_, entry)| entry.focus.stop_count())?;
        let siblings = store.siblings.get(&entry.owner?)?;
        let at = siblings.children.iter().position(|child| child.id == *id)?;
        let here = siblings.children[at];
        if !here.ran {
            return None;
        }
        let from_start = |rect: Rect| {
            let x = if siblings.rtl { rect.max.x - here.rect.max.x } else { rect.min.x - here.rect.min.x };
            Vec2::new(x, rect.min.y - here.rect.min.y)
        };
        // A memoized view inside a lazy child can register exactly the same stops. Both take a place
        // in the scroll area, in completion order. Look past the matching wrapper whichever one the
        // lookup found, without skipping a distinct built neighbour.
        let wrapper =
            |child: &Child| child.ran && store.entries.get(&child.id).is_some_and(|other| other.focus.stop_keys().eq(entry.focus.stop_keys()));
        let before = siblings.children.iter().take(at).rev().find(|child| !wrapper(child));
        let after = siblings.children.iter().skip(at.saturating_add(1)).find(|child| !wrapper(child));
        let unbuilt: SmallVec<[(Id, Vec2); 2]> =
            [before, after].into_iter().flatten().filter(|child| !child.ran).map(|child| (child.id, from_start(child.rect))).collect();
        (!unbuilt.is_empty()).then(|| Beside { stops: entry.focus.stop_keys().collect(), unbuilt })
    })
}

/// How far the offset an anchor gives may differ from the offset shown before the anchor moves it: less than half a
/// pixel is the rounding of the starts it compares.
pub(crate) const ANCHOR_SLACK: f32 = 0.5;

/// The anchor rule, after the real run of a scroll area reported `placed`. `moved` is how far the offset moved since
/// the anchor was named (a move takes the anchor's place in the view with it), `view` the view's size, and `room` how
/// far the offset can go back and ahead. While the anchor's child shows in the view, the shift that puts it back at its
/// place is returned when there is one: the area moves by it, keeps the anchor and runs the pass again, so extents that
/// changed before the child do not move what is in view. Otherwise the anchor becomes the first child at or after the
/// view's start. Places are relative to the view, so the rule holds at any offset.
pub(crate) fn follow(
    anchor: &mut Option<Anchor>,
    placed: &Placed,
    moved: Vec2,
    view: Vec2,
    (back, ahead): (Vec2, Vec2),
    axes: (bool, bool),
) -> Option<Vec2> {
    if let Some(named) = anchor.as_mut() {
        named.at -= moved;
        let shows = |at: f32, extent: f32, view: f32| at < view && at + extent.max(0.0) >= 0.0;
        // A view at its start whose anchor only names its first child stays at its start: content that arrives before
        // that child shows, as in a view never scrolled (a list at its top shows a row inserted above its first one, as
        // `ScrollAnchor::Start` says). A row a zoom or a reveal holds keeps its place at any offset.
        let holds_start = named.edge && (!axes.0 || back.x <= ANCHOR_SLACK) && (!axes.1 || back.y <= ANCHOR_SLACK);
        if let Some((at, extent)) = placed.anchor
            && !holds_start
            && (!axes.0 || shows(named.at.x, extent.x, view.x))
            && (!axes.1 || shows(named.at.y, extent.y, view.y))
        {
            let shift = (at - named.at).clamp(-back.max(Vec2::ZERO), ahead.max(Vec2::ZERO));
            let shift = Vec2::new(if axes.0 { shift.x } else { 0.0 }, if axes.1 { shift.y } else { 0.0 });
            if shift.abs().max_elem() > ANCHOR_SLACK {
                return Some(shift);
            }
        }
    }
    *anchor = placed.first.map(|(child, at)| Anchor { child, at, edge: true });
    None
}
