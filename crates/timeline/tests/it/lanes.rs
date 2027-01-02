//! The overview's rows and its window, and key snapping in the keyframe lane.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, Selection, SelectionChange};
use craft_timeline::ui::keyframes::KeyGroup;
use craft_timeline::ui::{
    KeyframeId, KeyframeInterpolation, KeyframeLane, KeyframeMark, LabelPalette, OverviewClip, TimelineOverview, TimelineView, overview_runs,
};
use craft_timeline::{FrameRate, Tick, TimeFormat, TimeRange, TimeView, format_time};
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::runtime::env::{Overrides, with_env};
use craft_ui::style::{Adjust, ScrollStyle};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Rect, pos2, vec2};

const ROOM: egui::Vec2 = vec2(600.0, 60.0);
const POINTS_PER_SECOND: f64 = 50.0;

fn seconds(at: f64) -> Tick {
    Tick::from_seconds_f64(at)
}

fn format() -> TimeFormat {
    TimeFormat::timecode(FrameRate::FPS_24)
}

/// Thousands of clips of changing colours on one track give no more runs than the overview has pixel columns, and a
/// long clip after a burst of short ones keeps its own colour over its length.
#[trial]
fn many_clips_give_at_most_a_run_per_pixel_column() {
    const WIDTH: f32 = 300.0;
    let palette = LabelPalette::default().0;
    let mut clips: Vec<_> = (0..3000).map(|n| OverviewClip::new(TimeRange::new(seconds(n as f64 * 0.01), seconds(0.005)), palette[n % 2])).collect();
    let long = OverviewClip::new(TimeRange::new(seconds(30.0), seconds(30.0)), palette[2]);
    clips.push(long);
    let runs = overview_runs(&[clips], seconds(60.0), WIDTH);
    assert!(runs.runs.len() as f32 <= WIDTH + 1.0, "{} runs over {WIDTH} columns", runs.runs.len());
    let last = runs.runs.last().expect("the track has runs");
    assert!(last.color == palette[2] && last.span.max >= WIDTH - 1.0, "the long clip keeps its colour to its end: {last:?}");
}

/// Every track gets a row inside the overview, however tall the room it is shown in.
#[trial]
fn every_track_has_a_row_inside_the_overview() {
    const TRACKS: usize = 8;
    let palette = LabelPalette::default().0;
    let tracks: Vec<_> = (0..TRACKS).map(|track| vec![OverviewClip::new(TimeRange::new(seconds(0.0), seconds(20.0)), palette[track])]).collect();
    let mut fixture = Fixture::new(move |ui| {
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let runs = overview_runs(&tracks, seconds(40.0), ui.available_width());
        TimelineOverview::new("Overview", &runs, Bind::bound(&mut view), seconds(20.0)).show(ui);
    });
    fixture.room(vec2(ROOM.x, ROOM.y * 10.0));
    fixture.settle();
    let overview = overview_rect(&fixture);
    let rows = run_rows(&fixture, overview, 4.0);
    assert_eq!(rows.len(), TRACKS, "one run per track: {rows:?}");
    assert!(rows.iter().all(|row| overview.contains_rect(*row)), "every row lies inside {overview:?}: {rows:?}");
    assert!(
        rows.windows(2).all(|pair| pair[0].center().y < pair[1].top() && pair[0].bottom() < pair[1].center().y),
        "rows stack top to bottom: {rows:?}"
    );
}

/// The overview is `size.bar.overview` high, not a share of the control height: an app that sets the token taller
/// (FilmCraft keeps its own height so) gets a taller overview, and the built-in strip is lower than a push button.
#[trial]
fn the_overview_is_as_high_as_its_token() {
    use craft_theme::{AppSizes, SizeValue};
    use craft_ui::buttons::Button;
    use craft_ui::runtime::env::RootEnv;
    use std::sync::Arc;
    let heights = |token: Option<f32>| {
        let mut fixture = Fixture::new(move |ui| {
            let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
            let runs = overview_runs(&[], seconds(40.0), ui.available_width());
            TimelineOverview::new("Overview", &runs, Bind::bound(&mut view), seconds(20.0)).show(ui);
            Button::new("Play").show(ui);
        });
        let mut root = RootEnv::default();
        if let Some(token) = token {
            let mut sizes = AppSizes::default();
            sizes.all.insert("size.bar.overview".to_owned(), SizeValue::Number(token));
            root.sizes = Arc::new(sizes);
        }
        fixture.root(root).room(vec2(ROOM.x, ROOM.y * 4.0)).settle();
        let button = fixture.by_label("Play").expect("the button").rect.height();
        (overview_rect(&fixture).height(), button)
    };
    let (built_in, button) = heights(None);
    assert!(built_in < button, "the built-in overview strip ({built_in}) is lower than a push button ({button})");
    let (taller, _) = heights(Some(built_in * 2.0));
    assert!(taller > built_in + 1.0, "an app's taller size.bar.overview raises the strip: {taller} against {built_in}");
}

/// A timeline with more tracks than the overview has point-tall rows for paints the tracks that fit, each run at least a
/// point tall, and none for the rest (a large project's overview painted thousands of sub-point runs).
#[trial]
fn tracks_past_the_overviews_room_paint_no_runs() {
    const TRACKS: usize = 400;
    let palette = LabelPalette::default().0;
    let tracks: Vec<_> =
        (0..TRACKS).map(|track| vec![OverviewClip::new(TimeRange::new(seconds(0.0), seconds(20.0)), palette[track % palette.len()])]).collect();
    let mut fixture = Fixture::new(move |ui| {
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let runs = overview_runs(&tracks, seconds(40.0), ui.available_width());
        TimelineOverview::new("Overview", &runs, Bind::bound(&mut view), seconds(20.0)).show(ui);
    });
    fixture.room(ROOM);
    fixture.settle();
    let overview = overview_rect(&fixture);
    let rows = run_rows(&fixture, overview, 4.0);
    assert!(!rows.is_empty() && rows.len() < TRACKS, "the tracks that fit paint, the rest do not: {} of {TRACKS}", rows.len());
    assert!(rows.iter().all(|row| row.height() >= 1.0 && overview.contains_rect(*row)), "each run is a point tall, inside {overview:?}");
}

/// The overview's rect: the one scroll bar the fixture shows.
fn overview_rect(fixture: &Fixture) -> Rect {
    fixture.by_role(Role::SCROLL_BAR).into_iter().next().expect("the overview is a scroll bar").rect
}

/// The runs the latest frame painted on `overview`: shapes under half its height (the well and the window box are
/// full height) and wider than `1 / share` of it.
fn run_rows(fixture: &Fixture, overview: Rect, share: f32) -> Vec<Rect> {
    fixture.shape_bounds().iter().copied().filter(|b| b.height() < overview.height() / 2.0 && b.width() > overview.width() / share).collect()
}

/// The span the window trial's runs are laid out over, in seconds, and the width of the time area it shows.
const OVERVIEW_SPAN: f64 = 40.0;
const SHOWN_WIDTH: f32 = 600.0;

