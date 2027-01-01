//! `LayersPanel` input: an eye sweep as one undo step, and where a dragged layer lands.

use craft_behavior::edit_history::Step;
use craft_behavior::{EditEvent, EditHistory, Mixed, SelectionChange};
use craft_keymap::Mods;
use craft_layers::testing;
use craft_layers::ui::filter::{FilterBy, LayerFilter};
use craft_layers::ui::mock::{FakeLayers, effects, sub_row};
use craft_layers::ui::panel::{LayerColumn, LayerDrop, LayerPosition, LayerSelect, LayerToggle, LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerProperties, LayerRowKey, LayerSelection, LayerTree, SubRowGroup, SubRows};
use craft_ui::contract::{Bind, Entry, MemoProps, MemoView, Outbox, PlainData, ReorderMove, Tracked};
use craft_ui::runtime::drag::{self, DropMark};
use craft_ui::runtime::env::Direction;
use craft_ui::testing::access::focused_key;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Pos2, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The app around the panel: the tree it shows and what it reported.
struct App {
    tree: Tracked<FakeLayers>,
    events: Vec<LayersEvent<u32>>,
}

/// A size of `width` by `height` points.
const fn by(width: f32, height: f32) -> Vec2 {
    Vec2::new(width, height)
}

/// The room of the panel: wide enough for a row's parts, tall enough for the sample tree and the footer, and inside the
/// 800 by 600 screen of a fixture.
const PANEL: Vec2 = by(420.0, 560.0);

/// A pointer move that starts a drag.
const DRAG_STEP: Vec2 = by(0.0, 8.0);

type Shared = Rc<RefCell<App>>;

/// Applies what the panel reported to the tree, as an app would.
fn apply(tree: &mut FakeLayers, event: &LayersEvent<u32>) {
    match event {
        LayersEvent::Select(select) => {
            let part = select.part.unwrap_or(LayerPart::Pixels);
            match &select.change {
                SelectionChange::Set(layers) => tree.selection = LayerSelection::new(layers.clone(), layers.last().copied(), part),
                SelectionChange::Toggle(layer) => {
                    if tree.selection.layers.contains(layer) {
                        tree.selection.layers.retain(|held| held != layer);
                    } else {
                        tree.selection.layers.push(*layer);
                    }
                    tree.selection.active = Some(*layer);
                }
                SelectionChange::Clear => tree.selection = LayerSelection::default(),
                _ => {}
            }
        }
        LayersEvent::Open(change) => {
            for layer in tree.layers.iter_mut().filter(|layer| layer.id == change.key || (change.all && layer.info.kind == LayerKind::Group)) {
                layer.open = change.open;
            }
        }
        LayersEvent::FxOpen { layer, open, all, .. } => {
            for held in tree.layers.iter_mut().filter(|held| held.id == *layer || *all) {
                held.effects_open = *open;
            }
        }
        _ => {}
    }
}

fn show(ui: &mut Ui, app: &mut App, focus_rows_on_press: Option<bool>) {
    let App { tree, events } = app;
    let panel = LayersPanel::new(tree);
    let panel = if let Some(on) = focus_rows_on_press { panel.focus_rows_on_press(on) } else { panel };
    let out = panel.show(ui);
    for event in &out.events {
        apply(tree, event);
    }
    events.extend(out.events);
}

/// The panel over `tree`, in a room tall enough for every row.
fn rig(tree: FakeLayers) -> (Fixture, Shared) {
    rig_with_focus_on_press(tree, None)
}

fn rig_with_focus_on_press(tree: FakeLayers, focus_rows_on_press: Option<bool>) -> (Fixture, Shared) {
    let app = Rc::new(RefCell::new(App { tree: Tracked::new(tree), events: Vec::new() }));
    let shared = Rc::clone(&app);
    let mut fixture = Fixture::new(move |ui| show(ui, &mut shared.borrow_mut(), focus_rows_on_press));
    fixture.room(PANEL);
    fixture.settle();
    (fixture, app)
}

fn take(app: &Shared) -> Vec<LayersEvent<u32>> {
    std::mem::take(&mut app.borrow_mut().events)
}

/// The node named `label`.
fn node(fixture: &Fixture, label: &str) -> Target {
    fixture.by_label(label).unwrap_or_else(|| {
        let names: Vec<_> = fixture.tree().keys().into_iter().filter_map(|key| fixture.tree().name_of(key)).collect();
        panic!("no node named {label:?}; the tree has {names:?}")
    })
}

/// The list row named `name`.
fn row(fixture: &Fixture, name: &str) -> Target {
    node(fixture, name)
}

/// The point `share` of the way down `target`, in the middle of its width.
fn at(target: &Target, share: f32) -> Pos2 {
    Pos2::new(target.rect.center().x, target.rect.top() + target.rect.height() * share)
}

/// Press at `from`, move past the drag threshold and on to `to`, release there.
fn drag_to(fixture: &mut Fixture, from: Pos2, to: Pos2) {
    fixture.idle(6);
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(from + DRAG_STEP)]);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame(vec![pointer::release(to)]);
    fixture.idle(2);
}

fn toggles(events: &[LayersEvent<u32>]) -> Vec<&LayerToggle<u32>> {
    events.iter().filter_map(|event| if let LayersEvent::Toggle(toggle) = event { Some(toggle) } else { None }).collect()
}

/// The layers, target, place and copy flag of the first layer drop reported.
fn layer_drop(events: &[LayersEvent<u32>]) -> Option<(Vec<u32>, u32, LayerPosition, bool)> {
    events.iter().find_map(|event| match event {
        LayersEvent::Drop(EditEvent::Set { after, .. } | EditEvent::Commit { after, .. }) => match after {
            LayerDrop::Layers(mv) => Some((mv.layers.clone(), mv.target, mv.position, mv.copy)),
            _ => None,
        },
        _ => None,
    })
}

/// The eyes of layers 4 to 6 as a host keeps them, with the history that records the toggles it is given.
struct Eyes {
    now: Vec<bool>,
    history: EditHistory<Vec<bool>>,
    /// The state at the open gesture's `Begin`.
    begun: Vec<bool>,
}

impl Eyes {
    fn new() -> Self {
        Eyes { now: vec![true; 3], history: EditHistory::new(&vec![true; 3]), begun: vec![true; 3] }
    }

    /// Applies the toggles among `events`, as an app would.
    fn take(&mut self, events: &[LayersEvent<u32>]) {
        for toggle in toggles(events) {
            let rows: Vec<usize> = toggle.rows.iter().map(|row| *row.layer() as usize - 4).collect();
            match &toggle.edit {
                EditEvent::Begin { id, label, .. } => {
                    self.begun = self.now.clone();
                    self.history.record(&EditEvent::begin(*id, Mixed::Same(self.now.clone()), label.clone(), None));
                }
                EditEvent::Update { value, .. } => rows.iter().for_each(|row| self.now[*row] = *value),
                EditEvent::Set { after, label, .. } => {
                    let before = self.now.clone();
                    rows.iter().for_each(|row| self.now[*row] = *after);
                    self.history.record(&EditEvent::set(Mixed::Same(before), self.now.clone(), label.clone(), None));
                }
                EditEvent::Commit { id, .. } => self.history.record(&EditEvent::commit(*id, Mixed::Same(self.begun.clone()), self.now.clone())),
                EditEvent::Cancel { id, reason, before: Some(Mixed::Same(before)), .. } => {
                    rows.iter().for_each(|row| self.now[*row] = *before);
                    self.history.record(&EditEvent::cancel(*id, *reason, None));
                }
                _ => {}
            }
        }
    }
}

/// A sweep down the eyes is one undo step: one Undo through the host's history restores every row it crossed.
#[trial]
fn a_sweep_down_the_eyes_is_one_undo_step() {
    let (mut fixture, app) = rig(FakeLayers::sample());
    let (start, end) = (node(&fixture, "Visibility Title").center(), node(&fixture, "Visibility Smart Object").center());
    let mut eyes = Eyes::new();
    fixture.frame(vec![pointer::moved(start)]);
    fixture.frame(vec![pointer::press(start)]);
    eyes.take(&take(&app));
    for step in [0.3, 0.6, 1.0] {
        fixture.frame(vec![pointer::moved(start + (end - start) * step)]);
        eyes.take(&take(&app));
    }
    fixture.frame(vec![pointer::release(end)]);
    fixture.idle(2);
    let events = take(&app);
    let sweep = toggles(&events);
    assert!(sweep.iter().all(|toggle| toggle.column == LayerColumn::Visibility), "{events:?}");
    eyes.take(&events);
    assert_eq!(eyes.now, vec![false; 3], "every crossed row is off after the sweep");
    assert!(eyes.history.can_undo(), "the sweep made a step");
    let mut state = eyes.now.clone();
    assert!(eyes.history.step(&mut state, Step::Undo));
    assert_eq!(state, vec![true; 3], "one Undo restores every crossed row");
    assert!(!eyes.history.can_undo(), "the sweep was one step");
}

/// Where a layer dragged from `from` and released at `to` lands.
fn dropped(fixture: &mut Fixture, app: &Shared, from: Pos2, to: Pos2) -> Option<(Vec<u32>, u32, LayerPosition, bool)> {
    take(app);
    drag_to(fixture, from, to);
    layer_drop(&take(app))
}

/// A drop is reported one way: into an open group at its top, else before the row it lands above, and after the last row only
/// when nothing follows. The middle band of a group row and the lower part of its header both land at the top of the group.
#[trial]
fn drop_zones_into_before_and_after_the_last_row() {
    let (mut fixture, app) = rig(FakeLayers::sample());
    let from = row(&fixture, "Hidden").center();
    let group = row(&fixture, "Group 1");
    for (share, target, position) in [(0.5, 1, LayerPosition::Into), (0.15, 1, LayerPosition::Before), (0.85, 1, LayerPosition::Into)] {
        let to = at(&group, share);
        assert_eq!(dropped(&mut fixture, &app, from, to), Some((vec![8], target, position, false)), "Group 1 at {share}");
    }
    let title = row(&fixture, "Title");
    let to = at(&title, 0.75);
    assert_eq!(
        dropped(&mut fixture, &app, from, to),
        Some((vec![8], 5, LayerPosition::Before, false)),
        "the lower half of Title lands above the next row"
    );
    let last = row(&fixture, "Background");
    let below = Pos2::new(last.rect.center().x, last.rect.bottom() + 20.0);
    assert_eq!(dropped(&mut fixture, &app, from, below), Some((vec![8], 9, LayerPosition::After, false)), "the space below the last row");
}

