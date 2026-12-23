//! `LayersPanel` over an app with rules of its own: what it is asked, what it keeps of a pick, and what its rows say.

use craft_behavior::SelectionChange;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::{LayersOptions, LayersSettings};
use craft_layers::ui::panel::{CellMenu, LayerDrop, LayerMove, LayerPosition, LayersEvent, LayersPanel, RenameOn};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerSelection, MaskInfo};
use craft_ui::contract::{DragScope, Entry, Tracked};
use craft_ui::list::{ThumbSize, TreeLeaves};
use craft_ui::menu::MenuRow;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Events = Rc<RefCell<Vec<LayersEvent<u32>>>>;

/// The panel over `tree` with the options `set` gives it. The selection stays the tree's own.
fn rig(tree: FakeLayers, set: impl for<'a> Fn(LayersPanel<'a, FakeLayers>) -> LayersPanel<'a, FakeLayers> + 'static) -> (Fixture, Events) {
    let (tree, events) = (Tracked::new(tree), Events::default());
    let sink = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| sink.borrow_mut().extend(set(LayersPanel::new(&tree)).show(ui).events));
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    (fixture, events)
}

/// Two groups, "One" with a, b and c and "Two" with d and e, all open.
fn groups() -> (FakeLayers, [u32; 7]) {
    let mut tree = FakeLayers::default();
    let one = tree.add(None, LayerInfo::new("One", LayerKind::Group), true);
    let [a, b, c] = ["a", "b", "c"].map(|name| tree.add(Some(one), LayerInfo::new(name, LayerKind::Pixel), false));
    let two = tree.add(None, LayerInfo::new("Two", LayerKind::Group), true);
    let [d, e] = ["d", "e"].map(|name| tree.add(Some(two), LayerInfo::new(name, LayerKind::Pixel), false));
    (tree, [one, a, b, c, two, d, e])
}

fn select(tree: &mut FakeLayers, layers: &[u32]) {
    tree.selection = LayerSelection::new(layers.to_vec(), layers.last().copied(), LayerPart::Pixels);
}

fn name(fixture: &Fixture, text: &str) -> Pos2 {
    fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect.center()).unwrap_or_else(|| panic!("{text:?} is painted"))
}

/// Presses the row named `from` and holds it over the top edge of the row named `to`.
fn drag_over(fixture: &mut Fixture, from: &str, to: &str) -> Pos2 {
    let from = name(fixture, from);
    let row = fixture.by_label(to).expect("the target row has a node").rect;
    let to = Pos2::new(from.x, row.top() + 1.0);
    fixture.frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(from + Vec2::new(0.0, 8.0))]).frame(vec![pointer::moved(to)]).frame(vec![pointer::moved(to)]);
    to
}

fn moves(events: &Events) -> Vec<LayerMove<u32>> {
    let events = std::mem::take(&mut *events.borrow_mut());
    let drops = events.into_iter().filter_map(|event| match event {
        LayersEvent::Drop(edit) => edit.value().cloned(),
        _ => None,
    });
    drops.filter_map(|drop| if let LayerDrop::Layers(layers) = drop { Some(layers) } else { None }).collect()
}

/// A stacking key pressed in the pass that delivers a drop is judged with its own modifiers, and the drop with those of
/// its release: here only the key holds the Cmd/Ctrl that the group it moves in asks for.
#[trial]
fn a_stacking_key_beside_a_delivered_drop_keeps_its_own_modifiers() {
    let (mut tree, [one, _, b, _, _, _, e]) = groups();
    select(&mut tree, &[b]);
    tree.needs_cmd = Some(one);
    let (mut fixture, events) = rig(tree, |panel| panel);
    let at = name(&fixture, "b");
    fixture.click_at(at).idle(40);
    let to = drag_over(&mut fixture, "b", "e");
    fixture.frame(vec![pointer::release(to)]);
    fixture.key(Key::CloseBracket, Modifiers::COMMAND).idle(2);
    let moved: Vec<_> = moves(&events).into_iter().map(|mv| (mv.layers, mv.target, mv.position)).collect();
    let (dropped, raised) = ((vec![b], e, LayerPosition::Before), (vec![b], one, LayerPosition::Into));
    assert_eq!(moved, [dropped, raised]);
}