/// An overview of two tracks of one clip each over the first half of [`OVERVIEW_SPAN`], its window `shown` seconds
/// from `start`, and the view it edits.
fn overview_rig(start: f64, shown: f64) -> (Fixture, Rc<RefCell<TimeView>>) {
    overview_rig_in(|_| (), start, shown)
}

/// [`overview_rig`] in a scope that `scope` sets.
fn overview_rig_in(scope: fn(&mut Overrides), start: f64, shown: f64) -> (Fixture, Rc<RefCell<TimeView>>) {
    let palette = LabelPalette::default().0;
    let clip = |track: usize| OverviewClip::new(TimeRange::new(seconds(0.0), seconds(OVERVIEW_SPAN / 2.0)), palette[track]);
    let tracks = vec![vec![clip(0)], vec![clip(1).muted(true)]];
    let view = Rc::new(RefCell::new(TimeView::new(seconds(start), f64::from(SHOWN_WIDTH) / shown)));
    let bound = view.clone();
    let mut fixture = Fixture::new(move |ui| {
        let runs = overview_runs(&tracks, seconds(OVERVIEW_SPAN), ui.available_width());
        let mut view = bound.borrow_mut();
        with_env(ui, scope, |ui| {
            TimelineOverview::new("Overview", &runs, Bind::bound(&mut *view), seconds(OVERVIEW_SPAN / 2.0)).shown_width(SHOWN_WIDTH).show(ui);
        });
    });
    fixture.room(ROOM);
    fixture.settle();
    (fixture, view)
}

/// Assistive technology sets where the window starts, inside the runs' span, and the zoom stays.
#[trial]
fn a_set_value_request_moves_the_overviews_window() {
    let (mut fixture, view) = overview_rig(5.0, 10.0);
    let zoom = view.borrow().points_per_second;
    let target = fixture.by_label("Overview").expect("the overview");
    let most = *fixture.tree().numeric_of(target.node).expect("the overview has a range").range.end();
    for (asked, expected) in [(7.5, 7.5), (-3.0, 0.0), (most + 50.0, most)] {
        fixture.access(AccessActionKind::SetValue(asked), &target).settle();
        let current = view.borrow();
        assert!((current.start.seconds() - expected).abs() < 1e-3, "{asked}: {} s, expected {expected} s", current.start.seconds());
        assert_eq!(current.points_per_second, zoom);
    }

    let (mut overscrolled, before_zero) = overview_rig(-2.0, 10.0);
    let bar = overscrolled.by_label("Overview").expect("the overview");
    let shown = overscrolled.tree().numeric_of(bar.node).and_then(|number| number.value).expect("the overview has a position");
    overscrolled.access(AccessActionKind::SetValue(shown), &bar).settle();
    assert_eq!(before_zero.borrow().start, seconds(-2.0));

    let center = overview_rect(&fixture).center();
    view.borrow_mut().start = seconds(5.0);
    fixture.settle().frame(vec![pointer::moved(center), pointer::press(center)]);
    let held = view.borrow().start;
    fixture.access(AccessActionKind::SetValue(0.0), &target).settle();
    assert_eq!(view.borrow().start, held, "a request while the overview is pressed is dropped");
}

/// A press outside the window moves by one visible span in either direction.
#[trial]
fn an_exterior_overview_press_pages_by_one_window() {
    let (mut fixture, view) = overview_rig(5.0, 10.0);
    let overview = overview_rect(&fixture);
    let zoom = view.borrow().points_per_second;
    for (fraction, expected_start) in [(0.95, 15.0), (0.05, 5.0)] {
        fixture.click_at(pos2(overview.left() + overview.width() * fraction, overview.center().y));
        let current = view.borrow();
        assert_eq!(current.start, seconds(expected_start));
        assert_eq!(current.points_per_second, zoom);
    }
}

/// A press inside a window box longer than the theme's shortest, which an app's scroll bars set, takes the box and does
/// not page; a drag then moves the view.
#[trial]
fn a_press_in_a_long_overview_window_drags_it() {
    static LONG: Adjust<ScrollStyle> = Adjust::new("test.overview.long-window", |style, _| style.floating.min_thumb = 120.0);
    let (mut fixture, view) = overview_rig_in(
        |scope| {
            scope.adjust(&LONG);
        },
        5.0,
        0.5,
    );
    let overview = overview_rect(&fixture);
    let before = *view.borrow();
    // The box is 120 points long and starts at about an eighth of the travel, so this lies near its end.
    let at = pos2(overview.left() + (overview.width() - 120.0) * 0.127 + 90.0, overview.center().y);
    fixture.drag_hold_at(at, vec2(0.0, 0.0));
    assert_eq!(*view.borrow(), before, "the press pages");
    fixture.release_at(at);
    fixture.drag_at(at, vec2(40.0, 0.0));
    let after = *view.borrow();
    assert!(after.start > before.start && after.points_per_second == before.points_per_second, "the drag scrolls: {before:?} to {after:?}");
}

/// A press inside the window that does not move leaves the view alone; a drag moves the start forward by no more
/// than the dragged share of the span (the window keeps its grab rather than jumping to the pointer). An end drag on
/// a window that reaches past the runs' span zooms about the start while the strip stays put under the pointer, and
/// Escape gives back the view held at the press.
#[trial]
fn the_overview_window_keeps_its_grab_and_its_strip_while_an_end_zooms() {
    // A 10 s window from 5 s, inside the 40 s span.
    let (mut fixture, view) = overview_rig(5.0, 10.0);
    let overview = overview_rect(&fixture);
    let x = |at: f64| overview.left() + (at / OVERVIEW_SPAN) as f32 * overview.width();
    let window = x(5.0)..x(15.0);
    let inside = |share: f32| pos2(window.start + (window.end - window.start) * share, overview.center().y);
    let before = *view.borrow();

    fixture.drag_hold_at(inside(0.4), vec2(0.0, 0.0));
    assert_eq!(*view.borrow(), before, "a press inside the window does not move it");
    fixture.release_at(inside(0.4));
    assert_eq!(*view.borrow(), before, "a click inside the window does not move it");

    let by = overview.width() / 10.0;
    fixture.drag_at(inside(0.6), vec2(by, 0.0));
    let dragged = *view.borrow();
    let moved = (dragged.start - before.start).seconds();
    let share = OVERVIEW_SPAN * f64::from(by / overview.width());
    assert!(moved > share / 2.0 && moved <= share * 1.01, "the start moves by the dragged share of the span, {share} s: {moved} s");
    assert!((dragged.points_per_second / before.points_per_second - 1.0).abs() < 1e-6, "a window drag keeps the zoom: {before:?} to {dragged:?}");

    // A 60 s window from zero reaches past the 40 s the runs span: its end drags in.
    let (mut fixture, view) = overview_rig(0.0, 60.0);
    let overview = overview_rect(&fixture);
    let held = *view.borrow();
    let strip = run_rows(&fixture, overview, 8.0);
    assert!(!strip.is_empty(), "the runs show: {:?}", fixture.shape_bounds());
    let end = pos2(overview.right() - 2.0, overview.center().y);
    fixture.drag_hold_at(end, vec2(-overview.width() / 4.0, 0.0));
    let zooming = *view.borrow();
    assert!(zooming.points_per_second > held.points_per_second, "dragging the end in zooms in: {held:?} to {zooming:?}");
    assert_eq!(zooming.start, held.start, "the start end stays");
    let during = run_rows(&fixture, overview, 8.0);
    assert!(
        strip.len() == during.len() && strip.iter().zip(&during).all(|(was, is)| (was.right() - is.right()).abs() < 1.0),
        "the runs stay put while the end drags: {strip:?} then {during:?}"
    );

    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.release_at(end - vec2(overview.width() / 4.0, 0.0));
    let restored = *view.borrow();
    assert!(
        restored.start == held.start && (restored.points_per_second / held.points_per_second - 1.0).abs() < 1e-9,
        "Escape restores {held:?}: {restored:?}"
    );
}

