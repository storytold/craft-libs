//! `MediaBin` over the app's `BinModel`: breadcrumb, search, count, the List, Icon and Freeform
//! views, the footer.
//!
//! ```ignore
//! let out = MediaBin::new("project", Bind::bound(&mut state.bin), &project)   // project: impl BinModel<ItemId>
//!     .selection(Bind::bound(&mut state.selection))
//!     .thumbnails(&thumbs, &project_thumbs)
//!     .columns(columns())
//!     .footer_actions([FooterAction::new(IconId::new("plus"), "New Item").accepts_drops::<ListDrag<ItemId>>(|drag| !drag.keys.is_empty())])
//!     .show(ui);
//! for event in out.events {
//!     match event {
//!         BinEvent::Activate(id) => open_source(id),
//!         BinEvent::Rename { key, text } => cmd("project.rename", key, text),
//!         BinEvent::FooterDrop { action: 0, keys } => cmd("project.newSequence", keys),
//!         _ => {}
//!     }
//! }
//! ```

mod footer;
mod free_view;
mod icon;
mod list;
mod search;
#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::cell::RefCell;
use std::hash::Hash;
use std::num::NonZeroU8;
use std::sync::Arc;

use craft_behavior::{ColumnKey, EditEvent, IconId, Mixed, Selection, SelectionChange};
use craft_theme::{Srgba, TypeRole};
use craft_ui::bars::{Bar, BarKind, BreadcrumbBar};
use craft_ui::buttons::IconButton;
use craft_ui::contract::{
    Bind, BodyCx, ColumnEvent, ColumnSort, ColumnSpec, CommandSet, Commands as _, ContextMenuRequest, DragPayload, DragSelection, Entry, Gap,
    ListDrag, NoValue, OpenChange, Outcome, Pad, PadEdges, Pattern, Props as _, ReorderMove, RowAlign, Show as _, ShowContainer as _, Sizing,
    clicked,
};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{OpenSet, ThumbSize};
use craft_ui::primitives::textures::{TextureKey, ThumbSource, Thumbnails};
use craft_ui::runtime::commands::CommandRef;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::{DropAction, FooterAction};
use craft_ui::style::SurfaceKind;
use craft_ui::text::TextField;
use craft_ui::tile_grid::{TileBadge, TileStatus, TileZoom, ZoomStep};
use egui::{Id, Pos2, Response, Ui, Vec2};

use super::freebin::{FreeBinMove, FreePlacement, FreeformCard};

fn key(prefix: Option<&str>, part: &str) -> Option<Arc<str>> {
    prefix.map(|prefix| craft_ui::runtime::access::part_key(prefix, part))
}

/// The zoom of a bin's folder glyph on its tile, a factor on the tile's face size times the view's zoom: the folder
/// fills most of its picture at every zoom, as a media bin's folders do, so a bin reads apart from a clip's picture.
/// A host that draws folder tiles of its own (a file browser beside the bin) gives them the same.
pub const FOLDER_ZOOM: f32 = 2.0;

/// The default zoom: the card thumbnail.
const ZOOM_DEFAULT: f64 = 1.0;

/// The zoom range the footer slider spans, as multiples of the card thumbnail side, and the step of a zoom key.
const ZOOM_MIN: f64 = 0.5;
const ZOOM_MAX: f64 = 4.0;
const ZOOM_STEP: f64 = 0.25;

/// How tightly a [`MediaBin`] sets its header and footer round its view, app-wide. An app sets it once at its root
/// (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum MediaBinChrome {
    /// The header a tool bar padded on every edge, the view and the footer the body's gap apart.
    #[default]
    Standard,
    /// FilmCraft's: the header's rows a tight pad under the panel's top and over the view, and the footer against the
    /// view, so the view keeps the rows a video editor's Project panel showed.
    Tight,
}

/// The header's rows: the title, then the search.
const TWO_ROWS: NonZeroU8 = NonZeroU8::MIN.saturating_add(1);

/// Bins nested deeper than this are not followed, so a model that contains itself ends.
const MAX_DEPTH: usize = 64;

pub use list::sorted_entries;
pub use search::name_matches;

/// One child of a bin: a sub-bin or an item.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BinEntry<K> {
    /// A bin.
    Bin(K),
    /// An item.
    Item(K),
}

/// What an item or bin shows.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct BinItem {
    /// Its name.
    pub name: String,
    /// The item's kind glyph (video, audio, sequence); bins show it, or a folder when absent.
    pub icon: Option<IconId>,
    /// The label chip's colour (the app's).
    pub label_color: Option<Srgba>,
    /// The colour of a bin's folder glyph in the Icon and Freeform views, as data (the app's); the face ink when
    /// `None`.
    pub hue: Option<Srgba>,
    /// Corner badges in the Icon view; in the List view they follow the name, a glyph as an icon.
    pub badges: Vec<TileBadge>,
    /// Corner badges only the Icon and Freeform views show, after `badges`: marks a List row already shows another
    /// way (a clip's kinds, which its row icon shows).
    pub tile_badges: Vec<TileBadge>,
    /// Offline or unreadable: the name in the failure colour with the glyph and text (never colour
    /// alone).
    pub status: TileStatus,
    /// The duration text at the end of an Icon card's caption.
    pub duration: Option<String>,
    /// In and Out as fractions of the thumbnail's width.
    pub range: Option<(f32, f32)>,
    /// The tooltip of the status mark and of the tile: the status words alone when `None`.
    pub status_tip: Option<Label>,
    /// The app's name for `label_color`: the colour-label chip's name in the List view and the tile's label name.
    /// Hosts setting the colour also set this name for screen readers.
    pub label_name: Option<Label>,
}

