//! Stories of `TrackStack`: no tracks, one track and many; the host's header buttons with the source patch; a name
//! with its detail line; the labelled and the name-above layouts; the cell cursor.

use super::{HeaderColumns, TrackRow, TrackSizes, TrackStack, Tracks};
use crate::grid::TimeDivisions;
use crate::model::{ActionId, SourcePatch, TrackAction, TrackId, TrackInfo, TrackKind};
use crate::rates::FrameRate;
use crate::time::{Tick, TimeView};
use crate::timecode::TimeFormat;
use crate::ui::view::stories::FixedMeter;
use crate::ui::view::{TimeKeys, TimelineView};
use craft_ui::contract::CollectionEvent;
use craft_ui::contract::{Bind, ShowCollection as _, ShowContainer as _};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;
use std::sync::Arc;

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
    let header = HeaderColumns::measure(ui, tracks, None, 0.0);
    stack_with(ui, tracks, &header, |stack| stack)
}

/// The stack of `tracks` under `header`, with the props `options` sets.
fn stack_with<'a>(
    ui: &mut Ui,
    tracks: &[TrackInfo<'_>],
    header: &HeaderColumns,
    options: impl FnOnce(TrackStack<'a>) -> TrackStack<'a>,
) -> StoryOutput {
    let words = Env::of(ui).words::<crate::ui::view::TimelineWords>();
    let source = Tracks::new(tracks);
    let none: [crate::model::ClipInfo<'_>; 0] = [];
    let stack = options(TrackStack::new("Tracks", &header.for_tracks(tracks), &words).tracks(tracks));
    let out = stack.show_items(ui, &source, &mut |key, icx| {
        let at = tracks.iter().position(|t| t.id == *key).unwrap_or(0);
        let lane = crate::ui::clips::ClipLane::new(&none);
        TrackRow::new(&tracks[at], icx.cells().to_vec(), lane, false, false)
    });
    // The strip, the header and the host buttons act through the row's event: an activation of any counts as a click.
    let acted = out
        .events
        .iter()
        .any(|event| matches!(event, CollectionEvent::Item(_, row) if row.label_menu.is_some() || row.height.is_some() || row.action.is_some() || row.name_activated));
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

/// The name-above layout (`HeaderLayout::NameAbove`): a track two lines tall shows its name on the first line and its
/// lock (only while locked), its host buttons and Mute on the second; a shorter track keeps its name and Mute alone,
/// and a muted one dims its name. A double click on a name asks for a rename.
#[story(TrackStack<'static>, covers = [], drive = Drive::Never, title = "Name above, tall and compact")]
fn track_stack_name_above(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let sizes = TrackSizes::of(&Env::of(ui).tokens);
    let actions = [
        TrackAction::new(RECORD, "circle_filled", "Record").menu(&RECORD_MENU),
        TrackAction::new(KEYS, "keyframe_linear", "Show keyframes").on(false),
    ];
    let musical = |id: u64, name: &'static str, height: f32, locked: bool, muted: bool| TrackInfo {
        kind: TrackKind::Audio,
        height: Some(height),
        locked: Some(locked),
        targeted: None,
        sync_lock: None,
        enabled: None,
        muted: Some(muted),
        actions: &actions,
        ..track(id, name)
    };
    let tall = 2.0 * sizes.least;
    let tracks = [
        musical(1, "Bass", tall, false, false),
        musical(2, "Drums", tall, true, false),
        musical(3, "Keys", sizes.least, false, false),
        musical(4, "Pads", sizes.least, false, true),
    ];
    craft_ui::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::HeaderLayout::NameAbove);
        },
        |ui| stack(ui, &tracks),
    )
}

/// The members of the groups story's open and folded groups.
const OPEN_GROUP: [TrackId; 2] = [TrackId(2), TrackId(3)];
const FOLDED_GROUP: [TrackId; 2] = [TrackId(4), TrackId(5)];

