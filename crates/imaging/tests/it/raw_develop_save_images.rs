//! RAW Develop's Save Images: the Save Options window, the one-click presets, the progress of a running save, and the
//! rules of the options (file names, Begin Numbering, Resize to Fit) the app's writer shares.

use craft_behavior::PixelSize;
use craft_imaging::save_images::{ExtensionCase, NameCase, NameInput, NamePart, SaveFit, SaveFormat, SaveImagesOptions, SavePreset};
use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopOpen, RawFilmItem, RawTarget, SaveProgress};
use craft_ui::runtime::access::Role;
use craft_ui::testing::trial;
use egui::{Key, Modifiers};
use serde_json::json;

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

/// The formats the app of these trials writes: no Digital Negative.
const FORMATS: [SaveFormat; 4] = [SaveFormat::Jpeg, SaveFormat::Png, SaveFormat::Tiff, SaveFormat::Psd];

/// Four raws being opened, offering Save Images.
fn open() -> RawDevelopOpen {
    let items = NAMES.map(|name| RawFilmItem::new(name).settings(settings(0.0, 0.0)));
    open_with(settings(0.0, 0.0), items).save_images(FORMATS.to_vec(), NAMES.map(NameInput::new).to_vec())
}

/// The Save Images reports among `events`: the raws and the options of each.
fn saves(events: &[RawDevelopEvent]) -> Vec<(Vec<usize>, SaveImagesOptions)> {
    events
        .iter()
        .filter_map(|event| match event {
            RawDevelopEvent::SaveImages { raws, options, .. } => Some((raws.clone(), (**options).clone())),
            _ => None,
        })
        .collect()
}

/// Name parts `name_` + a three-digit serial number.
fn numbered() -> serde_json::Value {
    json!([{"Name": "AsIs"}, {"Text": "_"}, {"Serial": {"digits": 3}}, null])
}

#[trial]
fn save_writes_the_selected_raws_and_the_next_window_starts_after_the_last_number() {
    let mut harness = Harness::new(open());
    harness.select(&[1, 2, 3]);
    harness.set("saveImages", json!(true)).expect("Save Images opens its window");
    assert_eq!(harness.fields()["saveImages"]["windowOpen"], true);
    harness.set("saveOptions", json!({"parts": numbered(), "begin": 7})).expect("the window takes the naming");
    assert_eq!(harness.fields()["saveImages"]["example"], "IMG_0001_007.jpg", "the Example line names the first photo");
    harness.events();

    harness.set("saveImagesSave", json!(true)).expect("Save saves");
    let saved = saves(&harness.events());
    assert_eq!(saved.len(), 1, "one save of the selection");
    assert_eq!(saved[0].0, [0, 1, 2, 3], "every selected raw, in filmstrip order");
    let names = saved[0].1.names(&NAMES.map(NameInput::new));
    assert_eq!(names.first().map(String::as_str), Some("IMG_0001_007.jpg"));
    assert_eq!(names.last().map(String::as_str), Some("IMG_0004_010.jpg"), "one counter across the four photos");
    assert_eq!(saved[0].1.name_at(&NameInput::new(NAMES[3]), 3), names[3], "a writer naming one file at a time gets the same names");
    assert_eq!(harness.fields()["saveImages"]["windowOpen"], false, "the Save Options window closes; RAW Develop stays");

    harness.with(|hosted| hosted.workspace_mut().set_save_progress(None));
    harness.set("saveImages", json!(true)).expect("the window opens again");
    let next = &harness.fields()["saveImages"]["options"];
    assert!(next["begin"].as_u64() > Some(10), "Begin Numbering moves on past the last number used");
    assert_eq!(next["parts"], numbered(), "the rest is remembered");
}

#[trial]
fn appending_keeps_save_names_at_their_filmstrip_positions() {
    for (inputs, shown_example) in [(vec![NameInput::new("ORIGINAL.CR3")], json!("ORIGINAL_007.jpg")), (Vec::new(), json!(null))] {
        let shown = settings(0.0, 0.0);
        let open = RawDevelopOpen::new(NAMES[0], PixelSize::new(400, 200), RawTarget::OpenRaw, shown.clone()).save_images(FORMATS.to_vec(), inputs);
        let mut harness = Harness::new(open);
        harness.with(|hosted| hosted.workspace_mut().push_item(RawFilmItem::new(NAMES[1]), NameInput::new("LATE.CR3")));
        harness.set("saveImages", json!(true)).expect("the Save Options window opens");
        harness.set("saveOptions", json!({"parts": numbered(), "begin": 7})).expect("the window takes the naming");
        assert_eq!(harness.fields()["saveImages"]["example"], shown_example, "the opening input stays with the first raw");

        harness.with(|hosted| hosted.workspace_mut().show_item(1, shown.clone(), shown, None));
        assert_eq!(harness.fields()["saveImages"]["example"], "LATE_007.jpg", "the appended input follows its raw");
    }
}