/// What a lane fixture reports.
#[derive(Default)]
struct Seen {
    selection: Selection<KeyframeId>,
    changes: Vec<SelectionChange<KeyframeId>>,
    deltas: Vec<Tick>,
    /// The keys the lane showed as selected when it reported each of `deltas`.
    moved: Vec<Vec<KeyframeId>>,
    gesture: Vec<EditEvent<Tick>>,
    deleted: bool,
    double_clicked: Option<KeyframeId>,
    clicked: Vec<KeyframeId>,
}

fn keys() -> Vec<KeyframeMark> {
    let key = |id: u64, at: f64| KeyframeMark::new(KeyframeId::new(id), seconds(at), KeyframeInterpolation::Linear);
    vec![key(1, 1.0), key(2, 3.0), key(3, 5.0)]
}

/// A lane whose keys stay inside `bounds` and whose Shift-drags snap to `playhead`.
fn lane_in(bounds: Option<TimeRange>, playhead: Option<Tick>) -> (Fixture, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let shown = seen.clone();
    let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, POINTS_PER_SECOND)));
    let mut fixture = Fixture::new(move |ui| {
        let (mut seen, mut view) = (shown.borrow_mut(), view.borrow_mut());
        let keys = keys();
        let selection = seen.selection.clone();
        let area = Rect::from_min_size(ui.max_rect().min, vec2(ROOM.x, 28.0));
        let out = TimelineView::new("Timeline", Bind::bound(&mut *view), format(), seconds(10.0))
            .show(ui, |ui, _| {
                let mut group = KeyGroup::new(&selection, playhead.unwrap_or(Tick::ZERO));
                group.lane(&keys, bounds);
                let lane = KeyframeLane::new("Keyframes", &keys, &selection);
                match playhead {
                    Some(_) => lane.group(&group).show_at(ui, area),
                    None => lane.show_at(ui, area),
                }
            })
            .inner;
        if let Some(out) = out {
            seen.clicked.extend(out.clicked);
            if let Some(change) = out.select {
                seen.changes.push(change.clone());
                match change {
                    SelectionChange::Set(items) => seen.selection = Selection::new(items.clone(), items.last().copied(), items.last().copied()),
                    SelectionChange::Toggle(key) => {
                        let mut items = seen.selection.items.clone();
                        match items.iter().position(|k| *k == key) {
                            Some(at) => drop(items.remove(at)),
                            None => items.push(key),
                        }
                        seen.selection = Selection::new(items, Some(key), Some(key));
                    }
                    _ => seen.selection = Selection::default(),
                }
            }
            seen.gesture.extend(out.delta.clone());
            if let Some(&delta) = out.delta.as_ref().and_then(EditEvent::value) {
                seen.deltas.push(delta);
                seen.moved.push(selection.items.clone());
            }
            seen.deleted |= out.delete;
            seen.double_clicked = seen.double_clicked.or(out.double_clicked);
        }
    });
    fixture.room(ROOM);
    fixture.settle();
    (fixture, seen)
}

/// The option of the key at `at` seconds, named by its time as timecode.
fn key_at(fixture: &Fixture, at: f64) -> Target {
    let name = format_time(seconds(at), &format());
    fixture.by_label(&name).unwrap_or_else(|| panic!("no key named {name}"))
}

/// A dragged key moves by whole frames; with Shift it snaps to the playhead within a few points and not farther.
#[trial]
fn dragging_keys_snaps_to_frames_and_with_shift_to_the_playhead() {
    let frames = |count| FrameRate::FPS_24.tick_of(count);
    let (mut fixture, seen) = lane_in(None, None);
    let key = key_at(&fixture, 3.0);
    fixture.drag(&key, vec2(37.0, 0.0));
    assert_eq!(seen.borrow().deltas.last().copied(), Some(frames(18)), "0.74 s is 17.8 frames: the nearest frame");

    let (mut fixture, seen) = lane_in(None, Some(seconds(4.0)));
    let key = key_at(&fixture, 3.0);
    fixture.hold(Modifiers::SHIFT);
    fixture.drag(&key, vec2(48.0, 0.0));
    assert_eq!(seen.borrow().deltas.last().copied(), Some(seconds(1.0)), "2 points from the playhead: snapped to it");

    let (mut fixture, seen) = lane_in(None, Some(seconds(4.0)));
    let key = key_at(&fixture, 3.0);
    fixture.hold(Modifiers::SHIFT);
    fixture.drag(&key, vec2(38.0, 0.0));
    assert_eq!(seen.borrow().deltas.last().copied(), Some(frames(18)), "12 points away: only the frame grid");
}

/// A click selects and reports a key, while a drag moves it without reporting a click.
#[trial]
fn a_click_on_a_key_reports_it_and_a_drag_does_not() {
    let (mut fixture, seen) = lane_in(None, Some(seconds(4.0)));
    let first = key_at(&fixture, 1.0);
    let second = key_at(&fixture, 3.0);
    fixture.click(&first);
    assert_eq!(seen.borrow().selection.items, vec![KeyframeId::new(1)]);
    assert_eq!(seen.borrow().clicked, vec![KeyframeId::new(1)]);
    fixture.hold(Modifiers::SHIFT);
    fixture.click(&second);
    assert!(seen.borrow().selection.contains(&KeyframeId::new(1)) && seen.borrow().selection.contains(&KeyframeId::new(2)));
    fixture.click(&first);
    assert_eq!(seen.borrow().selection.items, vec![KeyframeId::new(2)]);
    fixture.hold(Modifiers::NONE);
    let (mut fixture, dragged) = lane_in(None, Some(seconds(4.0)));
    let key = key_at(&fixture, 3.0);
    fixture.drag(&key, vec2(37.0, 0.0));
    assert_eq!(dragged.borrow().selection.items, vec![KeyframeId::new(2)]);
    assert!(!dragged.borrow().deltas.is_empty());
    assert!(dragged.borrow().clicked.is_empty());
    fixture.click_at(key.center() + vec2(20.0, 0.0));
    assert!(dragged.borrow().selection.items.is_empty());
    assert!(matches!(dragged.borrow().changes.last(), Some(SelectionChange::Clear)));
}

