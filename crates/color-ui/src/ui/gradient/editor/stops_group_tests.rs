//! The fields of [`GradientEditor::stops_group`]: both stop rows always shown, nothing selected at the start and after
//! the Delete button, and the rows' own names.

use std::cell::RefCell;
use std::rc::Rc;

use craft_theme::Srgba;
use craft_ui::contract::Bind;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Rect};

use crate::ui::gradient::{ColorStop, GradientEditor, GradientStops, OpacityStop, StopRef, StopRows, StopRules};

/// The fields of the opacity row, then of the colour row, by accessible name.
const OPACITY_ROW: [&str; 3] = ["Opacity", "Location of opacity stop", "Delete opacity stop"];
const COLOR_ROW: [&str; 3] = ["Color", "Location of color stop", "Delete color stop"];

fn color(at: f32, color: Srgba) -> ColorStop {
    ColorStop::new(at, color)
}

/// Three colour stops (red, green, blue) and three opacity stops (100 %, 40 %, 100 %).
fn three_and_three() -> GradientStops {
    GradientStops::with_opacity(
        vec![color(0.0, Srgba::new(1.0, 0.0, 0.0, 1.0)), color(0.5, Srgba::new(0.0, 1.0, 0.0, 1.0)), color(1.0, Srgba::new(0.0, 0.0, 1.0, 1.0))],
        vec![OpacityStop::new(0.0, 1.0), OpacityStop::new(0.3, 0.4), OpacityStop::new(1.0, 1.0)],
    )
}

/// Two stops of each kind.
fn two_and_two() -> GradientStops {
    GradientStops::with_opacity(
        vec![color(0.0, Srgba::new(1.0, 0.0, 0.0, 1.0)), color(1.0, Srgba::new(0.0, 0.0, 1.0, 1.0))],
        vec![OpacityStop::new(0.0, 1.0), OpacityStop::new(1.0, 1.0)],
    )
}

struct Rig {
    fixture: Fixture,
    stops: Rc<RefCell<GradientStops>>,
    selected: Rc<RefCell<Option<StopRef>>>,
}

fn rig(start: GradientStops, stops_group: bool) -> Rig {
    let stops = Rc::new(RefCell::new(start));
    let selected = Rc::new(RefCell::new(None));
    let (shared, seen) = (stops.clone(), selected.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut stops = shared.borrow_mut();
        let out = GradientEditor::new("Gradient", Bind::bound(&mut stops)).rules(StopRules::new(StopRows::Split)).stops_group(stops_group).show(ui);
        *seen.borrow_mut() = out.selected;
    });
    fixture.settle();
    Rig { fixture, stops, selected }
}

impl Rig {
    fn target(&self, name: &str) -> Target {
        self.fixture.by_label(name).unwrap_or_else(|| panic!("{name} is in the tree"))
    }

    fn disabled(&self, name: &str) -> bool {
        self.fixture.tree().is_disabled_key(self.target(name).node)
    }

    fn value(&self, name: &str) -> String {
        self.fixture.tree().value_of(self.target(name).node).unwrap_or_default().to_owned()
    }

    fn rects(&self) -> Vec<Rect> {
        OPACITY_ROW.iter().chain(&COLOR_ROW).map(|name| self.target(name).rect).collect()
    }

    fn selected(&self) -> Option<StopRef> {
        *self.selected.borrow()
    }

    /// Every field of `row` greyed, the number fields empty and the well without a colour.
    fn assert_blank(&self, row: [&str; 3], why: &str) {
        for name in row {
            assert!(self.disabled(name), "{why}: {name} is greyed");
        }
        assert_eq!(self.value(row[1]), "", "{why}: {} is empty", row[1]);
        if row[0] == "Opacity" {
            assert_eq!(self.value("Opacity"), "", "{why}: Opacity is empty");
        } else {
            assert!(!self.value("Color").contains('#'), "{why}: the well shows no colour: {:?}", self.value("Color"));
        }
    }

    fn assert_live(&self, row: [&str; 3], why: &str) {
        assert!(!self.disabled(row[0]) && !self.disabled(row[1]), "{why}: {} and {} are live", row[0], row[1]);
        assert_ne!(self.value(row[1]), "", "{why}: {} shows the stop's location", row[1]);
    }
}