#[trial]
fn cancel_discards_the_windows_changes() {
    let mut harness = Harness::new(open());
    harness.set("saveImages", json!(true)).expect("the window opens");
    let start = harness.fields()["saveImages"]["options"].clone();
    harness.set("saveOptions", json!({"format": "png", "begin": 40})).expect("the window takes the changes");
    harness.set("saveImagesCancel", json!(true)).expect("Cancel closes");
    assert!(saves(&harness.events()).is_empty(), "Cancel saves nothing");
    harness.set("saveImages", json!(true)).expect("the window opens again");
    assert_eq!(harness.fields()["saveImages"]["options"], start, "the next window starts from the options before the cancelled edit");
}

#[trial]
fn a_format_without_a_writer_is_refused_never_saved_as_done() {
    let mut harness = Harness::new(open());
    let formats = harness.fields()["saveImages"]["formats"].clone();
    assert!(!formats.as_array().is_some_and(|all| all.contains(&json!("dng"))), "the reply lists only the formats the app writes");
    assert!(harness.set("saveAsDng", json!(true)).is_err(), "Save as DNG is refused without a DNG writer");
    harness.set("saveImages", json!(true)).expect("the window opens");
    assert!(harness.set("saveOptions", json!({"format": "dng"})).is_err(), "the window refuses the format too");
    assert!(harness.set("saveOptions", json!({"qualty": 3})).is_err(), "an unknown option is refused, not ignored");
    assert!(saves(&harness.events()).is_empty());
}

#[trial]
fn save_as_jpeg_saves_at_once_and_the_window_is_the_users_own_after_an_edit() {
    let mut harness = Harness::new(open());
    harness.set("saveAsJpeg", json!(true)).expect("Save as JPEG saves");
    let saved = saves(&harness.events());
    assert_eq!(saved.len(), 1);
    assert_eq!((saved[0].1.format, saved[0].1.preset), (SaveFormat::Jpeg, SavePreset::SaveAsJpeg));
    assert_eq!(harness.fields()["saveImages"]["windowOpen"], false, "a preset saves without the window");

    harness.with(|hosted| hosted.workspace_mut().set_save_progress(None));
    harness.set("saveImages", json!(true)).expect("the window opens");
    harness.set("saveOptions", json!({"preset": "saveAsJpeg"})).expect("a preset is picked");
    assert_eq!(harness.fields()["saveImages"]["options"]["preset"], "saveAsJpeg");
    harness.set("saveOptions", json!({"quality": 3})).expect("an edit");
    assert_eq!(harness.fields()["saveImages"]["options"]["preset"], "custom", "an edit makes the options Custom");
    harness.set("saveOptions", json!({"quality": 5.0})).expect("a whole number written with a zero fraction");
    assert_eq!(harness.fields()["saveImages"]["options"]["quality"], 5);
    assert!(harness.set("saveOptions", json!({"quality": 5.5})).is_err(), "a fraction is refused");
}

#[trial]
fn the_button_and_the_windows_save_work_by_click_and_progress_offers_stop_saving() {
    let mut harness = Harness::new(open());
    harness.click(Role::BUTTON, "Save Images");
    assert_eq!(harness.fields()["saveImages"]["windowOpen"], true, "the button opens the Save Options window");
    assert!(harness.shows("Save Options"), "the window shows");
    harness.events();
    harness.click(Role::BUTTON, "Save");
    assert_eq!(saves(&harness.events()).len(), 1, "the window's Save saves");

    assert!(harness.named(Role::BUTTON, "Stop Saving").is_some(), "a running save offers Stop Saving");
    assert!(harness.set("saveImages", json!(true)).is_err(), "one save at a time");
    harness.with(|hosted| hosted.workspace_mut().set_save_progress(Some(SaveProgress::new(1, 4))));
    harness.fixture.idle(2);
    assert_eq!(harness.fields()["saveImages"]["progress"], json!({"done": 1, "count": 4}));
    harness.click(Role::BUTTON, "Stop Saving");
    assert!(harness.events().iter().any(|event| matches!(event, RawDevelopEvent::StopSaving)), "Stop Saving asks the app to stop");

    let ctx = harness.fixture.ctx().clone();
    harness.with(|hosted| hosted.workspace_mut().save_ended(&ctx, "Saved 1 of 4 images".into()));
    harness.fixture.idle(2);
    assert_eq!(harness.fields()["saveImages"]["progress"], json!(null));
    assert_eq!(harness.fields()["saveImages"]["enabled"], true, "a new save can start once the last ended");
}

