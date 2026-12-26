//! Image Size's "Dimensions:" line has a chevron menu that picks the unit the line reads in (photocraft#14770).

use craft_behavior::{Mixed, PixelSize};
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogResult, HeldOk, StackDialog as _, dialog_id};
use craft_ui::patterns::form_dialogs::{HostedImageSize, ImageSize, ImageSizeValues};
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Fixture, trial};
use egui::vec2;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

/// The measured document: 400 x 300 px at 72 ppi.
const SIZE: PixelSize = PixelSize::new(400, 300);
/// The menu's rows in the measured order.
const UNITS: [&str; 7] = ["Percent", "Pixels", "Inches", "Centimetres", "Millimetres", "Points", "Picas"];
const MENU: &str = "Dimensions unit";

fn open(values: ImageSizeValues) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let mut host = DialogHost::new();
    #[allow(clippy::redundant_closure, reason = "the builder must be generic over the bind's lifetime")]
    host.open(HostedImageSize::new(values, |values| ImageSize::new(values)));
    let host = Rc::new(RefCell::new(host));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(1400.0, 1000.0)).idle(10);
    (fixture, host)
}

/// The painted texts with a decimal comma read as a point, so the trial holds in either locale.
fn texts(fixture: &Fixture) -> Vec<String> {
    fixture.texts().iter().map(|run| run.text.replace(',', ".")).collect()
}

fn assert_line(fixture: &Fixture, line: &str, why: &str) {
    let texts = texts(fixture);
    assert!(texts.iter().any(|text| text == line), "{why}: expected {line:?} in {texts:?}");
}

/// Opens the chevron menu and answers its rows top to bottom, each with whether it is checked.
fn menu_rows(fixture: &mut Fixture) -> Vec<(String, bool)> {
    let chevron = fixture.by_label(MENU).expect("the chevron before the dimensions");
    fixture.click(&chevron).idle(3);
    let mut rows = fixture.by_role(Role::MENU_ITEM_CHECK_BOX);
    rows.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    rows.iter()
        .map(|row| {
            let name = fixture.tree().name_of(row.node).expect("a menu row has a name").to_owned();
            (name, fixture.tree().toggled_of(row.node) == Some(Mixed::Same(true)))
        })
        .collect()
}

/// Picks `unit` in the chevron menu.
fn pick(fixture: &mut Fixture, unit: &str) {
    let _ = menu_rows(fixture);
    let rows = fixture.by_role(Role::MENU_ITEM_CHECK_BOX);
    let row = *rows.iter().find(|row| fixture.tree().name_of(row.node) == Some(unit)).expect("the unit is offered");
    fixture.click(&row).idle(4);
}

/// The menu lists the seven units in the measured order with Pixels checked, and each unit reads the measured text for
/// 400 x 300 px at 72 ppi: inches with three decimals, centimetres, millimetres and picas with two, trailing zeros dropped.
#[trial]
fn the_dimensions_line_reads_in_the_unit_picked_in_its_menu() {
    let (mut fixture, _host) = open(ImageSizeValues::new(SIZE).pixels_per_inch(72.0));
    assert_line(&fixture, "400 px × 300 px", "the line opens in pixels");

    let rows = menu_rows(&mut fixture);
    let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, UNITS, "the menu's units in the measured order");
    let checked: Vec<&str> = rows.iter().filter(|(_, on)| *on).map(|(name, _)| name.as_str()).collect();
    assert_eq!(checked, ["Pixels"], "Pixels is checked by default");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).idle(3);

    for (unit, line) in [
        ("Percent", "100% × 100%"),
        ("Inches", "5.556 in × 4.167 in"),
        ("Centimetres", "14.11 cm × 10.58 cm"),
        ("Millimetres", "141.11 mm × 105.83 mm"),
        ("Points", "400 pt × 300 pt"),
        ("Picas", "33.33 pica × 25 pica"),
        ("Pixels", "400 px × 300 px"),
    ] {
        pick(&mut fixture, unit);
        assert_line(&fixture, line, unit);
        let rows = menu_rows(&mut fixture);
        let checked: Vec<&str> = rows.iter().filter(|(_, on)| *on).map(|(name, _)| name.as_str()).collect();
        assert_eq!(checked, [unit], "the picked unit is the checked row");
        fixture.key(egui::Key::Escape, egui::Modifiers::NONE).idle(3);
    }
}

