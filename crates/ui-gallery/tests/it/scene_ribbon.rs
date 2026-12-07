//! Scene C, the ribbon document: its main parts show, the document tabs switch between the page, the sheet and the
//! deck, and an idle frame runs no memoized view.

use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_ui::testing::{Fixture, MemoRun, app_fixture, last_frame_memo_runs, pointer, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;

/// The theme workspace showing scene C.
fn shown() -> Fixture {
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut saved = store.get().clone();
    saved.workspace = "theme".to_owned();
    saved.preview = "ribbon".to_owned();
    store.set(saved);
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report), craft_theme_store::SuiteClient::memory())));
    let mut fixture = app_fixture(gallery);
    fixture.room(Vec2::new(1600.0, 1000.0)).settle().idle(3);
    fixture
}

fn present(fixture: &Fixture, label: &str) -> bool {
    fixture.by_label(label).is_some()
}

/// The ribbon, the document tabs and the status bar show; each document tab shows its own work area.
#[trial]
fn the_ribbon_scene_shows_its_parts_and_each_document() {
    let mut fixture = shown();
    for label in ["Home", "Insert", "Report.docx", "Budget.xlsx", "Pitch.pptx", "Paste", "Share"] {
        assert!(present(&fixture, label), "{label} is shown");
    }
    assert!(present(&fixture, "Page"), "the page of the Word document");
    let tab = fixture.by_label("Budget.xlsx").expect("sheet tab");
    fixture.click(&tab).settle();
    assert!(present(&fixture, "Formula") && present(&fixture, "Sheet1"), "the formula bar and sheet tabs");
    let tab = fixture.by_label("Pitch.pptx").expect("deck tab");
    fixture.click(&tab).settle();
    assert!(present(&fixture, "Slide 2"), "the slide strip");
}

/// An idle frame runs no memoized view.
#[trial]
fn an_idle_frame_of_the_ribbon_scene_runs_no_memo_view() {
    let mut fixture = shown();
    for _ in 0..64 {
        fixture.idle(1);
        if last_frame_memo_runs(fixture.ctx()).iter().all(|(_, _, run)| *run != MemoRun::Ran) && !fixture.repaint_requested() {
            break;
        }
    }
    fixture.idle(3);
    let ran: Vec<_> = last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, _, _)| name).collect();
    assert!(ran.is_empty(), "an idle frame ran {ran:?}");
}

/// The memoized views the last frame ran.
fn ran(fixture: &Fixture) -> Vec<&'static str> {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, _, _)| name).collect()
}

/// Picking a slide reruns the work area that shows it and neither the ribbon nor the task pane.
#[trial]
fn picking_a_slide_reruns_only_the_work_area() {
    let mut fixture = shown();
    let tab = fixture.by_label("Pitch.pptx").expect("deck tab");
    fixture.click(&tab).settle().idle(3);
    let slide = fixture.by_label("Slide 3").expect("the slide strip").rect.center();
    let mut names = Vec::new();
    for events in [vec![pointer::moved(slide)], vec![pointer::press(slide)], vec![pointer::release(slide)]] {
        fixture.frame(events);
        names.extend(ran(&fixture));
    }
    for _ in 0..3 {
        fixture.idle(1);
        names.extend(ran(&fixture));
    }
    let has = |part: &str| names.iter().any(|name| name.contains(part));
    assert!(has("work_view"), "the work area reran: {names:?}");
    assert!(!has("tabs_view") && !has("pane_view"), "only the work area reran: {names:?}");
}
