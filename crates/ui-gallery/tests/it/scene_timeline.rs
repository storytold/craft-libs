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

/// The scene, settled, then two idle frames.
fn scene() -> Fixture {
    let mut fixture = Fixture::new(timeline::show);
    fixture.room(vec2(1280.0, 800.0)).settle().idle(2);
    fixture
}

/// The program viewer is an image named by its status line. The scene is quiet by the second idle frame after it
/// settled: that frame runs no view and asks for no repaint.
#[trial]
fn the_scene_shows_its_panels_and_is_quiet_two_idle_frames_after_it_settled() {
    let fixture = scene();
    for label in ["Timeline", "Sequence 01 \u{b7} 00:00:05:00", "Program transport", "Opacity", "Master Left", "Fader A1", "V1", "A1"] {
        assert!(fixture.by_label(label).is_some(), "the scene shows {label}");
    }
    assert!(ran(&fixture).is_empty(), "the second idle frame runs no view: {:?}", ran_names(&fixture));
    assert!(!fixture.repaint_requested(), "and asks for no repaint");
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
