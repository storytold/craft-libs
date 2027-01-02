//! Maps the list's events to the panel's events.

use craft_behavior::{ColumnKey, DropOperation, EditEvent, Mixed, SelectionChange};
use craft_keymap::Mods;
use craft_ui::contract::{CollectionEvent, ContextMenuRequest, LeadSource, OpenChange, commit_rename, request_rename};
use craft_ui::list::{ListRow, RowEvent, ThumbTarget, TrailingPart};
use craft_ui::runtime::env::Label;
use egui::{Rect, Ui};
use std::sync::Arc;

use super::super::context::PanelContext;
use super::super::drag::{DropOf, LayersDrag, drop_event, host_drop_place, part_drop_event};
use super::super::events::{ActivateOn, LayerColumn, LayerSelect, LayerToggle, LayersEvent, MenuTarget};
use super::super::menu::{MenuAt, OpenMenu, eye_label_rows, shared_label};
use super::super::row::{EYE, FX_BADGE, FX_PART, LOCK_PART, NAME, OPTIONS_PART, REMOVE_PART};
use super::super::{CellMenu, Session};
use super::rows::{ToggleSweeps, thumb_click_replaces_select, thumb_part};
use crate::ui::sweep::{SweepOut, sweep_events};
use crate::ui::tree::{LayerPart, LayerRowKey, LayerTree, SubRowGroup, sub_row_of};

/// A thumbnail click the list reported: the row, the thumbnail, the modifiers held, the press count and the
/// thumbnail's rect in the rows' layer space.
type ThumbHit<K> = (LayerRowKey<K>, ThumbTarget, Mods, u32, Rect);