/// The app's project, read only. Every call is cheap: the bin reads it for the rows it builds.
pub trait BinModel<K> {
    /// The bins and items in `parent` (`None`: the root), unsorted: the bin sorts by the sort in
    /// force, bins before items; "User Order" is this order.
    fn children(&self, parent: Option<&K>, out: &mut Vec<BinEntry<K>>);
    /// Fills `item` for `key`.
    fn item(&self, key: &K, item: &mut BinItem);
    /// The text of `key`'s List-view `column` (any column but the name).
    fn cell(&self, key: &K, column: &ColumnKey) -> String;
    /// The colour mark of `key`'s List-view `column`, beside its text; none by default.
    fn cell_swatch(&self, key: &K, column: &ColumnKey) -> Option<Srgba> {
        let _ = (key, column);
        None
    }
    /// Whether `key` is a bin.
    fn is_bin(&self, key: &K) -> bool;
    /// The bin holding `key`; `None` at the root.
    fn parent(&self, key: &K) -> Option<K>;
    /// Items in `bin`, sub-bins included (the count line and folded bins).
    fn count(&self, bin: &K) -> usize;
    /// The number `key` sorts by under `column`, for a column whose text does not sort in its value's order (a size
    /// written `900 bytes` or `12.0 KB`, a rate, a count): in an ascending sort, items with a number come first, in
    /// ascending order of it, then those without, which sort by their text. A descending sort reverses that whole
    /// order, so the items without a number come first. `None`, the default, sorts by [`cell`](BinModel::cell)'s text.
    fn sort_value(&self, key: &K, column: &ColumnKey) -> Option<f64> {
        let _ = (key, column);
        None
    }
}

/// The bin's view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum BinView {
    /// A table.
    #[default]
    List,
    /// Cards in a grid, 16:9.
    Icon,
    /// Cards placed by the user.
    Freeform,
}

/// How the user asked to open a bin, from the double click's modifiers: plain in place, Shift or
/// Alt in a new tab, Cmd/Ctrl in a new window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OpenHow {
    /// In this panel.
    InPlace,
    /// In a new tab (the host's).
    NewTab,
    /// In a floating window (the host's).
    NewWindow,
}

/// The bin's saved look: a `craft_host::Section` the host stores per bin panel.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
#[serde(default)]
pub struct BinSettings {
    /// The view.
    pub view: BinView,
    /// The card size in the Icon and Freeform views as a multiple of the card thumbnail side.
    pub zoom: f64,
    /// List-view thumbnails.
    pub thumbnails: ThumbSize,
    /// The List view's sort; `None` is User Order.
    pub sort: Option<ColumnSort>,
    /// The Icon view's sort (Sort Icons); `None` is User Order.
    pub icon_sort: Option<ColumnSort>,
    /// The widths the user dragged the List view's columns to.
    pub widths: Vec<(ColumnKey, f32)>,
}

impl Default for BinSettings {
    fn default() -> Self {
        Self { view: BinView::List, zoom: ZOOM_DEFAULT, thumbnails: ThumbSize::None, sort: None, icon_sort: None, widths: Vec::new() }
    }
}

impl craft_host::Section for BinSettings {
    const KEY: &'static str = "media_bin";
}

/// The bin's state between passes, kept by the host (one per panel or tab): what is shown, the
/// search, the open bins and the settings.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct BinState<K: Eq + Hash> {
    /// The bin shown; `None` is the root.
    pub shown: Option<K>,
    /// The search text.
    pub search: String,
    /// The List view's open bins.
    pub expanded: OpenSet<K>,
    /// The saved look.
    pub settings: BinSettings,
}

impl<K: Eq + Hash + Clone> Default for BinState<K> {
    fn default() -> Self {
        Self { shown: None, search: String::new(), expanded: OpenSet::new(), settings: BinSettings::default() }
    }
}

impl<K: Clone + Eq + Hash> BinState<K> {
    /// Applies the view-state events (`Navigate`, `Search`, `View`, `Zoom`, `Column`, `IconSort`, and
    /// the List view's opens and closes) to the state; document events are left to the host. The bin
    /// applies its own events to the state it is bound to, so a host calls this only for events it
    /// produces itself.
    pub fn apply(&mut self, event: &BinEvent<K>) {
        match event {
            BinEvent::Navigate(to) => {
                self.shown.clone_from(to);
                self.search.clear();
            }
            BinEvent::OpenBin { key, how: OpenHow::InPlace } => {
                self.shown = Some(key.clone());
                self.search.clear();
            }
            BinEvent::Search(text) => self.search.clone_from(text),
            BinEvent::View(view) => self.settings.view = *view,
            BinEvent::Zoom(zoom) => {
                zoom.apply(&mut self.settings.zoom);
            }
            BinEvent::Open(change) => self.expanded.set(&change.key, change.open),
            BinEvent::Column(ColumnEvent::Sort { key, descending, .. }) => self.settings.sort = Some(ColumnSort::new(key.clone(), *descending)),
            BinEvent::Column(ColumnEvent::Resized { key, width, .. }) => match self.settings.widths.iter_mut().find(|(held, _)| held == key) {
                Some((_, held)) => *held = *width,
                None => self.settings.widths.push((key.clone(), *width)),
            },
            BinEvent::IconSort(sort) => self.settings.icon_sort.clone_from(sort),
            _ => {}
        }
    }
}