/// An app that selects only the top-level layers of a picked range keeps the range's start for the next Shift click.
#[trial]
fn a_shift_range_keeps_its_start_when_the_app_keeps_part_of_it() {
    let (mut tree, [one, .., two, _, _]) = groups();
    let [three, four] = ["Three", "Four"].map(|name| tree.add(None, LayerInfo::new(name, LayerKind::Group), false));
    let tops = [one, two, three, four];
    let tree = Rc::new(RefCell::new(Tracked::new(tree)));
    let shared = Rc::clone(&tree);
    let mut fixture = Fixture::new(move |ui| {
        let mut tree = shared.borrow_mut();
        for event in LayersPanel::new(&tree).show(ui).events {
            if let LayersEvent::Select(picked) = event
                && let SelectionChange::Set(mut layers) = picked.change
            {
                layers.retain(|layer| tops.contains(layer));
                select(&mut tree, &layers);
            }
        }
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    for (held, row, picked) in [
        (Modifiers::NONE, "One", &tops[..1]),
        (Modifiers::SHIFT, "Three", &tops[..3]),
        (Modifiers::SHIFT, "Four", &tops[..4]),
        (Modifiers::SHIFT, "Two", &tops[..2]),
    ] {
        let at = name(&fixture, row);
        fixture.advance(1.0).hold(held).click_at(at).settle();
        let mut selected = tree.borrow().selection.layers.clone();
        selected.sort_unstable();
        let mut picked = picked.to_vec();
        picked.sort_unstable();
        assert_eq!(selected, picked, "{row}");
    }
}

/// A row's description names the targeted part where there is one to tell apart: a picture the row shows, or a mask.
#[trial]
fn a_row_without_a_picture_or_a_mask_names_no_target() {
    for (size, thumbnail, mask, named) in [
        (ThumbSize::Medium, true, false, true),
        (ThumbSize::None, true, false, false),
        (ThumbSize::Medium, false, false, false),
        (ThumbSize::None, true, true, true),
    ] {
        let mut tree = FakeLayers::default();
        let mut info = LayerInfo::new("Art", LayerKind::Pixel);
        info.thumbnail = thumbnail;
        if mask {
            info.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true));
        }
        let id = tree.add(None, info, false);
        select(&mut tree, &[id]);
        let mut options = LayersOptions::default();
        options.thumbnail_size = size;
        let mut settings = LayersSettings::default();
        settings.options = options;
        let tree = Tracked::new(tree);
        let mut fixture = Fixture::new(move |ui| drop(LayersPanel::new(&tree).settings(&settings).show(ui)));
        fixture.room(Vec2::new(420.0, 560.0));
        fixture.settle();
        let node = fixture.by_label("Art").expect("the row has a node").node;
        let said = fixture.tree().description_of(node).unwrap_or_default().to_owned();
        assert_eq!(said.contains("pixels targeted"), named, "{size:?}, thumbnail {thumbnail}, mask {mask}: {said}");
    }
}

/// With the lock column on, a locked row has no second lock at its end.
#[trial]
fn the_lock_column_replaces_the_lock_at_the_rows_end() {
    for column in [true, false] {
        let mut tree = FakeLayers::default();
        let mut info = LayerInfo::new("Plate", LayerKind::Layer);
        info.locks.all = true;
        tree.add(None, info, false);
        let (fixture, _) = rig(tree, move |panel| panel.lock_column(column));
        assert_eq!((fixture.by_label("Unlock Plate").is_some(), fixture.by_label("Lock Plate").is_some()), (!column, column));
    }
}