/// Arrows that arrive in one frame count once each: two presses of Right select the key after the next one, more stop at the
/// last key, and three of Shift+Right move the selected key three frames in one edit.
#[trial]
fn every_arrow_press_of_a_frame_steps_or_moves_a_lanes_keys() {
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::key_press;
    let presses = |key: Key, mods: Modifiers, count: usize| -> Vec<egui::Event> {
        (0..count).flat_map(|_| [key_press(key, mods), key_release(key, mods)]).collect()
    };
    let (mut fixture, seen) = lane_in(None, None);
    let first = key_at(&fixture, 1.0);
    fixture.click(&first).settle();
    assert_eq!(seen.borrow().selection.items, vec![KeyframeId::new(1)], "the click selects the first key");
    fixture.frame(presses(Key::ArrowRight, Modifiers::NONE, 2)).settle();
    assert_eq!(seen.borrow().selection.items, vec![KeyframeId::new(3)], "two presses go two keys on");
    fixture.frame(presses(Key::ArrowLeft, Modifiers::NONE, 1)).frame(presses(Key::ArrowRight, Modifiers::NONE, 5)).settle();
    assert_eq!(seen.borrow().selection.items, vec![KeyframeId::new(3)], "more presses than keys stop at the last one");
    assert!(seen.borrow().deltas.is_empty(), "selecting moves no key");
    fixture.hold(Modifiers::SHIFT);
    fixture.frame(presses(Key::ArrowRight, Modifiers::SHIFT, 3)).settle();
    assert_eq!(seen.borrow().deltas, vec![FrameRate::FPS_24.tick_of(3)], "three presses with Shift are one move of three frames");
}

/// Right and Shift+Right in the frame that moves the focus to a lane act one after the other: the first selects the next
/// key, and the second moves that key. Tab moves the focus, or a request made before the frame.
#[trial]
fn arrows_in_the_frame_that_focuses_a_lane_select_a_key_and_move_it() {
    use craft_ui::runtime::focus::{self, FocusTarget};
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::key_press;
    let tap = |key: Key, mods: Modifiers| vec![key_press(key, mods), key_release(key, mods)];
    for by_tab in [true, false] {
        let (mut fixture, seen) = lane_in(None, None);
        let first = key_at(&fixture, 1.0);
        fixture.click(&first).settle();
        let lane = fixture.focused().expect("the click focuses the lane");
        fixture.key(Key::Tab, Modifiers::SHIFT).settle();
        assert!(fixture.focused().is_some_and(|stop| stop != lane), "Shift+Tab focuses the timeline around the lane");
        assert_eq!(seen.borrow().selection.items, vec![KeyframeId::new(1)], "the first key is still selected");
        let mut events = Vec::new();
        if by_tab {
            events.extend(tap(Key::Tab, Modifiers::NONE));
        } else {
            assert!(focus::request(fixture.ctx(), FocusTarget::Id(lane)));
        }
        events.extend(tap(Key::ArrowRight, Modifiers::NONE));
        events.extend(tap(Key::ArrowRight, Modifiers::SHIFT));
        fixture.frame(events).settle();
        assert_eq!(fixture.focused(), Some(lane), "by Tab: {by_tab}");
        assert_eq!(seen.borrow().selection.items, vec![KeyframeId::new(2)], "by Tab: {by_tab}");
        assert_eq!(seen.borrow().moved, vec![vec![KeyframeId::new(2)]], "the selected key moves, by Tab: {by_tab}");
        assert_eq!(seen.borrow().deltas, vec![FrameRate::FPS_24.tick_of(1)], "by Tab: {by_tab}");
    }
}

/// A lane on its own resolves its marquee: a sweep over two keys selects them, as the lane's own output.
#[trial]
fn a_marquee_on_a_lane_on_its_own_selects_the_keys_it_covers() {
    let (mut fixture, seen) = lane_in(None, None);
    let (first, second) = (key_at(&fixture, 1.0).rect, key_at(&fixture, 3.0).rect);
    let from = egui::pos2(first.left() - 10.0, first.top() - 2.0);
    let to = egui::pos2(second.right() + 10.0, second.bottom() + 2.0);
    fixture.drag_at(from, to - from);
    let mut picked: Vec<u64> = seen.borrow().selection.items.iter().map(|id| id.get()).collect();
    picked.sort_unstable();
    assert_eq!(picked, vec![1, 2], "the swept keys are selected: {:?}", seen.borrow().changes);
}

/// How a clip lane on its own stops taking edits mid-drag.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stop {
    Locked,
    ReadOnly,
    Disabled,
}

/// A lane under `tool(None)` and a marker strip each hold the target of the menu a secondary click opened from them
/// while that menu stays open, on input-free frames too, and let it go when the menu closes.
#[trial]
fn a_lane_and_a_marker_strip_hold_their_menu_target_while_it_is_open() {
    use craft_timeline::ui::{ClipLane, ContextTarget, MarkerStrip};
    use craft_timeline::{Marker, MarkerId, TrackId};
    use craft_ui::contract::Props as _;
    use craft_ui::menu::{Menu, MenuItem};
    type Held = (Option<ContextTarget>, Option<Tick>, Option<MarkerId>);
    let held: Rc<RefCell<Held>> = Rc::new(RefCell::new((None, None, None)));
    let seen = held.clone();
    let mut fixture = Fixture::new(move |ui| {
        let markers = [Marker { id: MarkerId(3), start: seconds(2.0), name: "Cue".into(), ..Marker::default() }];
        let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
        TimelineView::new("Timeline", view, format(), seconds(10.0)).strip().show(ui, |ui, _| {
            let strip = MarkerStrip::new("Markers", &markers).show(ui);
            Menu::context("Marker", &strip.response).show(ui, |ui, _| MenuItem::new("Rename marker").show(ui));
            let lane = ClipLane::new(&[]).track(TrackId(1)).tool(None).automation_key("tempo").show(ui);
            Menu::context("Lane", &lane.response).show(ui, |ui, _| MenuItem::new("Add tempo change").show(ui));
            let (target, at) = lane.context_held.map_or((None, None), |(target, at)| (Some(target), at));
            *seen.borrow_mut() = (target, at, strip.context_held);
        });
    });
    fixture.room(vec2(900.0, 200.0)).settle();
    let right_click = |fixture: &mut Fixture, at: egui::Pos2| {
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
        fixture.frame(vec![craft_ui::testing::pointer::secondary(at, true)]);
        fixture.frame(vec![craft_ui::testing::pointer::secondary(at, false)]);
        fixture.settle();
    };
    let lane = fixture.tree().find_key("tempo");
    let lane = fixture.target(*lane.first().expect("the lane's node")).expect("its target").rect;
    right_click(&mut fixture, pos2(lane.left() + 240.0, lane.center().y));
    assert!(fixture.by_label("Add tempo change").is_some(), "premise: the lane's menu opened");
    fixture.idle(3);
    let (target, at, _) = held.borrow().clone();
    assert!(matches!(target, Some(ContextTarget::Gap { .. })) && at.is_some(), "the lane holds its target and time while its menu is open");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(held.borrow().0.is_none(), "the lane lets its target go when the menu closes");

    // The marker stands at 2 s, 80 points a second from the strip's left.
    let strip = fixture.by_label("Markers").expect("the strip").rect;
    right_click(&mut fixture, pos2(strip.left() + 160.0, strip.center().y));
    assert!(fixture.by_label("Rename marker").is_some(), "premise: the marker's menu opened");
    fixture.idle(3);
    assert_eq!(held.borrow().2, Some(MarkerId(3)), "the strip holds its marker while its menu is open, after the release");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(held.borrow().2, None, "the strip lets its marker go when the menu closes");
}