/// What the bin reported, in order; each pass's events are handled in that pass.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum BinEvent<K> {
    /// The selection changed; already applied.
    Selection(SelectionChange<K>),
    /// Enter or a double click on an item.
    Activate(K),
    /// Enter or a double click on a bin, with how.
    #[non_exhaustive]
    OpenBin {
        /// The bin that was opened.
        key: K,
        /// How it was opened.
        how: OpenHow,
    },
    /// The breadcrumb, Up or a search result moved the shown bin.
    Navigate(Option<K>),
    /// A List-view bin opened or closed. With Alt the bin reports one change per bin under the shown
    /// bin, each with `all` false, so [`BinState::apply`] needs no model.
    Open(OpenChange<K>),
    /// A rename committed with non-empty text other than the name; one undo step.
    #[non_exhaustive]
    Rename {
        /// The renamed item.
        key: K,
        /// The new name.
        text: String,
    },
    /// Items dropped into a bin (`None`: the shown bin).
    #[non_exhaustive]
    Drop {
        /// The dropped items.
        items: Vec<K>,
        /// The target bin; `None` is the shown bin.
        into: Option<K>,
    },
    /// Files and folders dropped from the OS onto a bin, in a view built with [`MediaBin::takes_files`]. A drop
    /// anywhere else is left to the host's window.
    #[non_exhaustive]
    FileDrop {
        /// The dropped files that have a path.
        paths: Vec<std::path::PathBuf>,
        /// The bin they were dropped on.
        into: K,
    },
    /// A reorder in a bin shown in User Order. `to` counts the rows shown, open bins' children included.
    Reorder(EditEvent<ReorderMove<K>>),
    /// Delete or Backspace.
    Remove(Vec<K>),
    /// A drag of the selection is under way.
    Drag(ListDrag<K>),
    /// Hover scrub over an item's picture.
    #[non_exhaustive]
    Scrub {
        /// The scrubbed item.
        key: K,
        /// Pointer position across the picture from the reading start, 0.0 to 1.0.
        fraction: f32,
    },
    /// A secondary click on the empty area of the shown view, at the pointer.
    BackgroundMenu(Pos2),
    /// A double click or Enter on the empty area of the shown view.
    BackgroundActivate,
    /// The search text changed.
    Search(String),
    /// A view button.
    View(BinView),
    /// The zoom slider or keys: the new zoom.
    Zoom(EditEvent<f64>),
    /// The List view's header: sort or column width.
    Column(ColumnEvent),
    /// The Sort Icons menu: the sort, `None` for User Order.
    IconSort(Option<ColumnSort>),
    /// A click on a host footer action, by its place among the host's actions: the end actions
    /// (`MediaBin::footer_end_actions`) first, then the footer actions (`MediaBin::footer_actions`).
    #[non_exhaustive]
    Footer {
        /// The action's index.
        action: usize,
    },
    /// A drop on a host footer action that accepts drops.
    #[non_exhaustive]
    FooterDrop {
        /// The action's index.
        action: usize,
        /// The dragged items.
        keys: Vec<K>,
    },
    /// The footer's New Bin.
    NewBin,
    /// A Freeform drag committed: the cards' new positions.
    #[non_exhaustive]
    FreeformMoved {
        /// The cards that moved.
        keys: Vec<K>,
        /// The new position of each card, in the same order as `keys`.
        to: Vec<Vec2>,
    },
    /// A context menu on an item or a bin.
    ContextMenu(ContextMenuRequest<K>),
}

/// What [`MediaBin::show`] returns.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the bin's events"]
pub struct BinOutput<K> {
    /// The panel's body.
    pub response: Response,
    /// What happened this pass, in order.
    pub events: Vec<BinEvent<K>>,
    /// The context menu the bin asked for: in the pass of its request ([`BinEvent::ContextMenu`] or
    /// [`BinEvent::BackgroundMenu`]) and in every pass while a `Menu::context` hung from its opener stays open. The
    /// host hangs its menu from [`BinMenu::opener`] and its rows read what they act on from [`BinMenu::on`]. `None`
    /// once that menu closes, and once the item is no longer shown.
    pub menu: Option<BinMenu<K>>,
    /// The responses of the host's footer actions, by their place among them as [`BinEvent::Footer`] counts it (the
    /// end actions first), every pass the footer shows: a host opens a menu from one with `Menu::opened_by`.
    pub footer: Vec<Response>,
}

/// A context menu the bin asked for ([`BinOutput::menu`]).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct BinMenu<K> {
    /// What the menu is on.
    pub on: BinMenuOn<K>,
    /// The response the host hangs `Menu::context` from: the shown view's.
    pub opener: Response,
}

/// What a bin's context menu is on.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum BinMenuOn<K> {
    /// An item or a bin, with the request the view made.
    Item(ContextMenuRequest<K>),
    /// The empty area of the shown view, at the pointer of the secondary click.
    Background(Pos2),
}

impl<K> Outcome for BinOutput<K> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

craft_ui::words! {
    /// The bin's words, English by default.
    pub struct BinWords {
        name: "mediaBin.name" = "Name";
        search: "mediaBin.search" = "Search";
        views: "mediaBin.views" = "View";
        up: "mediaBin.up" = "Up One Level";
        root: "mediaBin.root" = "Project";
        path: "mediaBin.path" = "Bin path";
        /// `{selected}` of `{total}`.
        selected_of: template "mediaBin.selectedOf" = "{selected} of {total} items selected";
        items: count "mediaBin.items" = "{n} item" | "{n} items";
        list_view: "mediaBin.listView" = "List View";
        icon_view: "mediaBin.iconView" = "Icon View";
        freeform_view: "mediaBin.freeformView" = "Freeform View";
        new_bin: "mediaBin.new" = "New Bin";
        sort_icons: "mediaBin.sortIcons" = "Sort Icons";
        user_order: "mediaBin.userOrder" = "User Order";
        descending: "mediaBin.descending" = "Descending";
        no_matches: "mediaBin.noMatches" = "No items match the search";
        empty: "mediaBin.empty" = "This bin is empty";
        thumb_size: "mediaBin.thumbSize" = "Thumbnail Size";
    }
}

