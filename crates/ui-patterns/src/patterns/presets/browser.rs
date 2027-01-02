//! `PresetBrowser`: a library of named presets shown as thumbnails, with groups, a grid or a list, a thumbnail size,
//! search, rename and drag to reorder.
//!
//! The host keeps the library and performs every command; the browser shows the rows it is given, changes only its
//! `PresetState` and reports `PresetEvent`s. The grid view is a `TileGrid` of `Tile`s under group headers, the list
//! view a tree `List` of `ListRow`s; both read the same rows and the same state. Action rows (`actions`) follow the
//! presets as rows of the same collection in both views: the grid's tail rows, the list's last rows.

mod reorder;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use reorder::PresetReorder;

use super::event::{PresetEvent, PresetOutput};
use super::footer::{PresetFooter, PresetFooterEvent, PresetFooterOptions};
use super::model::{CellShape, PresetListStyle, PresetRow, PresetRowMenu, PresetTiles, ThumbInfo, children_end, has_captions};
use super::source::PresetSource;
use super::state::{DefaultOpen, PresetState, PresetView};
use super::words::PresetWords;
use crate::bars::{Bar, BarKind};
use crate::choice::Segmented;
use crate::contract::{
    Bind, BodyCx, CollectionEvent, ColumnSpec, DragPayload, DragPicture, DropAt, DropKind, DropMark, DropPayload, DropPlace, DropTarget, DropZone,
    Entry, ListDrag, MemoProps, MemoView, OpenChange, Outbox, Pattern, Props, Rename, ReorderMove, ReorderRule, RowHeight, RowPreview, SelectMode,
    Show as _, ShowCollection as _, ShowContainer as _, SpaceAction, ToggleColumn, ToggleEdit, TooltipSpec, request_rename,
};
use crate::display::Divider;
use crate::layout_components::Stack;
use crate::list::{List, ListRow, RowInk, ThumbPoints, ThumbSize, ToggleCell, ToggleFace, ToggleState};
use crate::menu::{Menu, MenuItem};
use crate::notices::{Notice, NoticeLayout};
use crate::primitives::{ContentPainterCx, IconSpec};
use crate::runtime::access::{Politeness, announce};
use crate::runtime::env::{Env, Label};
use crate::runtime::memory::Remember as _;
use crate::runtime::{drag, focus};
use crate::text::TextField;
use crate::tile_grid::{BadgeKind, CaptionPlace, CardMark, CardText, GridEvent, GridZoom, GroupHeads, TailRow, Tile, TileGrid, TileGroup, TileZoom};
use craft_behavior::{
    ColumnKey, ColumnWidth, DisplayOrder, DropOperation, EditEvent, GesturePhase, IconId, ItemSource, Mixed, Selection, SelectionChange,
    SelectionModel,
};
use craft_i18n::matcher::Matcher;
use craft_theme::variant::Tone;
use egui::{Id, Pos2, Rect, Ui};
use std::any::Any;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

/// The commands of a preset's context menu. They are app commands: the browser reports a run row as the event of the
/// same name, and a host that binds a key to one handles it as it handles the event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::CommandSet)]
#[command(prefix = "presetItem")]
#[non_exhaustive]
pub enum PresetItemCommands {
    // The rows also run inside a modal dialog: a preset picker in a dialog renames and deletes its presets there.
    /// Delete the preset.
    #[command(modal = "in_dialogs", label = "Delete")]
    Delete,
    /// Delete the group and the presets in it.
    #[command(modal = "in_dialogs", label = "Delete Group")]
    DeleteGroup,
    /// Rename the preset.
    #[command(modal = "in_dialogs", label = "Rename…")]
    Rename,
    /// Rename the group.
    #[command(modal = "in_dialogs", label = "Rename Group…")]
    RenameGroup,
}

/// The zoom from which list rows show their large thumbnail, and the zoom up to which they show the small one.
const LARGE_FROM: f64 = 1.5;
const SMALL_UNTIL: f64 = 0.75;

/// The key of a row of the browser's collections: a preset or group of the app's rows, the action row at an index of
/// `PresetBrowser::actions`, or the line between the presets and the actions. The browser maps it back to the app's key
/// at every edge it reports through. The key is the same type for every app key type, so the browser's `List` and
/// `TileGrid` are one collection type each.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum BrowserKey {
    Preset(ErasedKey),
    Action(usize),
    Separator,
}

impl BrowserKey {
    /// The row key of the app's key `key`.
    fn of<K: Eq + Hash + Send + Sync + 'static>(key: K) -> Self {
        BrowserKey::Preset(ErasedKey::new(key))
    }

    /// The app's key of a preset or group row, `None` for an action row or the separator.
    fn preset<K: 'static>(&self) -> Option<&K> {
        match self {
            BrowserKey::Preset(key) => key.get(),
            BrowserKey::Action(_) | BrowserKey::Separator => None,
        }
    }

    /// The app's key of a preset or group row, cloned.
    fn app<K: Clone + 'static>(&self) -> Option<K> {
        self.preset().cloned()
    }
}

/// An app key with its type erased. Two erased keys are equal when they hold equal values of the same type; the hash
/// is the value's hash.
#[derive(Clone)]
struct ErasedKey {
    hash: u64,
    key: Arc<dyn Any + Send + Sync>,
    eq: fn(&dyn Any, &dyn Any) -> bool,
}

impl ErasedKey {
    fn new<K: Eq + Hash + Send + Sync + 'static>(key: K) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        ErasedKey { hash: hasher.finish(), key: Arc::new(key), eq: same_value::<K> }
    }

    fn get<K: 'static>(&self) -> Option<&K> {
        self.key.downcast_ref()
    }
}

/// Whether `a` and `b` are equal values of type `K`.
fn same_value<K: Eq + 'static>(a: &dyn Any, b: &dyn Any) -> bool {
    matches!((a.downcast_ref::<K>(), b.downcast_ref::<K>()), (Some(a), Some(b)) if a == b)
}

impl PartialEq for ErasedKey {
    fn eq(&self, other: &Self) -> bool {
        let (a, b): (&dyn Any, &dyn Any) = (&*self.key, &*other.key);
        self.hash == other.hash && (self.eq)(a, b)
    }
}

impl Eq for ErasedKey {}

impl Hash for ErasedKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.hash);
    }
}

impl std::fmt::Debug for ErasedKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ErasedKey").field(&self.hash).finish()
    }
}

/// The app's change of a selection change the browser's collection reports: only the rows `selectable` accepts stay in
/// it. Action rows are never part of the host's selection. Cell changes do not occur under the modes the browser allows.
fn app_change<K: Clone + 'static>(change: SelectionChange<BrowserKey>, selectable: impl Fn(&K) -> bool) -> Option<SelectionChange<K>> {
    match change {
        SelectionChange::Set(keys) => Some(SelectionChange::Set(keys.iter().filter_map(BrowserKey::app).filter(|key| selectable(key)).collect())),
        SelectionChange::Toggle(key) => key.app().filter(|key| selectable(key)).map(SelectionChange::Toggle),
        SelectionChange::Clear => Some(SelectionChange::Clear),
        _ => None,
    }
}

/// The app's drag of a drag the browser's collection carries: its presets and groups. `None` for a drag grabbed at an
/// action row, which never drags.
fn app_drag<K: Clone + 'static>(drag: &ListDrag<BrowserKey>) -> Option<ListDrag<K>> {
    let grabbed = drag.grabbed.app()?;
    Some(ListDrag::new(drag.list, drag.keys.iter().filter_map(BrowserKey::app).collect(), grabbed))
}

/// The drop zone's target: a preset row (not a group) dragged from this browser's collection, dropped at the pointer.
struct ZoneDrop<'r, K> {
    source: Id,
    rows: &'r [PresetRow<K>],
    zone: DropZone,
}

impl<K: Clone + PartialEq + 'static> DropTarget<ListDrag<BrowserKey>> for ZoneDrop<'_, K> {
    type Drop = (K, Pos2);

    fn accept(&self, drag: &ListDrag<BrowserKey>, at: Pos2, _: DropOperation) -> Option<(K, Pos2)> {
        let key = drag.grabbed.preset::<K>().filter(|_| drag.list == self.source)?;
        self.rows.iter().any(|row| row.key == *key && !row.is_group()).then(|| (key.clone(), at))
    }

    fn mark(&self, _: &(K, Pos2)) -> DropMark {
        DropMark::Into(self.zone.rect())
    }
}

/// The app's move of a move the browser's collection reports. Only presets and groups drag, and only they take a drop
/// (`can_drag`, `accepts`), so every key of a move is one of the app's.
fn app_move<K: Clone + 'static>(mv: ReorderMove<BrowserKey>) -> Option<ReorderMove<K>> {
    Some(ReorderMove {
        key: mv.key.app()?,
        keys: mv.keys.iter().filter_map(BrowserKey::app).collect(),
        to: mv.to,
        copy: mv.copy,
        parent: mv.parent.as_ref().and_then(BrowserKey::app),
    })
}

/// The host's part of the row menu: a body drawn for the target row.
pub type RowBodyFn<'a, K> = Box<dyn Fn(&mut Ui, &K) + 'a>;

type RowItemsFn<'a, K> = Box<dyn Fn(&K) -> Vec<Entry<String>> + 'a>;

/// The host's rows of the row menu for a target ([`PresetBrowser::row_items`]).
pub struct RowItems<'a, K>(RowItemsFn<'a, K>);

impl<'a, K> RowItems<'a, K> {
    /// The rows that `items` gives for a target.
    pub fn new(items: impl Fn(&K) -> Vec<Entry<String>> + 'a) -> Self {
        RowItems(Box::new(items))
    }

    /// The rows for `key`: how the browser builds its row menu.
    pub(super) fn items(&self, key: &K) -> Vec<Entry<String>> {
        (self.0)(key)
    }
}

/// Paints the tip of a tile or row on hover ([`PresetBrowser::tip`]).
pub(super) type TipFn<'a, K> = Box<dyn Fn(&mut Ui, &K) + 'a>;

/// The rows and the order the shown collection lists them in: what a drop needs to say where a payload landed in the
/// host's rows.
struct RowMap<'a, K> {
    rows: &'a [PresetRow<K>],
    /// The positions in `rows` of the collection's items, in display order.
    displayed: Vec<usize>,
}

impl<K: Clone + Eq + 'static> RowMap<'_, K> {
    /// The host's place of a place in the browser's collection; `None` where no drop lands: on a group, an action row
    /// or the separator, or past the presets.
    fn host(&self, at: &DropAt<BrowserKey>) -> Option<DropAt<K>> {
        match at {
            DropAt::Onto(key) => {
                let key = key.preset::<K>()?;
                self.rows.iter().any(|row| row.key == *key && !row.is_group()).then(|| DropAt::Onto(key.clone()))
            }
            DropAt::Gap { key, insert, .. } if *insert <= self.displayed.len() => {
                let over = match key {
                    Some(key) => Some(key.app::<K>()?),
                    None => None,
                };
                Some(DropAt::gap(over, full_position(self.rows, &self.displayed, &[], *insert)))
            }
            _ => None,
        }
    }
}

/// The host's test of a payload, with the payload type erased so the drop's lifetime stays covariant: a browser that
/// borrows its rows for less than the host's closure lives takes the drop as it is.
type DropAccepts<'a, K> = Rc<dyn Fn(&dyn Any, &DropAt<K>) -> bool + 'a>;

/// Builds the drop kind of one payload type over the rows of one browser pass.
type BuildDrop<K> = for<'m> fn(DropPlace, DropAccepts<'m, K>, Rc<RowMap<'m, K>>) -> DropKind<'m, BrowserKey>;

/// A drop target on the presets: a host payload of type `P` dropped onto a preset or between presets.
pub struct PresetDrop<'a, K> {
    place: DropPlace,
    accepts: DropAccepts<'a, K>,
    /// The drop kind of the payload type the drop was made for, over the rows of one browser pass.
    build: BuildDrop<K>,
}

impl<'a, K: Clone + Eq + 'static> PresetDrop<'a, K> {
    /// Takes payloads of type `P` at `place` where `accepts` agrees; the drop comes back as `PresetEvent::Dropped`.
    pub fn new<P: Send + Sync + 'static>(place: DropPlace, accepts: impl Fn(&P, &DropAt<K>) -> bool + 'a) -> Self {
        PresetDrop {
            place,
            accepts: Rc::new(move |payload, at| payload.downcast_ref::<P>().is_some_and(|payload| accepts(payload, at))),
            build: drop_kind::<P, K>,
        }
    }

    /// The drop kind over the rows of `map`.
    fn kind<'m>(&self, map: Rc<RowMap<'m, K>>) -> DropKind<'m, BrowserKey>
    where
        'a: 'm,
    {
        (self.build)(self.place, Rc::clone(&self.accepts), map)
    }
}

