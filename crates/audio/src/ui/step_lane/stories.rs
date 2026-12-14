//! Stories of `StepLane`: 4/4, 3/4 of twelve steps, 6/8, a secondary sweep erasing, bars and signed bars with empty
//! steps, an unlabelled lane in a labelled row, and a long row in a scroll area.

use super::{BeatGroups, StepCells, StepFace, StepLane, StepValue};
use craft_ui::contract::{Props as _, Scroll, Show as _, ShowContainer as _};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// A four-on-the-floor kick with an off-beat pickup.
const KICK: [bool; 16] = [true, false, false, false, true, false, false, false, true, false, false, false, true, false, true, false];

/// A waltz bar of twelve steps: the downbeat and the two beats after it.
const WALTZ: [bool; 12] = [true, false, false, false, true, false, false, false, true, false, true, false];

/// A 6/8 bar of twelve steps, two to the beat: the two dotted beats and a pickup.
const SIX_EIGHT: [bool; 12] = [true, false, false, false, false, false, true, false, false, false, true, false];

/// Velocities, some steps empty: an empty step has no bar.
const VELOCITY: [Option<f64>; 16] =
    [Some(1.0), None, Some(0.4), None, Some(0.8), None, Some(0.0), Some(0.6), Some(1.0), None, None, Some(0.3), Some(0.9), None, Some(0.5), None];

/// Pans from left to right, some steps empty: a centred pan has a bar only its cap shows.
const PAN: [Option<f64>; 16] = [
    Some(-1.0),
    None,
    Some(-0.5),
    None,
    Some(0.0),
    None,
    Some(0.5),
    Some(1.0),
    Some(0.25),
    None,
    None,
    Some(-0.25),
    Some(0.0),
    None,
    Some(0.75),
    None,
];

/// Shows `lane` over the steps the story keeps under `name`, and applies what it reports, as a host does.
fn hosted(ui: &mut Ui, data: &mut StoryData, name: &'static str, init: Vec<bool>, lane: impl FnOnce(StepLane<'_>) -> StepLane<'_>) -> StoryOutput {
    let mut steps = data.value(name, init).clone();
    let out = lane(StepLane::new("Kick, channel 1", StepCells::Toggles(&steps))).show(ui);
    if let Some(edit) = out.edit.as_ref().and_then(|edit| edit.value().or_else(|| edit.landed()).cloned()) {
        for (n, value) in edit.changed {
            if let (Some(step), StepValue::On(on)) = (steps.get_mut(n), value) {
                *step = on;
            }
        }
        *data.value(name, Vec::new()) = steps;
    }
    out.into()
}

/// Sixteen steps of 4/4, four to the beat: the beats alternate their shade within the bar.
#[story(StepLane<'static>, covers = [Default], drive = Drive::Never, title = "4/4")]
fn step_lane_four_four(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, "steps", KICK.to_vec(), |lane| lane.beats(BeatGroups::new(4, 16)))
}

/// A bar of 3/4 is twelve steps: three beats, the middle one shaded.
#[story(StepLane<'static>, covers = [], drive = Drive::Never, title = "3/4, twelve steps")]
fn step_lane_three_four(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, "steps", WALTZ.to_vec(), |lane| lane.beats(BeatGroups::new(4, 12)))
}

/// A bar of 6/8 is twelve steps in six beats of two.
#[story(StepLane<'static>, covers = [], drive = Drive::Never, title = "6/8")]
fn step_lane_six_eight(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, "steps", SIX_EIGHT.to_vec(), |lane| lane.beats(BeatGroups::new(2, 12)))
}

/// A row of lit steps that a secondary sweep is switching off: the middle beats are already out, and a secondary drag
/// over the lane carries on erasing.
#[story(StepLane<'static>, covers = [], drive = Drive::Never, title = "Erase mid-sweep")]
fn step_lane_erase_mid_sweep(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut erased = vec![true; 16];
    for step in &mut erased[5..10] {
        *step = false;
    }
    hosted(ui, data, "steps", erased, |lane| lane.beats(BeatGroups::new(4, 16)))
}

/// Velocity bars from the bottom; the empty steps have no bar and a zero velocity shows its cap only.
#[story(StepLane<'static>, covers = [], drive = Drive::Never, title = "Bars with empty steps")]
fn step_lane_bars(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    StepLane::new("Velocity", StepCells::Values(&VELOCITY)).face(StepFace::Bars).show(ui).into()
}

/// Pan bars from the centre line over -1 to 1; the empty steps have no bar.
#[story(StepLane<'static>, covers = [], drive = Drive::Never, title = "Signed bars with empty steps")]
fn step_lane_signed_bars(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    StepLane::new("Pan", StepCells::Values(&PAN)).face(StepFace::SignedBars).value_range(-1.0..=1.0).show(ui).into()
}

/// An unlabelled lane in a row labelled by its channel, as a rack row shows it: the row is the group that names the
/// channel, and the steps are named "Step 1" to "Step 16" within it.
#[story(StepLane<'static>, covers = [], drive = Drive::Never, title = "Unlabelled in a labelled row")]
fn step_lane_in_a_labelled_row(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut steps = data.value("steps", KICK.to_vec()).clone();
    Row::new()
        .label("Kick, channel 1")
        .show(ui, |ui, _| {
            let out = StepLane::new("", StepCells::Toggles(&steps)).show(ui);
            if let Some(edit) = out.edit.as_ref().and_then(|edit| edit.value().or_else(|| edit.landed()).cloned()) {
                for (n, value) in edit.changed {
                    if let (Some(step), StepValue::On(on)) = (steps.get_mut(n), value) {
                        *step = on;
                    }
                }
                *data.value("steps", Vec::new()) = steps.clone();
            }
        })
        .into()
}

/// Four bars of 4/4 in the framework's horizontal scroll area: the lane builds no scroll of its own, and paints only the
/// steps in view.

#[story(StepLane<'static>, covers = [], drive = Drive::Never, title = "Long row in a scroll area")]
fn step_lane_long_row(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let long: Vec<bool> = (0..64).map(|step| step % 4 == 0 || step == 50).collect();
    Stack::new()
        .fill_width()
        .scroll(Scroll::horizontal())
        .show(ui, |ui, _| {
            let _ = hosted(ui, data, "steps", long.clone(), |lane| lane.beats(BeatGroups::new(4, 16)));
        })
        .into()
}