/// The zoom and stacking keys of the bin: the keyboard path of the footer slider and of the order in User
/// Order. A key reaches the bin that holds key focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "mediaBin", scope = "mediaBin")]
#[non_exhaustive]
pub enum MediaBinCommand {
    /// Bigger cards.
    #[command(label = "Zoom In", default = "Cmd+=")]
    ZoomIn,
    /// Smaller cards.
    #[command(label = "Zoom Out", default = "Cmd+-")]
    ZoomOut,
    /// Back to the default card size.
    #[command(label = "Reset Zoom", default = "Cmd+0")]
    ZoomReset,
    /// Move the selection one place later in User Order.
    #[command(label = "Bring Forward", default = "Cmd+]")]
    BringForward,
    /// Move the selection one place earlier in User Order.
    #[command(label = "Send Backward", default = "Cmd+[")]
    SendBackward,
}

/// A host slot drawn inside the widget.
type Slot<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

/// The thumbnails a widget draws with: the cache and the app's source, keyed by the widget's key.
type ThumbPair<'a, K> = (&'a Thumbnails<K>, &'a dyn ThumbSource<K>);

/// What a view reads and edits in one pass.
pub(super) struct ViewIn<'a, K: TextureKey, M: ?Sized> {
    pub id: Id,
    pub model: &'a M,
    pub state: &'a BinState<K>,
    pub selection: Bind<'a, Selection<K>>,
    /// The selection as it stood at the start of the pass.
    pub held: &'a Selection<K>,
    pub thumbnails: Option<ThumbPair<'a, K>>,
    pub columns: &'a [ColumnSpec],
    pub words: &'a BinWords,
    pub collator: &'a craft_i18n::Collator,
    pub rename: Option<K>,
    pub hover_scrub: bool,
    pub scrub: Option<(K, f32)>,
    /// The step of the stacking keys pressed this pass: `true` moves later.
    pub stack: Option<bool>,
    /// The Freeform view's drag in progress, as its last pass reported it.
    pub moving: Option<FreeBinMove<K>>,
    pub open_how: Option<&'a dyn Fn(craft_keymap::Mods) -> OpenHow>,
    pub payload: Option<DragPayload>,
    pub header_commands: &'a [CommandRef],
    pub list_thumb_zoom: bool,
    pub takes_files: bool,
    pub grid: Option<f32>,
    /// The Freeform view's picture side at zoom 1, one size for the whole bin.
    pub card_size: Option<f32>,
    pub placement: FreePlacement,
    /// Whether a Freeform card drag selects an unselected card.
    pub drag_selection: DragSelection,
    pub prefix: Option<&'a str>,
    pub item_key: Option<&'a dyn Fn(&K) -> String>,
    pub reveal: Option<K>,
}

/// What a view reported.
pub(super) struct ViewOut<K> {
    pub response: Response,
    pub events: Vec<BinEvent<K>>,
    /// The Freeform view's drag in progress, handed back next pass.
    pub moving: Option<FreeBinMove<K>>,
    /// The item whose context menu is open, as the view's collection holds it (`CollectionResponse::menu`).
    pub menu: Option<ContextMenuRequest<K>>,
}

/// What the bin keeps in its container's memory between passes.
#[derive(Clone)]
struct BinMemory<K: Eq + Hash> {
    before: BinState<K>,
    local: BinState<K>,
    selection: Selection<K>,
    scrub: Option<(K, f32)>,
    moving: Option<FreeBinMove<K>>,
    /// Where the background menu was asked for, while a menu hung from the view's response stays open.
    background_menu: Option<Pos2>,
}

impl<K: Eq + Hash + Clone> Default for BinMemory<K> {
    fn default() -> Self {
        BinMemory {
            before: BinState::default(),
            local: BinState::default(),
            selection: Selection::default(),
            scrub: None,
            moving: None,
            background_menu: None,
        }
    }
}

/// The bin's menu this pass, and the background request to hold: a background request of this pass, else the item
/// the view's collection holds a menu for, else the background request held while a menu hung from `opener` stays
/// open.
fn bin_menu<K>(
    item: Option<ContextMenuRequest<K>>,
    asked: Option<Pos2>,
    held: Option<Pos2>,
    opener: &Response,
) -> (Option<BinMenu<K>>, Option<Pos2>) {
    let menu = |on| Some(BinMenu { on, opener: opener.clone() });
    match (asked, item) {
        (Some(at), _) => (menu(BinMenuOn::Background(at)), Some(at)),
        (None, Some(request)) => (menu(BinMenuOn::Item(request)), None),
        (None, None) => match held.filter(|_| craft_ui::contract::overlay::opened_from(&opener.ctx, opener.id)) {
            Some(at) => (menu(BinMenuOn::Background(at)), Some(at)),
            None => (None, None),
        },
    }
}

type ItemKeyFn<'a, K> = Box<dyn Fn(&K) -> String + 'a>;