/// `DragScope::Siblings` drags the selected layers of the grabbed layer's group; the default drags the selection.
#[trial]
fn a_sibling_drag_leaves_the_other_groups_layers() {
    for (scope, siblings_only) in [(DragScope::Siblings, true), (DragScope::Selection, false)] {
        let (mut tree, [_, a, _, c, _, d, _]) = groups();
        select(&mut tree, &[a, c, d]);
        let (mut fixture, events) = rig(tree, move |panel| panel.drag_scope(scope));
        let to = drag_over(&mut fixture, "c", "Two");
        fixture.frame(vec![pointer::release(to)]).idle(2);
        let carried = if siblings_only { vec![a, c] } else { vec![a, c, d] };
        assert_eq!(moves(&events).into_iter().map(|mv| mv.layers).collect::<Vec<_>>(), [carried], "{scope:?}");
    }
}

/// A stacking key moves the selection; with `DragScope::Siblings` the selected layers of its row's group, as a drag.
#[trial]
fn a_stacking_key_follows_the_sibling_scope() {
    for (scope, moved) in [(DragScope::Siblings, vec!["b"]), (DragScope::Grabbed, vec!["b", "e"]), (DragScope::Selection, vec!["b", "e"])] {
        let (mut tree, [_, _, b, _, _, _, e]) = groups();
        select(&mut tree, &[e, b]);
        let (mut fixture, events) = rig(tree, move |panel| panel.drag_scope(scope));
        let at = name(&fixture, "b");
        fixture.click_at(at).idle(40);
        events.borrow_mut().clear();
        fixture.key(Key::CloseBracket, Modifiers::COMMAND).idle(2);
        let named = |layer: u32| if layer == b { "b" } else { "e" };
        let layers: Vec<Vec<&str>> = moves(&events).into_iter().map(|mv| mv.layers.into_iter().map(named).collect()).collect();
        assert_eq!(layers, [moved], "{scope:?}");
    }
}

/// Alt copies the dragged layers unless the app turned copying off, where such a drop does nothing.
#[trial]
fn alt_copies_only_where_the_app_lets_a_drag_copy() {
    for copies in [true, false] {
        let (mut tree, [_, a, ..]) = groups();
        select(&mut tree, &[a]);
        let (mut fixture, events) = rig(tree, move |panel| panel.drag_copies(copies));
        fixture.hold(Modifiers::ALT);
        let to = drag_over(&mut fixture, "a", "Two");
        fixture.frame_held(vec![pointer::release(to)]).idle(2);
        let reported = if copies { vec![true] } else { vec![] };
        assert_eq!(moves(&events).into_iter().map(|mv| mv.copy).collect::<Vec<_>>(), reported);
    }
}

fn field_open(fixture: &Fixture) -> bool {
    !fixture.by_role(Role::TEXT_INPUT).is_empty()
}

/// With `RenameOn::SlowClick` a second click on the selected row's name renames after the double-click interval, and a
/// double click there activates the row and renames nothing.
#[trial]
fn a_slow_second_click_renames_and_a_double_click_activates() {
    let rig = || {
        let (mut tree, [_, a, ..]) = groups();
        select(&mut tree, &[a]);
        rig(tree, |panel| panel.rename_on(RenameOn::SlowClick))
    };
    let (mut fixture, _) = rig();
    let at = name(&fixture, "a");
    fixture.click_at(at);
    assert!(!field_open(&fixture), "the rename waits for the double-click interval");
    fixture.advance(1.0).idle(2);
    assert!(field_open(&fixture), "a slow click on the selected name renames it");

    let (mut fixture, events) = rig();
    fixture.click_at(at).click_at(at);
    fixture.advance(1.0).idle(2);
    assert!(!field_open(&fixture), "a double click opens no rename");
    assert!(events.borrow().iter().any(|event| matches!(event, LayersEvent::Activate { .. })), "it activates the row");
}

fn renames(events: &Events) -> Vec<String> {
    let events = std::mem::take(&mut *events.borrow_mut());
    events.into_iter().filter_map(|event| if let LayersEvent::Rename { text, .. } = event { Some(text) } else { None }).collect()
}