fn drop_kind<'m, P: Send + Sync + 'static, K: Clone + Eq + 'static>(
    place: DropPlace,
    accepts: DropAccepts<'m, K>,
    map: Rc<RowMap<'m, K>>,
) -> DropKind<'m, BrowserKey> {
    DropKind::new::<P>(place, move |payload, at| map.host(at).is_some_and(|at| accepts(payload, &at)))
}

type BrowserToolsFn<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

/// The host's controls at the reading end of the toolbar, after the search field: a picker's buttons and menus.
pub struct BrowserTools<'a>(BrowserToolsFn<'a>);

impl<'a> BrowserTools<'a> {
    /// The controls that `show` adds.
    pub fn new(show: impl FnMut(&mut Ui) + 'a) -> Self {
        BrowserTools(Box::new(show))
    }

    /// Adds the controls: how a picker hands its own to the browser it opens.
    pub(super) fn show(&mut self, ui: &mut Ui) {
        (self.0)(ui);
    }
}

/// The host's body below the last row, inside the browser's own scroll ([`PresetBrowser::after`]).
pub struct BrowserAfter<'a>(Box<dyn FnMut(&mut Ui) + 'a>);

impl<'a> BrowserAfter<'a> {
    /// The body that `show` draws.
    pub fn new(show: impl FnMut(&mut Ui) + 'a) -> Self {
        BrowserAfter(Box::new(show))
    }

    /// Draws the body.
    fn show(&mut self, ui: &mut Ui) {
        (self.0)(ui);
    }
}

/// The mark column of a browser's list view.
#[derive(Clone, Debug, PartialEq, crate::contract::MemoProps)]
pub struct PresetMark {
    face: ToggleFace,
    name: Label,
    tooltip: Option<Label>,
    on_tone: Tone,
}

impl PresetMark {
    /// A mark drawn with the icon `on` while on and `off` while off, named `name` for a screen reader.
    pub fn new(on: IconId, off: IconId, name: impl Into<Label>) -> Self {
        Self { face: ToggleFace::icons(on, off), name: name.into(), tooltip: None, on_tone: Tone::Neutral }
    }

    /// Draws the on icon in `tone`'s ink, so a marked preset reads as marked (a favourite's star in `Warn`); the row's
    /// glyph ink by default.
    #[must_use]
    pub fn on_tone(mut self, tone: Tone) -> Self {
        self.on_tone = tone;
        self
    }

    /// Sets the tooltip of the mark.
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<Label>) -> Self {
        self.tooltip = Some(text.into());
        self
    }
}

type BrowserBandFn<'a, K> = Box<dyn FnMut(&mut Ui) -> Vec<PresetEvent<K>> + 'a>;

/// The host's content between the toolbar and the presets (a picker's row of recently used presets); the events it
/// returns join the browser's, before the presets' own.
pub struct BrowserBand<'a, K>(BrowserBandFn<'a, K>);

impl<'a, K> BrowserBand<'a, K> {
    /// The content that `show` adds, reporting its events.
    pub fn new(show: impl FnMut(&mut Ui) -> Vec<PresetEvent<K>> + 'a) -> Self {
        BrowserBand(Box::new(show))
    }

    /// Adds the content and returns its events: how a picker hands its own to the browser it opens.
    pub(super) fn show(&mut self, ui: &mut Ui) -> Vec<PresetEvent<K>> {
        (self.0)(ui)
    }
}

/// A library of named presets shown as thumbnails.
///
/// - **Rows.** The host's flat display list: groups with their depth, then presets. The grid view shows each group as
///   a header over its presets; the list view shows the tree.
/// - **State.** `state` is the view, the thumbnail zoom, the open groups and the search text. Bind it with
///   `Bind::bound`: the browser writes a changed state through the binding.
/// - **Keys and pointer.** The arrows move the focus without selecting; a click or Space selects, Enter selects and
///   applies, a double click applies, F2 renames, Left and Right close and open a group, and a drag or Cmd/Ctrl+] and [
///   (Shift to the ends) reorder by the `reorder` rules. The host performs the delete, rename and move it is told of.
/// - **Search.** The toolbar's field keeps the presets whose name matches, with their groups, all open; Up, Down and
///   Enter go from the field to the presets.
/// - **Selection.** The host's `selection`, in the collection's modes (`select`): `Single` by default, `Multi` for
///   Shift ranges and Cmd/Ctrl toggles. `PresetEvent::Select` reports a plain pick only.
/// - **Marks.** A list view can show a toggle for each marked row; pressing it reports `PresetEvent::Mark` without selecting.
/// - **Row menu.** Rename, Move to, Delete, the host's `row_items` and its `row_body` (`row_menu`) act on the row the
///   menu was asked for, which the browser keeps until the menu closes, else on the selection's lead (none with
///   `row_menu_needs_row`).
/// - **Secondary click.** It selects the preset for the row menu and is no pick, unless `secondary_picks` is on.
/// - **Actions.** Rows after the presets, below a divider (`actions`): Down from the last preset reaches them, and a
///   click or Enter reports `PresetEvent::Action`. They are never dragged or renamed and are no part of the host's
///   selection; a picker's row for a value that is no preset shows as the chosen row while that selection is empty.
///
/// ```ignore
/// let out = PresetBrowser::new("Swatches", Bind::bound(&mut state), &source).selection(Bind::given(Selection::single(chosen.clone()))).toolbar(true).show(ui);
/// for event in out.events { /* the host applies Select, Activate, Reorder, ... */ }
/// ```
#[must_use = "show the browser with `show`"]
#[derive(Pattern, Props)]
#[pattern(probe(PresetBrowser<'static, u32>))]
pub struct PresetBrowser<'a, K: Clone + Eq + Hash + Send + Sync + MemoProps + 'static> {
    label: Label,
    /// The browser's own id, which `PresetBrowser::request_rename` names; the scope id of the `Ui` it is shown in
    /// when none is given.
    #[prop]
    browser_id: Option<Id>,
    state: Bind<'a, PresetState<K>>,
    source: &'a PresetSource<'a, K>,
    /// The host's selection. With `Bind::given`, every change comes out as `PresetEvent::Selection`; with
    /// `Bind::bound`, the browser writes the binding.
    #[prop]
    selection: Option<Bind<'a, Selection<K>>>,
    /// How picks select: `Single` by default; `Multi` gives the collection rules in both views.
    #[prop]
    select: SelectMode,
    /// With `SelectMode::Multi`, Select All on the focused presets selects them all (on by default); off, it stays with
    /// the commands around the browser.
    #[prop]
    select_all: bool,
    /// Lets selection interactions include titled groups in both views. Group disclosure remains a separate control.
    #[prop]
    select_groups: bool,
    /// With `select_groups`, a click without modifiers on a group's header in the grid also opens or closes the group,
    /// as it does without `select_groups`. Off by default. The list is unchanged.
    #[prop]
    toggle_picked_groups: bool,
    /// Scrolls this preset into view once.
    #[prop]
    reveal: Option<K>,
    /// Another value starts the lead over, as another search does: the list then marks no row for the keys until one is
    /// selected or the keys reach one, and it stays scrolled where it is with the key focus it has. A host changes it
    /// when it clears the selection.
    #[prop]
    lead_version: u64,
    /// The shape of a grid tile's picture.
    #[prop]
    cell_shape: CellShape,
    /// How large the grid view's tiles are; the list view is the same for both.
    #[prop]
    tiles: PresetTiles,
    /// How the list view shows its rows: thumbnails at the browser's zoom or a set height, names alone, or names alone
    /// under caption heads ([`PresetListStyle::Names`]). Grid tiles keep their own settings.
    #[prop]
    list_style: PresetListStyle,
    /// Where a card shows that it is chosen under `PresetTiles::Cards`: a ring round its picture, or an outline round
    /// the whole card.
    #[prop]
    card_mark: CardMark,
    /// The zoom the thumbnails span and how it steps; the footer's slider uses the same.
    #[prop]
    thumb_range: TileZoom,
    /// Which groups are open before the user toggles any.
    #[prop]
    default_open: DefaultOpen,
    /// A row above the presets with the search field and the grid and list buttons.
    #[prop]
    toolbar: bool,
    /// The toolbar's search field; off, the toolbar keeps the view buttons and the host's tools, and the search is
    /// cleared.
    #[prop]
    search: bool,
    /// Also match group labels without their children, and leave a search with no matches blank.
    #[prop]
    group_search: bool,
    /// Keep selection in the view. Seed it from the host when its selection changes or the selected rows are removed.
    /// Editing the search clears the view and reports the change without writing to the host binding.
    /// A pick that holds no preset (a group's row) leaves the selection. The host does not hold it, so the
    /// Delete keys on a selected preset, the row menu's Delete on a selected preset and the footer's Delete report
    /// `PresetEvent::Delete` for each selected preset that is shown (not in a closed group). The Delete keys on a preset
    /// that is not selected, such as one the arrow keys moved to, report that preset alone. The Delete keys on a group
    /// and the row menu's Delete Group report that group alone. Space on the focused preset picks it alone (Ctrl+Space
    /// toggles it), and Escape leaves the selection and stays with the commands around the browser.
    #[prop]
    view_selection: bool,
    /// The host's controls at the reading end of the toolbar.
    #[prop(func = "FnMut(&mut Ui)")]
    tools: Option<BrowserTools<'a>>,
    /// Places the host's tools at the reading start, the search field after them and the view buttons at the end.
    /// Where the browser is narrow the field gets shorter first; tools that still do not fit scroll, and the view
    /// buttons stay in view. Off by default, preserving the existing toolbar order.
    #[prop]
    tools_at_start: bool,
    /// The host's content between the toolbar and the presets, whose events join the browser's.
    #[prop(func = "FnMut(&mut Ui) -> Vec<PresetEvent<K>>")]
    band: Option<BrowserBand<'a, K>>,
    /// A body drawn below the last row inside the browser's own scroll, measured like a row, its version kept under
    /// `host_version`.
    #[prop(func = "FnMut(&mut Ui)")]
    after: Option<BrowserAfter<'a>>,
    /// What a secondary click or the context-menu key opens: the standard row menu, the host's `row_items` and
    /// `row_body` alone, or nothing.
    #[prop]
    row_menu: PresetRowMenu,
    /// Accepts an exactly empty inline name for preset items. Off by default; groups and whitespace-only input
    /// still keep their old names. The host remains responsible for identity uniqueness and a meaningful
    /// accessible name on rows whose visible label is empty. `PresetLibrary` refuses an empty name
    /// (`PresetError::EmptyName`), so a host that turns this on keeps its presets in its own storage.
    #[prop]
    allow_empty_inline_rename: bool,
    /// Delete and Backspace on the presets report `PresetEvent::Delete` (on by default). Off, the keys go on to the
    /// app, as in a panel whose presets are deleted only by its menu and buttons; the row menu's Delete still reports.
    #[prop]
    delete_keys: bool,
    /// A double click on a name renames it in place: a preset's or a group's label in the list, a group's header in
    /// the grid. A double click elsewhere on a list row applies the preset or opens the group, on the release. Off by
    /// default.
    #[prop]
    label_double_click_rename: bool,
    /// The host's part of the row menu, drawn for the target row: after the standard rows and the `row_items` rows
    /// (or after the `row_items` rows alone with `PresetRowMenu::Host`). `row_items` supplies rows as data, which the
    /// browser draws and reports as `PresetEvent::Menu`; `row_body` draws whatever it likes and reports nothing. With
    /// both set, the `row_items` rows come first and the body follows them, with no divider between.
    #[prop(boxed = "Fn(&mut Ui, &K) + 'a")]
    row_body: Option<RowBodyFn<'a, K>>,
    /// A secondary click that lands on no row opens no row menu, even while a preset is selected. Off by default: the
    /// menu then acts on the selection's lead.
    #[prop]
    row_menu_needs_row: bool,
    /// A secondary click on a preset picks it: its release reports `PresetEvent::Select`, as a plain click does (under
    /// `SelectMode::Multi` it first narrows a multiple selection to the preset, with `PresetEvent::Selection`). Off by
    /// default. For a picker without a row menu (`PresetRowMenu::Off`); the context-menu key and a click on a row's
    /// mark never pick, and neither does a press and release on different presets or columns.
    #[prop]
    secondary_picks: bool,
    /// The host's rows of the row menu for a target, after the standard ones (or alone with `PresetRowMenu::Host`),
    /// before any `row_body`. Items, separators and headings show only when one of the rows is an item; with
    /// `PresetRowMenu::Host`, a target with none (and no `row_body`) opens no menu.
    #[prop(func = "Fn(&K) -> Vec<Entry<String>>")]
    row_items: Option<RowItems<'a, K>>,
    /// The grid's caption place; `None` keeps the rule of captions below when a row has one.
    #[prop]
    caption_place: Option<CaptionPlace>,
    /// The presets in use, which get the current ring.
    #[prop]
    current: Vec<K>,
    /// Presets drag out as `ListDrag<K>`, without reorder or a drop zone.
    #[prop]
    drags: bool,
    /// How group heads show: titled rows, or full-width rules between the groups, which are always open.
    #[prop]
    group_heads: GroupHeads,
    /// Fixes the view, whatever the state says; the toolbar then has no view buttons.
    #[prop]
    view_lock: Option<PresetView>,
    /// Presets (and groups) drag and move by these rules.
    #[prop]
    reorder: Option<PresetReorder>,
    /// An area outside the browser (a canvas, a timeline) where a dragged preset drops: a release there reports
    /// `PresetEvent::DropAt` with the pointer in the zone's layer space. Groups dropped there report nothing. Without
    /// `reorder` presets still drag, to the zone and to the host's own drop targets only.
    #[prop]
    drop_zone: Option<DropZone>,
    actions: Vec<Label>,
    /// Shows the action row at this index of [`actions`](Self::actions) as the chosen row while the host's selection
    /// is empty: a picker's row for a value that is no preset.
    #[prop(optional, vis = "pub(super)")]
    checked_action: Option<usize>,
    /// Paints the tip that shows on hover over a tile or row.
    #[prop(boxed = "Fn(&mut Ui, &K) + 'a")]
    tip: Option<TipFn<'a, K>>,
    drops: Vec<PresetDrop<'a, K>>,
    /// The host's payloads a preset drag carries beside its `ListDrag<K>`.
    payloads: Vec<DragPayload>,
    /// The picture an item drag of a preset shows by the pointer.
    drag_picture: Option<DragPicture>,
    /// The version of everything the host's closures read: the tip painter (`tip`), the row menu's body (`row_body`)
    /// and rows (`row_items`), the body after the presets (`after`), the drop rules (`takes_drop`), the payload maps
    /// (`drag_payload`) and the drag picture (`drag_picture`). The host gives a new version whenever one of them would answer differently. While the version holds and nothing
    /// reaches the presets, their view repaints its last run; without a version a browser with any of those closures
    /// runs its view in every pass.
    #[prop]
    host_version: Option<u64>,
    /// The search field is its scope's default stop (`Initial::Default`): a picker's popover opens with the focus in
    /// it, so typing filters the presets.
    search_first: bool,
    /// Escape in the search field keeps its text and goes on to the enclosing scope (a picker's popover closes on it)
    /// instead of clearing the field.
    search_passes_escape: bool,
    /// Names the toolbar's search field for automation with `key`, a whole key the host supplies.
    #[prop(into)]
    search_key: Option<Arc<str>>,
    /// The search field's placeholder in place of "Search": what the browser searches ("Search templates").
    #[prop(into)]
    search_hint: Option<Label>,
    /// A footer under the presets, made from these options with the browser's zoom bound to its slider and the count
    /// of presets.
    #[prop]
    footer: Option<PresetFooterOptions<'a>>,
    /// The most rows the presets show before they scroll, in either view: a library that can grow long shown inside a
    /// body that scrolls (a dialog page) keeps its own scroll this way.
    #[prop]
    max_rows: Option<u16>,
    /// The least rows the presets are tall, in either view: rows the filter or a search hides leave their room, so a
    /// host sized from its content (a dialog) keeps its size as the shown presets change.
    #[prop]
    min_rows: u16,
    /// The browser takes the presets' height, up to `room_height` (then they scroll), instead of the available
    /// height: for a host that sizes to its content, such as a floating panel.
    #[prop(quantity = "room the host's panel offers, in points")]
    room_height: Option<f32>,
    /// The columns of tiles the grid asks for where it takes its width from its content (a popover): its width holds
    /// this many tiles. 0 asks for one tile's width.
    #[prop]
    columns: u16,
    /// What the browser shows when `rows` is empty, in place of the default words.
    #[prop(into)]
    empty: Option<Label>,
    /// What the browser shows when a search matches none of `rows`, in place of the default words: what it holds
    /// ("No templates match.").
    #[prop(into)]
    no_match: Option<Label>,
    /// List view: a leading toggle column that shows each row's `PresetRow::mark` and reports `PresetEvent::Mark`.
    #[prop]
    mark: Option<PresetMark>,
    /// The list view's rows flow into columns of cells `aspect` times as wide as a row is high, a tight token gap
    /// apart, once the list is as wide as two of them: they keep that width and fill a column as tall as the list shows
    /// before the next one to the right (`List::flow_columns`). A list with groups, and a narrower one, keeps one
    /// column across its width.
    #[prop(quantity = "aspect ratio: a cell's width over the row height")]
    list_columns: Option<f32>,
    /// With [`list_columns`](Self::list_columns), a list with groups flows too: under each group's header its presets
    /// wrap across as many cells as the width holds (`List::flow_groups`), and a cell too narrow for a name cuts it
    /// with an ellipsis.
    #[prop(flag)]
    grouped_columns: bool,
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + MemoProps + 'static> PresetBrowser<'a, K> {
    /// A browser named `label` of the presets of `source`, keeping its view settings in `state`: a grid of square
    /// thumbnails, no toolbar, with a context menu.
    pub fn new(label: impl Into<Label>, state: Bind<'a, PresetState<K>>, source: &'a PresetSource<'a, K>) -> Self {
        PresetBrowser {
            label: label.into(),
            browser_id: None,
            state,
            source,
            selection: None,
            select: SelectMode::Single,
            select_all: true,
            select_groups: false,
            toggle_picked_groups: false,
            reveal: None,
            lead_version: 0,
            cell_shape: CellShape::Square,
            tiles: PresetTiles::Thumbnails,
            list_style: PresetListStyle::Zoom,
            card_mark: CardMark::Picture,
            thumb_range: TileZoom::Ladder,
            default_open: DefaultOpen::All,
            toolbar: false,
            search: true,
            group_search: false,
            view_selection: false,
            tools: None,
            tools_at_start: false,
            band: None,
            row_menu: PresetRowMenu::Standard,
            allow_empty_inline_rename: false,
            delete_keys: true,
            label_double_click_rename: false,
            row_body: None,
            row_menu_needs_row: false,
            secondary_picks: false,
            row_items: None,
            caption_place: None,
            current: Vec::new(),
            drags: false,
            group_heads: GroupHeads::Titled,
            view_lock: None,
            reorder: None,
            drop_zone: None,
            actions: Vec::new(),
            checked_action: None,
            tip: None,
            after: None,
            drops: Vec::new(),
            payloads: Vec::new(),
            drag_picture: None,
            host_version: None,
            search_first: false,
            search_passes_escape: false,
            search_key: None,
            search_hint: None,
            footer: None,
            max_rows: None,
            min_rows: 0,
            room_height: None,
            columns: 0,
            empty: None,
            no_match: None,
            mark: None,
            list_columns: None,
            grouped_columns: false,
        }
    }

    /// Takes host payloads dropped onto a preset or between presets; each drop comes back as `PresetEvent::Dropped`.
    pub fn takes_drop(mut self, drop: PresetDrop<'a, K>) -> Self {
        self.drops.push(drop);
        self
    }

    /// A preset drag carries `map` of it too, for the host's drop targets of type `P` (an app's paint payload), beside
    /// the `ListDrag<K>` the browser's own targets take. Presets the map gives a payload for drag without `drags`.
    pub fn drag_payload<P: Send + Sync + 'static>(mut self, map: impl Fn(&ListDrag<K>) -> Option<P> + Send + Sync + 'static) -> Self {
        self.payloads.push(DragPayload::new(move |drag: &ListDrag<BrowserKey>| map(&app_drag(drag)?)));
        self
    }

