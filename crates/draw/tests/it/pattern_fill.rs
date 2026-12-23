//! The Pattern Fill dialog's automation, the Angle row of its editor and the range alerts of its typed fields.

use std::cell::RefCell;
use std::rc::Rc;

use craft_draw::ui::pattern::{PatternColors, PatternFillDialog, PatternFillEditor, PatternFillOptions, PatternSwatch};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::{DialogHost, DialogId, DialogResult};
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::text::RangeAlert;
use egui::{Key, Modifiers, vec2};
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

/// The angle runs over a full turn each way: 270 is kept, and a value past -360..360 is held to the end.
#[trial]
fn pattern_fill_angle_accepts_a_full_turn_each_way() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(PatternFillDialog::new(PatternFillOptions::bitmap("bubbles"), swatches()));
    assert_eq!(host.set_json_field(&ctx, id, "angle", json!(270)), Ok(()));
    assert_eq!(fields(&host, id)["angle"], json!(270.0), "270 is not clamped to 180");
    assert_eq!(host.set_json_field(&ctx, id, "angle", json!(-300.5)), Ok(()));
    assert_eq!(fields(&host, id)["angle"], json!(-300.5));
    assert_eq!(host.set_json_field(&ctx, id, "angle", json!(400)), Ok(()));
    assert_eq!(fields(&host, id)["angle"], json!(360.0), "a value past the range is held to it");
    assert_eq!(host.set_json_field(&ctx, id, "angle", json!(-400)), Ok(()));
    assert_eq!(fields(&host, id)["angle"], json!(-360.0));
    assert!(host.get_mut::<PatternFillDialog>().and_then(PatternFillDialog::take_range_alert).is_none(), "automation holds no alert");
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
    fixture.type_text(&decimal("50", "5"));
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(held.borrow().scale, 51.0, "50.5 is rounded to a whole percent");
}

/// `whole` and `fraction` joined by the decimal mark the fields read.
fn decimal(whole: &str, fraction: &str) -> String {
    let mark = craft_i18n::Region::system().decimal.filter(|c| *c == ',').unwrap_or('.');
    format!("{whole}{mark}{fraction}")
}

/// The editor over `held`, writing each reported edit back into it, and the range alerts it reported, in order.
fn editor(held: &Rc<RefCell<PatternFillOptions>>) -> (Fixture, Rc<RefCell<Vec<RangeAlert>>>) {
    let value = Rc::clone(held);
    let alerts = Rc::new(RefCell::new(Vec::new()));
    let reported = Rc::clone(&alerts);
    let mut fixture = Fixture::new(move |ui| {
        let list = swatches();
        let given = value.borrow().clone();
        let out = PatternFillEditor::new("Pattern", Bind::given(given), &list).show(ui);
        for event in out.events.iter() {
            event.apply(&mut *value.borrow_mut());
        }
        reported.borrow_mut().extend(out.out_of_range);
    });
    fixture.settle();
    (fixture, alerts)
}

/// The one control of `role` named `name`.
fn named(fixture: &Fixture, role: Role, name: &str) -> Target {
    let mut found: Vec<Target> = fixture.by_role(role).into_iter().filter(|t| fixture.tree().name_of(t.node) == Some(name)).collect();
    assert_eq!(found.len(), 1, "one {role:?} named {name}");
    found.remove(0)
}

/// The text the control shows as its value.
fn value_of(fixture: &Fixture, target: &Target) -> String {
    fixture.tree().value_of(target.node).unwrap_or_default().to_owned()
}

