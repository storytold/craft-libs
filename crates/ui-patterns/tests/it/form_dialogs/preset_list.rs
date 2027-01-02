//! The open preset list of Save PDF, Save for Web and Export As: Rename… and Delete in the menu of a row.

use super::pdf_export::{dialog, listed, mine};
use craft_behavior::PixelSize;
use craft_pdf::settings::PdfPreset;
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogId};
use craft_ui::patterns::form_dialogs::{
    ExportOptions, HostedExportAs, HostedPdfExport, HostedSaveForWeb, PdfExportWords, PdfPresetEvent, SaveForWebOptions, WebFormat, WebPreset,
    WebPresetEvent,
};
use craft_ui::patterns::presets::{GroupPath, NamedPresetEvent, PresetLibrary, PresetWords};
use craft_ui::testing::access::NodeKey;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::load::SizedTexture;
use egui::{Key, Modifiers, Vec2};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

/// A host with the dialog that `open` opens, in a room large enough for it.
fn opened(open: impl FnOnce(&mut DialogHost) -> DialogId) -> (Rc<RefCell<DialogHost>>, DialogId, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = open(&mut host.borrow_mut());
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.window(Vec2::new(1400.0, 1000.0));
    fixture.settle();
    (host, id, fixture)
}

/// Opens the list of the field named `field`.
pub(super) fn open_list(fixture: &mut Fixture, field: &str) {
    let picker = fixture.by_label(field).expect("the preset field");
    fixture.click(&picker).settle();
}

/// Opens the menu of the row `preset` of the open list.
pub(super) fn open_row_menu(fixture: &mut Fixture, preset: &str) {
    let rows = fixture.by_role(Role::TREE_ITEM);
    let row = rows.into_iter().find(|row| fixture.tree().name_of(row.node) == Some(preset));
    let at = row.unwrap_or_else(|| panic!("the list shows {preset}")).rect.center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
}

/// The item `name` of the open menu.
fn menu_item(fixture: &Fixture, name: &str) -> NodeKey {
    let items = fixture.by_role(Role::MENU_ITEM);
    items.into_iter().map(|item| item.node).find(|node| fixture.tree().name_of(*node) == Some(name)).unwrap_or_else(|| panic!("the menu has {name}"))
}

/// Runs the item `name` of the open menu.
pub(super) fn run_item(fixture: &mut Fixture, name: &str) {
    let item = fixture.target(menu_item(fixture, name)).expect("the item shows");
    fixture.click(&item).settle();
}

/// Renames the row `preset` of the open list to `name` through its menu.
pub(super) fn rename(fixture: &mut Fixture, preset: &str, name: &str) {
    open_row_menu(fixture, preset);
    run_item(fixture, "Rename…");
    fixture.key(Key::A, Modifiers::COMMAND).settle();
    fixture.type_text(name).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

/// Deletes the row `preset` of the open list through its menu.
pub(super) fn delete(fixture: &mut Fixture, preset: &str) {
    open_row_menu(fixture, preset);
    run_item(fixture, "Delete");
}

/// Whether Rename… and Delete are grayed in the menu of the row `preset` of the open list.
fn grayed(fixture: &mut Fixture, preset: &str) -> [bool; 2] {
    open_row_menu(fixture, preset);
    ["Rename…", "Delete"].map(|name| fixture.tree().is_disabled_key(menu_item(fixture, name)))
}

/// The refusals of a name that show.
fn refusals(fixture: &Fixture) -> Vec<&'static str> {
    let words = PresetWords::default();
    let shown = |why: &str| fixture.texts().iter().any(|run| run.text == why);
    [("taken", shown(words.name_taken.as_str())), ("invalid", shown(words.name_invalid.as_str()))]
        .into_iter()
        .filter_map(|(why, shown)| shown.then_some(why))
        .collect()
}

