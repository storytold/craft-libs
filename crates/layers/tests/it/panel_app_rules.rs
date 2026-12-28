//! `LayersPanel` over an app with rules of its own: what it is asked, what it keeps of a pick, and what its rows say.

use craft_behavior::SelectionChange;
use craft_layers::testing;
use craft_layers::ui::filter::{FilterBy, LayerFilter};
use craft_layers::ui::mock::{FakeLayers, effects};
use craft_layers::ui::options::{LayersOptions, LayersSettings};
use craft_layers::ui::panel::{CellMenu, LayerDrop, LayerMove, LayerPosition, LayerRowLook, LayersEvent, LayersPanel, RenameOn};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerRowKey, LayerSelection, MaskInfo};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, DragScope, Entry, MemoProps, MemoView, Outbox, Show as _, Tracked};
use craft_ui::list::{ThumbSize, TreeLeaves};
use craft_ui::menu::MenuRow;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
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

/// What the app does with a pick the panel reports: takes it, selects these rows instead, keeps its own selection, or
/// answers in a later frame.
#[derive(Clone, Copy)]
enum Answer {
    Take,
    Select(&'static [usize]),
    Refuse,
    Later,
}

/// A Shift click on a row with the app's answer, a right-click the app takes, the late answer to the oldest pick
/// without one, a selection the app makes itself, or the group around One closed.
#[derive(Clone, Copy)]
enum Step {
    Shift(usize, Answer),
    Menu(usize),
    Late(Answer),
    Own(&'static [usize]),
    Close,
}

#[derive(MemoProps)]
struct Picks<'a> {
    tree: &'a Tracked<FakeLayers>,
    events: Outbox<'a, LayersEvent<u32>>,
}

fn picks(props: &mut Picks<'_>, ui: &mut Ui) {
    for event in LayersPanel::new(props.tree).show(ui).events {
        props.events.send(event);
    }
}

/// A Shift range starts where the last one did while the selection is what the panel picked, or the part of it with that
/// start that the app answered with at once. After any other selection, or with the start of a part hidden, it starts from
/// the active layer. The host view is memoized, so a pick the app refuses runs nothing.
#[trial]
fn a_shift_range_starts_where_the_last_pick_did_until_the_app_selects_something_else() {
    use Answer::{Later, Refuse, Select, Take};
    use Step::{Close, Late, Menu, Own, Shift};
    const NAMES: [&str; 5] = ["One", "Two", "Three", "Four", "Five"];
    let mut tree = FakeLayers::default();
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), true);
    let layers = NAMES.map(|name| tree.add((name == "One").then_some(group), LayerInfo::new(name, LayerKind::Pixel), false));
    let apply = move |tree: &mut Tracked<FakeLayers>, picked: &[u32], answer: Answer| match answer {
        Take => select(tree, picked),
        Select(rows) => select(tree, &rows.iter().map(|&row| layers[row]).collect::<Vec<_>>()),
        Refuse | Later => {}
    };
    let (tree, answer, asked) = (Rc::new(RefCell::new(Tracked::new(tree))), Rc::new(Cell::new(Take)), Rc::new(RefCell::new(Vec::new())));
    let (shown, now, sink) = (Rc::clone(&tree), Rc::clone(&answer), Rc::clone(&asked));
    let mut fixture = Fixture::new(move |ui| {
        let mut events = Vec::new();
        MemoView::new("layers", Picks { tree: &shown.borrow(), events: Outbox::new(&mut events) }, picks).show(ui);
        for event in events {
            if let LayersEvent::Select(picked) = event
                && let SelectionChange::Set(layers) = picked.change
            {
                apply(&mut shown.borrow_mut(), &layers, now.get());
                sink.borrow_mut().push(layers);
            }
        }
    });
    fixture.room(Vec2::new(420.0, 560.0)).settle();
    // The steps after a click on One, the row of the Shift click after them, and the first and last row it picks.
    let cases: [(&str, &[Step], usize, [usize; 2]); 5] = [
        ("takes a part", &[Shift(3, Select(&[0, 2]))], 4, [0, 4]),
        ("refuses, then selects a part", &[Shift(3, Refuse), Own(&[0, 2])], 4, [2, 4]),
        ("takes two later", &[Shift(2, Later), Shift(3, Later), Late(Take), Late(Take)], 1, [0, 1]),
        ("a menu outside a part, then goes back", &[Shift(2, Select(&[0, 2])), Menu(4), Own(&[0, 2])], 3, [2, 3]),
        ("takes a part, then hides its start", &[Shift(3, Select(&[0, 2])), Close], 4, [2, 4]),
    ];
    for (case, steps, last, [from, to]) in cases {
        answer.set(Take);
        tree.borrow_mut().layer_mut(group).open = true;
        fixture.idle(1);
        let at = name(&fixture, "One");
        fixture.advance(1.0).hold(Modifiers::NONE).click_at(at).idle(1);
        asked.borrow_mut().clear();
        let mut answered = 0;
        for &step in steps.iter().chain([&Shift(last, Take)]) {
            match step {
                Shift(row, then) => {
                    answer.set(then);
                    let at = name(&fixture, NAMES[row]);
                    fixture.advance(1.0).hold(Modifiers::SHIFT).click_at(at);
                }
                Menu(row) => {
                    answer.set(Take);
                    let at = name(&fixture, NAMES[row]);
                    fixture.advance(1.0).hold(Modifiers::NONE).frame(vec![pointer::moved(at)]);
                    fixture.frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]);
                }
                Late(then) => {
                    let picked = asked.borrow()[answered].clone();
                    answered += 1;
                    apply(&mut tree.borrow_mut(), &picked, then);
                }
                Own(rows) => apply(&mut tree.borrow_mut(), &[], Select(rows)),
                Close => tree.borrow_mut().layer_mut(group).open = false,
            }
            fixture.idle(1);
        }
        let mut picked = asked.borrow().last().cloned().unwrap_or_default();
        picked.sort_unstable();
        assert_eq!(picked, layers[from..=to], "{case}");
    }
}

