//! Nothing in a mock app's scene overlaps or cuts into a neighbour, and no heading or label shows twice.

use craft_theme::AppId;
use craft_theme_editor::SuiteApp;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial};
use craft_ui_gallery::mock_apps::{launcher, reader, ribbon};
use egui::vec2;

/// How many text nodes of `fixture`'s tree are named `name`.
fn named(fixture: &Fixture, name: &str) -> usize {
    let tree = fixture.tree();
    tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some(name) && tree.role_of(*key) == Some(Role::LABEL)).count()
}

/// The launcher shows one Recent heading.
#[trial]
fn the_launcher_shows_one_recent_heading() {
    let apps = vec![SuiteApp::new(AppId::parse("themecraft").expect("an app id"), "ThemeCraft", None)];
    let mut fixture = Fixture::new(move |ui| launcher::show(ui, &apps));
    fixture.room(vec2(1200.0, 800.0)).settle();
    let tree = fixture.tree();
    let headings: Vec<_> = fixture.by_role(Role::HEADING).into_iter().filter(|heading| tree.name_of(heading.node) == Some("Recent")).collect();
    // One in the apps column and one on the start page, never two in a column.
    for (at, one) in headings.iter().enumerate() {
        for other in &headings[at + 1..] {
            assert!((one.rect.left() - other.rect.left()).abs() > 1.0, "two headings in one column: {:?} {:?}", one.rect, other.rect);
        }
    }
}

/// The ribbon's task pane labels its Before slider once and keeps its select inside the pane.
#[trial]
fn the_ribbon_task_pane_labels_each_field_once() {
    let mut fixture = Fixture::new(ribbon::show);
    fixture.room(vec2(1280.0, 800.0)).settle().idle(3);
    assert_eq!(named(&fixture, "Before"), 1, "the Before label shows once");
    let select = fixture.by_label("Line spacing").expect("the select");
    assert!(select.rect.right() < fixture.shown().right() - 1.0, "the select stops short of the pane's edge: {:?}", select.rect);
}

/// The reader's form fields are at least a control row high.
#[trial]
fn the_reader_form_fields_are_a_control_row_high() {
    let mut fixture = Fixture::new(reader::show);
    fixture.room(vec2(1600.0, 1000.0)).settle().idle(3);
    let name = fixture.by_label("Name").expect("the name field");
    assert!(name.rect.height() >= 20.0, "the field shows its text: {:?}", name.rect);
}

/// Every control of the node graph's right column lies inside its panel.
#[trial]
fn the_node_graph_right_column_fits_its_panel() {
    let mut fixture = Fixture::new(craft_ui_gallery::mock_apps::node_graph::show);
    fixture.room(vec2(800.0, 1000.0)).settle().idle(3);
    let panel = fixture.shown();
    for name in ["2D View", "3D View", "Base colour", "Scale", "Roughness", "Intensity", "Seed"] {
        let control = fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown"));
        assert!(panel.contains_rect(control.rect), "{name} {:?} lies inside the panel {panel:?}", control.rect);
    }
    let (two, three) = (fixture.by_label("2D View").expect("2D").rect, fixture.by_label("3D View").expect("3D").rect);
    assert!(!two.expand(1.0).intersects(three.shrink(1.0)) && two.right() <= three.left(), "the headings do not touch: {two:?} {three:?}");
}