/// In Save PDF the chosen preset follows its rename. A listed name, and `default` in any letter case, is refused where
/// it is typed: no event is filed and the chosen preset stays. Another case of the preset's own name is no clash.
#[trial]
fn save_pdf_renames_a_preset_from_its_open_list() {
    let field = PdfExportWords::default().preset;
    let cases = [("Rose", None), ("MINE", None), ("press quality", Some("taken")), ("épreuve", Some("taken")), ("Default", Some("invalid"))];
    for (typed, refusal) in cases {
        let other = PdfPreset { name: "Épreuve".to_owned(), ..mine() };
        let (host, id, mut fixture) = opened(|host| host.open(dialog().saved_presets(vec![mine(), other])));
        open_list(&mut fixture, field.as_str());
        rename(&mut fixture, "Mine", typed);

        assert_eq!(refusals(&fixture), Vec::from_iter(refusal), "{typed}");
        let events = host.borrow_mut().get_mut_by_id::<HostedPdfExport>(id).expect("open").take_preset_events();
        let filed = match events.as_slice() {
            [PdfPresetEvent::Renamed { from, to, .. }] if from == "Mine" => Some(to.as_str()),
            [] => None,
            other => panic!("{typed}: {other:?}"),
        };
        assert_eq!(filed, refusal.is_none().then_some(typed), "{typed}");
        assert_eq!(listed(&host.borrow(), id, "preset"), json!(filed.unwrap_or("Mine")), "{typed}");
    }
}

/// Of two saved presets whose names differ only in case, neither takes the name of the other from the open list.
#[trial]
fn save_pdf_refuses_the_name_of_a_preset_that_differs_in_case() {
    let lower = PdfPreset { name: "mine".to_owned(), ..mine() };
    let (host, id, mut fixture) = opened(|host| host.open(dialog().saved_presets(vec![mine(), lower])));
    open_list(&mut fixture, PdfExportWords::default().preset.as_str());
    rename(&mut fixture, "Mine", "mine");

    assert_eq!(refusals(&fixture), ["taken"]);
    let events = host.borrow_mut().get_mut_by_id::<HostedPdfExport>(id).expect("open").take_preset_events();
    assert!(events.is_empty(), "{events:?}");
}

/// Deleting the chosen preset of Save PDF from the list leaves none chosen; deleting another one keeps the choice.
#[trial]
fn save_pdf_deletes_a_preset_from_its_open_list() {
    let field = PdfExportWords::default().preset;
    for (deleted, chosen) in [("Mine", Value::Null), ("Other", json!("Mine"))] {
        let other = PdfPreset { name: "Other".to_owned(), ..mine() };
        let (host, id, mut fixture) = opened(|host| host.open(dialog().saved_presets(vec![mine(), other])));
        open_list(&mut fixture, field.as_str());
        delete(&mut fixture, deleted);

        let events = host.borrow_mut().get_mut_by_id::<HostedPdfExport>(id).expect("open").take_preset_events();
        assert!(matches!(events.as_slice(), [PdfPresetEvent::Deleted(name)] if name == deleted), "{deleted}: {events:?}");
        assert_eq!(listed(&host.borrow(), id, "preset"), chosen, "{deleted}");
    }
}

/// The menu of a built-in preset in Save PDF has Rename… and Delete grayed, that of a saved one enabled.
#[trial]
fn save_pdf_grays_rename_and_delete_of_a_built_in_preset() {
    let words = PdfExportWords::default();
    for (preset, expected) in [(words.preset_press.as_str(), [true; 2]), ("Mine", [false; 2])] {
        let (_host, _, mut fixture) = opened(|host| host.open(dialog()));
        open_list(&mut fixture, words.preset.as_str());
        assert_eq!(grayed(&mut fixture, preset), expected, "{preset}");
    }
}

/// Save for Web on the saved preset Mine, beside the built-in JPEG Medium and the saved Warm and Épreuve.
fn web() -> (Rc<RefCell<DialogHost>>, Fixture) {
    let format = |format: WebFormat| {
        let mut options = SaveForWebOptions::default();
        options.format = format;
        options
    };
    let mut built_in = WebPreset::new("JPEG Medium", SaveForWebOptions::default());
    built_in.built_in = true;
    let presets = vec![
        built_in,
        WebPreset::new("Mine", format(WebFormat::Png24)),
        WebPreset::new("Warm", format(WebFormat::Gif)),
        WebPreset::new("Épreuve", format(WebFormat::Gif)),
    ];
    let texture = SizedTexture::new(egui::TextureId::Managed(1), Vec2::new(200.0, 100.0));
    let dialog = HostedSaveForWeb::new("poster.psd", PixelSize::new(200, 100), texture).options(format(WebFormat::Png24)).presets(presets);
    let (host, _, fixture) = opened(|host| host.open(dialog));
    (host, fixture)
}