    /// An item drag of a preset shows `map` of it by the pointer, on the grid and the list.
    pub fn drag_picture(mut self, map: impl Fn(&ListDrag<K>) -> Option<egui::TextureId> + Send + Sync + 'static) -> Self {
        self.drag_picture = Some(DragPicture::new(move |drag: &ListDrag<BrowserKey>| map(&app_drag(drag)?)));
        self
    }

    /// The id of the browser's list, the `ListDrag::list` of its drags: a footer action accepts only drags from its own
    /// browser.
    pub fn list_id(browser: Id) -> Id {
        rows_id(browser)
    }

    /// Makes the search field, when shown, its scope's default stop.
    pub(super) fn search_first(mut self) -> Self {
        self.search_first = true;
        self
    }

    /// Makes Escape in the search field go on to the enclosing scope, with the text kept, in place of clearing the field.
    pub(super) fn search_passes_escape(mut self) -> Self {
        self.search_passes_escape = true;
        self
    }

    /// Rows after the presets, below a divider, as a preset menu lists its commands ("Create preset", "Detach"). They
    /// are rows of the browser's collection in both views: the lead reaches them with Down from the last preset, and a
    /// click or Enter on one reports `PresetEvent::Action` with its index in `labels`.
    pub fn actions(mut self, labels: impl IntoIterator<Item = Label>) -> Self {
        self.actions = labels.into_iter().collect();
        self
    }
}

/// The rows the browser shows, as a display order over `rows`, then `actions` action rows.
struct Shown<'a, K> {
    rows: &'a [PresetRow<K>],
    at: Vec<usize>,
    /// The row key of each of `at`, made once per pass.
    keys: Vec<BrowserKey>,
    open: Vec<bool>,
    tree: bool,
    /// The groups are caption heads (`PresetListStyle::Names`): rows that keys and clicks skip.
    captions: bool,
    actions: usize,
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> Shown<'a, K> {
    fn new(rows: &'a [PresetRow<K>], at: Vec<usize>, open: Vec<bool>, (tree, captions): (bool, bool), actions: usize) -> Self {
        let keys = at.iter().map(|&row| BrowserKey::of(rows[row].key.clone())).collect();
        Shown { rows, at, keys, open, tree, captions, actions }
    }
}

impl<K> Shown<'_, K> {
    /// The preset row at position `at`, `None` for the separator or an action row.
    fn row(&self, at: usize) -> Option<&PresetRow<K>> {
        self.at.get(at).map(|&row| &self.rows[row])
    }

    /// Whether a line sets the action rows off from the presets: both are shown.
    fn separated(&self) -> bool {
        self.actions > 0 && !self.at.is_empty()
    }
}

impl<K> DisplayOrder<BrowserKey> for Shown<'_, K> {
    fn len(&self) -> usize {
        self.at.len() + usize::from(self.separated()) + self.actions
    }

    fn key(&self, at: usize) -> BrowserKey {
        match self.keys.get(at) {
            Some(key) => key.clone(),
            None if self.separated() && at == self.at.len() => BrowserKey::Separator,
            None => BrowserKey::Action(at - self.at.len() - usize::from(self.separated())),
        }
    }

    fn is_section(&self, at: usize) -> bool {
        (self.separated() && at == self.at.len()) || (self.captions && self.row(at).is_some_and(PresetRow::is_group))
    }

    fn depth(&self, at: usize) -> usize {
        self.row(at).filter(|_| self.tree).map_or(0, |row| row.depth)
    }

    fn has_children(&self, at: usize) -> bool {
        self.tree && self.row(at).is_some_and(PresetRow::is_group)
    }

    fn open(&self, at: usize) -> bool {
        self.open.get(at).copied().unwrap_or(false)
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.row(at).map(|row| std::borrow::Cow::Borrowed(row.label.as_str()))
    }
}

const MARK: ColumnKey = ColumnKey::new("mark");
const NAME: ColumnKey = ColumnKey::new("name");

impl<K> ItemSource<BrowserKey> for Shown<'_, K> {
    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        *column == MARK && self.row(at).is_some_and(|row| row.mark == Some(true))
    }
}

