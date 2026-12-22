//! The Pattern Fill dialog's automation: its fields, set and confirmed through the host.

use std::cell::RefCell;
use std::rc::Rc;

use craft_draw::ui::{PatternColors, PatternFillDialog, PatternFillEditor, PatternFillOptions, PatternPickerFn, PatternSwatch};
use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::dialog::{DialogHost, DialogId, DialogResult};
use craft_ui::patterns::presets::{DefaultOpen, PresetFns, PresetPicker, PresetRow, PresetSource};
use craft_ui::testing::focus::AccessActionKind;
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
