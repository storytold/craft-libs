//! A clip's gain and fade handles, and the menu arrow in its name band, on a clip lane shown on its own.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, Mixed};
use craft_timeline::ui::{ClipHandleEdit, ClipLane, ClipMenu, ContextTarget, FadeSnap, TimelineLook, TimelineTool, TimelineView};
use craft_timeline::{ClipEdge, ClipHandles, ClipId, ClipInfo, FrameRate, SnapTargets, Tick, TimeFormat, TimeRange, TimeView, TrackId};
use craft_ui::contract::{Bind, CommandSet, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::commands::Commands as _;
use craft_ui::runtime::env::with_env;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, vec2};

const ROOM: egui::Vec2 = vec2(900.0, 160.0);
const POINTS_PER_SECOND: f64 = 80.0;

fn seconds(at: f64) -> Tick {
    Tick::from_seconds_f64(at)
}

fn clip(id: u64, name: &'static str, from: f64, to: f64) -> ClipInfo<'static> {
    ClipInfo {
        id: ClipId(id),
        track: TrackId(1),
        range: TimeRange::from_bounds(seconds(from), seconds(to)),
        name,
        enabled: true,
        ..Default::default()
    }
}

/// What the lane reported, in order.
#[derive(Default)]
struct Seen {
    handles: Vec<(ClipId, EditEvent<ClipHandleEdit>)>,
    /// The sum of the pans.
    pan: egui::Vec2,
    menus: Vec<(ContextTarget, Rect, Option<Pos2>)>,
    /// Every frame runs two passes: the second gets none of the frame's input.
    twice: bool,
    start: Tick,
}

/// `clips` on a lane keyed under `timeline` that works with `tool`, with a snap target at `snap`, and the name band's
/// menu arrow when `menu`.
fn lane(clips: Vec<ClipInfo<'static>>, snap: Option<Tick>, menu: bool, tool: TimelineTool) -> (Fixture, Rc<RefCell<Seen>>) {
    reaching_lane(clips, snap, menu, tool, (None, FadeSnap::Targets))
}

/// [`lane`] with the lane's gain reach and fade snapping set.
fn reaching_lane(
    clips: Vec<ClipInfo<'static>>,
    snap: Option<Tick>,
    menu: bool,
    tool: TimelineTool,
    (gain_reach, fade_snap): (Option<f32>, FadeSnap),
) -> (Fixture, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let captured = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        if captured.borrow().twice && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs twice");
        }
        let mut targets = SnapTargets::new();
        targets.extend(snap);
        let view = Bind::given(TimeView::new(captured.borrow().start, POINTS_PER_SECOND));
        let timeline = TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0));
        // The menu arrow lives in a name band, which a lane that fills the plain view, the room's whole height, has.
        let timeline = if menu { timeline.plain() } else { timeline.strip() };
        let shown = timeline.show(ui, |ui, _| {
            let lane = ClipLane::new(&clips).panel_key(Some("timeline")).snap(Some(&targets)).tool(tool).gain_reach(gain_reach).fade_snap(fade_snap);
            let lane = if menu { lane.clip_menu(ClipMenu::NameBand).sizing(Sizing::Fill) } else { lane };
            lane.show(ui)
        });
        if let Some(out) = shown.inner {
            let mut seen = captured.borrow_mut();
            seen.handles.extend(out.events.handle);
            seen.menus.extend(out.events.context);
            seen.pan += out.events.pan.unwrap_or_default();
        }
    });
    fixture.room(ROOM).settle();
    (fixture, seen)
}

/// The one node keyed `key`, when the tree has it.
fn keyed(fixture: &Fixture, key: &str) -> Option<Target> {
    let keyed = fixture.tree().find_key(key);
    match keyed.as_slice() {
        [] => None,
        [node] => fixture.target(*node),
        _ => panic!("{key} names one node, not {}", keyed.len()),
    }
}