fn web_events(host: &Rc<RefCell<DialogHost>>) -> Vec<WebPresetEvent> {
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("the dialog is open").take_preset_events()
}

/// Save for Web files a rename and a deletion from the open list, and refuses a listed name where it is typed.
#[trial]
fn save_for_web_renames_and_deletes_a_preset_from_its_open_list() {
    let cases = [("Rose", None), ("MINE", None), ("warm", Some("taken")), ("épreuve", Some("taken")), ("jpeg medium", Some("taken"))];
    for (typed, refusal) in cases {
        let (host, mut fixture) = web();
        open_list(&mut fixture, "Preset");
        rename(&mut fixture, "Mine", typed);
        assert_eq!(refusals(&fixture), Vec::from_iter(refusal), "{typed}");
        let events = web_events(&host);
        let filed = match events.as_slice() {
            [WebPresetEvent::Renamed { from, to, .. }] if from == "Mine" => Some(to.as_str()),
            [] => None,
            other => panic!("{typed}: {other:?}"),
        };
        assert_eq!(filed, refusal.is_none().then_some(typed), "{typed}");
    }

    let (host, mut fixture) = web();
    open_list(&mut fixture, "Preset");
    delete(&mut fixture, "Warm");
    let events = web_events(&host);
    assert!(matches!(events.as_slice(), [WebPresetEvent::Deleted(name)] if name == "Warm"), "{events:?}");
}

/// The menu of a built-in preset in Save for Web has Rename… and Delete grayed, that of a saved one enabled.
#[trial]
fn save_for_web_grays_rename_and_delete_of_a_built_in_preset() {
    for (preset, expected) in [("JPEG Medium", [true; 2]), ("Mine", [false; 2])] {
        let (_host, mut fixture) = web();
        open_list(&mut fixture, "Preset");
        assert_eq!(grayed(&mut fixture, preset), expected, "{preset}");
    }
}

/// Export As renames and deletes the preset in its library and reports it. The library keeps its names when the list
/// refuses the new one.
#[trial]
fn export_as_renames_and_deletes_a_preset_from_its_open_list() {
    let jpeg = || {
        let mut options = ExportOptions::default();
        options.format = "jpg".to_owned();
        options
    };
    let open = || {
        let mut library = PresetLibrary::new();
        library.add(&GroupPath::root(), "Mine", jpeg()).expect("a new name");
        library.add(&GroupPath::root(), "Warm", ExportOptions::default()).expect("a new name");
        let dialog = HostedExportAs::new("Poster", PixelSize::new(1200, 800), jpeg()).presets(library);
        let (host, _, mut fixture) = opened(|host| host.open(dialog));
        open_list(&mut fixture, "Preset");
        (host, fixture)
    };
    let state = |host: &Rc<RefCell<DialogHost>>| {
        let mut host = host.borrow_mut();
        let dialog = host.get_mut::<HostedExportAs>().expect("the dialog is open");
        let names: Vec<String> = dialog.saved_presets().items().iter().map(|item| item.name.clone()).collect();
        (names, dialog.take_preset_events())
    };

    for (typed, refusal) in [("Rose", None), ("MINE", None), ("warm", Some("taken"))] {
        let (host, mut fixture) = open();
        rename(&mut fixture, "Mine", typed);
        assert_eq!(refusals(&fixture), Vec::from_iter(refusal), "{typed}");
        let (names, events) = state(&host);
        assert_eq!(names, [if refusal.is_none() { typed } else { "Mine" }, "Warm"]);
        match events.as_slice() {
            [NamedPresetEvent::Rename { key, text, .. }] if refusal.is_none() => assert_eq!((key.as_str(), text.as_str()), ("Mine", typed)),
            events => assert!(refusal.is_some() && events.is_empty(), "{typed}: {events:?}"),
        }
    }

    let (host, mut fixture) = open();
    delete(&mut fixture, "Mine");
    let (names, events) = state(&host);
    assert_eq!(names, ["Warm"]);
    assert!(matches!(events.as_slice(), [NamedPresetEvent::Delete(name)] if name == "Mine"), "{events:?}");
}