/// The positions of the rows to show: without a search, the rows outside closed groups; with one, the presets whose
/// label, `search_name` or one of its `keywords` matches and their groups. Group search also keeps a named header
/// without matching children.
fn shown_rows<K>(rows: &[PresetRow<K>], open: &[bool], matcher: Option<&Matcher>, group_search: bool) -> Vec<usize> {
    if let Some(matcher) = matcher {
        let found = |text: &str| matcher.score(text).is_some();
        let mut keep = vec![false; rows.len()];
        let mut path: Vec<usize> = Vec::new();
        for (at, row) in rows.iter().enumerate() {
            while path.last().is_some_and(|&ancestor| rows[ancestor].depth >= row.depth) {
                path.pop();
            }
            if (!row.is_group() || group_search)
                && (found(&row.label) || row.search_name.as_deref().is_some_and(found) || row.keywords.iter().any(|word| found(word)))
            {
                keep[at] = true;
                for &ancestor in &path {
                    keep[ancestor] = true;
                }
            }
            path.push(at);
        }
        return (0..rows.len()).filter(|&at| keep[at]).collect();
    }
    let open = |at: usize| open.get(at).copied().unwrap_or(false);
    let mut out = Vec::with_capacity(rows.len());
    let mut at = 0;
    while at < rows.len() {
        out.push(at);
        at = if rows[at].is_group() && !open(at) { children_end(rows, at) } else { at + 1 };
    }
    out
}

/// The glyph of a group row in both views: an open or a closed folder.
fn folder(open: bool) -> IconId {
    IconId::new(if open { "folder_open" } else { "folder" })
}

/// The grid's tiles and group headers from the shown rows: each header covers the presets that follow it inside its
/// group.
struct Plan {
    tiles: Vec<usize>,
    groups: Vec<TileGroup<BrowserKey>>,
    group_rows: Vec<usize>,
}

fn grid_plan<K: Clone + Eq + Hash + Send + Sync + 'static>(
    rows: &[PresetRow<K>],
    shown: &[usize],
    open: impl Fn(usize) -> bool,
    count: impl Fn(usize) -> Option<String>,
    select_groups: bool,
) -> Plan {
    let mut plan = Plan { tiles: Vec::new(), groups: Vec::new(), group_rows: Vec::new() };
    let mut counting = false;
    for &at in shown {
        let row = &rows[at];
        if row.is_group() {
            let open = open(at);
            let mut group = TileGroup::new(BrowserKey::of(row.key.clone()), plan.tiles.len(), 0, row.label.clone())
                .open(open)
                .depth(row.depth)
                .icon(folder(open));
            if select_groups {
                group = group.selectable();
            }
            if let Some(detail) = count(at) {
                group = group.detail(detail);
            }
            plan.groups.push(group);
            plan.group_rows.push(at);
            counting = true;
            continue;
        }
        plan.tiles.push(at);
        if counting
            && let (Some(group), Some(&head)) = (plan.groups.last_mut(), plan.group_rows.last())
            && row.depth > rows[head].depth
        {
            group.count += 1;
        } else {
            counting = false;
        }
    }
    plan
}

/// The position in the full row list that a place `to` among the shown rows means: `to` counts the rows that remain
/// shown once `moved` are out (none for a drop); the result counts all rows that remain once the moved rows and the
/// rows inside moved groups are out, as the library's reorder takes it.
fn full_position<K: Eq>(rows: &[PresetRow<K>], shown: &[usize], moved: &[K], to: usize) -> usize {
    let mut gone = vec![false; rows.len()];
    for key in moved {
        if let Some(at) = rows.iter().position(|row| row.key == *key) {
            gone[at..children_end(rows, at)].fill(true);
        }
    }
    let anchor = shown.iter().copied().filter(|&at| !moved.contains(&rows[at].key)).nth(to);
    match anchor {
        Some(anchor) => (0..anchor).filter(|&at| !gone[at]).count(),
        None => gone.iter().filter(|gone| !**gone).count(),
    }
}

/// The rows stamp of a query and the host's `lead_version`: another of either starts the lead over.
fn lead_stamp(query: &str, version: u64) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    query.hash(&mut hasher);
    version.hash(&mut hasher);
    hasher.finish()
}

fn list_thumb(zoom: f64) -> ThumbSize {
    if zoom >= LARGE_FROM {
        ThumbSize::Large
    } else if zoom < SMALL_UNTIL {
        ThumbSize::Small
    } else {
        ThumbSize::Medium
    }
}

fn card_aspect(shape: CellShape) -> f32 {
    match shape {
        CellShape::Square => 1.0,
        CellShape::Ratio { wide, high } => f32::from(wide) / f32::from(high.max(1)),
    }
}

/// What a pass of either view reported that the browser acts on.
struct Pass<K> {
    seen: Vec<Seen<K>>,
    grid: Vec<GridEvent<K>>,
}

enum Seen<K> {
    Selection(SelectionChange<K>),
    Select(K),
    /// A click on a row that the selection already held alone.
    Picked(K),
    Dropped(DropAt<K>, DropOperation, DropPayload),
    Activate(K),
    Open(OpenChange<K>),
    /// A row's menu was asked for: `clicked` by a secondary click on the row itself, else on its mark, by a key, by the
    /// row's button or by a press and release on different rows or columns.
    Menu {
        key: K,
        clicked: bool,
    },
    Reorder(EditEvent<ReorderMove<K>>),
    Rename(EditEvent<Rename<K>>),
    Delete(Vec<K>),
    Toggle(EditEvent<ToggleEdit<K>>),
}

/// The events of a collection that the browser acts on, whatever its items report.
fn seen<K: Clone, E>(events: Vec<CollectionEvent<K, E>>) -> Vec<Seen<K>> {
    let mut out = Vec::with_capacity(events.len());
    for event in events {
        match event {
            CollectionEvent::Selection { change, .. } => {
                let picked = match &change {
                    SelectionChange::Set(keys) => keys.last().cloned(),
                    _ => None,
                };
                out.push(Seen::Selection(change));
                out.extend(picked.map(Seen::Select));
            }
            // A click on the sole selected row: a pick again for a preset, the action for the checked action row.
            CollectionEvent::Picked { key, .. } => out.push(Seen::Picked(key)),
            CollectionEvent::Activate(key) => out.push(Seen::Activate(key)),
            CollectionEvent::Open(change) => out.push(Seen::Open(change)),
            CollectionEvent::ContextMenu(request) => {
                let clicked = request.click && request.column != Some(MARK);
                out.push(Seen::Menu { key: request.key, clicked });
            }
            CollectionEvent::Reorder(edit) => out.push(Seen::Reorder(edit)),
            CollectionEvent::Rename(edit) => out.push(Seen::Rename(edit)),
            CollectionEvent::Delete(keys) => out.push(Seen::Delete(keys)),
            CollectionEvent::Toggle(edit) => out.push(Seen::Toggle(edit)),
            CollectionEvent::Dropped { at, op, payload, .. } => out.push(Seen::Dropped(at, op, payload)),
            _ => {}
        }
    }
    out
}

fn retain_present_selection<K: Eq>(selection: &mut Selection<K>, rows: &[PresetRow<K>]) {
    let present = |key: &K| rows.iter().any(|row| &row.key == key);
    selection.items.retain(present);
    if selection.lead.as_ref().is_some_and(|key| !present(key)) {
        selection.lead = None;
    }
    if selection.anchor.as_ref().is_some_and(|key| !present(key)) {
        selection.anchor = None;
    }
}

/// The row the row menu acts on: its key, and the label it had when the menu was asked for. A host may key rows by
/// position, so a key can come to name another row while the menu is open; its label then tells.
#[derive(Clone, crate::contract::MemoProps)]
struct MenuTarget<K> {
    key: K,
    label: String,
}

impl<K: Clone + Eq> MenuTarget<K> {
    fn of(row: &PresetRow<K>) -> Self {
        MenuTarget { key: row.key.clone(), label: row.label.clone() }
    }

    /// The index of the target in `rows`; `None` once it is gone or its key names a row with another label.
    fn position(&self, rows: &[PresetRow<K>]) -> Option<usize> {
        rows.iter().position(|row| row.key == self.key).filter(|&at| rows[at].label == self.label)
    }
}

/// What the browser keeps in its container's memory: the row the open menu was asked for, and the state as read and
/// as the pass changes it, which the body and the footer region share. The binding is written once, by the last
/// region that runs.
#[derive(Clone)]
struct BrowserMemory<K> {
    menu_target: Option<MenuTarget<K>>,
    /// The root frame of the last run that showed no menu for the target. The target is dropped in the next frame, not
    /// in a later pass of this one, where the menu of the lead would take its place.
    menu_unshown: Option<u64>,
    before: PresetState<K>,
    local: PresetState<K>,
    host_selection: Selection<K>,
    view_selection: Selection<K>,
    /// The keys of the rows the presets view showed in its last run (under `view_selection`): a selected preset in a
    /// closed group is none of them.
    shown_keys: Vec<K>,
}

impl<K> Default for BrowserMemory<K> {
    fn default() -> Self {
        BrowserMemory {
            menu_target: None,
            menu_unshown: None,
            before: PresetState::new(),
            local: PresetState::new(),
            host_selection: Selection::default(),
            view_selection: Selection::default(),
            shown_keys: Vec::new(),
        }
    }
}

/// The rows [`PresetBrowser::rekey_selection`] says have a new key, until the browser's next pass takes them. A session
/// slot of the browser's `rekeyed_id`.
#[derive(Clone)]
struct Rekeyed<K>(Moves<K>);

/// Old keys with the row's new one, `None` for a row that is gone.
type Moves<K> = Vec<(K, Option<K>)>;

impl<K> Default for Rekeyed<K> {
    fn default() -> Self {
        Rekeyed(Vec::new())
    }
}

/// The slot of the moves the browser with the rows `rows` has not taken yet.
fn rekeyed_id(rows: Id) -> Id {
    rows.with("rekeyed")
}

/// Where `moves` takes `key`.
fn rekeyed<K: Clone + Eq>(moves: &[(K, Option<K>)], key: K) -> Option<K> {
    match moves.iter().find(|(from, _)| *from == key) {
        Some((_, to)) => to.clone(),
        None => Some(key),
    }
}

/// Adds the moves `next`, which name the keys `moves` leaves, to `moves`, so one lookup makes both.
fn chain_moves<K: Clone + Eq>(moves: &mut Moves<K>, next: Moves<K>) {
    for (_, to) in moves.iter_mut() {
        *to = to.take().and_then(|key| rekeyed(&next, key));
    }
    let new: Vec<_> = next.into_iter().filter(|(from, _)| moves.iter().all(|(known, _)| known != from)).collect();
    moves.extend(new);
}

fn rekey_selection<K: Clone + Eq>(selection: &mut Selection<K>, moves: &[(K, Option<K>)]) {
    selection.items = std::mem::take(&mut selection.items).into_iter().filter_map(|key| rekeyed(moves, key)).collect();
    selection.lead = selection.lead.take().and_then(|key| rekeyed(moves, key));
    selection.anchor = selection.anchor.take().and_then(|key| rekeyed(moves, key));
}

type StateBind<'a, K> = RefCell<Bind<'a, PresetState<K>>>;