/// The project or media panel.
///
/// - **Header.** Two rows of one tool `Bar`: an Up `IconButton` and a `BreadcrumbBar` of the shown bin's
///   ancestors (`BinModel::parent`, the root named [`BinWords::root`]); then a search field that fills the row before
///   the item count ([`BinWords::items`], or [`BinWords::selected_of`] with a selection). Then the host's `.header(..)`
///   slot.
/// - **Search.** Typing filters live by [`name_matches`]; a non-empty search lists matches from every
///   sub-bin, flat; Esc clears, a second Esc leaves the field.
/// - **List view** (`list.rs`): a tree `Table`, bins before items, every bin a group so an empty bin has
///   its disclosure triangle, open bins' children under them; header sort is the table's.
/// - **Icon view** (`icon.rs`): a `TileGrid` of 16:9 tiles, bins as folder tiles before the items, hover
///   scrub, In and Out bars; a drag from the space between tiles selects with a marquee.
/// - **Freeform view** (`free_view.rs`): a `FreeBin` of the host's [`FreeformCard`] positions.
/// - **Drag and drop.** Rows and cards drag the selection (`Drag`); a bin takes a drag from another list
///   (`Drop { into: Some(bin) }`), the view background takes drops into the shown bin (`into: None`). A
///   drop reports nothing for items already in the target bin, and none into a bin that is, or lies
///   inside, one of the dragged items. In User Order a drag of the List view's own rows reorders them,
///   and a drag onto a bin row's middle moves them into the bin.
/// - **Keys.** [`MediaBinCommand`] holds the zoom and stacking keys; Enter or a double click opens a bin
///   or activates an item; F2 renames; Delete and Backspace remove.
/// - **Footer** (`footer.rs`): the view switch, the zoom slider, Sort Icons (Icon and Freeform), the
///   host's actions, New Bin, the host's end actions.
#[must_use = "show the bin with `show`"]
#[derive(Pattern)]
#[pattern(probe(MediaBin<'static, u32, dyn BinModel<u32>>))]
pub struct MediaBin<'a, K: TextureKey, M: ?Sized> {
    label: Label,
    state: Bind<'a, BinState<K>>,
    model: &'a M,
    selection: Option<Bind<'a, Selection<K>>>,
    thumbnails: Option<ThumbPair<'a, K>>,
    columns: Vec<ColumnSpec>,
    sort_columns: Option<Vec<ColumnSpec>>,
    hover_scrub: bool,
    header: Option<Slot<'a>>,
    actions: Vec<FooterAction>,
    end_actions: Vec<FooterAction>,
    freeform: &'a [FreeformCard<K>],
    snap: Option<f32>,
    zoom_range: (f64, f64),
    rename: Option<K>,
    root_label: Option<Label>,
    search_actions: Vec<(IconId, CommandRef)>,
    open_how: Option<Box<dyn Fn(craft_keymap::Mods) -> OpenHow + 'a>>,
    payload: Option<DragPayload>,
    header_commands: Vec<CommandRef>,
    list_thumb_zoom: bool,
    takes_files: bool,
    grid: Option<f32>,
    card_size: Option<f32>,
    placement: FreePlacement,
    drag_selection: DragSelection,
    prefix: Option<Arc<str>>,
    item_key: Option<ItemKeyFn<'a, K>>,
    reveal: Option<K>,
}

