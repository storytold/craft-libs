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

/// The names of the memoized views that ran in the last frame.
fn ran_names(fixture: &Fixture) -> Vec<&'static str> {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, ..)| name).collect()
}

fn scene() -> Fixture {
    let mut fixture = Fixture::new(timeline::show);
    fixture.room(vec2(1280.0, 800.0)).settle();
    quiet(&mut fixture);
    fixture
}

/// Idles until a frame runs no view: the views take a few frames to reach their sizes and settle a selection's fade.
fn quiet(fixture: &mut Fixture) {
    for _ in 0..64 {
        fixture.idle(1);
        if ran(fixture).is_empty() && !fixture.repaint_requested() {
            break;
        }
    }
}

/// The program viewer is an image named by its status line.
#[trial]
fn the_scene_shows_its_panels_and_an_idle_frame_runs_nothing() {
    let mut fixture = scene();
    for label in ["Timeline", "Sequence 01 \u{b7} 00:00:05:00", "Program transport", "Opacity", "Master Left", "Fader A1", "V1", "A1"] {
        assert!(fixture.by_label(label).is_some(), "the scene shows {label}");
    }
    fixture.idle(3);
    assert!(ran(&fixture).is_empty(), "an idle frame runs no view: {:?}", ran_names(&fixture));
}

/// Picking a media tile reruns the project panel alone.
#[trial]
fn picking_a_media_tile_reruns_only_the_project_panel() {
    let mut fixture = scene();
    let tile = fixture.by_label("A002_broll.mov, 00:14").expect("a media tile");
    fixture.click(&tile);
    assert_eq!(ran(&fixture).len(), 1, "one panel reads the media selection: {:?}", ran_names(&fixture));
}

/// Picking a clip reruns the timeline panel alone.
#[trial]
fn picking_a_clip_reruns_only_the_timeline_panel() {
    let mut fixture = scene();
    let clip = fixture.by_label("Title card").expect("a clip");
    fixture.click(&clip);
    assert_eq!(ran(&fixture).len(), 1, "one panel reads the clip selection: {:?}", ran_names(&fixture));
}
