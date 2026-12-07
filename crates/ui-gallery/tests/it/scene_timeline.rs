//! Scene B (full-frame panels with a timeline): the panels, the timeline's tracks, the transport, the keyframe lane and
//! the meters are shown; a settled scene runs no memoized view, and a change reruns only the panels that read it.

use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, trial};
use craft_ui_gallery::mock_apps::timeline;
use egui::{Id, vec2};
use std::collections::HashSet;

/// The memoized views that ran in the last frame.
fn ran(fixture: &Fixture) -> HashSet<Id> {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(_, id, _)| id).collect()
}

fn scene() -> Fixture {
    let mut fixture = Fixture::new(timeline::show);
    fixture.room(vec2(1280.0, 800.0)).settle();
    fixture
}

#[trial]
fn the_scene_shows_its_panels_and_an_idle_frame_runs_nothing() {
    let mut fixture = scene();
    for label in ["Timeline", "Program frame", "Program transport", "Opacity", "Master Left", "Fader A1", "V1", "A1"] {
        assert!(fixture.by_label(label).is_some(), "the scene shows {label}");
    }
    fixture.idle(3);
    assert!(ran(&fixture).is_empty(), "an idle frame runs no view");
}

/// Picking a media tile reruns the project panel alone; picking a clip reruns the timeline alone.
#[trial]
fn a_selection_reruns_only_the_panels_that_read_it() {
    let mut fixture = scene();
    let tile = fixture.by_label("A002_broll.mov").expect("a media tile");
    fixture.click(&tile);
    let project = ran(&fixture);
    assert_eq!(project.len(), 1, "one panel reads the media selection");
    fixture.settle();
    let clip = fixture.by_label("Title card").expect("a clip");
    fixture.click(&clip);
    let timeline = ran(&fixture);
    assert_eq!(timeline.len(), 1, "one panel reads the clip selection");
    assert!(project.is_disjoint(&timeline), "the media and the clip selections rerun different panels");
}
