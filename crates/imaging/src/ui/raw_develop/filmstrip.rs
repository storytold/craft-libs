//! The filmstrip of the raws being opened.

use std::borrow::Cow;
use std::sync::Arc;

use craft_behavior::{DisplayOrder, EditEvent, IconId, ItemSource, Mixed, Selection};
use craft_theme::variant::Tone;
use craft_ui::contract::Pattern;
use craft_ui::contract::{
    ActivateOn, Bind, CollectionEvent, Props as _, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
};
use craft_ui::display::Divider;
use craft_ui::layout_components::Stack;
use craft_ui::list::{ThumbAspect, ThumbSize};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::tile_grid::{BadgeKind, BadgeSlot, CaptionPlace, ColumnRule, GridEvent, Tile, TileBadge, TileFlag, TileGrid, TileMark};
use egui::{Rect, Response, Ui, load::SizedTexture, pos2};

use super::commands::RawDevelopCommands;
use super::grid::{RawFilmMeta, RawLabel, StripOrientation};
use super::words::RawDevelopWords;
use crate::raw::{Demosaic, RawDevelopSettings};

/// One filmstrip tile.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RawFilmItem {
    /// The raw's name.
    pub name: String,
    /// The raw has edits.
    pub edited: bool,
    /// The tile's picture.
    pub picture: Option<SizedTexture>,
    /// The stars, 0 (none) to 5.
    pub rating: u8,
    /// The colour label.
    pub label: Option<RawLabel>,
    /// Rejected (Alt+Delete).
    pub rejected: bool,
    /// Marked for deletion: Done moves the file to the system's trash.
    pub delete: bool,
    /// What the app knows of the raw for sorting and filtering.
    pub meta: RawFilmMeta,
    /// The settings the raw opens with: an edit made while it is selected beside the shown raw changes them. `None`:
    /// the defaults.
    pub settings: Option<RawDevelopSettings>,
    /// The demosaic the raw opens with, while raws are being opened.
    pub demosaic: Option<Demosaic>,
}

impl RawFilmItem {
    /// A tile for the raw `name`, unedited and without a picture yet.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            edited: false,
            picture: None,
            rating: 0,
            label: None,
            rejected: false,
            delete: false,
            meta: RawFilmMeta::default(),
            settings: None,
            demosaic: None,
        }
    }

    /// Sets the settings the raw opens with.
    #[must_use]
    pub fn settings(mut self, settings: RawDevelopSettings) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Sets the demosaic the raw opens with.
    #[must_use]
    pub fn demosaic(mut self, demosaic: Demosaic) -> Self {
        self.demosaic = Some(demosaic);
        self
    }
}

/// The tiles the filter shows in the sort's order, as a grid's item source: the key of a tile is its index in the
/// workspace's tiles.
pub(crate) struct Order<'a> {
    items: &'a [RawFilmItem],
    order: &'a [usize],
    /// Each tile's display position, by its index; `None` for a tile the filter hides.
    places: Vec<Option<usize>>,
}

impl<'a> Order<'a> {
    pub(crate) fn new(items: &'a [RawFilmItem], order: &'a [usize]) -> Self {
        let mut places = vec![None; items.len()];
        for (place, &index) in order.iter().enumerate() {
            if let Some(slot) = places.get_mut(index) {
                *slot = Some(place);
            }
        }
        Self { items, order, places }
    }
}

impl DisplayOrder<usize> for Order<'_> {
    fn len(&self) -> usize {
        self.order.len()
    }

    fn key(&self, at: usize) -> usize {
        self.order.get(at).copied().unwrap_or(at)
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        self.places.get(*key).copied().flatten()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.order.get(at).and_then(|&i| self.items.get(i)).map(|item| Cow::Borrowed(item.name.as_str()))
    }
}

impl ItemSource<usize> for Order<'_> {}