/// Points and Picas follow the host's point size, as the fields do: 400 px at 72 ppi is 401.5 traditional points.
#[trial]
fn the_dimensions_line_reads_points_in_the_hosts_point_size() {
    let (mut fixture, _host) = open(ImageSizeValues::new(SIZE).pixels_per_inch(72.0).points_per_inch(72.27));
    pick(&mut fixture, "Points");
    assert_line(&fixture, "401.5 pt × 301.1 pt", "traditional points");
}

/// The line reads the size being edited, in the picked unit: Percent of the opening size, a length through the
/// resolution being edited.
#[trial]
fn the_dimensions_line_follows_the_edited_size_in_the_picked_unit() {
    let (mut fixture, host) = open(ImageSizeValues::new(SIZE).pixels_per_inch(72.0));
    let (id, ctx) = (dialog_id(HostedImageSize::KEY), fixture.ctx().clone());
    host.borrow_mut().set_json_field(&ctx, id, "width", json!(200.0)).expect("the width takes pixels");
    fixture.idle(4);
    pick(&mut fixture, "Percent");
    assert_line(&fixture, "50% × 50%", "half the opening size");
    pick(&mut fixture, "Centimetres");
    assert_line(&fixture, "7.06 cm × 5.29 cm", "200 x 150 px at 72 ppi");
}

/// The menu changes only the line: the fields, their units and OK's answer are the same whichever unit it shows.
#[trial]
fn the_dimensions_unit_changes_only_the_line() {
    let (mut fixture, host) = open(ImageSizeValues::new(SIZE).pixels_per_inch(72.0));
    let id = dialog_id(HostedImageSize::KEY);
    let fields = |host: &Rc<RefCell<DialogHost>>| host.borrow().get_by_id::<HostedImageSize>(id).and_then(|dialog| dialog.json_fields());
    let opening = fields(&host);
    assert!(opening.is_some(), "the dialog is open");
    for unit in UNITS {
        pick(&mut fixture, unit);
        assert_eq!(fields(&host), opening, "{unit} leaves the fields and their units alone");
    }
    pick(&mut fixture, "Inches");
    let ok = fixture.by_label("OK").expect("the dialog's OK");
    fixture.click(&ok).idle(4);
    let shown_in_inches = host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).expect("OK answers");

    let (mut fixture, host) = open(ImageSizeValues::new(SIZE).pixels_per_inch(72.0));
    let ok = fixture.by_label("OK").expect("the dialog's OK");
    fixture.click(&ok).idle(4);
    let untouched = host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).expect("OK answers");
    assert_eq!(shown_in_inches, untouched, "OK answers the same whichever unit the line shows");
}

/// The chevron is greyed while Resample is off, and enabled again with it on.
#[trial]
fn the_dimensions_chevron_is_greyed_while_resample_is_off() {
    let (mut fixture, host) = open(ImageSizeValues::new(SIZE).pixels_per_inch(72.0));
    let (id, ctx) = (dialog_id(HostedImageSize::KEY), fixture.ctx().clone());
    let greyed = |fixture: &Fixture| fixture.tree().is_disabled_key(fixture.by_label(MENU).expect("the chevron").node);
    assert!(!greyed(&fixture), "the chevron takes a click while resampling");
    host.borrow_mut().set_json_field(&ctx, id, "resample", json!(null)).expect("Resample turns off");
    fixture.idle(4);
    assert!(greyed(&fixture), "the chevron is greyed with Resample off");
    host.borrow_mut().set_json_field(&ctx, id, "resample", json!("automatic")).expect("Resample turns on");
    fixture.idle(4);
    assert!(!greyed(&fixture), "the chevron is enabled again");
}

/// The dialog opens in Pixels each time: the unit picked is not kept for the next opening (not measured).
#[trial]
fn the_dimensions_unit_is_pixels_at_each_opening() {
    let (mut fixture, _host) = open(ImageSizeValues::new(SIZE).pixels_per_inch(72.0));
    pick(&mut fixture, "Centimetres");
    let (fixture, _host) = open(ImageSizeValues::new(SIZE).pixels_per_inch(72.0));
    assert_line(&fixture, "400 px × 300 px", "a new opening reads pixels");
}