/// Writes the state the pass changed through the binding.
fn commit<K: Clone + Eq + Hash + Send + Sync + 'static>(cx: &mut BodyCx<'_>, state: &StateBind<'_, K>, rows: &[PresetRow<K>], name: &str) {
    let (before, mut local) = {
        let memory = cx.keep::<BrowserMemory<K>>();
        (memory.before.clone(), memory.local.clone())
    };
    local.retain_groups(rows);
    if local != before {
        let event = EditEvent::set(Mixed::Same(before), local, Arc::from(name), None);
        let _ = state.borrow_mut().reborrow().write(cx, &event);
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + MemoProps + 'static> PresetBrowser<'_, K> {
    /// Asks the browser with the id `browser` (the one given to `browser_id`, or the `scope_id` of the `Ui`
    /// it is shown in) to start renaming the row `key` at its next pass, as the row menu's Rename does. A key the
    /// browser lacks or may not rename is ignored; the request is taken once.
    pub fn request_rename(ctx: &egui::Context, browser: Id, key: &K) {
        request_rename(ctx, rows_id(browser), &BrowserKey::of(key.clone()));
    }

    /// Tells the browser with the id `browser` (as in [`request_rename`](Self::request_rename)) that rows have a new
    /// key, so that the selection the view keeps (`view_selection`) stays on the rows the user selected. A host whose
    /// keys count positions, such as the second preset of a shared name, calls it before the browser shows the changed
    /// rows. `moves` pairs each old key with the row's new one, `None` for a row that is gone; all pairs apply at once,
    /// so two rows can swap keys. Calls before the browser's next pass add up in order.
    pub fn rekey_selection(ctx: &egui::Context, browser: Id, moves: Vec<(K, Option<K>)>) {
        if moves.is_empty() || !crate::runtime::measure::effect(ctx, "rekey_selection") {
            return;
        }
        crate::runtime::memory::with_session::<Rekeyed<K>, _>(ctx, rekeyed_id(rows_id(browser)), |pending| chain_moves(&mut pending.0, moves));
        ctx.request_repaint();
    }

    /// Shows the browser across the available width and reports what the user did, in order.
    pub fn show(self, ui: &mut Ui) -> PresetOutput<K> {
        let PresetBrowser {
            label,
            browser_id,
            state,
            source,
            selection,
            select,
            select_all,
            select_groups,
            toggle_picked_groups,
            reveal,
            lead_version,
            cell_shape,
            tiles: tile_size,
            list_style,
            card_mark,
            thumb_range,
            default_open,
            toolbar,
            search,
            group_search,
            view_selection,
            mut tools,
            tools_at_start,
            mut band,
            row_menu,
            allow_empty_inline_rename,
            delete_keys,
            label_double_click_rename,
            row_body,
            row_menu_needs_row,
            secondary_picks,
            row_items,
            after,
            caption_place,
            current,
            drags,
            group_heads,
            view_lock,
            reorder,
            drop_zone,
            actions,
            checked_action,
            tip: tip_painter,
            drops,
            payloads,
            drag_picture,
            host_version,
            search_first,
            search_passes_escape,
            search_key,
            search_hint,
            footer,
            max_rows,
            min_rows,
            room_height,
            columns,
            empty: empty_text,
            no_match,
            mark,
            list_columns,
            grouped_columns,
        } = self;

        let env = Env::of(ui);
        let words = env.words::<PresetWords>();
        let list_id = rows_id(browser_id.unwrap_or_else(|| ui.scope_id()));
        let name = label.as_str().to_owned();
        let has_footer = footer.is_some();
        let state = RefCell::new(state);
        let after = after.map(RefCell::new);
        let selection = RefCell::new(selection);
        let footer_events: RefCell<Vec<PresetEvent<K>>> = RefCell::new(Vec::new());
        let kept = source.rows(ui.ctx(), &env);
        let rows = kept.as_slice();

        let body = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
            let before = match state.borrow_mut().reborrow().read(cx) {
                Some(Mixed::Same(held)) => held,
                _ => PresetState::new(),
            };
            let mut local = before.clone();
            local.zoom = local.zoom_in(&thumb_range);
            // A measuring run writes no memory back and may not read the moves: they wait for the pass that shows the browser.
            let measuring = ui.is_sizing_pass() || crate::runtime::measure::active(ui.ctx());
            let moves = if measuring {
                Vec::new()
            } else {
                crate::runtime::memory::with_session::<Rekeyed<K>, _>(ui.ctx(), rekeyed_id(list_id), |pending| std::mem::take(&mut pending.0))
            };
            let root_frame = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
            let menu_target = {
                let memory = cx.keep::<BrowserMemory<K>>();
                if !moves.is_empty() {
                    rekey_selection(&mut memory.host_selection, &moves);
                    rekey_selection(&mut memory.view_selection, &moves);
                    memory.menu_target =
                        memory.menu_target.take().and_then(|MenuTarget { key, label }| Some(MenuTarget { key: rekeyed(&moves, key)?, label }));
                }
                if memory.menu_unshown.is_some_and(|at| at < root_frame) {
                    memory.menu_target = None;
                    memory.menu_unshown = None;
                }
                memory.before = before;
                memory.local = local.clone();
                memory.menu_target.clone()
            };

            if toolbar {
                let modes = [
                    Entry::new(PresetView::Grid, words.grid_view.clone()).icon(IconId::new("layout_grid")),
                    Entry::new(PresetView::List, words.list_view.clone()).icon(IconId::new("list")),
                ];
                let locked = view_lock.is_some();
                let bar = Bar::new(Label::Empty, BarKind::Tool);
                let mut search_field = |ui: &mut Ui| {
                    if search {
                        let field = TextField::search(words.search.clone(), Bind::bound(&mut local.filter))
                            .placeholder(search_hint.clone().unwrap_or_else(|| words.search.clone()));
                        let field = field.drives(list_id);
                        let field = if search_first { field.default_stop() } else { field };
                        let field = if search_passes_escape { field.keeps_on_escape() } else { field };
                        let field = match search_key.clone() {
                            Some(key) => field.automation_key(key),
                            None => field,
                        };
                        field.show(ui);
                    }
                };
                let mut view_buttons = |ui: &mut Ui| {
                    if !locked {
                        Segmented::new(words.view.clone(), Bind::bound(&mut local.view), &modes).show(ui);
                    }
                };
                match tools.as_mut() {
                    // The search field is in the body with the host's tools, so a narrow browser shortens the field
                    // before anything scrolls, and the view buttons stay at the end.
                    Some(tools) if tools_at_start => {
                        let _ = bar.trailing(|ui, _| view_buttons(ui)).show(ui, |ui, _| {
                            tools.show(ui);
                            search_field(ui);
                        });
                    }
                    tools => {
                        let bar = match tools {
                            Some(tools) => bar.trailing(|ui, _| tools.show(ui)),
                            None => bar,
                        };
                        let _ = bar.show(ui, |ui, _| {
                            search_field(ui);
                            view_buttons(ui);
                        });
                    }
                }
            }
            let search_edited = toolbar && search && local.filter != cx.keep::<BrowserMemory<K>>().before.filter;
            // A hidden search field filters nothing: a search typed before hiding it would otherwise keep presets
            // out of the list with no field to show why.
            if toolbar && !search {
                local.filter.clear();
            }
            let mut events = band.as_mut().map(|band| band.show(ui)).unwrap_or_default();
            // Under `Rule` every group is open and the state's open groups are not read.
            let open: Vec<bool> = if group_heads == GroupHeads::Rule {
                vec![true; rows.len()]
            } else {
                let test = local.open_test(rows, default_open);
                (0..rows.len()).map(test).collect()
            };
            let mut held: Selection<K> = match selection.borrow_mut().as_mut().map(|bind| bind.reborrow().read(cx)) {
                Some(Some(Mixed::Same(held))) => held,
                _ => Selection::default(),
            };
            let mut restored = None;
            if view_selection {
                let memory = cx.keep::<BrowserMemory<K>>();
                let host_unchanged = memory.host_selection == held;
                if host_unchanged {
                    held.clone_from(&memory.view_selection);
                } else {
                    memory.host_selection.clone_from(&held);
                }
                let had_items = !held.items.is_empty();
                retain_present_selection(&mut held, rows);
                if host_unchanged && had_items && held.items.is_empty() {
                    held.clone_from(&memory.host_selection);
                    retain_present_selection(&mut held, rows);
                    if !held.items.is_empty() {
                        restored = Some(held.items.clone());
                    }
                }
                if search_edited {
                    if !held.items.is_empty() {
                        events.push(PresetEvent::Selection(SelectionChange::Clear));
                    }
                    held.apply(SelectionChange::Clear);
                }
            }
            let mut sent = Vec::new();
            let props = ListProps {
                source,
                label: label.clone(),
                list_id,
                open,
                query: local.filter.trim().to_owned(),
                group_search,
                view: view_lock.unwrap_or(local.view),
                zoom: local.zoom,
                selection: held.clone(),
                select,
                select_all,
                view_selection,
                select_groups,
                toggle_picked_groups,
                reveal: reveal.clone(),
                lead_version,
                menu_target,
                cell_shape,
                tiles: tile_size,
                list_style,
                card_mark,
                columns,
                list_columns,
                grouped_columns,
                max_rows,
                min_rows,
                reorder,
                drop_zone,
                actions: &actions,
                checked_action,
                row_menu,
                allow_empty_inline_rename,
                delete_keys,
                label_double_click_rename,
                row_menu_needs_row,
                secondary_picks,
                drags,
                group_heads,
                caption_place,
                current: current.clone(),
                host: (tip_painter.is_some()
                    || row_body.is_some()
                    || row_items.is_some()
                    || after.is_some()
                    || drag_picture.is_some()
                    || !drops.is_empty()
                    || !payloads.is_empty())
                .then(|| {
                    let fns = HostFns {
                        tip: tip_painter.as_ref(),
                        row_body: row_body.as_ref(),
                        row_items: row_items.as_ref(),
                        after: after.as_ref(),
                        drag_picture: drag_picture.as_ref(),
                        drops: &drops,
                        payloads: &payloads,
                    };
                    match host_version {
                        Some(version) => Host::Versioned { version, fns },
                        None => Host::EveryPass(fns),
                    }
                }),
                empty: empty_text.clone(),
                no_match: no_match.clone(),
                footed: has_footer,
                mark: mark.clone(),
                sent: Outbox::new(&mut sent),
            };
            let _ = MemoView::new("presets", props, list_view::<K>).show(ui);
            let (mut menu_target, mut menu_unshown) = {
                let memory = cx.keep::<BrowserMemory<K>>();
                (memory.menu_target.clone(), memory.menu_unshown)
            };
            let mut shown_keys = None;
            for run in sent {
                shown_keys = Some(run.shown_keys);
                for event in run.events {
                    match event {
                        // A bound selection takes the change; a given one reports it.
                        PresetEvent::Selection(change) => {
                            let before = held.clone();
                            held.apply(change.clone());
                            let edit = EditEvent::set(Mixed::Same(before), held.clone(), Arc::from(name.as_str()), None);
                            let written = !view_selection && selection.borrow_mut().as_mut().is_some_and(|bind| bind.reborrow().write(cx, &edit));
                            if !written {
                                events.push(PresetEvent::Selection(change));
                            }
                        }
                        event => {
                            if let PresetEvent::Open(change) = &event {
                                local.apply_open(rows, change, default_open);
                            }
                            events.push(event);
                        }
                    }
                }
                menu_target = run.menu_target;
                menu_unshown = run.menu_unshown.then_some(root_frame);
            }

            let memory = cx.keep::<BrowserMemory<K>>();
            memory.local = local;
            memory.menu_target = menu_target;
            memory.menu_unshown = menu_unshown;
            // A pass that does not run the view (its props are as they were) leaves the rows it showed.
            if let Some(shown_keys) = shown_keys {
                memory.shown_keys = shown_keys;
            }
            let mut announcement = None;
            if view_selection && memory.view_selection != held {
                // The selection's lead or anchor can change without changing which presets are selected.
                if restored.as_ref() == Some(&held.items) {
                    announcement = match held.items.as_slice() {
                        [key] => rows.iter().find(|row| &row.key == key).map(|row| {
                            let name = row.accessible_name.as_deref().unwrap_or(&row.label);
                            words.selection_restored.fill(&[("name", name)])
                        }),
                        _ => Some(words.selection_restored_count.text(held.items.len() as u64, &env.format().integer(held.items.len() as u64))),
                    };
                }
                memory.view_selection = held;
                ui.ctx().request_repaint();
            }
            if !has_footer {
                commit(cx, &state, rows, &name);
            }
            (events, announcement)
        };

        let footer_region = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
            let Some(options) = footer.as_ref() else { return };
            let mut zoom = cx.keep::<BrowserMemory<K>>().local.zoom;
            let count = rows.iter().filter(|row| !row.is_group()).count();
            let bar = PresetFooter::new(Bind::bound(&mut zoom)).range(thumb_range).count(count).options(options.clone());
            let pressed = bar.show(ui).events;
            let mut reported = footer_events.borrow_mut();
            for event in pressed {
                // The host does not hold the view's own selection, so the button names the presets itself.
                let deletes = if view_selection && matches!(event, PresetFooterEvent::Delete) {
                    let memory = cx.keep::<BrowserMemory<K>>();
                    selected_deletes(&memory.view_selection, rows, source, &memory.shown_keys)
                } else {
                    Vec::new()
                };
                if deletes.is_empty() {
                    reported.push(PresetEvent::Footer(event));
                } else {
                    reported.extend(deletes);
                }
            }
            cx.keep::<BrowserMemory<K>>().local.zoom = zoom;
            commit(cx, &state, rows, &name);
        };

        let stack = room_height.map_or_else(|| Stack::new().fill(), |height| Stack::new().fill_width().room_height(height));
        let stack = if has_footer { stack.footer(footer_region) } else { stack };
        let shown = stack.show(ui, body);
        let (mut events, announcement) = shown.inner.unwrap_or_default();
        if let Some(message) = announcement {
            // Read focus after the browser has registered its controls. A host widget can hold focus
            // without a framework stop, but the collection's own root or part already speaks its selection.
            let ctx = ui.ctx();
            let focus_elsewhere =
                focus::focused_rec(ctx).map_or_else(|| focus::has_any(ctx), |rec| rec.stop.id != list_id && rec.stop.root != list_id);
            if focus_elsewhere {
                announce(ctx, message, Politeness::Polite);
            }
        }
        events.extend(footer_events.take());
        let drag = crate::runtime::drag::active::<ListDrag<K>>(ui.ctx()).filter(|drag| drag.list == list_id).map(|drag| (*drag).clone());
        PresetOutput::new(shown.output.clone(), events, drag)
    }
}

