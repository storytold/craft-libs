//! Save for Web's menu right of Preset: its entries and their greying, Save Settings…, Delete Settings, Optimize to
//! File Size… and Repopulate Views (storytold/photocraft#26517).

use craft_behavior::PixelSize;
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogId};
use craft_ui::patterns::form_dialogs::{
    HostedSaveForWeb, SaveForWebOptions, WantedVariant, WebFormat, WebMatte, WebPreset, WebPresetEvent, WebVariant,
};
use craft_ui::testing::{Fixture, trial};
use egui::load::SizedTexture;
use egui::{Key, Modifiers, Vec2};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

const IMAGE: PixelSize = PixelSize::new(200, 100);

/// The menu's entries in the reference application's order.
const ENTRIES: [&str; 8] = [
    "Save Settings…",
    "Delete Settings",
    "Optimize to File Size…",
    "Repopulate Views",
    "Link Slices",
    "Unlink Slices",
    "Unlink All Slices",
    "Edit Output Settings…",
];

fn texture() -> SizedTexture {
    SizedTexture::new(egui::TextureId::Managed(1), Vec2::new(200.0, 100.0))
}

fn png24() -> SaveForWebOptions {
    let mut options = SaveForWebOptions::default();
    options.format = WebFormat::Png24;
    options
}

/// A built-in preset of the default settings.
fn built_in() -> WebPreset {
    let mut preset = WebPreset::new("JPEG Medium", SaveForWebOptions::default());
    preset.built_in = true;
    preset
}

fn open(web: HostedSaveForWeb) -> (Rc<RefCell<DialogHost>>, DialogId, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let id = host.borrow_mut().open(web);
    fixture.settle();
    (host, id, fixture)
}

fn with_web<T>(host: &Rc<RefCell<DialogHost>>, run: impl FnOnce(&mut HostedSaveForWeb) -> T) -> T {
    run(host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("the dialog is open"))
}

fn open_menu(fixture: &mut Fixture) {
    let button = fixture.by_label("Preset Menu").expect("the menu button right of Preset");
    fixture.click(&button).settle();
}

/// The open menu's entries top to bottom, each with whether it takes a click.
fn entries(fixture: &Fixture) -> Vec<(String, bool)> {
    let mut rows = fixture.by_role(Role::MENU_ITEM);
    rows.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    let tree = fixture.tree();
    rows.iter().map(|row| (tree.name_of(row.node).unwrap_or_default().to_owned(), !tree.is_disabled_key(row.node))).collect()
}

fn enabled(fixture: &Fixture, label: &str) -> bool {
    entries(fixture).into_iter().find(|(name, _)| name == label).unwrap_or_else(|| panic!("the menu lists {label}")).1
}

/// Clicks the menu's entry `label`; the Optimize button outside the menu has the same name as its entry.
fn choose(fixture: &mut Fixture, label: &str) {
    let tree = fixture.tree();
    let item = fixture.by_role(Role::MENU_ITEM).into_iter().find(|row| tree.name_of(row.node) == Some(label));
    let item = item.unwrap_or_else(|| panic!("the menu lists {label}"));
    fixture.click(&item).settle();
}

/// Which panes `wanted` asks for.
fn panes(wanted: &[WantedVariant]) -> Vec<usize> {
    wanted.iter().map(|pane| pane.index).collect()
}

/// The button sits right of the Preset picker; its menu lists the entries in order, greyed as measured with a
/// built-in preset selected, a 2-Up view and no slices.
#[trial]
fn the_menu_lists_the_entries_in_order_with_their_greying() {
    let (_, _, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).presets(vec![built_in()]).optimize());
    let preset = fixture.by_label("Preset").expect("the Preset picker").rect;
    let button = fixture.by_label("Preset Menu").expect("the menu button").rect;
    assert!(button.left() >= preset.right() && preset.y_range().contains(button.center().y), "the button {button:?} follows Preset {preset:?}");

    open_menu(&mut fixture);
    let shown = entries(&fixture);
    let names: Vec<&str> = shown.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ENTRIES);
    assert!(!enabled(&fixture, "Save Settings…"), "Save Settings… is greyed while a named preset is selected");
    assert!(!enabled(&fixture, "Delete Settings"), "a built-in preset cannot be deleted");
    assert!(enabled(&fixture, "Optimize to File Size…"));
    assert!(enabled(&fixture, "Repopulate Views"), "Repopulate Views works in 2-Up");
    for label in ["Link Slices", "Unlink Slices", "Unlink All Slices"] {
        assert!(!enabled(&fixture, label), "{label} is greyed without slices");
    }
    assert!(!enabled(&fixture, "Edit Output Settings…"), "Edit Output Settings… does not pretend to work");
}

