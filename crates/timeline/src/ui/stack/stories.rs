//! Stories of `TrackStack`: no tracks, one track and many; the host's header buttons with the source patch; a name
//! with its detail line.

use super::{HeaderColumns, TrackRow, TrackSizes, TrackStack, Tracks};
use crate::model::{ActionId, SourcePatch, TrackAction, TrackId, TrackInfo, TrackKind};
use craft_ui::contract::CollectionEvent;
use craft_ui::contract::ShowCollection as _;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// A record button, as an app's voice-over button: its secondary click opens its one-entry menu.
const RECORD: ActionId = ActionId::new("record");
/// The record button's menu entry.
const RECORD_SETTINGS: ActionId = ActionId::new("record.settings");
/// A toggle button, as an app's keyframe lane switch.
const KEYS: ActionId = ActionId::new("keyframes");
/// The record button's menu: built once, as an app keeps it in a `const`.
const RECORD_MENU: [(ActionId, &str); 1] = [(RECORD_SETTINGS, "Record Settings…")];

fn track(id: u64, name: &str) -> TrackInfo<'_> {
    TrackInfo {
        id: TrackId(id),
        kind: TrackKind::Video,
        name,
        height: None,
        depth: 0,
        label: None,
        locked: Some(false),
        targeted: Some(true),
        sync_lock: Some(false),
        enabled: Some(true),
        muted: None,
        solo: None,
        source_patch: None,
        actions: &[],
        detail: None,
        custom: None,
    }
}

fn stack(ui: &mut Ui, tracks: &[TrackInfo<'_>]) -> StoryOutput {
    let words = Env::of(ui).words::<crate::ui::view::TimelineWords>();
    let source = Tracks::new(tracks);
    let none: [crate::model::ClipInfo<'_>; 0] = [];
    let header = HeaderColumns::measure(ui, tracks, None, 0.0);
    let out = TrackStack::new("Tracks", &header.for_tracks(tracks), &words).tracks(tracks).show_items(ui, &source, &mut |key, icx| {
        let at = tracks.iter().position(|t| t.id == *key).unwrap_or(0);
        let lane = crate::ui::clips::ClipLane::new(&none);
        TrackRow::new(&tracks[at], icx.cells().to_vec(), lane, false, false)
    });
    // The strip, the header and the host buttons act through the row's event: an activation of any counts as a click.
    let acted = out
        .events
        .iter()
        .any(|event| matches!(event, CollectionEvent::Item(_, row) if row.label_menu || row.height.is_some() || row.action.is_some()));
    let mut facts = StoryOutput::from(out);
    facts.clicked |= acted;
    facts
}

fn named(ui: &mut Ui, names: &[&str]) -> StoryOutput {
    let tracks: Vec<TrackInfo<'_>> = names.iter().enumerate().map(|(at, name)| track(at as u64 + 1, name)).collect();
    stack(ui, &tracks)
}

#[story(TrackStack<'static>, covers = [Empty], drive = Drive::Never)]
fn track_stack_empty(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    named(ui, &[])
}

#[story(TrackStack<'static>, covers = [One], drive = Drive::Never)]
fn track_stack_one(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    named(ui, &["V1"])
}

#[story(TrackStack<'static>, covers = [Default, Many], drive = Drive::Never)]
fn track_stack_many(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    named(ui, &["V3", "V2", "V1", "A1", "A2"])
}

/// Two audio tracks patched from the source (one on, one off) and a third without a patch; host buttons after the
/// switches: a toggle on two tracks and a button with a menu on one, so a track without an action leaves its cell
/// empty.
#[story(TrackStack<'static>, covers = [], drive = Drive::Never, title = "Header actions and source patch")]
fn track_stack_header_actions(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let first = [
        TrackAction::new(RECORD, "circle_filled", "Record").menu(&RECORD_MENU),
        TrackAction::new(KEYS, "keyframe_linear", "Show keyframes").on(true),
    ];
    let second = [TrackAction::new(KEYS, "keyframe_linear", "Show keyframes").on(false)];
    let audio = |id: u64, name: &'static str, muted: bool, solo: bool| TrackInfo {
        kind: TrackKind::Audio,
        muted: Some(muted),
        solo: Some(solo),
        ..track(id, name)
    };
    let tracks = [
        TrackInfo { source_patch: Some(SourcePatch::new("A1", true)), actions: &first, ..audio(1, "A1", false, false) },
        TrackInfo { source_patch: Some(SourcePatch::new("A2", false)), actions: &second, ..audio(2, "A2", true, false) },
        audio(3, "A3", false, true),
    ];
    stack(ui, &tracks)
}

/// A tall track whose name cell holds two lines shows its detail under the name; a short one beside it shows the name
/// alone.
#[story(TrackStack<'static>, covers = [], drive = Drive::Never, title = "Two-line name with detail")]
fn track_stack_detail(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let sizes = TrackSizes::of(&Env::of(ui).tokens);
    let tracks = [
        TrackInfo { height: Some(sizes.most), detail: Some("Camera A, 4K"), ..track(1, "V2") },
        TrackInfo { kind: TrackKind::Caption, height: Some(sizes.least), detail: Some("English subtitles"), ..track(2, "C1") },
    ];
    stack(ui, &tracks)
}

/// The labelled layout (`HeaderLayout::LabelTarget`): each track's name on its targeting switch, solid while targeted,
/// and the detail muted under the switches; a caption track without a targeting switch shows its name plain.
#[story(TrackStack<'static>, covers = [], drive = Drive::Never, title = "Labelled targets")]
fn track_stack_labelled_targets(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let sizes = TrackSizes::of(&Env::of(ui).tokens);
    let tracks = [
        TrackInfo { height: Some(sizes.video), detail: Some("Video 1"), source_patch: Some(SourcePatch::new("V1", true)), ..track(1, "V1") },
        TrackInfo {
            kind: TrackKind::Audio,
            height: Some(sizes.audio),
            targeted: Some(false),
            muted: Some(false),
            solo: Some(true),
            detail: Some("Audio 1"),
            ..track(2, "A1")
        },
        TrackInfo { kind: TrackKind::Caption, targeted: None, sync_lock: None, ..track(3, "C1") },
    ];
    craft_ui::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::HeaderLayout::LabelTarget);
        },
        |ui| stack(ui, &tracks),
    )
}
