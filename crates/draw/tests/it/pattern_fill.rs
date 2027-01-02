//! The Pattern Fill dialog's automation: its fields, set and confirmed through the host; its "Create a new preset
//! from this pattern" button; the editor's tooltips, the Angle row of its editor and the range alerts of its typed
//! fields.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_draw::ui::{PatternColors, PatternFillDialog, PatternFillEditor, PatternFillOptions, PatternPickerFn, PatternSwatch};
use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Outcome as _, Role, Show as _, clicked};
use craft_ui::dialog::{DialogHost, DialogId, DialogResult, dialog_id};
use craft_ui::patterns::presets::{DefaultOpen, PresetFns, PresetPicker, PresetRow, PresetSource};
use craft_ui::runtime::measure;
use craft_ui::testing::access::focused_key;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::text::RangeAlert;
use egui::{Key, Modifiers, Vec2, vec2};
use serde_json::{Value, json};

const NEW_PRESET: &str = "Create a new preset from this pattern";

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

/// Angle and Scale that are set in the same pass both change the options.
#[trial]
fn angle_and_scale_set_in_the_same_pass_both_apply() {
    let held = Rc::new(RefCell::new(PatternFillOptions::bitmap("bubbles")));
    let (mut fixture, _) = editor(&held);
    let angle = named(&fixture, Role::SPIN_BUTTON, "Angle");
    let scale = named(&fixture, Role::SPIN_BUTTON, "Scale");
    fixture.frame(vec![access_request_on(AccessActionKind::SetValue(45.0), &angle), access_request_on(AccessActionKind::SetValue(50.0), &scale)]);
    fixture.settle();
    assert_eq!((held.borrow().angle, held.borrow().scale), (45.0, 50.0));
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

/// Link with Layer clicked in the pass in which a typed number is canceled stays, and the number is the one from before
/// the typing.
#[trial]
fn a_link_clicked_while_a_typed_number_is_canceled_stays() {
    for name in ["Angle", "Scale"] {
        let start = PatternFillOptions::bitmap("bubbles");
        let held = Rc::new(RefCell::new(start.clone()));
        let (mut fixture, _) = editor(&held);
        let field = named(&fixture, Role::SPIN_BUTTON, name);
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("70").settle();
        assert_ne!(*held.borrow(), start, "{name}: the typed number applies");

        let link = named(&fixture, Role::CHECK_BOX, "Link with Layer");
        fixture.frame(vec![access_request_on(AccessActionKind::Click, &link), key_press(Key::Escape, Modifiers::NONE)]).settle();
        let mut unlinked = start;
        unlinked.link = false;
        assert_eq!(*held.borrow(), unlinked, "{name}: the number is back and the link is off");
    }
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

/// A host's library: the folder "Nature" holding Bubbles, then the loose Dots.
fn library_rows(_: &(), _: &craft_ui::runtime::env::Env) -> Vec<PresetRow<String>> {
    vec![
        PresetRow::group("nature".to_owned(), "Nature", 0),
        PresetRow::item("bubbles".to_owned(), "Bubbles", 1),
        PresetRow::item("dots".to_owned(), "Dots", 0),
    ]
}

/// The host's picker settings: folders closed, a toolbar with the host's own button and no search.
fn closed_folders_with_tools(picker: PresetPicker<'_, String>) -> PresetPicker<'_, String> {
    picker.default_open(DefaultOpen::None).toolbar(true).search(false).tools(|ui: &mut egui::Ui| {
        let _ = Button::new("Pattern Options").show(ui);
    })
}

/// Opens the Pattern field's picker of the one combo box in `fixture`.
fn open_picker(fixture: &mut Fixture) {
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).into_iter().next().expect("the Pattern field");
    fixture.click(&field);
    fixture.settle();
}

/// The editor with the host's rows and picker settings lists the library's folder closed with the loose pattern
/// after it, where the flat swatches list every pattern; the host's settings reach the picker.
#[trial]
fn the_hosts_library_rows_and_picker_settings_reach_the_pattern_picker() {
    let rig = |hosted: bool| {
        let library = swatches();
        let mut fixture = Fixture::new(move |ui| {
            let patterns = PresetSource::new((), PresetFns::new(library_rows));
            let adjust: &PatternPickerFn<'_> = &closed_folders_with_tools;
            let mut editor = PatternFillEditor::new("Pattern fill", Bind::given(PatternFillOptions::bitmap("dots")), &library);
            if hosted {
                editor = editor.patterns(&patterns).pattern_picker(adjust);
            }
            let _ = editor.show(ui);
        });
        open_picker(&mut fixture);
        fixture
    };
    let flat = rig(false);
    assert!(flat.by_label("Bubbles").is_some(), "the flat picker lists every swatch");
    assert!(flat.by_label("Nature").is_none(), "the flat picker has no folders");
    let hosted = rig(true);
    assert!(hosted.by_label("Nature").is_some(), "the host's folder is listed");
    assert!(hosted.by_label("Bubbles").is_none(), "the folder is closed, its pattern hidden");
    assert!(hosted.by_label("Dots").is_some(), "the loose pattern is listed");
    assert!(hosted.by_label("Pattern Options").is_some(), "the host's tools show in the picker's toolbar");
}

/// In preset mode the grid lists the host's rows too: its folder shows, where the flat swatches have none.
#[trial]
fn the_hosts_library_rows_reach_the_preset_grid() {
    let rig = |hosted: bool| {
        let library = swatches();
        let mut fixture = Fixture::new(move |ui| {
            let patterns = PresetSource::new((), PresetFns::new(library_rows));
            let options = PatternFillOptions::preset("dots", PatternColors::new(Srgba::BLACK, Srgba::WHITE));
            let mut editor = PatternFillEditor::new("Pattern fill", Bind::given(options), &library);
            if hosted {
                editor = editor.patterns(&patterns);
            }
            let _ = editor.show(ui);
        });
        fixture.settle();
        fixture
    };
    let flat = rig(false);
    assert!(flat.by_label("Dots").is_some(), "the flat grid lists the swatches");
    assert!(flat.by_label("Nature").is_none(), "the flat grid has no folders");
    let hosted = rig(true);
    assert!(hosted.by_label("Nature").is_some(), "the host's folder is listed in the grid");
    assert!(hosted.by_label("Dots").is_some(), "the loose pattern is listed in the grid");
}

/// The dialog keeps the host's rows and picker settings and hands them to its editor; a pick of a pattern in the
/// host's rows sets the dialog's pattern.
#[trial]
fn the_pattern_fill_dialog_shows_the_hosts_library_and_picker_settings() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let dialog = PatternFillDialog::new(PatternFillOptions::bitmap("dots"), swatches())
        .patterns(PresetSource::new((), PresetFns::new(library_rows)))
        .pattern_picker(closed_folders_with_tools);
    host.borrow_mut().open(dialog);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    open_picker(&mut fixture);
    assert!(fixture.by_label("Pattern Options").is_some(), "the host's tools show in the dialog's picker");
    let folder = fixture.by_label("Nature").expect("the host's folder is listed");
    assert!(fixture.by_label("Bubbles").is_none(), "the folder opens closed");
    fixture.access(AccessActionKind::Expand, &folder).settle();
    let bubbles = fixture.by_label("Bubbles").expect("opening the folder shows its pattern");
    fixture.click(&bubbles);
    fixture.settle();
    let picked = host.borrow().get::<PatternFillDialog>().map(|dialog| dialog.current().pattern.clone());
    assert_eq!(picked.as_deref(), Some("bubbles"), "a pick in the host's rows sets the pattern");
}

/// A fixture that runs `host` in a measuring run, then in the real run, every pass, as a host inside a measured body
/// does, so a press reported by both runs would count twice.
fn measured_fixture(host: &Rc<RefCell<DialogHost>>) -> Fixture {
    let shown = Rc::clone(host);
    let mut fixture = Fixture::new(move |ui| {
        let ctx = ui.ctx().clone();
        let builder = egui::UiBuilder::new().sizing_pass().invisible();
        measure::run(&ctx, || ui.scope_builder(builder, |ui| shown.borrow_mut().run(ui)));
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1000.0, 800.0));
    fixture
}

/// The pattern ids of the presses the app has not taken, as the app reads them: through the host's actions.
fn new_presets(host: &Rc<RefCell<DialogHost>>) -> Vec<String> {
    let actions = host.borrow_mut().take_actions(dialog_id("patternFill"));
    actions.iter().map(|action| action["newPreset"].as_str().expect("a newPreset action names its pattern").to_owned()).collect()
}

/// The "+" button shows only for a host that asks for it. Each click, Space or Enter on it queues the current pattern
/// once, two clicks two copies, and leaves the dialog's values as they were; it is a Tab stop named by its tooltip
/// (photocraft#25819).
#[trial]
fn the_new_preset_button_queues_one_copy_per_press_and_keeps_the_values() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = measured_fixture(&host);
    host.borrow_mut().open(PatternFillDialog::new(PatternFillOptions::bitmap("dots"), swatches()));
    fixture.idle(10);
    assert!(fixture.by_label("Snap to Origin").is_some(), "the dialog shows its pattern row");
    assert!(fixture.by_label(NEW_PRESET).is_none(), "a host that does not ask for the button does not get it");
    assert!(host.borrow_mut().cancel::<PatternFillDialog>(fixture.ctx()), "the plain dialog cancels");
    fixture.idle(4);
    let _ = host.borrow_mut().take::<PatternFillDialog>();

    let mut opened = PatternFillOptions::bitmap("dots");
    opened.scale = 250.0;
    opened.angle = 30.0;
    opened.link = false;
    opened.phase = [7.0, 9.0];
    host.borrow_mut().open(PatternFillDialog::new(opened.clone(), swatches()).new_preset());
    fixture.idle(10);
    let button = fixture.by_label(NEW_PRESET).expect("the button shows for a host that asks for it");
    let picker = fixture.by_label("Pattern").expect("the pattern picker");
    let snap = fixture.by_label("Snap to Origin").expect("Snap to Origin");
    assert!(button.rect.left() >= picker.rect.left(), "the button sits after the picker");
    assert!(button.rect.right() <= snap.rect.left() + 1.0, "the button sits before Snap to Origin");

    fixture.click(&button).idle(3);
    assert_eq!(new_presets(&host), vec!["dots".to_owned()], "one click queues the current pattern once");
    assert!(new_presets(&host).is_empty(), "the queue is taken once");
    fixture.click(&button).idle(3);
    fixture.click(&button).idle(3);
    assert_eq!(new_presets(&host).len(), 2, "two clicks queue two copies");
    let current = host.borrow().get::<PatternFillDialog>().map(|dialog| dialog.current().clone());
    assert_eq!(current, Some(opened.clone()), "the clicks keep the pattern and the values");

    let mut reached = false;
    for _ in 0..20 {
        fixture.key(Key::Tab, Modifiers::NONE).idle(1);
        if fixture.by_label(NEW_PRESET).is_some_and(|button| focused_key(fixture.tree()) == button.node) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches the button");
    let _ = new_presets(&host);
    fixture.key(Key::Space, Modifiers::NONE).idle(3);
    assert_eq!(new_presets(&host), vec!["dots".to_owned()], "Space on the focused button queues one copy");
    fixture.key(Key::Enter, Modifiers::NONE).idle(3);
    assert_eq!(new_presets(&host), vec!["dots".to_owned()], "Enter on the focused button queues one copy");
    assert!(!host.borrow().is_empty(), "the button leaves the dialog open");

    // A press the app has not taken when the dialog closes still reaches it: the copy is not undone by Cancel.
    let button = fixture.by_label(NEW_PRESET).expect("the button is still there");
    fixture.click(&button).idle(3);
    assert!(host.borrow_mut().cancel::<PatternFillDialog>(fixture.ctx()), "the dialog cancels");
    fixture.idle(4);
    assert!(host.borrow().get::<PatternFillDialog>().is_none(), "the dialog is closed");
    assert_eq!(new_presets(&host), vec!["dots".to_owned()], "a press not taken before Cancel survives the close");
    assert!(new_presets(&host).is_empty(), "and is delivered once");
}

/// The texts that resting the pointer on the control named `label` adds to the screen.
fn hover_texts(fixture: &mut Fixture, label: &str) -> String {
    let target = fixture.visible(&fixture.by_label(label).expect("the editor shows the control")).expect("the control is on screen");
    let before: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    fixture.frame(vec![moved(target.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let added: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).filter(|text| !before.contains(text)).collect();
    added.join(" ")
}

/// Measured: the bitmap editor's Angle and Scale carry these tooltips, as the text hovering each shows and as the
/// control's accessible description.
#[trial]
fn pattern_fill_angle_and_scale_carry_their_measured_tooltips() {
    let cases = [("Angle", "Rotate the pattern"), ("Scale", "Set the pattern scaling")];
    for (label, tip) in cases {
        let library = swatches();
        let mut options = PatternFillOptions::bitmap("bubbles");
        let mut fixture = Fixture::new(move |ui| {
            let _ = PatternFillEditor::new("Pattern fill", Bind::bound(&mut options), &library).show(ui);
        });
        fixture.settle();
        let node = fixture.by_label(label).unwrap_or_else(|| panic!("the editor shows {label}")).node;
        assert_eq!(fixture.tree().description_of(node), Some(tip), "{label}: the tooltip is the control's description");
        let shown = hover_texts(&mut fixture, label);
        let one_line = shown.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(one_line.contains(tip), "{label}: resting the pointer shows {tip:?}, the editor shows {shown:?}");
    }
}

/// Whether a click reaches a canvas (a button stands in for it) under the Pattern Fill dialog of `options`.
fn reaches_canvas(options: PatternFillOptions) -> bool {
    let (host, canvas, reached) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(None)), Rc::new(Cell::new(false)));
    let (shown, seen, took) = (Rc::clone(&host), Rc::clone(&canvas), Rc::clone(&reached));
    let mut fixture = Fixture::new(move |ui| {
        let surface = Button::new("Canvas").show(ui);
        seen.set(Some((surface.response().id, surface.response().rect.center())));
        if clicked(&surface) {
            took.set(true);
        }
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1200.0, 900.0));
    fixture.settle();
    let (id, at) = canvas.get().expect("the canvas showed");
    host.borrow_mut().open(PatternFillDialog::new(options, swatches()).canvas(id));
    fixture.idle(4);
    fixture.click_at(at).settle();
    reached.get()
}

/// A press on the document reaches the canvas under a bitmap Pattern Fill dialog whether or not Link with Layer is on,
/// so the pattern can be dragged either way; a preset pattern has no phase and leaves the canvas blocked.
#[trial]
fn a_pattern_drag_reaches_the_canvas_with_link_with_layer_on_or_off() {
    let mut linked = PatternFillOptions::bitmap("bubbles");
    linked.link = true;
    assert!(reaches_canvas(linked.clone()), "linked: the press reaches the canvas");
    let mut unlinked = linked;
    unlinked.link = false;
    assert!(reaches_canvas(unlinked), "unlinked: the press reaches the canvas");
    let preset = PatternFillOptions::preset("bubbles", PatternColors::new(Srgba::BLACK, Srgba::WHITE));
    assert!(!reaches_canvas(preset), "a preset pattern leaves the canvas blocked");
}