/// The empty space below the rows is the bottom of the top level, at any indent, even when an open group ends the list;
/// only the lower part of the group's last row lands inside the group (the reference application does both).
#[trial]
fn a_drop_below_the_rows_lands_at_the_bottom_of_the_top_level() {
    let mut tree = FakeLayers::default();
    let top = tree.add(None, LayerInfo::new("Top", LayerKind::Pixel), false);
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), true);
    let inner = tree.add(Some(group), LayerInfo::new("Inner", LayerKind::Pixel), false);
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "Top").center();
    let last = row(&fixture, "Inner").rect;
    for x in [last.left() + 2.0, last.center().x, last.right() - 2.0] {
        let (mark, landed) = marked_drop(&mut fixture, &app, from, Pos2::new(x, last.bottom() + 20.0));
        let Some(DropMark::Line { from: start, .. }) = mark else { panic!("a line below the rows at {x}: {mark:?}") };
        assert!(start.x < last.left() + 1.0, "the line at {x} spans the top level's indent, from {start:?}");
        assert_eq!(landed, Some((vec![top], group, LayerPosition::After, false)), "below the rows at {x}");
    }
    let to = Pos2::new(last.center().x, last.bottom() - 2.0);
    assert_eq!(marked_drop(&mut fixture, &app, from, to).1, Some((vec![top], inner, LayerPosition::After, false)), "the lower edge of Inner");
}

/// An Alt-drag of the only layer, or of every layer, copies it beside itself: above over the top half of its row, else
/// below, and never below a Background. The same drag without Alt reports nothing. (storytold/photocraft#27084)
#[trial]
fn an_alt_drag_of_the_only_layer_copies_it_beside_itself() {
    let only = |kind: LayerKind, open: Option<bool>, background: bool| {
        let mut tree = FakeLayers::default();
        let mut info = LayerInfo::new("Only", kind);
        info.background = background;
        let layer = tree.add(None, info, open == Some(true));
        if open.is_some() {
            tree.add(Some(layer), LayerInfo::new("Inside", LayerKind::Pixel), false);
        }
        tree
    };
    for (what, tree) in [
        ("a layer", only(LayerKind::Pixel, None, false)),
        ("the Background", only(LayerKind::Pixel, None, true)),
        ("a closed group", only(LayerKind::Group, Some(false), false)),
        ("an open group", only(LayerKind::Group, Some(true), false)),
    ] {
        let background = tree.layers[0].info.background;
        let last = if tree.layers[0].open { "Inside" } else { "Only" };
        let (mut fixture, app) = rig(tree);
        let shown = row(&fixture, "Only");
        let from = shown.center();
        let under = Pos2::new(from.x, row(&fixture, last).rect.bottom() + 20.0);
        for (to, above) in [(at(&shown, 0.1), true), (at(&shown, 0.4), true), (at(&shown, 0.6), false), (at(&shown, 0.9), false), (under, false)] {
            let position = if above || background { LayerPosition::Before } else { LayerPosition::After };
            fixture.hold(Modifiers::ALT);
            let (mark, landed) = marked_drop(&mut fixture, &app, from, to);
            assert_eq!(landed, Some((vec![1], 1, position, true)), "{what} at {to:?}");
            assert!(matches!(mark, Some(DropMark::Line { .. })), "{what} at {to:?} shows a line: {mark:?}");
            fixture.hold(Modifiers::NONE);
            assert_eq!(marked_drop(&mut fixture, &app, from, to).1, None, "{what} at {to:?} without Alt");
        }
    }
}

/// The host's rule on where a layer move lands also covers a copy beside itself: the side it refuses shows no marker and
/// reports nothing, the other side still takes the copy.
#[trial]
fn an_alt_drag_of_the_only_layer_keeps_out_of_a_place_the_host_refuses() {
    let mut tree = FakeLayers::default();
    let layer = tree.add(None, LayerInfo::new("Only", LayerKind::Pixel), false);
    tree.refused_layer_move = Some((layer, LayerPosition::Before));
    let (mut fixture, app) = rig(tree);
    let shown = row(&fixture, "Only");
    fixture.hold(Modifiers::ALT);
    assert_eq!(marked_drop(&mut fixture, &app, shown.center(), at(&shown, 0.1)), (None, None), "above, which the host refuses");
    let below = marked_drop(&mut fixture, &app, shown.center(), at(&shown, 0.9)).1;
    assert_eq!(below, Some((vec![layer], layer, LayerPosition::After, true)), "below");
}

/// A group beside another layer still takes no copy of itself, and an Alt-drag of every layer copies them at the gap.
#[trial]
fn an_alt_drag_of_several_layers_names_the_place_it_is_released_at() {
    let mut tree = FakeLayers::default();
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), true);
    tree.add(Some(group), LayerInfo::new("Inside", LayerKind::Pixel), false);
    let other = tree.add(None, LayerInfo::new("Other", LayerKind::Pixel), false);
    tree.selection.layers = vec![group];
    let (mut fixture, app) = rig(tree);
    fixture.hold(Modifiers::ALT);
    let (from, other_row) = (row(&fixture, "Group").center(), row(&fixture, "Other"));
    assert_eq!(dropped(&mut fixture, &app, from, from + by(0.0, 2.0)), None, "a group onto itself");
    let beside = dropped(&mut fixture, &app, from, at(&other_row, 0.9));
    assert_eq!(beside, Some((vec![group], other, LayerPosition::After, true)), "below the other layer");

    app.borrow_mut().tree.selection.layers = vec![group, other];
    fixture.settle();
    for (share, target, position) in [(0.1, other, LayerPosition::Before), (0.9, other, LayerPosition::After)] {
        let landed = dropped(&mut fixture, &app, from, at(&other_row, share));
        assert_eq!(landed, Some((vec![group, other], target, position, true)), "both layers onto Other at {share}");
    }
}

#[trial]
fn sublayer_center_drops_include_empty_sublayers_and_keep_sibling_edges() {
    let mut tree = FakeLayers::default();
    let layer = tree.add(None, LayerInfo::new("Layer", LayerKind::Layer), true);
    let empty = tree.add(Some(layer), LayerInfo::new("Empty sublayer", LayerKind::Layer), false);
    let group = tree.add(Some(layer), LayerInfo::new("Empty group", LayerKind::Group), false);
    let populated = tree.add(Some(layer), LayerInfo::new("Populated sublayer", LayerKind::Layer), true);
    tree.add(Some(populated), LayerInfo::new("Resident", LayerKind::Shape), false);
    let source = tree.add(Some(layer), LayerInfo::new("Dragged artwork", LayerKind::Shape), false);
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "Dragged artwork").center();

    for (name, share, target, position) in [
        ("Populated sublayer", 0.5, populated, LayerPosition::Into),
        ("Empty sublayer", 0.5, empty, LayerPosition::Into),
        // The gap above the first child is the parent's first slot.
        ("Empty sublayer", 0.1, layer, LayerPosition::Into),
        ("Empty sublayer", 0.9, group, LayerPosition::Before),
        ("Empty group", 0.1, group, LayerPosition::Before),
        ("Empty group", 0.5, group, LayerPosition::Into),
    ] {
        let to = at(&row(&fixture, name), share);
        assert_eq!(dropped(&mut fixture, &app, from, to), Some((vec![source], target, position, false)), "{name} at {share}");
    }
}

/// Guards the announced state of a stack thumbnail (`LayerInfo::stack_thumbs`): its button reads out whether the host
/// has its group open (`LayerTree::sub_rows_open`), and follows when the host closes it.
#[trial]
fn a_stack_thumbnail_reads_out_whether_its_group_is_open() {
    let (mut fixture, app) = rig(FakeLayers::stacks());
    let expanded = |fixture: &Fixture| {
        let tree = fixture.tree();
        let button = tree.keys().into_iter().find(|key| tree.name_of(*key).is_some_and(|name| name.starts_with("Select the layer content (Rust")));
        let button = button.unwrap_or_else(|| {
            let names: Vec<_> = tree.keys().into_iter().filter_map(|key| tree.name_of(key)).collect();
            panic!("no content thumbnail button for Rust; the tree has {names:?}")
        });
        tree.expanded_of(button)
    };
    assert_eq!(expanded(&fixture), Some(true), "the open stack reads as expanded");
    app.borrow_mut().tree.layer_mut(1).effects_open = false;
    fixture.settle();
    assert_eq!(expanded(&fixture), Some(false), "the host's close reads as collapsed");
}

/// A group made just now holds nothing, and the middle of its row still takes a dropped layer; the edges and a layer that is not a
/// group keep their sibling slots. (storytold/photocraft#21728)
#[trial]
fn a_new_empty_group_takes_a_center_drop_and_a_plain_layer_does_not() {
    let mut tree = FakeLayers::default();
    let group = tree.add(None, LayerInfo::new("New group", LayerKind::Group), false);
    let plain = tree.add(None, LayerInfo::new("Plain layer", LayerKind::Pixel), false);
    let source = tree.add(None, LayerInfo::new("Dragged layer", LayerKind::Pixel), false);
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "Dragged layer").center();

    let into = {
        let to = at(&row(&fixture, "New group"), 0.5);
        dropped(&mut fixture, &app, from, to)
    };
    assert_eq!(into, Some((vec![source], group, LayerPosition::Into, false)), "the middle of an empty group lands inside it");
    let edge = {
        let to = at(&row(&fixture, "New group"), 0.1);
        dropped(&mut fixture, &app, from, to)
    };
    assert_eq!(edge, Some((vec![source], group, LayerPosition::Before, false)), "its top edge still lands before it");
    let beside = {
        let to = at(&row(&fixture, "Plain layer"), 0.5);
        dropped(&mut fixture, &app, from, to)
    };
    assert_ne!(
        beside.map(|(_, target, position, _)| (target, position)),
        Some((plain, LayerPosition::Into)),
        "a plain layer never takes a drop inside"
    );
}

/// An empty group whose effects rows show still takes a drop on its middle inside it: the effects rows under it are not
/// a place beside the group. (storytold/photocraft#21728)
#[trial]
fn an_empty_group_with_open_effects_takes_a_center_drop() {
    let mut tree = FakeLayers::default();
    let group = tree.add(None, LayerInfo::new("Styled group", LayerKind::Group), false);
    tree.layer_mut(group).info.has_effects = true;
    tree.layer_mut(group).effects_open = true;
    tree.layer_mut(group).effects = Some(craft_layers::ui::mock::effects(&["Drop Shadow"]));
    tree.add(None, LayerInfo::new("Plain layer", LayerKind::Pixel), false);
    let source = tree.add(None, LayerInfo::new("Dragged layer", LayerKind::Pixel), false);
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "Dragged layer").center();

    let to = at(&row(&fixture, "Styled group"), 0.5);
    assert_eq!(
        dropped(&mut fixture, &app, from, to),
        Some((vec![source], group, LayerPosition::Into, false)),
        "the middle of an empty group with open effects lands inside it"
    );
    let to = at(&row(&fixture, "Styled group"), 0.1);
    assert_eq!(
        dropped(&mut fixture, &app, from, to),
        Some((vec![source], group, LayerPosition::Before, false)),
        "its top edge still lands before it"
    );
}