/// The edit an event carries: the value a gesture began from, moved to or committed, or a one-step value.
fn edit_of(event: &EditEvent<ClipHandleEdit>) -> Option<&ClipHandleEdit> {
    match event {
        EditEvent::Begin { before: Mixed::Same(edit), .. } | EditEvent::Update { value: edit, .. } => Some(edit),
        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(after),
        _ => None,
    }
}

/// Assistive technology sets the gain and the fades: each request is one `Set`, a fade's far end is on a frame, and the
/// number a handle has is no edit. A request during a drag is dropped. A gain edited by its travel offers no value to set.
#[trial]
fn a_set_value_request_sets_the_gain_and_the_fades() {
    let faded = ClipInfo { handles: Some(ClipHandles::new(0.5, seconds(1.0), seconds(1.0))), ..clip(1, "Audio", 1.0, 5.0) };
    let (mut fixture, seen) = lane(vec![faded.clone()], None, false, TimelineTool::Selection);
    seen.borrow_mut().twice = true;
    let mut ask = |key: &str, value: f64| {
        let target = keyed(&fixture, key).expect("the handle is shown");
        fixture.access(AccessActionKind::SetValue(value), &target).settle();
        let events = std::mem::take(&mut seen.borrow_mut().handles);
        assert!(events.iter().all(|(_, event)| matches!(event, EditEvent::Set { .. })), "{key} {value}: {events:?}");
        events.iter().filter_map(|(_, event)| edit_of(event).cloned()).collect::<Vec<_>>()
    };
    assert_eq!(ask("timeline.clip.1.gain", 2.0), [ClipHandleEdit::Gain(1.0)]);
    assert!(ask("timeline.clip.1.gain", 0.5).is_empty());
    assert!(ask("timeline.clip.1.fadeIn", 1.0).is_empty());
    for (key, value, frames) in [("timeline.clip.1.fadeIn", 2.01, 48), ("timeline.clip.1.fadeOut", 0.51, 12), ("timeline.clip.1.fadeOut", 99.0, 96)] {
        let edits = ask(key, value);
        let [ClipHandleEdit::FadeLength { length, .. }] = edits[..] else { panic!("{key} {value}: {edits:?}") };
        assert_eq!(length, FrameRate::FPS_24.tick_of(frames), "{key} {value}");
    }

    // On a clip whose edges are off the frame grid, no fade and one over the whole clip are still in reach.
    let off = ClipInfo { handles: Some(ClipHandles::new(1.1, seconds(1.0), seconds(1.0))), ..clip(1, "Audio", 1.03, 5.03) };
    let (mut uneven, kept) = lane(vec![off], None, false, TimelineTool::Selection);
    for key in ["timeline.clip.1.gain", "timeline.clip.1.fadeIn"] {
        let target = keyed(&uneven, key).expect("the handle is shown");
        let shown = uneven.tree().numeric_of(target.node).and_then(|number| number.value).expect("the handle has a value");
        uneven.access(AccessActionKind::SetValue(shown), &target).settle();
        assert!(kept.borrow().handles.is_empty(), "{key}");
    }
    let fade_in = keyed(&uneven, "timeline.clip.1.fadeIn").expect("the fade-in handle is shown");
    for (asked, length) in [(0.0, 0.0), (99.0, 4.0)] {
        kept.borrow_mut().handles.clear();
        uneven.access(AccessActionKind::SetValue(asked), &fade_in).settle();
        let edits: Vec<_> = kept.borrow().handles.iter().filter_map(|(_, event)| edit_of(event).cloned()).collect();
        let [ClipHandleEdit::FadeLength { length: set, .. }] = edits[..] else { panic!("{asked}: {edits:?}") };
        assert_eq!(set, (seconds(1.03 + length) - seconds(1.03)), "{asked}");
    }

    let gain = keyed(&fixture, "timeline.clip.1.gain").expect("the gain handle is shown");
    fixture.drag_hold_at(gain.center(), vec2(0.0, 12.0));
    seen.borrow_mut().handles.clear();
    fixture.access(AccessActionKind::SetValue(0.0), &gain).settle();
    assert!(seen.borrow().handles.iter().all(|(_, event)| !matches!(event, EditEvent::Set { .. })), "{:?}", seen.borrow().handles);

    // A request in the frame that ends the drag does not take the place of its commit.
    let fade_in = keyed(&fixture, "timeline.clip.1.fadeIn").expect("the fade-in handle is shown");
    let release = pointer::release(gain.center() + vec2(0.0, 12.0));
    fixture.frame(vec![release, access_request_on(AccessActionKind::SetValue(2.0), &fade_in)]).settle();
    let events = std::mem::take(&mut seen.borrow_mut().handles);
    assert!(events.iter().any(|(_, event)| matches!(event, EditEvent::Commit { after: ClipHandleEdit::Gain(_), .. })), "{events:?}");

    seen.borrow_mut().start = seconds(6.0);
    fixture.access(AccessActionKind::SetValue(0.0), &gain).settle();
    assert!(keyed(&fixture, "timeline.clip.1.gain").is_none());
    assert!(seen.borrow().handles.is_empty(), "a clip outside the view takes no handle edits");

    let mut handles = ClipHandles::new(0.5, seconds(1.0), seconds(1.0));
    handles.gain_origin = Some(0.0);
    let (fixture, _) = lane(vec![ClipInfo { handles: Some(handles), ..faded }], None, false, TimelineTool::Selection);
    let settable = |key: &str| {
        let target = keyed(&fixture, key).expect("the handle is shown");
        fixture.tree().numeric_of(target.node).expect("the handle has a number").settable
    };
    assert!(!settable("timeline.clip.1.gain") && settable("timeline.clip.1.fadeIn"));
}