/// The tile of `item`: its name (read by a screen reader also when the caption is hidden), its picture, the edited dot, and with `show_marks` its stars and colour label (named in its
/// tooltip and accessible name, not by colour alone). A rejected photo shows the reject flag under a veil; one marked
/// for deletion is dimmed with a trash badge over it.
pub(crate) fn tile_of(item: &RawFilmItem, words: &RawDevelopWords, show_marks: bool) -> Tile<'static> {
    let mut tile = Tile::new(item.name.clone());
    if let Some(picture) = item.picture {
        let wide = picture.size.x.round().clamp(1.0, f32::from(u16::MAX)) as u16;
        let high = picture.size.y.round().clamp(1.0, f32::from(u16::MAX)) as u16;
        tile = tile.thumb(ThumbAspect::new(wide, high), move |cx, rect| {
            cx.picture(picture.id, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), 0.0);
        });
    }
    if item.edited {
        tile = tile.mark(TileMark::new(IconId::new("circle_filled"), words.edited.clone()));
    }
    if show_marks {
        if item.rating > 0 {
            tile = tile.rating(item.rating);
        }
        if let Some(label) = item.label {
            tile = tile.label_color(label.swatch()).label_name(label.word(words));
        }
    }
    if item.rejected {
        tile = tile.flag(TileFlag::Rejected).rejected();
    }
    if item.delete {
        let trash = TileBadge::new(BadgeSlot::StartTop, BadgeKind::Glyph(IconId::new("trash")), Tone::Neutral, Some(words.marked_delete.clone()));
        tile = tile.dimmed().badge(trash);
    }
    tile
}

/// What the filmstrip reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct RawFilmstripOutput {
    /// The strip's response.
    pub response: Response,
    /// Stars clicked on a tile: the tiles and the stars.
    pub rated: Option<(Vec<usize>, u8)>,
}

/// The tiles of the raws at the start edge (or under the preview, horizontal), shown for more than one raw: the
/// edited dot, the stars, the colour label, the reject and delete marks and the current frame. A click on a tile
/// writes its index to `current`; a right-click picks it and opens the menu of the workspace's commands (Set Rating,
/// Set Label, Set as Reject, Mark for Deletion, Filmstrip Orientation, Show Filenames, Show Ratings & Color Labels).
///
/// With [`selected`](Self::selected) the tiles select several raws beside the current one: a click shows the raw and
/// selects it alone, Shift-click selects the range from the current raw, Cmd/Ctrl-click adds a raw or takes it out.
/// The current raw keeps the keyboard focus and always stays selected; every selected tile reports itself selected.
#[must_use = "show the filmstrip with `show`"]
#[derive(Pattern)]
pub struct RawFilmstrip<'a> {
    items: &'a [RawFilmItem],
    current: Bind<'a, usize>,
    selected: Option<&'a mut Selection<usize>>,
    order: Option<&'a [usize]>,
    orientation: StripOrientation,
    show_names: bool,
    show_marks: bool,
}

/// The filmstrip's memory: whether the right-click menu is open.
#[derive(Clone, Copy, Default)]
struct MenuOpen(bool);

impl<'a> RawFilmstrip<'a> {
    /// The filmstrip over `items` with `current` picked.
    pub fn new(items: &'a [RawFilmItem], current: Bind<'a, usize>) -> Self {
        Self { items, current, selected: None, order: None, orientation: StripOrientation::Vertical, show_names: true, show_marks: true }
    }

    /// The raws selected beside the current one, which the tiles' modified clicks change.
    pub fn selected(mut self, selected: &'a mut Selection<usize>) -> Self {
        self.selected = Some(selected);
        self
    }

    /// Shows only the tiles `order` names, in its order; every tile in order by default.
    pub fn order(mut self, order: &'a [usize]) -> Self {
        self.order = Some(order);
        self
    }

