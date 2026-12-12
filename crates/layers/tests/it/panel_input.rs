//! `LayersPanel` input: an eye sweep as one undo step, and where a dragged layer lands.

use craft_behavior::edit_history::Step;
use craft_behavior::{EditEvent, EditHistory, Mixed, SelectionChange};
use craft_keymap::Mods;
use craft_layers::ui::mock::{FakeLayers, effects};
use craft_layers::ui::panel::{LayerColumn, LayerDrop, LayerPosition, LayerToggle, LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerProperties, LayerRowKey, LayerSelection, LayerTree, SubRowGroup, SubRows};
use craft_ui::contract::{Entry, MemoProps, MemoView, Outbox, PlainData, ReorderMove, Tracked};
use craft_ui::runtime::drag::{self, DropMark};
use craft_ui::testing::access::focused_key;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Pos2, Ui, Vec2};
use std::cell::RefCell;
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

/// A host that takes no layer into `group` and every other drop.
#[derive(PlainData)]
struct RefusesGroup {
    tree: FakeLayers,
    group: u32,
}

impl LayerTree for RefusesGroup {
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

    fn effects_open(&self, id: &u32) -> bool {
        self.tree.effects_open(id)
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

    fn accepts_drop(&self, mv: &ReorderMove<LayerRowKey<u32>>, _mods: Mods) -> bool {
        mv.parent != Some(LayerRowKey::Layer(self.group))
    }
}

/// Below an open group's effects rows the drop the host is asked about is the one released: a host that takes nothing
/// into the group gets no drop there, where the release would land inside it. (storytold/photocraft#21376)
#[trial]
fn below_a_groups_effects_the_host_is_asked_about_the_drop_released() {
    let (tree, group, _) = styled_group(true);
    let tree = Tracked::new(RefusesGroup { tree, group });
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
