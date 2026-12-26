//! Scene F, the reader: its main parts show, and an idle frame runs no memoized view.
#![cfg(all(feature = "pages", feature = "review", feature = "text"))]

use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, pointer, trial};
use craft_ui_gallery::mock_apps::reader;
use egui::Vec2;

/// The reader alone in a document-sized room.
fn shown() -> Fixture {
    let mut fixture = Fixture::new(reader::show);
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

/// Picking a page thumbnail reruns the thumbnails and neither the comments nor the toolbar.
#[trial]
fn a_thumbnail_click_reruns_only_the_thumbnails() {
    let mut fixture = shown();
    let thumbnail = fixture.by_label("Page 4").expect("a thumbnail").rect.center();
    let mut names = Vec::new();
    for events in [vec![pointer::moved(thumbnail)], vec![pointer::press(thumbnail)], vec![pointer::release(thumbnail)]] {
        fixture.frame(events);
        names.extend(last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, _, _)| name));
    }
    for _ in 0..3 {
        fixture.idle(1);
        names.extend(last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, _, _)| name));
    }
    let has = |part: &str| names.iter().any(|name| name.contains(part));
    assert!(has("ThumbsProps"), "the thumbnails reran: {names:?}");
    assert!(!has("CommentsProps") && !has("ToolbarProps"), "the comments and the toolbar do not read the page selection: {names:?}");
}
