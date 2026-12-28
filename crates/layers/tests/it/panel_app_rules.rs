//! `LayersPanel` over an app with rules of its own: what it is asked, what it keeps of a pick, and what its rows say.

use craft_behavior::SelectionChange;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::{LayersOptions, LayersSettings};
use craft_layers::ui::panel::{LayerDrop, LayerMove, LayerPosition, LayerRowLook, LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerSelection, MaskInfo};
use craft_ui::contract::{MemoProps, MemoView, Outbox, Tracked};
use craft_ui::list::ThumbSize;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Ui, Vec2};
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
