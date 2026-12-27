//! The filmstrip of the raws being opened.

use std::borrow::Cow;
use std::sync::Arc;

use craft_behavior::{DisplayOrder, EditEvent, IconId, ItemLayout as _, ItemSource, Mixed, Selection};
use craft_theme::variant::Tone;
use craft_ui::contract::Pattern;
use craft_ui::contract::{ActivateOn, Bind, CollectionEvent, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft_ui::display::Divider;
use craft_ui::layout_components::Stack;
use craft_ui::list::{ThumbAspect, ThumbSize};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::style::{ScrollBarKind, StyleCx};
use craft_ui::tile_grid::{BadgeKind, BadgeSlot, CaptionPlace, ColumnRule, GridEvent, GridZoom, Tile, TileBadge, TileFlag, TileGrid, TileMark};
use egui::{Rect, Response, Ui, load::SizedTexture, pos2};

use craft_ui::runtime::memory::{SaveKey, run_value, set_run_value};

use super::commands::RawDevelopCommands;
use super::grid::{RawFilmMeta, RawLabel, StripOrientation};
use super::words::RawDevelopWords;
use crate::raw::{Demosaic, RawDevelopSettings};

/// The run slot of whether Shift or Cmd/Ctrl was held at the last tile press, until its release.
const PRESS_KEY: SaveKey = SaveKey::new("craft_imaging.raw_develop.filmstrip_press");

/// The run slot of the selection at a right-button press, kept until its release.
const RIGHT_KEY: SaveKey = SaveKey::new("craft_imaging.raw_develop.filmstrip_right");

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
    /// The raw's default settings, which Reset to Default gives it (the app's defaults for raws, without the raw's
    /// sidecar). `None`: the settings' defaults.
    pub defaults: Option<RawDevelopSettings>,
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
            defaults: None,
        }
    }

    /// Sets the raw's default settings, which Reset to Default gives it.
    #[must_use]
    pub fn defaults(mut self, defaults: RawDevelopSettings) -> Self {
        self.defaults = Some(defaults);
        self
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
/// writes its index to `current`; a right-click opens the menu of the workspace's commands (Copy Edit Settings, Copy
/// Selected Edit Settings, Paste Edit Settings, Sync Settings, Save Image with [`save_rows`](Self::save_rows), Set
/// Rating, Set Label, Set as Reject, Mark for Deletion, Filmstrip Orientation, Show Filenames, Show Ratings & Color
/// Labels), which act on the selection: with [`selected`](Self::selected) the right-click leaves it as it was, without
/// it the tile clicked is shown.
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
    save_rows: bool,
    natural_height: bool,
    reveal: Option<usize>,
    fill: bool,
    fit_height: bool,
}

/// The filmstrip's memory: whether the right-click menu is open.
#[derive(Clone, Copy, Default)]
struct MenuOpen(bool);

/// The raw the row under the preview last brought into view; `None` while the strip is a column or the filter hides the
/// raw shown.
#[derive(Clone, Copy, Default)]
struct InView(Option<usize>);

impl<'a> RawFilmstrip<'a> {
    /// The filmstrip over `items` with `current` picked.
    pub fn new(items: &'a [RawFilmItem], current: Bind<'a, usize>) -> Self {
        Self {
            items,
            current,
            selected: None,
            order: None,
            orientation: StripOrientation::Vertical,
            show_names: true,
            show_marks: true,
            save_rows: false,
            natural_height: true,
            reveal: None,
            fill: false,
            fit_height: false,
        }
    }

    /// Whether a column is as tall as its tiles (the default), or takes the height it is given and scrolls its tiles
    /// inside it. A row scrolls its tiles either way.
    pub(crate) fn natural_height(mut self, natural: bool) -> Self {
        self.natural_height = natural;
        self
    }

