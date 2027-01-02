//! RAW Develop's Save Images: the Save Options window, the one-click presets, the progress of a running save, and the
//! rules of the options (file names, Begin Numbering, Resize to Fit) the app's writer shares.

use craft_behavior::PixelSize;
use craft_imaging::save_images::{ExtensionCase, NameCase, NameInput, NamePart, SaveFit, SaveFormat, SaveImagesOptions, SavePreset};
use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopOpen, RawFilmItem, RawTarget, SaveProgress};
use craft_ui::runtime::access::Role;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::input::key_press;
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

/// Escape in the open Preset list puts back the format, the quality and the depth that the preset replaced, and keeps the
/// first number that the app set meanwhile.
#[trial]
fn a_number_that_the_app_sets_while_the_preset_list_is_open_stays() {
    let mut harness = Harness::new(open());
    harness.set("saveImages", json!(true)).expect("the window opens");
    harness.set("saveOptions", json!({"format": "tiff", "depth": "bits16", "quality": 4})).expect("the window takes the options");
    let options = |harness: &Harness| harness.fields()["saveImages"]["options"].clone();
    let mut start = options(&harness);
    assert_eq!(start["preset"], "custom");
    harness.click(Role::COMBO_BOX, "Preset");
    harness.fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(options(&harness)["preset"], "saveAsJpeg", "the arrow key applies the preset");
    harness.set("saveOptions", json!({"begin": 9})).expect("the window takes the first number");
    harness.fixture.key(Key::Escape, Modifiers::NONE).settle();
    start["begin"] = json!(9);
    assert_eq!(options(&harness), start);

    // The app lowers the quality and then sets the one of the preset again. That quality stays too.
    harness.click(Role::COMBO_BOX, "Preset");
    harness.fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    let of_preset = options(&harness)["quality"].clone();
    assert_ne!(of_preset, start["quality"], "the preset has a quality of its own");
    for quality in [json!(3), of_preset.clone()] {
        harness.set("saveOptions", json!({"quality": quality})).expect("the window takes the quality");
    }
    harness.fixture.key(Key::Escape, Modifiers::NONE).settle();
    start["quality"] = of_preset;
    assert_eq!(options(&harness), start, "the last quality of the app");
}

/// The options can hold a number outside the range of its field. A typed number is kept in the range, and an edit that is
/// canceled, or whose text is deleted as the field loses the focus, gives back the exact number from before it.
#[trial]
fn a_canceled_number_of_the_save_options_keeps_its_exact_value() {
    let percentage = |percent: f64| json!({"resize": true, "fit": "percentage", "percent": percent});
    for (name, field, options, start, typed, kept) in [
        ("Resolution", "resolution", json!({"resolution": 1200}), json!(1200), "300", json!(300)),
        ("Percent", "percent", percentage(0.5), json!(0.5), "70", json!(70.0)),
    ] {
        for ending in [vec![Key::Escape], vec![Key::Backspace, Key::Tab]] {
            let case = format!("{name}, ended with {ending:?}");
            let mut harness = Harness::new(open());
            harness.set("saveImages", json!(true)).expect("the window opens");
            harness.set("saveOptions", options.clone()).expect("the window takes the options");
            let now = |harness: &Harness| harness.fields()["saveImages"]["options"][field].clone();
            assert_eq!(now(&harness), start, "{case}: the options hold the number");
            let number = harness.named(Role::SPIN_BUTTON, name).expect("the number field");
            harness.fixture.access(AccessActionKind::Focus, &number).settle();
            harness.fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
            assert_eq!(now(&harness), kept, "{case}: the typed number applies");
            harness.fixture.key(Key::A, Modifiers::COMMAND);
            harness.fixture.frame(ending.iter().map(|&key| key_press(key, Modifiers::NONE)).collect()).settle();
            assert_eq!(now(&harness), start, "{case}");
        }
    }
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
