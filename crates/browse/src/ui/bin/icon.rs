//! The Icon view: tiles with hover scrub and In and Out marks, and the tile builder the Freeform view shares.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use craft_behavior::{DisplayOrder, IconId, ItemSource};
use craft_i18n::Collator;
use craft_ui::contract::{
    CollectionEvent, ColumnSort, DropAt, DropKind, DropPlace, ListDrag, OsFiles, Props as _, ReorderRule, SelectMode, ShowCollection as _,
    request_rename,
};
use craft_ui::list::ThumbAspect;
use craft_ui::primitives::textures::{Priority, TextureKey, ThumbPaint, ThumbRequest};
use craft_ui::primitives::{ContentPainterCx, IconSpec};
use craft_ui::style::DataColor;
use craft_ui::tile_grid::{BadgeLook, CaptionPlace, GridZoom, Tile, TileGrid, TilePartEvent};
use egui::{Color32, Rect, Ui, Vec2};

use super::list::{drop_items, files_into, inside_any, item_of, open_event, open_how_of, rename_event, reorder_event, sorted_entries, stack_event};
use super::{BinEntry, BinEvent, BinModel, BinState, BinWords, FOLDER_ZOOM, ThumbPair, ViewIn, ViewOut};
use craft_ui::runtime::env::Env;

/// The tiles' picture is 16:9.
pub(super) const ASPECT: f32 = 16.0 / 9.0;

/// Paints the picture of `key` into `rect` from the app's thumbnails. An item with no picture (the source has none
/// for it: a sound) shows its kind's `glyph` centred instead, a large icon in the faint text ink, so its tile does not
/// stand blank.
pub(super) fn paint_thumb<K: TextureKey>(cx: &ContentPainterCx<'_>, rect: Rect, (thumbs, source): ThumbPair<'_, K>, key: &K, glyph: Option<&IconId>) {
    let ctx = cx.painter.ctx().clone();
    let request = ThumbRequest::for_cell(rect.width().max(rect.height()), ctx.pixels_per_point());
    let state = thumbs.state(&ctx, source, key, &request, Priority::VISIBLE);
    if !thumbs.paint(cx, rect, &state, &ThumbPaint::default().checker(false))
        && let Some(glyph) = glyph
    {
        let side = cx.style_cx().tokens.size.icon.lg.min(rect.height());
        let faint = cx.with_draw(|draw| draw.role(|colors| colors.text.faint));
        cx.icon(Rect::from_center_size(rect.center(), Vec2::splat(side)), &IconSpec::from(glyph.clone()).color(faint));
    }
}

/// What the shared tile builder reads.
pub(super) struct TileFacts<'a, K: TextureKey, M: ?Sized> {
    pub model: &'a M,
    pub thumbnails: Option<ThumbPair<'a, K>>,
    pub hover_scrub: bool,
    pub scrub: Option<&'a (K, f32)>,
    /// The words of a bin tile's item count, and the environment that formats the number.
    pub words: &'a BinWords,
    pub env: Env,
    /// The view's zoom, which a bin's folder glyph follows.
    pub zoom: f32,
}

/// The tile of `key`: folder and item count for a bin; the picture, duration, label, badges, status and In and Out
/// bar for an item. The Icon and Freeform views build their tiles with it.
pub(super) fn tile_of<'a, K, M>(facts: &TileFacts<'a, K, M>, key: &K) -> Tile<'a>
where
    K: TextureKey,
    M: BinModel<K> + ?Sized,
{
    let item = item_of(facts.model, key);
    let mut tile = Tile::new(item.name.clone()).status(item.status.clone()).badge_look(BadgeLook::Plate);
    if let Some(tip) = item.status_tip.clone() {
        tile = tile.status_tip(tip);
    }
    if let Some(color) = item.label_color {
        tile = tile.label_color(color).label_name(item.label_name.clone().unwrap_or_default());
    }
    for badge in item.badges.into_iter().chain(item.tile_badges) {
        tile = tile.badge(badge);
    }
    if facts.model.is_bin(key) {
        if let Some(icon) = item.icon {
            tile = tile.icon(icon);
        }
        if let Some(hue) = item.hue {
            tile = tile.hue(DataColor::new(Color32::from(hue)));
        }
        tile = tile.icon_zoom(facts.zoom * FOLDER_ZOOM);
        let count = facts.model.count(key) as u64;
        return tile.folder().detail(facts.words.items.text(count, &facts.env.format().integer(count)));
    }
    if let Some(duration) = item.duration {
        tile = tile.detail(duration);
    }
    if let Some(range) = item.range {
        tile = tile.range(range);
    }
    if let Some((scrubbed, fraction)) = facts.scrub
        && facts.hover_scrub
        && scrubbed == key
    {
        tile = tile.scrub(*fraction);
    }
    match (facts.thumbnails, item.icon) {
        (Some(pair), glyph) => {
            let key = key.clone();
            tile.thumb(ThumbAspect::new(16, 9), move |cx, rect| paint_thumb(cx, rect, pair, &key, glyph.as_ref()))
        }
        (None, Some(icon)) => tile.icon(icon),
        (None, None) => tile,
    }
}