/// An unnamed layer's rename opens with its draft: left as it is it renames nothing. A cleared field takes the name off
/// a layer that may go without one, and renames nothing on any other.
#[trial]
fn a_rename_opens_with_the_draft_and_clears_only_an_optional_name() {
    for (optional, typed, reported) in
        [(true, None, vec![]), (true, Some(""), vec![""]), (false, Some(""), vec![]), (false, Some("Box"), vec!["Box"])]
    {
        let mut tree = FakeLayers::default();
        let mut info = LayerInfo::new("<rectangle>", LayerKind::Object);
        info.rename_draft = Some(String::from("rectangle"));
        info.name_optional = optional;
        let id = tree.add(None, info, false);
        select(&mut tree, &[id]);
        let (mut fixture, events) = rig(tree, |panel| panel.rename_on(RenameOn::Column));
        let at = name(&fixture, "<rectangle>");
        fixture.click_at(at).click_at(at).settle();
        assert!(fixture.texts().iter().any(|run| run.text == "rectangle"), "the field opens with the draft");
        if let Some(typed) = typed {
            fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE);
            if !typed.is_empty() {
                fixture.type_text(typed);
            }
        }
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(renames(&events), reported, "optional {optional}, typed {typed:?}");
    }
}

/// Enter on a draft nobody edited renames nothing, also when it has spaces around it; taking those spaces off is a rename.
#[trial]
fn an_unedited_draft_with_outer_spaces_renames_nothing() {
    for (typed, renamed) in [(None, vec![]), (Some("Box"), vec!["Box"])] {
        let mut tree = FakeLayers::default();
        let mut info = LayerInfo::new("Box", LayerKind::Object);
        info.rename_draft = Some(String::from("  Box "));
        let id = tree.add(None, info, false);
        select(&mut tree, &[id]);
        let (mut fixture, events) = rig(tree, |panel| panel);
        let at = name(&fixture, "Box");
        fixture.click_at(at).click_at(at).settle();
        assert!(field_open(&fixture));
        if let Some(typed) = typed {
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed);
        }
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(renames(&events), renamed, "typed {typed:?}");
    }
}

/// A right-click outside the selection selects its row, unless only primary presses pick.
#[trial]
fn a_right_click_selects_unless_only_primary_presses_pick() {
    for primary_only in [true, false] {
        let (mut tree, [_, a, ..]) = groups();
        select(&mut tree, &[a]);
        let (mut fixture, events) = rig(tree, move |panel| panel.primary_picks(primary_only));
        let at = name(&fixture, "e");
        fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]).idle(2);
        let selects = events.borrow().iter().any(|event| matches!(event, LayersEvent::Select(_)));
        assert_eq!(selects, !primary_only);
    }
}

/// `CellMenu::Row` opens the row's menu from the eye and the lock as from the name, with the same selection rule; without
/// a row menu nothing opens. By default the eye has the panel's own menu and the lock none.
#[trial]
fn a_right_click_on_an_eye_or_lock_opens_the_menu_the_app_picked() {
    for (menu, column, has_row_menu, opens) in [
        (CellMenu::Shared, "Visibility", true, Some("Hide this layer")),
        (CellMenu::Shared, "Lock", true, None),
        (CellMenu::Row, "Visibility", true, Some("Menu of e")),
        (CellMenu::Row, "Lock", true, Some("Menu of e")),
        (CellMenu::Row, "Visibility", false, None),
        (CellMenu::Row, "Lock", false, None),
    ] {
        for primary_only in [true, false] {
            let (mut tree, [_, a, .., e]) = groups();
            select(&mut tree, &[a]);
            let (mut fixture, events) = rig(tree, move |panel| {
                let panel = panel.lock_column(true).cell_menu(menu).primary_picks(primary_only);
                if !has_row_menu {
                    return panel;
                }
                panel.row_menu(move |target| {
                    let on_e = target.row.as_ref().is_some_and(|row| *row.layer() == e);
                    vec![MenuRow::Entry(Entry::new(String::from("menu"), if on_e { "Menu of e" } else { "Menu of another row" }))]
                })
            });
            let at = fixture.by_label(&format!("{column} e")).expect("the cell has a node").rect.center();
            fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]).idle(3);
            for label in ["Hide this layer", "Menu of e", "Menu of another row"] {
                assert_eq!(fixture.by_label(label).is_some(), opens == Some(label), "{menu:?}, {column}, row menu {has_row_menu}: {label}");
            }
            let selects = events.borrow().iter().any(|event| matches!(event, LayersEvent::Select(_)));
            assert_eq!(selects, menu == CellMenu::Row && !primary_only, "{menu:?}, {column}: selects");
            assert!(!events.borrow().iter().any(|event| matches!(event, LayersEvent::Toggle(_))), "a right-click flips no cell");
        }
    }
}

