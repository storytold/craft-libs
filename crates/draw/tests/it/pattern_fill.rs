//! The Pattern Fill dialog's automation: its fields, set and confirmed through the host; and the editor's tooltips.

use craft_draw::ui::pattern::{PatternColors, PatternFillDialog, PatternFillEditor, PatternFillOptions, PatternSwatch};
use craft_theme::Srgba;
use craft_ui::contract::Bind;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::dialog::{DialogHost, DialogId, DialogResult};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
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
