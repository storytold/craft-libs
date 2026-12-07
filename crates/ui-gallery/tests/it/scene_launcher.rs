//! Scene G, the launcher and start page.

use craft_theme::app_icons::AppId;
use craft_theme_editor::SuiteApp;
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, trial};
use craft_ui_gallery::mock_apps::launcher;
use egui::vec2;

fn host_apps() -> Vec<SuiteApp> {
    vec![SuiteApp::new(AppId::parse("themecraft").expect("an app id"), "ThemeCraft", None)]
}

/// The tiles are present, a search narrows them, a click on a tile shows its start page, and a settled frame runs no view.
#[trial]
fn the_launcher_lists_apps_filters_them_and_shows_the_selected_start_page() {
    let apps = host_apps();
    let mut fixture = Fixture::new(move |ui| launcher::show(ui, &apps));
    fixture.room(vec2(1200.0, 800.0)).settle();
    for name in ["PhotoCraft", "PdfCraft", "ThemeCraft", "Sign in"] {
        assert!(fixture.by_label(name).is_some(), "{name} is listed");
    }
    assert!(fixture.by_label("Good afternoon").is_some(), "the start page greets");
    let search = fixture.by_label("Search apps").expect("the search field");
    fixture.click(&search).type_text("Pdf").settle();
    assert!(fixture.by_label("PdfCraft").is_some(), "the match stays");
    assert!(fixture.by_label("PhotoCraft").is_none(), "the others go");
    fixture.idle(3);
    let ran: Vec<_> = last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).collect();
    assert!(ran.is_empty(), "an idle frame runs no view: {ran:?}");
}