/// The host's closures a run of the presets view calls: the tip painter, the row menu's body, the body after the
/// presets, the drag picture and the drop targets.
#[derive(crate::contract::MemoProps)]
#[memo_props(every_pass = "a closure reads what it captured, which no key can feed")]
struct HostFns<'p, 'a, K> {
    tip: Option<&'p TipFn<'a, K>>,
    row_body: Option<&'p RowBodyFn<'a, K>>,
    row_items: Option<&'p RowItems<'a, K>>,
    after: Option<&'p RefCell<BrowserAfter<'a>>>,
    drag_picture: Option<&'p DragPicture>,
    drops: &'p [PresetDrop<'a, K>],
    payloads: &'p [DragPayload],
}

/// The host's closures as the presets view keys them: by the version the host gives for what they read
/// ([`PresetBrowser::host_version`]), else in every pass.
#[derive(crate::contract::MemoProps)]
enum Host<'p, 'a, K> {
    Versioned {
        version: u64,
        #[memo_props(covered_by = "version", reason = "the host's version stands for everything its closures read")]
        fns: HostFns<'p, 'a, K>,
    },
    EveryPass(HostFns<'p, 'a, K>),
}

impl<'p, 'a, K> Host<'p, 'a, K> {
    fn fns(&self) -> &HostFns<'p, 'a, K> {
        match self {
            Host::Versioned { fns, .. } | Host::EveryPass(fns) => fns,
        }
    }
}

/// Every input of the browser's presets view: the source, the state the toolbar left (the open groups, the search,
/// the view and the zoom), the host's selection, the row menu's target, the browser's plain settings and the host's
/// closures, and an outbox for what a run reports.
#[derive(crate::contract::MemoProps)]
struct ListProps<'p, 'a, K: 'static> {
    source: &'p PresetSource<'a, K>,
    label: Label,
    list_id: Id,
    /// Whether each row is open, by its index in the rows.
    open: Vec<bool>,
    query: String,
    group_search: bool,
    view: PresetView,
    zoom: f64,
    selection: Selection<K>,
    select: SelectMode,
    select_all: bool,
    /// The selection is the view's own, seeded from the host's.
    view_selection: bool,
    select_groups: bool,
    toggle_picked_groups: bool,
    reveal: Option<K>,
    lead_version: u64,
    menu_target: Option<MenuTarget<K>>,
    cell_shape: CellShape,
    tiles: PresetTiles,
    list_style: PresetListStyle,
    card_mark: CardMark,
    columns: u16,
    list_columns: Option<f32>,
    grouped_columns: bool,
    max_rows: Option<u16>,
    min_rows: u16,
    reorder: Option<PresetReorder>,
    drop_zone: Option<DropZone>,
    actions: &'p [Label],
    /// The action row shown as chosen while `selection` is empty.
    checked_action: Option<usize>,
    row_menu: PresetRowMenu,
    allow_empty_inline_rename: bool,
    delete_keys: bool,
    label_double_click_rename: bool,
    row_menu_needs_row: bool,
    secondary_picks: bool,
    drags: bool,
    group_heads: GroupHeads,
    #[memo_props(hash = "a fieldless enum")]
    caption_place: Option<CaptionPlace>,
    /// The presets in use, which get the current ring.
    current: Vec<K>,
    /// The host's closures; `None` without any, so the view keys on its plain props alone.
    host: Option<Host<'p, 'a, K>>,
    empty: Option<Label>,
    no_match: Option<Label>,
    /// A footer shares the browser's room: the empty message then shows inside the list, which keeps to the room the
    /// footer leaves, instead of as a notice as tall as its wrapped text.
    footed: bool,
    mark: Option<PresetMark>,
    sent: Outbox<'p, ListRun<K>>,
}

/// What a run of the presets view reports: the events, in order (each open change and each selection change once,
/// which the browser applies to its state and to the host's selection), and the row the menu acts on after the run.
struct ListRun<K> {
    events: Vec<PresetEvent<K>>,
    menu_target: Option<MenuTarget<K>>,
    /// The run showed no menu for `menu_target`.
    menu_unshown: bool,
    /// The keys of the rows the view showed, which the browser's Delete keeps to; only under `view_selection`.
    shown_keys: Vec<K>,
}