/// A host building the line on demand only has to sample the clips inside the lane's time window.
#[trial]
fn scrolling_a_lane_requests_only_the_curves_in_view() {
    use craft_timeline::ui::ClipLane;
    use craft_timeline::{ClipId, ClipInfo, TrackId};

    let offset = Rc::new(std::cell::Cell::new(0.0));
    let start = offset.clone();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let asked = calls.clone();
    let mut fixture = Fixture::new(move |ui| {
        let clip = |id, from| ClipInfo {
            id: ClipId(id),
            track: TrackId(1),
            range: TimeRange::from_bounds(seconds(from), seconds(from + 2.0)),
            name: "Automation",
            enabled: true,
            ..Default::default()
        };
        let clips = [clip(1, 1.0), clip(2, 51.0)];
        let line = |id| {
            asked.borrow_mut().push(id);
            None
        };
        let view = Bind::given(TimeView::new(seconds(start.get()), 80.0));
        TimelineView::new("Timeline", view, format(), seconds(100.0)).strip().show(ui, |ui, _| {
            ClipLane::new(&clips).lines(&line, None).show(ui);
        });
    });
    fixture.room(vec2(900.0, 160.0));
    for (from, visible) in [(0.0, ClipId(1)), (50.0, ClipId(2))] {
        offset.set(from);
        fixture.settle();
        calls.borrow_mut().clear();
        fixture.idle(1);
        let calls = calls.borrow();
        assert!(!calls.is_empty() && calls.iter().all(|&id| id == visible), "{calls:?}");
    }
}

/// A clip's hint is the frame's hovered hint while the pointer rests on the clip, its value line included (LoopCraft's
/// automation clip shows its hint anywhere over it), as a hint well reads it after the lane shows; a clip with no hint
/// leaves the record empty.
#[trial]
fn a_clips_hint_is_the_hovered_hint_over_it() {
    use craft_timeline::ui::{ClipLane, TimelineTool};
    use craft_timeline::{ClipId, ClipInfo, TrackId, ValueKey, ValueLineInfo};
    use craft_ui::runtime::env::Label;
    const HINT: &str = "Double-click to open the pattern";
    let read: Rc<RefCell<Option<std::sync::Arc<str>>>> = Rc::new(RefCell::new(None));
    let seen = read.clone();
    let mut fixture = Fixture::new(move |ui| {
        let clip = |id: u64, name: &'static str, from: f64, to: f64| ClipInfo {
            id: ClipId(id),
            track: TrackId(1),
            range: TimeRange::from_bounds(seconds(from), seconds(to)),
            name,
            enabled: true,
            ..Default::default()
        };
        let clips = [clip(1, "Hinted", 1.0, 3.0), clip(2, "Plain", 4.0, 6.0)];
        let hint = |id: ClipId| (id == ClipId(1)).then(|| Label::from(HINT));
        let keys = [ValueKey::new(seconds(1.5), 0.5), ValueKey::new(seconds(2.5), 0.5)];
        let points = [(seconds(1.5), 0.5), (seconds(2.5), 0.5)];
        let line = |id: ClipId| (id == ClipId(1)).then(|| ValueLineInfo::new(&points, &keys, "timeline.clip.1.level").name("Level"));
        let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
        TimelineView::new("Timeline", view, format(), seconds(10.0)).strip().show(ui, |ui, _| {
            ClipLane::new(&clips).tool(TimelineTool::Selection).lines(&line, None).hints(&hint).show(ui);
        });
        *seen.borrow_mut() = craft_ui::contract::tooltip::hovered_hint(ui.ctx());
    });
    fixture.room(vec2(900.0, 160.0)).settle();
    for (name, wanted) in [("Hinted", Some(HINT)), ("Level", Some(HINT)), ("Plain", None)] {
        let at = fixture.by_label(name).expect("the clip").rect.center();
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]).idle(1);
        assert_eq!(read.borrow().as_deref(), wanted, "over {name}");
    }
}

/// A secondary click on a lane reports the time under it with what it asked about, under a tool and under none: on a
/// clip the time lies inside the clip, later for a click further on; on the empty lane it is the gap's own time.
#[trial]
fn a_secondary_click_reports_its_time_under_every_tool() {
    use craft_timeline::ui::{ClipLane, ContextTarget, TimelineTool};
    use craft_timeline::{ClipId, ClipInfo, TrackId};
    /// Each secondary click's target and the time it reported.
    type Reports = Rc<RefCell<Vec<(ContextTarget, Option<Tick>)>>>;
    for tool in [Some(TimelineTool::Selection), None] {
        let seen: Reports = Rc::new(RefCell::new(Vec::new()));
        let shown: Rc<std::cell::Cell<Rect>> = Rc::new(std::cell::Cell::new(Rect::NOTHING));
        let (captured, placed) = (seen.clone(), shown.clone());
        let mut fixture = Fixture::new(move |ui| {
            let clip = ClipInfo {
                id: ClipId(4),
                track: TrackId(1),
                range: TimeRange::from_bounds(seconds(1.0), seconds(4.0)),
                name: "Standalone",
                enabled: true,
                ..Default::default()
            };
            let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
            TimelineView::new("Timeline", view, format(), seconds(10.0)).strip().show(ui, |ui, _| {
                let out = ClipLane::new(std::slice::from_ref(&clip)).track(TrackId(1)).tool(tool).show(ui);
                placed.set(out.response.rect);
                if let Some((target, ..)) = out.events.context {
                    captured.borrow_mut().push((target, out.events.context_at));
                }
            });
        });
        fixture.room(vec2(900.0, 160.0)).settle();
        // The view shows 80 points a second from zero: the clip spans x 80 to 320 from the lane's left.
        let lane = shown.get();
        let right_click = |fixture: &mut Fixture, at: egui::Pos2| {
            fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
            fixture.frame(vec![craft_ui::testing::pointer::secondary(at, true)]);
            fixture.frame(vec![craft_ui::testing::pointer::secondary(at, false)]);
            fixture.settle();
        };
        for x in [lane.left() + 120.0, lane.left() + 240.0, lane.left() + 480.0] {
            right_click(&mut fixture, pos2(x, lane.center().y));
        }
        let seen = seen.borrow();
        let [(first, Some(early)), (second, Some(late)), (gap, Some(empty))] = seen.as_slice() else {
            panic!("{tool:?}: each secondary click reports a target and a time: {seen:?}")
        };
        assert!(matches!((first, second), (ContextTarget::Clip(_), ContextTarget::Clip(_))), "{tool:?}: the first two are on the clip");
        assert!(*early > seconds(1.0) && early < late && *late < seconds(4.0), "{tool:?}: the clip's times lie inside it, in order");
        assert!(matches!(gap, ContextTarget::Gap { at, .. } if at == empty), "{tool:?}: the gap's time is the click's: {gap:?} {empty:?}");
    }
}

