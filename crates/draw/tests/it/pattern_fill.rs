//! The Pattern Fill dialog's automation: its fields, set and confirmed through the host; its "Create a new preset
//! from this pattern" button; and the editor's tooltips.

use std::cell::RefCell;
use std::rc::Rc;

use craft_draw::ui::{PatternColors, PatternFillDialog, PatternFillEditor, PatternFillOptions, PatternPickerFn, PatternSwatch};
use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::dialog::{DialogHost, DialogId, DialogResult, dialog_id};
use craft_ui::patterns::presets::{DefaultOpen, PresetFns, PresetPicker, PresetRow, PresetSource};
use craft_ui::runtime::measure;
use craft_ui::testing::access::focused_key;
use craft_ui::testing::focus::AccessActionKind;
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

/// A Scale typed with a fraction commits as the nearest whole percent (50.5 becomes 51), and the
/// field shows no decimals (photocraft#25816).
#[trial]
fn typed_scale_is_a_whole_percent() {
    let held = Rc::new(RefCell::new(PatternFillOptions::bitmap("bubbles")));
    let (value, library) = (Rc::clone(&held), swatches());
    let mut fixture = Fixture::new(move |ui| {
        let mut options = value.borrow().clone();
        let _ = PatternFillEditor::new("Pattern fill", Bind::bound(&mut options), &library).show(ui);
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
