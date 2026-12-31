//! The rows: the display order over the tree, the `List` wiring, and the mapping of the list's
//! events to the panel's.

mod map;
mod rows;

use map::map_events;
pub(in crate::ui::panel) use map::{commit_typed_rename, start_rename};
pub(in crate::ui::panel) use rows::{LayerRows, ToggleSweeps, reveal_plan, thumb_click_replaces_select};
use rows::{RevealPlan, list_selection};

use craft_behavior::keys::drop_operation;
use craft_behavior::{ColumnWidth, CopyKeys, DropOperation, IconId};
use craft_keymap::Mods;
use craft_ui::contract::{
    Bind, CollectionEvent, ColumnSpec, DropAt, DropKind, DropPlace, ListDrag, PendingDrop, Politeness, Props as _, RenameTab, ReorderMove,
    ReorderRule, RowAlign, Show as _, ShowCollection as _, ShowContainer as _, ToggleColumn, announce,
};
use craft_ui::display::Text;
use craft_ui::layout_components::Row;
use craft_ui::list::{HoverTint, List, SelectedTint, TreeLeaves};
use craft_ui::runtime::env::{Env, Label, with_env};
use egui::Ui;

use super::context::PanelContext;
use super::drag::{
    LayersDrag, accepted_layer_drop, accepts_drop, accepts_gap, accepts_part_drop, clip_cursor, host_drop_place, key_place, mask_release_event,
    only_on_top, own_mask, share_group,
};
use super::events::{LayerDrop, LayerMove, LayersEvent};
use super::row::{EYE, LOCK, NAME, build_row};
use super::{LayerRowLook, RenameOn, Session};
use crate::ui::tree::{LayerRowKey, LayerTree, sub_row_of};

/// What the rows' pass returns.
pub(super) struct BodyOutput<Id> {
    pub(super) events: Vec<LayersEvent<Id>>,
    pub(super) response: egui::Response,
    /// The layer move a release of the held rows would make, while the option to preview it is on.
    pub(super) drop_preview: Option<LayerMove<Id>>,
    /// The layer whose row the list shows hovered.
    pub(super) hovered: Option<Id>,
}