/// A row's description names the targeted part where there is one to tell apart: a picture the row can mark, or a mask.
/// The colour bar look marks no picture.
#[trial]
fn a_row_without_a_picture_or_a_mask_names_no_target() {
    let (tiles, bar) = (LayerRowLook::default(), LayerRowLook::ColorBar);
    for (kind, look, size, thumbnail, mask, named) in [
        (LayerKind::Pixel, tiles, ThumbSize::Medium, true, false, true),
        (LayerKind::Pixel, tiles, ThumbSize::None, true, false, false),
        (LayerKind::Pixel, tiles, ThumbSize::Medium, false, false, false),
        (LayerKind::Pixel, tiles, ThumbSize::None, true, true, true),
        (LayerKind::Frame, tiles, ThumbSize::None, true, false, true),
        (LayerKind::Pixel, bar, ThumbSize::Medium, true, false, false),
        (LayerKind::Pixel, bar, ThumbSize::Medium, true, true, true),
    ] {
        let mut tree = FakeLayers::default();
        let mut info = LayerInfo::new("Art", kind);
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
        let mut fixture = Fixture::new(move |ui| drop(LayersPanel::new(&tree).settings(&settings).row_look(look).show(ui)));
        fixture.room(Vec2::new(420.0, 560.0));
        fixture.settle();
        let node = fixture.by_label("Art").expect("the row has a node").node;
        let said = fixture.tree().description_of(node).unwrap_or_default().to_owned();
        assert_eq!(said.contains("targeted"), named, "{kind:?}, {look:?}, {size:?}, thumbnail {thumbnail}, mask {mask}: {said}");
    }
}