#[trial]
fn the_editor_opens_with_no_stop_selected_and_both_rows_greyed_and_empty() {
    let rig = rig(three_and_three(), true);
    assert_eq!(rig.selected(), None, "nothing is selected at the start");
    rig.assert_blank(OPACITY_ROW, "at the start");
    rig.assert_blank(COLOR_ROW, "at the start");
    let rects = rig.rects();
    assert!(rects[1].center().y < rects[4].center().y, "the opacity row is above the colour row: {rects:?}");
}

#[trial]
fn selecting_a_stop_enables_only_its_row_and_moves_nothing() {
    let mut rig = rig(three_and_three(), true);
    let before = rig.rects();
    let marker = rig.target("Color stop 2 of 3");
    rig.fixture.click(&marker).settle();
    assert_eq!(rig.selected(), Some(StopRef::Color(1)));
    rig.assert_live(COLOR_ROW, "colour stop selected");
    assert!(rig.value("Color").contains('#'), "the well shows the stop's colour: {:?}", rig.value("Color"));
    assert!(rig.value("Location of color stop").starts_with("50"), "the colour stop's location: {:?}", rig.value("Location of color stop"));
    assert!(!rig.disabled("Delete color stop"), "three colour stops: Delete is live");
    rig.assert_blank(OPACITY_ROW, "colour stop selected");
    assert_eq!(rig.rects(), before, "selecting a colour stop moves no field");

    let marker = rig.target("Opacity stop 2 of 3");
    rig.fixture.click(&marker).settle();
    assert_eq!(rig.selected(), Some(StopRef::Opacity(1)));
    rig.assert_live(OPACITY_ROW, "opacity stop selected");
    assert!(rig.value("Opacity").starts_with("40"), "the opacity stop's opacity: {:?}", rig.value("Opacity"));
    assert!(rig.value("Location of opacity stop").starts_with("30"), "the opacity stop's location: {:?}", rig.value("Location of opacity stop"));
    rig.assert_blank(COLOR_ROW, "opacity stop selected");
    assert_eq!(rig.rects(), before, "selecting an opacity stop moves no field");
}

#[trial]
fn the_delete_button_leaves_no_stop_selected_and_the_focus_in_the_editor() {
    for (name, delete, row) in [("Color stop 2 of 3", "Delete color stop", COLOR_ROW), ("Opacity stop 2 of 3", "Delete opacity stop", OPACITY_ROW)] {
        let mut rig = rig(three_and_three(), true);
        let bar = rig.target("Gradient");
        let marker = rig.target(name);
        rig.fixture.click(&marker).settle();
        // The button pressed from the keyboard holds the focus as it greys, so the focus has somewhere to go.
        let delete = rig.target(delete);
        rig.fixture.access(AccessActionKind::Focus, &delete).settle();
        assert_eq!(rig.fixture.tree().focused_key(), delete.node, "{name}: the Delete button has the focus");
        rig.fixture.key(Key::Space, Modifiers::NONE).settle();
        let stops = rig.stops.borrow().clone();
        assert_eq!((stops.color.len(), stops.opacity.len()), if row == COLOR_ROW { (2, 3) } else { (3, 2) }, "{name}: Delete removes it");
        rig.fixture.idle(2);
        assert_eq!(rig.selected(), None, "{name}: nothing is selected after Delete, with stops left between the end stops");
        rig.assert_blank(OPACITY_ROW, "after Delete");
        rig.assert_blank(COLOR_ROW, "after Delete");
        let focused = rig.fixture.focused_stop().map(|(id, _)| id);
        assert!(focused.is_some_and(|id| egui_node(id) == bar.node), "{name}: the bar holds the focus after Delete: {focused:?}");
    }
}

fn egui_node(id: egui::Id) -> craft_ui::testing::access::NodeKey {
    craft_ui::testing::access::NodeKey::of(id)
}

