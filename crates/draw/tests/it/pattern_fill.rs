//! The Pattern Fill dialog's automation: its fields, set and confirmed through the host.

use std::cell::RefCell;
use std::rc::Rc;

use craft_draw::ui::pattern::{PatternColors, PatternFillDialog, PatternFillEditor, PatternFillOptions, PatternSwatch};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::{DialogHost, DialogId, DialogResult};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use serde_json::{Value, json};

fn swatches() -> Vec<PatternSwatch> {
    vec![PatternSwatch::new("bubbles", "Bubbles"), PatternSwatch::new("dots", "Dots")]
}

fn fields(host: &DialogHost, id: DialogId) -> Value {
    host.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).unwrap_or(Value::Null)
}

/// A bitmap pattern lists its fields, refuses an unknown or malformed one, takes a scale held to its range, and OK
/// answers the set values; a preset pattern refuses the bitmap rows as inactive.
#[trial]
fn pattern_fill_automation_lists_sets_and_confirms_its_fields() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();

    let id = host.open(PatternFillDialog::new(PatternFillOptions::bitmap("bubbles"), swatches()));
    assert_eq!(fields(&host, id)["scale"], json!(100.0), "the opening scale is listed");
    assert!(host.set_json_field(&ctx, id, "depth", json!(3)).is_err(), "an unknown field is refused");
    assert!(host.set_json_field(&ctx, id, "pattern", json!("missing")).is_err(), "a pattern the app does not offer is refused");
    assert_eq!(host.set_json_field(&ctx, id, "scale", json!(250)), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "scale", json!(5000)), Ok(()), "a scale past the range is held to it");
    assert_eq!(fields(&host, id)["scale"], json!(*PatternFillOptions::SCALE.end()));
    assert_eq!(host.set_json_field(&ctx, id, "scale", json!(50.5)), Ok(()));
    assert_eq!(fields(&host, id)["scale"], json!(51.0), "a scale with a fraction is rounded to a whole percent (photocraft#25816)");
    assert_eq!(host.set_json_field(&ctx, id, "scale", json!(250)), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "pattern", json!("dots")), Ok(()));
    assert!(host.confirm::<PatternFillDialog>(&ctx), "OK is enabled");
    let options = host.take::<PatternFillDialog>().and_then(DialogResult::ok).expect("OK answers the options");
    assert_eq!((options.pattern.as_str(), options.scale), ("dots", 250.0), "the answer carries the set values");

    let colors = PatternColors::new(Srgba::BLACK, Srgba::WHITE);
    let id = host.open(PatternFillDialog::new(PatternFillOptions::preset("bubbles", colors), swatches()));
    assert!(host.set_json_field(&ctx, id, "scale", json!(200)).is_err(), "a bitmap row is inactive in preset mode");
    assert_eq!(host.set_json_field(&ctx, id, "colors", json!({ "foreground": Srgba::WHITE, "background": Srgba::BLACK })), Ok(()));
}

/// A Scale typed with a fraction commits as the nearest whole percent (50.5 becomes 51), and the
/// field shows no decimals (photocraft#25816).
#[trial]
fn typed_scale_is_a_whole_percent() {
    let held = Rc::new(RefCell::new(PatternFillOptions::bitmap("bubbles")));
    let (value, library) = (Rc::clone(&held), swatches());
    let mut fixture = Fixture::new(move |ui| {
        let mut options = value.borrow().clone();
        PatternFillEditor::new("Pattern fill", Bind::bound(&mut options), &library).show(ui);
        *value.borrow_mut() = options;
    });
    fixture.settle();
    let spin = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| fixture.tree().name_of(field.node) == Some("Scale"));
    let target = spin.expect("the editor shows the Scale field");
    let field = fixture.visible(&target).expect("the field is on screen");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    let mark = craft_i18n::Region::system().decimal.filter(|c| *c == ',').unwrap_or('.');
    fixture.type_text(&format!("50{mark}5"));
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(held.borrow().scale, 51.0, "50.5 is rounded to a whole percent");
}

/// A refused multi-field update puts every value back, a stored fractional scale included (photocraft#25816).
#[trial]
fn refused_field_list_keeps_a_stored_fractional_scale() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let mut stored = PatternFillOptions::bitmap("bubbles");
    stored.scale = 50.5;
    let id = host.open(PatternFillDialog::new(stored, swatches()));
    let list = [("link".to_owned(), json!(false)), ("depth".to_owned(), json!(3))];
    assert!(host.set_json_fields(&ctx, id, &list).is_err(), "the unknown field refuses the list");
    assert_eq!(fields(&host, id)["scale"], json!(50.5), "the stored scale is not rounded");
    assert_eq!(fields(&host, id)["link"], json!(true), "the set link is put back");
}