/// A view's level scale stands its names in a gutter at the start edge, clear of the track line, and a ruler over the
/// lane starts its time after the same gutter: every name ends before the line's band begins, the time area the lane
/// reports starts after the gutter, no name is cut, and a click on the ruler a second's width into the lane's time area
/// scrubs to that second.
#[trial]
fn a_level_scale_keeps_its_names_clear_of_the_line_and_the_ruler_in_line() {
    use craft_timeline::ui::{ClipLane, TimelineRuler};
    use craft_timeline::{TrackId, ValueKey, ValueLineInfo};
    use craft_ui::contract::{Props as _, Sizing};
    use craft_ui::runtime::env::Label;
    let area: Rc<RefCell<Option<(Rect, Rect)>>> = Rc::new(RefCell::new(None));
    let playhead = Rc::new(std::cell::Cell::new(seconds(5.0)));
    let (seen, scrubbed) = (area.clone(), playhead.clone());
    let mut fixture = Fixture::new(move |ui| {
        let points = [(Tick::ZERO, 0.2), (seconds(4.0), 0.9)];
        let keys = [ValueKey::new(Tick::ZERO, 0.2), ValueKey::new(seconds(4.0), 0.9)];
        let levels: [(f32, Label); 3] = [(0.0, "-inf dB".into()), (0.5, "-6 dB".into()), (1.0, "+6 dB".into())];
        let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
        TimelineView::new("Timeline", view, format(), seconds(10.0)).plain().level_scale(&levels).show(ui, |ui, _| {
            let mut at = scrubbed.get();
            TimelineRuler::new("Time ruler", Bind::bound(&mut at)).show(ui);
            scrubbed.set(at);
            let line = ValueLineInfo::new(&points, &keys, "curve").name("Curve");
            let out = ClipLane::new(&[]).track(TrackId(1)).lines(&|_| None, Some(line)).sizing(Sizing::Fill).show(ui);
            *seen.borrow_mut() = Some((out.response.rect, out.time_area));
        });
    });
    fixture.room(vec2(600.0, 200.0)).settle();
    let (lane, time) = area.borrow().expect("the lane showed");
    assert!(time.left() > lane.left() && time.right() == lane.right(), "the time area starts after the gutter: {lane:?} {time:?}");
    let line = fixture.by_label("Curve").expect("the line's node").rect;
    assert!(line.left() >= time.left(), "the line starts in the time area: {line:?} {time:?}");
    let names: Vec<_> = fixture.texts().iter().filter(|text| text.text.ends_with("dB")).collect();
    assert_eq!(names.len(), 3, "each level shows its name");
    for name in names {
        assert!(
            !name.elided && name.rect.right() <= time.left() && name.rect.left() >= lane.left(),
            "{} stands whole in the gutter: {:?}",
            name.text,
            name.rect
        );
    }
    // The view shows 80 points a second from zero: a second into the lane's time area is 80 points after its left.
    let ruler = fixture.by_label("Time ruler").expect("the ruler's node").rect;
    fixture.click_at(pos2(time.left() + 80.0, ruler.center().y)).settle();
    let frame = format().rate.tick_of(1);
    let at = playhead.get();
    assert!(at >= seconds(1.0) - frame && at <= seconds(1.0) + frame, "the ruler's time there is the lane's: {at:?}");
}

/// The view's axis publishes the times it shows in the same pass: from the view's start to the time at the end of the
/// lane's time area, and a level scale's gutter, which leaves the time area less room, shows less time.
#[trial]
fn the_axis_publishes_the_times_its_time_area_shows() {
    use craft_timeline::ui::{ClipLane, TimeAxis, time_axis};
    use craft_ui::contract::{Props as _, Sizing};
    use craft_ui::runtime::env::{Env, Label};
    let shown = |scaled: bool| {
        let seen: Rc<RefCell<Vec<(TimeAxis, Rect)>>> = Rc::default();
        let read = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let levels: [(f32, Label); 2] = [(0.0, "-inf dB".into()), (1.0, "+6 dB".into())];
            let view = Bind::given(TimeView::new(seconds(2.0), 80.0));
            let timeline = TimelineView::new("Timeline", view, format(), seconds(30.0)).plain();
            let timeline = if scaled { timeline.level_scale(&levels) } else { timeline };
            timeline.show(ui, |ui, _| {
                let axis = time_axis(&Env::of(ui).view());
                let out = ClipLane::new(&[]).sizing(Sizing::Fill).show(ui);
                if let Some(axis) = axis {
                    read.borrow_mut().push((axis, out.time_area));
                }
            });
        });
        fixture.room(vec2(600.0, 200.0)).settle();
        *seen.borrow().last().expect("the lane showed in the view")
    };
    let frame = format().rate.tick_of(1);
    let (plain, time) = shown(false);
    let end = plain.tick_at(time.right(), time.left());
    assert_eq!(plain.visible.start, plain.view.start, "the shown times start at the view's start");
    assert!(
        plain.visible.end() >= end - frame && plain.visible.end() <= end + frame,
        "and end at the time at the time area's end edge: {:?} {end:?}",
        plain.visible
    );
    let (scaled, _) = shown(true);
    assert!(scaled.visible.duration < plain.visible.duration, "a gutter leaves less time shown: {:?} {:?}", scaled.visible, plain.visible);
}

/// A lane on its own reports where the pointer is over its time area, for an editor's readout: the time under it, and
/// on a track line a level that is higher for a pointer higher up; off the lane it reports nothing.
#[trial]
fn a_lane_reports_the_time_and_level_under_the_pointer() {
    use craft_timeline::ui::{ClipLane, LaneHover};
    use craft_timeline::{TrackId, ValueKey, ValueLineInfo};
    use craft_ui::contract::{Props as _, Sizing};
    let seen: Rc<RefCell<(Rect, Option<LaneHover>)>> = Rc::new(RefCell::new((Rect::NOTHING, None)));
    let read = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let points = [(Tick::ZERO, 0.5), (seconds(8.0), 0.5)];
        let keys = [ValueKey::new(Tick::ZERO, 0.5), ValueKey::new(seconds(8.0), 0.5)];
        let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
        TimelineView::new("Timeline", view, format(), seconds(10.0)).plain().show(ui, |ui, _| {
            let line = ValueLineInfo::new(&points, &keys, "curve").name("Curve");
            let out = ClipLane::new(&[]).track(TrackId(1)).lines(&|_| None, Some(line)).sizing(Sizing::Fill).show(ui);
            *read.borrow_mut() = (out.time_area, out.hover);
        });
    });
    fixture.room(vec2(600.0, 200.0)).settle();
    let time = seen.borrow().0;
    let hover_at = |fixture: &mut Fixture, at: egui::Pos2| {
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
        fixture.settle();
        seen.borrow().1
    };
    // The view shows 80 points a second from zero: two seconds in is 160 points after the time area's left.
    let x = time.left() + 160.0;
    let high = hover_at(&mut fixture, pos2(x, time.bottom() - time.height() * 0.8)).expect("a hover high on the lane");
    let low = hover_at(&mut fixture, pos2(x, time.bottom() - time.height() * 0.2)).expect("a hover low on the lane");
    let frame = format().rate.tick_of(1);
    assert!(high.at >= seconds(2.0) - frame && high.at <= seconds(2.0) + frame, "the time under the pointer: {high:?}");
    assert!(matches!((high.level, low.level), (Some(up), Some(down)) if up > down), "the level is higher for a pointer higher up: {high:?} {low:?}");
    assert_eq!(hover_at(&mut fixture, pos2(time.center().x, time.bottom() + 20.0)), None, "off the lane it reports nothing");
}

