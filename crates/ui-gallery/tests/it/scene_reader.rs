//! Scene F, the reader: its main parts show, and an idle frame runs no memoized view.
#![cfg(all(feature = "pages", feature = "review", feature = "text"))]

use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, MemoRun, app_fixture, last_frame_memo_runs, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;

/// The gallery in the theme workspace showing the reader scene.
fn shown() -> Fixture {
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut saved = store.get().clone();
    saved.workspace = "theme".to_owned();
    saved.preview = "reader".to_owned();
    store.set(saved);
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report), craft_theme_store::SuiteClient::memory())));
    let mut fixture = app_fixture(gallery);
    fixture.room(Vec2::new(1600.0, 1000.0)).settle().idle(3);
    fixture
}

/// The reader shows its toolbar, find bar, form field and comments, and an idle frame runs no memoized view.
#[trial]
fn the_reader_shows_its_parts_and_an_idle_frame_runs_nothing() {
    let mut fixture = shown();
    let buttons: Vec<String> =
        fixture.by_role(Role::BUTTON).into_iter().filter_map(|button| fixture.tree().name_of(button.node).map(str::to_owned)).collect();
    for name in ["All tools", "Share"] {
        assert!(buttons.iter().any(|button| button == name), "the toolbar has {name}: {buttons:?}");
    }
    for label in ["Name", "Agree", "Comments"] {
        assert!(fixture.by_label(label).is_some(), "the scene shows {label}");
    }
    for _ in 0..64 {
        fixture.idle(1);
        let ran = last_frame_memo_runs(fixture.ctx()).into_iter().any(|(_, _, run)| run == MemoRun::Ran);
        if !ran && !fixture.repaint_requested() {
            break;
        }
    }
    fixture.idle(3);
    let ran: Vec<_> =
        last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, _, _)| name.to_owned()).collect();
    assert!(ran.is_empty(), "an idle frame ran {ran:?}");
}