/// Three top-level layers: "Upper" and "Middle", both empty, and "Lower", open over "First" and "Last". Returns their
/// ids in that order.
fn empty_top_layers() -> (FakeLayers, [u32; 5]) {
    let mut tree = FakeLayers::default();
    let upper = tree.add(None, LayerInfo::new("Upper", LayerKind::Layer), false);
    let middle = tree.add(None, LayerInfo::new("Middle", LayerKind::Layer), false);
    let lower = tree.add(None, LayerInfo::new("Lower", LayerKind::Layer), true);
    let first = tree.add(Some(lower), LayerInfo::new("First", LayerKind::Path), false);
    let last = tree.add(Some(lower), LayerInfo::new("Last", LayerKind::Path), false);
    (tree, [upper, middle, lower, first, last])
}

/// An empty top-level layer takes a drop into itself over its middle, as an empty sublayer does; over its edges the
/// drop lands beside it. (storytold/vectorcraft#10580)
#[trial]
fn an_empty_top_level_layer_takes_a_drop_over_its_middle() {
    let (tree, [upper, middle, _, first, _]) = empty_top_layers();
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "First").center();
    for (share, into, target, position) in
        [(0.5, true, upper, LayerPosition::Into), (0.1, false, upper, LayerPosition::Before), (0.9, false, middle, LayerPosition::Before)]
    {
        let to = at(&row(&fixture, "Upper"), share);
        let (mark, landed) = marked_drop(&mut fixture, &app, from, to);
        assert_eq!(matches!(mark, Some(DropMark::Into(_))), into, "Upper at {share}: {mark:?}");
        assert_eq!(landed, Some((vec![first], target, position, false)), "Upper at {share}");
    }
}

/// Where the tree keeps a row off the top level, a drop anywhere over a top-level row goes into that row, with the mark
/// on it, and a drop below the last row of a layer stays in the layer at every indent. A row the tree lets lie there
/// still lands beside the top-level rows. A top-level leaf shows no mark and takes no drop. (storytold/vectorcraft#10580)
#[trial]
fn a_row_kept_off_the_top_level_lands_in_the_row_under_the_pointer() {
    let (mut tree, [upper, middle, lower, first, last]) = empty_top_layers();
    tree.layers_on_top = true;
    let below = tree.add(None, LayerInfo::new("Bottom", LayerKind::Layer), false);
    tree.add(None, LayerInfo::new("Pixel", LayerKind::Pixel), false);
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "First").center();
    for (name, layer) in [("Upper", upper), ("Middle", middle), ("Bottom", below)] {
        for share in [0.1, 0.5, 0.9] {
            let to = at(&row(&fixture, name), share);
            let (mark, landed) = marked_drop(&mut fixture, &app, from, to);
            let Some(DropMark::Into(marked)) = mark else { panic!("{name} at {share} is marked as the target: {mark:?}") };
            assert!(marked.contains(to), "the mark of {name} at {share} is on the row under the pointer");
            assert_eq!(landed, Some((vec![first], layer, LayerPosition::Into, false)), "{name} at {share}");
        }
    }
    for share in [0.1, 0.5, 0.9] {
        let to = at(&row(&fixture, "Pixel"), share);
        assert_eq!(marked_drop(&mut fixture, &app, from, to), (None, None), "Pixel at {share}");
    }
    let end = row(&fixture, "Last").rect;
    for x in [end.left() + 2.0, end.center().x] {
        let (mark, landed) = marked_drop(&mut fixture, &app, from, Pos2::new(x, end.bottom() - 2.0));
        assert!(matches!(mark, Some(DropMark::Line { .. })), "a line below Last: {mark:?}");
        assert_eq!(landed, Some((vec![first], last, LayerPosition::After, false)), "below Last at {x}");
    }
    let from = row(&fixture, "Lower").center();
    let to = at(&row(&fixture, "Upper"), 0.1);
    let (mark, landed) = marked_drop(&mut fixture, &app, from, to);
    assert!(matches!(mark, Some(DropMark::Line { .. })), "a layer lands above Upper: {mark:?}");
    assert_eq!(landed, Some((vec![lower], upper, LayerPosition::Before, false)));
}

/// Layers the tree keeps at the top level take the nearest gap between two top-level layers wherever they are held,
/// with a line across the whole row, and never go into one. A drag that mixes them with other rows follows the other
/// rules, and rows the top level refuses as well land nowhere.
#[trial]
fn layers_bound_to_the_top_level_drop_only_between_top_level_layers() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let (mut tree, [upper, middle, lower, first, _]) = empty_top_layers();
        tree.layers_on_top = true;
        tree.only_on_top = vec![upper, middle, lower, first];
        let (mut fixture, app) = rig(tree);
        fixture.direction(direction).settle();
        let from = row(&fixture, "Upper").center();
        let (before_lower, after_lower) =
            (Some((vec![upper], lower, LayerPosition::Before, false)), Some((vec![upper], lower, LayerPosition::After, false)));
        for (name, share, landed) in [
            ("Upper", 0.9, None),
            ("Middle", 0.1, None),
            ("Middle", 0.6, before_lower.clone()),
            ("Middle", 0.9, before_lower.clone()),
            ("Lower", 0.5, before_lower.clone()),
            ("Lower", 0.9, before_lower.clone()),
            ("First", 0.1, before_lower.clone()),
            ("First", 0.9, after_lower.clone()),
            ("Last", 0.6, after_lower.clone()),
            ("Last", 0.9, after_lower.clone()),
            ("Last", 2.0, after_lower.clone()),
        ] {
            let target = row(&fixture, name);
            let (mark, to) = marked_drop(&mut fixture, &app, from, at(&target, share));
            assert_eq!(to, landed, "{direction:?}, {name} at {share}");
            let Some(DropMark::Line { from, to, .. }) = mark else { panic!("{direction:?}, {name} at {share}: {mark:?}") };
            assert!((from.x - to.x).abs() >= target.rect.width() - 1.0, "{direction:?}: the line spans the row at the top level");
        }
        let (path, middle_row) = (row(&fixture, "First").center(), at(&row(&fixture, "Middle"), 0.5));
        assert_eq!(marked_drop(&mut fixture, &app, path, middle_row), (None, None), "{direction:?}: the top level refuses First");
    }

    let (mut tree, [upper, middle, _, _, last]) = empty_top_layers();
    tree.layers_on_top = true;
    tree.only_on_top = vec![upper, middle];
    tree.selection = LayerSelection::new(vec![last, upper], Some(upper), LayerPart::Pixels);
    let (mut fixture, app) = rig(tree);
    let (from, to) = (row(&fixture, "Upper").center(), at(&row(&fixture, "Middle"), 0.5));
    let (_, landed) = marked_drop(&mut fixture, &app, from, to);
    assert_eq!(landed.map(|(_, target, position, _)| (target, position)), Some((middle, LayerPosition::Into)), "a mixed drag");
}

/// While a filter lists a row without the layer that holds it, a layer bound to the top level is refused beside that row
/// instead of joining its layer.
#[trial]
fn a_layer_bound_to_the_top_level_stays_out_of_a_group_the_filter_left_out() {
    let mut tree = FakeLayers::default();
    let holder = tree.add(None, LayerInfo::new("Layer", LayerKind::Layer), true);
    tree.add(Some(holder), LayerInfo::new("Kept art", LayerKind::Path), false);
    let below = tree.add(None, LayerInfo::new("Kept empty", LayerKind::Layer), false);
    tree.only_on_top = vec![holder, below];
    let (mut fixture, app) = filtered_rig(tree, FilterBy::Name, "kept");
    let (from, to) = (row(&fixture, "Kept empty").center(), at(&row(&fixture, "Kept art"), 0.1));
    assert_eq!(marked_drop(&mut fixture, &app, from, to), (None, None));
}

/// A stacking key takes a layer bound to the top level past whole top-level layers, never into an open one.
#[trial]
fn stacking_keys_take_a_layer_bound_to_the_top_level_past_whole_layers() {
    let all_the_way = Modifiers::COMMAND | Modifiers::SHIFT;
    let (_, [upper, middle, lower, ..]) = empty_top_layers();
    for (name, key, mods, landed) in [
        ("Middle", Key::OpenBracket, Modifiers::COMMAND, Some((vec![middle], lower, LayerPosition::After, false))),
        ("Upper", Key::OpenBracket, Modifiers::COMMAND, Some((vec![upper], lower, LayerPosition::Before, false))),
        ("Upper", Key::OpenBracket, all_the_way, Some((vec![upper], lower, LayerPosition::After, false))),
        ("Lower", Key::CloseBracket, Modifiers::COMMAND, Some((vec![lower], middle, LayerPosition::Before, false))),
        ("Lower", Key::OpenBracket, Modifiers::COMMAND, None),
        ("Upper", Key::CloseBracket, all_the_way, None),
    ] {
        let (mut tree, _) = empty_top_layers();
        tree.only_on_top = vec![upper, middle, lower];
        let (mut fixture, app) = rig(tree);
        let at = row(&fixture, name).center();
        fixture.click_at(at).settle();
        take(&app);
        fixture.key(key, mods).settle();
        assert_eq!(layer_drop(&take(&app)), landed, "{name} with {key:?} and {mods:?}");
    }
}

/// The host is asked about the layer the drop lands in: a layer that takes nothing shows no mark over its middle or
/// its edges, and the layer beside it still takes the drop.
#[trial]
fn a_drop_into_a_top_level_layer_that_refuses_it_shows_no_mark() {
    let (mut tree, [upper, middle, _, first, _]) = empty_top_layers();
    tree.layers_on_top = true;
    tree.refuses = Some(upper);
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "First").center();
    for share in [0.1, 0.5, 0.9] {
        let to = at(&row(&fixture, "Upper"), share);
        assert_eq!(marked_drop(&mut fixture, &app, from, to), (None, None), "Upper at {share}");
    }
    let to = at(&row(&fixture, "Middle"), 0.1);
    let (mark, landed) = marked_drop(&mut fixture, &app, from, to);
    assert!(mark.is_some(), "Middle takes the drop");
    assert_eq!(landed, Some((vec![first], middle, LayerPosition::Into, false)));
}

/// The panel over `tree` with a filter of type `by` searching for `name`.
fn filtered_rig(tree: FakeLayers, by: FilterBy, name: &str) -> (Fixture, Shared) {
    let app = Rc::new(RefCell::new(App { tree: Tracked::new(tree), events: Vec::new() }));
    let shared = Rc::clone(&app);
    let mut filter = LayerFilter::default();
    filter.by = by;
    filter.name = name.into();
    let mut fixture = Fixture::new(move |ui| {
        let App { tree, events } = &mut *shared.borrow_mut();
        events.extend(LayersPanel::new(tree).filter_types([by]).filter(Bind::bound(&mut filter)).show(ui).events);
    });
    fixture.room(PANEL);
    fixture.settle();
    (fixture, app)
}