/// A plain drag of a fade handle reports the fade's length with its end snapped, and no bend; an Alt-drag reports a
/// bend within −1..1 and no length; a double click on the gain handle is one reset and nothing else. Every frame runs
/// two passes, so each gesture begins once and the reset comes once.
#[trial]
fn fade_length_and_bend_are_separate_edits_and_gain_resets_alone() {
    let faded = ClipInfo { handles: Some(ClipHandles::new(0.5, seconds(1.0), seconds(1.0))), ..clip(1, "Audio", 1.0, 5.0) };
    // A snap target half a second past the fade-in's end, which is at 2 s.
    let target = seconds(2.5);
    let (mut fixture, seen) = lane(vec![faded], Some(target), false, TimelineTool::Selection);
    seen.borrow_mut().twice = true;
    let take = |seen: &Rc<RefCell<Seen>>| std::mem::take(&mut seen.borrow_mut().handles);

    // 42 points at 80 a second: the fade's end lands 2 points past the target, within the snap reach.
    let fade_in = keyed(&fixture, "timeline.clip.1.fadeIn").expect("the fade-in handle is shown");
    fixture.drag_at(fade_in.center(), vec2(42.0, 0.0));
    let events = take(&seen);
    let committed: Vec<Tick> = events
        .iter()
        .filter_map(|(_, event)| match event {
            EditEvent::Commit { after: ClipHandleEdit::FadeLength { edge: ClipEdge::In, length, .. }, .. } => Some(*length),
            _ => None,
        })
        .collect();
    assert_eq!(committed, vec![target - seconds(1.0)], "the fade-in's end is on the snap target: {events:?}");
    assert!(
        !events.iter().any(|(_, event)| matches!(edit_of(event), Some(ClipHandleEdit::FadeBend { .. }))),
        "a plain drag leaves the bend: {events:?}"
    );
    assert_eq!(events.iter().filter(|(_, event)| matches!(event, EditEvent::Begin { .. })).count(), 1, "one gesture: {events:?}");

    let fade_out = keyed(&fixture, "timeline.clip.1.fadeOut").expect("the fade-out handle is shown");
    fixture.hold(Modifiers::ALT);
    fixture.drag_at(fade_out.center(), vec2(-30.0, -100.0));
    fixture.hold(Modifiers::NONE);
    let events = take(&seen);
    assert!(
        !events.iter().any(|(_, event)| matches!(edit_of(event), Some(ClipHandleEdit::FadeLength { .. }))),
        "an Alt-drag leaves the length: {events:?}"
    );
    let bend = events.iter().find_map(|(_, event)| match event {
        EditEvent::Commit { after: ClipHandleEdit::FadeBend { edge: ClipEdge::Out, bend, .. }, .. } => Some(*bend),
        _ => None,
    });
    assert!(bend.is_some_and(|bend| bend > 0.0 && bend <= 1.0), "an upward Alt-drag commits a bend of the fade-out within −1..1: {events:?}");

    let gain = keyed(&fixture, "timeline.clip.1.gain").expect("the gain handle is shown");
    fixture.click_at(gain.center());
    fixture.click_at(gain.center());
    let events = take(&seen);
    assert!(
        matches!(events.as_slice(), [(ClipId(1), EditEvent::Set { after: ClipHandleEdit::GainReset, .. })]),
        "a double click on the gain is one reset, and its first click changes nothing: {events:?}"
    );
}