#[trial]
fn without_formats_from_the_app_there_is_no_save_images() {
    let mut harness = Harness::new(open_with(settings(0.0, 0.0), NAMES.map(RawFilmItem::new)));
    assert!(harness.fields().get("saveImages").is_none(), "no Save Images without formats from the app");
    assert!(harness.set("saveImages", json!(true)).is_err());
    assert!(harness.named(Role::BUTTON, "Save Images").is_none());
}

#[trial]
fn every_fit_keeps_the_proportions_and_dont_enlarge_keeps_a_small_photo() {
    for fit in SaveFit::ALL {
        let options = SaveImagesOptions {
            resize: true,
            fit,
            dont_enlarge: false,
            width: 600,
            height: 400,
            side: 500,
            megapixels: 0.2,
            percent: 50.0,
            ..SaveImagesOptions::default()
        };
        let (w, h) = options.fitted(1200, 800);
        assert!(w < 1200 && h < 800, "{fit:?} shrinks a large photo");
        assert!((f64::from(w) / f64::from(h) - 1.5).abs() < 0.01, "{fit:?} keeps 3:2");
        let enlarge = SaveImagesOptions { percent: 300.0, side: 5000, width: 5000, height: 5000, megapixels: 50.0, ..options.clone() };
        assert!(enlarge.fitted(1200, 800).0 > 1200, "{fit:?} enlarges without Don't Enlarge");
        let kept = SaveImagesOptions { dont_enlarge: true, ..enlarge };
        assert_eq!(kept.fitted(1200, 800), (1200, 800), "{fit:?} keeps the size with Don't Enlarge");
    }
}

#[trial]
fn dimensions_fit_whichever_way_the_photo_is_turned() {
    let dimensions = SaveImagesOptions { resize: true, fit: SaveFit::Dimensions, width: 600, height: 400, ..SaveImagesOptions::default() };
    let (w, h) = dimensions.fitted(800, 1200);
    assert!(w < h && h <= 600 && w <= 400, "a portrait photo fits the turned box");
    let box_fit = SaveImagesOptions { fit: SaveFit::WidthHeight, ..dimensions };
    assert!(box_fit.fitted(800, 1200).1 <= 400, "Width & Height does not turn the box");
}

#[trial]
fn the_begin_number_moves_on_only_with_a_serial_part_and_the_extension_follows_the_format() {
    let numbered = SaveImagesOptions {
        parts: vec![Some(NamePart::Name(NameCase::AsIs)), Some(NamePart::Text("_".into())), Some(NamePart::Serial { digits: 3 }), None],
        begin: 7,
        ..SaveImagesOptions::default()
    };
    assert_eq!(numbered.begin_text().as_deref(), Some("007"));
    assert!(numbered.after_save(4).begin > numbered.begin);
    let plain = SaveImagesOptions::default();
    assert_eq!(plain.after_save(4).begin, plain.begin, "without a serial part the begin number stays");
    let upper = SaveImagesOptions { format: SaveFormat::Png, extension: ExtensionCase::Upper, ..SaveImagesOptions::default() };
    assert!(upper.example(&NameInput::new("a.CR3")).ends_with(".PNG"));
}