/// The tiles of the shown bin in display order: bins before items, in the model's order or the Sort Icons order;
/// while searching, the matching items of every sub-bin, flat. The flag is whether the order is the model's own
/// ("User Order", the only one that accepts a reorder).
pub(super) fn entries_of<K, M>(model: &M, state: &BinState<K>, collator: &Collator) -> (Vec<BinEntry<K>>, bool)
where
    K: Clone + Eq + Hash,
    M: BinModel<K> + ?Sized,
{
    let sort = state.settings.icon_sort.as_ref();
    let searching = !state.search.trim().is_empty();
    let mut found: Vec<BinEntry<K>> = Vec::new();
    if searching {
        let mut keys = Vec::new();
        super::search::collect_matches(model, state.shown.as_ref(), &state.search, 0, &mut keys);
        found.extend(keys.into_iter().map(BinEntry::Item));
    } else {
        model.children(state.shown.as_ref(), &mut found);
    }
    (sorted_entries(model, sort, collator, found), sort.is_none() && !searching)
}

/// The tiles as a source.
pub(super) struct Cards<'a, K, M: ?Sized> {
    pub model: &'a M,
    pub keys: Vec<K>,
    pub names: Vec<String>,
}

impl<'a, K: Clone, M: BinModel<K> + ?Sized> Cards<'a, K, M> {
    pub fn new(model: &'a M, entries: Vec<BinEntry<K>>) -> Self {
        let keys: Vec<K> = entries.into_iter().map(|(BinEntry::Bin(key) | BinEntry::Item(key))| key).collect();
        let names = keys.iter().map(|key| item_of(model, key).name).collect();
        Self { model, keys, names }
    }
}

impl<K: Clone, M: BinModel<K> + ?Sized> DisplayOrder<K> for Cards<'_, K, M> {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> K {
        self.keys[at].clone()
    }

    fn allows_center_drop(&self, at: usize) -> bool {
        self.model.is_bin(&self.keys[at])
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Borrowed(self.names[at].as_str()))
    }
}

impl<K: Clone, M: BinModel<K> + ?Sized> ItemSource<K> for Cards<'_, K, M> {}

/// The tiles as a stamp: another set of tiles starts the lead over.
pub(super) fn stamp_of<K: Hash>(shown: Option<&K>, search: &str, sort: Option<&ColumnSort>) -> u64 {
    let mut hasher = DefaultHasher::new();
    shown.hash(&mut hasher);
    search.hash(&mut hasher);
    sort.map(|sort| (&sort.key, sort.descending)).hash(&mut hasher);
    hasher.finish()
}