/// The Draw tool acts on a clip as the Selection tool does: its handles show and a drag of one edits the fade, and the
/// Razor leaves the handles to the clip.
#[trial]
fn the_draw_tool_drags_a_clips_handles_as_the_selection_tool_does() {
    let faded = ClipInfo { handles: Some(ClipHandles::new(0.5, seconds(1.0), seconds(1.0))), ..clip(1, "Audio", 1.0, 5.0) };
    let (fixture, _) = lane(vec![faded.clone()], None, false, TimelineTool::Razor);
    assert!(keyed(&fixture, "timeline.clip.1.fadeIn").is_none(), "the Razor shows no handle");

    let (mut fixture, seen) = lane(vec![faded], None, false, TimelineTool::Draw);
    let fade_in = keyed(&fixture, "timeline.clip.1.fadeIn").expect("Draw shows the fade-in handle");
    assert!(keyed(&fixture, "timeline.clip.1.gain").is_some(), "Draw shows the gain handle");
    fixture.drag_at(fade_in.center(), vec2(40.0, 0.0));
    let events = std::mem::take(&mut seen.borrow_mut().handles);
    assert!(
        events.iter().any(|(_, event)| matches!(event, EditEvent::Commit { after: ClipHandleEdit::FadeLength { edge: ClipEdge::In, .. }, .. })),
        "a drag of the fade-in under Draw commits its length: {events:?}"
    );
}

/// A host can keep the gain and fades editable without letting that same press start a mute stroke.
#[trial]
fn a_mute_tool_can_leave_an_audio_handle_press_to_the_handle() {
    drag_fade_without_sweeping(TimelineTool::Mute);
}

#[trial]
fn delete_and_razor_can_leave_the_handle_press_to_the_fade() {
    for tool in [TimelineTool::Delete, TimelineTool::Razor] {
        drag_fade_without_sweeping(tool);
    }
}

fn drag_fade_without_sweeping(tool: TimelineTool) {
    let audio = ClipInfo { handles: Some(ClipHandles::new(0.5, seconds(1.0), seconds(1.0))), ..clip(1, "Audio", 1.0, 5.0) };
    let (plain, _) = lane(vec![audio.clone()], None, false, tool);
    assert!(keyed(&plain, "timeline.clip.1.fadeIn").is_none());

    let events = Rc::new(RefCell::new(Vec::new()));
    let captured = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        let view = Bind::given(TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
        let shown = TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
            .strip()
            .show(ui, |ui, _| ClipLane::new(std::slice::from_ref(&audio)).panel_key(Some("timeline")).tool(tool).sweep_handles(true).show(ui));
        if let Some(out) = shown.inner {
            assert!(out.edit.is_none(), "a fade drag cannot cut the clip");
            captured.borrow_mut().push(out.events);
        }
    });
    fixture.room(ROOM).settle();
    let fade = keyed(&fixture, "timeline.clip.1.fadeIn").expect("editable fade while sweeping");
    fixture.drag_at(fade.center(), vec2(40.0, 0.0));
    let seen = events.borrow();
    assert!(
        seen.iter().any(|event| event.handle_press == Some(fade.center()) && event.handle.is_none()),
        "the host learns of the press before the drag"
    );
    assert!(seen.iter().any(|event| matches!(
        &event.handle,
        Some((ClipId(1), EditEvent::Commit { after: ClipHandleEdit::FadeLength { edge: ClipEdge::In, .. }, .. }))
    )));
    assert!(seen.iter().all(|event| event.mute.is_empty() && event.erase.is_empty()));
}