/// A lane may stretch one clip past its source bounds and trim its neighbour normally.
#[trial]
fn selected_edges_stretch_past_the_source_and_commit_the_release_position() {
    use craft_timeline::ui::{ClipLane, TimelineTool};
    use craft_timeline::{ClipEdge, ClipEdit, ClipId, ClipInfo, TrackId, TrimKind};
    for tool in [TimelineTool::Draw, TimelineTool::Selection] {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let captured = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let clip = |id, name, from, to| {
                let range = TimeRange::from_bounds(seconds(from), seconds(to));
                ClipInfo { id: ClipId(id), track: TrackId(1), range, source: Some(range), name, enabled: true, ..Default::default() }
            };
            let clips = [clip(1, "Stretch", 2.0, 4.0), clip(2, "Trim", 6.0, 8.0)];
            let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
            TimelineView::new("Timeline", view, format(), seconds(10.0)).strip().show(ui, |ui, _| {
                let lane = ClipLane::new(&clips).tool(tool).stretch_edges(&|id| id == ClipId(1));
                if let Some(EditEvent::Commit { after: ClipEdit::Trim { clip, edge, kind, delta, .. }, .. }) = lane.show(ui).edit {
                    captured.borrow_mut().push((clip, edge, kind, delta));
                }
            });
        });
        fixture.room(vec2(900.0, 160.0)).settle();
        let body = fixture.by_label("Stretch").expect("the stretching clip").rect;
        for (from, direction) in [(body.left_center() + vec2(2.0, 0.0), -1.0), (body.right_center() - vec2(2.0, 0.0), 1.0)] {
            fixture.drag_hold_at(from, vec2(direction * 40.0, 0.0));
            fixture.release_at(from + vec2(direction * 80.0, 0.0)).settle();
        }
        let other = fixture.by_label("Trim").expect("the ordinary clip").rect;
        fixture.drag_at(other.left_center() + vec2(2.0, 0.0), vec2(40.0, 0.0)).settle();
        let events = seen.borrow();
        let [
            (ClipId(1), ClipEdge::In, TrimKind::Stretch, left),
            (ClipId(1), ClipEdge::Out, TrimKind::Stretch, right),
            (ClipId(2), ClipEdge::In, TrimKind::Trim, trimmed),
        ] = events.as_slice()
        else {
            panic!("expected two stretches and one trim with {tool:?}: {events:?}");
        };
        assert!(*left < -seconds(0.75) && *right > seconds(0.75), "both stretches include the last move: {events:?}");
        assert!(*trimmed > Tick::ZERO);
    }
}