/// A filter that leaves out only rows inside listed layers keeps every depth, so a drop over an edge of a top-level
/// layer goes into it; one that leaves out the layer holding a row lists that row at the top, where a drop beside a
/// top-level layer shows no mark and lands nowhere.
#[trial]
fn a_name_filter_keeps_drops_off_the_top_level_while_the_depths_hold() {
    for (layer_name, listed) in [("Kept layer", true), ("Layer", false)] {
        let mut tree = FakeLayers::default();
        tree.layers_on_top = true;
        let holder = tree.add(None, LayerInfo::new(layer_name, LayerKind::Layer), true);
        let art = tree.add(Some(holder), LayerInfo::new("Kept art", LayerKind::Path), false);
        tree.add(Some(holder), LayerInfo::new("Other art", LayerKind::Path), false);
        let below = tree.add(None, LayerInfo::new("Kept empty", LayerKind::Layer), false);
        let (mut fixture, app) = filtered_rig(tree, FilterBy::Name, "kept");
        assert!(fixture.by_label("Other art").is_none(), "the filter leaves a path out");
        let from = row(&fixture, "Kept art").center();
        let to = at(&row(&fixture, "Kept empty"), 0.9);
        let (mark, landed) = marked_drop(&mut fixture, &app, from, to);
        if listed {
            assert!(matches!(mark, Some(DropMark::Into(_))), "{layer_name}: {mark:?}");
            assert_eq!(landed, Some((vec![art], below, LayerPosition::Into, false)), "{layer_name}");
        } else {
            assert_eq!((mark, landed), (None, None), "{layer_name}");
        }
    }
}

/// An Objects filter keeps the layers that hold what it lists at their own depth, so a drop below the last listed row
/// of a layer stays in that layer, and one over an edge of a top-level layer goes into it.
#[trial]
fn a_drop_among_rows_an_objects_filter_keeps_lands_in_the_layer_shown() {
    let (mut tree, [_, _, _, first, last]) = empty_top_layers();
    tree.layers_on_top = true;
    let below = tree.add(None, LayerInfo::new("Bottom", LayerKind::Layer), true);
    tree.add(Some(below), LayerInfo::new("Last too", LayerKind::Path), false);
    let (mut fixture, app) = filtered_rig(tree, FilterBy::Objects, "st");
    assert!(fixture.by_label("Upper").is_none(), "the filter left the empty layers out");
    let from = row(&fixture, "First").center();
    let end = at(&row(&fixture, "Last"), 0.9);
    let (_, landed) = marked_drop(&mut fixture, &app, from, end);
    assert_eq!(landed, Some((vec![first], last, LayerPosition::After, false)), "below Last");
    let edge = at(&row(&fixture, "Bottom"), 0.1);
    let (_, landed) = marked_drop(&mut fixture, &app, from, edge);
    assert_eq!(landed, Some((vec![first], below, LayerPosition::Into, false)), "the top edge of Bottom");
}

/// With the rows focused on a layer that has effects, Shift+Right opens its effects and Shift+Left closes them.
#[trial]
fn shift_right_and_left_open_and_close_the_active_layers_effects() {
    let (mut fixture, app) = rig(FakeLayers::sample());
    let styled = row(&fixture, "Styled");
    fixture.click(&styled).idle(2);
    take(&app);
    let fx = |events: Vec<LayersEvent<u32>>| -> Vec<(u32, bool)> {
        events.into_iter().filter_map(|event| if let LayersEvent::FxOpen { layer, open, .. } = event { Some((layer, open)) } else { None }).collect()
    };
    fixture.key(Key::ArrowRight, Modifiers::SHIFT).idle(2);
    assert_eq!(fx(take(&app)), [(7, true)], "Shift+Right opens the effects");
    fixture.key(Key::ArrowLeft, Modifiers::SHIFT).idle(2);
    assert_eq!(fx(take(&app)), [(7, false)], "Shift+Left closes them");
}

#[trial]
fn pointer_selection_can_leave_keyboard_focus_outside_the_layers_rows() {
    for setting in [None, Some(false)] {
        let (mut fixture, app) = rig_with_focus_on_press(FakeLayers::sample(), setting);
        let styled = row(&fixture, "Styled");
        fixture.click(&styled).idle(2);
        assert_eq!(app.borrow().tree.selection.active, Some(7), "click selects the layer");
        assert_eq!(fixture.focused_stop().is_some(), setting.is_none(), "only the default takes focus on click");
        if setting.is_some() {
            fixture.key(Key::ArrowDown, Modifiers::NONE).idle(2);
            assert_eq!(app.borrow().tree.selection.active, Some(7), "unfocused rows do not take the arrow");
        }
        fixture.access(AccessActionKind::Focus, &styled).idle(2);
        assert_eq!(focused_key(fixture.tree()), styled.node, "explicit row focus still works");
        fixture.key(Key::ArrowDown, Modifiers::NONE).idle(2);
        assert_eq!(app.borrow().tree.selection.active, Some(8), "focused rows navigate to the next layer");
    }
}

/// The sample tree's panel with only the layer Styled selected and `reselect_on_click` as `on` says, not set for `None`.
fn styled_rig(on: Option<bool>) -> (Fixture, Shared) {
    let mut tree = FakeLayers::sample();
    tree.selection = LayerSelection::new(vec![7], Some(7), LayerPart::Pixels);
    let app = Rc::new(RefCell::new(App { tree: Tracked::new(tree), events: Vec::new() }));
    let shared = Rc::clone(&app);
    let mut fixture = Fixture::new(move |ui| {
        let App { tree, events } = &mut *shared.borrow_mut();
        let panel = LayersPanel::new(tree);
        let panel = if let Some(on) = on { panel.reselect_on_click(on) } else { panel };
        let out = panel.show(ui);
        for event in &out.events {
            apply(tree, event);
        }
        events.extend(out.events);
    });
    fixture.room(PANEL);
    fixture.settle();
    (fixture, app)
}

/// The selects the panel has reported since the last call.
fn take_selects(app: &Shared) -> Vec<LayerSelect<u32>> {
    take(app).into_iter().filter_map(|event| if let LayersEvent::Select(select) = event { Some(select) } else { None }).collect()
}

/// An access click on `target` in the frame the primary button goes down beside the panel, then the button's release.
fn access_click_with_a_press_elsewhere(fixture: &mut Fixture, target: &Target) {
    let beside = Pos2::new(700.0, 300.0);
    fixture.frame(vec![pointer::moved(beside)]);
    fixture.frame(vec![access_request_on(AccessActionKind::Click, target), pointer::press(beside)]);
    fixture.frame(vec![pointer::release(beside)]).idle(2);
}

/// The selects the panel of `styled_rig` reports while Styled is clicked, tapped (pressed and released in one frame),
/// Alt+clicked, double clicked, given an access click, given one in the frame the primary button goes down elsewhere,
/// clicked with Shift held from after the press, Alt+clicked on its effects badge and clicked on its thumbnail, in that
/// order.
fn reselects(on: Option<bool>) -> [Vec<LayerSelect<u32>>; 9] {
    let (mut fixture, app) = styled_rig(on);
    let styled = row(&fixture, "Styled");
    let selects = || take_selects(&app);
    // Long enough that the next press is not the second one of a double click.
    let apart = 60;
    fixture.click(&styled).idle(apart);
    let click = selects();
    fixture.frame(vec![pointer::press(styled.center()), pointer::release(styled.center())]).idle(apart);
    let tap = selects();
    fixture.hold(Modifiers::ALT).click(&styled).hold(Modifiers::NONE).idle(apart);
    let alt = selects();
    fixture.click(&styled).click(&styled).idle(apart);
    let double = selects();
    fixture.access(AccessActionKind::Click, &styled).idle(2);
    let access = selects();
    access_click_with_a_press_elsewhere(&mut fixture, &styled);
    let overlapped = selects();
    fixture.idle(apart).press(&styled).hold(Modifiers::SHIFT);
    fixture.frame_held(vec![pointer::release(styled.center())]).hold(Modifiers::NONE).idle(apart);
    let shift = selects();
    let badge = testing::fx_badge_rect(fixture.ctx(), styled.node.into()).expect("the layer's effects badge");
    fixture.hold(Modifiers::ALT).click_at(badge.center()).hold(Modifiers::NONE).idle(apart);
    let on_badge = selects();
    let info = app.borrow().tree.info(&7);
    let thumb = testing::thumb_rect(fixture.ctx(), styled.node.into(), &info, LayerPart::Pixels).expect("the layer's thumbnail");
    fixture.click_at(thumb.center()).idle(2);
    [click, tap, alt, double, access, overlapped, shift, on_badge, selects()]
}

/// `reselect_on_click` reports each click on the only selected row with its modifiers, a double click once, and
/// nothing for an access click, also with a press elsewhere in its frame, for a click that ends with Shift held or for an
/// Alt+click on the effects badge; without it none of them reports a select. A thumbnail click reports one either way.
#[trial]
fn a_click_on_the_only_selected_row_is_a_select_only_with_reselect_on_click() {
    let styled = |mods| {
        let mut select = LayerSelect::new(SelectionChange::Set(vec![7]), None).by_click();
        select.mods = mods;
        select
    };
    let alt = Mods { alt: true, ..Mods::NONE };
    let thumb = LayerSelect::new(SelectionChange::Set(vec![7]), Some(LayerPart::Pixels)).by_click();
    let plain = || vec![styled(Mods::NONE)];
    let none = Vec::new;
    let on = [plain(), plain(), vec![styled(alt)], plain(), none(), none(), none(), none(), vec![thumb.clone()]];
    assert_eq!(reselects(Some(true)), on, "on");
    for off in [None, Some(false)] {
        assert_eq!(reselects(off), [none(), none(), none(), none(), none(), none(), none(), none(), vec![thumb.clone()]], "{off:?}");
    }
}

/// An access click that selects another row is no row click, also when the primary button goes down elsewhere in its
/// frame.
#[trial]
fn an_access_click_that_selects_a_row_is_no_row_click_beside_a_press_elsewhere() {
    let (mut fixture, app) = styled_rig(None);
    let title = row(&fixture, "Title");
    access_click_with_a_press_elsewhere(&mut fixture, &title);
    assert_eq!(take_selects(&app), [LayerSelect::new(SelectionChange::Set(vec![4]), None)]);
}

/// A memoized view of the panel over the app's model; it applies what the panel reports to the model and sends it on.
#[derive(MemoProps)]
struct PanelView<'a> {
    model: &'a mut Tracked<FakeLayers>,
    events: Outbox<'a, LayersEvent<u32>>,
}

fn panel_view(props: &mut PanelView<'_>, ui: &mut Ui) {
    let out = LayersPanel::new(props.model).show(ui);
    for event in out.events {
        apply(props.model, &event);
        props.events.send(event);
    }
}