/// With a gain reach the gain handle moves from the gain at the grab by the drag's travel over the reach, so a drag
/// moves it in proportion to its travel and, with a reach taller than the clip, less than the pointer-following handle
/// does.
#[trial]
fn a_gain_reach_moves_the_gain_by_the_travel_from_the_grab() {
    let at_half = ClipInfo { handles: Some(ClipHandles::new(0.5, seconds(1.0), seconds(1.0))), ..clip(1, "Audio", 1.0, 5.0) };
    let moved = |reach: Option<f32>, travel: f32| -> f32 {
        let (mut fixture, seen) = reaching_lane(vec![at_half.clone()], None, false, TimelineTool::Selection, (reach, FadeSnap::Targets));
        let gain = keyed(&fixture, "timeline.clip.1.gain").expect("the gain handle is shown");
        // Pressed off the square's centre: the drag still starts from the gain at the grab.
        fixture.drag_at(gain.center() + vec2(0.0, 2.0), vec2(0.0, travel));
        let events = std::mem::take(&mut seen.borrow_mut().handles);
        let committed = events.iter().find_map(|(_, event)| match event {
            EditEvent::Commit { after: ClipHandleEdit::Gain(gain), .. } => Some(*gain),
            _ => None,
        });
        committed.unwrap_or_else(|| panic!("a drag of the gain commits a gain: {events:?}")) - 0.5
    };
    let (following, short, long) = (moved(None, 8.0), moved(Some(400.0), 8.0), moved(Some(400.0), 16.0));
    assert!(short > 0.0, "a drag down lowers the handle from the gain at the grab: {short}");
    assert!(short < following, "a reach taller than the clip moves the gain less than the pointer does: {short} against {following}");
    assert!((long - 2.0 * short).abs() < 1e-4, "twice the travel moves the gain twice as far: {short} then {long}");
}

/// A host gain can already be beyond the visible scale. Even dragging farther out
/// reports the travel from the press instead of clipping it to the handle's bounds.
#[trial]
fn a_gain_drag_beyond_the_visible_scale_keeps_the_host_value_and_signed_travel() {
    let mut handles = ClipHandles::new(0.0, seconds(1.0), seconds(1.0));
    handles.gain_origin = Some(6.0);
    let audio = ClipInfo { handles: Some(handles), ..clip(1, "Audio", 1.0, 5.0) };
    let (mut fixture, seen) = lane(vec![audio], None, false, TimelineTool::Selection);
    let gain = keyed(&fixture, "timeline.clip.1.gain").expect("the gain handle is shown");
    let travel = vec2(0.0, -12.0);
    fixture.drag_at(gain.center(), travel);
    let events = std::mem::take(&mut seen.borrow_mut().handles);
    let committed = events.iter().find_map(|(_, event)| match event {
        EditEvent::Commit { after: ClipHandleEdit::GainDrag { origin, points, .. }, .. } => Some((*origin, *points)),
        _ => None,
    });
    assert_eq!(committed, handles.gain_origin.map(|value| (value, travel.y)), "{events:?}");
}

