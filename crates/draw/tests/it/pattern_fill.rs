//! The Pattern Fill dialog's automation: its fields, set and confirmed through the host; its "Create a new preset
//! from this pattern" button; and the editor's tooltips.

use std::cell::RefCell;
use std::rc::Rc;

use craft_draw::ui::pattern::{PatternColors, PatternFillDialog, PatternFillEditor, PatternFillOptions, PatternSwatch};
use craft_theme::Srgba;
use craft_ui::contract::Bind;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::dialog::{DialogHost, DialogId, DialogResult, dialog_id};
use craft_ui::runtime::measure;
use craft_ui::testing::access::focused_key;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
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