/// A unit pick is no edit of the values: a refusal the host gave a held OK stays under the rows, and OK still files
/// its answer for the host.
#[trial]
fn a_dimensions_unit_pick_keeps_a_held_refusal() {
    let mut host = DialogHost::new();
    #[allow(clippy::redundant_closure, reason = "the builder must be generic over the bind's lifetime")]
    host.open(HostedImageSize::new(ImageSizeValues::new(SIZE).pixels_per_inch(72.0), |values| ImageSize::new(values)).held_ok());
    let host = Rc::new(RefCell::new(host));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(1400.0, 1000.0)).idle(10);
    let id = dialog_id(HostedImageSize::KEY);
    let held = |host: &Rc<RefCell<DialogHost>>| host.borrow_mut().get_mut_by_id::<HostedImageSize>(id).and_then(HostedImageSize::take_ok);

    let ok = fixture.by_label("OK").expect("the dialog's OK");
    fixture.click(&ok).idle(4);
    assert!(held(&host).is_some(), "OK files its answer for the host");
    let reason = Label::from("Too large for this document");
    host.borrow_mut().get_mut_by_id::<HostedImageSize>(id).expect("open").answer_ok(Err(reason.clone()));
    fixture.idle(4);
    assert!(fixture.by_label(reason.as_str()).is_some(), "the refusal shows under the rows");

    pick(&mut fixture, "Centimetres");
    assert_line(&fixture, "14.11 cm × 10.58 cm", "the line reads the picked unit");
    assert!(fixture.by_label(reason.as_str()).is_some(), "a unit pick keeps the refusal");
    assert_eq!(host.borrow().held_state(id), Some(HeldOk::Refused(reason)), "the host's refusal is still held");

    let ok = fixture.by_label("OK").expect("the dialog's OK");
    fixture.click(&ok).idle(4);
    assert!(held(&host).is_some(), "OK still asks the host");
}

/// Reset (Alt turns Cancel into it) puts the Dimensions line back in Pixels, as the dialog opened, along with the
/// fields.
#[trial]
fn reset_puts_the_dimensions_line_back_in_pixels() {
    let (mut fixture, host) = open(ImageSizeValues::new(SIZE).pixels_per_inch(72.0));
    let (id, ctx) = (dialog_id(HostedImageSize::KEY), fixture.ctx().clone());
    pick(&mut fixture, "Centimetres");
    host.borrow_mut().set_json_field(&ctx, id, "width", json!(200.0)).expect("the width takes pixels");
    fixture.idle(4);
    assert_line(&fixture, "7.06 cm × 5.29 cm", "the edited size in centimetres");

    fixture.hold(egui::Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(2);
    fixture.hold(egui::Modifiers::NONE).idle(4);
    assert_line(&fixture, "400 px × 300 px", "Reset reads the opening size in pixels");
    let rows = menu_rows(&mut fixture);
    let checked: Vec<&str> = rows.iter().filter(|(_, on)| *on).map(|(name, _)| name.as_str()).collect();
    assert_eq!(checked, ["Pixels"], "Pixels is the checked row again");
}

/// A unit pick alone enables Reset, which puts the line back in Pixels.
#[trial]
fn a_unit_pick_alone_enables_reset() {
    let (mut fixture, _host) = open(ImageSizeValues::new(SIZE).pixels_per_inch(72.0));
    let reset_enabled = |fixture: &mut Fixture| {
        fixture.hold(egui::Modifiers::ALT).idle(2);
        let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
        let enabled = !fixture.tree().is_disabled_key(reset.node);
        (enabled, reset)
    };
    let (enabled, _) = reset_enabled(&mut fixture);
    assert!(!enabled, "nothing to reset at the opening");
    fixture.hold(egui::Modifiers::NONE).idle(2);

    pick(&mut fixture, "Inches");
    let (enabled, reset) = reset_enabled(&mut fixture);
    assert!(enabled, "the unit pick is something to reset");
    fixture.click(&reset).idle(2);
    fixture.hold(egui::Modifiers::NONE).idle(4);
    assert_line(&fixture, "400 px × 300 px", "Reset reads pixels again");
}
