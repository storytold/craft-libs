//! The filmstrip of the raws being opened.

use std::borrow::Cow;
use std::sync::Arc;

use craft_behavior::{DisplayOrder, EditEvent, IconId, ItemSource, Mixed, Selection};
use craft_theme::variant::Tone;
use craft_ui::contract::Pattern;
use craft_ui::contract::{
    ActivateOn, Bind, CollectionEvent, LeadSource, Props as _, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
};
use craft_ui::display::Divider;
use craft_ui::layout_components::Stack;
use craft_ui::list::{ThumbAspect, ThumbSize};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::tile_grid::{BadgeKind, BadgeSlot, CaptionPlace, ColumnRule, GridEvent, Tile, TileBadge, TileFlag, TileGrid, TileMark};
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
/// The arrow keys, Home and End show the raw they move to; with several selected they go through those and keep them
/// selected.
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
}

/// The filmstrip's memory: whether the right-click menu is open.
#[derive(Clone, Copy, Default)]
struct MenuOpen(bool);

/// The raw whose tile the grid's lead was last put on, and the stamp that starts the lead over there: it follows the
/// raw shown, whatever showed it.
#[derive(Clone, Copy, Default)]
pub(crate) struct LeadPlace {
    at: Option<usize>,
    stamp: u64,
    /// The raw the lead is on: another than the one shown after a key that moves the focus alone.
    lead: Option<usize>,
}

impl LeadPlace {
    /// The `rows_stamp` that puts the lead on the raw shown, `at`, when that changed; `selection` leads there then. A lead
    /// on a raw that left `order`, the raws the grid shows, is on the raw shown again: the grid moves it there and reports
    /// nothing.
    pub(crate) fn follow(&mut self, at: usize, order: &[usize], selection: &mut Selection<usize>) -> u64 {
        if self.at != Some(at) {
            self.at = Some(at);
            self.stamp = self.stamp.wrapping_add(1);
            selection.lead = Some(at);
            self.lead = Some(at);
        } else if self.lead.is_some_and(|lead| !order.contains(&lead)) && order.contains(&at) {
            self.lead = Some(at);
        }
        self.stamp
    }

    /// Follows the lead through a pass's `events` and returns the raw the keys among them go to, each from where the one
    /// before it led: through the raws of `selected` with several of `order` in it. `None` without a key's move, or when
    /// something else moved the lead after it.
    ///
    /// A key's move is a `LeadMoved` by keys with its `Rested` right after it. A lead whose tile left the grid (the filter
    /// hides it) can move on its own and reports that as a key's move too, without the rest.
    pub(crate) fn follow_moves<E>(
        &mut self,
        at: usize,
        order: &[usize],
        selected: &Selection<usize>,
        events: &[CollectionEvent<usize, E>],
    ) -> Option<usize> {
        let mut picked = None;
        for (place, event) in events.iter().enumerate() {
            let CollectionEvent::LeadMoved { key, by } = event else { continue };
            let from = self.lead.replace(*key).unwrap_or(at);
            let rested = matches!(events.get(place + 1), Some(CollectionEvent::Rested(rested)) if rested == key);
            picked =
                if *by == LeadSource::Keys && rested { moved_target(order, selected, (picked.unwrap_or(from), from), *key).or(picked) } else { None };
        }
        picked
    }

    /// A key moved the lead to a tile that may not be the one shown next: the lead goes to that one.
    pub(crate) fn moved(&mut self) {
        self.at = None;
    }
}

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
        }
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

    /// Draws the tiles.
    pub fn show(self, ui: &mut Ui) -> RawFilmstripOutput {
        let Self { items, mut current, mut selected, order, orientation, show_names, show_marks, save_rows } = self;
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
            // An unmodified key shows the raw it moves to and leaves the selection as it was.
            let before = selection.clone();
            let mut stepped = false;
            let stamp = cx.memory::<LeadPlace>().follow(at, order, selection);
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
                .rows_stamp(stamp)
                .activate(ActivateOn::Click)
                .natural_height(true)
                .selection(Bind::bound(&mut *selection))
                .show_items(ui, &Order::new(items, order), &mut |key, _| tile_of(&items[*key], &words, show_marks));
            let modified = multi && (held.shift || held.cmd || pressed_modified);
            if let Some(target) = cx.memory::<LeadPlace>().follow_moves(at, order, &before, &grid.response.events).filter(|_| !modified) {
                picked = Some(target);
                stepped = before.items.len() > 1;
                cx.memory::<LeadPlace>().moved();
            }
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
                    _ if stepped => *selection = before,
                    // A plain click on another raw, or a key without several selected, selects it alone.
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
    Menu::submenu_row(ui, words.filmstrip_orientation.clone(), |ui, _| {
        MenuItem::command(RawDevelopCommands::FilmstripHorizontal).show(ui);
        MenuItem::command(RawDevelopCommands::FilmstripVertical).show(ui);
    });
    MenuItem::command(RawDevelopCommands::ShowFilenames).show(ui);
    MenuItem::command(RawDevelopCommands::ShowRatings).show(ui);
}

/// The raw a key shows when it moves to place `to` of `order`, `forward` or back. With several of `order` in `selected`
/// it is the nearest selected one from there on, the last one that way when none follows.
pub(crate) fn key_target(order: &[usize], selected: &Selection<usize>, to: usize, forward: bool) -> Option<usize> {
    let mut picks = (0..order.len()).filter(|place| order.get(*place).is_some_and(|index| selected.contains(index))).collect::<Vec<_>>();
    if picks.len() < 2 {
        return order.get(to).copied();
    }
    if !forward {
        picks.reverse();
    }
    let reached = picks.iter().find(|place| if forward { **place >= to } else { **place <= to }).or(picks.last())?;
    order.get(*reached).copied()
}

/// [`key_target`] for a key that moved the focus from raw `from` to raw `key`, when the keys before it in the pass led to
/// raw `shown`: as far from that one, or to the end the key reached.
fn moved_target(order: &[usize], selected: &Selection<usize>, (shown, from): (usize, usize), key: usize) -> Option<usize> {
    let place = |raw: usize| order.iter().position(|index| *index == raw);
    let to = place(key)?;
    let last = order.len().saturating_sub(1);
    let Some(from) = place(from) else { return key_target(order, selected, to, true) };
    let reached = match place(shown) {
        Some(shown) if to > from && to < last => shown.saturating_add(to - from).min(last),
        Some(shown) if to < from && to > 0 => shown.saturating_sub(from - to),
        _ => to,
    };
    key_target(order, selected, reached, to > from)
}

/// Keeps the current raw `at` in `selected`, as its anchor: Shift-click ranges from it.
pub(crate) fn keep_current(selected: &mut Selection<usize>, at: usize) {
    if !selected.contains(&at) {
        selected.items.insert(0, at);
    }
    selected.anchor = Some(at);
}