/// With the lock column on, a locked row shows its lock there only, with the app's hint in its name. The cell is a
/// switch, named "Lock …" and on while the layer is locked; the lock at the row's end is a button that unlocks. A spine
/// has no cell in the column and keeps the lock at its end.
#[trial]
fn the_lock_column_replaces_the_lock_at_the_rows_end() {
    for (kind, column, hint, shown) in [
        (LayerKind::Layer, false, None, "Unlock Plate"),
        (LayerKind::Layer, true, None, "Lock Plate"),
        (LayerKind::Layer, false, Some("paintable"), "Unlock Plate: paintable"),
        (LayerKind::Layer, true, Some("paintable"), "Lock Plate: paintable"),
        (LayerKind::Spine, true, None, "Unlock Plate"),
    ] {
        let mut tree = FakeLayers::default();
        let mut info = LayerInfo::new("Plate", kind);
        info.locks.all = true;
        info.lock_hint = hint.map(String::from);
        tree.add(None, info, false);
        let (fixture, _) = rig(tree, move |panel| panel.lock_column(column));
        for label in ["Unlock Plate", "Lock Plate", "Unlock Plate: paintable", "Lock Plate: paintable"] {
            assert_eq!(fixture.by_label(label).is_some(), label == shown, "{kind:?}, column {column}, hint {hint:?}: {label}");
        }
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

/// A selected layer the tree does not let along stays where it is while the others move around it, and moves alone when it
/// is the one grabbed: by a drag, its count, a copy and a stacking key.
#[trial]
fn a_layer_the_tree_leaves_behind_stays_and_moves_alone() {
    use LayerPosition::{After, Before, Into};
    for scope in [DragScope::Selection, DragScope::Siblings] {
        let (tree, [one, a, b, c, two, _, e]) = groups();
        let rig = |stand_ins: &[u32], layers_on_top: bool| {
            let mut tree = tree.clone();
            tree.layers_on_top = layers_on_top;
            select(&mut tree, &[a, b, c]);
            tree.stand_ins = stand_ins.to_vec();
            rig(tree, move |panel| panel.drag_scope(scope))
        };
        let moved = |events: &Events| moves(events).into_iter().map(|mv| (mv.layers, mv.target, mv.position, mv.copy)).collect::<Vec<_>>();
        for (stand_ins, from, over, held, landed) in [
            (vec![b], "c", "e", Modifiers::NONE, (vec![a, c], e, Before, false)),
            (vec![b], "a", "c", Modifiers::NONE, (vec![a, c], b, After, false)),
            (vec![b], "c", "e", Modifiers::ALT, (vec![a, c], e, Before, true)),
            (vec![b], "b", "e", Modifiers::NONE, (vec![b], e, Before, false)),
            (vec![], "c", "e", Modifiers::NONE, (vec![a, b, c], e, Before, false)),
        ] {
            let (mut fixture, events) = rig(&stand_ins, false);
            let to = drag_over(&mut fixture, from, over);
            let counted = |count: usize| fixture.texts().iter().any(|run| run.text == count.to_string());
            assert_eq!([2, 3].map(counted), [2, 3].map(|count| count == landed.0.len()), "the count of {from} over {over}, {scope:?}");
            fixture.hold(held).frame(vec![pointer::release(to)]).idle(2);
            assert_eq!(moved(&events), [landed], "{from} over {over}, {scope:?}");
        }
        let to_top = Modifiers::COMMAND | Modifiers::SHIFT;
        for (stand_ins, layers_on_top, lead, (key, mods), landed) in [
            (vec![b], false, "c", (Key::OpenBracket, Modifiers::COMMAND), (vec![a, c], two, Before, false)),
            (vec![b], false, "b", (Key::CloseBracket, Modifiers::COMMAND), (vec![b], one, Into, false)),
            (vec![b], true, "c", (Key::CloseBracket, to_top), (vec![a, c], one, Into, false)),
            (vec![], false, "c", (Key::OpenBracket, Modifiers::COMMAND), (vec![a, b, c], two, Before, false)),
        ] {
            let (mut fixture, events) = rig(&stand_ins, layers_on_top);
            let at = name(&fixture, lead);
            fixture.click_at(at).idle(40);
            events.borrow_mut().clear();
            fixture.key(key, mods).idle(2);
            assert_eq!(moved(&events), [landed], "{key:?} with {mods:?} on {lead}, {scope:?}");
        }
    }
}

/// While a filter lists the layers without their groups, `DragScope::Siblings` still keeps to the grabbed layer's group,
/// for a drag and for a stacking key.
#[trial]
fn a_sibling_drag_knows_the_groups_a_filter_leaves_out() {
    for by_key in [false, true] {
        let (mut tree, [_, a, b, c, _, d, e]) = groups();
        for layer in [a, b, c, d, e] {
            tree.layer_mut(layer).info.name = format!("kept {layer}");
        }
        select(&mut tree, &[d, b, a]);
        let mut filter = LayerFilter::default();
        (filter.by, filter.name) = (FilterBy::Name, String::from("kept"));
        let (tree, events) = (Tracked::new(tree), Events::default());
        let sink = Rc::clone(&events);
        let mut fixture = Fixture::new(move |ui| {
            let out = LayersPanel::new(&tree).drag_scope(DragScope::Siblings).filter(Bind::bound(&mut filter)).show(ui);
            sink.borrow_mut().extend(out.events);
        });
        fixture.room(Vec2::new(420.0, 560.0)).settle();
        assert!(fixture.by_label("One").is_none(), "the filter leaves the groups out");
        let from = format!("kept {b}");
        if by_key {
            let at = name(&fixture, &from);
            fixture.click_at(at).idle(40);
            events.borrow_mut().clear();
            fixture.key(Key::OpenBracket, Modifiers::COMMAND).idle(2);
        } else {
            let to = drag_over(&mut fixture, &from, &format!("kept {d}"));
            fixture.frame(vec![pointer::release(to)]).idle(2);
        }
        let carried: Vec<Vec<u32>> = moves(&events).into_iter().map(|mv| mv.layers).collect();
        assert_eq!(carried, [vec![a, b]], "by key {by_key}");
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

/// Alt on a mask's thumbnail and on the `fx` badge follows the same choice as Alt on the rows. A mask that may not be
/// copied reports its release, as over any row that takes no mask.
#[trial]
fn alt_copies_a_mask_and_the_effects_only_where_the_app_lets_a_drag_copy() {
    for copies in [true, false] {
        let mut tree = FakeLayers::default();
        let masked = {
            let mut info = LayerInfo::new("Masked", LayerKind::Pixel);
            info.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true));
            info.has_effects = true;
            info
        };
        let id = tree.add(None, masked.clone(), false);
        tree.layer_mut(id).effects = Some(effects(&["Glow"]));
        tree.add(None, LayerInfo::new("Plain", LayerKind::Pixel), false);
        let (mut fixture, events) = rig(tree, move |panel| panel.drag_copies(copies));
        let row = |name: &str| fixture.by_label(name).expect("the row has a node");
        let (from, to) = (row("Masked").node.into(), row("Plain").center());
        let mask = testing::thumb_rect(fixture.ctx(), from, &masked, LayerPart::LayerMask).expect("the mask's thumbnail").center();
        let badge = testing::fx_badge_rect(fixture.ctx(), from).expect("the fx badge").center();
        for (from, held, drops) in [(mask, Modifiers::ALT, copies), (badge, Modifiers::ALT, copies), (mask, Modifiers::NONE, true)] {
            fixture.hold(held).drag_hold_at(from, to - from).release_at(to).idle(2);
            fixture.hold(Modifiers::NONE).idle(1);
            let events = std::mem::take(&mut *events.borrow_mut());
            let released = events.iter().any(|event| matches!(event, LayersEvent::MaskReleased { .. }));
            assert_eq!(released, !drops && from == mask, "copies {copies}, from {from:?} with {held:?}");
            let dropped: Vec<bool> = events
                .into_iter()
                .filter_map(|event| match event {
                    LayersEvent::Drop(edit) => match edit.value() {
                        Some(LayerDrop::Mask(mv)) => Some(mv.copy),
                        Some(LayerDrop::Transfer(transfer)) => Some(transfer.copy),
                        _ => None,
                    },
                    _ => None,
                })
                .collect();
            assert_eq!(dropped, if drops { vec![held == Modifiers::ALT] } else { vec![] }, "copies {copies}, from {from:?} with {held:?}");
        }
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

/// What the user does in the double-click interval after a slow click: nothing, a press of either button on the app's
/// button beside the panel, or a shortcut of the app that moves key focus there.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    Nothing,
    Press,
    SecondaryPress,
    Focus,
}

/// A slow click renames nothing once the user went on elsewhere: the field would take key focus back. The panel's view is
/// memoized, so it runs on that press only because it waits for one.
#[trial]
fn a_slow_click_renames_nothing_after_a_press_or_focus_elsewhere() {
    for then in [Then::Nothing, Then::Press, Then::SecondaryPress, Then::Focus] {
        let (mut tree, [_, a, ..]) = groups();
        select(&mut tree, &[a]);
        let (tree, wants_focus) = (Tracked::new(tree), Rc::new(Cell::new(false)));
        let asked = Rc::clone(&wants_focus);
        let mut fixture = Fixture::new(move |ui| {
            let button = Button::new("Elsewhere").show(ui).response.id;
            if asked.take() {
                focus::request(ui.ctx(), FocusTarget::Id(button));
            }
            let mut events = Vec::new();
            MemoView::new("layers", Picks { tree: &tree, events: Outbox::new(&mut events) }, slow_picks).show(ui);
        });
        fixture.room(Vec2::new(420.0, 560.0)).settle();
        let (at, elsewhere) = (name(&fixture, "a"), fixture.by_label("Elsewhere").expect("the button has a node").center());
        fixture.click_at(at);
        match then {
            Then::Nothing => {}
            Then::Press => {
                fixture.click_at(elsewhere);
            }
            Then::SecondaryPress => {
                fixture.frame(vec![pointer::moved(elsewhere)]).frame(vec![pointer::secondary(elsewhere, true)]);
                fixture.frame(vec![pointer::secondary(elsewhere, false)]);
            }
            Then::Focus => wants_focus.set(true),
        }
        fixture.idle(2);
        assert!(!field_open(&fixture), "{then:?}: the rename waits for the double-click interval");
        fixture.advance(1.0).idle(2);
        assert_eq!(field_open(&fixture), then == Then::Nothing, "{then:?}");
    }
}

fn slow_picks(props: &mut Picks<'_>, ui: &mut Ui) {
    for event in LayersPanel::new(props.tree).rename_on(RenameOn::SlowClick).show(ui).events {
        props.events.send(event);
    }
}

/// An effect's row selected beside its own layer is the only one of its kind: a slow click on it renames it.
#[trial]
fn a_slow_click_renames_an_effect_selected_beside_its_layer() {
    let mut tree = FakeLayers::default();
    let styled = tree.add(None, LayerInfo::new("Styled", LayerKind::Pixel), false);
    let mut rows = effects(&["Glow"]);
    rows.items[0].renamable = true;
    let layer = tree.layer_mut(styled);
    layer.info.has_effects = true;
    (layer.effects, layer.effects_open) = (Some(rows), true);
    select(&mut tree, &[styled]);
    tree.selection.sub_row = Some(LayerRowKey::Effects(styled, Some(0)));
    for (row, opens) in [("Glow", true), ("Styled", false)] {
        let (mut fixture, _) = rig(tree.clone(), |panel| panel.rename_on(RenameOn::SlowClick));
        let at = name(&fixture, row);
        fixture.click_at(at).advance(1.0).idle(3);
        assert_eq!(field_open(&fixture), opens, "{row}");
    }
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

/// After Shift+Enter the field stays open, and the next name is a rename where it differs from the last one reported, or
/// from the text the field opened with when none was.
#[trial]
fn a_second_name_in_a_field_that_stayed_open_is_compared_with_the_first() {
    let mut tree = FakeLayers::default();
    let mut info = LayerInfo::new("<rectangle>", LayerKind::Object);
    info.rename_draft = Some(String::from("rectangle"));
    let id = tree.add(None, info, false);
    select(&mut tree, &[id]);
    let (mut fixture, events) = rig(tree, |panel| panel.rename_on(RenameOn::Column));
    let at = name(&fixture, "<rectangle>");
    fixture.click_at(at).click_at(at).settle();
    for (typed, reported) in [(" ", None), ("rectangle", None), ("Box ", Some("Box")), ("Box", None), ("<rectangle>", Some("<rectangle>"))] {
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::SHIFT).idle(2);
        assert!(field_open(&fixture));
        assert_eq!(renames(&events), Vec::from_iter(reported), "typed {typed:?}");
    }
}

/// Enter in a field nobody typed in renames nothing, also where the app changed the layer's draft while it was open.
#[trial]
fn an_untouched_rename_field_renames_nothing_when_the_draft_changed_under_it() {
    let mut tree = FakeLayers::default();
    let mut info = LayerInfo::new("<rectangle>", LayerKind::Object);
    info.rename_draft = Some(String::from("rectangle"));
    let id = tree.add(None, info, false);
    select(&mut tree, &[id]);
    let (tree, events) = (Rc::new(RefCell::new(Tracked::new(tree))), Events::default());
    let (shown, sink) = (Rc::clone(&tree), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let out = LayersPanel::new(&shown.borrow()).rename_on(RenameOn::Column).show(ui);
        sink.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(420.0, 560.0)).settle();
    let at = name(&fixture, "<rectangle>");
    fixture.click_at(at).click_at(at).settle();
    assert!(field_open(&fixture));
    tree.borrow_mut().layer_mut(id).info.rename_draft = Some(String::from("ellipse"));
    fixture.idle(2).key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(renames(&events), Vec::<String>::new());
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

/// Where a right-click leaves the selection, Delete and the stacking keys pressed after its menu still act on the
/// selection, not on the row the menu was for.
#[trial]
fn the_keys_stay_on_the_selection_after_a_right_click_that_picks_nothing() {
    for key in [Key::Delete, Key::OpenBracket] {
        let (mut tree, [_, a, .., e]) = groups();
        select(&mut tree, &[a]);
        let (mut fixture, events) =
            rig(tree, |panel| panel.primary_picks(true).deletable(true).row_menu(|_| vec![MenuRow::Entry(Entry::new(String::from("menu"), "Menu"))]));
        let at = name(&fixture, "a");
        fixture.click_at(at).idle(40);
        let at = name(&fixture, "e");
        fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]).idle(3);
        assert!(fixture.by_label("Menu").is_some());
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        events.borrow_mut().clear();
        fixture.key(key, if key == Key::Delete { Modifiers::NONE } else { Modifiers::COMMAND }).idle(3);
        let deleted: Vec<_> =
            events.borrow().iter().filter_map(|event| if let LayersEvent::Delete(rows) = event { Some(rows.clone()) } else { None }).collect();
        let moved: Vec<_> = moves(&events).into_iter().map(|mv| mv.layers).collect();
        if key == Key::Delete {
            assert_eq!(deleted, [vec![LayerRowKey::Layer(a)]], "{e} only had its menu open");
        } else {
            assert_eq!(moved, [vec![a]], "{e} only had its menu open");
        }
    }
}

/// With only primary presses picking, a middle click on a part of another row leaves the keys on the selection too.
#[trial]
fn the_keys_stay_on_the_selection_after_a_middle_click_on_a_thumbnail() {
    for primary_only in [true, false] {
        let (mut tree, [_, a, .., e]) = groups();
        tree.layer_mut(e).info.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true));
        select(&mut tree, &[a]);
        let (mut fixture, events) = rig(tree, move |panel| panel.primary_picks(primary_only).deletable(true));
        let at = name(&fixture, "a");
        fixture.click_at(at).idle(40);
        let (row, text) = (fixture.by_label("e").expect("the row has a node").rect, name(&fixture, "e"));
        // The mask's thumbnail is the last thing before the name.
        let at = Pos2::new(text.x - 24.0, row.center().y);
        fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::middle(at, true)]).frame(vec![pointer::middle(at, false)]).idle(3);
        events.borrow_mut().clear();
        fixture.key(Key::Delete, Modifiers::NONE).idle(3);
        let deleted = events.borrow().iter().find_map(|event| if let LayersEvent::Delete(rows) = event { Some(rows.clone()) } else { None });
        assert_eq!(deleted, Some(vec![LayerRowKey::Layer(if primary_only { a } else { e })]));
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
        let list_rect = Rc::new(RefCell::new(Rect::NOTHING));
        let shown = Rc::clone(&list_rect);
        let mut fixture = Fixture::new(move |ui| {
            let out = LayersPanel::new(&tree).type_ahead(on).show(ui);
            *shown.borrow_mut() = out.list_rect;
            if !asked.get() {
                asked.set(focus::request(ui.ctx(), FocusTarget::Id(out.list)));
            }
            sink.borrow_mut().extend(out.events);
        });
        fixture.room(Vec2::new(420.0, 560.0)).settle();
        let row = fixture.by_label("e").expect("the row has a node").rect;
        assert!(list_rect.borrow().expand(1.0).contains_rect(row), "the list shows its rows in {:?}", list_rect.borrow());
        fixture.type_text("e").idle(2);
        let found =
            picked.borrow().iter().any(|event| matches!(event, LayersEvent::Select(select) if select.change == SelectionChange::Set(vec![e])));
        assert_eq!(found, on);
    }
}

