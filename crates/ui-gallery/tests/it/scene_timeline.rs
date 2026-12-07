//! Scene B (full-frame panels with a timeline): the panels, the timeline's tracks, the transport, the keyframe lane and
//! the meters are shown, and a settled scene runs no memoized view.

use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, trial};
use craft_ui_gallery::mock_apps::timeline;
use egui::vec2;

#[trial]
fn the_scene_shows_its_panels_and_an_idle_frame_runs_nothing() {
    let mut fixture = Fixture::new(timeline::show);
    fixture.room(vec2(1280.0, 800.0)).settle();
    for label in ["Timeline", "Program frame", "Program transport", "Opacity", "Master Left", "Fader A1", "V1", "A1"] {
        assert!(fixture.by_label(label).is_some(), "the scene shows {label}");
    }
    fixture.idle(3);
    let ran: Vec<_> = last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).collect();
    assert!(ran.is_empty(), "an idle frame runs no view: {ran:?}");
}