/// Repopulate Views is greyed in a one-pane view.
#[trial]
fn repopulate_views_is_greyed_in_one_up() {
    let (host, id, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(png24()));
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "view", json!("optimized")).expect("the view takes a name");
    fixture.idle(4);
    open_menu(&mut fixture);
    assert!(!enabled(&fixture, "Repopulate Views"), "Repopulate Views is greyed in 1-Up");
}

/// In 2-Up, Repopulate Views asks the host for the panes again although no setting changed.
#[trial]
fn repopulate_views_asks_for_the_panes_again() {
    let (host, _, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(png24()));
    let first = with_web(&host, HostedSaveForWeb::wanted_variants);
    fixture.idle(4);
    assert!(with_web(&host, HostedSaveForWeb::wanted_variants).is_empty(), "nothing changed, so no pane is asked for");
    open_menu(&mut fixture);
    choose(&mut fixture, "Repopulate Views");
    fixture.idle(2);
    let again = with_web(&host, HostedSaveForWeb::wanted_variants);
    assert_eq!(panes(&again), panes(&first), "Repopulate Views asks for the shown panes again");
    assert!(
        !again.is_empty() && again.iter().all(|pane| first.iter().all(|before| pane.request.revision > before.request.revision)),
        "under a new revision"
    );
}

/// Save Settings… asks for a name and reports the current settings under it; a name the list has waits.
#[trial]
fn save_settings_asks_for_a_name_and_reports_a_preset() {
    let (host, _, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(png24()).presets(vec![built_in()]));
    open_menu(&mut fixture);
    assert!(enabled(&fixture, "Save Settings…"), "unnamed settings can be saved");
    choose(&mut fixture, "Save Settings…");
    fixture.idle(2);

    fixture.key(Key::A, Modifiers::COMMAND).type_text("jpeg medium").idle(2);
    let save = fixture.by_label("Save").expect("the Save button of the name rows");
    assert!(fixture.tree().is_disabled_key(save.node), "a name the list has cannot be saved");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("Mine").key(Key::Enter, Modifiers::NONE).idle(4);
    let events = with_web(&host, HostedSaveForWeb::take_preset_events);
    let saved: Vec<&WebPreset> =
        events.iter().filter_map(|event| if let WebPresetEvent::Saved(preset) = event { Some(preset) } else { None }).collect();
    assert_eq!(saved.len(), 1, "Enter saves once: {events:?}");
    assert_eq!(saved[0].name, "Mine");
    assert_eq!(saved[0].options.format, WebFormat::Png24, "the preset holds the current settings");
    assert!(fixture.by_label("Settings name").is_none(), "the name rows close after saving");
}

/// Delete Settings deletes the selected user preset.
#[trial]
fn delete_settings_deletes_the_selected_user_preset() {
    let mine = WebPreset::new("Mine", png24());
    let (host, _, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(png24()).presets(vec![built_in(), mine]));
    open_menu(&mut fixture);
    assert!(enabled(&fixture, "Delete Settings"), "a selected user preset can be deleted");
    choose(&mut fixture, "Delete Settings");
    let events = with_web(&host, HostedSaveForWeb::take_preset_events);
    assert!(events.iter().any(|event| matches!(event, WebPresetEvent::Deleted(name) if name == "Mine")), "{events:?}");
}

/// Choosing between equal settings keeps the displayed name for Delete Settings.
#[trial]
fn delete_settings_uses_the_picked_preset_when_the_settings_match() {
    let presets = vec![WebPreset::new("First", png24()), WebPreset::new("Mine", png24())];
    let (host, id, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(png24()).presets(presets));
    host.borrow_mut().set_json_field(fixture.ctx(), id, "preset", json!("Mine")).expect("the preset is listed");
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Mine"), "the picker shows the selected preset");
    open_menu(&mut fixture);
    assert!(enabled(&fixture, "Delete Settings"), "a selected user preset can be deleted");
    choose(&mut fixture, "Delete Settings");
    let events = with_web(&host, HostedSaveForWeb::take_preset_events);
    assert!(matches!(events.as_slice(), [WebPresetEvent::Deleted(name)] if name == "Mine"), "{events:?}");
}

/// Optimize to File Size… in the menu opens the Optimize rows.
#[trial]
fn the_optimize_entry_opens_the_rows() {
    let (host, _, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).optimize());
    open_menu(&mut fixture);
    choose(&mut fixture, "Optimize to File Size…");
    fixture.idle(2);
    assert!(with_web(&host, HostedSaveForWeb::take_optimize_open), "opening the rows asks for the opening size");
    assert!(fixture.by_label("Desired File Size (K)").is_some(), "the rows are open");
}