#[allow(clippy::too_many_arguments)]
pub(super) fn map_events<T: LayerTree>(
    cx: &PanelContext<'_, T>,
    order: &[LayerRowKey<T::Id>],
    parent_of: &dyn Fn(&T::Id) -> Option<T::Id>,
    drop_of: &DropOf<'_, T::Id>,
    filtered: bool,
    lock_name: &Label,
    session: &mut Session<T::Id>,
    list: Vec<CollectionEvent<LayerRowKey<T::Id>, RowEvent>>,
    primary_click: bool,
    events: &mut Vec<LayersEvent<T::Id>>,
) {
    let tree = cx.tree;
    let clicks: Vec<ThumbHit<T::Id>> = list
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Item(key, RowEvent::ThumbClicked { target, mods, clicks, rect, .. }) => {
                Some((key.clone(), *target, *mods, *clicks, *rect))
            }
            _ => None,
        })
        .collect();
    let mut used = vec![false; clicks.len()];
    let activated: Vec<LayerRowKey<T::Id>> = list
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Activate(key) => Some(key.clone()),
            _ => None,
        })
        .collect();

    let mut toggle_label: Arc<str> = Arc::from("");
    for event in list {
        match event {
            CollectionEvent::Selection { change, by, mods } => {
                // A set of one effects or Smart Filter row names that row; a set of several rows (Select All, a range)
                // names none, so it selects layers only; a toggle acts on its layer only.
                let (row, named, mapped) = match change {
                    SelectionChange::Set(keys) => (keys.last().cloned(), keys.len() == 1, SelectionChange::Set(layers_of(&keys))),
                    SelectionChange::Toggle(key) => (Some(key.clone()), false, SelectionChange::Toggle(key.layer().clone())),
                    SelectionChange::Clear => (None, false, SelectionChange::Clear),
                    _ => continue,
                };
                // The selection names the thumbnail part its click hit, a double click's included: a double click still
                // reports its activation below, and only a single click acts in place of the select.
                let mut part = None;
                if let Some(row) = &row
                    && let Some(at) = clicks.iter().enumerate().position(|(i, click)| click.0 == *row && !used[i])
                {
                    used[at] = true;
                    let (_, which, held, count, rect) = &clicks[at];
                    let info = tree.info(row.layer());
                    if row.is_layer() && info.is_mask_slot(*which) {
                        session.menu = Some(slot_menu(row, *rect));
                        continue;
                    }
                    part = thumb_part(row, &info, *which);
                    if let Some(hit) = part
                        && *count < 2
                        && thumb_click_replaces_select(hit, *held, &info)
                    {
                        events.push(LayersEvent::ThumbClick { layer: row.layer().clone(), part: hit, mods: *held });
                        continue;
                    }
                }
                let mut select = LayerSelect::new(mapped, part);
                select.mods = mods;
                // A pick by the pointer in a frame the primary button went down or up in is a row click; a right-click
                // and a marquee pick by the pointer too, without that button.
                select.click = by == LeadSource::Pointer && primary_click;
                if named && let Some(row) = &row {
                    select = select.on_row(row);
                }
                events.push(LayersEvent::Select(select));
            }
            // A click that ends with Shift or Cmd/Ctrl held is no plain click, and a click on the row's thumbnail has its
            // own event below.
            CollectionEvent::Picked { key: row, by: LeadSource::Pointer, mods }
                if cx.reselect_on_click && primary_click && !(mods.shift || mods.cmd) && !clicks.iter().any(|click| click.0 == row) =>
            {
                let mut select = LayerSelect::new(SelectionChange::Set(vec![row.layer().clone()]), None).on_row(&row).by_click();
                select.mods = mods;
                events.push(LayersEvent::Select(select));
            }
            // A double click on a thumbnail is reported once, by its own click.
            CollectionEvent::Activate(row) if clicks.iter().any(|click| click.0 == row && click.3 == 2) => {}
            CollectionEvent::Activate(row) => {
                let on = clicks
                    .iter()
                    .find(|click| click.0 == row)
                    .and_then(|click| thumb_part(&row, &tree.info(row.layer()), click.1))
                    .map_or(ActivateOn::Row, ActivateOn::Thumbnail);
                events.push(LayersEvent::Activate { row, on });
            }
            CollectionEvent::Open(change) => {
                if let LayerRowKey::Layer(id) = &change.key {
                    let mut open = OpenChange::new(id.clone(), change.open);
                    if change.all {
                        open = open.all();
                    }
                    events.push(LayersEvent::Open(open));
                }
            }
            CollectionEvent::ContextMenu(request) => {
                let layer = request.key.layer().clone();
                let row_menu = cx.cell_menu == CellMenu::Row;
                let eye = !row_menu && request.column.as_ref() == Some(&EYE) && matches!(request.key, LayerRowKey::Layer(_));
                let plain = row_menu || request.column.as_ref().is_none_or(|column| *column == NAME) || request.key.sub_row().is_some();
                let selected = cx.selection.layers.contains(&layer);
                if eye {
                    let rows = if selected { cx.selection.layers.clone() } else { vec![layer.clone()] };
                    let colored = eye_label_rows(tree, &layer, &rows);
                    let current = shared_label(tree, &colored);
                    session.menu = Some(OpenMenu::Eye { layer, rows, colored, current });
                } else if plain {
                    if !selected && !cx.primary_picks {
                        events.push(LayersEvent::Select(LayerSelect::new(SelectionChange::Set(vec![layer.clone()]), None).on_row(&request.key)));
                        session.picked(vec![layer.clone()], Some(layer));
                    }
                    let on_selection = selected && cx.selection.layers.len() > 1;
                    let target = row_menu_target(tree, &request, on_selection);
                    session.menu = Some(OpenMenu::Row { target, at: MenuAt::Point(request.at) });
                }
            }
            CollectionEvent::EdgePressed { above: LayerRowKey::Layer(upper), .. } => {
                let release = tree.info(&upper).clipped;
                events.push(LayersEvent::ClipLine { upper, release });
            }
            CollectionEvent::EmptyContextMenu { at, .. } => {
                session.menu = Some(OpenMenu::Row { target: MenuTarget::new(None), at: MenuAt::Point(at) });
            }
            CollectionEvent::Reorder(edit) => events.extend(drop_event(edit, drop_of)),
            CollectionEvent::Dropped { at, op, payload, .. } => match payload.get::<LayersDrag<T::Id>>() {
                Some(drag) => events.extend(part_drop_event(cx.list, drag, &at, op, Arc::from(cx.words.list.as_str()))),
                // Only the host's payload type is taken besides the panel's own drag.
                None => {
                    if let Some((target, position)) = host_drop_place(order, parent_of, filtered, &at) {
                        events.push(LayersEvent::host_drop(payload, target, position, op == DropOperation::Copy));
                    }
                }
            },
            CollectionEvent::Delete(keys) => events.push(LayersEvent::Delete(keys)),
            CollectionEvent::Toggle(edit) => toggle_events(edit, session.sweeps_for(cx.look, cx.eye_alt), &mut toggle_label, events),
            CollectionEvent::Rename(EditEvent::Begin { before: Mixed::Same(opened), .. }) => session.rename_opened = Some(opened.name),
            CollectionEvent::Rename(EditEvent::Cancel { .. }) => session.rename_opened = None,
            CollectionEvent::Rename(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => {
                // The tree may have changed the name or the draft since the field opened.
                let opened = session.rename_opened.clone();
                // The name a typed one must differ from, and whether the row may go without one.
                let current = match &after.key {
                    LayerRowKey::Layer(id) => {
                        let info = tree.info(id);
                        Some((opened.clone().filter(|_| info.rename_draft.is_some()).unwrap_or(info.name), info.name_optional))
                    }
                    sub => sub_row_of(tree, sub).map(|row| (row.label, false)),
                };
                if let Some((current, optional)) = current
                    && (optional || !after.name.is_empty())
                    && opened.is_none_or(|opened| after.name != opened)
                    && after.name != current
                {
                    // After Shift+Enter the field stays open, and the next name is compared with this one.
                    session.rename_opened = Some(after.name.clone());
                    events.push(LayersEvent::Rename { row: after.key.clone(), text: after.name.clone() });
                }
            }
            CollectionEvent::Item(row, RowEvent::LinkToggled { thumb, linked, .. }) => {
                let info = tree.info(row.layer());
                if let Some(part) = info.thumb_shows(ThumbTarget::Extra(thumb)).filter(|part| info.masks.iter().any(|mask| mask.part == *part)) {
                    events.push(LayersEvent::MaskLink { layer: row.layer().clone(), part, linked });
                }
            }
            CollectionEvent::Item(row, RowEvent::Trailing { part, mods, clicks, source, .. }) => {
                events.extend(trailing_event(tree, lock_name, row, part, mods, clicks, source));
            }
            _ => {}
        }
    }
    thumb_clicks(tree, session, &clicks, &used, &activated, events);
}