/// Under `FadeSnap::Frames` a fade's end stays where it is dropped, past a snap target within reach that the default
/// snaps it onto.
#[trial]
fn a_fade_left_off_the_snap_targets_ends_where_it_is_dropped() {
    let faded = ClipInfo { handles: Some(ClipHandles::new(0.5, seconds(1.0), seconds(1.0))), ..clip(1, "Audio", 1.0, 5.0) };
    let target = seconds(2.5);
    let committed = |fade_snap: FadeSnap| -> Tick {
        let (mut fixture, seen) = reaching_lane(vec![faded.clone()], Some(target), false, TimelineTool::Selection, (None, fade_snap));
        let fade_in = keyed(&fixture, "timeline.clip.1.fadeIn").expect("the fade-in handle is shown");
        // 42 points at 80 a second: the fade's end lands 2 points past the target, within the snap reach.
        fixture.drag_at(fade_in.center(), vec2(42.0, 0.0));
        let events = std::mem::take(&mut seen.borrow_mut().handles);
        events
            .iter()
            .find_map(|(_, event)| match event {
                EditEvent::Commit { after: ClipHandleEdit::FadeLength { length, .. }, .. } => Some(*length),
                _ => None,
            })
            .unwrap_or_else(|| panic!("a drag of the fade commits a length: {events:?}"))
    };
    let on_target = target - seconds(1.0);
    assert_eq!(committed(FadeSnap::Targets), on_target, "by default the fade's end snaps onto the target");
    assert!(committed(FadeSnap::Frames) > on_target, "left off the targets, the fade's end stays past the target: dropped there");
}

/// The title and menu share the music clip's header above the note preview.
#[trial]
fn a_music_clip_keeps_its_title_beside_its_menu() {
    let clips = [clip(1, "Chords", 1.0, 4.0), clip(2, "Hat", 5.0, 5.4)];
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(TimelineLook::Music);
            },
            |ui| {
                let view = Bind::given(TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
                TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
                    .plain()
                    .show(ui, |ui, _| ClipLane::new(&clips).panel_key(Some("timeline")).clip_menu(ClipMenu::NameBand).sizing(Sizing::Fill).show(ui));
            },
        );
    });
    fixture.room(ROOM).settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Hat"), "a short take keeps its name instead of just an arrow");
    assert!(keyed(&fixture, "timeline.clip.2.menu").is_none());
    let title = fixture.texts().iter().find(|run| run.text == "Chords").expect("the clip has a title").rect;
    let arrow = keyed(&fixture, "timeline.clip.1.menu").expect("the clip has a menu").rect;
    assert!(arrow.y_range().contains(title.center().y) && title.right() <= arrow.left(), "the title {title:?} should sit beside the menu {arrow:?}");
}

/// Scrolling a wide music clip down to its tail keeps its menu. An equally wide short take keeps its name.
#[trial]
fn a_wide_music_clips_visible_tail_keeps_its_menu_beside_the_trim_edge() {
    let clips = [clip(1, "Chords", 0.0, 2.4), clip(2, "Hat", 3.0, 3.4)];
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(TimelineLook::Music);
            },
            |ui| {
                let view = Bind::given(TimeView::new(seconds(2.0), POINTS_PER_SECOND));
                TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(30.0))
                    .plain()
                    .show(ui, |ui, _| ClipLane::new(&clips).panel_key(Some("timeline")).clip_menu(ClipMenu::NameBand).sizing(Sizing::Fill).show(ui));
            },
        );
    });
    fixture.room(ROOM).settle();
    let tail = keyed(&fixture, "timeline.clip.1").expect("the tail of the long take").rect;
    let short = keyed(&fixture, "timeline.clip.2").expect("the short take").rect;
    assert!((tail.width() - short.width()).abs() < 1.0, "{tail:?} and {short:?}");
    let arrow = keyed(&fixture, "timeline.clip.1.menu").expect("the long take keeps its menu").rect;
    assert!(tail.contains_rect(arrow) && arrow.right() < tail.right());
    assert!(keyed(&fixture, "timeline.clip.2.menu").is_none());
    assert!(fixture.texts().iter().any(|run| run.text == "Hat"));
}