#[trial]
fn a_second_save_while_one_runs_is_refused_and_numbering_moves_on_once() {
    let mut harness = Harness::new(open());
    let begin = |harness: &Harness| harness.fields()["saveImages"]["options"]["begin"].as_u64().expect("the window shows Begin Numbering");
    // A first save remembers numbered options, so the next saves count on from them.
    harness.set("saveImages", json!(true)).expect("the window opens");
    harness.set("saveOptions", json!({"parts": numbered(), "begin": 7})).expect("the window takes the naming");
    harness.set("saveImagesSave", json!(true)).expect("Save saves");
    harness.with(|hosted| hosted.workspace_mut().set_save_progress(None));
    harness.set("saveImages", json!(true)).expect("the window opens again");
    let baseline = begin(&harness);
    let raws = harness.with(|hosted| hosted.workspace().selected().len()) as u64;
    harness.events();

    harness.set("saveAsJpeg", json!(true)).expect("Save as JPEG saves");
    assert_eq!(saves(&harness.events()).len(), 1);
    assert!(harness.set("saveImagesSave", json!(true)).is_err(), "the window's Save waits for the running save");
    harness.click(Role::BUTTON, "Save");
    assert!(saves(&harness.events()).is_empty(), "a click on Save starts no second save either");
    assert_eq!(harness.fields()["saveImages"]["windowOpen"], true, "the window keeps its options");

    harness.with(|hosted| hosted.workspace_mut().set_save_progress(None));
    harness.set("saveImagesCancel", json!(true)).expect("Cancel closes");
    harness.set("saveImages", json!(true)).expect("the window opens again");
    assert_eq!(begin(&harness), baseline + raws, "Begin Numbering moved on for the accepted save only");
}

#[trial]
fn a_preset_is_checked_for_the_format_it_picks() {
    let mut harness = Harness::new(open());
    harness.set("saveImages", json!(true)).expect("the window opens");
    assert!(harness.set("saveOptions", json!({"preset": "saveAsDng"})).is_err(), "Save as DNG picks a format the app does not write");
    assert_eq!(harness.fields()["saveImages"]["options"]["format"], "jpeg", "the draft is left as it was");
}

/// How often `events` ask the app for the folder of Save in New Location.
fn folder_asks(events: &[RawDevelopEvent]) -> usize {
    events.iter().filter(|event| matches!(event, RawDevelopEvent::ChooseSaveFolder)).count()
}

/// The options the open Save Options window shows.
fn shown_options(harness: &Harness) -> serde_json::Value {
    harness.fields()["saveImages"]["options"].clone()
}

/// Opens the Destination list with the pointer and clicks its row `row`.
fn pick_destination(harness: &mut Harness, row: &str) {
    harness.click(Role::COMBO_BOX, "Destination");
    harness.click(Role::LIST_BOX_OPTION, row);
}

/// Gives the Destination list the keyboard focus through its access node's focus action; the list.
fn focus_destination(harness: &mut Harness) -> craft_ui::testing::Target {
    let list = harness.named(Role::COMBO_BOX, "Destination").expect("the Destination list");
    harness.fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &list).idle(1);
    assert_eq!(harness.fixture.tree().focused_key(), list.node, "the Destination list took the focus");
    list
}

/// A key pressed on the control with the keyboard focus.
fn press(harness: &mut Harness, key: Key) {
    harness.fixture.key(key, Modifiers::NONE).idle(4);
}

#[trial]
fn picking_save_in_new_location_asks_for_the_folder_and_the_answer_makes_it_the_destination() {
    let mut harness = Harness::new(open());
    harness.set("saveImages", json!(true)).expect("the window opens");
    harness.events();
    pick_destination(&mut harness, "Save in New Location");
    assert_eq!(folder_asks(&harness.events()), 1, "the pick asks the app for the folder, once");
    harness.with(|hosted| hosted.workspace_mut().set_save_folder("Exports"));
    harness.fixture.idle(2);
    let options = shown_options(&harness);
    assert_eq!((&options["destination"], &options["folder"]), (&json!("newLocation"), &json!("Exports")), "the answer makes it the destination");
}

#[trial]
fn a_cancelled_folder_dialog_leaves_the_options_as_they_were_and_save_ready() {
    let mut harness = Harness::new(open());
    harness.set("saveImages", json!(true)).expect("the window opens");
    let before = shown_options(&harness);
    harness.events();
    pick_destination(&mut harness, "Save in New Location");
    assert_eq!(folder_asks(&harness.events()), 1, "the pick asks for the folder");
    // The app's folder dialog is cancelled: the app answers nothing.
    assert_eq!(shown_options(&harness), before, "with no folder yet, the destination waits for the answer");
    harness.click(Role::BUTTON, "Save");
    let saved = saves(&harness.events());
    assert_eq!(saved.len(), 1, "so Save is not blocked");
    assert_eq!(serde_json::to_value(&saved[0].1).ok(), Some(before), "and saves with the options from before the pick");
}