/// The panel's own thumbnail size wins over the settings: at `None` the rows are as low as without thumbnails.
#[trial]
fn the_panels_thumbnail_size_wins_over_the_settings() {
    let height = |own: Option<ThumbSize>, set: ThumbSize| {
        let mut settings = LayersSettings::default();
        settings.options.thumbnail_size = set;
        let tree = Tracked::new(groups().0);
        let mut fixture = Fixture::new(move |ui| {
            let panel = LayersPanel::new(&tree).settings(&settings);
            let _ = if let Some(size) = own { panel.thumbnail_size(size) } else { panel }.show(ui);
        });
        fixture.room(Vec2::new(420.0, 560.0)).settle();
        fixture.by_label("a").expect("the row has a node").rect.height()
    };
    let (none, large) = (height(None, ThumbSize::None), height(None, ThumbSize::Large));
    assert!(none < large);
    assert_eq!(height(Some(ThumbSize::None), ThumbSize::Large), none);
    assert_eq!(height(Some(ThumbSize::Large), ThumbSize::None), large);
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

/// The effects of layers bound to the top level still go onto another layer: the tree is asked about dragged layers only.
#[trial]
fn effects_of_a_layer_bound_to_the_top_level_go_onto_another_layer() {
    let mut tree = FakeLayers::default();
    let [styled, plain] = ["Styled", "Plain"].map(|name| tree.add(None, LayerInfo::new(name, LayerKind::Layer), false));
    let layer = tree.layer_mut(styled);
    layer.info.has_effects = true;
    (layer.effects, layer.effects_open) = (Some(effects(&["Glow"])), true);
    tree.only_on_top = vec![styled, plain];
    let (mut fixture, events) = rig(tree, |panel| panel);
    let _ = drag_over(&mut fixture, "Glow", "Plain");
    let middle = fixture.by_label("Plain").expect("the row has a node").rect.center();
    fixture.frame(vec![pointer::moved(middle)]).frame(vec![pointer::moved(middle)]).frame(vec![pointer::release(middle)]).idle(2);
    let went = events
        .borrow()
        .iter()
        .any(|event| matches!(event, LayersEvent::Drop(edit) if matches!(edit.value(), Some(LayerDrop::Transfer(transfer)) if transfer.to == plain)));
    assert!(went, "{:?}", events.borrow());
}