/// Under `ClipMenu::NameBand` a click, Enter or Space on a clip's menu arrow asks for that clip's menu at the arrow's
/// rect with no pointer, and a clip too narrow for the arrow has none.
#[trial]
fn the_clip_menu_arrow_reports_the_clip_and_is_absent_on_a_clip_too_narrow_for_its_name_band() {
    // The narrow clip is four points wide.
    let (mut fixture, seen) = lane(vec![clip(1, "Verse", 1.0, 5.0), clip(2, "Hit", 6.0, 6.05)], None, true, TimelineTool::Selection);
    let take = |seen: &Rc<RefCell<Seen>>| std::mem::take(&mut seen.borrow_mut().menus);
    let body = keyed(&fixture, "timeline.clip.1").expect("the wide clip is shown");
    let arrow = keyed(&fixture, "timeline.clip.1.menu").expect("the wide clip's name band carries the arrow");

    fixture.click(&arrow);
    let asked = take(&seen);
    assert!(
        matches!(asked.as_slice(), [(ContextTarget::Clip(ClipId(1)), rect, None)]
            if rect.contains(arrow.center()) && body.rect.expand(1.0).contains_rect(*rect)),
        "a click on the arrow asks for the clip's menu at the arrow: {asked:?}"
    );
    for key in [Key::Enter, Key::Space] {
        fixture.key(key, Modifiers::NONE);
        let asked = take(&seen);
        assert!(matches!(asked.as_slice(), [(ContextTarget::Clip(ClipId(1)), _, None)]), "{key:?} on the arrow asks for the clip's menu: {asked:?}");
    }

    assert!(keyed(&fixture, "timeline.clip.2").is_some(), "premise: the narrow clip is shown");
    assert!(keyed(&fixture, "timeline.clip.2.menu").is_none(), "a clip too narrow for the arrow has none");
}

/// A host's clip commands, scoped around the lane and bound to arrow chords.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "trialHost", scope = "trial.timeline")]
#[non_exhaustive]
pub enum ArrowCommand {
    #[command(label = "Step Forward", default = "Right")]
    Step,
    #[command(label = "Nudge Right", default = "Cmd+Right")]
    Nudge,
    #[command(label = "Nudge Up", default = "Alt+Up")]
    NudgeUp,
}

/// A focused clip acts on no arrow, so a command bound to an arrow chord around the lane runs.
#[trial]
fn a_focused_clip_leaves_arrow_chords_to_the_commands_around_it() {
    let ran = Rc::new(RefCell::new(Vec::new()));
    let taken = ran.clone();
    let clips = [clip(1, "Verse", 1.0, 5.0), clip(2, "Hit", 6.0, 8.0)];
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.max_rect();
        Stack::new().sizing(Sizing::Fill).command_scope(<ArrowCommand as CommandSet>::SCOPE).show_at(ui, room, |ui, cx| {
            while let Some((command, _)) = cx.take_command::<ArrowCommand>() {
                taken.borrow_mut().push(command);
            }
            let view = Bind::given(TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
            TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
                .strip()
                .show(ui, |ui, _| ClipLane::new(&clips).panel_key(Some("timeline")).show(ui));
        });
    });
    fixture.room(ROOM).settle();
    let body = keyed(&fixture, "timeline.clip.1").expect("the clip is shown");
    fixture.click(&body);
    fixture.settle();
    assert!(fixture.focused_stop().is_some_and(|(_, part)| part.is_some()), "premise: the click focuses the clip");
    for (key, modifiers, command) in [
        (Key::ArrowRight, Modifiers::NONE, ArrowCommand::Step),
        (Key::ArrowRight, Modifiers::COMMAND, ArrowCommand::Nudge),
        (Key::ArrowUp, Modifiers::ALT, ArrowCommand::NudgeUp),
    ] {
        fixture.key(key, modifiers);
        fixture.settle();
        assert_eq!(std::mem::take(&mut *ran.borrow_mut()), vec![command], "{key:?} with {modifiers:?} ran the command bound to it");
    }
}