/// A row's access focus action, as a screen reader or a test driver gives it, puts key focus in the rows with the
/// lead on that row: the access focus lands on the row's node.
/// So does it while the panel is a settled memoized view that replays its last run.
#[trial]
fn a_rows_access_focus_action_leads_the_focused_rows_to_it() {
    let settled = || {
        let mut model = Tracked::new(FakeLayers::sample());
        let mut events = Vec::new();
        let mut fixture = Fixture::new(move |ui| {
            MemoView::new("layers", PanelView { model: &mut model, events: Outbox::new(&mut events) }, panel_view).show(ui);
        });
        fixture.room(PANEL);
        fixture.settle();
        fixture
    };
    for mut fixture in [rig(FakeLayers::sample()).0, settled()] {
        let styled = row(&fixture, "Styled");
        fixture.access(AccessActionKind::Focus, &styled).idle(2);
        assert!(fixture.focused_stop().is_some(), "the rows hold key focus");
        assert_eq!(focused_key(fixture.tree()), styled.node, "the access focus is on the row");
    }
}

/// A group with one layer in it, its effects showing, and two layers below it, the lower one to drag; open or closed.
/// Returns the group and the dragged layer.
fn styled_group(open: bool) -> (FakeLayers, u32, u32) {
    let mut tree = FakeLayers::default();
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), open);
    tree.add(Some(group), LayerInfo::new("Inside", LayerKind::Pixel), false);
    tree.layer_mut(group).info.has_effects = true;
    tree.layer_mut(group).effects_open = true;
    tree.layer_mut(group).effects = Some(effects(&["Drop Shadow", "Stroke"]));
    tree.add(None, LayerInfo::new("Below", LayerKind::Pixel), false);
    let source = tree.add(None, LayerInfo::new("Dragged", LayerKind::Pixel), false);
    (tree, group, source)
}

/// Where a released layer drag lands: the layers, the target, the position and whether it copies.
type Landed = Option<(Vec<u32>, u32, LayerPosition, bool)>;

/// The drop mark shown while a layer dragged from `from` is held at `to`, and where it lands once released there.
fn marked_drop(fixture: &mut Fixture, app: &Shared, from: Pos2, to: Pos2) -> (Option<DropMark>, Landed) {
    take(app);
    fixture.idle(6);
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(from + DRAG_STEP)]);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame(vec![pointer::moved(to)]);
    let mark = drag::mark(fixture.ctx());
    fixture.frame(vec![pointer::release(to)]);
    fixture.idle(2);
    (mark, layer_drop(&take(app)))
}

/// A layer dropped on a closed group lands first inside it, also when the group's effects show under its row: over the
/// middle and over the lower edge, which would otherwise draw a line between the group and its effects.
/// (storytold/photocraft#21376)
#[trial]
fn a_drop_on_a_closed_group_with_effects_lands_first_inside_it() {
    let (tree, group, source) = styled_group(false);
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "Dragged").center();
    for share in [0.5, 0.9] {
        let to = at(&row(&fixture, "Group"), share);
        let (mark, landed) = marked_drop(&mut fixture, &app, from, to);
        assert!(matches!(mark, Some(DropMark::Into(_))), "the group row is marked as the target at {share}: {mark:?}");
        assert_eq!(landed, Some((vec![source], group, LayerPosition::Into, false)), "Group at {share}");
    }
}

/// The lower edge of an open group whose effects show under its row marks the group row, not a line between the group
/// and its effects, and the release lands first inside the group. (storytold/photocraft#21376)
#[trial]
fn the_lower_edge_of_an_open_group_with_effects_marks_the_group() {
    let (tree, group, source) = styled_group(true);
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "Dragged").center();
    let group_row = row(&fixture, "Group");
    let to = at(&group_row, 0.9);
    let (mark, landed) = marked_drop(&mut fixture, &app, from, to);
    let Some(DropMark::Into(marked)) = mark else { panic!("the group row is marked as the target: {mark:?}") };
    assert_eq!(marked, group_row.rect, "the mark is on the group row");
    assert_eq!(landed, Some((vec![source], group, LayerPosition::Into, false)), "the drop lands first inside the group");
}

/// A sublayer with no children takes a drop into itself, also over its lower edge when its effects show under its row:
/// the mark is on the row, not a line above the effects, and the release lands inside it.
/// (storytold/photocraft#21376)
#[trial]
fn a_drop_on_an_empty_sublayer_with_effects_lands_inside_it_over_the_lower_edge() {
    let mut tree = FakeLayers::default();
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), true);
    let sub = tree.add(Some(group), LayerInfo::new("Sub", LayerKind::Layer), false);
    tree.layer_mut(sub).info.has_effects = true;
    tree.layer_mut(sub).effects_open = true;
    tree.layer_mut(sub).effects = Some(effects(&["Drop Shadow", "Stroke"]));
    let source = tree.add(None, LayerInfo::new("Dragged", LayerKind::Pixel), false);
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "Dragged").center();
    for share in [0.5, 0.9] {
        let to = at(&row(&fixture, "Sub"), share);
        let (mark, landed) = marked_drop(&mut fixture, &app, from, to);
        assert!(matches!(mark, Some(DropMark::Into(_))), "the sublayer row is marked as the target at {share}: {mark:?}");
        assert_eq!(landed, Some((vec![source], sub, LayerPosition::Into, false)), "Sub at {share}");
    }
}

/// No drop line shows above or among a layer's effects rows, open group or closed, and a release there moves nothing.
/// (storytold/photocraft#21376)
#[trial]
fn no_drop_lands_above_or_among_a_layers_effects_rows() {
    for open in [false, true] {
        let (tree, _, _) = styled_group(open);
        let (mut fixture, app) = rig(tree);
        let from = row(&fixture, "Dragged").center();
        for name in ["Effects", "Drop Shadow", "Stroke"] {
            let to = at(&row(&fixture, name), 0.1);
            assert_eq!(marked_drop(&mut fixture, &app, from, to), (None, None), "the top of {name}, group open: {open}");
        }
    }
    let mut tree = FakeLayers::default();
    let styled = tree.add(None, LayerInfo::new("Styled", LayerKind::Pixel), false);
    tree.layer_mut(styled).info.has_effects = true;
    tree.layer_mut(styled).effects_open = true;
    tree.layer_mut(styled).effects = Some(effects(&["Stroke"]));
    tree.add(None, LayerInfo::new("Dragged", LayerKind::Pixel), false);
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "Dragged").center();
    let to = at(&row(&fixture, "Styled"), 0.9);
    assert_eq!(marked_drop(&mut fixture, &app, from, to), (None, None), "the lower edge of a layer above its effects");
}

/// Below an open group's effects rows, where its layers start, a drop lands first inside the group, not after it.
/// (storytold/photocraft#21376)
#[trial]
fn below_an_open_groups_effects_a_drop_lands_first_inside_it() {
    let (tree, group, source) = styled_group(true);
    let (mut fixture, app) = rig(tree);
    let from = row(&fixture, "Dragged").center();
    for (name, share) in [("Stroke", 0.9), ("Inside", 0.1)] {
        let to = at(&row(&fixture, name), share);
        assert_eq!(dropped(&mut fixture, &app, from, to), Some((vec![source], group, LayerPosition::Into, false)), "{name} at {share}");
    }
}

/// Send Backward on a layer right above an open group whose effects show steps into the group, as it does when the
/// group shows no effects: the gap below the group's row is not refused for the effects rows that follow it.
/// (storytold/photocraft#21376)
#[trial]
fn send_backward_on_a_layer_above_an_open_group_with_effects_steps_into_it() {
    let mut tree = FakeLayers::default();
    let top = tree.add(None, LayerInfo::new("Top", LayerKind::Pixel), false);
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), true);
    tree.add(Some(group), LayerInfo::new("Inside", LayerKind::Pixel), false);
    tree.layer_mut(group).info.has_effects = true;
    tree.layer_mut(group).effects_open = true;
    tree.layer_mut(group).effects = Some(effects(&["Drop Shadow", "Stroke"]));
    tree.add(None, LayerInfo::new("Below", LayerKind::Pixel), false);
    let (mut fixture, app) = rig(tree);
    take(&app);
    let top_row = row(&fixture, "Top").center();
    fixture.click_at(top_row).settle();
    take(&app);
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).settle();
    assert_eq!(layer_drop(&take(&app)), Some((vec![top], group, LayerPosition::Into, false)));
}

/// Send Backward enters an open sublayer showing effects as it enters an open group: the gap below any open row with
/// children is a drop into it, not only a group's. (storytold/photocraft#21376)
#[trial]
fn send_backward_on_a_layer_above_an_open_sublayer_with_effects_steps_into_it() {
    let mut tree = FakeLayers::default();
    let layer = tree.add(None, LayerInfo::new("Layer 1", LayerKind::Layer), true);
    let top = tree.add(Some(layer), LayerInfo::new("Top", LayerKind::Path), false);
    let sublayer = tree.add(Some(layer), LayerInfo::new("Sublayer", LayerKind::Layer), true);
    tree.add(Some(sublayer), LayerInfo::new("Inside", LayerKind::Path), false);
    tree.layer_mut(sublayer).info.has_effects = true;
    tree.layer_mut(sublayer).effects_open = true;
    tree.layer_mut(sublayer).effects = Some(effects(&["Drop Shadow", "Stroke"]));
    let (mut fixture, app) = rig(tree);
    take(&app);
    let top_row = row(&fixture, "Top").center();
    fixture.click_at(top_row).settle();
    take(&app);
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).settle();
    assert_eq!(layer_drop(&take(&app)), Some((vec![top], sublayer, LayerPosition::Into, false)));
}

/// Where a stacking key takes rows: the target and the place beside it, `None` where nothing moves.
type Spot = Option<(u32, LayerPosition)>;

/// What lies beside the layer whose rows the stacking keys move, or what that layer is.
#[derive(Clone, Copy, Debug)]
enum Beside {
    Open,
    Closed,
    Locked,
    Hidden,
    /// The layer of the rows takes a drop only with Cmd/Ctrl held, as a locked one does.
    OwnLocked,
    /// The group in that layer does.
    OwnGroupLocked,
}