/// Cmd/Ctrl+A with the rows focused selects every shown layer where the panel takes the key, and is left to the app's
/// Select All where it doesn't.
#[trial]
fn select_all_takes_the_shown_layers_only_where_the_panel_has_the_key() {
    for on in [true, false] {
        let (mut tree, [one, a, b, c, two, d, e]) = groups();
        select(&mut tree, &[a]);
        let (mut fixture, events) = rig(tree, move |panel| panel.select_all(on));
        let at = name(&fixture, "a");
        fixture.click_at(at).idle(40);
        events.borrow_mut().clear();
        fixture.key(Key::A, Modifiers::COMMAND).idle(2);
        let mut sets: Vec<Vec<u32>> = events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                LayersEvent::Select(select) => match &select.change {
                    SelectionChange::Set(layers) => Some(layers.clone()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        // The lead stays the lead, so it comes last.
        sets.iter_mut().for_each(|layers| layers.sort_unstable());
        let all = vec![one, a, b, c, two, d, e];
        assert_eq!(sets, if on { vec![all] } else { vec![] });
    }
}

/// Typed letters move to a row only where the panel takes them. The app can focus the rows by the list the panel names,
/// which lies where it says.
#[trial]
fn typed_letters_find_a_row_only_where_the_panel_takes_them() {
    for on in [true, false] {
        let (mut tree, [_, a, .., e]) = groups();
        select(&mut tree, &[a]);
        let (tree, picked) = (Tracked::new(tree), Rc::new(RefCell::new(Vec::new())));
        let (sink, asked) = (Rc::clone(&picked), Cell::new(false));
        let mut fixture = Fixture::new(move |ui| {
            let out = LayersPanel::new(&tree).type_ahead(on).show(ui);
            assert!(!out.list_rect.is_positive() || ui.max_rect().expand(1.0).contains_rect(out.list_rect));
            if !asked.get() {
                asked.set(focus::request(ui.ctx(), FocusTarget::Id(out.list)));
            }
            sink.borrow_mut().extend(out.events);
        });
        fixture.room(Vec2::new(420.0, 560.0)).settle();
        fixture.type_text("e").idle(2);
        let found =
            picked.borrow().iter().any(|event| matches!(event, LayersEvent::Select(select) if select.change == SelectionChange::Set(vec![e])));
        assert_eq!(found, on);
    }
}

/// The panel's own thumbnail size wins over the settings: at `None` the rows are as low as without thumbnails.
#[trial]
fn the_panels_thumbnail_size_wins_over_the_settings() {
    let height = |size: Option<ThumbSize>| {
        let (fixture, _) = rig(groups().0, move |panel| if let Some(size) = size { panel.thumbnail_size(size) } else { panel });
        fixture.by_label("a").expect("the row has a node").rect.height()
    };
    assert!(height(Some(ThumbSize::None)) < height(None));
    assert!(height(Some(ThumbSize::Large)) > height(None));
}

/// Where the text of the row named `text` starts.
fn start(fixture: &Fixture, text: &str) -> f32 {
    fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect.left()).unwrap_or_else(|| panic!("{text:?} is painted"))
}

/// `TreeLeaves::Aligned` starts the name of a top-level layer without rows where the names beside it start.
#[trial]
fn an_empty_top_level_layer_lines_up_with_the_others_when_the_app_asks() {
    for leaves in [TreeLeaves::Compact, TreeLeaves::Aligned] {
        let mut tree = groups().0;
        tree.add(None, LayerInfo::new("Empty", LayerKind::Group), false);
        let (fixture, _) = rig(tree, move |panel| panel.tree_leaves(leaves));
        assert_eq!(start(&fixture, "Empty") == start(&fixture, "One"), leaves == TreeLeaves::Aligned, "{leaves:?}");
    }
}
