//! Photo Filter's preset select in the dialog (photocraft#25856): it stays enabled while Color is selected, and
//! picking a preset there selects Filter and takes the preset's colour. The Properties panel keeps it greyed under
//! Color.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, Mixed};
use craft_imaging::ui::adjust::{AdjustContext, PhotoFilter, PhotoFilterEditor};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, vec2};

/// Cooling Filter (80) as measured in the reference application: `#006dff`.
fn measured_cooling_80() -> Srgba {
    Srgba::rgb(0.0, 109.0 / 255.0, 1.0)
}

/// Warming Filter (85), the first preset of the list, as measured in the reference application: `#ec8a00`.
fn measured_warming_85() -> Srgba {
    Srgba::rgb(236.0 / 255.0, 138.0 / 255.0, 0.0)
}

fn green() -> Srgba {
    Srgba::rgb(0.0, 1.0, 0.0)
}

/// The editor in `context` over `start`, with the host's value.
fn editor(context: AdjustContext, start: PhotoFilter) -> (Fixture, Rc<RefCell<PhotoFilter>>) {
    let host = Rc::new(RefCell::new(start));
    let held = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = held.borrow_mut();
        let _ = PhotoFilterEditor::new("Photo Filter", Bind::bound(&mut *value)).context(context).show(ui);
    });
    fixture.room(vec2(400.0, 600.0));
    fixture.settle();
    (fixture, host)
}

fn radio(fixture: &Fixture, name: &str) -> Target {
    fixture
        .by_role(Role::RADIO_BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some(name))
        .unwrap_or_else(|| panic!("the {name} radio"))
}

fn checked(fixture: &Fixture, name: &str) -> bool {
    fixture.tree().toggled_of(radio(fixture, name).node) == Some(Mixed::Same(true))
}

fn select(fixture: &Fixture) -> Target {
    fixture.by_role(Role::COMBO_BOX).into_iter().next().expect("the preset select")
}

/// Opens the select and picks the entry named `name`.
fn pick(fixture: &mut Fixture, name: &str) {
    let target = select(fixture);
    fixture.click(&target).settle();
    let entry = [Role::LIST_BOX_OPTION, Role::MENU_ITEM_RADIO, Role::MENU_ITEM]
        .into_iter()
        .flat_map(|role| fixture.by_role(role))
        .find(|entry| fixture.tree().name_of(entry.node) == Some(name))
        .unwrap_or_else(|| panic!("the {name} entry"));
    fixture.click(&entry).settle();
}

/// With Color selected the dialog's select is enabled; picking Cooling Filter (80) selects Filter and sets its colour.
#[trial]
fn picking_a_preset_from_color_selects_filter_and_takes_its_colour() {
    let custom = PhotoFilter::new(green(), 25.0, true);
    let (mut fixture, host) = editor(AdjustContext::dialog(true), custom);
    assert!(checked(&fixture, "Color"), "a custom colour opens on Color");
    assert!(!fixture.tree().is_disabled_key(select(&fixture).node), "the dialog's select stays enabled with Color selected");
    pick(&mut fixture, "Cooling Filter (80)");
    assert!(checked(&fixture, "Filter"), "picking a preset selects Filter");
    assert!(host.borrow().color.same_rgb8(measured_cooling_80()), "the colour is the preset's");
}

/// A preset colour with Color selected: picking another preset from the dialog's select selects Filter too.
#[trial]
fn picking_another_preset_from_color_selects_filter() {
    let (mut fixture, host) = editor(AdjustContext::dialog(true), PhotoFilter::default());
    let color = radio(&fixture, "Color");
    fixture.click(&color).settle();
    assert!(checked(&fixture, "Color"));
    pick(&mut fixture, "Cooling Filter (80)");
    assert!(checked(&fixture, "Filter"), "picking a preset selects Filter");
    assert!(host.borrow().color.same_rgb8(measured_cooling_80()), "the colour is the preset's");
}

/// The Properties panel keeps the select disabled while Color is selected.
#[trial]
fn the_properties_panel_keeps_the_select_disabled_under_color() {
    let custom = PhotoFilter::new(green(), 25.0, true);
    let (fixture, _host) = editor(AdjustContext::properties(true), custom);
    // The panel's captions end in a colon.
    assert!(checked(&fixture, "Color:"));
    assert!(fixture.tree().is_disabled_key(select(&fixture).node), "the panel's select is disabled with Color selected");
}

/// The names of the edits an editor reported, in order.
type Names = Rc<RefCell<Vec<String>>>;