/// The stacking keys keep rows that may not lie at the top level in the layer or group that holds them: one place is past
/// the next row there with everything in it, all the way is its top or bottom, and at the edge, or with rows of several
/// layers or groups, nothing moves. What the layers beside it are changes nothing.
#[trial]
fn stacking_keys_keep_rows_off_the_top_level_in_their_layer_or_group() {
    use LayerPosition::{After, Before, Into};
    for beside in [Beside::Open, Beside::Closed, Beside::Locked, Beside::Hidden, Beside::OwnLocked, Beside::OwnGroupLocked] {
        let mut tree = FakeLayers::default();
        tree.layers_on_top = true;
        let neighbour = |tree: &mut FakeLayers, name: &str| {
            let mut info = LayerInfo::new(name, LayerKind::Layer);
            info.visible = !matches!(beside, Beside::Hidden);
            let layer = tree.add(None, info, !matches!(beside, Beside::Closed));
            tree.add(Some(layer), LayerInfo::new(format!("In {name}"), LayerKind::Path), false);
            layer
        };
        let above = neighbour(&mut tree, "Above");
        let home = tree.add(None, LayerInfo::new("Home", LayerKind::Layer), true);
        let path = |tree: &mut FakeLayers, parent: u32, name: &str| tree.add(Some(parent), LayerInfo::new(name, LayerKind::Path), false);
        let [top, mid] = ["top", "mid"].map(|name| path(&mut tree, home, name));
        let group = tree.add(Some(home), LayerInfo::new("group", LayerKind::Group), true);
        // Its effects rows lie above its first row.
        let styled = tree.layer_mut(group);
        (styled.info.has_effects, styled.effects_open, styled.effects) = (true, true, Some(effects(&["Drop Shadow", "Stroke"])));
        let [g1, g2, g3] = ["g1", "g2", "g3"].map(|name| path(&mut tree, group, name));
        let bottom = path(&mut tree, home, "bottom");
        neighbour(&mut tree, "Below");
        match beside {
            Beside::Locked => tree.needs_cmd = Some(above),
            Beside::OwnLocked => tree.needs_cmd = Some(home),
            Beside::OwnGroupLocked => tree.needs_cmd = Some(group),
            _ => {}
        }
        let (mut fixture, app) = rig(tree);
        // The rows that move, then where Cmd+], Cmd+Shift+], Cmd+[ and Cmd+Shift+[ take them.
        let cases: [(&[&str], &[u32], [Spot; 4]); 11] = [
            (&["top"], &[top], [None, None, Some((group, Before)), Some((bottom, After))]),
            (&["mid"], &[mid], [Some((home, Into)), Some((home, Into)), Some((bottom, Before)), Some((bottom, After))]),
            (&["group"], &[group], [Some((mid, Before)), Some((home, Into)), Some((bottom, After)), Some((bottom, After))]),
            (&["bottom"], &[bottom], [Some((group, Before)), Some((home, Into)), None, None]),
            (&["g1"], &[g1], [None, None, Some((g3, Before)), Some((g3, After))]),
            (&["g2"], &[g2], [Some((group, Into)), Some((group, Into)), Some((g3, After)), Some((g3, After))]),
            (&["g3"], &[g3], [Some((g2, Before)), Some((group, Into)), None, None]),
            (&["top", "mid"], &[top, mid], [None, None, Some((bottom, Before)), Some((bottom, After))]),
            (&["g1", "g3"], &[g1, g3], [None, Some((group, Into)), None, Some((g2, After))]),
            (&["mid", "g2"], &[mid, g2], [None; 4]),
            (&["bottom", "Below"], &[], [None; 4]),
        ];
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let keys =
            [(Key::CloseBracket, Modifiers::COMMAND), (Key::CloseBracket, shift), (Key::OpenBracket, Modifiers::COMMAND), (Key::OpenBracket, shift)];
        for (names, moved, landed) in cases {
            for (at, name) in names.iter().enumerate() {
                let at_row = row(&fixture, name).center();
                fixture.hold(if at == 0 { Modifiers::NONE } else { Modifiers::COMMAND }).click_at(at_row).idle(40);
            }
            fixture.hold(Modifiers::NONE).settle();
            for ((key, mods), landed) in keys.into_iter().zip(landed) {
                take(&app);
                fixture.key(key, mods).settle();
                let expected = landed.map(|(target, position)| (moved.to_vec(), target, position, false));
                assert_eq!(layer_drop(&take(&app)), expected, "{names:?} with {key:?} and {mods:?}, {beside:?}");
            }
        }
    }
}

/// A sublayer steps into an open sublayer below it, except where no layer may lie at the top level either, as while an app
/// isolates one layer: there it stays in its parent and goes past.
#[trial]
fn a_stacking_key_keeps_a_sublayer_of_an_isolated_layer_in_its_parent() {
    for isolated in [false, true] {
        let mut tree = FakeLayers::default();
        (tree.layers_on_top, tree.isolated) = (true, isolated);
        let layer = tree.add(None, LayerInfo::new("Layer", LayerKind::Layer), true);
        let [a, b] = ["A", "B"].map(|name| tree.add(Some(layer), LayerInfo::new(name, LayerKind::Layer), true));
        tree.add(Some(b), LayerInfo::new("In B", LayerKind::Path), false);
        let (mut fixture, app) = rig(tree);
        let at = row(&fixture, "A").center();
        fixture.click_at(at).settle();
        take(&app);
        fixture.key(Key::OpenBracket, Modifiers::COMMAND).settle();
        let position = if isolated { LayerPosition::After } else { LayerPosition::Into };
        assert_eq!(layer_drop(&take(&app)), Some((vec![a], b, position, false)), "isolated: {isolated}");
    }
}

/// While a filter lists rows without the layers that hold them, a stacking key moves a row only beside a row of its own
/// layer.
#[trial]
fn stacking_keys_keep_filtered_rows_in_their_layer() {
    let mut tree = FakeLayers::default();
    tree.layers_on_top = true;
    let [[a1, a2], [b1, b2]] = ["a", "b"].map(|name| {
        let layer = tree.add(None, LayerInfo::new(format!("Layer {name}"), LayerKind::Layer), true);
        [1, 2].map(|n| tree.add(Some(layer), LayerInfo::new(format!("find {name}{n}"), LayerKind::Path), false))
    });
    let app: Shared = Rc::new(RefCell::new(App { tree: Tracked::new(tree), events: Vec::new() }));
    let shared = Rc::clone(&app);
    let mut filter = LayerFilter::default();
    (filter.by, filter.name) = (FilterBy::Name, String::from("find"));
    let mut fixture = Fixture::new(move |ui| {
        let app = &mut *shared.borrow_mut();
        let out = LayersPanel::new(&app.tree).filter(Bind::bound(&mut filter)).show(ui);
        app.events.extend(out.events);
    });
    fixture.room(PANEL);
    fixture.settle();
    assert!(fixture.by_label("Layer a").is_none(), "the filter hides the layers");
    let shift = Modifiers::COMMAND | Modifiers::SHIFT;
    for (name, key, mods, landed) in [
        ("find a2", Key::CloseBracket, Modifiers::COMMAND, Some((vec![a2], a1, LayerPosition::Before, false))),
        ("find a1", Key::OpenBracket, Modifiers::COMMAND, Some((vec![a1], a2, LayerPosition::After, false))),
        ("find a1", Key::OpenBracket, shift, Some((vec![a1], a2, LayerPosition::After, false))),
        ("find b2", Key::CloseBracket, shift, Some((vec![b2], b1, LayerPosition::Before, false))),
        ("find a2", Key::OpenBracket, Modifiers::COMMAND, None),
        ("find a2", Key::OpenBracket, shift, None),
        ("find b1", Key::CloseBracket, Modifiers::COMMAND, None),
        ("find b1", Key::CloseBracket, shift, None),
    ] {
        let at = row(&fixture, name).center();
        fixture.click_at(at).idle(40);
        take(&app);
        fixture.key(key, mods).settle();
        assert_eq!(layer_drop(&take(&app)), landed, "{name} with {key:?} and {mods:?}");
    }
}

/// While a filter lists rows without their groups, a stacking key takes a row that stays in its group past the listed
/// rows of the groups between it and the next row of its own: an object in its layer, and a layer bound to the top
/// level. A row that may lie anywhere stays in its own group where the rows of two groups meet.
#[trial]
fn stacking_keys_pass_the_filtered_rows_of_other_groups() {
    // Two rows, a group with two more between them, and the rows of the next group.
    let nested = |held: bool| {
        let mut tree = FakeLayers::default();
        let top = held.then(|| tree.add(None, LayerInfo::new("Holder", LayerKind::Layer), true));
        let kind = if held { LayerKind::Path } else { LayerKind::Layer };
        let first = tree.add(top, LayerInfo::new("find first", kind), false);
        let group = tree.add(top, LayerInfo::new("Between", LayerKind::Group), true);
        for name in ["find inner 1", "find inner 2"] {
            tree.add(Some(group), LayerInfo::new(name, LayerKind::Path), false);
        }
        let last = tree.add(top, LayerInfo::new("find last", kind), false);
        let next = tree.add(None, LayerInfo::new("Next", LayerKind::Layer), true);
        tree.add(Some(next), LayerInfo::new("find other", LayerKind::Path), false);
        (tree, first, last)
    };
    let pressed = |tree: FakeLayers, name: &str, key: Key| {
        let (mut fixture, app) = filtered_rig(tree, FilterBy::Name, "find");
        assert!(fixture.by_label("Between").is_none(), "the filter hides the group");
        let at = row(&fixture, name).center();
        fixture.click_at(at).settle();
        take(&app);
        fixture.key(key, Modifiers::COMMAND).settle();
        layer_drop(&take(&app))
    };
    for (key, from_first) in [(Key::OpenBracket, true), (Key::CloseBracket, false)] {
        let name = if from_first { "find first" } else { "find last" };
        for top_level in [false, true] {
            let (mut tree, first, last) = nested(!top_level);
            if top_level {
                tree.only_on_top = vec![first, last];
            } else {
                tree.layers_on_top = true;
            }
            let landed =
                if from_first { (vec![first], last, LayerPosition::Before, false) } else { (vec![last], first, LayerPosition::After, false) };
            assert_eq!(pressed(tree, name, key), Some(landed), "{name}, bound to the top level: {top_level}");
        }
    }

    // A listed group with a listed row in it is one place, with everything in it.
    let mut tree = FakeLayers::default();
    tree.layers_on_top = true;
    let holder = tree.add(None, LayerInfo::new("Between", LayerKind::Layer), true);
    let first = tree.add(Some(holder), LayerInfo::new("find first", LayerKind::Path), false);
    let group = tree.add(Some(holder), LayerInfo::new("find group", LayerKind::Group), true);
    tree.add(Some(group), LayerInfo::new("find inner", LayerKind::Path), false);
    let last = tree.add(Some(holder), LayerInfo::new("find last", LayerKind::Path), false);
    let below = Some((vec![first], last, LayerPosition::Before, false));
    assert_eq!(pressed(tree.clone(), "find first", Key::OpenBracket), below, "below the group");
    assert_eq!(pressed(tree, "find last", Key::CloseBracket), Some((vec![last], group, LayerPosition::Before, false)), "above the group");

    // Rows that may lie anywhere: the key takes the first of two rows below the second, not into the next group, and
    // takes the second on into it.
    let mut tree = FakeLayers::default();
    let [[a1, a2], [b1, b2]] = ["a", "b"].map(|name| {
        let group = tree.add(None, LayerInfo::new(format!("Group {name}"), LayerKind::Group), true);
        [1, 2].map(|n| tree.add(Some(group), LayerInfo::new(format!("find {name}{n}"), LayerKind::Pixel), false))
    });
    for (name, landed) in [("find a1", (vec![a1], a2, LayerPosition::After, false)), ("find a2", (vec![a2], b2, LayerPosition::Before, false))] {
        let (mut fixture, app) = filtered_rig(tree.clone(), FilterBy::Name, "find");
        let at = row(&fixture, name).center();
        fixture.click_at(at).settle();
        take(&app);
        fixture.key(Key::OpenBracket, Modifiers::COMMAND).settle();
        assert_eq!(layer_drop(&take(&app)), Some(landed), "{name}");
    }
    // A pointer still lands beside the row under the gap: at the top edge of the next group's first row, in that group.
    let (mut fixture, app) = filtered_rig(tree, FilterBy::Name, "find");
    let (from, to) = (row(&fixture, "find a1").center(), at(&row(&fixture, "find b1"), 0.1));
    assert_eq!(marked_drop(&mut fixture, &app, from, to).1, Some((vec![a1], b1, LayerPosition::Before, false)));
}

