//! Stories of the chord recorder.

use super::ChordRecorder;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(ChordRecorder, covers = [Default], drive = Drive::Never)]
fn chord_recorder(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ChordRecorder::new("Shortcut", false, "Cmd+K").id_salt("recorder").show(ui).response.into()
}

#[story(ChordRecorder, covers = [Default], drive = Drive::Never)]
fn chord_recorder_recording(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ChordRecorder::new("Shortcut", true, "press keys").id_salt("recording").show(ui).response.into()
}

/// Recording clicks: every button press in the window comes to the field; a plain primary click stays the control's.
#[story(ChordRecorder, covers = [Default], drive = Drive::Never)]
fn chord_recorder_recording_clicks(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ChordRecorder::new("Mouse shortcut", true, "Press a button…").clicks(false).id_salt("clickRecording").show(ui).response.into()
}
