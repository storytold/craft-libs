//! Stories of `ClipLauncher`: stopped with a hole, queued, playing with rings, and a gate clip held.

use super::{ClipLauncher, LauncherEvent, LauncherScene, LauncherSlot, LauncherTrack, SlotState};
use craft_theme::Srgba;
use craft_ui::contract::Show as _;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

const ORANGE: Srgba = Srgba::rgb(0.97, 0.55, 0.20);
const TEAL: Srgba = Srgba::rgb(0.10, 0.62, 0.58);
const VIOLET: Srgba = Srgba::rgb(0.56, 0.36, 0.80);

/// Two scenes, at bars 1 and 9.
fn scenes() -> [LauncherScene; 2] {
    [
        LauncherScene { name: "Bar 1".into(), hint: "Scene 1: launch the clips that start at bar 1, on every track, together".into() },
        LauncherScene { name: "Bar 9".into(), hint: "Scene 2: launch the clips that start at bar 9, on every track, together".into() },
    ]
}

/// A clip keyed `key`, named `name`, in `color`, doing `state`.
fn clip(key: u8, name: &'static str, mode: &'static str, color: Srgba, state: SlotState) -> LauncherSlot<u8> {
    let state_word = match state {
        SlotState::Queued => "queued",
        SlotState::Playing { .. } => "playing",
        SlotState::Stopping { .. } => "playing, stopping at the next line",
        _ => "stopped",
    };
    LauncherSlot {
        key,
        name: name.into(),
        mode: mode.into(),
        color,
        muted: false,
        state,
        state_word: state_word.into(),
        hint: "Press to launch it at the next line; right-click for its launch mode".into(),
    }
}

/// A track numbered `id` named `name` over `slots`.
fn track<'a>(id: usize, name: &'static str, playing: bool, slots: &'a [Option<LauncherSlot<u8>>]) -> LauncherTrack<'a, u8> {
    LauncherTrack { id, name: name.into(), playing, stop_hint: "Stop the track at the next line".into(), slots }
}

/// Production's rig: drums hold two clips, the bass one clip and a hole where the second scene has none.
#[story(ClipLauncher<'static, u8>, covers = [Default], drive = Drive::Never, title = "Stopped, with a hole")]
fn clip_launcher_stopped(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let scenes = scenes();
    let drums = [Some(clip(0, "Beat A", "Loop", ORANGE, SlotState::Stopped)), Some(clip(1, "Beat B", "Loop", ORANGE, SlotState::Stopped))];
    let bass = [Some(clip(2, "Bass line", "Once", TEAL, SlotState::Stopped)), None];
    let tracks = [track(0, "Drums", false, &drums), track(2, "Bass", false, &bass)];
    ClipLauncher::new("Clips", &scenes, &tracks).show(ui).into()
}

/// A clip queued for the next line: its edge blinks, steady where motion is reduced. The muted bass is dimmed.
#[story(ClipLauncher<'static, u8>, covers = [], drive = Drive::Never, title = "Queued")]
fn clip_launcher_queued(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let scenes = scenes();
    let drums = [Some(clip(0, "Beat A", "Loop", ORANGE, SlotState::Queued)), Some(clip(1, "Beat B", "Loop", ORANGE, SlotState::Stopped))];
    let mut muted = clip(2, "Bass line", "Once", TEAL, SlotState::Stopped);
    muted.muted = true;
    let bass = [Some(muted), None];
    let tracks = [track(0, "Drums", false, &drums), track(2, "Bass", false, &bass)];
    ClipLauncher::new("Clips", &scenes, &tracks).show(ui).into()
}

/// Two clips playing, their rings filled part of the way, one of them stopping at the next line; their tracks' lamps lit.
#[story(ClipLauncher<'static, u8>, covers = [], drive = Drive::Never, title = "Playing, with rings")]
fn clip_launcher_playing(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let scenes = scenes();
    let drums =
        [Some(clip(0, "Beat A", "Loop", ORANGE, SlotState::Playing { along: 0.35 })), Some(clip(1, "Beat B", "Loop", ORANGE, SlotState::Stopped))];
    let bass = [Some(clip(2, "Bass line", "Once", TEAL, SlotState::Stopping { along: 0.8 })), None];
    let tracks = [track(0, "Drums", true, &drums), track(2, "Bass", true, &bass)];
    ClipLauncher::new("Clips", &scenes, &tracks).show(ui).into()
}

/// A gate clip that plays while it is held: the host plays it from the slot's press to its release, as an app does.
#[story(ClipLauncher<'static, u8>, covers = [], title = "Gate held")]
fn clip_launcher_gate_held(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let held = data.note("held", true);
    let scenes = scenes();
    let gate_state = if *held { SlotState::Playing { along: 0.5 } } else { SlotState::Stopped };
    let drums = [Some(clip(0, "Beat A", "Loop", ORANGE, SlotState::Stopped)), Some(clip(1, "Stab", "Gate", VIOLET, gate_state))];
    let bass = [Some(clip(2, "Bass line", "Once", TEAL, SlotState::Stopped)), None];
    let tracks = [track(0, "Drums", *held, &drums), track(2, "Bass", false, &bass)];
    let out = ClipLauncher::new("Clips", &scenes, &tracks).show(ui);
    for event in &out.events {
        match event {
            LauncherEvent::Press(1) => *held = true,
            LauncherEvent::Release(1) => *held = false,
            _ => {}
        }
    }
    out.into()
}
