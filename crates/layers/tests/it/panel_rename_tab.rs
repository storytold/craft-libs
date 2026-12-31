//! `LayersPanel::rename_tab_selects`: Tab and Shift+Tab in a layer's name field select the layer they move to.

use craft_behavior::SelectionChange;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerRowKey, LayerSelection, SubRow, SubRows};
use craft_ui::contract::Tracked;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

struct App {
    tree: Tracked<FakeLayers>,
    rename: Option<u32>,
    /// The layer the app hides as it applies a rename.
    hides: Option<u32>,
}

struct Rig {
    fixture: Fixture,
    app: Rc<RefCell<App>>,
}

const GROUP: u32 = 1;
const INNER: u32 = 2;
const HIDDEN: u32 = 3;
const TITLE: u32 = 4;
const LOW: u32 = 5;
const BACKGROUND: u32 = 7;

/// A group with a layer in it, a hidden layer, a type layer and a pixel layer, then a hidden one over the Background.
fn tree(background: bool) -> FakeLayers {
    let hidden = |name: &str| {
        let mut info = LayerInfo::new(name, LayerKind::Pixel);
        info.visible = false;
        info
    };
    let mut tree = FakeLayers::default();
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), true);
    tree.add(Some(group), LayerInfo::new("Inner", LayerKind::Pixel), false);
    tree.add(None, hidden("Hidden"), false);
    tree.add(None, LayerInfo::new("Title", LayerKind::Text), false);
    tree.add(None, LayerInfo::new("Low", LayerKind::Pixel), false);
    tree.add(None, hidden("Hidden too"), false);
    if background {
        let mut info = LayerInfo::new("Background", LayerKind::Pixel);
        info.background = true;
        info.renamable = false;
        tree.add(None, info, false);
    }
    tree
}

/// The panel over `tree` with `from` selected and its name field open; `selects` is `rename_tab_selects`.
fn renaming(mut tree: FakeLayers, from: u32, selects: bool) -> Rig {
    tree.selection = LayerSelection::new(vec![from], Some(from), LayerPart::Pixels);
    let app = Rc::new(RefCell::new(App { tree: Tracked::new(tree), rename: Some(from), hides: None }));
    let shared = Rc::clone(&app);
    let mut fixture = Fixture::new(move |ui| {
        let App { tree, rename, hides } = &mut *shared.borrow_mut();
        let mut panel = LayersPanel::new(tree).rename_tab_selects(selects);
        if let Some(id) = *rename {
            panel = panel.start_rename(LayerRowKey::Layer(id));
        }
        let out = panel.show(ui);
        if out.requests_taken {
            *rename = None;
        }
        for event in out.events {
            match event {
                LayersEvent::Select(select) => {
                    if let SelectionChange::Set(ids) = select.change {
                        tree.selection = LayerSelection::new(ids.clone(), ids.last().copied(), LayerPart::Pixels);
                    }
                }
                LayersEvent::Rename { row: LayerRowKey::Layer(id), text, .. } => {
                    tree.layer_mut(id).info.name = text;
                    if let Some(id) = *hides {
                        tree.layer_mut(id).info.visible = false;
                    }
                }
                _ => {}
            }
        }
    });
    fixture.room(Vec2::new(420.0, 560.0)).settle();
    Rig { fixture, app }
}

impl Rig {
    fn tab(&mut self, mods: Modifiers) -> (Vec<u32>, Option<String>) {
        self.fixture.key(Key::Tab, mods).settle();
        self.state()
    }

    /// The selected layers, and the text of the open name field.
    fn state(&self) -> (Vec<u32>, Option<String>) {
        let field =
            self.fixture.by_role(Role::TEXT_INPUT).first().map(|field| self.fixture.tree().value_of(field.node).unwrap_or_default().to_owned());
        (self.app.borrow().tree.selection.layers.clone(), field)
    }
}

fn at(id: u32, field: Option<&str>) -> (Vec<u32>, Option<String>) {
    (vec![id], field.map(str::to_owned))
}

#[trial]
fn tab_selects_the_next_visible_layer_and_ends_on_the_background() {
    let mut rig = renaming(tree(true), GROUP, true);
    assert_eq!(rig.state(), at(GROUP, Some("Group")));
    assert_eq!(rig.tab(Modifiers::NONE), at(INNER, Some("Inner")));
    assert_eq!(rig.tab(Modifiers::NONE), at(TITLE, Some("Title")), "the hidden layer is passed");
    assert_eq!(rig.tab(Modifiers::NONE), at(LOW, Some("Low")));
    assert_eq!(rig.tab(Modifiers::NONE), at(BACKGROUND, None), "the Background gets no field");
}

#[trial]
fn shift_tab_selects_the_layer_above_and_goes_from_the_top_to_the_background() {
    let mut rig = renaming(tree(true), TITLE, true);
    assert_eq!(rig.tab(Modifiers::SHIFT), at(INNER, Some("Inner")), "the hidden layer is passed");
    assert_eq!(rig.tab(Modifiers::SHIFT), at(GROUP, Some("Group")));
    assert_eq!(rig.tab(Modifiers::SHIFT), at(BACKGROUND, None));
}

#[trial]
fn a_typed_name_is_kept_as_tab_moves_on() {
    let mut rig = renaming(tree(true), TITLE, true);
    rig.fixture.type_text("Headline").settle();
    assert_eq!(rig.tab(Modifiers::NONE), at(LOW, Some("Low")));
    assert_eq!(rig.app.borrow_mut().tree.layer_mut(TITLE).info.name, "Headline");
}