    /// Runs the strip as a row under the preview instead of a column at the start edge.
    pub fn orientation(mut self, orientation: StripOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// Whether the tiles show the raws' names and their stars and labels.
    pub fn shows(mut self, names: bool, marks: bool) -> Self {
        self.show_names = names;
        self.show_marks = marks;
        self
    }

    /// Draws the tiles.
    pub fn show(self, ui: &mut Ui) -> RawFilmstripOutput {
        let Self { items, mut current, mut selected, order, orientation, show_names, show_marks } = self;
        let all: Vec<usize> = (0..items.len()).collect();
        let order = order.unwrap_or(&all);
        let words = Env::of(ui).words::<RawDevelopWords>();
        let mut rated = None;
        let horizontal = orientation == StripOrientation::Horizontal;
        let stack = Stack::new().label(words.filmstrip.clone());
        let stack = if horizontal { stack.scroll(Scroll::horizontal()) } else { stack };
        let shown = stack.show(ui, |ui, cx| {
            let mut bind = current.reborrow();
            let at = bind.read(cx).and_then(|held| held.same().copied()).unwrap_or(0);
            let mut single = Selection::single(at);
            let multi = selected.is_some();
            let selection = match selected.as_deref_mut() {
                Some(selected) => {
                    keep_current(selected, at);
                    selected
                }
                None => &mut single,
            };
            let mut picked = None;
            let mut menu = cx.memory::<MenuOpen>().0;
            let columns = if horizontal { order.len().max(1) } else { 1 };
            let grid = TileGrid::<usize>::new(words.filmstrip.clone())
                .thumb_size(ThumbSize::Large)
                .card_columns(columns)
                // One column, however wide the bar under it makes the strip; a row takes its width from its tiles.
                .column_rule(if horizontal { ColumnRule::Zoom } else { ColumnRule::Exactly(1) })
                .sizing(Sizing::Content)
                .caption(if show_names { CaptionPlace::Below } else { CaptionPlace::None })
                .select(if multi { SelectMode::Multi } else { SelectMode::Single })
                .picks_beside_current(multi)
                .current(Some(at))
                .activate(ActivateOn::Click)
                .natural_height(true)
                .selection(Bind::bound(&mut *selection))
                .show_items(ui, &Order::new(items, order), &mut |key, _| tile_of(&items[*key], &words, show_marks));
            // A Shift- or Cmd/Ctrl-click changes the selection only: the raw shown stays.
            let held = craft_ui::runtime::pointer::mods(ui.ctx());
            let modified = multi && (held.shift || held.cmd);
            for event in grid.response.events {
                match event {
                    CollectionEvent::Activate(key) if !modified => picked = Some(key),
                    // A right-click on a selected photo keeps the selection, so the menu acts on all of them; on another
                    // photo it shows that one, selected alone.
                    CollectionEvent::ContextMenu(request) => {
                        if !(multi && selection.contains(&request.key)) {
                            picked = Some(request.key);
                        }
                        menu = true;
                    }
                    _ => {}
                }
            }
            for event in grid.events {
                if let GridEvent::Rate { keys, rating, .. } = event {
                    rated = Some((keys, rating));
                }
            }
            let picked = picked.filter(|index| *index != at && *index < items.len());
            if multi {
                selection.items.retain(|index| *index < items.len());
                match picked {
                    // A plain click on another raw selects it alone.
                    Some(index) => *selection = Selection::single(index),
                    None => keep_current(selection, at),
                }
            }
            if let Some(index) = picked {
                let name: Arc<str> = Arc::from(words.filmstrip.as_str());
                let _ = bind.write(cx, &EditEvent::set(Mixed::Same(at), index, name, None));
            }
            if menu {
                let shown = Menu::context(words.filmstrip_menu.clone(), &grid.response.response).show(ui, |ui, _| strip_menu(ui, &words));
                menu = shown.inner.is_some();
            }
            cx.memory::<MenuOpen>().0 = menu;
        });
        RawFilmstripOutput { response: shown.output, rated }
    }
}

/// The rows of the filmstrip's right-click menu: each runs one of the workspace's commands, which act on the selected
/// photos and show their keys.
fn strip_menu(ui: &mut Ui, words: &RawDevelopWords) {
    Menu::submenu_row(ui, words.set_rating.clone(), |ui, _| {
        for command in RawDevelopCommands::RATINGS {
            MenuItem::command(command).show(ui);
        }
    });
    Menu::submenu_row(ui, words.set_label.clone(), |ui, _| {
        for command in RawDevelopCommands::LABELS {
            MenuItem::command(command).show(ui);
        }
    });
    MenuItem::command(RawDevelopCommands::Reject).show(ui);
    MenuItem::command(RawDevelopCommands::MarkForDeletion).show(ui);
    Divider::horizontal().show(ui);
    Menu::submenu_row(ui, words.filmstrip_orientation.clone(), |ui, _| {
        MenuItem::command(RawDevelopCommands::FilmstripHorizontal).show(ui);
        MenuItem::command(RawDevelopCommands::FilmstripVertical).show(ui);
    });
    MenuItem::command(RawDevelopCommands::ShowFilenames).show(ui);
    MenuItem::command(RawDevelopCommands::ShowRatings).show(ui);
}

/// Keeps the current raw `at` in `selected`, as its anchor: Shift-click ranges from it.
pub(crate) fn keep_current(selected: &mut Selection<usize>, at: usize) {
    if !selected.contains(&at) {
        selected.items.insert(0, at);
    }
    selected.anchor = Some(at);
}
