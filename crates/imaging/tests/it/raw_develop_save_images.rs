//! RAW Develop's Save Images: the Save Options window, the one-click presets, the progress of a running save, and the
//! rules of the options (file names, Begin Numbering, Resize to Fit) the app's writer shares.

use craft_behavior::PixelSize;
use craft_imaging::save_images::{ExtensionCase, NameCase, NameInput, NamePart, SaveFit, SaveFormat, SaveImagesOptions, SavePreset, TiffCompression};
use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopOpen, RawFilmItem, RawTarget, SaveProgress};
use craft_ui::runtime::access::Role;
use craft_ui::testing::trial;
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

/// The Save Options window over [`open`]'s raws with TIFF picked, in a room tall enough to show all of it. With
/// `reads` the app has said that its writer reads TIFF's own options. Each trial over it takes seconds in a debug
/// build: it runs the whole RAW Develop workspace with the window over it, and every pass lays both out.
fn tiff_window(reads: bool) -> Harness {
    let open = if reads { open().save_format_options(vec![SaveFormat::Tiff]) } else { open() };
    let mut harness = Harness::new(open);
    harness.fixture.room(egui::Vec2::new(1400.0, 3000.0));
    harness.set("saveImages", json!(true)).expect("the window opens");
    harness.set("saveOptions", json!({"format": "tiff"})).expect("the app writes TIFF");
    harness
}

/// Whether the window shows the TIFF rows, Compression and Save Transparency: both or neither.
fn shows_tiff_rows(harness: &Harness) -> bool {
    let rows = [harness.named(Role::COMBO_BOX, "Compression").is_some(), harness.named(Role::CHECK_BOX, "Save Transparency").is_some()];
    assert_eq!(rows[0], rows[1], "the two TIFF rows come together");
    rows[0]
}

#[trial]
fn a_tiff_compression_picked_in_the_window_is_what_the_save_reports() {
    let mut harness = tiff_window(true);
    let compression = |harness: &Harness| harness.fields()["saveImages"]["options"]["tiffCompression"].clone();
    let before = compression(&harness);
    harness.click(Role::COMBO_BOX, "Compression");
    harness.click(Role::LIST_BOX_OPTION, "LZW");
    assert_ne!(compression(&harness), before, "the pick changes the compression");
    assert_eq!(compression(&harness), "lzw", "to LZW, under the name a TIFF writer's parameter has for it");
    harness.events();
    harness.click(Role::BUTTON, "Save");
    let saved = saves(&harness.events());
    assert_eq!(saved.len(), 1, "the window's Save saves with a compression picked");
    assert_eq!((saved[0].1.format, saved[0].1.tiff_compression), (SaveFormat::Tiff, TiffCompression::Lzw));
}

#[trial]
fn escape_in_the_open_tiff_compression_list_gives_back_the_compression_it_opened_with() {
    let mut harness = tiff_window(true);
    let compression = |harness: &Harness| harness.fields()["saveImages"]["options"]["tiffCompression"].clone();
    let opened_with = compression(&harness);
    let list = harness.named(Role::COMBO_BOX, "Compression").expect("the Compression list");
    harness.fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &list).idle(2);
    harness.fixture.key(egui::Key::Space, egui::Modifiers::NONE).idle(4);
    assert!(!harness.fixture.by_role(Role::LIST_BOX_OPTION).is_empty(), "Space opens the list with the keyboard focus");
    harness.fixture.key(egui::Key::ArrowDown, egui::Modifiers::NONE).idle(4);
    harness.fixture.key(egui::Key::Escape, egui::Modifiers::NONE).idle(4);
    assert!(harness.fixture.by_role(Role::LIST_BOX_OPTION).is_empty(), "Escape closes the list");
    assert_eq!(compression(&harness), opened_with, "and the row the arrow key reached is not picked");
    assert_eq!(harness.fields()["saveImages"]["windowOpen"], true, "the window stays open");
}

#[trial]
fn the_tiff_rows_show_for_tiff_alone_and_save_transparency_is_greyed_and_says_why() {
    let mut harness = tiff_window(true);
    assert!(shows_tiff_rows(&harness), "TIFF shows its rows");
    let tree = harness.fixture.tree();
    let transparency = harness.named(Role::CHECK_BOX, "Save Transparency").expect("Save Transparency");
    assert!(tree.is_disabled_key(transparency.node), "no photo has empty areas yet, so the box can't be ticked");
    let why = tree.description_of(transparency.node).expect("a greyed box says why").to_owned();
    assert!(harness.shows(&why), "and the window shows the reason beside it");

    harness.set("saveOptions", json!({"format": "png"})).expect("the app writes PNG");
    assert!(!shows_tiff_rows(&harness), "another format shows none of them");
}

#[trial]
fn an_app_whose_writer_does_not_read_tiffs_options_is_offered_none_of_them() {
    let mut harness = tiff_window(false);
    assert!(!shows_tiff_rows(&harness), "the window shows TIFF as before");
    let before = harness.fields()["saveImages"]["options"].clone();
    assert!(harness.set("saveOptions", json!({"tiffCompression": "zip"})).is_err(), "a compression the writer would not apply is refused");
    assert_eq!(harness.fields()["saveImages"]["options"], before, "the draft is left as it was");
}

#[trial]
fn the_automation_picks_a_tiff_compression_where_the_apps_writer_reads_it() {
    let mut harness = tiff_window(true);
    harness.set("saveOptions", json!({"tiffCompression": "zip"})).expect("the request an app that does not read the options refuses");
    assert_eq!(harness.fields()["saveImages"]["options"]["tiffCompression"], "zip");
    harness.events();
    harness.set("saveImagesSave", json!(true)).expect("Save saves with it");
    let saved = saves(&harness.events());
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].1.tiff_compression, TiffCompression::Zip, "the save reports the compression");
}

#[trial]
fn a_tiff_compression_kept_from_a_writer_that_read_it_starts_again_for_one_that_does_not() {
    let mut harness = tiff_window(true);
    harness.set("saveOptions", json!({"tiffCompression": "lzw"})).expect("the window takes the compression");
    harness.set("saveImagesSave", json!(true)).expect("the save keeps its options for the next window");
    // The same settings, now read by an app whose writer does not read TIFF's options.
    harness.with(|hosted| *hosted.workspace_mut() = craft_imaging::ui::raw_develop::RawDevelopWorkspace::new(open()));
    harness.set("saveImages", json!(true)).expect("the window opens");
    assert_eq!(harness.fields()["saveImages"]["options"]["format"], "tiff", "the format of the last save is remembered");
    harness.events();
    harness.set("saveImagesSave", json!(true)).expect("the window can save: it holds no option that none of its rows could take back");
    let saved = saves(&harness.events());
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].1.problem(), None, "the save is one a writer that does not read the compression can be given");
}

#[trial]
fn options_with_a_tiff_compression_are_a_problem_for_a_writer_that_does_not_read_it() {
    let compressed = SaveImagesOptions { format: SaveFormat::Tiff, tiff_compression: TiffCompression::Zip, ..SaveImagesOptions::default() };
    assert!(compressed.problem().is_some(), "a writer that reads no format's own options is not given one");
    assert!(compressed.problem_for(&[SaveFormat::Png]).is_some(), "nor is one that reads another format's");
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