/// Shows the list over `rows` and maps what it reports.
pub(super) fn show_body<T: LayerTree>(
    ui: &mut Ui,
    cx: &PanelContext<'_, T>,
    rows: &LayerRows<'_, T>,
    session: &mut Session<T::Id>,
    reveal: &RevealPlan<T::Id>,
    no_matches_message: Option<(&Label, bool)>,
    lock_name: &Label,
) -> BodyOutput<T::Id> {
    let tree = cx.tree;
    let filtered = rows.filtered();
    // Where a drop finds its place by its neighbors alone.
    let relaxed = rows.flattened();
    let order = rows.keys();
    session.settle(&cx.selection.layers);
    let mut selection = list_selection(cx, session, order);
    // The reveal moves the lead, so a layer revealed with a sub-row of its own selected reveals that row.
    let reveal_key = reveal.target.clone().filter(|id| order.iter().any(|key| matches!(key, LayerRowKey::Layer(k) if k == id))).map(|id| {
        match &cx.selection.sub_row {
            Some(row) if *row.layer() == id && order.contains(row) => row.clone(),
            _ => LayerRowKey::Layer(id),
        }
    });

    let eye = cx.visibility_key.map_or(ToggleColumn::sweepable(), |key| ToggleColumn::sweepable().key(key));
    let mut columns = vec![ColumnSpec::toggle(EYE, Label::Empty, eye).icon(IconId::new("eye"))];
    if cx.lock_column {
        let lock = cx.lock_key.map_or(ToggleColumn::sweepable(), |key| ToggleColumn::sweepable().key(key));
        columns.push(ColumnSpec::toggle(LOCK, Label::Empty, lock).icon(IconId::new("lock")));
    }
    columns.push(ColumnSpec::new(NAME, Label::Empty, ColumnWidth::fill(1.0)));
    let parent_of = |id: &T::Id| tree.parent(id);
    let ctx = ui.ctx().clone();
    let (list_id, drag_copies) = (cx.list, cx.drag_copies);
    let host_place = |at: &DropAt<LayerRowKey<T::Id>>| host_drop_place(order, &parent_of, filtered, at);

    // The gap the list landed a copy in. It settles a gap, asks `accepts`, then `accepts_move`, and reports the drop in
    // the same pass; its move counts positions without the dragged rows, which a copy leaves in place. Only a pointer
    // copies, so a stacking key pressed during the drag, which asks both too, leaves the copy's gap alone.
    let (asked, gap) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    let needs_key_place = std::cell::Cell::new(false);
    // The accepted move of a stacking key: the list reports it in the same pass, and a flattened view places a key's move
    // by the moved layers' group and a pointer's by its neighbours.
    let keyed = std::cell::RefCell::new(None::<ReorderMove<LayerRowKey<T::Id>>>);
    let placed =
        |mv: &ReorderMove<LayerRowKey<T::Id>>, by_key: bool| accepted_layer_drop(tree, mv, order, gap.get(), (relaxed, by_key)).map(|(drop, _)| drop);
    let drop_of = |mv: &ReorderMove<LayerRowKey<T::Id>>| placed(mv, keyed.borrow().as_ref() == Some(mv));
    // The space below the rows is the bottom of the top level, except in a flattened view, whose drops land beside the
    // neighbouring listed layers wherever their groups are.
    let reorder = ReorderRule::new().into_groups();
    let reorder = if cx.drag_copies { reorder.copy_with(CopyKeys::Alt) } else { reorder };
    let mut list = List::new(cx.words.list.clone())
        .id(cx.list)
        .tree(true)
        .tree_leaves(cx.tree_leaves.unwrap_or(if cx.look == LayerRowLook::ColorBar { TreeLeaves::Aligned } else { TreeLeaves::Compact }))
        .reorder(if relaxed { reorder } else { reorder.below_rows_at_top_level() })
        .allow_empty(true)
        // Off, Cmd/Ctrl+A with the rows focused is the app's Select All (pixels), and letters are its keys.
        .select_all(cx.select_all)
        .type_ahead(cx.type_ahead)
        .deletable(cx.deletable)
        .focus_on_press(cx.focus_rows_on_press)
        .drag_scope(cx.drag_scope)
        // A filter lists layers without their groups, so the tree says which of them share one.
        .siblings(|a: &LayerRowKey<T::Id>, b: &LayerRowKey<T::Id>| share_group(tree, a, b))
        .drags_with(|grabbed: &LayerRowKey<T::Id>, row: &LayerRowKey<T::Id>| match (grabbed, row) {
            (LayerRowKey::Layer(grabbed), LayerRowKey::Layer(row)) => tree.drags_with(grabbed, row),
            _ => true,
        })
        // A right-click that leaves the selection leaves the keys on it too: Delete never takes a row it only had the menu of.
        .primary_picks(cx.primary_picks)
        .menu_moves_lead(!cx.primary_picks)
        .rename(true)
        .rename_ignores_down(cx.rename_ignores_down)
        .rename_plain_enter(cx.rename_plain_enter)
        .columns(columns)
        .selection(Bind::bound(&mut selection))
        .can_rename(|key| match key {
            LayerRowKey::Layer(id) => tree.info(id).renamable,
            sub => sub_row_of(tree, sub).is_some_and(|row| row.renamable),
        })
        .rename_draft(|key| key.is_layer().then(|| tree.info(key.layer()).rename_draft).flatten())
        .accepts(|drag: &ListDrag<LayerRowKey<T::Id>>, over, insert| {
            asked.set(insert);
            let accepts = accepts_gap(drag, rows, order, (over, insert));
            // Check a flattened key's redirected gap once the list supplies the move.
            let redirects = !accepts && relaxed && craft_ui::runtime::drag::judges_key(&ctx);
            needs_key_place.set(redirects);
            accepts || redirects
        })
        .accepts_move(|mv| {
            if mv.copy {
                gap.set(asked.get());
            }
            let by_key = craft_ui::runtime::drag::judges_key(&ctx);
            if by_key && needs_key_place.get() && key_place(tree, mv, order).is_none() {
                return false;
            }
            let accepts = accepts_drop(tree, mv, order, gap.get(), (relaxed, by_key), craft_ui::runtime::drag::drop_modifiers(&ctx));
            if by_key && accepts {
                keyed.replace(Some(mv.clone()));
            }
            accepts
        })
        .top_level_takes(|drag| relaxed || tree.top_level_takes(&drag.keys))
        .top_level_only(|drag| only_on_top(tree, &drag.keys))
        .drag_payload({
            let document = cx.document;
            move |drag: &ListDrag<LayerRowKey<T::Id>>| Some(LayersDrag::of_rows(drag, document))
        })
        .takes_drop({
            let (ctx, os) = (ctx.clone(), Env::of(ui).os);
            // The operation the list reports the drop with.
            let copies = move || drop_operation(os, craft_ui::runtime::drag::drop_modifiers(&ctx), CopyKeys::Alt) == DropOperation::Copy;
            DropKind::new(DropPlace::Onto, move |drag: &LayersDrag<T::Id>, at: &DropAt<LayerRowKey<T::Id>>| {
                (drag_copies || !copies()) && accepts_part_drop(tree, list_id, drag, at)
            })
        })
        .edge_press(Mods::ALT, |above: &LayerRowKey<T::Id>, below: &LayerRowKey<T::Id>| clip_cursor(tree, above, below));
    list = match cx.rename_on {
        RenameOn::Name => list.rename_column(NAME).rename_on_name_only(true),
        RenameOn::Column => list.rename_column(NAME),
        RenameOn::SlowClick => list.slow_click_rename(true),
    };
    list = list.rename_first_line(cx.rename_first_line);
    if let Some(units) = cx.rename_max_utf16_units {
        list = list.rename_max_utf16_units(units);
    }
    if cx.rename_tab_selects {
        list = list.rename_tab(|key| match key {
            LayerRowKey::Layer(id) => match tree.info(id) {
                info if !info.visible || info.dimmed => RenameTab::Skip,
                info if info.background => RenameTab::Select,
                info if info.renamable => RenameTab::Rename,
                _ => RenameTab::Skip,
            },
            sub => {
                let info = tree.info(sub.layer());
                if info.visible && !info.dimmed && sub_row_of(tree, sub).is_some_and(|row| row.renamable) {
                    RenameTab::Rename
                } else {
                    RenameTab::Skip
                }
            }
        });
    }
    if let Some(drops) = cx.drops {
        list = drops.kinds(list, &host_place);
    }
    if let Some(key) = reveal_key {
        list = list.reveal(key);
    }
    let mut hovered = None;
    // The rows shown while the panel's own mask thumbnail is dragged, to find the one under a release no target takes.
    let mask_drag = craft_ui::runtime::drag::active::<LayersDrag<T::Id>>(&ctx).is_some_and(|drag| own_mask(list_id, &drag).is_some());
    let mut mask_rows = Vec::new();
    let show_rows = |ui: &mut Ui| {
        list.show_items(ui, rows, &mut |key, item| {
            if item.row.hovered
                && let LayerRowKey::Layer(id) = key
            {
                hovered = Some(id.clone());
            }
            // The list may build a row more than once in a pass; the last build is where it shows.
            if mask_drag {
                mask_rows.retain(|(shown, _): &(LayerRowKey<T::Id>, egui::Rect)| shown != key);
                mask_rows.push((key.clone(), item.rect));
            }
            let (row, info) = build_row(cx, key);
            let row = row.cells(item.cells()).state(item.row.clone());
            let row = match rows.rows().get(item.at) {
                Some(shown) if shown.has_children => row.depth(shown.paint_depth).group(shown.open),
                Some(shown) => row.depth(shown.paint_depth),
                None => row,
            };
            match (cx.row, &info) {
                (Some(hook), Some(info)) => hook.change(key, info, row),
                _ => row,
            }
        })
    };
    // A host's tints (LayersPanel::hover_tint, LayersPanel::selected_tint) stand on the rows' scope alone: other lists in
    // the app keep the theme's fills. Without a tint the rows draw exactly as before.
    let out = match (cx.hover_tint, cx.selected_tint) {
        (None, None) => show_rows(ui),
        (hover, selected) => with_env(
            ui,
            |overrides| {
                if let Some(color) = hover {
                    overrides.values.set(HoverTint::new(color));
                }
                if let Some(color) = selected {
                    overrides.values.set(SelectedTint::new(color));
                }
            },
            show_rows,
        ),
    };

    // The memoized order is the only filtering truth. Keep the list present even with no
    // rows: it owns selection, keys, drops, focus and the empty-area menu. This nonallocating,
    // display-only layer uses its exact body rect, never the panel/header/footer bounds.
    let no_matches = filtered && order.is_empty();
    let became_empty = no_matches && !session.no_matches;
    session.no_matches = no_matches;
    if no_matches && let Some((message, filter_focused)) = no_matches_message {
        if became_empty && filter_focused {
            announce(ui.ctx(), message.resolved(&Env::of(ui).words).as_str().to_owned(), Politeness::Polite);
        }
        let clip = ui.clip_rect();
        let room = out.response.rect.intersect(clip);
        if room.is_positive() {
            ui.set_clip_rect(room);
            let _ = Row::new().id_salt(("no-matches-message", cx.list)).fill().align(RowAlign::Center).show_at(ui, room, |ui, _| {
                let _ = Text::new(message.clone()).show(ui);
            });
            ui.set_clip_rect(clip);
        }
    }

    let mut events: Vec<LayersEvent<T::Id>> = reveal.opens.iter().cloned().map(LayersEvent::Open).collect();
    // Only a pointer holds a drop open, also in a pass that a key moves rows in.
    let drop_preview = match &out.pending_drop {
        Some(PendingDrop::Reorder(mv)) if cx.options.preview_on_canvas_when_reordering => match placed(mv, false) {
            Some(LayerDrop::Layers(layers)) => Some(layers),
            _ => None,
        },
        _ => None,
    };
    let selection_changed = out.events.iter().any(|event| matches!(event, CollectionEvent::Selection { .. }));
    let list_events = out.events;
    let primary_click = ui.ctx().input(|input| input.pointer.primary_pressed() || input.pointer.primary_released());
    map_events(cx, order, &parent_of, &drop_of, filtered, lock_name, session, list_events, primary_click, &mut events);
    if mask_drag {
        // A row counts where it shows: inside the list and its clip.
        let shown = out.response.rect.intersect(ui.clip_rect());
        // A pass that sees no pointer in the window (it left, and a release there reaches no position) keeps no rows, so
        // such a release is over none. A touch lift or a pen leaving while pressed sends the release and the pointer's
        // departure together, which clears the position: a release with a position, after a pass that had the pointer in
        // the window, still counts as in it.
        let (now_in, released_at) = ctx.input(|input| {
            let released = input.events.iter().any(|event| matches!(event, egui::Event::PointerButton { pressed: false, .. }));
            (input.pointer.latest_pos().is_some(), released)
        });
        let in_window = now_in || (released_at && session.mask_pointer_in);
        session.mask_pointer_in = now_in;
        session.mask_rows =
            if in_window { mask_rows.into_iter().map(|(key, rect)| (key.layer().clone(), rect.intersect(shown))).collect() } else { Vec::new() };
    } else if !session.mask_rows.is_empty() {
        let layer = out.response.layer_id;
        // A release over a layer above the list, a floating area or a modal, is not over the rows under it.
        let released = craft_ui::runtime::drag::ended_with::<LayersDrag<T::Id>>(&ctx, layer).filter(|end| {
            let screen = ctx.layer_transform_to_global(layer).map_or(end.at, |map| map * end.at);
            ctx.layer_id_at(screen) == Some(layer)
        });
        events.extend(mask_release_event(list_id, released, &std::mem::take(&mut session.mask_rows)));
    }
    if selection_changed {
        let mut layers: Vec<T::Id> = Vec::new();
        for key in &selection.items {
            if !layers.contains(key.layer()) {
                layers.push(key.layer().clone());
            }
        }
        session.picked(layers, selection.anchor.as_ref().map(|key| key.layer().clone()));
    }
    BodyOutput { events, response: out.response, drop_preview, hovered }
}