#[trial]
fn the_delete_button_stays_greyed_while_only_two_stops_of_its_kind_are_left() {
    let mut rig = rig(two_and_two(), true);
    for (marker, delete) in [("Color stop 1 of 2", "Delete color stop"), ("Opacity stop 2 of 2", "Delete opacity stop")] {
        let marker = rig.target(marker);
        rig.fixture.click(&marker).settle();
        assert!(rig.disabled(delete), "two stops of the kind: {delete} is greyed");
    }
}

#[trial]
fn with_no_stop_selected_tab_reaches_a_marker_and_selects_it() {
    let mut rig = rig(three_and_three(), true);
    assert_eq!(rig.selected(), None);
    rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
    let selected = rig.selected();
    assert!(matches!(selected, Some(StopRef::Color(_) | StopRef::Opacity(_))), "Tab reaches a marker and selects it: {selected:?}");
    let focused = rig.fixture.focused_stop();
    assert!(focused.is_some_and(|(_, part)| part.is_some()), "a marker holds the focus: {focused:?}");
}

#[trial]
fn the_two_location_fields_and_delete_buttons_have_names_of_their_own() {
    let rig = rig(three_and_three(), true);
    let nodes: Vec<_> = OPACITY_ROW.iter().chain(&COLOR_ROW).map(|name| rig.target(name).node).collect();
    for (k, a) in nodes.iter().enumerate() {
        assert!(nodes[k + 1..].iter().all(|b| b != a), "each field is its own node: {nodes:?}");
    }
    for name in ["Location of color stop", "Location of opacity stop"] {
        assert!(rig.fixture.tree().numeric_of(rig.target(name).node).is_some(), "{name} names a number field");
    }
    let shared = rig.fixture.by_label("Location").filter(|label| rig.fixture.tree().numeric_of(label.node).is_some());
    assert!(shared.is_none(), "no number field is named plain Location: {shared:?}");
    assert!(rig.fixture.by_label("Delete stop").is_none(), "no button is named plain Delete stop");
}

#[trial]
fn without_the_stops_group_the_editor_selects_the_first_colour_stop_and_shows_its_fields_only() {
    let mut rig = rig(three_and_three(), false);
    assert_eq!(rig.selected(), Some(StopRef::Color(0)), "the first colour stop is selected at the start");
    assert!(rig.fixture.by_label("Location").is_some() && rig.fixture.by_label("Delete stop").is_some(), "one Location and one Delete");
    assert!(rig.fixture.by_label("Opacity").is_none() && rig.fixture.by_label("Location of color stop").is_none(), "no opacity row");
    let marker = rig.target("Color stop 2 of 3");
    rig.fixture.click(&marker).settle();
    let delete = rig.target("Delete stop");
    rig.fixture.click(&delete).settle();
    assert_eq!(rig.selected(), Some(StopRef::Color(1)), "Delete selects the stop that takes the deleted one's place");
}

#[trial]
fn a_combined_bar_shows_one_colour_stop_row_with_its_opacity() {
    let stops = Rc::new(RefCell::new(GradientStops::new(vec![
        color(0.0, Srgba::new(1.0, 0.0, 0.0, 1.0)),
        color(0.5, Srgba::new(0.0, 1.0, 0.0, 0.5)),
        color(1.0, Srgba::new(0.0, 0.0, 1.0, 1.0)),
    ])));
    let shared = stops.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut stops = shared.borrow_mut();
        let _ = GradientEditor::new("Gradient", Bind::bound(&mut stops)).rules(StopRules::new(StopRows::Combined)).stops_group(true).show(ui);
    });
    fixture.settle();
    assert!(fixture.by_label("Location of opacity stop").is_none(), "no opacity row");
    for name in ["Color", "Opacity", "Location of color stop", "Delete color stop"] {
        let field = fixture.by_label(name).unwrap_or_else(|| panic!("{name} is in the colour row"));
        assert!(fixture.tree().is_disabled_key(field.node), "nothing selected: {name} is greyed");
    }
    let marker = fixture.by_label("Color stop 2 of 3").expect("the middle stop");
    fixture.click(&marker).settle();
    let opacity = fixture.by_label("Opacity").expect("the Opacity field");
    assert!(fixture.tree().value_of(opacity.node).unwrap_or_default().starts_with("50"), "the stop's own opacity");
}