impl<'a, K, M> MediaBin<'a, K, M>
where
    K: TextureKey,
    M: BinModel<K> + ?Sized,
{
    /// A bin panel named `label` over `model`, its view state in `state`.
    pub fn new(label: impl Into<Label>, state: Bind<'a, BinState<K>>, model: &'a M) -> Self {
        Self {
            label: label.into(),
            state,
            model,
            selection: None,
            thumbnails: None,
            columns: Vec::new(),
            sort_columns: None,
            hover_scrub: false,
            header: None,
            actions: Vec::new(),
            end_actions: Vec::new(),
            freeform: &[],
            snap: None,
            zoom_range: (ZOOM_MIN, ZOOM_MAX),
            rename: None,
            root_label: None,
            search_actions: Vec::new(),
            open_how: None,
            payload: None,
            header_commands: Vec::new(),
            list_thumb_zoom: false,
            takes_files: false,
            grid: None,
            card_size: None,
            placement: FreePlacement::View,
            drag_selection: DragSelection::ByLayout,
            prefix: None,
            item_key: None,
            reveal: None,
        }
    }

    /// The selection the bin applies changes to; without one the bin keeps its own.
    pub fn selection(mut self, selection: Bind<'a, Selection<K>>) -> Self {
        self.selection = Some(selection);
        self
    }

    /// Thumbnails keyed by the item key.
    pub fn thumbnails(mut self, thumbnails: &'a Thumbnails<K>, source: &'a dyn ThumbSource<K>) -> Self {
        self.thumbnails = Some((thumbnails, source));
        self
    }

    /// The List view's columns; the first is the name column (key `name`).
    pub fn columns(mut self, columns: Vec<ColumnSpec>) -> Self {
        self.columns = columns;
        self
    }

    /// The columns the footer's Sort Icons menu sorts the Icon and Freeform views by, in its order after User Order;
    /// without them the List view's columns.
    pub fn sort_columns(mut self, columns: Vec<ColumnSpec>) -> Self {
        self.sort_columns = Some(columns);
        self
    }

    /// Hover scrub in the Icon view.
    pub fn hover_scrub(mut self, on: bool) -> Self {
        self.hover_scrub = on;
        self
    }

    /// The host's area above the content (a preview).
    pub fn header(mut self, header: impl FnMut(&mut Ui) + 'a) -> Self {
        self.header = Some(Box::new(header));
        self
    }

    /// The host's footer buttons, placed from the end edge as `FooterBar::actions` places them, after New Bin: the
    /// first given sits next to New Bin. An action that takes drops reports
    /// `FooterDrop` with the dragged keys when it was built with `accepts_drops::<ListDrag<K>>`.
    /// Hosts key their actions as `button.<id>`.
    pub fn footer_actions(mut self, actions: impl IntoIterator<Item = FooterAction>) -> Self {
        self.actions = actions.into_iter().collect();
        self
    }

    /// The host's footer buttons between New Bin and the end edge, placed from the end edge as `FooterBar::actions`
    /// places them: the first given sits at the end edge and New Bin follows the last. Without them New Bin sits at the
    /// end edge. They report events and responses as the footer actions do, counted before them.
    pub fn footer_end_actions(mut self, actions: impl IntoIterator<Item = FooterAction>) -> Self {
        self.end_actions = actions.into_iter().collect();
        self
    }

    /// The Freeform view's card positions.
    pub fn freeform(mut self, cards: &'a [FreeformCard<K>]) -> Self {
        self.freeform = cards;
        self
    }

    /// Freeform snapping to a grid of `step` points.
    pub fn snap(mut self, step: Option<f32>) -> Self {
        self.snap = step;
        self
    }

    /// The zoom slider's range as multiples of the card thumbnail side.
    pub fn zoom_range(mut self, min: f64, max: f64) -> Self {
        self.zoom_range = (min, max);
        self
    }

    /// Opens the in-place rename of `key` in this pass, as F2 would. Call it in the pass that handles the
    /// host's Rename command; ignored when `key` is not shown.
    pub fn start_rename(mut self, key: K) -> Self {
        self.rename = Some(key);
        self
    }

    /// The breadcrumb's root crumb; without it the words' root.
    pub fn root_label(mut self, label: impl Into<Label>) -> Self {
        self.root_label = Some(label.into());
        self
    }

    /// One icon button per action after the search field, before the count: name, enabled state and chord come from
    /// the command.
    pub fn search_actions(mut self, actions: impl IntoIterator<Item = (IconId, CommandRef)>) -> Self {
        self.search_actions = actions.into_iter().collect();
        self
    }

    /// How Enter or a double click on a bin opens it, from the modifiers held. Without a rule: Cmd/Ctrl a new window,
    /// Shift or Alt a new tab, else in place.
    pub fn open_how(mut self, rule: impl Fn(craft_keymap::Mods) -> OpenHow + 'a) -> Self {
        self.open_how = Some(Box::new(rule));
        self
    }

    /// Starts a row drag with the payload `map` makes of the bin's own drag, beside the `ListDrag` the bin's drops take.
    pub fn drag_payload<P: Send + Sync + 'static>(mut self, map: impl Fn(&ListDrag<K>) -> Option<P> + Send + Sync + 'static) -> Self {
        self.payload = Some(DragPayload::new(map));
        self
    }

    /// Commands the List view's header menu lists.
    pub fn header_commands(mut self, commands: Vec<CommandRef>) -> Self {
        self.header_commands = commands;
        self
    }

    /// Bins take files and folders dropped on them from the OS, reported as [`BinEvent::FileDrop`]. A closed bin
    /// held under them stays closed: a slow drag opens nothing on its way.
    pub fn takes_files(mut self, on: bool) -> Self {
        self.takes_files = on;
        self
    }

    /// Whether the List view's thumbnails follow the zoom, and the footer zoom slider is enabled in that view.
    pub fn list_thumb_zoom(mut self, on: bool) -> Self {
        self.list_thumb_zoom = on;
        self
    }

    /// The Freeform view's grid lines every `step` points.
    pub fn freeform_grid(mut self, step: Option<f32>) -> Self {
        self.grid = step;
        self
    }

    /// The Freeform view's card size: every card's picture side at zoom 1, in points, as the host's setting has it;
    /// without it the card thumbnail.
    pub fn freeform_card_size(mut self, side: Option<f32>) -> Self {
        self.card_size = side;
        self
    }

    /// The units of the Freeform view's card positions.
    pub fn freeform_placement(mut self, placement: FreePlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Whether a drag of an unselected Freeform card selects it. By default it does, as a click would; under
    /// `DragSelection::Preserve` the selection stays as it was and the drag moves that card alone.
    pub fn freeform_drag_selection(mut self, selection: DragSelection) -> Self {
        self.drag_selection = selection;
        self
    }

    /// The prefix of every automation key the bin and its parts carry; without one no keys.
    pub fn automation_prefix(mut self, prefix: impl Into<Arc<str>>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    /// The tail of an item's or bin's automation key after the [prefix](Self::automation_prefix): the host names the
    /// whole tail (`item.<id>`, `bin.<id>`, or a kind of its own such as `searchBin.<id>`).
    pub fn item_key(mut self, key: impl Fn(&K) -> String + 'a) -> Self {
        self.item_key = Some(Box::new(key));
        self
    }

    /// Scrolls the item of `key` into view once, in whichever view shows.
    pub fn reveal(mut self, key: Option<K>) -> Self {
        self.reveal = key;
        self
    }
}

/// The ancestors of the shown bin as crumbs, the root first.
fn crumbs_of<K, M>(model: &M, shown: Option<&K>, root: &Label) -> Vec<Entry<Option<K>>>
where
    K: TextureKey,
    M: BinModel<K> + ?Sized,
{
    let mut chain: Vec<Option<K>> = vec![shown.cloned()];
    while let Some(parent) = chain.last().cloned().flatten().map(|key| model.parent(&key)) {
        if chain.len() > MAX_DEPTH {
            break;
        }
        chain.push(parent);
    }
    chain
        .into_iter()
        .rev()
        .map(|key| {
            let label = match &key {
                Some(key) => {
                    let mut item = BinItem::default();
                    model.item(key, &mut item);
                    Label::from(item.name)
                }
                None => root.clone(),
            };
            Entry::new(key, label)
        })
        .collect()
}

/// The number the count line gives: the matches of a search, else the items in the shown bin.
fn total_of<K: Clone, M: BinModel<K> + ?Sized>(model: &M, shown: Option<&K>, matches: Option<&[K]>) -> usize {
    match (shown, matches) {
        (_, Some(found)) => found.len(),
        (Some(bin), None) => model.count(bin),
        (None, None) => {
            let mut children = Vec::new();
            model.children(None, &mut children);
            children
                .iter()
                .map(|entry| match entry {
                    BinEntry::Bin(key) => model.count(key),
                    BinEntry::Item(_) => 1,
                })
                .sum()
        }
    }
}

impl<K, M> MediaBin<'_, K, M>
where
    K: TextureKey,
    M: BinModel<K> + ?Sized,
{
    /// Shows the panel across the available room and reports what happened.
    pub fn show(self, ui: &mut Ui) -> BinOutput<K> {
        let MediaBin {
            label,
            state,
            model,
            selection,
            thumbnails,
            columns,
            sort_columns,
            hover_scrub,
            header,
            actions,
            end_actions,
            freeform,
            snap,
            zoom_range,
            rename,
            root_label,
            search_actions,
            open_how,
            payload,
            header_commands,
            list_thumb_zoom,
            takes_files,
            grid,
            card_size,
            placement,
            drag_selection,
            prefix,
            item_key,
            reveal,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<BinWords>();
        let collator = env.collator();
        let name: Arc<str> = Arc::from(label.as_str());
        let ids = ViewIds::of(ui);
        let state = RefCell::new(state);
        let selection = RefCell::new(selection);
        let header = RefCell::new(header);
        let footer_events: RefCell<Vec<BinEvent<K>>> = RefCell::new(Vec::new());
        let footer_responses: RefCell<Vec<Response>> = RefCell::new(Vec::new());
        let zoom = TileZoom::bounded(zoom_range.0, zoom_range.1, ZOOM_STEP, ZOOM_DEFAULT.clamp(zoom_range.0, zoom_range.1));

        let body = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
            let before = match state.borrow_mut().reborrow().read(cx) {
                Some(Mixed::Same(held)) => held,
                _ => BinState::default(),
            };
            let mut local = before.clone();
            let (mut own, scrub, moving, held_background) = {
                let memory = cx.keep::<BinMemory<K>>();
                memory.before = before;
                memory.local = local.clone();
                (memory.selection.clone(), memory.scrub.clone(), memory.moving.clone(), memory.background_menu)
            };
            let mut events: Vec<BinEvent<K>> = Vec::new();
            let view = local.settings.view;
            let list_id = ids.of_view(view);
            let searching = !local.search.trim().is_empty();

            let held = match selection.borrow_mut().as_mut() {
                Some(bind) => match bind.reborrow().read(cx) {
                    Some(Mixed::Same(held)) => held,
                    _ => Selection::default(),
                },
                None => own.clone(),
            };

            let mut commanded: Vec<ZoomStep> = Vec::new();
            let mut restack: Option<bool> = None;
            while let Some((command, _)) = cx.take_command::<MediaBinCommand>() {
                match command {
                    MediaBinCommand::ZoomIn => commanded.push(ZoomStep::In),
                    MediaBinCommand::ZoomOut => commanded.push(ZoomStep::Out),
                    MediaBinCommand::ZoomReset => commanded.push(ZoomStep::Reset),
                    MediaBinCommand::BringForward => restack = Some(true),
                    MediaBinCommand::SendBackward => restack = Some(false),
                }
            }

            // The matches, the count and the header row.
            let mut found: Vec<K> = Vec::new();
            if searching {
                search::collect_matches(model, local.shown.as_ref(), &local.search, 0, &mut found);
            }
            let total = total_of(model, local.shown.as_ref(), searching.then_some(found.as_slice()));
            // The count line counts items, as its total does: a selected bin (a new one, named in place) is not one of them.
            let selected = held
                .items
                .iter()
                .filter(|key| !model.is_bin(key))
                .filter(|key| if searching { found.contains(key) } else { list::within(model, key, local.shown.as_ref()) })
                .count();
            let count_text = if selected == 0 {
                words.items.text(total as u64, &env.format().integer(total as u64))
            } else {
                words.selected_of.fill(&[("selected", &env.format().integer(selected as u64)), ("total", &env.format().integer(total as u64))])
            };
            let crumbs = crumbs_of(model, local.shown.as_ref(), root_label.as_ref().unwrap_or(&words.root));
            let shown = local.shown.clone();
            let tight = env.get::<MediaBinChrome>() == MediaBinChrome::Tight;
            let mut show_header = |ui: &mut Ui| {
                let header_bar = Bar::new(Label::Empty, BarKind::Tool).rows(TWO_ROWS);
                let header_bar = if tight { header_bar.pad_edges(PadEdges::Inline) } else { header_bar };
                let _ = header_bar.show(ui, |ui, _| {
                    Row::new().fill_width().show(ui, |ui, _| {
                        // The suite's one glyph for going up to the parent folder.
                        let up = IconButton::new(IconId::new("folder_up")).label(words.up.clone()).enabled(shown.is_some());
                        let up = if let Some(key) = key(prefix.as_deref(), "up") { up.automation_key(key) } else { up };
                        let up = up.show(ui);
                        if clicked(&up) {
                            let to = shown.as_ref().and_then(|key| model.parent(key));
                            local.apply(&BinEvent::Navigate(to.clone()));
                            events.push(BinEvent::Navigate(to));
                        }
                        let breadcrumb = BreadcrumbBar::new(words.path.clone(), &crumbs);
                        let breadcrumb =
                            if let Some(key) = key(prefix.as_deref(), "breadcrumb") { breadcrumb.automation_key(key) } else { breadcrumb };
                        if let Some(target) = breadcrumb.show(ui).picked {
                            local.apply(&BinEvent::Navigate(target.clone()));
                            events.push(BinEvent::Navigate(target));
                        }
                    });
                    // The field at the field length with the host's search actions after it, the count at the end edge.
                    Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                        Row::new().show(ui, |ui, _| {
                            let typed = local.search.clone();
                            let search = TextField::search(words.search.clone(), Bind::bound(&mut local.search))
                                .placeholder(words.search.clone())
                                .drives(list_id);
                            let search = if let Some(key) = key(prefix.as_deref(), "search") { search.automation_key(key) } else { search };
                            search.show(ui);
                            if local.search != typed {
                                events.push(BinEvent::Search(local.search.clone()));
                            }
                            for (icon, command) in &search_actions {
                                IconButton::command(icon.clone(), command.clone()).show(ui);
                            }
                        });
                        // The count keeps one line: the search field narrows first.
                        Text::new(count_text.clone()).sample(count_text.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
                    });
                });
            };
            if tight {
                // The header's rows stand a tight pad under the panel's top and over the view, its kind's pad at its ends.
                let _ = Stack::new()
                    .pad(Pad::Tight)
                    .pad_edges(PadEdges::Block)
                    .surface(SurfaceKind::Chrome)
                    .fill_width()
                    .show(ui, |ui, _| show_header(ui));
            } else {
                show_header(ui);
            }
            if let Some(header) = header.borrow_mut().as_mut() {
                header(ui);
            }

            // The view, inside a slot that takes the drops the view leaves.
            let (response, mut view_events, background, moving_now, item_menu) = {
                let mut hosted = selection.borrow_mut();
                let shown_view = DropAction::<ListDrag<K>>::new(|_| true).sizing(Sizing::Fill).show(ui, |ui, _| {
                    // The body runs in the measuring run and again in the real one: it builds its input each time.
                    let bind = match hosted.as_mut() {
                        Some(bind) => bind.reborrowed(),
                        None => Bind::bound(&mut own),
                    };
                    let input = ViewIn {
                        id: list_id,
                        model,
                        state: &local,
                        selection: bind,
                        held: &held,
                        thumbnails,
                        columns: &columns,
                        words: &words,
                        collator: &collator,
                        rename: rename.clone(),
                        hover_scrub,
                        scrub: scrub.clone(),
                        stack: restack,
                        moving: moving.clone(),
                        open_how: open_how.as_deref(),
                        payload: payload.clone(),
                        header_commands: &header_commands,
                        list_thumb_zoom,
                        takes_files,
                        grid,
                        card_size,
                        placement,
                        drag_selection,
                        prefix: prefix.as_deref(),
                        item_key: item_key.as_deref(),
                        reveal: reveal.clone(),
                    };
                    match view {
                        BinView::List => list::list_view(ui, input),
                        BinView::Icon => icon::icon_view(ui, input),
                        BinView::Freeform => free_view::free_view(ui, input, freeform, snap),
                    }
                });
                let background = shown_view.output.dropped.clone();
                let out = shown_view.inner.unwrap_or_else(|| ViewOut {
                    response: shown_view.output.response.clone(),
                    events: Vec::new(),
                    moving: None,
                    menu: None,
                });
                (out.response, out.events, background, out.moving, out.menu)
            };
            let asked = view_events.iter().rev().find_map(|event| match event {
                BinEvent::BackgroundMenu(at) => Some(*at),
                _ => None,
            });
            let (menu, background_menu) = bin_menu(item_menu, asked, held_background, &response);
            let mut zoom_now = local.settings.zoom;
            for step in commanded {
                let next = zoom.step(zoom_now, step);
                if next != zoom_now {
                    let event = EditEvent::set(Mixed::Same(zoom_now), next, name.clone(), None);
                    local.apply(&BinEvent::Zoom(event.clone()));
                    events.push(BinEvent::Zoom(event));
                    zoom_now = next;
                }
            }
            if let Some(drag) = background
                && let Some(items) = list::drop_items(model, local.shown.as_ref(), &drag.keys)
            {
                view_events.push(BinEvent::Drop { items, into: None });
            }
            let mut last_scrub = scrub;
            for event in &view_events {
                match event {
                    BinEvent::Scrub { key, fraction } => last_scrub = Some((key.clone(), *fraction)),
                    BinEvent::Selection(SelectionChange::Clear) | BinEvent::Activate(_) | BinEvent::OpenBin { .. } => last_scrub = None,
                    _ => {}
                }
                local.apply(event);
            }
            events.extend(view_events);

            let memory = cx.keep::<BinMemory<K>>();
            memory.local = local;
            memory.selection = own;
            memory.scrub = last_scrub;
            memory.moving = moving_now;
            memory.background_menu = background_menu;
            (response, events, menu)
        };

        let footer_region = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
            let mut local = cx.keep::<BinMemory<K>>().local.clone();
            let (events, responses) = footer::footer(
                ui,
                &local,
                sort_columns.as_deref().unwrap_or(&columns),
                (&end_actions, &actions),
                &words,
                (zoom, list_thumb_zoom),
                prefix.as_deref(),
            );
            for event in &events {
                local.apply(event);
            }
            *footer_events.borrow_mut() = events;
            *footer_responses.borrow_mut() = responses;
            cx.keep::<BinMemory<K>>().local = local;
            commit(cx, &state, &name);
        };

        let stack = Stack::new().fill().command_scope(MediaBinCommand::SCOPE).footer(footer_region);
        // The tight chrome sets the footer, which draws its own rule, against the view.
        let stack = if Env::of(ui).get::<MediaBinChrome>() == MediaBinChrome::Tight { stack.footer_gap(Gap::None) } else { stack };
        let shown = stack.show(ui, body);
        let (response, mut events, menu) = shown.inner.unwrap_or_else(|| (shown.output.clone(), Vec::new(), None));
        events.extend(footer_events.take());
        BinOutput { response, events, menu, footer: footer_responses.take() }
    }
}

/// The ids of the three views' collections: one per view, so a switch never reads another collection's memory.
struct ViewIds {
    list: Id,
    icon: Id,
    free: Id,
}

impl ViewIds {
    fn of(ui: &Ui) -> Self {
        let scope = ui.scope_id();
        ViewIds { list: scope.with("media-bin-list"), icon: scope.with("media-bin-icon"), free: scope.with("media-bin-free") }
    }

    fn of_view(&self, view: BinView) -> Id {
        match view {
            BinView::List => self.list,
            BinView::Icon => self.icon,
            BinView::Freeform => self.free,
        }
    }
}

/// Writes the state the pass changed through the binding.
fn commit<K: TextureKey>(cx: &mut BodyCx<'_>, state: &RefCell<Bind<'_, BinState<K>>>, name: &Arc<str>) {
    let (before, local) = {
        let memory = cx.keep::<BinMemory<K>>();
        (memory.before.clone(), memory.local.clone())
    };
    if local != before {
        let event = EditEvent::set(Mixed::Same(before), local, name.clone(), None);
        let _ = state.borrow_mut().reborrow().write(cx, &event);
    }
}