/// The presets view: the grid or the list of the shown rows, the drop zone and the row menu. The pointer is read only
/// in a run that has collection events to place, so a pointer moving elsewhere does not run the view.
#[expect(
    clippy::cognitive_complexity,
    reason = "the presets view maps both collections' events onto the browser's from one set of shared locals, so a split would pass them all through"
)]
fn list_view<K: Clone + Eq + Hash + Send + Sync + MemoProps + 'static>(props: &mut ListProps<'_, '_, K>, ui: &mut Ui) {
    let env = Env::of(ui);
    let words = env.words::<PresetWords>();
    let source = props.source;
    let kept = source.rows(ui.ctx(), &env);
    let rows = kept.as_slice();
    let ListProps {
        label,
        list_id,
        view,
        zoom,
        cell_shape,
        tiles: tile_size,
        list_style,
        card_mark,
        columns,
        max_rows,
        min_rows,
        reorder,
        drop_zone,
        row_menu,
        select,
        drags,
        group_heads,
        delete_keys,
        label_double_click_rename,
        ..
    } = &*props;
    let card_mark = *card_mark;
    // Under `PresetListStyle::Names` the list's groups are caption heads, always open.
    let names = *view == PresetView::List && *list_style == PresetListStyle::Names;
    let (list_id, view, zoom, cell_shape, tile_size, columns, max_rows, min_rows, reorder, drop_zone, row_menu, select, drags, group_heads) = (
        *list_id,
        *view,
        *zoom,
        *cell_shape,
        *tile_size,
        *columns,
        *max_rows,
        *min_rows,
        *reorder,
        *drop_zone,
        *row_menu,
        *select,
        *drags,
        *group_heads,
    );
    let (delete_keys, label_double_click_rename) = (*delete_keys, *label_double_click_rename);
    let label = label.clone();
    let actions = props.actions;
    let after = props.host.as_ref().and_then(|host| host.fns().after);
    let (tip_painter, row_body, row_items, drag_picture, drops, payloads) =
        props.host.as_ref().map(Host::fns).map_or((None, None, None, None, &[][..], &[][..]), |host| {
            (host.tip, host.row_body, host.row_items, host.drag_picture, host.drops, host.payloads)
        });
    let caption_place = props.caption_place;
    let current: Vec<BrowserKey> = props.current.iter().cloned().map(BrowserKey::of).collect();
    let reveal = props.reveal.clone();
    let mut held = props.selection.clone();
    let mut menu_target = props.menu_target.clone();
    let row_menu_needs_row = props.row_menu_needs_row;
    let secondary_picks = props.secondary_picks;
    let mut open_flags = props.open.clone();
    open_flags.resize(rows.len(), false);
    if names {
        open_flags.fill(true);
    }
    let mut events: Vec<PresetEvent<K>> = Vec::new();

    let query = props.query.clone();
    let matcher = (!query.is_empty()).then(|| Matcher::new(&env.folder(), &query));
    let shown = shown_rows(rows, &open_flags, matcher.as_ref(), props.group_search);
    let shown_keys: Vec<K> = if props.view_selection { shown.iter().map(|&at| rows[at].key.clone()).collect() } else { Vec::new() };
    // A search that matches no preset leaves out a checked action row that is the only action, so the browser says
    // that nothing matches instead of listing that row alone.
    let actions =
        if shown.is_empty() && !query.is_empty() && actions.len() == 1 && props.checked_action == Some(0) { &actions[..0] } else { actions };
    let counted = |at: usize| rows[at].count.map(|n| words.group_count.text(n as u64, &env.format().integer(n as u64)));
    let ruled_heads = group_heads == GroupHeads::Rule;
    let select_groups = props.select_groups && !ruled_heads && !names && select != SelectMode::None;
    let shown_selection = match props.checked_action.filter(|at| held.items.is_empty() && *at < actions.len()) {
        Some(at) => Selection::single(BrowserKey::Action(at)),
        None => Selection::new(
            held.items.iter().cloned().map(BrowserKey::of).collect(),
            held.lead.clone().map(BrowserKey::of),
            held.anchor.clone().map(BrowserKey::of),
        ),
    };
    let payload_drag = reorder.is_some() || drop_zone.is_some() || !drops.is_empty() || !payloads.is_empty() || drags;
    let stamp = lead_stamp(&query, props.lead_version);

    let can_drag = |key: &BrowserKey| {
        let key = key.preset::<K>();
        rows.iter().find(|row| key == Some(&row.key)).is_some_and(|row| !row.is_group() || reorder.is_some_and(|rules| rules.moves_groups()))
    };
    // No drop lands on an action row; the list also keeps every drop before them.
    let accepts = |drag: &ListDrag<BrowserKey>, over: Option<&BrowserKey>, insert: usize| {
        let (Some(rules), Some(drag)) = (reorder, app_drag::<K>(drag)) else { return false };
        match over {
            Some(BrowserKey::Action(_) | BrowserKey::Separator) => false,
            over => rules.allows(source, rows, &drag, over.and_then(BrowserKey::preset::<K>), insert),
        }
    };
    let list_accepts = |drag: &ListDrag<BrowserKey>, over: Option<&BrowserKey>, insert: usize| insert <= shown.len() && accepts(drag, over, insert);
    let rename_row = |key: &BrowserKey| key.preset::<K>().is_some_and(|key| source.can_rename(key));
    let rename_problem = |key: &BrowserKey, name: &str| source.rename_problem(key.preset::<K>()?, name);
    let paint = |row: &PresetRow<K>, selected: bool| {
        let key = row.key.clone();
        let preview = row.preview.clone();
        let icon = row.icon.clone();
        move |cx: &ContentPainterCx, rect: Rect| {
            if source.thumb(cx, rect, ThumbInfo::new(&key, selected, false)) {
                return;
            }
            // The row's own picture: its preview, or else its icon in the thumbnail's place.
            match (&preview, icon) {
                (Some(preview), _) => preview.paint.paint(cx, rect),
                (None, Some(icon)) => cx.icon(rect, &IconSpec::svg(icon)),
                (None, None) => {}
            }
        }
    };

    // An empty browser with a body after it or a footer under it shows its message as the list's empty state, so the
    // body follows it and the message keeps above the footer. A group search that matches nothing leaves the presets
    // blank, with no message.
    let nothing = shown.is_empty() && actions.is_empty();
    let blank = nothing && !query.is_empty() && props.group_search;
    let message = || {
        if query.is_empty() {
            props.empty.clone().unwrap_or_else(|| words.empty.clone())
        } else {
            props.no_match.clone().unwrap_or_else(|| words.no_match.clone())
        }
    };
    let (response, map, pass) = if nothing && !blank && after.is_none() && !props.footed {
        let response = Notice::new(Tone::Neutral, message()).layout(NoticeLayout::Centred).show(ui).response;
        (response, Rc::new(RowMap { rows, displayed: Vec::new() }), Pass { seen: Vec::new(), grid: Vec::new() })
    } else if view == PresetView::Grid && (!nothing || blank) {
        let plan = grid_plan(rows, &shown, |at| open_flags[at], counted, select_groups);
        let tiles = Shown::new(rows, plan.tiles.clone(), vec![false; plan.tiles.len()], (false, false), 0);
        // The grid's positions count its group header rows as the list's count its group rows: the shown rows.
        let map = Rc::new(RowMap { rows, displayed: shown.clone() });
        let tail: Vec<TailRow<BrowserKey>> =
            actions.iter().enumerate().map(|(at, label)| TailRow::new(BrowserKey::Action(at), label.clone())).collect();
        let aspect = card_aspect(cell_shape);
        let grid = TileGrid::<BrowserKey>::new(label.clone())
            .id(list_id)
            .select(select)
            .select_all(props.select_all)
            .escape_clears(!props.view_selection)
            .space(if props.view_selection { SpaceAction::PickLead } else { SpaceAction::default() })
            .arrows_select(false)
            .selection(Bind::given(shown_selection))
            .aspect(aspect);
        let grid = match tile_size {
            PresetTiles::Thumbnails => {
                let captions = caption_place.unwrap_or(if has_captions(rows) { CaptionPlace::Below } else { CaptionPlace::None });
                grid.caption(captions).thumb_size(ThumbSize::Large).zoom(GridZoom::Fixed(zoom))
            }
            // The zoom is a factor on the card thumbnail.
            PresetTiles::Cards => {
                grid.card().card_text(CardText::Library).card_mark(card_mark).caption(CaptionPlace::Below).zoom(GridZoom::Fixed(zoom))
            }
            // The zoom is a factor on the picture's width: a wide chip is the small thumbnail high.
            PresetTiles::Chips => grid
                .caption(CaptionPlace::None)
                .thumb_size(ThumbSize::Small)
                .zoom(GridZoom::Fixed(f64::from(aspect.max(1.0))))
                .row_height(RowHeight::Text),
        };
        let mut grid = grid
            .groups(&plan.groups)
            .tail(&tail)
            .group_heads(group_heads)
            .rename(true)
            .deletable(delete_keys)
            .rows_stamp(stamp)
            .can_rename(rename_row)
            .rename_check(rename_problem)
            .can_drag(can_drag)
            .accepts(accepts)
            .card_columns(usize::from(columns));
        if label_double_click_rename {
            grid = grid.can_rename_groups();
        }
        if reorder.is_some() {
            grid = grid.reorder(ReorderRule::new());
        }
        if !ruled_heads {
            grid = grid.collapsible();
        }
        if payload_drag {
            grid = grid.drag_payload(app_drag::<K>);
        }
        for payload in payloads {
            grid = grid.carry(payload.clone());
        }
        grid = grid.drag_preview(RowPreview::Item).current_keys(current);
        if let Some(picture) = drag_picture {
            grid = grid.drag_picture(picture.clone());
        }
        for drop in drops {
            grid = grid.takes_drop(drop.kind(Rc::clone(&map)));
        }
        if let Some(key) = &reveal {
            grid = grid.reveal(BrowserKey::of(key.clone()));
        }
        if let Some(rows) = max_rows {
            grid = grid.max_rows(rows);
        }
        grid = grid.min_rows(min_rows);
        if let Some(after) = after {
            grid = grid.tail_body(move |ui| after.borrow_mut().show(ui));
        }
        let aspect = cell_shape.aspect();
        let out = grid.show_items(ui, &tiles, &mut |key, icx| {
            let Some(row) = tiles.index_of(key).and_then(|at| tiles.row(at)) else { return Tile::new(Label::default()) };
            if let Some(tip) = tip_painter {
                let key = row.key.clone();
                icx.tip(move |ui| tip(ui, &key));
            }
            let mut tile = Tile::new(row.label.clone());
            if let Some(key) = &row.automation_key {
                tile = tile.automation_key(key.clone());
            }
            if let Some(detail) = &row.caption {
                tile = tile.detail(detail.clone());
            }
            if row.dimmed {
                tile = tile.dimmed();
            }
            if let Some(tip) = &row.tooltip {
                tile = tile.tooltip(tip.clone());
            }
            if let Some(name) = &row.accessible_name {
                tile = tile.accessible_name(name.clone());
            }
            for badge in &row.badges {
                tile = tile.badge(badge.clone());
            }
            let draw = paint(row, icx.row.selected);
            tile.thumb(row.preview.as_ref().map_or(aspect, |preview| preview.aspect), draw)
        });
        (out.response.response.clone(), map, Pass { seen: seen(out.response.events), grid: out.events })
    } else {
        let open: Vec<bool> = shown.iter().map(|&at| open_flags[at]).collect();
        let source_rows = Shown::new(rows, shown.clone(), open, (!names, names), actions.len());
        let map = Rc::new(RowMap { rows, displayed: shown.clone() });
        let thumb_size = match props.list_style {
            PresetListStyle::Zoom => Some(list_thumb(zoom)),
            PresetListStyle::TextOnly | PresetListStyle::Names => None,
            PresetListStyle::ThumbnailRows(height) => Some(ThumbSize::Custom(ThumbPoints::new(height))),
        };
        let mut list = List::<BrowserKey>::new(label.clone())
            .id(list_id)
            .tree(!names)
            .group_heads(group_heads)
            .select(select)
            .select_all(props.select_all)
            .escape_clears(!props.view_selection)
            .space(if props.view_selection { SpaceAction::PickLead } else { SpaceAction::default() })
            .arrows_select(false)
            .selection(Bind::given(shown_selection))
            .rename(true)
            .label_double_click_rename(label_double_click_rename)
            // A preset's thumbnail has no command of its own.
            .thumb_modified_picks(true)
            .deletable(delete_keys)
            .rows_stamp(stamp)
            .can_rename(rename_row)
            .rename_check(rename_problem)
            .can_drag(can_drag)
            .accepts(list_accepts);
        if props.mark.is_some() {
            list = list
                .columns(vec![
                    ColumnSpec::toggle(MARK, Label::Empty, ToggleColumn::default()),
                    ColumnSpec::new(NAME, Label::Empty, ColumnWidth::fill(1.0)),
                ])
                .rename_column(NAME);
        }
        if props.list_style == PresetListStyle::TextOnly {
            list = list.row_height(RowHeight::Text);
        }
        if let Some(aspect) = props.list_columns {
            list = list.flow_columns(aspect);
            if props.grouped_columns {
                list = list.flow_groups();
            }
        }
        if reorder.is_some() {
            list = list.reorder(ReorderRule::new().into_groups());
        }
        if payload_drag {
            list = list.drag_payload(app_drag::<K>);
        }
        for payload in payloads {
            list = list.carry(payload.clone());
        }
        list = list.drag_preview(RowPreview::Item).current_keys(current);
        if let Some(picture) = drag_picture {
            list = list.drag_picture(picture.clone());
        }
        for drop in drops {
            list = list.takes_drop(drop.kind(Rc::clone(&map)));
        }
        if let Some(key) = &reveal {
            list = list.reveal(BrowserKey::of(key.clone()));
        }
        if let Some(rows) = max_rows {
            list = list.max_rows(rows);
        }
        list = list.min_rows(min_rows);
        if let Some(after) = after {
            list = list.tail_body(move |ui| after.borrow_mut().show(ui));
        }
        if nothing && !blank {
            list = list.empty(message());
        }
        let aspect = cell_shape.aspect();
        let out = list.show_items(ui, &source_rows, &mut |key, icx| {
            let Some(&at) = source_rows.at.get(icx.at) else {
                return match key {
                    BrowserKey::Action(action) => ListRow::new(actions[*action].clone()),
                    _ => ListRow::separator(),
                };
            };
            let row = &rows[at];
            if row.is_group() && names {
                return ListRow::new(row.label.clone()).cells(icx.cells()).caption_head();
            }
            if row.is_group() {
                let mut line = ListRow::new(row.label.clone())
                    .cells(icx.cells())
                    .heading()
                    .depth(row.depth)
                    .group(icx.row.open)
                    .icon(IconSpec::svg(folder(icx.row.open)));
                if let Some(detail) = counted(at) {
                    line = line.detail(detail);
                }
                return line;
            }
            if let Some(tip) = tip_painter {
                let key = row.key.clone();
                icx.tip(move |ui| tip(ui, &key));
            }
            // A names list is flat: its presets stand at the start of the row, under their group's caption.
            let mut line = ListRow::new(row.label.clone()).cells(icx.cells()).depth(if names { 0 } else { row.depth });
            if let Some(key) = &row.automation_key {
                line = line.automation_key(key.clone());
            }
            if let (Some(mark), Some(on)) = (&props.mark, row.mark) {
                let mut cell =
                    ToggleCell::new(MARK, mark.face.clone(), ToggleState::of(on), mark.name.clone()).always_visible().on_tone(mark.on_tone);
                if let Some(tooltip) = &mark.tooltip {
                    cell = cell.tooltip(tooltip.clone());
                }
                line = line.toggle(cell);
            }
            if let Some(tag) = &row.tag {
                line = line.trailing(tag.clone());
            }
            // A names list keeps one line a row: the caption (a preset's format) stands at the row's end.
            if let Some(caption) = &row.caption {
                line = if names { line.trailing(caption.clone()) } else { line.detail(caption.clone()) };
            }
            if row.dimmed {
                line = line.ink(RowInk::Dimmed);
            }
            if let Some(tip) = &row.tooltip {
                line = line.tooltip(tip.clone());
            }
            if let Some(name) = &row.accessible_name {
                line = line.accessible_name(name.clone());
            }
            for (icon, name) in &row.trailing {
                line = line.trailing_icon(icon.clone(), name.clone());
            }
            // A list row has no corners: a badge trails the label as its glyph or its text, named by its tooltip.
            for badge in &row.badges {
                line = match &badge.kind {
                    BadgeKind::Glyph(icon) => line.trailing_icon(IconSpec::svg(icon.clone()), badge.tip.clone().unwrap_or_default()),
                    BadgeKind::Text(text) => line.trailing_named(text.clone(), badge.tip.clone().unwrap_or_else(|| text.clone())),
                    _ => line,
                };
            }
            if names {
                return line;
            }
            if let Some(size) = thumb_size {
                let draw = paint(row, icx.row.selected);
                line = line.thumb_aspect(size, row.preview.as_ref().map_or(aspect, |preview| preview.aspect), draw);
            }
            line
        });
        (out.response.clone(), map, Pass { seen: seen(out.events), grid: Vec::new() })
    };

    let row_of = |key: &K| rows.iter().position(|row| row.key == *key);
    if let Some(zone) = drop_zone {
        let target = ZoneDrop { source: response.id, rows, zone };
        if let Some((key, at)) = drag::zone_target(ui, list_id.with("drop zone"), zone, &target) {
            events.push(PresetEvent::DropAt { key, at, mods: drag::drop_modifiers(ui.ctx()) });
        }
    }
    let toggle = |flags: &mut Vec<bool>, events: &mut Vec<PresetEvent<K>>, at: usize, open: Option<bool>| {
        if ruled_heads || names {
            return;
        }
        let open = open.unwrap_or_else(|| !flags[at]);
        flags[at] = open;
        events.push(PresetEvent::Open(OpenChange::new(rows[at].key.clone(), open)));
    };
    for event in pass.grid {
        match event {
            GridEvent::GroupOpen { group, open } => {
                if let Some(&at) = grid_group_row(&shown, rows, group) {
                    toggle(&mut open_flags, &mut events, at, Some(open));
                }
            }
            GridEvent::GroupPicked { group, mods, .. } if !select_groups || (props.toggle_picked_groups && mods.is_none()) => {
                if let Some(&at) = grid_group_row(&shown, rows, group) {
                    toggle(&mut open_flags, &mut events, at, None);
                }
            }
            GridEvent::GroupMenu { group, .. } => {
                if let Some(&at) = grid_group_row(&shown, rows, group) {
                    menu_target = Some(MenuTarget::of(&rows[at]));
                }
            }
            GridEvent::GroupRenamed { group, title, .. } => {
                if let Some(&at) = grid_group_row(&shown, rows, group)
                    && source.can_rename(&rows[at].key)
                    && let Some(text) = inline_name(&rows[at].label, &title, false)
                {
                    events.push(PresetEvent::Rename { key: rows[at].key.clone(), text: text.to_owned() });
                }
            }
            _ => {}
        }
    }
    if !pass.seen.is_empty() {
        // A secondary press or release selects the row it lands on so that the row's menu acts on it, and a middle
        // press can select the row it lands on too; neither selection is a pick, and a picker would commit it.
        let frame = crate::runtime::pointer::frame(ui.ctx());
        // This run read the pointer only because it has events to place: a replay of it would hold an input that the
        // next run, with no events, does not read. It runs once more instead.
        crate::runtime::frame::note_unsettled(ui.ctx());
        let secondary = frame.buttons.intersects(craft_behavior::Buttons::SECONDARY | craft_behavior::Buttons::MIDDLE)
            || matches!(frame.release, Some(craft_behavior::PointerButton::Secondary | craft_behavior::PointerButton::Middle));
        let mods = frame.pick_mods;
        // An action row of the list is a plain row: a single press picks it, and Enter activates it. Its selection by
        // an arrow key, and the activation by the second click of a double click, are not a choice. The grid's
        // tail rows report Enter and a click as their activation.
        let list = view == PresetView::List;
        let first_press = frame.press.as_ref().is_some_and(|press| press.clicks == 1);
        let released = frame.release.is_some();
        let action = |events: &mut Vec<PresetEvent<K>>, at: usize| {
            if !events.contains(&PresetEvent::Action(at)) {
                events.push(PresetEvent::Action(at));
            }
        };
        for event in pass.seen {
            match event {
                Seen::Toggle(edit) => {
                    if matches!(edit.phase(), Some(GesturePhase::Commit) | None)
                        && let Some(toggle) = edit.value()
                        && toggle.column == MARK
                        && let Some(key) = toggle.key.preset::<K>()
                    {
                        events.push(PresetEvent::Mark { target: key.clone(), on: toggle.on });
                    }
                }
                Seen::Selection(change) => {
                    let selectable = |key: &K| row_of(key).is_some_and(|at| select_groups || !rows[at].is_group());
                    // The view's own selection stands for the host's preset until a menu's click moves it: a pick that
                    // holds no preset (a group's row) leaves it there.
                    let picks_none =
                        matches!(&change, SelectionChange::Set(keys) if !keys.iter().filter_map(BrowserKey::app).any(|key| selectable(&key)));
                    if props.view_selection && !secondary && picks_none {
                        continue;
                    }
                    if let Some(change) = app_change(change, selectable) {
                        held.apply(change.clone());
                        events.push(PresetEvent::Selection(change));
                    }
                }
                Seen::Select(key @ BrowserKey::Preset(_)) | Seen::Picked(key @ BrowserKey::Preset(_)) => {
                    if let Some(key) = key.app::<K>()
                        && !secondary
                        && !mods.shift
                        && !mods.cmd
                        && row_of(&key).is_some_and(|at| !rows[at].is_group())
                    {
                        events.push(PresetEvent::Select { key, mods });
                    }
                }
                Seen::Dropped(at, op, payload) => {
                    if let Some(at) = map.host(&at) {
                        events.push(PresetEvent::Dropped { at, op, payload, mods });
                    }
                }
                Seen::Select(BrowserKey::Action(at)) => {
                    if list && first_press && !secondary {
                        action(&mut events, at);
                    }
                }
                // The checked action row is in the shown selection, so a click on it arrives as a pick again, when
                // the press ends.
                Seen::Picked(BrowserKey::Action(at)) => {
                    if list {
                        action(&mut events, at);
                    }
                }
                Seen::Activate(key @ BrowserKey::Preset(_)) => {
                    let Some(key) = key.app::<K>() else { continue };
                    match row_of(&key) {
                        Some(at) if rows[at].is_group() => toggle(&mut open_flags, &mut events, at, None),
                        Some(_) => events.push(PresetEvent::Activate { key, mods }),
                        None => {}
                    }
                }
                Seen::Activate(BrowserKey::Action(at)) => {
                    if !(list && released) {
                        action(&mut events, at);
                    }
                }
                Seen::Select(BrowserKey::Separator) | Seen::Picked(BrowserKey::Separator) | Seen::Activate(BrowserKey::Separator) => {}
                Seen::Open(change) => {
                    if !ruled_heads && let Some(key) = change.key.app::<K>() {
                        events.push(PresetEvent::Open(OpenChange { key, open: change.open, all: change.all }));
                    }
                }
                Seen::Menu { key, clicked } => {
                    if let Some(key) = key.app::<K>() {
                        let preset = row_of(&key).is_some_and(|at| !rows[at].is_group());
                        if secondary_picks && select != SelectMode::None && clicked && preset && !mods.shift && !mods.cmd {
                            // A right-click keeps a multiple selection the row is part of; a plain click narrows it to the row.
                            if held.items.iter().any(|item| *item != key) {
                                let narrow = SelectionChange::Set(vec![key.clone()]);
                                held.apply(narrow.clone());
                                events.push(PresetEvent::Selection(narrow));
                            }
                            events.push(PresetEvent::Select { key: key.clone(), mods });
                        }
                        menu_target = row_of(&key).map(|at| MenuTarget::of(&rows[at]));
                    }
                }
                Seen::Reorder(edit) => {
                    let moved = |mv: ReorderMove<BrowserKey>| {
                        let mv = app_move(mv)?;
                        let to = full_position(rows, &map.displayed, &mv.keys, mv.to);
                        Some(ReorderMove { to, ..mv })
                    };
                    events.extend(edit.filter_map(moved).map(PresetEvent::Reorder));
                }
                // Delete and Backspace give the same event as the row menu's Delete and the footer button; an
                // open rename field takes the keys itself.
                Seen::Delete(keys) => {
                    // The keys name the lead alone when it is not selected, such as a preset the arrow keys moved to or one
                    // just toggled off, and the selected rows when the lead is selected. The view's own selection is what
                    // the user sees outlined, so Delete follows the row menu's rule: on a group it acts on that group
                    // alone; on a preset it acts on that selection when it holds the preset, else on the preset alone.
                    let lead_group = crate::contract::lead_position(ui.ctx(), list_id)
                        .and_then(|at| map.displayed.get(at))
                        .and_then(|&at| rows.get(at))
                        .filter(|row| row.is_group())
                        .map(|row| &row.key);
                    let lead_held = keys.iter().filter_map(BrowserKey::app::<K>).any(|key| held.contains(&key));
                    if props.view_selection && lead_group.is_none() && lead_held {
                        events.extend(selected_deletes(&held, rows, source, &shown_keys));
                        continue;
                    }
                    for key in keys {
                        if let Some(key) = key.app::<K>()
                            && (!props.view_selection || lead_group.is_none_or(|group| *group == key))
                            && source.can_delete(&key)
                        {
                            events.push(PresetEvent::Delete(key));
                        }
                    }
                }
                Seen::Rename(edit) => {
                    if let EditEvent::Commit { before, after: rename, .. } | EditEvent::Set { before, after: rename, .. } = &edit
                        && let Some(key) = rename.key.preset::<K>()
                        && let Some(text) = row_of(key).and_then(|at| {
                            let previous = before.same().map_or(rows[at].label.as_str(), |rename| rename.name.as_str());
                            inline_name(previous, &rename.name, props.allow_empty_inline_rename && !rows[at].is_group())
                        })
                    {
                        events.push(PresetEvent::Rename { key: key.clone(), text: text.to_owned() });
                    }
                }
            }
        }
    }

    let target = (row_menu != PresetRowMenu::Off)
        .then(|| match &menu_target {
            Some(target) => target.position(rows).map(|_| target.key.clone()),
            None => held.lead.clone().filter(|key| !row_menu_needs_row && row_of(key).is_some()),
        })
        .flatten();
    // The host's rows show only when one of them is an item: separators and headings alone draw no row to pick. A
    // host-only menu with no item and no `row_body` for its target does not open, since it would show as an empty
    // popup strip.
    let host_rows = target
        .as_ref()
        .and_then(|target| row_items.map(|items| items.items(target)))
        .filter(|entries| entries.iter().any(|entry| entry.value().is_some()))
        .unwrap_or_default();
    let target = target.filter(|_| row_menu == PresetRowMenu::Standard || !host_rows.is_empty() || row_body.is_some());
    let menu_unshown = menu_target.is_some() && target.is_none();
    if let Some(target) = target {
        let at = row_of(&target).unwrap_or_default();
        let group = rows[at].is_group();
        let deletable = source.can_delete(&target);
        let renamable = source.can_rename(&target) && (!group || view == PresetView::List);
        let movable = !group && source.can_move(&target);
        let home = rows[..at].iter().rposition(|row| row.is_group() && row.depth < rows[at].depth);
        let destinations: Vec<usize> = (0..rows.len()).filter(|&to| rows[to].is_group() && Some(to) != home).collect();
        let standard = row_menu == PresetRowMenu::Standard;
        let mut ran: Vec<PresetEvent<K>> = Vec::new();
        let menu = Menu::context(words.menu.clone(), &response).show(ui, |ui, _| {
            let (rename, delete) = if group {
                (PresetItemCommands::RenameGroup, PresetItemCommands::DeleteGroup)
            } else {
                (PresetItemCommands::Rename, PresetItemCommands::Delete)
            };
            if standard && MenuItem::command(rename).enabled(renamable).show(ui).ran {
                request_rename(ui.ctx(), list_id, &BrowserKey::of(target.clone()));
            }
            if standard && movable && !destinations.is_empty() {
                let _ = Menu::submenu_row(ui, words.move_to.clone(), |ui, _| {
                    for &to in &destinations {
                        if MenuItem::new(Label::from(rows[to].label.clone())).show(ui).ran {
                            ran.push(PresetEvent::MoveTo { key: target.clone(), group: rows[to].key.clone() });
                        }
                    }
                });
            }
            if standard && MenuItem::command(delete).enabled(deletable).show(ui).ran {
                // Delete Group names its group alone, whatever else is selected with it.
                if props.view_selection && !group && held.contains(&target) {
                    ran.extend(selected_deletes(&held, rows, source, &shown_keys));
                } else {
                    ran.push(PresetEvent::Delete(target.clone()));
                }
            }
            if standard && (!host_rows.is_empty() || row_body.is_some()) {
                Divider::horizontal().show(ui);
            }
            for entry in &host_rows {
                if entry.is_separator() {
                    Divider::horizontal().show(ui);
                } else if entry.is_heading() {
                    MenuItem::heading(entry.label().clone()).show(ui);
                } else if let Some(value) = entry.value() {
                    let mut row = MenuItem::new(entry.label().clone()).enabled(entry.is_enabled()).entry_checked(entry.is_checked());
                    if let Some(reason) = entry.why_disabled() {
                        row = row.tooltip(TooltipSpec::new(reason.clone()).disabled_text(reason.clone()));
                    }
                    if row.show(ui).ran {
                        ran.push(PresetEvent::Menu { target: target.clone(), command: value.clone() });
                    }
                }
            }
            if let Some(body) = row_body {
                body(ui, &target);
            }
        });
        if menu.output.closed.is_some() {
            menu_target = None;
        }
        events.extend(ran);
    }
    props.sent.send(ListRun { events, menu_target, menu_unshown, shown_keys });
}