/// The Properties panel's editor over `start`, with the host's value and the names of the edits it reported.
fn panel_with_names(start: PhotoFilter) -> (Fixture, Rc<RefCell<PhotoFilter>>, Names) {
    let host = Rc::new(RefCell::new(start));
    let held = Rc::clone(&host);
    let names = Names::default();
    let seen = Rc::clone(&names);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = held.borrow_mut();
        let out = PhotoFilterEditor::new("Photo Filter", Bind::bound(&mut *value)).context(AdjustContext::properties(true)).show(ui);
        for event in &out.edit.events {
            if let EditEvent::Begin { label, .. } | EditEvent::Set { label, .. } = event {
                seen.borrow_mut().push(label.to_string());
            }
        }
    });
    fixture.room(vec2(400.0, 600.0));
    fixture.settle();
    (fixture, host, names)
}

/// In the Properties panel the select is captioned "Filter:", but a preset edit is still named "Filter", picked with a
/// click or chosen with the keys, so a host tells a preset pick by its name.
#[trial]
fn a_properties_preset_edit_is_named_filter() {
    let (mut fixture, host, names) = panel_with_names(PhotoFilter::default());
    pick(&mut fixture, "Cooling Filter (80)");
    assert!(host.borrow().color.same_rgb8(measured_cooling_80()), "the click picked the preset");
    let target = select(&fixture);
    fixture.click(&target).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!host.borrow().color.same_rgb8(measured_cooling_80()), "the keys chose another preset");
    let names = names.borrow();
    assert!(names.len() >= 2, "both picks are edits: {names:?}");
    assert!(names.iter().all(|name| name == "Filter"), "every preset edit is named Filter: {names:?}");
}

/// A layer stored with Density 0, below the panel's 1..100: a preset chosen with the keys carries the Density the row
/// shows, in its preview and its commit, and does not write the 0 back.
#[trial]
fn a_properties_preset_chosen_with_the_keys_keeps_the_density_in_range() {
    let stored = PhotoFilter { density: 0.0, ..PhotoFilter::default() };
    let (mut fixture, host, _names) = panel_with_names(stored);
    let target = select(&fixture);
    fixture.click(&target).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(!host.borrow().color.same_rgb8(stored.color), "the arrow key previews another preset");
    assert!(host.borrow().density >= 1.0, "the preview carries a Density inside the layer's range, not {}", host.borrow().density);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!host.borrow().color.same_rgb8(stored.color), "Enter chose the previewed preset");
    assert!(host.borrow().density >= 1.0, "the pick carries a Density inside the layer's range, not {}", host.borrow().density);
}

/// Under Color with a custom colour: the arrow keys in the open list preview a preset, and Escape puts the custom
/// colour back and leaves Color selected; only a pick selects Filter.
#[trial]
fn a_preview_cancelled_with_escape_keeps_color_and_the_custom_colour() {
    let custom = PhotoFilter::new(green(), 25.0, true);
    let (mut fixture, host) = editor(AdjustContext::dialog(true), custom);
    let target = select(&fixture);
    fixture.click(&target).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(!host.borrow().color.same_rgb8(green()), "the arrow key previews a preset's colour");
    assert!(checked(&fixture, "Color"), "a preview is no pick: Color stays selected");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(host.borrow().color.same_rgb8(green()), "Escape puts the custom colour back");
    assert!(checked(&fixture, "Color"), "Escape leaves Color selected");
}

/// Under Color: stepping to a preset with the arrow keys and choosing it with Enter is a pick, so Filter is selected.
#[trial]
fn a_preset_chosen_with_the_keys_selects_filter() {
    let custom = PhotoFilter::new(green(), 25.0, true);
    let (mut fixture, host) = editor(AdjustContext::dialog(true), custom);
    let target = select(&fixture);
    fixture.click(&target).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(checked(&fixture, "Filter"), "Enter picks the previewed preset, which selects Filter");
    assert!(host.borrow().color.same_rgb8(measured_warming_85()), "the colour is the previewed preset's, the first below Custom");
}

/// The pass that cancels a preview reports the restored colour as the shown value, not the preview it withdrew.
#[trial]
fn a_cancelled_preview_reports_the_restored_colour_as_shown() {
    let host = Rc::new(RefCell::new(PhotoFilter::new(green(), 25.0, true)));
    let held = Rc::clone(&host);
    // The colour reported as shown by the latest pass that had an edit.
    let reported: Rc<RefCell<Option<Srgba>>> = Rc::default();
    let seen = Rc::clone(&reported);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = held.borrow_mut();
        let edit = PhotoFilterEditor::new("Photo Filter", Bind::bound(&mut *value)).show(ui).edit;
        if let (false, Some(Mixed::Same(shown))) = (edit.events.is_empty(), edit.shown) {
            *seen.borrow_mut() = Some(shown.color);
        }
    });
    fixture.room(vec2(400.0, 600.0));
    fixture.settle();
    let target = select(&fixture);
    fixture.click(&target).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(reported.borrow().is_some_and(|shown| !shown.same_rgb8(green())), "the preview is the shown value while it runs");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(reported.borrow().is_some_and(|shown| shown.same_rgb8(green())), "the cancelling pass shows the restored colour");
}
