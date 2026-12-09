//! The filmstrip of the raws being opened.

use std::borrow::Cow;
use std::sync::Arc;

use craft_behavior::{DisplayOrder, EditEvent, IconId, ItemSource, Mixed, Selection};
use craft_ui::contract::Pattern;
use craft_ui::contract::{ActivateOn, Bind, CollectionEvent, Props as _, SelectMode, ShowCollection as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Stack;
use craft_ui::list::{ThumbAspect, ThumbSize};
use craft_ui::runtime::env::Env;
use craft_ui::tile_grid::{Tile, TileGrid, TileMark};
use egui::{Rect, Response, Ui, load::SizedTexture, pos2};

use craft_ui::runtime::memory::{SaveKey, run_value, set_run_value};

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
        Self { name: name.into(), edited: false, picture: None, settings: None, demosaic: None, defaults: None }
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

/// The tiles in order, as the grid's item source: the key of a tile is its index.
struct Order<'a>(&'a [RawFilmItem]);

impl DisplayOrder<usize> for Order<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|item| Cow::Borrowed(item.name.as_str()))
    }
}

impl ItemSource<usize> for Order<'_> {}

/// A one-column grid of tiles at the start edge, shown for more than one raw: the edited dot and the current frame.
/// A click on a tile writes its index to `current`.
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
}

impl<'a> RawFilmstrip<'a> {
    /// The filmstrip over `items` with `current` picked.
    pub fn new(items: &'a [RawFilmItem], current: Bind<'a, usize>) -> Self {
        Self { items, current, selected: None }
    }

    /// The raws selected beside the current one, which the tiles' modified clicks change.
    pub fn selected(mut self, selected: &'a mut Selection<usize>) -> Self {
        self.selected = Some(selected);
        self
    }

    /// Draws the tiles.
    pub fn show(self, ui: &mut Ui) -> Response {
        let Self { items, mut current, mut selected } = self;
        let words = Env::of(ui).words::<RawDevelopWords>();
        let shown = Stack::new().label(words.filmstrip.clone()).show(ui, |ui, cx| {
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
            // A right-click opens the settings menu, which acts on the selection: from its press to its release (where the
            // grid picks the tile) the selection stays as it was.
            if multi && secondary {
                set_run_value(&ctx, &RIGHT_KEY, Some(selection.clone()));
            }
            // Gone once the button is up past its release pass (the body may run twice in one pass).
            if !secondary_held {
                set_run_value::<Option<Selection<usize>>>(&ctx, &RIGHT_KEY, None);
            }
            let kept = run_value::<Option<Selection<usize>>>(&ctx, &RIGHT_KEY);
            let grid = TileGrid::<usize>::new(words.filmstrip.clone())
                .thumb_size(ThumbSize::Large)
                .card_columns(1)
                .sizing(Sizing::Content)
                .select(if multi { SelectMode::Multi } else { SelectMode::Single })
                .picks_beside_current(multi)
                .current(Some(at))
                .activate(ActivateOn::Click)
                .natural_height(true)
                .selection(Bind::bound(&mut *selection))
                .show_items(ui, &Order(items), &mut |key, _| {
                    let item = &items[*key];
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
                    tile
                });
            let modified = multi && (held.shift || held.cmd || pressed_modified);
            for event in grid.response.events {
                if let CollectionEvent::Activate(key) = event
                    && !modified
                {
                    picked = Some(key);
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
        });
        shown.output
    }
}

/// Keeps the current raw `at` in `selected`, as its anchor: Shift-click ranges from it.
pub(crate) fn keep_current(selected: &mut Selection<usize>, at: usize) {
    if !selected.contains(&at) {
        selected.items.insert(0, at);
    }
    selected.anchor = Some(at);
}