/// A Delete for each preset of `held` that is among the `shown` keys and that `source` lets go, in the order of `rows`.
/// A selected preset in a closed group is not shown and stays out, as it does from the collection's own Delete.
fn selected_deletes<K: Clone + Eq + Hash + Send + Sync + 'static>(
    held: &Selection<K>,
    rows: &[PresetRow<K>],
    source: &PresetSource<'_, K>,
    shown: &[K],
) -> Vec<PresetEvent<K>> {
    rows.iter()
        .filter(|row| held.contains(&row.key) && shown.contains(&row.key) && source.can_delete(&row.key))
        .map(|row| PresetEvent::Delete(row.key.clone()))
        .collect()
}

/// The row of the header `group` of the grid's plan over the shown rows.
fn grid_group_row<'s, K>(shown: &'s [usize], rows: &[PresetRow<K>], group: usize) -> Option<&'s usize> {
    shown.iter().filter(|&&at| rows[at].is_group()).nth(group)
}

/// The id of the browser's list, derived from the browser's id.
fn rows_id(scope: Id) -> Id {
    scope.with("browser-rows")
}

/// How much taller the presets' view of the browser `browser` (its `browser_id`, or the `scope_id` of the `Ui` it is
/// shown in) was in its last pass than the row it keeps in view (the one being renamed, else the lead), negative by
/// as much as it fell short (`contract::lead_slack`). `None` before the presets scrolled in a view of their own.
pub(crate) fn presets_slack(ctx: &egui::Context, browser: Id) -> Option<f32> {
    crate::contract::lead_slack(ctx, rows_id(browser))
}

/// Whether a rename asked of the browser `browser` (`PresetBrowser::request_rename`) waits for its presets to take it:
/// presets left no room show nothing and take none.
pub(crate) fn presets_rename_pending(ctx: &egui::Context, browser: Id) -> bool {
    crate::contract::rename_pending::<BrowserKey>(ctx, rows_id(browser))
}

/// Preserve the normal trimmed-name policy while allowing only an explicitly opted-in, exactly empty edit.
fn inline_name<'a>(previous: &str, typed: &'a str, allow_empty: bool) -> Option<&'a str> {
    let text = typed.trim();
    (previous != text && (!text.is_empty() || (allow_empty && typed.is_empty()))).then_some(text)
}