#[trial]
fn with_a_folder_chosen_before_the_pick_changes_the_destination_at_once_and_keeps_that_folder() {
    let mut harness = Harness::new(open());
    harness.set("saveImages", json!(true)).expect("the window opens");
    harness.set("saveOptions", json!({"folder": "Exports"})).expect("the window takes the folder chosen before");
    harness.events();
    pick_destination(&mut harness, "Save in New Location");
    assert_eq!(folder_asks(&harness.events()), 1, "the pick asks for the folder");
    // Answered or cancelled, the folder chosen before is the destination meanwhile.
    let options = shown_options(&harness);
    assert_eq!((&options["destination"], &options["folder"]), (&json!("newLocation"), &json!("Exports")), "a cancelled dialog keeps that folder");
}

#[trial]
fn by_keyboard_a_finished_pick_asks_for_the_folder_not_a_row_the_keys_pass_nor_escape() {
    let mut harness = Harness::new(open());
    harness.set("saveImages", json!(true)).expect("the window opens");
    let before = shown_options(&harness)["destination"].clone();
    let list = focus_destination(&mut harness);
    harness.events();

    // Space opens the list and Down moves to Save in New Location, which is not picked yet.
    press(&mut harness, Key::Space);
    press(&mut harness, Key::ArrowDown);
    assert_eq!(folder_asks(&harness.events()), 0, "a row the keys only reach asks nothing");
    press(&mut harness, Key::Escape);
    assert_eq!(folder_asks(&harness.events()), 0, "nor does Escape");
    assert_eq!(shown_options(&harness)["destination"], before, "which closes the list and leaves the destination");

    press(&mut harness, Key::Space);
    press(&mut harness, Key::ArrowDown);
    press(&mut harness, Key::Enter);
    assert_eq!(folder_asks(&harness.events()), 1, "Enter picks the row, and the pick asks");
    assert_eq!(harness.fixture.tree().focused_key(), list.node, "the keyboard focus stays on the Destination list");
}

#[trial]
fn no_step_over_the_closed_destination_list_asks_for_the_folder() {
    use craft_behavior::GESTURE_GAP;
    use craft_ui::testing::pointer::{moved, wheel_lines};

    let mut harness = Harness::new(open());
    harness.set("saveImages", json!(true)).expect("the window opens");
    let chosen = json!({"destination": "newLocation", "folder": "Exports"});
    harness.set("saveOptions", chosen.clone()).expect("the window takes the destination");
    let list = focus_destination(&mut harness);
    harness.events();

    // The arrow keys: a step back leaves Save in New Location, as any row, and no step reaches it again.
    press(&mut harness, Key::ArrowUp);
    assert_eq!(shown_options(&harness)["destination"], "sameLocation", "the keys step the closed list");
    for key in [Key::ArrowDown, Key::End] {
        press(&mut harness, key);
    }
    assert_eq!(shown_options(&harness)["destination"], "sameLocation", "only the open list offers Save in New Location");

    // The wheel: one notch on from the last row holds there, and the list's pick ends on the row it had.
    harness.set("saveOptions", chosen).expect("the window takes the destination again");
    let mut notch = |lines: f32| {
        harness.fixture.frame(vec![moved(list.center())]).frame(vec![wheel_lines(lines)]);
        harness.fixture.advance(GESTURE_GAP * 2.0).idle(3);
        shown_options(&harness)["destination"].clone()
    };
    assert_eq!(notch(-1.0), "newLocation", "a step on holds on Save in New Location");
    assert_eq!(notch(1.0), "sameLocation", "and the wheel steps the closed list");
    assert_eq!(folder_asks(&harness.events()), 0, "no step, and no pick that changes nothing, asks for the folder");
}

#[trial]
fn automation_sets_save_in_new_location_without_asking_and_save_still_needs_the_folder() {
    let mut harness = Harness::new(open());
    harness.set("saveImages", json!(true)).expect("the window opens");
    harness.events();
    harness.set("saveOptions", json!({"destination": "newLocation"})).expect("the field sets the destination");
    assert_eq!(shown_options(&harness)["destination"], "newLocation");
    let refused = harness.set("saveImagesSave", json!(true));
    assert!(refused.as_ref().is_err_and(|reason| reason.contains("folder")), "Save without `folder` is refused for that: {refused:?}");
    harness.set("saveOptions", json!({"folder": "Exports"})).expect("the field sets the folder");
    harness.set("saveImagesSave", json!(true)).expect("with the folder, Save saves");
    let events = harness.events();
    assert_eq!(saves(&events).len(), 1);
    assert_eq!(folder_asks(&events), 0, "no field asked the app for a folder");
}