#[trial]
fn without_a_background_tab_past_either_end_keeps_the_layer() {
    let mut rig = renaming(tree(false), LOW, true);
    assert_eq!(rig.tab(Modifiers::NONE), at(LOW, None));
    let mut rig = renaming(tree(false), GROUP, true);
    assert_eq!(rig.tab(Modifiers::SHIFT), at(GROUP, None));
}

#[trial]
fn the_rows_of_a_hidden_layer_are_passed_with_it() {
    let mut tree = tree(true);
    let mut filter = SubRow::new("Filter");
    filter.renamable = true;
    let layer = tree.layer_mut(HIDDEN);
    layer.info.kind = LayerKind::SmartObject;
    layer.info.has_smart_filters = true;
    layer.effects_open = true;
    layer.smart_filters = Some(SubRows::new(SubRow::new("Filters"), vec![filter]));
    let mut rig = renaming(tree, INNER, true);
    assert!(rig.fixture.by_label("Filter").is_some(), "the hidden layer shows its row");
    assert_eq!(rig.tab(Modifiers::NONE), at(TITLE, Some("Title")));
}

/// A layer whose own eye is on but which draws faint inside a hidden group is passed by Tab, like a
/// layer whose own eye is off: `dimmed` is "hidden itself or inside a hidden group" (tree.rs).
#[trial]
fn a_layer_inside_a_hidden_group_is_passed_by_tab() {
    let mut tree = tree(true);
    tree.layer_mut(GROUP).info.visible = false;
    tree.layer_mut(GROUP).info.dimmed = true;
    tree.layer_mut(INNER).info.dimmed = true;
    let mut rig = renaming(tree, GROUP, true);
    assert_eq!(rig.state(), at(GROUP, Some("Group")));
    assert_eq!(rig.tab(Modifiers::NONE), at(TITLE, Some("Title")), "the dimmed layer is passed");
}

#[trial]
fn shift_tab_also_passes_a_layer_inside_a_hidden_group() {
    let mut tree = tree(true);
    tree.layer_mut(GROUP).info.visible = false;
    tree.layer_mut(GROUP).info.dimmed = true;
    tree.layer_mut(INNER).info.dimmed = true;
    let mut rig = renaming(tree, TITLE, true);
    assert_eq!(rig.state(), at(TITLE, Some("Title")));
    assert_eq!(rig.tab(Modifiers::SHIFT), at(BACKGROUND, None), "the dimmed layer and its group are passed");
}

#[trial]
fn the_rows_of_a_layer_inside_a_hidden_group_are_passed_with_it() {
    let mut tree = tree(true);
    tree.layer_mut(GROUP).info.visible = false;
    tree.layer_mut(GROUP).info.dimmed = true;
    let mut filter = SubRow::new("Filter");
    filter.renamable = true;
    let layer = tree.layer_mut(INNER);
    layer.info.kind = LayerKind::SmartObject;
    layer.info.has_smart_filters = true;
    layer.info.dimmed = true;
    layer.effects_open = true;
    layer.smart_filters = Some(SubRows::new(SubRow::new("Filters"), vec![filter]));
    let mut rig = renaming(tree, GROUP, true);
    assert_eq!(rig.state(), at(GROUP, Some("Group")));
    assert!(rig.fixture.by_label("Filter").is_some(), "the dimmed layer shows its Filter row");
    assert_eq!(rig.tab(Modifiers::NONE), at(TITLE, Some("Title")));
}

#[trial]
fn a_dimmed_background_is_passed_by_tab() {
    let mut tree = tree(true);
    tree.layer_mut(BACKGROUND).info.dimmed = true;
    let mut rig = renaming(tree, LOW, true);
    assert_eq!(rig.state(), at(LOW, Some("Low")));
    assert_eq!(rig.tab(Modifiers::NONE), at(LOW, None), "a dimmed Background is passed, not selected");
}

/// Positive control for the sub-row arm: Tab from a visible layer lands on its renamable sub-row.
#[trial]
fn tab_lands_on_a_renamable_sub_row_of_a_visible_layer() {
    let mut tree = tree(true);
    let mut filter = SubRow::new("Filter");
    filter.renamable = true;
    let layer = tree.layer_mut(INNER);
    layer.info.kind = LayerKind::SmartObject;
    layer.info.has_smart_filters = true;
    layer.effects_open = true;
    layer.smart_filters = Some(SubRows::new(SubRow::new("Filters"), vec![filter]));
    let mut rig = renaming(tree, INNER, true);
    assert!(rig.fixture.by_label("Filter").is_some(), "the layer shows its Filter row");
    assert_eq!(rig.tab(Modifiers::NONE), at(INNER, Some("Filter")));
}

/// The app hides the next layer as it applies the name, before the panel moves on to it.
#[trial]
fn a_layer_hidden_as_the_name_is_applied_is_not_selected() {
    let mut rig = renaming(tree(true), TITLE, true);
    rig.app.borrow_mut().hides = Some(LOW);
    rig.fixture.type_text("Headline").settle();
    assert_eq!(rig.tab(Modifiers::NONE), at(TITLE, None));
    rig.fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_ne!(rig.state().0, [TITLE], "the rows have the keyboard focus again");
}

/// A panel that does not opt in keeps the selection and gives hidden layers the field.
#[trial]
fn without_the_option_tab_keeps_the_selection() {
    let mut rig = renaming(tree(true), INNER, false);
    assert_eq!(rig.tab(Modifiers::NONE), at(INNER, Some("Hidden")));
}