/// The event of a click on the trailing part `part` of the row `row`, with the modifiers `mods` held, the press
/// count `clicks` and the activation's `source`; `None` for a part that reports nothing.
fn trailing_event<T: LayerTree>(
    tree: &T,
    lock_name: &Label,
    row: LayerRowKey<T::Id>,
    part: TrailingPart,
    mods: Mods,
    clicks: u32,
    source: craft_ui::runtime::commands::FireSource,
) -> Option<LayersEvent<T::Id>> {
    let layer = row.layer().clone();
    match part {
        part if part == craft_ui::list::TrailingPart::new(LOCK_PART) => {
            let unlock = EditEvent::set(Mixed::Same(true), false, Arc::from(lock_name.as_str()), None);
            Some(LayersEvent::Toggle(LayerToggle::new(vec![row], LayerColumn::Lock, unlock)))
        }
        part if part == craft_ui::list::TrailingPart::new(FX_PART) => {
            let open = tree.sub_rows_open(&layer, SubRowGroup::Effects);
            Some(LayersEvent::FxOpen { open: !open, layer, all: mods.alt })
        }
        // The Blending Options open on a double click, as Photoshop's do, or on any non-pointer activation.
        part if part == craft_ui::list::TrailingPart::new(OPTIONS_PART)
            && (clicks == 2 || source != craft_ui::runtime::commands::FireSource::Pointer) =>
        {
            Some(LayersEvent::Activate { row, on: ActivateOn::Options })
        }
        // A sub-row's remove part deletes that row, whether or not Delete is on for the rows.
        part if part == craft_ui::list::TrailingPart::new(REMOVE_PART) => Some(LayersEvent::Delete(vec![row])),
        _ => None,
    }
}

/// The events of the thumbnail clicks `clicks` after the list's other events: `used` marks the clicks a selection
/// already took, and `activated` the rows the list activated.
fn thumb_clicks<T: LayerTree>(
    tree: &T,
    session: &mut Session<T::Id>,
    clicks: &[ThumbHit<T::Id>],
    used: &[bool],
    activated: &[LayerRowKey<T::Id>],
    events: &mut Vec<LayersEvent<T::Id>>,
) {
    // A thumbnail's double click activates it; any other click that selected nothing new still acts.
    for (i, (row, target, mods, count, rect)) in clicks.iter().enumerate() {
        if (used[i] && *count != 2) || (*count < 2 && activated.contains(row)) {
            continue;
        }
        let info = tree.info(row.layer());
        if row.is_layer() && info.is_mask_slot(*target) {
            session.menu = Some(slot_menu(row, *rect));
            continue;
        }
        let part = thumb_part(row, &info, *target);
        if *count == 2 {
            events.push(LayersEvent::Activate { row: row.clone(), on: part.map_or(ActivateOn::Row, ActivateOn::Thumbnail) });
            continue;
        }
        events.push(match part {
            Some(part) if thumb_click_replaces_select(part, *mods, &info) => {
                LayersEvent::ThumbClick { layer: row.layer().clone(), part, mods: *mods }
            }
            _ => {
                let mut select = LayerSelect::new(SelectionChange::Set(vec![row.layer().clone()]), part).on_row(row).by_click();
                select.mods = *mods;
                LayersEvent::Select(select)
            }
        });
    }
}