/// A lane with a modifier tool takes the tool of the modifiers a press went down with and keeps it to the press's end:
/// a body drag begun with Shift slips (Shift's tool) even after Shift is let go, and one begun without it moves. The
/// cursor over a clip follows the held modifiers while no press runs.
#[trial]
fn a_lane_latches_its_modifier_tool_at_the_press() {
    use craft_timeline::ui::{ClipLane, TimelineTool};
    use craft_timeline::{ClipEdit, ClipId, ClipInfo, TrackId};
    let seen: Rc<RefCell<Vec<EditEvent<ClipEdit>>>> = Rc::new(RefCell::new(Vec::new()));
    let captured = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let clip = ClipInfo {
            id: ClipId(4),
            track: TrackId(1),
            range: TimeRange::from_bounds(seconds(1.0), seconds(4.0)),
            name: "Standalone",
            enabled: true,
            ..Default::default()
        };
        let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
        TimelineView::new("Timeline", view, format(), seconds(10.0)).strip().show(ui, |ui, _| {
            let lane =
                ClipLane::new(std::slice::from_ref(&clip)).tool(TimelineTool::Selection).modifier_tool(craft_keymap::Mods::SHIFT, TimelineTool::Slip);
            captured.borrow_mut().extend(lane.show(ui).edit);
        });
    });
    fixture.room(vec2(900.0, 160.0)).settle();
    let from = fixture.by_label("Standalone").expect("the clip").rect.center();
    fixture.frame(vec![craft_ui::testing::pointer::moved(from)]);
    let plain = fixture.cursor_icon();
    fixture.hold(Modifiers::SHIFT).frame(vec![craft_ui::testing::pointer::moved(from)]);
    assert_ne!(fixture.cursor_icon(), plain, "the cursor over the clip follows Shift to its tool's");
    fixture.drag_hold_at(from, vec2(40.0, 0.0));
    fixture.hold(Modifiers::NONE).frame(vec![craft_ui::testing::pointer::moved(from + vec2(60.0, 0.0))]);
    fixture.release_at(from + vec2(60.0, 0.0)).settle();
    let slipped = |events: &[EditEvent<ClipEdit>]| {
        events
            .iter()
            .filter_map(|event| match event {
                EditEvent::Commit { after, .. } => Some(matches!(after, ClipEdit::Slip { .. })),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(slipped(&seen.borrow()), [true], "the drag begun with Shift slips to its end: {:?}", seen.borrow());
    seen.borrow_mut().clear();
    fixture.drag_at(from, vec2(40.0, 0.0)).settle();
    assert_eq!(slipped(&seen.borrow()), [false], "a drag begun without Shift moves: {:?}", seen.borrow());
}

/// The tools that place and take clips (L-195): a Draw click on empty lane space places one clip there; a Paint drag
/// places one more for each step it reaches along the lane, every place of the stroke under one gesture; a Delete drag
/// takes the clip under the press and the clip it crosses, each once, under one gesture; a Mute click takes the clip it
/// hits. None of them moves a clip or picks one.
#[trial]
fn the_laying_tools_place_and_take_clips_one_gesture_a_press() {
    use craft_timeline::ui::{ClipLane, ClipLaneEvents, TimelineTool};
    use craft_timeline::{ClipId, ClipInfo, TrackId};
    let tool = Rc::new(std::cell::Cell::new(TimelineTool::Draw));
    let seen: Rc<RefCell<Vec<(ClipLaneEvents, bool)>>> = Rc::default();
    let (chosen, captured) = (Rc::clone(&tool), Rc::clone(&seen));
    let mut fixture = Fixture::new(move |ui| {
        let clip = |id: u64, name: &'static str, from: f64, to: f64| ClipInfo {
            id: ClipId(id),
            track: TrackId(1),
            range: TimeRange::from_bounds(seconds(from), seconds(to)),
            name,
            enabled: true,
            ..Default::default()
        };
        let clips = [clip(1, "First", 1.0, 2.0), clip(2, "Second", 3.0, 4.0)];
        let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
        TimelineView::new("Timeline", view, format(), seconds(10.0)).strip().show(ui, |ui, _| {
            let out = ClipLane::new(&clips).tool(chosen.get()).backdrop_cursor(craft_behavior::CursorIcon::Crosshair).show(ui);
            captured.borrow_mut().push((out.events, out.edit.is_some()));
        });
    });
    fixture.room(vec2(900.0, 160.0)).settle();
    let first = fixture.by_label("First").expect("the first clip").rect;
    let second = fixture.by_label("Second").expect("the second clip").rect;
    // What the lane reported while `act` ran under `chosen`, after checking that it moved and picked nothing.
    let run = |fixture: &mut Fixture, chosen: TimelineTool, act: &dyn Fn(&mut Fixture)| {
        tool.set(chosen);
        fixture.settle();
        seen.borrow_mut().clear();
        act(fixture);
        let events: Vec<(ClipLaneEvents, bool)> = seen.borrow_mut().drain(..).collect();
        assert!(events.iter().all(|(events, edited)| !edited && events.select.is_none()), "{chosen:?} neither moves nor picks a clip");
        events.into_iter().map(|(events, _)| events).collect::<Vec<_>>()
    };

    let gap = pos2((first.right() + second.left()) / 2.0, first.center().y);
    fixture.frame(vec![craft_ui::testing::pointer::moved(gap)]);
    assert_eq!(fixture.cursor_icon(), egui::CursorIcon::Crosshair, "Draw shows its pointer in the gap");
    fixture.frame(vec![craft_ui::testing::pointer::moved(first.center())]);
    assert_ne!(fixture.cursor_icon(), egui::CursorIcon::Crosshair, "the gap pointer stops at the clip");
    tool.set(TimelineTool::Hand);
    fixture.frame(vec![craft_ui::testing::pointer::moved(gap)]);
    assert_eq!(fixture.cursor_icon(), egui::CursorIcon::Grab, "Hand keeps its own pointer");

    let drawn: Vec<_> = run(&mut fixture, TimelineTool::Draw, &|fixture| {
        fixture.click_at(gap).settle();
    })
    .into_iter()
    .flat_map(|e| e.place)
    .collect();
    let [(at, _)] = drawn.as_slice() else { panic!("a Draw click places one clip: {drawn:?}") };
    assert!(*at > seconds(2.0) && *at < seconds(3.0), "the place is in the gap pressed: {at:?}");

    let from = pos2(second.right() + 40.0, second.center().y);
    let painted: Vec<_> = run(&mut fixture, TimelineTool::Paint, &|fixture| {
        fixture.drag_at(from, vec2(160.0, 0.0)).settle();
    })
    .into_iter()
    .flat_map(|e| e.place)
    .collect();
    assert!(painted.len() > 1, "a Paint drag places past its press: {painted:?}");
    assert!(painted.windows(2).all(|pair| pair[0].0 < pair[1].0), "each place is later than the one before: {painted:?}");
    assert!(painted.iter().all(|(_, id)| *id == painted[0].1), "the stroke is one gesture: {painted:?}");

    let swept = run(&mut fixture, TimelineTool::Delete, &|fixture| {
        fixture.drag_at(first.center(), second.center() - first.center()).settle();
    });
    let erased: Vec<_> = swept.into_iter().flat_map(|e| e.erase).collect();
    assert_eq!(erased.iter().map(|(clip, _)| *clip).collect::<Vec<_>>(), [ClipId(1), ClipId(2)], "the press's clip, then the crossed one, once each");
    assert_eq!(erased[0].1, erased[1].1, "the sweep is one gesture");

    let muted: Vec<_> = run(&mut fixture, TimelineTool::Mute, &|fixture| {
        fixture.click_at(second.center()).settle();
    })
    .into_iter()
    .flat_map(|e| e.mute)
    .map(|(clip, _)| clip)
    .collect();
    assert_eq!(muted, [ClipId(2)], "a Mute click takes the clip it hits");
}

/// A clip drag on a lane on its own that locks, turns read-only or turns disabled mid-drag still ends its gesture, as
/// cancelled: the host never holds a begun drag open.
#[trial]
fn a_clip_drag_on_a_lane_that_stops_taking_edits_ends_cancelled() {
    use craft_timeline::ui::{ClipLane, TimelineTool};
    use craft_timeline::{ClipEdit, ClipId, ClipInfo, TrackId};
    use craft_ui::contract::Props as _;
    for stop in [Stop::Locked, Stop::ReadOnly, Stop::Disabled] {
        let off = Rc::new(std::cell::Cell::new(false));
        let seen: Rc<RefCell<Vec<EditEvent<ClipEdit>>>> = Rc::new(RefCell::new(Vec::new()));
        let (flag, captured) = (off.clone(), seen.clone());
        let mut fixture = Fixture::new(move |ui| {
            let clip = ClipInfo {
                id: ClipId(4),
                track: TrackId(1),
                range: TimeRange::from_bounds(seconds(1.0), seconds(4.0)),
                name: "Standalone",
                label: None,
                enabled: true,
                source: None,
                ..Default::default()
            };
            let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
            TimelineView::new("Timeline", view, format(), seconds(10.0)).strip().show(ui, |ui, _| {
                let lane = ClipLane::new(std::slice::from_ref(&clip)).tool(TimelineTool::Selection);
                let lane = match stop {
                    Stop::Locked => lane.locked(flag.get()),
                    Stop::ReadOnly => lane.read_only(flag.get()),
                    Stop::Disabled => lane.enabled(!flag.get()),
                };
                captured.borrow_mut().extend(lane.show(ui).edit);
            });
        });
        fixture.room(vec2(900.0, 160.0)).settle();
        let clip = fixture.by_label("Standalone").expect("the clip").rect;
        let from = clip.center();
        fixture.drag_hold_at(from, vec2(40.0, 0.0));
        assert!(seen.borrow().iter().any(|event| matches!(event, EditEvent::Begin { .. })), "{stop:?}: premise, the drag began");
        off.set(true);
        fixture.frame(vec![craft_ui::testing::pointer::moved(from + vec2(60.0, 0.0))]);
        fixture.release_at(from + vec2(60.0, 0.0));
        fixture.settle();
        let seen = seen.borrow();
        let ends: Vec<_> = seen.iter().filter(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })).collect();
        assert!(matches!(ends.as_slice(), [EditEvent::Cancel { .. }]), "{stop:?}: the drag ends once, cancelled: {seen:?}");
    }
}