#[trial]
fn stacking_keys_gather_split_filtered_siblings_at_either_end_of_their_group() {
    for (key, toward_back) in [(Key::OpenBracket, true), (Key::CloseBracket, false)] {
        let mut tree = FakeLayers::default();
        tree.layers_on_top = true;
        let home = tree.add(None, LayerInfo::new("Home", LayerKind::Layer), true);
        let middle = if toward_back { ["find B", "Between"] } else { ["Between", "find B"] };
        let [a, first, second, c] = ["find A", middle[0], middle[1], "find C"].map(|name| {
            let kind = if name == "Between" { LayerKind::Group } else { LayerKind::Path };
            tree.add(Some(home), LayerInfo::new(name, kind), kind == LayerKind::Group)
        });
        let (b, between) = if toward_back { (first, second) } else { (second, first) };
        tree.add(Some(between), LayerInfo::new("find X", LayerKind::Path), false);

        let position = if toward_back { LayerPosition::After } else { LayerPosition::Before };
        let (at_end, end_lead) = if toward_back { ([b, c], "find C") } else { ([a, b], "find B") };
        for (selected, lead, landed) in [([a, c], "find C", Some((vec![a, c], b, position, false))), (at_end, end_lead, None)] {
            tree.selection = LayerSelection::new(selected.to_vec(), Some(selected[1]), LayerPart::Pixels);
            let (mut fixture, app) = filtered_rig(tree.clone(), FilterBy::Name, "find");
            assert!(fixture.by_label("Between").is_none());
            let lead = row(&fixture, lead);
            fixture.access(AccessActionKind::Focus, &lead).settle();
            take(&app);
            fixture.key(key, Modifiers::COMMAND | Modifiers::SHIFT).settle();
            assert_eq!(layer_drop(&take(&app)), landed, "{key:?} with {selected:?}");
        }
    }
}

/// One step from the end of the group moves nothing, where all the way gathers the selected rows there.
#[trial]
fn a_split_selection_at_the_end_of_its_filtered_group_gathers_only_all_the_way() {
    let mut tree = FakeLayers::default();
    tree.layers_on_top = true;
    let home = tree.add(None, LayerInfo::new("Home", LayerKind::Layer), true);
    let [a1, a2, a3] = ["find a1", "find a2", "find a3"].map(|name| tree.add(Some(home), LayerInfo::new(name, LayerKind::Path), false));
    let other = tree.add(None, LayerInfo::new("Other", LayerKind::Layer), true);
    for name in ["find b1", "find b2"] {
        tree.add(Some(other), LayerInfo::new(name, LayerKind::Path), false);
    }
    tree.selection = LayerSelection::new(vec![a1, a3], Some(a3), LayerPart::Pixels);
    let (mut fixture, app) = filtered_rig(tree, FilterBy::Name, "find");
    let lead = row(&fixture, "find a3");
    fixture.access(AccessActionKind::Focus, &lead).settle();
    for (mods, landed) in [(Modifiers::COMMAND, None), (Modifiers::COMMAND | Modifiers::SHIFT, Some((vec![a1, a3], a2, LayerPosition::After, false)))]
    {
        take(&app);
        fixture.key(Key::OpenBracket, mods).settle();
        assert_eq!(layer_drop(&take(&app)), landed, "{mods:?}");
    }
}

#[trial]
fn send_backward_on_the_last_listed_child_leaves_it_before_a_hidden_sibling() {
    let mut tree = FakeLayers::default();
    tree.layers_on_top = true;
    let home = tree.add(None, LayerInfo::new("Home", LayerKind::Layer), true);
    let group = tree.add(Some(home), LayerInfo::new("find group", LayerKind::Group), true);
    tree.add(Some(group), LayerInfo::new("find child", LayerKind::Path), false);
    tree.add(Some(group), LayerInfo::new("Hidden sibling", LayerKind::Path), false);
    tree.add(Some(home), LayerInfo::new("find next", LayerKind::Path), false);
    let (mut fixture, app) = filtered_rig(tree, FilterBy::Name, "find");
    assert!(fixture.by_label("Hidden sibling").is_none());
    let at = row(&fixture, "find child").center();
    fixture.click_at(at).settle();
    take(&app);
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).settle();
    assert_eq!(layer_drop(&take(&app)), None);
}

#[trial]
fn bringing_the_first_listed_child_forward_leaves_it_after_a_hidden_sibling() {
    let mut tree = FakeLayers::default();
    tree.layers_on_top = true;
    let home = tree.add(None, LayerInfo::new("Home", LayerKind::Layer), true);
    let group = tree.add(Some(home), LayerInfo::new("find group", LayerKind::Group), true);
    let styled = tree.layer_mut(group);
    (styled.info.has_effects, styled.effects_open, styled.effects) = (true, true, Some(effects(&[])));
    tree.add(Some(group), LayerInfo::new("Hidden sibling", LayerKind::Path), false);
    tree.add(Some(group), LayerInfo::new("find child", LayerKind::Path), false);
    let (mut fixture, app) = filtered_rig(tree, FilterBy::Name, "find");
    assert!(fixture.by_label("Home").is_none());
    assert!(fixture.by_label("Hidden sibling").is_none());
    assert!(fixture.by_label("Effects").is_some());
    let at = row(&fixture, "find child").center();
    fixture.click_at(at).settle();
    for mods in [Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::COMMAND] {
        take(&app);
        fixture.key(Key::CloseBracket, mods).settle();
        assert_eq!(layer_drop(&take(&app)), None, "{mods:?}");
    }
}

#[trial]
fn bring_forward_to_the_first_slot_of_a_listed_group_reports_into() {
    let mut tree = FakeLayers::default();
    tree.layers_on_top = true;
    let home = tree.add(None, LayerInfo::new("Home", LayerKind::Layer), true);
    let group = tree.add(Some(home), LayerInfo::new("find group", LayerKind::Group), true);
    tree.add(Some(group), LayerInfo::new("find first", LayerKind::Path), false);
    let second = tree.add(Some(group), LayerInfo::new("find second", LayerKind::Path), false);
    let (mut fixture, app) = filtered_rig(tree, FilterBy::Name, "find");
    let at = row(&fixture, "find second").center();
    fixture.click_at(at).settle();
    take(&app);
    fixture.key(Key::CloseBracket, Modifiers::COMMAND).settle();
    assert_eq!(layer_drop(&take(&app)), Some((vec![second], group, LayerPosition::Into, false)));
}

#[trial]
fn stacking_keys_enter_and_leave_a_listed_open_group_in_a_flattened_list() {
    let mut tree = FakeLayers::default();
    let hidden = tree.add(None, LayerInfo::new("Hidden group", LayerKind::Group), true);
    tree.add(Some(hidden), LayerInfo::new("find promoted", LayerKind::Pixel), false);
    let group = tree.add(None, LayerInfo::new("find group", LayerKind::Group), true);
    let child = tree.add(Some(group), LayerInfo::new("find child", LayerKind::Pixel), false);
    let free = tree.add(None, LayerInfo::new("find free", LayerKind::Pixel), false);
    let (mut fixture, app) = filtered_rig(tree, FilterBy::Name, "find");
    assert!(fixture.by_label("Hidden group").is_none());
    assert!(fixture.by_label("find promoted").is_some());
    for (name, key, landed) in [
        ("find free", Key::CloseBracket, (vec![free], group, LayerPosition::Into, false)),
        ("find child", Key::OpenBracket, (vec![child], free, LayerPosition::Before, false)),
    ] {
        let at = row(&fixture, name).center();
        fixture.click_at(at).settle();
        take(&app);
        fixture.key(key, Modifiers::COMMAND).settle();
        assert_eq!(layer_drop(&take(&app)), Some(landed), "{name}");
    }
}

#[trial]
fn bring_forward_in_a_flattened_group_passes_a_headerless_effect() {
    let mut tree = FakeLayers::default();
    tree.layers_on_top = true;
    let home = tree.add(None, LayerInfo::new("Home", LayerKind::Layer), true);
    let styled = tree.add(Some(home), LayerInfo::new("find styled", LayerKind::Path), false);
    let layer = tree.layer_mut(styled);
    layer.info.has_effects = true;
    layer.effects_open = true;
    layer.effects = Some(SubRows::headless(vec![sub_row("Stroke")]));
    let below = tree.add(Some(home), LayerInfo::new("find below", LayerKind::Path), false);
    let (mut fixture, app) = filtered_rig(tree, FilterBy::Name, "find");
    assert!(fixture.by_label("Stroke").is_some());
    let at = row(&fixture, "find below").center();
    fixture.click_at(at).settle();
    take(&app);
    fixture.key(Key::CloseBracket, Modifiers::COMMAND).settle();
    assert_eq!(layer_drop(&take(&app)), Some((vec![below], styled, LayerPosition::Before, false)));
}

/// A layer that may lie at the top level moves beside the others there, where a row of it moves inside it only.
#[trial]
fn stacking_keys_move_a_top_level_layer_beside_the_others_and_its_rows_inside_it() {
    let (mut tree, [upper, _, lower, first, last]) = empty_top_layers();
    tree.layers_on_top = true;
    let below = tree.add(None, LayerInfo::new("Bottom", LayerKind::Layer), true);
    tree.add(Some(below), LayerInfo::new("Resident", LayerKind::Path), false);
    let (mut fixture, app) = rig(tree);
    let all_the_way = Modifiers::COMMAND | Modifiers::SHIFT;
    for (name, key, mods, landed) in [
        ("Last", Key::CloseBracket, all_the_way, Some((vec![last], lower, LayerPosition::Into, false))),
        ("Last", Key::OpenBracket, Modifiers::COMMAND, None),
        ("First", Key::OpenBracket, all_the_way, Some((vec![first], last, LayerPosition::After, false))),
        ("First", Key::CloseBracket, Modifiers::COMMAND, None),
        ("Lower", Key::CloseBracket, all_the_way, Some((vec![lower], upper, LayerPosition::Before, false))),
    ] {
        let at = row(&fixture, name).center();
        fixture.click_at(at).settle();
        take(&app);
        fixture.key(key, mods).settle();
        assert_eq!(layer_drop(&take(&app)), landed, "{name} with {key:?} and {mods:?}");
    }
}