/// Draws the Icon view: a `TileGrid` of 16:9 tiles over [`entries_of`], bins as folder tiles, hover scrub on
/// items, In and Out bars, and its events as `BinEvent`s.
///
/// - Enter and a double click open a bin or activate an item (as the List view).
/// - A drag from the space between tiles selects with a marquee.
/// - Drop onto a folder's center to move items into it. In User Order the edges still reorder tiles.
/// - F2 and `MediaBin::start_rename` open the caption's rename field (`Rename` on commit).
pub(super) fn icon_view<K, M>(ui: &mut Ui, input: ViewIn<'_, K, M>) -> ViewOut<K>
where
    K: TextureKey,
    M: BinModel<K> + ?Sized,
{
    let ViewIn {
        id,
        model,
        state,
        selection,
        held,
        thumbnails,
        words,
        collator,
        rename,
        hover_scrub,
        scrub,
        stack,
        open_how,
        payload,
        prefix,
        item_key,
        reveal,
        ..
    } = input;
    let (entries, user_order) = entries_of(model, state, collator);
    let searching = !state.search.trim().is_empty();
    let cards = Cards::new(model, entries);
    let mods = craft_ui::runtime::pointer::mods(ui.ctx());
    if let Some(key) = rename {
        request_rename(ui.ctx(), id, &key);
    }
    let accepts = |_: &ListDrag<K>, _: Option<&K>, _: usize| user_order;
    // A folder takes drops from this grid too. An empty view takes drops from elsewhere.
    let into_bin = |drag: &ListDrag<K>, at: &DropAt<K>| match at {
        DropAt::Onto(bin) => model.is_bin(bin) && !inside_any(model, bin, &drag.keys),
        DropAt::Gap { key, .. } => key.is_none(),
        _ => false,
    };
    // Files from the OS drop into a folder, or into the bin shown when the view is empty.
    let files_into_bin = |_: &OsFiles, at: &DropAt<K>| match at {
        DropAt::Onto(bin) => model.is_bin(bin),
        DropAt::Gap { key, .. } => key.is_none(),
        _ => false,
    };
    let facts = TileFacts { model, thumbnails, hover_scrub, scrub: scrub.as_ref(), words, env: Env::of(ui), zoom: state.settings.zoom as f32 };
    let empty = if searching { words.no_matches.clone() } else { words.empty.clone() };
    let grid = TileGrid::<K>::new(words.icon_view.clone())
        .id(id)
        .select(SelectMode::Multi)
        .marquee(true)
        .selection(selection)
        .caption(CaptionPlace::BelowInline)
        .aspect(ASPECT)
        .zoom(GridZoom::Fixed(state.settings.zoom))
        .rename(true)
        .deletable(true)
        .rows_stamp(stamp_of(state.shown.as_ref(), &state.search, state.settings.icon_sort.as_ref()))
        .empty(empty)
        .reorder(ReorderRule::new())
        .accepts(accepts)
        .takes_drop(DropKind::new(DropPlace::Onto, into_bin))
        .takes_drop(DropKind::new(DropPlace::Between, into_bin))
        .takes_drop(DropKind::new(DropPlace::Onto, files_into_bin))
        .takes_drop(DropKind::new(DropPlace::Between, files_into_bin));
    let grid = if let Some(payload) = payload { grid.carry(payload) } else { grid };
    let grid = if let Some(key) = reveal { grid.reveal(key) } else { grid };
    let out = grid.show_items(ui, &cards, &mut |key, _| {
        let tile = tile_of(&facts, key);
        if let (Some(prefix), Some(item_key)) = (prefix, item_key) {
            tile.automation_key(super::key(Some(prefix), &item_key(key)).unwrap())
        } else {
            tile
        }
    });

    let mut events: Vec<BinEvent<K>> = Vec::new();
    if let Some(drag) = craft_ui::runtime::drag::active::<ListDrag<K>>(ui.ctx()).filter(|drag| drag.list == id) {
        events.push(BinEvent::Drag((*drag).clone()));
    }
    for event in out.response.events {
        match event {
            CollectionEvent::Selection { change, .. } => events.push(BinEvent::Selection(change)),
            CollectionEvent::Activate(key) => {
                events.push(open_event(model, key, open_how.map_or_else(|| open_how_of(mods.cmd, mods.shift || mods.alt), |rule| rule(mods))))
            }
            CollectionEvent::EmptyContextMenu { at, .. } => events.push(BinEvent::BackgroundMenu(at)),
            CollectionEvent::EmptyActivated { .. } => events.push(BinEvent::BackgroundActivate),
            CollectionEvent::ContextMenu(request) => events.push(BinEvent::ContextMenu(request)),
            CollectionEvent::Delete(keys) => events.push(BinEvent::Remove(keys)),
            CollectionEvent::Reorder(edit) => events.extend(reorder_event(model, state.shown.as_ref(), searching, user_order, edit)),
            CollectionEvent::Dropped { at, payload, .. } => {
                let into = at.key().cloned().or_else(|| state.shown.clone());
                if let Some(items) = payload.get::<ListDrag<K>>().and_then(|drag| drop_items(model, into.as_ref(), &drag.keys)) {
                    events.push(BinEvent::Drop { items, into });
                } else if let Some(files) = payload.get::<OsFiles>() {
                    events.push(BinEvent::FilesDrop { files: (*files).clone(), into: files_into(model, &at, state.shown.as_ref()) });
                }
            }
            CollectionEvent::Rename(edit) => {
                events.extend(rename_event(&edit, |key| cards.keys.iter().position(|held| held == key).map(|at| cards.names[at].as_str())));
            }
            CollectionEvent::Item(key, TilePartEvent::Scrub(fraction)) if hover_scrub && !model.is_bin(&key) => {
                events.push(BinEvent::Scrub { key, fraction });
            }
            _ => {}
        }
    }
    if let Some(forward) = stack.filter(|_| user_order) {
        events.extend(stack_event(&cards.keys, &held.items, forward, None));
    }
    ViewOut { response: out.response.response, events, moving: None, menu: out.response.menu }
}