/// Track groups (`TrackGroup`): an open group, its header row (fold disclosure, name, mute) in the group's colour
/// before its two tracks, and a folded group whose tracks have no row, its header row's lane showing where their clips
/// lie. A press on a disclosure folds or opens its group.
#[story(TrackStack<'static>, covers = [], drive = Drive::Never, title = "Track groups")]
fn track_stack_groups(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let folded = data.value("groupsFolded", [false, true]);
    let tracks: Vec<TrackInfo<'_>> = ["Lead", "Kick", "Snare", "Pad", "Strings", "Bass"]
        .into_iter()
        .enumerate()
        .map(|(at, name)| TrackInfo {
            kind: TrackKind::Audio,
            targeted: None,
            sync_lock: None,
            locked: None,
            muted: Some(false),
            ..track(at as u64 + 1, name)
        })
        .collect();
    let spans = [
        crate::time::TimeRange::new(Tick::ZERO, Tick::from_seconds_f64(4.0)),
        crate::time::TimeRange::new(Tick::from_seconds_f64(6.0), Tick::from_seconds_f64(3.0)),
    ];
    let groups = [
        super::TrackGroup::new(TrackId(100), "Drums", &OPEN_GROUP).custom([214, 96, 64]).muted(false).folded(folded[0]),
        super::TrackGroup::new(TrackId(101), "Keys", &FOLDED_GROUP).custom([96, 140, 214]).muted(true).folded(folded[1]).overview(&spans),
    ];
    let header = HeaderColumns::measure(ui, &tracks, None, 0.0);
    let words = Env::of(ui).words::<crate::ui::view::TimelineWords>();
    let source = Tracks::new(&tracks).groups(&groups);
    let none: [crate::model::ClipInfo<'_>; 0] = [];
    let mut view = TimeView::new(Tick::ZERO, CURSOR_POINTS_PER_SECOND);
    let shown =
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_29_97), Tick::from_seconds_f64(CURSOR_END_SECONDS))
            .header_extent(header.extent())
            .show(ui, |ui, _| {
                TrackStack::new("Tracks", &header, &words).tracks(&tracks).groups(&groups).show_items(ui, &source, &mut |key, icx| {
                    if let Some(group) = super::TrackGroup::find(&groups, *key) {
                        return TrackRow::group(group, icx.cells().to_vec());
                    }
                    let at = tracks.iter().position(|t| t.id == *key).unwrap_or(0);
                    TrackRow::new(&tracks[at], icx.cells().to_vec(), crate::ui::clips::ClipLane::new(&none), false, false)
                })
            });
    let Some(out) = shown.inner else { return shown.output.into() };
    let mut fold = None;
    for event in &out.events {
        if let CollectionEvent::Item(key, row) = event
            && row.group == Some(super::GroupAction::Fold)
        {
            fold = groups.iter().position(|group| group.key() == *key);
        }
    }
    if let Some(at) = fold {
        folded[at] = !folded[at];
    }
    let mut facts = StoryOutput::from(out);
    facts.clicked |= fold.is_some();
    facts
}

/// The view's zoom for the cursor story: a beat of the stories' meter is a cell wide enough to ring.
const CURSOR_POINTS_PER_SECOND: f64 = 96.0;
/// The cursor story's sequence end, in seconds.
const CURSOR_END_SECONDS: f64 = 30.0;

/// The cell cursor (`TrackStack::cursor`) in a `TimelineView` over the stories' fixed meter under `TimeKeys::Cells`:
/// it rings the second beat of the second track, and with the stack focused the arrows step it a beat, a bar with the
/// word step, or a row.
#[story(TrackStack<'static>, covers = [], drive = Drive::Never, title = "Cell cursor")]
fn track_stack_cell_cursor(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let meter = FixedMeter::story();
    let start = (meter.cell_at(Tick::ZERO).end(), TrackId(2));
    let state = data.value("cellCursor", (TimeView::new(Tick::ZERO, CURSOR_POINTS_PER_SECOND), start));
    let (view, cursor) = (&mut state.0, &mut state.1);
    let tracks: Vec<TrackInfo<'_>> = ["Bass", "Drums", "Keys"]
        .into_iter()
        .enumerate()
        .map(|(at, name)| TrackInfo { kind: TrackKind::Audio, ..track(at as u64 + 1, name) })
        .collect();
    let header = HeaderColumns::measure(ui, &tracks, None, 0.0);
    let divisions: Arc<dyn TimeDivisions> = Arc::new(meter);
    let format = TimeFormat::timecode(FrameRate::FPS_29_97);
    let shown = TimelineView::new("Time", Bind::bound(view), format, Tick::from_seconds_f64(CURSOR_END_SECONDS))
        .header_extent(header.extent())
        .divisions(divisions)
        .time_keys(TimeKeys::Cells)
        .show(ui, |ui, _| stack_with(ui, &tracks, &header, |stack| stack.cursor(Bind::bound(&mut *cursor))));
    match shown.inner {
        Some(out) => out,
        None => shown.output.into(),
    }
}