/// The row menu a click on the empty mask slot of the layer row `row` opens in place of a selection: the menu of the
/// layer mask the slot adds, hung under the slot's rect `slot`, as the menu of a thumbnail is.
fn slot_menu<Id: Clone>(row: &LayerRowKey<Id>, slot: Rect) -> OpenMenu<Id> {
    let target = MenuTarget { part: Some(LayerPart::LayerMask), ..MenuTarget::new(Some(row.clone())) };
    OpenMenu::Row { target, at: MenuAt::Slot(slot) }
}

/// The row menu's target for a right-click `request` on a row: the thumbnail it landed on opens the menu for what it
/// shows (a mask), and the `fx` badge and a group's disclosure triangle are told apart from the row. A layer row's
/// kind glyph stands in for its thumbnail (No Thumbnails, a row without a picture) and opens the thumbnail's menu
/// (photocraft#23461).
fn row_menu_target<T: LayerTree>(tree: &T, request: &ContextMenuRequest<LayerRowKey<T::Id>>, on_selection: bool) -> MenuTarget<T::Id> {
    let layer_row = matches!(request.key, LayerRowKey::Layer(_));
    let which = request.part.and_then(ThumbTarget::of_part);
    let which = which.or_else(|| (layer_row && request.part == Some(ListRow::icon_part())).then_some(ThumbTarget::First));
    let part = which.and_then(|which| thumb_part(&request.key, &tree.info(request.key.layer()), which));
    let on_effects_badge = layer_row && request.part == Some(TrailingPart::new(FX_BADGE).part());
    let on_disclosure = layer_row && request.part == Some(ListRow::disclosure_part());
    MenuTarget { row: Some(request.key.clone()), part, on_effects_badge, on_disclosure, on_selection }
}

fn layers_of<Id: Clone + PartialEq>(keys: &[LayerRowKey<Id>]) -> Vec<Id> {
    let mut layers: Vec<Id> = Vec::new();
    for key in keys {
        if !layers.contains(key.layer()) {
            layers.push(key.layer().clone());
        }
    }
    layers
}

fn column_of(column: &ColumnKey) -> LayerColumn {
    if *column == EYE { LayerColumn::Visibility } else { LayerColumn::Lock }
}

/// The layers panel's toggle events, as [`sweep_events`] groups them: the eye and lock columns are sweeps of one
/// column each.
impl<Id: Clone + PartialEq> SweepOut<LayerRowKey<Id>, LayerColumn> for Vec<LayersEvent<Id>> {
    fn last_toggle(&mut self) -> Option<(LayerColumn, &EditEvent<bool>, &mut Vec<LayerRowKey<Id>>)> {
        match self.last_mut() {
            Some(LayersEvent::Toggle(toggle)) => Some((toggle.column, &toggle.edit, &mut toggle.rows)),
            _ => None,
        }
    }

    fn push_toggle(&mut self, rows: Vec<LayerRowKey<Id>>, column: LayerColumn, edit: EditEvent<bool>) {
        self.push(LayersEvent::Toggle(LayerToggle::new(rows, column, edit)));
    }

    fn show_only(&mut self, key: LayerRowKey<Id>) {
        self.push(LayersEvent::ShowOnly(key));
    }

    fn undo_show_only(&mut self, key: LayerRowKey<Id>) {
        self.push(LayersEvent::UndoShowOnly(key));
    }

    fn claimed(&mut self, key: LayerRowKey<Id>, column: LayerColumn, mods: Mods) {
        self.push(LayersEvent::cell_click(key, column, mods));
    }
}

/// The cells of an eye or lock sweep as events: the column the edit names, then [`sweep_events`] for the rules.
fn toggle_events<Id: Clone + PartialEq>(
    edit: EditEvent<craft_ui::contract::ToggleEdit<LayerRowKey<Id>>>,
    sweeps: &mut ToggleSweeps,
    label: &mut Arc<str>,
    events: &mut Vec<LayersEvent<Id>>,
) {
    let column = match &edit {
        EditEvent::Update { value: cell, .. } | EditEvent::Set { after: cell, .. } | EditEvent::Commit { after: cell, .. } => column_of(&cell.column),
        EditEvent::Begin { before: Mixed::Same(cell), .. } | EditEvent::Cancel { before: Some(Mixed::Same(cell)), .. } => column_of(&cell.column),
        _ => return,
    };
    sweep_events(sweeps.of(column), column, edit, label, events);
}

/// Opens the rename field of the row `row` in the list `list`; the list drops a request for a row it does not show.
pub(in crate::ui::panel) fn start_rename<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(ui: &Ui, list: egui::Id, row: &LayerRowKey<K>) {
    request_rename(ui.ctx(), list, row);
}

/// Ends the open rename in the list `list` with its typed name; nothing while no rename is open.
pub(in crate::ui::panel) fn commit_typed_rename<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(ui: &Ui, list: egui::Id) {
    commit_rename::<LayerRowKey<K>>(ui.ctx(), list);
}