    /// Scrolls the tile key into view on this pass (the raw just shown, or the one the workspace opened on).
    pub(crate) fn reveal(mut self, key: Option<usize>) -> Self {
        self.reveal = key;
        self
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

    /// Whether the right-click menu has the Save Image rows (Save Image…, Save as DNG, Save as JPEG).
    pub fn save_rows(mut self, on: bool) -> Self {
        self.save_rows = on;
        self
    }

    /// A column fills its container, as beside the workspace's divider: its tiles take the width and scroll in the height.
    pub(crate) fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    /// A row's tiles take the height of their container, their pictures scaled to it, as under the workspace's
    /// divider.
    pub(crate) fn fit_height(mut self) -> Self {
        self.fit_height = true;
        self
    }

    /// Draws the tiles.
    pub fn show(self, ui: &mut Ui) -> RawFilmstripOutput {
        let Self {
            items,
            mut current,
            mut selected,
            order,
            orientation,
            show_names,
            show_marks,
            save_rows,
            natural_height,
            reveal,
            fill,
            fit_height,
        } = self;
        let all: Vec<usize> = (0..items.len()).collect();
        let order = order.unwrap_or(&all);
        let words = Env::of(ui).words::<RawDevelopWords>();
        let mut rated = None;
        let horizontal = orientation == StripOrientation::Horizontal;
        let caption = if show_names { CaptionPlace::Below } else { CaptionPlace::None };
        // The tiles the strip lays out: one column down the side, one row under the preview, however many raws.
        let tiles = |zoom: Option<f64>| {
            let grid = TileGrid::<usize>::new(words.filmstrip.clone())
                .thumb_size(ThumbSize::Large)
                .card_columns(1)
                // One column, however wide the strip's container is.
                .column_rule(ColumnRule::Exactly(1))
                // Under the preview, one row as wide as the strip, however many raws: the grid scrolls along it.
                .one_row(horizontal)
                .caption(caption);
            match zoom {
                Some(zoom) => grid.zoom(GridZoom::Fixed(zoom)),
                None => grid,
            }
        };
        // A row that fits its container: the pictures as high as the room leaves once a tile's caption and padding and
        // the row's own inset are taken off, as a factor on the large thumbnail. A row longer than the strip is wide
        // has the grid's scroll bar under it, and its pictures are as high as the room over the bar.
        let zoom = (horizontal && fit_height)
            .then(|| {
                let env = Env::of(ui);
                let whole = row_zoom(ui, caption, 0.0)?;
                let wide = ui.available_width();
                let row = tiles(Some(whole)).layout_in(&Order::new(items, order), egui::vec2(wide, f32::INFINITY), &env, ui.ctx());
                if row.content_size().x <= f64::from(wide) {
                    return Some(whole);
                }
                row_zoom(ui, caption, StyleCx::of_env(ui.ctx(), &env).scroll_bar_of(ScrollBarKind::Docked).thickness)
            })
            .flatten();
        // A row that fits its container fills it, so its scroll bar lies along the container's bottom edge.
        let sizing = match (horizontal, fit_height, fill) {
            (true, true, _) => Sizing::Fill,
            (true, false, _) => Sizing::FillWidth,
            (false, _, true) => Sizing::Fill,
            (false, _, false) => Sizing::Content,
        };
        let stack = Stack::new().label(words.filmstrip.clone());
        // A row sized by its tiles takes the width it is given: its grid shows the tiles that fit and scrolls the rest.
        let stack = if horizontal && !fit_height { stack.fill_width() } else { stack };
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
            // A Shift- or Cmd/Ctrl-click changes the selection only: the raw shown stays. The keys count as held at the
            // press, so one let go before the button still adds the tile rather than showing it.
            let held = craft_ui::runtime::pointer::mods(ui.ctx());
            let (pressed, released, secondary, secondary_held) = ui.input(|input| {
                let pointer = &input.pointer;
                let held = pointer.button_down(egui::PointerButton::Secondary) || pointer.secondary_released();
                (pointer.primary_pressed(), pointer.primary_released(), pointer.secondary_pressed(), held)
            });
            let ctx = ui.ctx().clone();
            if pressed {
                set_run_value(&ctx, &PRESS_KEY, Some(held.shift || held.cmd));
            }
            let primary_held = ui.input(|input| input.pointer.primary_down()) || released;
            if !primary_held {
                set_run_value::<Option<bool>>(&ctx, &PRESS_KEY, None);
            }
            let pressed_modified = released && run_value::<Option<bool>>(&ctx, &PRESS_KEY).unwrap_or(false);
            // A right-click opens the menu, which acts on the selection: from its press to its release (where the grid
            // adds the tile) the selection stays as it was.
            if multi && secondary {
                set_run_value(&ctx, &RIGHT_KEY, Some(selection.clone()));
            }
            // Gone once the button is up past its release pass (the body may run twice in one pass).
            if !secondary_held {
                set_run_value::<Option<Selection<usize>>>(&ctx, &RIGHT_KEY, None);
            }
            let kept = run_value::<Option<Selection<usize>>>(&ctx, &RIGHT_KEY);
            // Under the preview the raw shown comes into the row's view when it is another than in the last pass: the
            // strip opens on it, the caller shows another, a pick in Grid View, the filter shows it again. A raw the row
            // was scrolled away from by the wheel or its bar stays away.
            let row_shows = (horizontal && order.contains(&at)).then_some(at);
            let seen = std::mem::replace(&mut cx.memory::<InView>().0, row_shows);
            let entered = row_shows.filter(|_| seen != row_shows);
            let reveal = reveal.or(entered);
            let grid = tiles(zoom)
                .sizing(sizing)
                .select(if multi { SelectMode::Multi } else { SelectMode::Single })
                .picks_beside_current(multi)
                .current(Some(at))
                .activate(ActivateOn::Click)
                // The row scrolls its own tiles and lays out and builds only the ones in view: a tile for every raw of
                // a long row in a scrolling container measures more than a component may, and shows nothing.
                .natural_height(natural_height && !horizontal)
                .selection(Bind::bound(&mut *selection));
            let grid = match reveal {
                Some(at) => grid.reveal(at),
                None => grid,
            };
            let grid = grid.show_items(ui, &Order::new(items, order), &mut |key, _| tile_of(&items[*key], &words, show_marks));
            let modified = multi && (held.shift || held.cmd || pressed_modified);
            for event in grid.response.events {
                match event {
                    CollectionEvent::Activate(key) if !modified => picked = Some(key),
                    // A right-click keeps the selection, so the menu acts on all of it; without multi-select it shows
                    // the photo clicked.
                    CollectionEvent::ContextMenu(request) => {
                        if !multi {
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
            if let Some(kept) = kept {
                *selection = kept;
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
                let shown = Menu::context(words.filmstrip_menu.clone(), &grid.response.response).show(ui, |ui, _| strip_menu(ui, &words, save_rows));
                menu = shown.inner.is_some();
            }
            cx.memory::<MenuOpen>().0 = menu;
        });
        RawFilmstripOutput { response: shown.output, rated }
    }
}

/// The least picture side of a row that fits its container, in points: a lower room is left to clip the row.
const ROW_PICTURE_MIN: f32 = 32.0;

/// The tile size factor at which a row of large thumbnails with their caption in `caption` is as high as the room of
/// `ui` less `under`, the height of what stands under the row; `None` in a room without a height.
fn row_zoom(ui: &Ui, caption: CaptionPlace, under: f32) -> Option<f64> {
    let env = Env::of(ui);
    let cx = StyleCx::of_env(ui.ctx(), &env);
    let around = Tile::around_picture(&cx, caption, false).height() + 2.0 * cx.tokens.space.gap.inline;
    let side = cx.tokens.size.thumb.lg;
    let room = ui.available_height() - under;
    (room.is_finite() && side > 0.0).then(|| f64::from((room - around).max(ROW_PICTURE_MIN) / side))
}

/// The rows of the filmstrip's right-click menu: each runs one of the workspace's commands, which act on the selected
/// photos and show their keys.
fn strip_menu(ui: &mut Ui, words: &RawDevelopWords, save_rows: bool) {
    super::sync::strip_rows(ui);
    Divider::horizontal().show(ui);
    if save_rows {
        let save_words = Env::of(ui).words::<super::save_images::SaveImagesWords>();
        super::save_images::menu_rows(ui, &save_words);
        Divider::horizontal().show(ui);
    }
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
    MenuItem::command(RawDevelopCommands::ShowFilmstrip).show(ui);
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