/// With a top-level layer and a row of another layer selected, a stacking key does not take the layer into itself.
#[trial]
fn bring_to_front_of_a_layer_and_a_row_does_not_put_the_layer_in_itself() {
    let (mut tree, [upper, _, _, _, last]) = empty_top_layers();
    tree.layers_on_top = true;
    let (mut fixture, app) = rig(tree);
    let (layer, art) = (row(&fixture, "Upper").center(), row(&fixture, "Last").center());
    fixture.click_at(layer).settle();
    fixture.hold(Modifiers::COMMAND).click_at(art).settle();
    fixture.hold(Modifiers::NONE);
    assert_eq!(app.borrow().tree.selection.layers, [upper, last]);
    take(&app);
    fixture.key(Key::CloseBracket, Modifiers::COMMAND | Modifiers::SHIFT).settle();
    assert_eq!(layer_drop(&take(&app)), None);
}

/// A stacking key that would step into a group the tree refuses moves nothing.
#[trial]
fn send_backward_into_a_group_that_refuses_it_moves_nothing() {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Top", LayerKind::Pixel), false);
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), true);
    tree.add(Some(group), LayerInfo::new("Inside", LayerKind::Pixel), false);
    tree.refuses = Some(group);
    let (mut fixture, app) = rig(tree);
    let top_row = row(&fixture, "Top").center();
    fixture.click_at(top_row).settle();
    take(&app);
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).settle();
    assert_eq!(layer_drop(&take(&app)), None);
}

/// Bring Forward on a layer whose row above is another layer's last effects row lands before that layer: out above an
/// open group whose effects show, above a pixel layer whose effects show. (storytold/photocraft#21376)
#[trial]
fn bring_forward_on_a_layer_below_another_layers_effects_rows_lands_before_that_layer() {
    let mut tree = FakeLayers::default();
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), true);
    let inside = tree.add(Some(group), LayerInfo::new("Inside", LayerKind::Pixel), false);
    tree.layer_mut(group).info.has_effects = true;
    tree.layer_mut(group).effects_open = true;
    tree.layer_mut(group).effects = Some(effects(&["Drop Shadow", "Stroke"]));
    let styled = tree.add(None, LayerInfo::new("Styled", LayerKind::Pixel), false);
    tree.layer_mut(styled).info.has_effects = true;
    tree.layer_mut(styled).effects_open = true;
    tree.layer_mut(styled).effects = Some(effects(&["Stroke"]));
    let below = tree.add(None, LayerInfo::new("Below", LayerKind::Pixel), false);
    let (mut fixture, app) = rig(tree);
    for (name, moved, target) in [("Inside", inside, group), ("Below", below, styled)] {
        take(&app);
        let moved_row = row(&fixture, name).center();
        fixture.click_at(moved_row).settle();
        take(&app);
        fixture.key(Key::CloseBracket, Modifiers::COMMAND).settle();
        assert_eq!(layer_drop(&take(&app)), Some((vec![moved], target, LayerPosition::Before, false)), "{name}");
    }
}

/// Bring Forward below a pixel layer showing only its Effects header does not move into that leaf.
#[trial]
fn bring_forward_below_a_pixel_layers_empty_effects_header_moves_nothing() {
    let mut tree = FakeLayers::default();
    let styled = tree.add(None, LayerInfo::new("Styled", LayerKind::Pixel), false);
    tree.layer_mut(styled).info.has_effects = true;
    tree.layer_mut(styled).effects_open = true;
    tree.layer_mut(styled).effects = Some(effects(&[]));
    tree.add(None, LayerInfo::new("Below", LayerKind::Pixel), false);
    let (mut fixture, app) = rig(tree);
    assert!(fixture.by_label("Effects").is_some(), "the empty effects header is shown");
    let below_row = row(&fixture, "Below").center();
    fixture.click_at(below_row).settle();
    take(&app);
    fixture.key(Key::CloseBracket, Modifiers::COMMAND).settle();
    assert_eq!(layer_drop(&take(&app)), None);
}

#[trial]
fn bring_forward_in_a_flattened_list_refuses_the_gap_above_an_effects_header() {
    let mut tree = FakeLayers::default();
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), true);
    let styled = tree.add(Some(group), LayerInfo::new("find styled", LayerKind::Pixel), false);
    let layer = tree.layer_mut(styled);
    layer.info.has_effects = true;
    layer.effects_open = true;
    layer.effects = Some(effects(&[]));
    tree.add(Some(group), LayerInfo::new("find below", LayerKind::Pixel), false);
    let (mut fixture, app) = filtered_rig(tree, FilterBy::Name, "find");
    assert!(fixture.by_label("Group").is_none());
    assert!(fixture.by_label("Effects").is_some());
    let at = row(&fixture, "find below").center();
    fixture.click_at(at).settle();
    take(&app);
    fixture.key(Key::CloseBracket, Modifiers::COMMAND).settle();
    assert_eq!(layer_drop(&take(&app)), None);
}

thread_local! {
    static ASKED_DROP: Cell<Option<(usize, Option<u32>)>> = const { Cell::new(None) };
}

/// A host that can refuse a group or record the gap it was offered.
#[derive(PlainData)]
struct DropHost {
    tree: FakeLayers,
    refuses: Option<u32>,
}

impl LayerTree for DropHost {
    type Id = u32;

    fn children(&self, parent: Option<&u32>) -> Vec<u32> {
        self.tree.children(parent)
    }

    fn parent(&self, id: &u32) -> Option<u32> {
        self.tree.parent(id)
    }

    fn is_open(&self, id: &u32) -> bool {
        self.tree.is_open(id)
    }

    fn sub_rows_open(&self, id: &u32, group: SubRowGroup) -> bool {
        self.tree.sub_rows_open(id, group)
    }

    fn info(&self, id: &u32) -> LayerInfo {
        self.tree.info(id)
    }

    fn selection(&self) -> LayerSelection<u32> {
        self.tree.selection()
    }

    fn sub_rows(&self, id: &u32, group: SubRowGroup) -> Option<SubRows> {
        self.tree.sub_rows(id, group)
    }

    fn properties(&self) -> Option<LayerProperties> {
        self.tree.properties()
    }

    fn blend_modes(&self, group: bool, current: &str) -> Vec<Entry<String>> {
        self.tree.blend_modes(group, current)
    }

    fn top_level_takes(&self, rows: &[LayerRowKey<u32>]) -> bool {
        self.tree.top_level_takes(rows)
    }

    fn accepts_drop(&self, mv: &ReorderMove<LayerRowKey<u32>>, _mods: Mods) -> bool {
        if let Some(group) = self.refuses {
            return mv.parent != Some(LayerRowKey::Layer(group));
        }
        ASKED_DROP.set(Some((mv.to, mv.parent.as_ref().map(|key| *key.layer()))));
        true
    }
}

#[trial]
fn a_redirected_stacking_key_asks_the_host_about_the_resolved_gap() {
    let mut tree = FakeLayers::default();
    tree.layers_on_top = true;
    let home = tree.add(None, LayerInfo::new("Home", LayerKind::Layer), true);
    let first = tree.add(Some(home), LayerInfo::new("find first", LayerKind::Path), false);
    let between = tree.add(Some(home), LayerInfo::new("Between", LayerKind::Group), true);
    for name in ["find inner one", "find inner two"] {
        tree.add(Some(between), LayerInfo::new(name, LayerKind::Path), false);
    }
    let last = tree.add(Some(home), LayerInfo::new("find last", LayerKind::Path), false);
    let tree = Tracked::new(DropHost { tree, refuses: None });
    let events: Rc<RefCell<Vec<LayersEvent<u32>>>> = Rc::default();
    let sink = Rc::clone(&events);
    let mut filter = LayerFilter::default();
    (filter.by, filter.name) = (FilterBy::Name, String::from("find"));
    let mut fixture = Fixture::new(move |ui| {
        sink.borrow_mut().extend(LayersPanel::new(&tree).filter_types([FilterBy::Name]).filter(Bind::bound(&mut filter)).show(ui).events);
    });
    fixture.room(PANEL);
    fixture.settle();
    let at = row(&fixture, "find first").center();
    fixture.click_at(at).settle();
    ASKED_DROP.set(None);
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).settle();
    assert_eq!(ASKED_DROP.take(), Some((2, Some(home))));
    assert_eq!(layer_drop(&events.borrow()), Some((vec![first], last, LayerPosition::Before, false)));
}

/// Below an open group's effects rows the drop the host is asked about is the one released: a host that takes nothing
/// into the group gets no drop there, where the release would land inside it. (storytold/photocraft#21376)
#[trial]
fn below_a_groups_effects_the_host_is_asked_about_the_drop_released() {
    let (tree, group, _) = styled_group(true);
    let tree = Tracked::new(DropHost { tree, refuses: Some(group) });
    let events: Rc<RefCell<Vec<LayersEvent<u32>>>> = Rc::default();
    let sink = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| sink.borrow_mut().extend(LayersPanel::new(&tree).show(ui).events));
    fixture.room(PANEL);
    fixture.settle();
    let from = row(&fixture, "Dragged").center();
    for (name, share) in [("Stroke", 0.9), ("Inside", 0.1)] {
        events.borrow_mut().clear();
        let to = at(&row(&fixture, name), share);
        drag_to(&mut fixture, from, to);
        assert_eq!(layer_drop(&events.borrow()), None, "{name} at {share}");
    }
}

/// The selects among `events`: each one's change and whether a row click made it.
fn selects(events: &[LayersEvent<u32>]) -> Vec<(SelectionChange<u32>, bool)> {
    events
        .iter()
        .filter_map(|event| if let LayersEvent::Select(select) = event { Some((select.change.clone(), select.click)) } else { None })
        .collect()
}

/// A plain click on a row's name reports its select as a row click; an arrow key and a right-click that select a row
/// do not, so a host can act on the click alone (photocraft#19671).
#[trial]
fn only_a_primary_click_on_a_row_reports_its_select_as_a_click() {
    let (mut fixture, app) = rig(FakeLayers::sample());
    let styled = row(&fixture, "Styled");
    take(&app);
    fixture.click(&styled).idle(2);
    let clicked = selects(&take(&app));
    assert!(clicked.iter().any(|(change, click)| *change == SelectionChange::Set(vec![7]) && *click), "the click selects Styled: {clicked:?}");

    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(2);
    let keyed = selects(&take(&app));
    assert!(!keyed.is_empty() && keyed.iter().all(|(_, click)| !click), "an arrow key's select is no click: {keyed:?}");

    let title = row(&fixture, "Title").center();
    fixture.frame(vec![pointer::moved(title)]);
    fixture.frame(vec![pointer::secondary(title, true)]);
    fixture.frame(vec![pointer::secondary(title, false)]);
    fixture.idle(3);
    let right = selects(&take(&app));
    assert!(!right.is_empty() && right.iter().all(|(_, click)| !click), "a right-click's select is no click: {right:?}");
}
