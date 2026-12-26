//! The Freeform view: the cards at the host's positions, shown by `FreeBin`.

use craft_ui::contract::{CollectionEvent, ListDrag, OsFiles, Props as _, SelectMode, ShowCollection as _, request_rename};
use craft_ui::primitives::textures::TextureKey;
use craft_ui::tile_grid::{CaptionPlace, TilePartEvent};
use egui::Ui;

use super::icon::{ASPECT, Cards, TileFacts, entries_of, stamp_of, tile_of};
use super::list::{drop_items, files_into, open_event, open_how_of, rename_event};
use super::{BinEvent, BinModel, ViewIn, ViewOut};
use crate::ui::freebin::{FreeBin, FreeformCard};

/// The size of the stack `key` leads: the cards sharing its stack, when it is the first of them.
fn stack_led_by<K: PartialEq>(cards: &[FreeformCard<K>], key: &K) -> Option<usize> {
    let card = cards.iter().find(|card| card.key == *key)?;
    let stack = card.stack?;
    let mut sharing = cards.iter().filter(|other| other.stack == Some(stack));
    let first = sharing.next()?;
    let count = 1 + sharing.count();
    (first.key == *key && count > 1).then_some(count)
}

/// Draws the Freeform view: a `FreeBin` of the shown bin's tiles, built as the Icon view builds them, at the
/// positions of `cards`; a card without a place flows. Placement, moves with stacks, nudges, the marquee and
/// Escape are the collection's; this view maps its output to `BinEvent`s.
pub(super) fn free_view<K, M>(ui: &mut Ui, input: ViewIn<'_, K, M>, cards: &[FreeformCard<K>], snap: Option<f32>) -> ViewOut<K>
where
    K: TextureKey,
    M: BinModel<K> + ?Sized,
{
    let ViewIn {
        id,
        model,
        state,
        selection,
        thumbnails,
        words,
        collator,
        rename,
        hover_scrub,
        scrub,
        moving,
        open_how,
        payload,
        grid,
        card_size,
        placement,
        drag_selection,
        prefix,
        item_key,
        reveal,
        ..
    } = input;
    let (entries, _) = entries_of(model, state, collator);
    let searching = !state.search.trim().is_empty();
    let mut shown = Cards::new(model, entries);
    // Cards paint in display order: a stack's first card comes after the rest, so it lies on top with its count.
    if !searching {
        let mut order: Vec<usize> = (0..shown.keys.len()).collect();
        order.sort_by_key(|at| stack_led_by(cards, &shown.keys[*at]).is_some());
        shown = Cards {
            model,
            keys: order.iter().map(|at| shown.keys[*at].clone()).collect(),
            names: order.iter().map(|at| shown.names[*at].clone()).collect(),
        };
    }
    let mods = craft_ui::runtime::pointer::mods(ui.ctx());
    if let Some(key) = rename {
        request_rename(ui.ctx(), id, &key);
    }
    let drop_into = |key: &K| model.is_bin(key);
    let facts = TileFacts {
        model,
        thumbnails,
        hover_scrub,
        scrub: scrub.as_ref(),
        words,
        env: craft_ui::runtime::env::Env::of(ui),
        zoom: state.settings.zoom as f32,
    };
    let empty = if searching { words.no_matches.clone() } else { words.empty.clone() };
    let bin = FreeBin::<K>::new(words.freeform_view.clone(), cards)
        .id(id)
        .select(SelectMode::Multi)
        .selection(selection)
        .zoom(state.settings.zoom as f32)
        .placement(placement)
        .drag_selection(drag_selection)
        .aspect(ASPECT)
        .flow_all(searching)
        .caption(CaptionPlace::BelowInline)
        .drop_into(drop_into)
        .rename(true)
        .deletable(true)
        .rows_stamp(stamp_of(state.shown.as_ref(), &state.search, state.settings.icon_sort.as_ref()))
        .empty(empty);
    let bin = if let Some(step) = snap { bin.snap(step) } else { bin };
    let bin = if let Some(step) = grid { bin.grid(step) } else { bin };
    let bin = if let Some(side) = card_size { bin.card_size(side) } else { bin };
    let bin = if let Some(payload) = payload { bin.carry(payload) } else { bin };
    let bin = if let Some(key) = reveal { bin.reveal(key) } else { bin };
    let bin = if let Some(key) = super::key(prefix, "freeform") { bin.automation_key(key) } else { bin };
    let bin = if let Some(live) = moving { bin.moving(live) } else { bin };
    let out = bin.show_items(ui, &shown, &mut |key, _| {
        let tile = tile_of(&facts, key);
        let tile = if let (Some(prefix), Some(item_key)) = (prefix, item_key) {
            tile.automation_key(super::key(Some(prefix), &item_key(key)).unwrap())
        } else {
            tile
        };
        match stack_led_by(cards, key) {
            Some(count) => tile.stack(count),
            None => tile,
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
            CollectionEvent::Dropped { at, payload, .. } => {
                let into = at.key().cloned().or_else(|| state.shown.clone());
                if let Some(items) = payload.get::<ListDrag<K>>().and_then(|drag| drop_items(model, into.as_ref(), &drag.keys)) {
                    events.push(BinEvent::Drop { items, into });
                } else if let Some(files) = payload.get::<OsFiles>() {
                    events.push(BinEvent::FilesDrop { files: (*files).clone(), into: files_into(model, &at, state.shown.as_ref()) });
                }
            }
            CollectionEvent::Rename(edit) => {
                events.extend(rename_event(&edit, |key| shown.keys.iter().position(|held| held == key).map(|at| shown.names[at].as_str())));
            }
            CollectionEvent::Item(key, TilePartEvent::Scrub(fraction)) if hover_scrub && !model.is_bin(&key) => {
                events.push(BinEvent::Scrub { key, fraction });
            }
            _ => {}
        }
    }
    let moving = out.moving;
    if !out.moved.is_empty() {
        let (keys, to): (Vec<K>, Vec<egui::Vec2>) = out.moved.into_iter().unzip();
        // A local drag moves its cards with the pointer. Look through those cards
        // to the stationary folder underneath, using the release before snapping.
        let target = out
            .move_release
            .filter(|pos| out.response.response.interact_rect.contains(*pos))
            .and_then(|pos| out.response.shown.iter().rev().find(|row| row.rect.contains(pos) && !keys.contains(&row.key)));
        if let Some(row) = target.filter(|row| model.is_bin(&row.key)) {
            if let Some(items) = drop_items(model, Some(&row.key), &keys) {
                events.push(BinEvent::Drop { items, into: Some(row.key.clone()) });
            }
        } else {
            events.push(BinEvent::FreeformMoved { keys, to });
        }
    }
    if let Some(drag) = out.dropped_on_background
        && let Some(items) = drop_items(model, state.shown.as_ref(), &drag.keys)
    {
        events.push(BinEvent::Drop { items, into: None });
    }
    ViewOut { response: out.response.response, events, moving, menu: out.response.menu }
}