/// Choosing Save Settings… again while its rows are open keeps the name typed in them.
#[trial]
fn choosing_save_settings_again_keeps_the_typed_name() {
    let (host, _, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(png24()).presets(vec![built_in()]));
    open_menu(&mut fixture);
    choose(&mut fixture, "Save Settings…");
    fixture.idle(2);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("Mine").idle(2);

    open_menu(&mut fixture);
    choose(&mut fixture, "Save Settings…");
    fixture.idle(2);
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    let events = with_web(&host, HostedSaveForWeb::take_preset_events);
    assert!(
        events.iter().any(|event| matches!(event, WebPresetEvent::Saved(preset) if preset.name == "Mine")),
        "the typed name is saved: {events:?}"
    );
}

/// A picked matte of the colour saved in a Foreground Color preset is another setting for a host with its own
/// foreground: Save Settings… opens its name rows, and they stay until the name is saved.
#[trial]
fn the_name_rows_stay_open_for_a_picked_matte_of_a_foreground_presets_saved_colour() {
    let mut saved = SaveForWebOptions::default();
    saved.matte_kind = WebMatte::Foreground;
    saved.matte = [200, 0, 0];
    let mut picked = saved.clone();
    picked.matte_kind = WebMatte::Other;
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture())
        .matte_colors([10, 20, 30], [4, 5, 6])
        .options(picked)
        .presets(vec![WebPreset::new("Over foreground", saved)]);
    let (host, _, mut fixture) = open(web);
    open_menu(&mut fixture);
    assert!(enabled(&fixture, "Save Settings…"), "no preset holds the picked matte");
    choose(&mut fixture, "Save Settings…");
    fixture.idle(4);
    assert!(fixture.by_label("Settings name").is_some(), "the name rows stay open");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("Red").key(Key::Enter, Modifiers::NONE).idle(4);
    let events = with_web(&host, HostedSaveForWeb::take_preset_events);
    assert!(
        matches!(events.as_slice(), [WebPresetEvent::Saved(preset)]
            if preset.name == "Red" && preset.options.matte_kind == WebMatte::Other && preset.options.matte == [200, 0, 0]),
        "the picked matte is saved: {events:?}"
    );
}

/// The name rows close once a named preset holds the settings, as the entry greys.
#[trial]
fn the_name_rows_close_when_a_named_preset_holds_the_settings() {
    let (host, _, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(png24()).presets(vec![built_in()]));
    open_menu(&mut fixture);
    choose(&mut fixture, "Save Settings…");
    fixture.idle(2);
    assert!(fixture.by_label("Settings name").is_some(), "the name rows are open");

    with_web(&host, |web| web.set_presets(vec![built_in(), WebPreset::new("Mine", png24())]));
    fixture.idle(4);
    assert!(fixture.by_label("Settings name").is_none(), "nothing is left to name");
}

/// Repopulate Views chosen while a 4-Up choice waits does not drop the choice a held Save is waiting on: the choice
/// applies first, then the panes are asked for again.
#[trial]
fn repopulate_views_keeps_a_waiting_four_up_choice() {
    let (host, id, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(png24()));
    let tab = fixture.by_label("4-Up").expect("the 4-Up tab");
    fixture.click(&tab).settle();
    let first = with_web(&host, |web| {
        let wanted = web.wanted_variants();
        for variant in &wanted {
            web.set_variant(WebVariant::new(variant.index, variant.request.revision, texture(), 1000));
        }
        wanted
    });
    fixture.advance(1.0).settle();

    let tree = fixture.tree();
    let pane = tree.keys().into_iter().find(|key| tree.name_of(*key).is_some_and(|name| name.starts_with("Optimized 3: ")));
    let pane = pane.and_then(|key| fixture.target(key)).expect("the ready alternative");
    fixture.click(&pane);
    assert!(!host.borrow_mut().confirm_by_id(fixture.ctx(), id), "Save waits for the choice");
    open_menu(&mut fixture);
    choose(&mut fixture, "Repopulate Views");
    assert_eq!(with_web(&host, |web| web.current().format), WebFormat::Png24, "the choice is still waiting");

    fixture.advance(1.0).settle();
    assert_ne!(with_web(&host, |web| web.current().format), WebFormat::Png24, "the waiting choice applies");
    let path = with_web(&host, HostedSaveForWeb::pick_path).expect("the held Save asks for a destination");
    assert_ne!(path.file_name.as_deref(), Some("poster.png"), "the destination follows the chosen format");
    let again = with_web(&host, HostedSaveForWeb::wanted_variants);
    assert_eq!(panes(&again), panes(&first), "every pane of 4-Up is asked for again");
}

/// A user preset named as a built-in one is not deleted from the menu, as from the Preset row: the host deletes by name.
#[trial]
fn delete_settings_is_greyed_for_a_name_a_built_in_preset_has() {
    let namesake = WebPreset::new("JPEG Medium", png24());
    let (_, _, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(png24()).presets(vec![built_in(), namesake]));
    open_menu(&mut fixture);
    assert!(!enabled(&fixture, "Delete Settings"), "the name is a built-in preset's");
}