/// A slow drag smaller than slop moves a clip's gain or fade by the drag, also from beside the handle's middle; a click
/// leaves them alone, a slow one included.
#[trial]
fn a_slow_small_drag_moves_the_gain_and_the_fades() {
    let faded = ClipInfo { handles: Some(ClipHandles::new(0.5, seconds(1.0), seconds(1.0))), ..clip(1, "Audio", 1.0, 5.0) };
    let (mut fixture, seen) = lane(vec![faded], None, false, TimelineTool::Selection);
    let gain = keyed(&fixture, "timeline.clip.1.gain").expect("the gain handle").center();
    fixture.drag_at(gain, vec2(0.0, -2.0)).settle();
    assert!(seen.borrow().handles.is_empty(), "a click changes nothing");
    fixture.advance(1.0).drag_slowly_at(gain, vec2(0.0, -2.0)).settle();
    let edits = seen.borrow().handles.iter().map(|(_, event)| event.clone()).collect::<Vec<_>>();
    assert!(
        matches!(edits.as_slice(), [EditEvent::Begin { .. }, .., EditEvent::Commit { before, after, .. }] if *before != Mixed::Same(after.clone())),
        "one move is one edit: {edits:?}"
    );

    let beside = vec2(2.5, 2.5);
    for (handle, by) in [("gain", vec2(0.0, -2.0)), ("fadeIn", vec2(2.0, 0.0)), ("fadeOut", vec2(-2.0, 0.0))] {
        let target = keyed(&fixture, &format!("timeline.clip.1.{handle}")).expect("the handle");
        assert!(target.rect.contains(target.center() + beside), "{handle}: premise");
        let mut slowly = |off: egui::Vec2, by: egui::Vec2| {
            seen.borrow_mut().handles.clear();
            fixture.advance(1.0).drag_slowly_at(target.center() + off, by).settle();
            let events = &seen.borrow().handles;
            assert_eq!(by == egui::Vec2::ZERO, events.is_empty(), "{handle}: only a drag edits: {events:?}");
            events.iter().find_map(|(_, event)| match event {
                EditEvent::Commit { before, after, .. } if *before != Mixed::Same(after.clone()) => Some(after.clone()),
                _ => None,
            })
        };
        assert_eq!(slowly(beside, egui::Vec2::ZERO), None, "{handle}: a slow click edits nothing");
        let centred = slowly(egui::Vec2::ZERO, by);
        assert!(centred.is_some(), "{handle}: a slow small drag edits");
        assert_eq!(slowly(beside, by), centred, "{handle}: the edit is the drag's alone");
    }
}

/// Under the Hand tool a slow drag smaller than slop pans by the drag, over a clip and over the empty lane; a slow click
/// pans nothing.
#[trial]
fn a_slow_small_drag_pans_under_the_hand_tool() {
    let (mut fixture, seen) = lane(vec![clip(1, "Audio", 1.0, 5.0)], None, false, TimelineTool::Hand);
    let on_clip = fixture.by_label("Audio").expect("the clip").center();
    let on_lane = on_clip + vec2(4.0 * POINTS_PER_SECOND as f32, 0.0);
    let by = vec2(-2.0, 1.0);
    for (at, place) in [(on_clip, "a clip"), (on_lane, "the empty lane")] {
        seen.borrow_mut().pan = egui::Vec2::ZERO;
        fixture.advance(1.0).drag_at(at, by).settle();
        fixture.advance(1.0).drag_slowly_at(at, egui::Vec2::ZERO).settle();
        assert_eq!(seen.borrow().pan, egui::Vec2::ZERO, "over {place}: a click pans nothing");
        fixture.advance(1.0).drag_slowly_at(at, by).settle();
        assert!((seen.borrow().pan - by).length() < 0.01, "over {place}: {:?}", seen.borrow().pan);
    }
}