/// Types `text` over `field` and commits it with Tab.
fn type_tab(fixture: &mut Fixture, field: &Target, text: &str) {
    fixture.click(field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
}

/// The Angle row has a degree field beside the dial (photocraft#16346): a typed angle is held and the dial follows it,
/// a typed fraction is kept, a typed angle past the range is held to it, and a dial drag shows in the field.
#[trial]
fn pattern_fill_angle_takes_a_typed_degree_and_keeps_the_dial_in_step() {
    let held = Rc::new(RefCell::new(PatternFillOptions::bitmap("bubbles")));
    let (mut fixture, _) = editor(&held);
    let field = named(&fixture, Role::SPIN_BUTTON, "Angle");
    let dial_before = value_of(&fixture, &fixture.by_role(Role::SLIDER).remove(0));

    type_tab(&mut fixture, &field, "45");
    assert_eq!(held.borrow().angle, 45.0, "the typed angle is held");
    let dial = fixture.by_role(Role::SLIDER).remove(0);
    assert_ne!(value_of(&fixture, &dial), dial_before, "the dial follows the typed angle");

    type_tab(&mut fixture, &field, &decimal("30", "5"));
    assert!((held.borrow().angle - 30.5).abs() < 1e-9, "a typed fraction is kept: {}", held.borrow().angle);

    type_tab(&mut fixture, &field, "500");
    assert_eq!(held.borrow().angle, 360.0, "a typed angle past the range is held to its end");

    let field_before = value_of(&fixture, &field);
    let dial = fixture.by_role(Role::SLIDER).remove(0);
    fixture.drag(&dial, vec2(0.0, 30.0));
    fixture.settle();
    assert_ne!(held.borrow().angle, 360.0, "the dial drag changed the angle");
    let field = named(&fixture, Role::SPIN_BUTTON, "Angle");
    assert_ne!(value_of(&fixture, &field), field_before, "the field follows the dial");
}

/// A value typed past a field's range, or a Scale with a fraction, inserts the closest value and is reported for the
/// host's "Closest value inserted" alert, worded without the field's unit: Scale as a whole number, Angle with
/// decimals (photocraft#25818). A typed value inside the range reports nothing.
#[trial]
fn typed_values_past_the_range_insert_the_closest_value_and_are_reported() {
    let held = Rc::new(RefCell::new(PatternFillOptions::bitmap("bubbles")));
    let (mut fixture, alerts) = editor(&held);
    let scale = named(&fixture, Role::SPIN_BUTTON, "Scale");
    let angle = named(&fixture, Role::SPIN_BUTTON, "Angle");

    type_tab(&mut fixture, &scale, "250");
    assert_eq!(held.borrow().scale, 250.0, "the typed scale is held");
    assert!(alerts.borrow().is_empty(), "a scale inside the range reports nothing");

    let fraction = decimal("50", "5");
    for (typed, closest) in [("0", 1.0), ("2000", 1000.0), (fraction.as_str(), 51.0)] {
        type_tab(&mut fixture, &scale, typed);
        assert_eq!(held.borrow().scale, closest, "{typed} inserts the closest scale");
        let reported: Vec<RangeAlert> = alerts.borrow_mut().drain(..).collect();
        assert_eq!(reported.len(), 1, "{typed} is reported once");
        let alert = &reported[0];
        assert!(alert.whole, "{typed}: the scale alert asks for a whole number");
        assert!(alert.unit.is_none() && alert.unit_kind.is_none(), "{typed}: the range is worded without the percent");
        assert_eq!(alert.range, PatternFillOptions::SCALE, "{typed}: the alert names the scale's range");
    }

    type_tab(&mut fixture, &angle, "400");
    assert_eq!(held.borrow().angle, 360.0, "400 inserts the closest angle");
    let reported: Vec<RangeAlert> = alerts.borrow_mut().drain(..).collect();
    assert_eq!(reported.len(), 1, "the angle is reported once");
    let alert = &reported[0];
    assert!(!alert.whole, "the angle alert asks for a number, not an integer");
    assert!(alert.unit.is_none() && alert.unit_kind.is_none(), "the range is worded without the degree sign");
    assert!(*alert.decimals.start() > 0, "the range's ends are written with decimals");
    assert!(alert.range.contains(&-360.0) && alert.range.contains(&360.0) && !alert.range.contains(&400.0), "{:?}", alert.range);
}

/// The dialog holds a typed value's alert for the host, once, and the Enter that committed the value does not confirm;
/// the next Enter does, with the closest value (photocraft#25818).
#[trial]
fn pattern_fill_dialog_holds_the_range_alert_and_its_enter_does_not_confirm() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    dialogs.borrow_mut().open(PatternFillDialog::new(PatternFillOptions::bitmap("bubbles"), swatches()));
    fixture.idle(6);
    let take_alert =
        |dialogs: &Rc<RefCell<DialogHost>>| dialogs.borrow_mut().get_mut::<PatternFillDialog>().and_then(PatternFillDialog::take_range_alert);

    let scale = named(&fixture, Role::SPIN_BUTTON, "Scale");
    type_tab(&mut fixture, &scale, "2000");
    assert!(dialogs.borrow().get::<PatternFillDialog>().and_then(PatternFillDialog::range_alert).is_some_and(|alert| alert.whole));
    assert!(take_alert(&dialogs).is_some(), "the typed scale's alert waits for the host");
    assert!(take_alert(&dialogs).is_none(), "the alert is taken once");

    let angle = named(&fixture, Role::SPIN_BUTTON, "Angle");
    fixture.click(&angle).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("400");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(dialogs.borrow().is_open::<PatternFillDialog>(), "the Enter that inserted the closest value does not confirm");
    assert!(take_alert(&dialogs).is_some(), "the typed angle's alert waits for the host");

    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let answer = dialogs.borrow_mut().take::<PatternFillDialog>().and_then(DialogResult::ok).expect("the next Enter confirms");
    assert_eq!((answer.scale, answer.angle), (1000.0, 360.0), "OK answers the closest values");
}

/// A click on OK while an out-of-range value is still being typed commits the value and holds its alert; that click
/// does not confirm, the next one does (photocraft#25818).
#[trial]
fn pattern_fill_dialog_ok_click_that_commits_a_held_value_does_not_confirm() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    dialogs.borrow_mut().open(PatternFillDialog::new(PatternFillOptions::bitmap("bubbles"), swatches()));
    fixture.idle(6);

    let scale = named(&fixture, Role::SPIN_BUTTON, "Scale");
    fixture.click(&scale).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("2000");
    let ok = named(&fixture, Role::BUTTON, "OK");
    fixture.click(&ok).settle();
    assert!(dialogs.borrow().is_open::<PatternFillDialog>(), "the OK that inserted the closest value does not confirm");
    let alert = dialogs.borrow_mut().get_mut::<PatternFillDialog>().and_then(PatternFillDialog::take_range_alert);
    assert!(alert.is_some(), "the typed scale's alert waits for the host");

    let ok = named(&fixture, Role::BUTTON, "OK");
    fixture.click(&ok).settle();
    let answer = dialogs.borrow_mut().take::<PatternFillDialog>().and_then(DialogResult::ok).expect("the next OK confirms");
    assert_eq!(answer.scale, 1000.0, "OK answers the closest value");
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
