//! The ruler: a plain wheel over it zooms the timeline about the pointer, whether or not the ruler has focus, and its
//! split-edit marks sit under the tick labels. Its ticks, its scrub, the work-area bar's menu and the monitor look's
//! In/Out drags; the marker strip's press and the Marker dialog's Review fields.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_keymap::Mods;
use craft_theme::{Contrast, Mode, TypeRole};
use craft_timeline::interchange::MarkerKind;
use craft_timeline::ui::{
    DragEvent, InOutDrag, MarkerDialog, MarkerDialogAction, MarkerDraft, MarkerEdit, MarkerFields, MarkerPlacement, MarkerStrip, MarkerWords,
    RangeGrab, RulerLook, RulerSpan, RulerWithMarkers, SplitMarks, SweepSnap, TimeAxis, TimelineLook, TimelineRuler, TimelineView, ruler_ladder,
    ruler_ticks,
};
use craft_timeline::{FrameRate, Marker, MarkerId, SnapTargets, Tick, TimeFormat, TimeRange, TimeView};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::dialog::{DialogStack, StackDialog as _};
use craft_ui::runtime::env::{Direction, with_env};
use craft_ui::runtime::open::OpenRequest;
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, pos2, vec2};

const POINTS_PER_SECOND: f64 = 40.0;

/// A ruler inside a strip view over 60 s, its playhead and view held between passes.
fn ruler() -> (Fixture, Rc<RefCell<TimeView>>) {
    let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, POINTS_PER_SECOND)));
    let shown = view.clone();
    let playhead = Rc::new(RefCell::new(Tick::ZERO));
    let mut fixture = Fixture::new(move |ui| {
        let (mut view, mut playhead) = (shown.borrow_mut(), playhead.borrow_mut());
        let format = TimeFormat::timecode(FrameRate::FPS_30);
        TimelineView::new("Time", Bind::bound(&mut *view), format, Tick::from_seconds_f64(60.0)).strip().show(ui, |ui, _| {
            TimelineRuler::new("Time ruler", Bind::bound(&mut *playhead)).show(ui);
        });
    });
    fixture.room(vec2(600.0, 120.0));
    fixture.settle();
    (fixture, view)
}

/// Turns the wheel up over `at` and lets the zoom ease to its end.
fn wheel_at(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::wheel(20.0)]);
    fixture.idle(60);
}

#[trial]
fn a_wheel_over_the_ruler_zooms_the_timeline_about_the_pointer() {
    let (mut fixture, view) = ruler();
    let rect = fixture.by_label("Time ruler").expect("the ruler").rect;
    let at = rect.left_center() + vec2(rect.width() / 3.0, 0.0);
    let under = |view: &TimeView| view.time_at(at.x, rect.left()).seconds();
    let before = under(&view.borrow());
    wheel_at(&mut fixture, at);
    let zoomed = *view.borrow();
    assert!(zoomed.points_per_second > POINTS_PER_SECOND, "the wheel zoomed in: {} points a second", zoomed.points_per_second);
    assert!((under(&zoomed) - before).abs() < 0.05, "the time under the pointer stayed: {before} s, then {} s", under(&zoomed));

    // A click focuses the ruler (and scrubs); the wheel still zooms.
    fixture.click_at(at);
    let focused = view.borrow().points_per_second;
    wheel_at(&mut fixture, at);
    assert!(view.borrow().points_per_second > focused, "the focused ruler passed the wheel to the view");
}

/// A monitor's ruler draws its playhead as the head alone: no line rises from the head through the marker row above
/// it.
#[trial]
fn nothing_rises_above_a_monitor_rulers_playhead_head() {
    let playhead_at = Tick::from_seconds_f64(10.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let mut playhead = playhead_at;
        let format = TimeFormat::timecode(FrameRate::FPS_30);
        TimelineView::new("Time", Bind::bound(&mut view), format, Tick::from_seconds_f64(60.0)).strip().show(ui, |ui, _| {
            with_env(
                ui,
                |env| {
                    env.values.set(MarkerPlacement::InRuler);
                },
                |ui| {
                    TimelineRuler::new("Time ruler", Bind::bound(&mut playhead)).look(RulerLook::Monitor).show(ui);
                },
            );
        });
    });
    fixture.room(vec2(600.0, 120.0));
    fixture.settle();
    let ruler = fixture.by_label("Time ruler").expect("the ruler").rect;
    let x = ruler.left() + (10.0 * POINTS_PER_SECOND) as f32;
    let shapes = fixture.frame_shapes();
    // The head is the one shape across the playhead wider than a line and narrower than the ruler's own fill.
    let heads: Vec<Rect> = shapes
        .iter()
        .map(|shape| shape.visual_bounding_rect())
        .filter(|bounds| bounds.min.x < x && bounds.max.x > x && bounds.width() > 4.0 && bounds.width() < ruler.width() / 4.0)
        .collect();
    let head = *heads.first().expect("the playhead's head");
    assert!(ruler.top() < head.top() - 1.0, "the ruler has room above the head: {ruler:?}, {head:?}");
    let rising: Vec<Rect> = shapes
        .iter()
        .map(|shape| shape.visual_bounding_rect())
        .filter(|bounds| bounds.width() < 2.0 && (bounds.center().x - x).abs() < 1.0 && bounds.top() < head.top() - 0.5)
        .collect();
    assert!(rising.is_empty(), "a line rises above the playhead's head at {head:?}: {rising:?}");
}

/// A strip fitted from frame 0 leaves room before it: the playhead's head and a marker's flag at frame 0 are drawn
/// whole, inside the clip of the strip they stand in, not cut in half at its start edge.
#[trial]
fn a_fitted_strips_frame_zero_head_and_flag_are_drawn_whole() {
    let markers = vec![Marker { id: MarkerId(1), start: Tick::ZERO, name: "Start".into(), ..Marker::default() }];
    let mut fixture = Fixture::new(move |ui| {
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let (mut playhead, mut fitted) = (Tick::ZERO, true);
        let format = TimeFormat::timecode(FrameRate::FPS_30);
        TimelineView::new("Time", Bind::bound(&mut view), format, secs(20.0)).strip().fitted(Bind::bound(&mut fitted)).fit_origin(Tick::ZERO).show(
            ui,
            |ui, _| {
                MarkerStrip::new("Markers", &markers).show(ui);
                TimelineRuler::new("Time ruler", Bind::bound(&mut playhead)).look(RulerLook::Monitor).show(ui);
            },
        );
    });
    fixture.room(vec2(600.0, 120.0));
    fixture.settle();
    let ruler = fixture.by_label("Time ruler").expect("the ruler").rect;
    // The head and the flag: filled marks wider than a line and narrower than a quarter of the strip, at its start.
    let marks: Vec<(Rect, Rect)> = fixture
        .frame_clipped_shapes()
        .into_iter()
        .map(|(clip, shape)| (clip, shape.visual_bounding_rect()))
        .filter(|(_, bounds)| bounds.width() > 4.0 && bounds.width() < ruler.width() / 4.0 && bounds.min.x < ruler.left() + 16.0)
        .collect();
    assert!(marks.len() >= 2, "the head and the flag stand at the strip's start: {marks:?}");
    for (clip, bounds) in marks {
        assert!(bounds.min.x >= clip.min.x - 0.5 && bounds.max.x <= clip.max.x + 0.5, "a mark at frame 0 {bounds:?} runs past its clip {clip:?}");
    }
}

#[trial]
fn split_edit_marks_sit_under_the_tick_labels_video_above_audio() {
    let mut fixture = Fixture::new(|ui| {
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let mut playhead = Tick::ZERO;
        let marks = SplitMarks { video_in: Some(Tick::from_seconds_f64(2.0)), audio_in: Some(Tick::from_seconds_f64(2.0)), ..Default::default() };
        let format = TimeFormat::timecode(FrameRate::FPS_30);
        TimelineView::new("Time", Bind::bound(&mut view), format, Tick::from_seconds_f64(60.0)).strip().show(ui, |ui, _| {
            TimelineRuler::new("Time ruler", Bind::bound(&mut playhead)).split_marks(marks).show(ui);
        });
    });
    fixture.room(vec2(600.0, 120.0));
    fixture.settle();
    let ruler = fixture.by_label("Time ruler").expect("the ruler").rect;
    let video = fixture.by_label("Split V In").expect("the video mark").rect;
    let audio = fixture.by_label("Split A In").expect("the audio mark").rect;
    for (name, mark) in [("video", video), ("audio", audio)] {
        assert!(ruler.contains_rect(mark), "the {name} mark {mark:?} stays inside the ruler {ruler:?}");
        // The tick labels take the line above the marks.
        assert!(mark.top() >= ruler.center().y, "the {name} mark {mark:?} sits under the tick labels of {ruler:?}");
    }
    assert!(video.center().y < audio.center().y, "the video mark {video:?} sits above the audio mark {audio:?}");
}

fn secs(s: f64) -> Tick {
    Tick::from_seconds_f64(s)
}

/// The height of a label line the tick trial lays its ladder out for: the ruler's caption line in the suite's theme.
fn label_line() -> f32 {
    craft_ui::testing::style::tokens(Mode::Dark, Contrast::Standard).typography.get(TypeRole::Caption).line_height
}

/// The width of the view the tick trial lays ticks over.
const WIDTH: f32 = 600.0;

/// The tick stride is the same all along the ruler at every rate and zoom, the labels stand on whole label steps that
/// are whole numbers of tick steps, and a damaged rate or zoom still gives such strides (or no ticks) without a panic.
#[trial]
fn labels_fall_on_ticks_at_every_rate_and_zoom_even_damaged_ones() {
    let line = label_line();
    let damaged = [FrameRate { num: 0, den: 1 }, FrameRate { num: -24, den: 1 }, FrameRate { num: 24, den: 0 }];
    for rate in FrameRate::COMMON.into_iter().chain(damaged) {
        let mut labelled = false;
        for frame_points in [0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 8.0, 20.0, 400.0] {
            let points_per_second = frame_points * rate.sane().as_f64();
            let axis = TimeAxis::new(TimeView::new(secs(7.3), points_per_second), TimeFormat::timecode(rate), secs(3600.0));
            let ticks = ruler_ticks(&axis, WIDTH, ruler_ladder(rate.sane().timecode_base(), line));
            let what = format!("{rate:?} at {frame_points} pt a frame");
            assert!(ticks.len() >= 2, "{what}: the view holds ticks");
            let frames: Vec<i64> = ticks.iter().map(|tick| rate.frame_at(tick.at)).collect();
            let stride = frames[1] - frames[0];
            assert!(stride >= 1, "{what}: the ticks go forward, {frames:?}");
            assert!(frames.windows(2).all(|pair| pair[1] - pair[0] == stride), "{what}: one tick stride, {frames:?}");
            let labels: Vec<i64> = ticks.iter().zip(&frames).filter(|(tick, _)| tick.label.is_some()).map(|(_, frame)| *frame).collect();
            labelled |= !labels.is_empty();
            if let [first, second, ..] = labels[..] {
                let step = second - first;
                assert!(labels.windows(2).all(|pair| pair[1] - pair[0] == step), "{what}: one label stride, {labels:?}");
                assert_eq!(step % stride, 0, "{what}: a label step is whole tick steps, ticks {stride}, labels {step}");
                assert!(labels.iter().all(|frame| frame % step == 0), "{what}: the labels stand on whole label steps, {labels:?}");
                let gap = step as f64 * frame_points;
                assert!(
                    gap >= stride as f64 * frame_points && gap > f64::from(line),
                    "{what}: labels {gap} pt apart, no closer than ticks, wider than a line"
                );
            }
        }
        assert!(labelled, "{rate:?}: some zoom labels the ruler");
    }
    // A damaged zoom draws no ticks rather than a ruler of nonsense.
    for points_per_second in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        let axis = TimeAxis::new(TimeView::new(secs(1.0), points_per_second), TimeFormat::timecode(FrameRate::FPS_24), secs(60.0));
        assert!(ruler_ticks(&axis, WIDTH, ruler_ladder(24, line)).is_empty(), "{points_per_second} pt a second gives no ticks");
    }
    // A rate the ladder cannot multiply still gives strides that divide.
    let (tick, label) = ruler_ladder(i64::MAX, line).steps(1.0);
    assert!(tick >= 1 && label >= 1 && label % tick == 0, "an unrepresentable rate: tick {tick}, label {label}");
}

/// What a ruler trial sets up: the look, the marks, the work area and where the playhead starts.
#[derive(Clone, Copy, Default)]
struct Setup {
    look: RulerLook,
    in_out: (Option<Tick>, Option<Tick>),
    /// The marks are drawn but not dragged.
    in_out_fixed: bool,
    in_out_body_movable: Option<bool>,
    work_area: Option<TimeRange>,
    playhead: Tick,
    /// A time the scrub snaps to, with Snap on.
    snap: Option<Tick>,
    /// A time the playhead alone snaps to ([`TimelineRuler::scrub_snap`]): its list holds no entry for the playhead.
    scrub_snap: Option<Tick>,
    /// The view's points a second, [`POINTS_PER_SECOND`] when not given.
    zoom: Option<f64>,
    /// The spans a press with these mods sweeps.
    sweeps: &'static [(Mods, RulerSpan)],
    /// A beat grid, with the given snapping policy for sweeps.
    sweep_grid: Option<SweepSnap>,
}

/// What the ruler reported, in the order of the passes.
#[derive(Default)]
struct Seen {
    playhead: Vec<craft_behavior::EditEvent<Tick>>,
    context: Vec<Tick>,
    work_area: Vec<DragEvent<TimeRange>>,
    in_out: Vec<DragEvent<InOutDrag>>,
    sweep_click: Vec<(RulerSpan, Tick)>,
}

/// A ruler as `Setup` gives inside a strip view over 60 s at 30 fps, its playhead bound and its reports kept; with
/// `rerun` set each frame runs a second pass.
struct Ruler {
    fixture: Fixture,
    playhead: Rc<RefCell<Tick>>,
    seen: Rc<RefCell<Seen>>,
    rerun: Rc<Cell<bool>>,
    in_out_body_movable: Rc<Cell<Option<bool>>>,
}

fn ruler_with(setup: Setup) -> Ruler {
    let playhead = Rc::new(RefCell::new(setup.playhead));
    let seen = Rc::new(RefCell::new(Seen::default()));
    let rerun = Rc::new(Cell::new(false));
    let (bound, report, again) = (playhead.clone(), seen.clone(), rerun.clone());
    let in_out_body_movable = Rc::new(Cell::new(setup.in_out_body_movable));
    let body_movable = in_out_body_movable.clone();
    let mut view = TimeView::new(Tick::ZERO, setup.zoom.unwrap_or(POINTS_PER_SECOND));
    let mut fixture = Fixture::new(move |ui| {
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the pass again");
        }
        let mut playhead = bound.borrow_mut();
        let format = TimeFormat::timecode(FrameRate::FPS_30);
        TimelineView::new("Time", Bind::bound(&mut view), format, secs(60.0)).strip().show(ui, |ui, _| {
            let mut targets = SnapTargets::new();
            // the playhead is one of the app's targets, as the panel lists it
            targets.push(*playhead);
            targets.extend(setup.snap);
            if setup.sweep_grid.is_some() {
                targets.grid(std::sync::Arc::new(super::grid::Meter::new(secs(1.0), 4)));
            }
            let mut scrub_targets = SnapTargets::new();
            scrub_targets.extend(setup.scrub_snap);
            let ruler = TimelineRuler::new("Time ruler", Bind::bound(&mut *playhead))
                .look(setup.look)
                .in_out(setup.in_out)
                .in_out_fixed(setup.in_out_fixed)
                .automation_key("ruler")
                .playhead_key("source.playhead")
                .range_keys("source.range.in", "source.range.out")
                .range_body_key("source.range.body")
                .sweeps(setup.sweeps);
            let ruler = match body_movable.get() {
                Some(movable) => ruler.in_out_body_movable(movable),
                None => ruler,
            };
            let ruler = match setup.sweep_grid {
                Some(grid) => ruler.snap(&targets).sweep_snap(grid),
                None if setup.snap.is_some() => ruler.snap(&targets),
                None => ruler,
            };
            let ruler = if setup.scrub_snap.is_some() { ruler.scrub_snap(&scrub_targets, true) } else { ruler };
            let ruler = match setup.work_area {
                Some(area) => ruler.work_area(area),
                None => ruler,
            };
            let out = ruler.show(ui);
            let mut seen = report.borrow_mut();
            seen.playhead.extend(out.playhead.events);
            seen.context.extend(out.context);
            seen.work_area.extend(out.work_area);
            seen.in_out.extend(out.in_out);
            seen.sweep_click.extend(out.sweep_click);
        });
    });
    fixture.room(vec2(600.0, 120.0));
    fixture.settle();
    Ruler { fixture, playhead, seen, rerun, in_out_body_movable }
}

/// Asks assistive technology's `SetValue` of the node keyed `key`.
fn ask(rig: &mut Ruler, key: &str, value: f64) {
    let node = *rig.fixture.tree().find_key(key).first().expect("the part has a node");
    let target = rig.fixture.target(node).expect("the node has bounds");
    rig.fixture.access(AccessActionKind::SetValue(value), &target).settle();
}

/// The playhead goes to the frame nearest the time asked for, inside the sequence, from the ruler's node and its head's.
#[trial]
fn a_set_value_request_moves_the_playhead_to_a_frame() {
    // The head has a node of its own between marks.
    let in_out = (Some(secs(2.0)), Some(secs(6.0)));
    let mut rig = ruler_with(Setup { look: RulerLook::Monitor, in_out, playhead: secs(4.0), zoom: Some(8.0), ..Setup::default() });
    let node = rig.fixture.tree().find_key("ruler")[0];
    let ruler = rig.fixture.target(node).expect("the ruler");
    for (asked, expected) in [(900.0, secs(60.0)), (-2.0, Tick::ZERO), (7.51, FrameRate::FPS_30.tick_of(225))] {
        rig.fixture.access(AccessActionKind::SetValue(asked), &ruler).settle();
        assert_eq!(*rig.playhead.borrow(), expected, "{asked}");
    }
    ask(&mut rig, "source.playhead", 3.0);
    assert_eq!(*rig.playhead.borrow(), secs(3.0), "the head's node sets the playhead too");

    rig.seen.borrow_mut().playhead.clear();
    ask(&mut rig, "source.playhead", 3.01);
    assert!(rig.seen.borrow().playhead.is_empty(), "the request snaps to the current frame");
}

/// The work area's bar moves it and its ends resize it: one `Set` each, on frames, a frame long at least and inside the
/// range the node declares. A request during a drag is dropped.
#[trial]
fn a_set_value_request_moves_and_resizes_the_work_area() {
    let area = TimeRange::from_bounds(secs(2.0), secs(6.0));
    let mut rig = ruler_with(Setup { work_area: Some(area), ..Setup::default() });
    rig.rerun.set(true);
    let frame = |at: i64| FrameRate::FPS_30.tick_of(at);
    for (key, asked, expected) in [
        ("ruler.workBar", 10.01, Some((frame(300), frame(420)))),
        ("ruler.workBar", 99.0, Some((secs(56.0), secs(60.0)))),
        ("ruler.workBar", 2.0, None),
        ("ruler.workStart", 3.0, Some((secs(3.0), secs(6.0)))),
        ("ruler.workStart", 30.0, Some((frame(179), secs(6.0)))),
        ("ruler.workEnd", 8.0, Some((secs(2.0), secs(8.0)))),
        ("ruler.workEnd", 0.0, Some((secs(2.0), frame(61)))),
    ] {
        rig.seen.borrow_mut().work_area.clear();
        ask(&mut rig, key, asked);
        let expected: Vec<_> = expected.into_iter().map(|(from, to)| DragEvent::Set(TimeRange::from_bounds(from, to))).collect();
        assert_eq!(rig.seen.borrow().work_area, expected, "{key} {asked}");
    }

    let end = rig.fixture.tree().find_key("ruler.workEnd")[0];
    let end = rig.fixture.target(end).expect("the end is shown").center();
    rig.fixture.drag_hold_at(end, vec2(20.0, 0.0));
    rig.seen.borrow_mut().work_area.clear();
    ask(&mut rig, "ruler.workStart", 0.0);
    assert!(rig.seen.borrow().work_area.iter().all(|event| !matches!(event, DragEvent::Set(_))), "{:?}", rig.seen.borrow().work_area);
}

/// A work area that ends off the frame grid keeps a frame's length as its start goes to its end, by a request or a drag.
#[trial]
fn a_work_area_off_the_frame_grid_keeps_a_frames_length() {
    let area = TimeRange::from_bounds(secs(2.0), secs(6.02));
    let frame = FrameRate::FPS_30.frame_duration();
    let shortest = TimeRange::from_bounds(area.end() - frame, area.end());
    let mut rig = ruler_with(Setup { work_area: Some(area), ..Setup::default() });
    ask(&mut rig, "ruler.workStart", 30.0);
    assert_eq!(rig.seen.borrow().work_area, [DragEvent::Set(shortest)]);

    let start = rig.fixture.tree().find_key("ruler.workStart")[0];
    let start = rig.fixture.target(start).expect("the start is shown").center();
    rig.fixture.drag_at(start, vec2(8.0 * POINTS_PER_SECOND as f32, 0.0));
    assert_eq!(rig.seen.borrow().work_area.last(), Some(&DragEvent::Commit(shortest)));
}

/// The marked range's band and ends report the same `Set`s, naming what moved.
#[trial]
fn a_set_value_request_moves_the_marked_range_and_its_ends() {
    let marks = (Some(secs(2.0)), Some(secs(6.0)));
    let mut rig = ruler_with(Setup { look: RulerLook::Monitor, in_out: marks, playhead: secs(4.0), ..Setup::default() });
    let shown = |rig: &Ruler, key: &str| {
        let node = rig.fixture.tree().find_key(key)[0];
        rig.fixture.tree().numeric_of(node).and_then(|number| number.value).expect("the part has a time")
    };
    let (start, stop) = (shown(&rig, "source.range.in"), shown(&rig, "source.range.out"));
    for (key, grab, asked, expected) in [
        ("source.range.in", RangeGrab::Start, start + 1.0, (start + 1.0, stop)),
        ("source.range.out", RangeGrab::End, stop + 1.0, (start, stop + 1.0)),
        ("source.range.body", RangeGrab::Move, start + 3.0, (start + 3.0, stop + 3.0)),
    ] {
        rig.seen.borrow_mut().in_out.clear();
        ask(&mut rig, key, asked);
        let seen = rig.seen.borrow();
        let [DragEvent::Set(drag)] = &seen.in_out[..] else { panic!("{key}: {:?}", seen.in_out) };
        assert_eq!(drag.grab, grab);
        let (from, to) = (drag.range.start.seconds(), drag.range.end().seconds());
        assert!((from - expected.0).abs() < 1e-3 && (to - expected.1).abs() < 1e-3, "{key}: {from} to {to}, expected {expected:?}");
    }

    let band = rig.fixture.target(rig.fixture.tree().find_key("source.range.body")[0]).expect("the band is shown");
    rig.seen.borrow_mut().in_out.clear();
    rig.in_out_body_movable.set(Some(false));
    rig.fixture.access(AccessActionKind::SetValue(start + 3.0), &band).settle();
    assert!(rig.fixture.tree().find_key("source.range.body").is_empty());
    assert!(rig.seen.borrow().in_out.is_empty(), "the band no longer takes edits");
}

#[trial]
fn a_short_range_end_stays_inside_its_declared_range() {
    let end = secs(60.0);
    let start = end - secs(0.01);
    let out = end - FrameRate::FPS_30.frame_duration();
    let mut work = ruler_with(Setup { work_area: Some(TimeRange::from_bounds(start, end)), zoom: Some(8.0), ..Setup::default() });
    ask(&mut work, "ruler.workEnd", 59.0);
    assert!(work.seen.borrow().work_area.is_empty());

    let mut marked = ruler_with(Setup { look: RulerLook::Monitor, in_out: (Some(start), Some(out)), zoom: Some(8.0), ..Setup::default() });
    ask(&mut marked, "source.range.out", 59.0);
    assert!(marked.seen.borrow().in_out.is_empty());
}

#[trial]
fn a_keyed_ruler_exposes_the_work_area_parts() {
    let rig = ruler_with(Setup { work_area: Some(TimeRange::from_bounds(secs(2.0), secs(6.0))), ..Setup::default() });
    for key in ["ruler.workBar", "ruler.workStart", "ruler.workEnd"] {
        assert_eq!(rig.fixture.tree().find_key(key).len(), 1, "{key}");
    }
}

/// The host's whole keys replace the part keys of the monitor look's marked ends and its body, and name the
/// playhead's head.
#[trial]
fn a_monitor_ruler_takes_the_hosts_keys_for_its_head_and_marked_ends() {
    let rig = ruler_with(Setup { look: RulerLook::Monitor, in_out: (Some(secs(2.0)), Some(secs(6.0))), playhead: secs(4.0), ..Setup::default() });
    let tree = rig.fixture.tree();
    let keys = ["source.playhead", "source.range.in", "source.range.out", "source.range.body"];
    let nodes: Vec<_> = keys.iter().map(|key| tree.find_key(key)).collect();
    for (key, found) in keys.iter().zip(&nodes) {
        assert_eq!(found.len(), 1, "{key}");
    }
    assert!(
        ["ruler.inEnd", "ruler.outEnd", "ruler.inOutBand"].iter().all(|key| tree.find_key(key).is_empty()),
        "the whole keys replace the part keys"
    );
    let left = |at: usize| tree.bounds_of(nodes[at][0]).map(|rect| rect.center().x);
    assert!(left(1) < left(0) && left(0) < left(2), "the head stands between the In and Out ends");
}

/// A monitor's ruler has no labels, so its ticks are short, in two lengths, and stand under the marker lane: none runs
/// the ruler's whole depth, as a timeline ruler's labelled major tick does.
#[trial]
fn a_monitor_rulers_ticks_stay_short_under_the_marker_lane() {
    let tick_heights = |look| {
        let mut rig = ruler_with(Setup { look, playhead: secs(4.25), ..Setup::default() });
        let rect = rig.rect();
        let head = rig.at(secs(4.25), 0.0).x;
        let heights: Vec<f32> = rig
            .fixture
            .frame_shapes()
            .iter()
            .map(egui::Shape::visual_bounding_rect)
            .filter(|bounds| bounds.is_finite() && bounds.width() <= 2.5 && bounds.height() > 0.5 && rect.expand(1.0).contains_rect(*bounds))
            .filter(|bounds| (bounds.center().x - head).abs() > 3.0)
            .map(|bounds| bounds.height())
            .collect();
        (rect.height(), heights)
    };
    let (depth, monitor) = tick_heights(RulerLook::Monitor);
    assert!(!monitor.is_empty(), "the monitor ruler has ticks ({depth} deep)");
    let tallest = monitor.iter().copied().fold(0.0, f32::max);
    let shortest = monitor.iter().copied().fold(f32::INFINITY, f32::min);
    assert!(tallest < depth / 2.0, "no monitor tick rises through the marker lane: {tallest} of {depth}");
    assert!(tallest > shortest, "the monitor ruler keeps two tick lengths");
    let (depth, timeline) = tick_heights(RulerLook::Timeline);
    assert!(timeline.iter().copied().fold(0.0, f32::max) > depth / 2.0, "a timeline ruler's major tick runs deep");
}

impl Ruler {
    fn rect(&self) -> Rect {
        self.fixture.by_label("Time ruler").expect("the ruler").rect
    }

    /// The point over time `t`, `above` points over the ruler's bottom edge.
    fn at(&self, t: Tick, above: f32) -> Pos2 {
        let rect = self.rect();
        pos2(rect.left() + (t.seconds() * POINTS_PER_SECOND) as f32, rect.bottom() - above)
    }

    fn playhead(&self) -> Tick {
        *self.playhead.borrow()
    }

    /// The In/Out drags that ended with a value.
    fn in_out_commits(&self) -> Vec<InOutDrag> {
        self.seen.borrow().in_out.iter().filter_map(|event| if let DragEvent::Commit(drag) = event { Some(drag.clone()) } else { None }).collect()
    }

    fn forget(&self) {
        *self.seen.borrow_mut() = Seen::default();
    }
}

/// Escape during a scrub puts the playhead back where it was before the press, and the release after it changes
/// nothing.
#[trial]
fn escape_during_a_scrub_gives_back_the_time_it_began_at() {
    let began = secs(5.0);
    let mut ruler = ruler_with(Setup { playhead: began, ..Setup::default() });
    let from = ruler.at(secs(10.0), ruler.rect().height() / 2.0);
    ruler.fixture.drag_hold_at(from, vec2(100.0, 0.0));
    assert_ne!(ruler.playhead(), began, "the scrub moved the playhead");
    ruler.fixture.key(Key::Escape, Modifiers::NONE);
    assert_eq!(ruler.playhead(), began, "Escape gave back the time the scrub began at");
    ruler.fixture.release_at(from + vec2(100.0, 0.0));
    assert_eq!(ruler.playhead(), began, "the release after Escape scrubs nothing");
}

/// Time runs left to right on the ruler in either direction of the interface, so Right Arrow steps the playhead to a
/// later frame and Left Arrow to an earlier one, five frames with Shift.
#[trial]
fn the_arrow_keys_step_the_playhead_along_the_ruler_in_either_direction() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut ruler = ruler_with(Setup::default());
        ruler.fixture.direction(direction).settle();
        // A click focuses the ruler and puts the playhead under the pointer.
        let clicked = ruler.at(secs(5.0), ruler.rect().height() / 4.0);
        ruler.fixture.click_at(clicked).settle();
        let from = FrameRate::FPS_30.frame_at(ruler.playhead());
        assert!(from > 5, "{direction:?}: the click moved the playhead: frame {from}");
        for (key, mods, frames) in [
            (Key::ArrowRight, Modifiers::NONE, 1),
            (Key::ArrowLeft, Modifiers::NONE, 0),
            (Key::ArrowLeft, Modifiers::SHIFT, -5),
            (Key::ArrowRight, Modifiers::SHIFT, 0),
        ] {
            ruler.fixture.key(key, mods).settle();
            let at = FrameRate::FPS_30.frame_at(ruler.playhead());
            assert_eq!(at - from, frames, "{direction:?}: {key:?} with {mods:?} steps along the time axis");
        }
    }
}

/// With Snap on, a scrub ends on a target it comes near, and moves freely where none is near, even with the
/// playhead itself among the targets (it used to snap onto its own position and move only in jumps).
#[trial]
fn a_scrub_snaps_to_a_target_in_reach_and_moves_freely_away_from_it() {
    let cut = secs(10.0);
    let mut ruler = ruler_with(Setup { playhead: secs(5.0), snap: Some(cut), ..Setup::default() });
    let y = ruler.rect().height() / 2.0;
    let from = ruler.at(secs(12.0), y);
    ruler.fixture.drag_hold_at(from, ruler.at(cut, y) - from + vec2(3.0, 0.0));
    ruler.fixture.release_at(ruler.at(cut, y) + vec2(3.0, 0.0));
    assert_eq!(ruler.playhead(), cut, "a scrub that ends just past the target lands on it");
    let from = ruler.at(secs(14.0), y);
    ruler.fixture.drag_hold_at(from, vec2(-40.0, 0.0));
    ruler.fixture.release_at(from + vec2(-40.0, 0.0));
    assert!(ruler.playhead() < secs(14.0) && ruler.playhead() > cut, "a scrub far from every target follows the pointer: {:?}", ruler.playhead());
}

/// A sweep can round both ends to the nearest beat while a point target still wins in reach.
#[trial]
fn grid_sweeps_can_choose_nearest_edges_while_scrubs_keep_the_cell_start() {
    let cut = secs(8.25);
    let sweeps: &'static [(Mods, RulerSpan)] = &[(Mods::ALT, RulerSpan::InOut)];
    let mut ruler = ruler_with(Setup { snap: Some(cut), sweeps, sweep_grid: Some(SweepSnap::Nearest), ..Setup::default() });
    let y = ruler.rect().height() / 2.0;
    let from = ruler.at(secs(2.75), y);
    let to = ruler.at(secs(6.75), y);
    ruler.fixture.hold(Modifiers::ALT);
    ruler.fixture.drag_at(from, to - from);
    let range = ruler.in_out_commits().pop().expect("the sweep committed").range;
    assert_eq!(range, TimeRange::from_bounds(secs(3.0), secs(7.0)));

    ruler.forget();
    ruler.fixture.drag_at(from, ruler.at(cut, y) + vec2(2.0, 0.0) - from);
    let range = ruler.in_out_commits().pop().expect("the second sweep committed").range;
    assert_eq!(range.end(), cut, "the nearby cut wins over the grid");

    ruler.fixture.hold(Modifiers::NONE);
    ruler.fixture.click_at(to);
    assert_eq!(ruler.playhead(), secs(6.0), "a plain scrub takes the start of the same cell");
}

/// A press with exactly a sweep's mods sweeps its span from the press to the pointer, snapped as a scrub, and leaves
/// the playhead alone; a plain press still scrubs; a press with the mods released within slop reports where it
/// clicked and sweeps nothing. The sweep's frames run a second pass, which reports nothing again.
#[trial]
fn a_modified_sweep_marks_its_own_range_and_a_click_reports_its_time() {
    let (began, cut, pressed) = (secs(5.0), secs(10.0), secs(12.0));
    let sweeps: &'static [(Mods, RulerSpan)] = &[(Mods::ALT, RulerSpan::WorkArea)];
    let mut ruler = ruler_with(Setup { playhead: began, snap: Some(cut), sweeps, ..Setup::default() });
    let y = ruler.rect().height() / 2.0;
    let commits = |ruler: &Ruler| -> Vec<TimeRange> {
        ruler.seen.borrow().work_area.iter().filter_map(|event| if let DragEvent::Commit(range) = event { Some(*range) } else { None }).collect()
    };

    // Alt-drag from 12 s back to just past the target at 10 s
    let from = ruler.at(pressed, y);
    let to = ruler.at(cut, y) + vec2(3.0, 0.0);
    ruler.rerun.set(true);
    ruler.fixture.hold(Modifiers::ALT);
    ruler.fixture.drag_hold_at(from, to - from);
    ruler.fixture.release_at(to);
    ruler.fixture.hold(Modifiers::NONE);
    ruler.rerun.set(false);
    let swept = commits(&ruler);
    assert_eq!(swept.len(), 1, "one sweep commits once, whatever the passes: {swept:?}");
    assert_eq!(swept[0].start, cut, "the pointer's end snapped onto the target in reach: {:?}", swept[0]);
    assert!((swept[0].end().seconds() - pressed.seconds()).abs() < 0.05, "the range runs back to the press: {:?}", swept[0]);
    assert_eq!(ruler.playhead(), began, "a sweep scrubs nothing");
    assert!(ruler.seen.borrow().sweep_click.is_empty(), "a drag is no click");

    // a plain press is no sweep: it scrubs
    ruler.forget();
    ruler.fixture.advance(1.0);
    let from = ruler.at(secs(14.0), y);
    ruler.fixture.drag_at(from, vec2(-40.0, 0.0));
    assert!(ruler.playhead() > cut && ruler.playhead() < secs(14.0), "a plain press scrubs: {:?}", ruler.playhead());
    assert!(ruler.seen.borrow().work_area.is_empty(), "a plain press sweeps nothing");

    // an Alt click, on the ruler and away from every snap target, reports its time and moves nothing
    ruler.forget();
    ruler.fixture.advance(1.0);
    let scrubbed = ruler.playhead();
    let clicked = secs(7.0);
    assert!(ruler.rect().contains(ruler.at(clicked, y)), "the click lands on the ruler");
    ruler.fixture.hold(Modifiers::ALT);
    ruler.fixture.click_at(ruler.at(clicked, y));
    ruler.fixture.hold(Modifiers::NONE);
    let seen = ruler.seen.borrow();
    assert!(
        matches!(seen.sweep_click[..], [(RulerSpan::WorkArea, at)] if (at.seconds() - clicked.seconds()).abs() < 0.05),
        "the click reports its span and time once: {:?}",
        seen.sweep_click
    );
    assert!(seen.work_area.is_empty(), "a click sweeps no range: {:?}", seen.work_area);
    assert_eq!(*ruler.playhead.borrow(), scrubbed, "an Alt click scrubs nothing");
}

/// The playhead's own targets ([`TimelineRuler::scrub_snap`]) are what it snaps to and hold no entry for the playhead
/// itself. A scrub that has reached one of them stays on it while the pointer stays near: the entry at the playhead's
/// time used to be taken for the playhead's own and left out, which let the playhead go at the next move.
#[trial]
fn a_scrub_stays_on_a_target_of_its_own_it_has_reached() {
    let cut = secs(10.0);
    let mut ruler = ruler_with(Setup { playhead: secs(5.0), scrub_snap: Some(cut), ..Setup::default() });
    let y = ruler.rect().height() / 2.0;
    let from = ruler.at(secs(12.0), y);
    ruler.fixture.drag_hold_at(from, ruler.at(cut, y) - from + vec2(3.0, 0.0));
    assert_eq!(ruler.playhead(), cut, "a scrub that comes to rest just past the target is on it");
    ruler.fixture.release_at(ruler.at(cut, y) + vec2(2.0, 0.0));
    assert_eq!(ruler.playhead(), cut, "one more move near the target leaves the playhead on it");
}

/// A secondary click on the work-area bar reports the time under it for the ruler's menu, as one on the strip does; a
/// primary click there reports none, and neither drags the work area.
#[trial]
fn a_secondary_click_on_the_work_area_bar_reports_the_ruler_context() {
    let mut ruler = ruler_with(Setup { work_area: Some(TimeRange::from_bounds(secs(2.0), secs(10.0))), ..Setup::default() });
    let left = ruler.rect().left();
    let bar = ruler.fixture.by_label("Work Area").expect("the work-area bar").rect;
    let at = bar.center();
    ruler.fixture.frame(vec![pointer::moved(at)]);
    ruler.fixture.frame(vec![pointer::secondary(at, true)]);
    ruler.fixture.frame(vec![pointer::secondary(at, false)]);
    ruler.fixture.frame(Vec::new());
    let under = f64::from(at.x - left) / POINTS_PER_SECOND;
    let context = ruler.seen.borrow().context.last().copied();
    assert!(context.is_some_and(|t| (t.seconds() - under).abs() < 0.05), "the bar reports {context:?} for the menu, the pointer is at {under} s");
    assert!(ruler.seen.borrow().work_area.is_empty(), "a secondary click drags no work area");

    ruler.forget();
    ruler.fixture.advance(1.0);
    ruler.fixture.click_at(at);
    assert!(ruler.seen.borrow().context.is_empty(), "a primary click on the bar asks for no menu");
}

/// The strip has no node of its own (it is the ruler's value), so AccessKit's context-menu action on the ruler's node
/// asks for the ruler's menu, at the playhead, as a secondary click on the strip does at the pointer.
#[trial]
fn the_context_menu_action_on_the_rulers_node_reports_the_ruler_context() {
    let mut ruler = ruler_with(Setup { playhead: secs(4.0), ..Setup::default() });
    let node = ruler.fixture.by_label("Time ruler").expect("the ruler");
    ruler.fixture.access(craft_ui::testing::focus::AccessActionKind::ShowContextMenu, &node).settle();
    let context = ruler.seen.borrow().context.last().copied();
    assert_eq!(context, Some(secs(4.0)), "the ruler asks for its menu at the playhead");
}

/// A work area shorter than a frame: a press at its In end that drags either way keeps the In end at the start and the
/// Out end where it was, so no drag of it reports a time before the start.
#[trial]
fn the_in_end_of_a_work_area_shorter_than_a_frame_stays_at_the_start() {
    let frame = FrameRate::FPS_30.frame_duration();
    let area = TimeRange::new(Tick::ZERO, Tick(frame.0 / 2));
    for by in [60.0, -60.0] {
        let mut ruler = ruler_with(Setup { work_area: Some(area), ..Setup::default() });
        let bar = ruler.fixture.by_label("Work Area").expect("the work-area bar").rect;
        ruler.fixture.drag_at(pos2(bar.left() + bar.width() / 4.0, bar.center().y), vec2(by, 0.0));
        let seen = ruler.seen.borrow();
        assert!(!seen.work_area.is_empty(), "the press at the In end drags the work area");
        for event in &seen.work_area {
            assert!(event.value().is_none_or(|range| *range == area), "a drag of {by} pt keeps the sub-frame work area {area:?}: {event:?}");
        }
    }
}

/// A zoom that is no zoom (none, not a number, infinite) shows the frames and lets no drag across the work-area bar give
/// a work area that is not a span of the timeline.
#[trial]
fn a_zoom_that_is_no_zoom_drags_no_work_area_out_of_the_timeline() {
    let area = TimeRange::from_bounds(secs(2.0), secs(2.09));
    for zoom in [0.0, f64::NAN, f64::INFINITY] {
        let mut ruler = ruler_with(Setup { work_area: Some(area), zoom: Some(zoom), ..Setup::default() });
        let rect = ruler.rect();
        let y = ruler.fixture.by_label("Work Area").map_or(rect.center().y, |bar| bar.rect.center().y);
        for x in [rect.left() + 1.0, rect.left() + 80.0, rect.center().x, rect.right() - 1.0] {
            for by in [60.0, -60.0] {
                ruler.fixture.drag_at(pos2(x, y), vec2(by, 0.0));
                ruler.fixture.advance(1.0);
            }
        }
        for event in &ruler.seen.borrow().work_area {
            assert!(
                event.value().is_none_or(|range| range.start >= Tick::ZERO && range.duration >= Tick::ZERO && range.end() <= secs(60.0)),
                "zoom {zoom}: {event:?}"
            );
        }
    }
}

/// The monitor look: an end drags only where its mark is set and the band only with both set, each by the shared range
/// rule; a click with no drag moves no mark; the playhead's head wins over an end under it and scrubs without editing
/// marks; Escape cancels an end drag.
#[trial]
fn monitor_in_out_ends_drag_only_where_set_and_the_playhead_head_wins() {
    let (mark_in, mark_out) = (secs(4.0), secs(12.0));
    let frame = FrameRate::FPS_30.frame_duration();
    let monitor = |in_out, playhead| ruler_with(Setup { look: RulerLook::Monitor, in_out, playhead, ..Setup::default() });
    let named = |ruler: &Ruler, name: &str| ruler.fixture.tree().keys().into_iter().any(|key| ruler.fixture.tree().name_of(key) == Some(name));

    // In alone: its end and nothing else.
    let mut ruler = monitor((Some(mark_in), None), Tick::ZERO);
    assert!(named(&ruler, "In Point"), "the set In has an end");
    assert!(!named(&ruler, "Out Point") && !named(&ruler, "In to Out"), "no Out end and no band without Out");
    let in_end = ruler.at(mark_in, 2.0);
    ruler.fixture.click_at(in_end);
    assert!(ruler.seen.borrow().in_out.is_empty(), "a click with no drag moves no mark");
    ruler.fixture.advance(1.0);
    ruler.fixture.drag_at(in_end, vec2(40.0, 0.0));
    let commits = ruler.in_out_commits();
    let last = commits.last().expect("the In drag ended with a range");
    assert_eq!(last.grab, RangeGrab::Start, "the press took the In end");
    assert!(last.range.start > mark_in, "the In end moved later: {last:?}");
    ruler.forget();
    ruler.fixture.advance(1.0);
    ruler.fixture.drag_at(ruler.at(secs(8.0), 2.0), vec2(40.0, 0.0));
    assert!(
        ruler.seen.borrow().in_out.iter().all(|event| event.value().is_none_or(|drag| drag.grab != RangeGrab::Move)),
        "no band moves with Out unset"
    );

    // Both set: the band moves both, keeping the span.
    let mut ruler = monitor((Some(mark_in), Some(mark_out)), Tick::ZERO);
    assert!(named(&ruler, "In Point") && named(&ruler, "Out Point") && named(&ruler, "In to Out"), "both ends and the band");
    let span = TimeRange::from_bounds(mark_in, mark_out + frame);
    ruler.fixture.drag_at(ruler.at(secs((mark_in.seconds() + mark_out.seconds()) / 2.0), 2.0), vec2(40.0, 0.0));
    let commits = ruler.in_out_commits();
    let last = commits.last().expect("the band drag ended with a range");
    assert_eq!(last.grab, RangeGrab::Move, "the press took the band");
    assert!(last.range.start > span.start && last.range.duration == span.duration, "the band moved whole: {last:?} from {span:?}");

    // Escape during an end drag cancels it.
    ruler.forget();
    ruler.fixture.advance(1.0);
    let out_end = ruler.at(span.end(), 2.0);
    ruler.fixture.drag_hold_at(out_end, vec2(40.0, 0.0));
    assert!(!ruler.seen.borrow().in_out.is_empty(), "the Out end drag runs");
    ruler.fixture.key(Key::Escape, Modifiers::NONE);
    ruler.fixture.release_at(out_end + vec2(40.0, 0.0));
    assert!(ruler.seen.borrow().in_out.iter().any(|event| matches!(event, DragEvent::Cancel)), "Escape cancelled the drag");
    assert!(ruler.in_out_commits().is_empty(), "the cancelled drag commits nothing");

    // The head over an end: the press scrubs and edits no mark, at In and at the band's Out end.
    for (under, by) in [(mark_in, 40.0), (span.end(), -40.0)] {
        let mut ruler = monitor((Some(mark_in), Some(mark_out)), under);
        ruler.fixture.drag_at(ruler.at(under, 2.0), vec2(by, 0.0));
        assert!(ruler.seen.borrow().in_out.is_empty(), "the head took the press over the end at {under:?}");
        assert!((ruler.playhead() > under) == (by > 0.0) && ruler.playhead() != under, "the head scrubbed from {under:?} to {:?}", ruler.playhead());
    }
}

#[trial]
fn a_nonmovable_monitor_range_body_scrubs_and_keeps_both_ends_editable() {
    let (mark_in, mark_out) = (secs(4.0), secs(12.0));
    let frame = FrameRate::FPS_30.frame_duration();
    let setup = Setup { look: RulerLook::Monitor, in_out: (Some(mark_in), Some(mark_out)), ..Setup::default() };
    let mut default = ruler_with(setup);
    let body_at = secs(8.0);
    let body = default.at(body_at, 2.0);
    default.fixture.frame(vec![pointer::moved(body)]);
    assert_eq!(default.fixture.cursor_icon(), egui::CursorIcon::Grab);
    assert_eq!(default.fixture.tree().find_key("source.range.body").len(), 1);

    let mut ruler = ruler_with(Setup { in_out_body_movable: Some(false), ..setup });
    let body = ruler.at(body_at, 2.0);
    ruler.fixture.frame(vec![pointer::moved(body)]);
    assert_ne!(ruler.fixture.cursor_icon(), egui::CursorIcon::Grab);
    assert!(ruler.fixture.tree().find_key("source.range.body").is_empty());
    ruler.fixture.click_at(body);
    assert!(ruler.playhead() > mark_in && ruler.playhead() < mark_out, "clicking the body sought inside the marks");
    ruler.fixture.advance(1.0);
    let drag_at = secs(9.0);
    let from = ruler.at(drag_at, 2.0);
    ruler.fixture.drag_at(from, vec2(40.0, 0.0));
    assert!(ruler.playhead() > drag_at, "dragging the body scrubbed past its press");
    assert!(ruler.seen.borrow().in_out.is_empty(), "the body emitted no range gesture");

    for (key, time, grab) in [("source.range.in", mark_in, RangeGrab::Start), ("source.range.out", mark_out + frame, RangeGrab::End)] {
        assert_eq!(ruler.fixture.tree().find_key(key).len(), 1, "{key}");
        ruler.forget();
        let end = ruler.at(time, 2.0);
        ruler.fixture.drag_at(end, vec2(40.0, 0.0));
        let commits = ruler.in_out_commits();
        let drag = commits.last().expect("the endpoint committed its drag");
        assert_eq!(drag.grab, grab);
    }
}

#[trial]
fn turning_off_monitor_range_body_move_cancels_a_held_drag() {
    for release_immediately in [false, true] {
        let mut ruler = ruler_with(Setup { look: RulerLook::Monitor, in_out: (Some(secs(4.0)), Some(secs(12.0))), ..Setup::default() });
        let from = ruler.at(secs(8.0), 2.0);
        let delta = vec2(40.0, 0.0);
        ruler.fixture.drag_hold_at(from, delta);
        assert!(ruler.seen.borrow().in_out.iter().any(|event| matches!(event, DragEvent::Begin(drag) if drag.grab == RangeGrab::Move)));
        ruler.forget();

        ruler.in_out_body_movable.set(Some(false));
        if !release_immediately {
            ruler.fixture.frame(Vec::new());
            assert!(matches!(ruler.seen.borrow().in_out.as_slice(), [DragEvent::Cancel]));
        }
        ruler.fixture.release_at(from + delta);
        assert!(matches!(ruler.seen.borrow().in_out.as_slice(), [DragEvent::Cancel]), "the body cancelled exactly once without a commit");
        assert_eq!(ruler.playhead(), Tick::ZERO, "the cancelled drag did not turn into a scrub");
    }
}

/// Fixed marks (a subclip's range): a drag that starts on the In end scrubs the playhead from there and edits no mark.
#[trial]
fn a_press_on_a_fixed_in_end_scrubs_and_edits_no_mark() {
    let (mark_in, mark_out) = (secs(4.0), secs(12.0));
    let mut ruler = ruler_with(Setup { look: RulerLook::Monitor, in_out: (Some(mark_in), Some(mark_out)), in_out_fixed: true, ..Setup::default() });
    ruler.fixture.drag_at(ruler.at(mark_in, 2.0), vec2(40.0, 0.0));
    assert!(ruler.seen.borrow().in_out.is_empty(), "a fixed In end takes no drag");
    assert!(ruler.playhead() > mark_in, "the press scrubbed the playhead past the In end: {:?}", ruler.playhead());
}

/// A marker strip over `markers` inside a strip view, its edits kept; with `rerun` set each frame runs a second pass.
struct Strip {
    fixture: Fixture,
    edits: Rc<RefCell<Vec<MarkerEdit>>>,
    rerun: Rc<Cell<bool>>,
    /// Each strip output's held context marker, with the pass that showed it.
    context_held: Rc<RefCell<Vec<HeldContext>>>,
}

/// A pass index and the context marker the strip held in it.
type HeldContext = (usize, Option<MarkerId>);

fn strip(markers: Vec<Marker>) -> Strip {
    let edits = Rc::new(RefCell::new(Vec::new()));
    let rerun = Rc::new(Cell::new(false));
    let context_held = Rc::new(RefCell::new(Vec::new()));
    let (kept, again, contexts) = (edits.clone(), rerun.clone(), context_held.clone());
    let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
    let mut fixture = Fixture::new(move |ui| {
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the pass again");
        }
        let format = TimeFormat::timecode(FrameRate::FPS_30);
        TimelineView::new("Time", Bind::bound(&mut view), format, secs(60.0)).strip().show(ui, |ui, _| {
            let out = MarkerStrip::new("Markers", &markers).show(ui);
            contexts.borrow_mut().push((ui.ctx().current_pass_index(), out.context_held));
            kept.borrow_mut().extend(out.edits);
        });
    });
    fixture.room(vec2(600.0, 120.0));
    fixture.settle();
    Strip { fixture, edits, rerun, context_held }
}

/// Assistive technology sets where a marker ends, from its start on, as one `Set`; a fixed marker offers no value to set,
/// nor does a read-only strip.
#[trial]
fn a_set_value_request_on_a_marker_end_sets_its_length() {
    let duration = Rc::new(Cell::new(secs(3.0)));
    let length = duration.clone();
    let spans = Rc::new(RefCell::new(Vec::new()));
    let (fixed, read_only) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let (seen, holds, frozen) = (spans.clone(), fixed.clone(), read_only.clone());
    let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
    let mut fixture = Fixture::new(move |ui| {
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), secs(60.0)).strip().show(ui, |ui, _| {
            let markers = [Marker { id: MarkerId(2), start: secs(2.0), duration: length.get(), name: "Swell".into(), ..Marker::default() }];
            let fixed: &[MarkerId] = if holds.get() { &[MarkerId(2)] } else { &[] };
            let out = MarkerStrip::new("Markers", &markers).fixed(fixed).read_only(frozen.get()).automation_key("markers").show(ui);
            seen.borrow_mut().extend(out.span);
        });
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let end = fixture.tree().find_key("markers.markerEnd.2")[0];
    let target = fixture.target(end).expect("the end is shown");
    for (asked, expected) in [(9.5, Some(7.5)), (0.0, Some(0.0)), (99.0, Some(58.0)), (5.0, None)] {
        spans.borrow_mut().clear();
        fixture.access(AccessActionKind::SetValue(asked), &target).settle();
        let lengths: Vec<_> = spans
            .borrow()
            .iter()
            .map(|event| match event {
                craft_behavior::EditEvent::Set { after, .. } => (after.start, after.duration),
                other => panic!("{asked}: {other:?}"),
            })
            .collect();
        assert_eq!(lengths, expected.map(|length| (secs(2.0), secs(length))).into_iter().collect::<Vec<_>>(), "{asked}");
    }
    for state in [&fixed, &read_only] {
        state.set(true);
        fixture.settle();
        assert!(!fixture.tree().declares_key(end, Declared::SetValue));
        spans.borrow_mut().clear();
        fixture.access(AccessActionKind::SetValue(9.5), &target).settle();
        assert!(spans.borrow().is_empty(), "{:?}", spans.borrow());
        state.set(false);
    }
    for length in [Tick::ZERO, secs(-1.0)] {
        duration.set(secs(3.0));
        fixture.settle();
        assert!(fixture.tree().declares_key(end, Declared::SetValue));
        spans.borrow_mut().clear();
        duration.set(length);
        fixture.access(AccessActionKind::SetValue(9.5), &target).settle();
        assert!(spans.borrow().is_empty(), "{:?}", spans.borrow());
        assert!(fixture.tree().find_key("markers.markerEnd.2").is_empty());
    }
}

/// The end of a marker that left the view while the button is held on it keeps its press, and takes no request.
#[trial]
fn a_held_marker_end_that_left_the_view_takes_no_set_value() {
    let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, POINTS_PER_SECOND)));
    let spans = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (view.clone(), spans.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut view = shown.borrow_mut();
        TimelineView::new("Time", Bind::bound(&mut *view), TimeFormat::timecode(FrameRate::FPS_30), secs(60.0)).strip().show(ui, |ui, _| {
            let markers = [Marker { id: MarkerId(2), start: secs(2.0), duration: secs(3.0), name: "Swell".into(), ..Marker::default() }];
            seen.borrow_mut().extend(MarkerStrip::new("Markers", &markers).automation_key("markers").show(ui).span);
        });
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let end = fixture.target(fixture.tree().find_key("markers.markerEnd.2")[0]).expect("the end is shown");
    fixture.press(&end);
    *view.borrow_mut() = TimeView::new(secs(20.0), POINTS_PER_SECOND);
    fixture.idle(1);
    fixture.access(AccessActionKind::SetValue(9.5), &end);
    assert!(spans.borrow().is_empty(), "the hidden end takes no request: {:?}", spans.borrow());
}

#[trial]
fn sending_a_marker_its_reported_end_keeps_its_exact_time() {
    let origin = secs(40_000.0);
    let markers = [Marker { id: MarkerId(2), start: origin, duration: secs(3.0) + Tick(1), name: "Swell".into(), ..Marker::default() }];
    let spans = Rc::new(RefCell::new(Vec::new()));
    let seen = spans.clone();
    let mut view = TimeView::new(origin, POINTS_PER_SECOND);
    let mut fixture = Fixture::new(move |ui| {
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), origin + secs(60.0)).strip().show(ui, |ui, _| {
            let out = MarkerStrip::new("Markers", &markers).automation_key("markers").show(ui);
            seen.borrow_mut().extend(out.span);
        });
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let end = fixture.tree().find_key("markers.markerEnd.2")[0];
    let target = fixture.target(end).expect("the end is shown");
    let shown = fixture.tree().numeric_of(end).and_then(|number| number.value).expect("the marker end has a time");
    assert_ne!(secs(shown), origin + secs(3.0) + Tick(1), "the number rounds the end");
    fixture.access(AccessActionKind::SetValue(shown), &target).settle();
    assert!(spans.borrow().is_empty());
}

/// A marker with a length keys its end, and a drag of the end sets the length from the start, which stays.
#[trial]
fn dragging_a_marker_end_sets_its_length_and_keeps_its_start() {
    let markers = vec![Marker { id: MarkerId(2), start: secs(2.0), duration: secs(3.0), name: "Swell".into(), ..Marker::default() }];
    let spans = Rc::new(RefCell::new(Vec::new()));
    let seen = spans.clone();
    let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
    let mut fixture = Fixture::new(move |ui| {
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), secs(60.0)).strip().show(ui, |ui, _| {
            let out = MarkerStrip::new("Markers", &markers).automation_key("markers").show(ui);
            seen.borrow_mut().extend(out.span);
        });
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let end = fixture.tree().find_key("markers.markerEnd.2");
    assert_eq!(end.len(), 1, "the end is keyed under the strip");
    let end = fixture.target(end[0]).expect("the end is shown");
    let delta = vec2(2.0 * POINTS_PER_SECOND as f32, 0.0);
    fixture.drag_hold_at(end.center(), delta);
    assert!(spans.borrow().iter().any(|event| matches!(event, craft_behavior::EditEvent::Begin { .. })));
    fixture.access(AccessActionKind::SetValue(9.5), &end).settle();
    fixture.release_at(end.center() + delta).settle();
    assert!(spans.borrow().iter().all(|event| !matches!(event, craft_behavior::EditEvent::Set { .. })));
    let committed = spans.borrow().iter().rev().find_map(|event| match event {
        craft_behavior::EditEvent::Commit { after, .. } => Some(*after),
        _ => None,
    });
    let span = committed.expect("the end drag commits");
    assert_eq!(span.start, secs(2.0), "the start stays");
    assert!(span.duration > secs(3.0), "the length grew: {:?}", span.duration);
}

/// A right-click on a marker's end opens the marker's menu, as one on its flag does.
#[trial]
fn a_right_click_on_a_marker_end_opens_its_markers_menu() {
    let markers = vec![Marker { id: MarkerId(4), start: secs(2.0), duration: secs(3.0), name: "Swell".into(), ..Marker::default() }];
    let contexts = Rc::new(RefCell::new(Vec::new()));
    let seen = contexts.clone();
    let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
    let mut fixture = Fixture::new(move |ui| {
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), secs(60.0)).strip().show(ui, |ui, _| {
            let out = MarkerStrip::new("Markers", &markers).automation_key("markers").show(ui);
            seen.borrow_mut().extend(out.context);
        });
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let end = fixture.tree().find_key("markers.markerEnd.4");
    let at = fixture.tree().bounds_of(end[0]).expect("the end's bounds").center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]).settle();
    assert_eq!(contexts.borrow().last().copied(), Some(MarkerId(4)), "the end's right-click asks for its marker's menu");
}

/// A right-click on a range marker's band, between its flag and its end, opens that marker's menu, also where a point
/// marker shares its start; a primary press on the band is no marker press.
#[trial]
fn a_right_click_on_a_range_band_opens_its_markers_menu() {
    let markers = vec![
        Marker { id: MarkerId(3), start: secs(2.0), name: "Underneath".into(), ..Marker::default() },
        Marker { id: MarkerId(4), start: secs(2.0), duration: secs(3.0), name: "Swell".into(), ..Marker::default() },
    ];
    let contexts = Rc::new(RefCell::new(Vec::new()));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let (seen, kept) = (contexts.clone(), edits.clone());
    let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
    let mut fixture = Fixture::new(move |ui| {
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), secs(60.0)).strip().show(ui, |ui, _| {
            let out = MarkerStrip::new("Markers", &markers).automation_key("markers").show(ui);
            seen.borrow_mut().extend(out.context);
            kept.borrow_mut().extend(out.edits);
        });
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let band = fixture.tree().find_key("markers.markerRange.4");
    assert_eq!(band.len(), 1, "the band is keyed under the strip");
    let at = fixture.tree().bounds_of(band[0]).expect("the band's bounds").center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]).settle();
    assert_eq!(contexts.borrow().last().copied(), Some(MarkerId(4)), "the band's right-click asks for its own marker's menu");
    edits.borrow_mut().clear();
    fixture.advance(1.0);
    fixture.click_at(at);
    assert!(edits.borrow().iter().all(|edit| !matches!(edit, MarkerEdit::Pressed(_))), "a primary click on the band presses no marker");
}

/// A range marker whose flag is scrolled out of view keeps its end and band in view, and a right-click on the end still
/// opens that marker's menu.
#[trial]
fn a_range_marker_scrolled_past_its_flag_keeps_its_end_and_band() {
    let markers = vec![Marker { id: MarkerId(5), start: secs(2.0), duration: secs(20.0), name: "Swell".into(), ..Marker::default() }];
    let contexts = Rc::new(RefCell::new(Vec::new()));
    let seen = contexts.clone();
    let mut view = TimeView::new(secs(10.0), POINTS_PER_SECOND);
    let mut fixture = Fixture::new(move |ui| {
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), secs(60.0)).strip().show(ui, |ui, _| {
            let out = MarkerStrip::new("Markers", &markers).automation_key("markers").show(ui);
            seen.borrow_mut().extend(out.context);
        });
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let tree = fixture.tree();
    let strip = fixture.by_label("Markers").expect("strip").rect;
    assert!(tree.find_key("markers.marker.5").is_empty(), "the flag out of view is no node");
    assert_eq!(tree.find_key("markers.markerRange.5").len(), 1, "the band stays");
    let end = tree.find_key("markers.markerEnd.5");
    assert_eq!(end.len(), 1, "the end stays");
    let at = tree.bounds_of(end[0]).expect("the end's bounds").center();
    assert!(strip.contains(at), "the end is in view");
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]).settle();
    assert_eq!(contexts.borrow().last().copied(), Some(MarkerId(5)), "the end's right-click asks for its marker's menu");
}

#[trial]
fn a_secondary_press_reports_its_marker_on_each_held_pass() {
    let marker = Marker { id: MarkerId(9), start: secs(3.0), name: "Marker".into(), ..Marker::default() };
    let mut strip = strip(vec![marker]);
    let rect = strip.fixture.by_label("Markers").expect("strip").rect;
    let at = pos2(rect.left() + 3.0 * POINTS_PER_SECOND as f32, rect.center().y);
    strip.fixture.frame(vec![pointer::moved(at)]);
    strip.context_held.borrow_mut().clear();
    strip.rerun.set(true);
    strip.fixture.frame(vec![pointer::secondary(at, true)]);
    // The press frame and a later frame with the button still held each run two passes.
    strip.fixture.frame(Vec::new());
    strip.rerun.set(false);
    let held = strip.context_held.borrow().clone();
    for pass in 0..2 {
        let outputs: Vec<_> = held.iter().filter(|(index, _)| *index == pass).map(|(_, target)| *target).collect();
        assert!(!outputs.is_empty(), "pass {pass} of the held press showed the strip: {held:?}");
        assert!(outputs.iter().all(|target| *target == Some(MarkerId(9))), "every output of pass {pass} reports the marker: {held:?}");
    }
    strip.fixture.frame(vec![pointer::secondary(at, false)]);
}

/// Under `MarkerPlacement::InRuler` the flags stand in the ruler: a flag's hit area reaches over the work-area bar's top
/// edge, and a double click where they overlap opens the marker and leaves the work area alone, as production's did; on
/// a range marker's end, which is the marker's as its flag is, too.
#[trial]
fn in_the_ruler_a_marker_over_the_work_area_bar_takes_the_double_click() {
    let markers = vec![
        Marker { id: MarkerId(7), start: secs(5.0), name: "Review".into(), ..Marker::default() },
        Marker { id: MarkerId(8), start: secs(3.0), duration: secs(4.0), name: "Swell".into(), ..Marker::default() },
    ];
    let edits = Rc::new(RefCell::new(Vec::new()));
    let work = Rc::new(RefCell::new(Vec::new()));
    let (kept, seen) = (edits.clone(), work.clone());
    let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
    let mut playhead = Tick::ZERO;
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(MarkerPlacement::InRuler);
            },
            |ui| {
                let format = TimeFormat::timecode(FrameRate::FPS_30);
                TimelineView::new("Time", Bind::bound(&mut view), format, secs(60.0)).strip().show(ui, |ui, _| {
                    let strip = MarkerStrip::new("Markers", &markers).automation_key("markers");
                    let ruler = TimelineRuler::new("Time ruler", Bind::bound(&mut playhead))
                        .work_area(TimeRange::from_bounds(secs(2.0), secs(10.0)))
                        .automation_key("ruler");
                    let (strip, ruler) = RulerWithMarkers::new(strip, ruler).show(ui);
                    kept.borrow_mut().extend(strip.edits);
                    seen.borrow_mut().extend(ruler.work_area);
                });
            },
        );
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let tree = fixture.tree();
    let flag = tree.bounds_of(tree.find_key("markers.marker.7")[0]).expect("the flag's bounds");
    let bar = tree.bounds_of(tree.find_key("ruler.workBar")[0]).expect("the bar's bounds");
    let end = tree.bounds_of(tree.find_key("markers.markerEnd.8")[0]).expect("the end's bounds");
    let ruler = fixture.by_label("Time ruler").expect("the ruler").rect;
    assert!(ruler.contains_rect(flag), "the flag stands in the ruler: {flag:?} in {ruler:?}");
    assert!(flag.intersects(bar), "the flag's hit area reaches over the bar: {flag:?} and {bar:?}");
    let at = pos2(flag.center().x, flag.bottom() - 0.5);
    assert!(bar.contains(at), "the point is over both");
    fixture.click_at(at);
    fixture.click_at(at);
    assert!(edits.borrow().contains(&MarkerEdit::Open(MarkerId(7))), "the double click opens the marker: {:?}", edits.borrow());
    assert!(work.borrow().is_empty(), "the bar under it takes nothing: {:?}", work.borrow());

    let at = pos2(end.center().x, end.bottom() - 0.5);
    assert!(bar.contains(at), "the end's point is over the bar too");
    edits.borrow_mut().clear();
    fixture.advance(1.0);
    fixture.click_at(at);
    fixture.click_at(at);
    let seen = edits.borrow().clone();
    assert!(seen.contains(&MarkerEdit::Pressed(MarkerId(8))), "a press on the end seeks to its marker: {seen:?}");
    assert!(seen.contains(&MarkerEdit::Open(MarkerId(8))), "the double click on the end opens its marker: {seen:?}");
    assert!(work.borrow().is_empty(), "the bar under the end takes nothing: {:?}", work.borrow());

    // An assistive technology's or a script's click on the flag's node is a press: it seeks, and opens nothing.
    edits.borrow_mut().clear();
    fixture.advance(1.0);
    let flag = fixture.target(fixture.tree().find_key("markers.marker.7")[0]).expect("the flag's node");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &flag).settle();
    let seen = edits.borrow().clone();
    assert!(seen.contains(&MarkerEdit::Pressed(MarkerId(7))), "a click on the flag's node seeks to its marker: {seen:?}");
    assert!(!seen.contains(&MarkerEdit::Open(MarkerId(7))), "a click on the flag's node opens nothing: {seen:?}");
}

impl Strip {
    fn pressed(&self) -> Vec<MarkerId> {
        self.edits.borrow().iter().filter_map(|edit| if let MarkerEdit::Pressed(id) = edit { Some(*id) } else { None }).collect()
    }
}

/// A primary press on a marker reports it on the press, once even when the frame runs a second pass, and not again
/// on the release; of two markers at one place the later in the list takes the press; a Cmd-click deletes instead.
#[trial]
fn a_press_on_a_marker_reports_it_and_the_later_of_overlapping_markers_takes_it() {
    let marker = |id: u64, name: &str| Marker { id: MarkerId(id), start: secs(3.0), name: name.into(), ..Marker::default() };
    let mut strip = strip(vec![marker(9, "First"), marker(10, "Second")]);
    let rect = strip.fixture.by_label("Markers").expect("the strip").rect;
    let at = pos2(rect.left() + 3.0 * POINTS_PER_SECOND as f32, rect.center().y);
    strip.fixture.frame(vec![pointer::moved(at)]);
    strip.rerun.set(true);
    strip.fixture.frame(vec![pointer::press(at)]);
    assert_eq!(strip.fixture.passes(), 2, "the press frame ran a second pass");
    strip.rerun.set(false);
    assert_eq!(strip.pressed(), vec![MarkerId(10)], "the press, before its release, reported the later marker once");
    strip.fixture.frame(vec![pointer::release(at)]);
    strip.fixture.frame(Vec::new());
    assert_eq!(strip.pressed(), vec![MarkerId(10)], "the release reports no second press");

    strip.edits.borrow_mut().clear();
    strip.fixture.advance(1.0);
    strip.fixture.hold(Modifiers::COMMAND);
    strip.fixture.click_at(at);
    strip.fixture.hold(Modifiers::NONE);
    let edits = strip.edits.borrow().clone();
    assert!(edits.contains(&MarkerEdit::Delete(MarkerId(10))), "Cmd-click deletes: {edits:?}");
    assert!(strip.pressed().is_empty(), "Cmd-click seeks to no marker: {edits:?}");
}

/// The Marker dialog on the stack, its answers kept; with `rerun` set each frame runs a second pass.
struct Dialog {
    fixture: Fixture,
    answers: Rc<RefCell<Vec<Option<MarkerDialogAction>>>>,
    rerun: Rc<Cell<bool>>,
}

fn dialog(marker_dialog: MarkerDialog) -> Dialog {
    let held = Rc::new(RefCell::new(marker_dialog));
    let answers = Rc::new(RefCell::new(Vec::new()));
    let rerun = Rc::new(Cell::new(false));
    let (kept, again) = (answers.clone(), rerun.clone());
    let mut fixture = Fixture::new(move |ui| {
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the pass again");
        }
        if let Some(answer) = held.borrow_mut().show(ui, &DialogStack::default()) {
            kept.borrow_mut().push(answer.ok().map(|result| result.action));
        }
    });
    fixture.room(vec2(900.0, 900.0));
    fixture.settle();
    Dialog { fixture, answers, rerun }
}

impl Dialog {
    /// Clicks the control named `name`, a second after the last click so two clicks are never a double click.
    fn press(&mut self, name: &str) {
        self.fixture.advance(1.0);
        let target = self.fixture.by_label(name).unwrap_or_else(|| panic!("a control named {name}"));
        self.fixture.click(&target).settle();
    }

    /// The draft OK saved.
    fn saved(&mut self) -> MarkerDraft {
        self.press("Done");
        match self.answers.borrow().last() {
            Some(Some(MarkerDialogAction::Save(draft))) => draft.clone(),
            other => panic!("OK saves the draft, the dialog answered {other:?}"),
        }
    }

    /// Whether the invalid-address line shows.
    fn says_invalid(&self) -> bool {
        let words = MarkerWords::default();
        self.fixture.texts().iter().any(|run| run.text == words.invalid_url.as_str())
    }
}

/// The Review fields on `marker`, in `format`, with the link rule that takes `http` and `https` addresses.
fn review(marker: &Marker, format: TimeFormat) -> MarkerDialog {
    let web = |text: &str| Some(text.trim()).filter(|text| text.starts_with("https://") || text.starts_with("http://")).map(str::to_owned);
    MarkerDialog::new(marker, format).fields(MarkerFields::Review).link_rule(web)
}

/// In a narrow window the Review dialog keeps Time beside its field, in the label column with Name: the range and
/// duration wrap under the start rather than pushing the label above the row.
#[trial]
fn a_narrow_review_dialog_keeps_time_in_the_label_column() {
    let point = Marker { id: MarkerId(1), start: secs(1.0), name: "Music hit".into(), ..Marker::default() };
    let mut dialog = dialog(review(&point, TimeFormat::timecode(FrameRate::FPS_30)));
    dialog.fixture.room(vec2(520.0, 720.0));
    dialog.fixture.settle();
    let words = MarkerWords::default();
    let run = |text: &str| dialog.fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).unwrap_or_else(|| panic!("{text} shows"));
    let (time, name) = (run(words.time.as_str()), run(words.name.as_str()));
    assert!((time.right() - name.right()).abs() < 1.0, "Time ends in the label column with Name: time {time:?}, name {name:?}");
}

/// Range checked on a point marker starts it one frame long at the format's rate: at 119.88 fps one frame of that
/// rate, not one frame of its 120 fps timecode base.
#[trial]
fn a_range_checked_on_a_point_marker_starts_one_frame_long() {
    let rate = FrameRate::FPS_119_88;
    let point = Marker { id: MarkerId(1), start: secs(1.0), ..Marker::default() };
    let mut dialog = dialog(review(&point, TimeFormat::timecode(rate)));
    dialog.press(MarkerWords::default().range.as_str());
    let saved = dialog.saved();
    assert!(saved.range, "the range is checked");
    assert_eq!(saved.duration, rate.frame_duration(), "one frame at the format's rate");
    assert_ne!(saved.duration, FrameRate::FPS_120.frame_duration(), "not one frame of the timecode base");
}

/// Range off saves a point and keeps the duration, so checking it again gives the duration back; the URL survives a
/// change of type.
#[trial]
fn a_review_dialog_saves_a_point_when_range_is_off_and_gives_the_duration_back_when_it_is_checked_again() {
    let format = TimeFormat::timecode(FrameRate::FPS_30);
    let span = Marker { id: MarkerId(2), start: secs(2.0), duration: secs(3.0), name: "Swell".into(), ..Marker::default() };

    let mut off = dialog(review(&span, format));
    off.press(MarkerWords::default().range.as_str());
    let saved = off.saved();
    assert!(!saved.range && saved.duration == Tick::ZERO, "range off saves a point: {saved:?}");

    let mut again = dialog(review(&span, format));
    again.press(MarkerWords::default().range.as_str());
    again.press(MarkerWords::default().range.as_str());
    let saved = again.saved();
    assert!(saved.range && saved.duration == span.duration, "checked again, the duration is back: {saved:?}");

    let url = "https://example.com/cut";
    let draft = MarkerDraft { kind: MarkerKind::WebLink, url: url.into(), ..MarkerDialog::new(&span, format).draft_value().clone() };
    let mut kind = dialog(review(&span, format).draft(draft));
    kind.press(MarkerWords::default().kind_chapter.as_str());
    let saved = kind.saved();
    assert!(saved.kind == MarkerKind::Chapter && saved.url == url, "the type changed and the URL stayed: {saved:?}");
}

/// Open Link asks for the address the link rule gives, once per click even when the frame runs a second pass; where
/// the rule gives none it asks for nothing, and a non-empty URL it refuses shows the invalid-address line. Only a Web
/// Link marker shows the URL and Open Link.
#[trial]
fn open_link_runs_only_where_the_link_rule_gives_an_address_and_asks_for_the_open_once() {
    let format = TimeFormat::timecode(FrameRate::FPS_30);
    let point = Marker { id: MarkerId(3), start: secs(1.0), ..Marker::default() };
    let of_kind = |kind: MarkerKind, url: &str| {
        let draft = MarkerDraft { kind, url: url.into(), ..MarkerDialog::new(&point, format).draft_value().clone() };
        dialog(review(&point, format).draft(draft))
    };
    let with_url = |url: &str| of_kind(MarkerKind::WebLink, url);

    let url = "https://example.com/notes";
    let words = MarkerWords::default();
    for kind in [MarkerKind::Comment, MarkerKind::Chapter] {
        let other = of_kind(kind, url);
        assert!(other.fixture.by_label(words.open_link.as_str()).is_none(), "a {kind:?} marker shows no link fields");
    }

    let mut valid = with_url(url);
    assert!(!valid.says_invalid(), "an address the rule takes is valid");
    valid.rerun.set(true);
    valid.press("Open Link");
    assert_eq!(valid.fixture.passes(), 2, "the click's frames ran a second pass");
    assert_eq!(valid.fixture.opened(), [OpenRequest::url(url, true)], "one open, in a new tab");

    let mut refused = with_url("notes on the shared drive");
    assert!(refused.says_invalid(), "a refused URL shows the invalid-address line");
    refused.press("Open Link");
    assert!(refused.fixture.opened().is_empty(), "Open Link asks for nothing without an address");

    let mut empty = with_url("");
    assert!(!empty.says_invalid(), "an empty URL is no invalid address");
    empty.press("Open Link");
    assert!(empty.fixture.opened().is_empty(), "Open Link asks for nothing with no URL");
}

/// Text in the Time field that is not a time keeps the dialog on its marker: Next and OK answer nothing and the text
/// stays in the field; once the text is a time, Next saves it and moves on. Guards against Previous / Next saving the
/// marker's last good time over the user's unparsed text and moving to the neighbour.
#[trial]
fn unparsed_time_text_keeps_next_and_ok_from_answering_until_it_is_a_time() {
    let format = TimeFormat::timecode(FrameRate::FPS_30);
    let point = Marker { id: MarkerId(5), start: secs(1.0), ..Marker::default() };
    let mut dialog = dialog(MarkerDialog::new(&point, format));
    let words = MarkerWords::default();
    let time = words.time.as_str().to_owned();
    dialog.press(&time);
    dialog.fixture.type_text("invalid").settle();
    dialog.press(words.next.as_str());
    dialog.press("OK");
    assert!(dialog.answers.borrow().is_empty(), "Next and OK answer nothing while the time is unparsed: {:?}", dialog.answers.borrow());
    assert!(dialog.fixture.texts().iter().any(|run| run.text == "invalid"), "the unparsed text stays in the field");

    dialog.press(&time);
    dialog.fixture.key(egui::Key::A, egui::Modifiers::COMMAND).type_text("00:00:02:00").settle();
    dialog.press(words.next.as_str());
    match dialog.answers.borrow().last() {
        Some(Some(MarkerDialogAction::SaveAndNext(draft))) => assert!(draft.start > point.start, "Next saves the typed time: {draft:?}"),
        other => panic!("with a time in the field Next saves and moves on, the dialog answered {other:?}"),
    }
}

/// The Basic Marker dialog keeps its OK and its footer order, Delete before Previous and Next; the Review answers Done
/// and reads Previous, Next, Delete.
#[trial]
fn the_basic_marker_dialog_keeps_ok_and_delete_first_and_the_review_answers_done() {
    let format = TimeFormat::timecode(FrameRate::FPS_30);
    let point = Marker { id: MarkerId(7), start: secs(1.0), ..Marker::default() };
    let words = MarkerWords::default();
    // The footer's reading order: by row, then along it (the buttons may stand in a side column).
    let x_of = |dialog: &Dialog, name: &str| {
        let at = dialog.fixture.by_label(name).unwrap_or_else(|| panic!("a control named {name}")).center();
        (at.y.round(), at.x)
    };
    let basic = dialog(MarkerDialog::new(&point, format));
    assert!(basic.fixture.by_label("Done").is_none(), "the Basic dialog has no Done");
    assert!(basic.fixture.by_label("OK").is_some(), "the Basic dialog answers OK");
    assert!(x_of(&basic, words.delete.as_str()) < x_of(&basic, words.previous.as_str()), "Delete comes before Previous");
    let review = dialog(review(&point, format));
    assert!(review.fixture.by_label("Done").is_some(), "the Review answers Done");
    assert!(x_of(&review, words.next.as_str()) < x_of(&review, words.delete.as_str()), "the Review's Delete comes after Next");
}

/// The Author field takes an author longer than a single-line field's default limit whole, so the host's save is
/// what refuses one too long, not the field silently dropping what was typed past the limit.
#[trial]
fn the_author_field_keeps_an_author_longer_than_the_single_line_default() {
    let format = TimeFormat::timecode(FrameRate::FPS_30);
    let point = Marker { id: MarkerId(6), start: secs(1.0), ..Marker::default() };
    let mut dialog = dialog(review(&point, format));
    let typed = "a".repeat(1100);
    dialog.press(MarkerWords::default().author.as_str());
    dialog.fixture.type_text(&typed).settle();
    let saved = dialog.saved();
    assert_eq!(saved.author, typed, "the whole author reaches the saved draft");
}

/// The Review's Notes box keeps its height with long notes, which scroll inside it, so the dialog does not grow with
/// them past the window.
#[trial]
fn long_review_notes_scroll_inside_a_notes_box_of_fixed_height() {
    let format = TimeFormat::timecode(FrameRate::FPS_30);
    let notes = MarkerWords::default().notes.as_str().to_owned();
    let box_height = |comment: String| {
        let marker = Marker { id: MarkerId(7), start: secs(1.0), comment, ..Marker::default() };
        let dialog = dialog(review(&marker, format));
        dialog.fixture.by_label(&notes).expect("the Notes field").rect.height()
    };
    let short = box_height("One line".into());
    let long = box_height(vec!["A line of notes"; 20].join("\n"));
    assert!(long <= short + 0.5, "twenty lines of notes keep the box's height: {long} against {short}");
}

/// A keyed Marker dialog's OK is `<key>.apply`, as the apps' automation has always named it, not the form's generic
/// `<key>.ok`; the keyed button is the one that saves.
#[trial]
fn a_keyed_marker_dialog_keys_its_ok_apply_and_that_button_saves() {
    let format = TimeFormat::timecode(FrameRate::FPS_30);
    let point = Marker { id: MarkerId(4), start: secs(1.0), name: "Cue".into(), ..Marker::default() };
    let keyed = review(&point, format).automation_key("marker");
    assert_eq!(craft_ui::dialog::StackDialog::key(&keyed), Some("marker"), "the dialog host lists the dialog under its key");
    let mut dialog = dialog(keyed);
    let tree = dialog.fixture.tree();
    let apply = tree.find_key("marker.apply");
    assert_eq!(apply.len(), 1, "one node is keyed marker.apply");
    assert!(tree.find_key("marker.ok").is_empty(), "OK carries one key");
    let target = dialog.fixture.target(apply[0]).expect("the keyed OK has bounds");
    dialog.fixture.advance(1.0);
    dialog.fixture.click(&target).settle();
    match dialog.answers.borrow().last() {
        Some(Some(MarkerDialogAction::Save(draft))) => assert_eq!(draft.name, point.name, "the saved draft is the marker's"),
        other => panic!("the button keyed marker.apply saves the draft, the dialog answered {other:?}"),
    }
}

/// A ruler over 600 s at `points_per_second` under `look`, its playhead at 5 s.
fn looked_ruler(look: TimelineLook, points_per_second: f64) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let mut view = TimeView::new(Tick::ZERO, points_per_second);
        let mut playhead = secs(5.0);
        let format = TimeFormat::timecode(FrameRate::FPS_30);
        TimelineView::new("Time", Bind::bound(&mut view), format, secs(600.0)).strip().show(ui, |ui, _| {
            TimelineRuler::new("Time ruler", Bind::bound(&mut playhead)).show(ui);
        });
    });
    fixture.root_value(look).room(vec2(WIDTH, 120.0)).settle();
    fixture
}

/// The timecode labels a ruler paints whole: the video look also shows the part of a label its ends cut.
fn painted_labels(fixture: &Fixture) -> usize {
    fixture.texts().iter().filter(|run| run.text.matches(':').count() == 3 && run.clip.expand(0.5).contains_rect(run.rect)).count()
}

/// A video editor's ruler (`TimelineLook::Video`) spaces its labels wider: at no zoom does it paint more labels than
/// the standard ruler, and at some it paints fewer.
#[trial]
fn the_video_look_spaces_the_rulers_labels_wider() {
    let mut fewer = false;
    for points_per_second in [3.0, 5.0, 8.0, 12.0, 20.0, 30.0, 45.0, 70.0, 100.0, 150.0] {
        let standard = painted_labels(&looked_ruler(TimelineLook::Standard, points_per_second));
        let video = painted_labels(&looked_ruler(TimelineLook::Video, points_per_second));
        assert!(standard > 0, "{points_per_second} pt a second: the ruler is labelled");
        assert!(video <= standard, "{points_per_second} pt a second: {video} video labels against {standard}");
        fewer |= video < standard;
    }
    assert!(fewer, "some zoom shows fewer labels under the video look");
}

/// The polygon a filled mesh paints (`Draw` fills a polygon as one mesh): its bounds and its number of points. A
/// feathered fill has an opaque inner and a clear outer vertex per point, half the feather each side of the edge, so
/// the polygon lies midway between the two rings.
fn filled_outline(mesh: &egui::Mesh) -> (Rect, usize) {
    let strongest = mesh.vertices.iter().map(|vertex| vertex.color.a()).max().unwrap_or(0);
    let inner: Vec<egui::Pos2> = mesh.vertices.iter().filter(|vertex| vertex.color.a() == strongest).map(|vertex| vertex.pos).collect();
    let all: Vec<egui::Pos2> = mesh.vertices.iter().map(|vertex| vertex.pos).collect();
    let (inner_bounds, all_bounds) = (Rect::from_points(&inner), Rect::from_points(&all));
    let bounds = Rect::from_min_max(
        egui::pos2((inner_bounds.min.x + all_bounds.min.x) / 2.0, (inner_bounds.min.y + all_bounds.min.y) / 2.0),
        egui::pos2((inner_bounds.max.x + all_bounds.max.x) / 2.0, (inner_bounds.max.y + all_bounds.max.y) / 2.0),
    );
    (bounds, inner.len())
}

/// The filled marks across the playhead at 5 s: its head, with its top and its number of points.
fn head_of(fixture: &mut Fixture) -> (Rect, Rect, usize) {
    let ruler = fixture.by_label("Time ruler").expect("the ruler").rect;
    let x = ruler.left() + (5.0 * POINTS_PER_SECOND) as f32;
    let head = fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default() && mesh.vertices.len() >= 3 => Some(filled_outline(&mesh)),
            _ => None,
        })
        .find(|(bounds, _)| bounds.min.x < x && bounds.max.x > x && bounds.width() > 2.0 && bounds.width() < ruler.width() / 4.0)
        .expect("the playhead's head");
    (ruler, head.0, head.1)
}

/// The standard ruler's playhead head is a triangle hanging from the ruler's top edge; a video editor's
/// (`TimelineLook::Video`) a pentagon standing lower, on the tick row.
#[trial]
fn the_standard_head_hangs_from_the_top_and_the_video_head_stands_on_the_ticks() {
    let (ruler, head, points) = head_of(&mut looked_ruler(TimelineLook::Standard, POINTS_PER_SECOND));
    assert_eq!(points, 3, "the standard head is a triangle");
    assert!((head.top() - ruler.top()).abs() < 0.5, "it hangs from the ruler's top: {head:?} in {ruler:?}");
    let (ruler, video, points) = head_of(&mut looked_ruler(TimelineLook::Video, POINTS_PER_SECOND));
    assert_eq!(points, 5, "the video head is a pentagon");
    assert!(video.top() > ruler.top() + 0.5 && (video.bottom() - ruler.bottom()).abs() < head.height(), "it stands low: {video:?} in {ruler:?}");
}

/// An inspector's lane header (`RulerLook::Lane`) keeps its labels beside their ticks inside the ruler under the
/// video look too: the video timeline ruler's labels over a short tick row would rise past its top edge.
#[trial]
fn a_lane_ruler_keeps_its_labels_whole_under_the_video_look() {
    let mut fixture = Fixture::new(move |ui| {
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let mut playhead = secs(5.0);
        let format = TimeFormat::timecode(FrameRate::FPS_30);
        TimelineView::new("Time", Bind::bound(&mut view), format, secs(600.0)).strip().show(ui, |ui, _| {
            TimelineRuler::new("Time ruler", Bind::bound(&mut playhead)).look(RulerLook::Lane).show(ui);
        });
    });
    fixture.root_value(TimelineLook::Video).room(vec2(WIDTH, 120.0)).settle();
    let ruler = fixture.by_label("Time ruler").expect("the ruler").rect;
    let labels: Vec<Rect> = fixture.texts().iter().filter(|run| run.text.matches(':').count() == 3).map(|run| run.rect).collect();
    assert!(!labels.is_empty(), "the lane ruler is labelled");
    for label in labels {
        assert!(label.top() >= ruler.top() - 0.5, "a label stands inside the ruler: {label:?} in {ruler:?}");
    }
}

/// Under the video look the playhead's head at the sequence's start reaches past the ruler's start: the ruler hands
/// the whole head to the view to draw over the headers; elsewhere it hands none.
#[trial]
fn the_video_head_at_the_start_is_handed_to_the_view_whole() {
    for (at, reaches) in [(0.0, true), (5.0, false)] {
        let head = Rc::new(RefCell::new(None));
        let seen = head.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
            let mut playhead = secs(at);
            let format = TimeFormat::timecode(FrameRate::FPS_30);
            TimelineView::new("Time", Bind::bound(&mut view), format, secs(600.0)).strip().show(ui, |ui, _| {
                *seen.borrow_mut() = TimelineRuler::new("Time ruler", Bind::bound(&mut playhead)).show(ui).head;
            });
        });
        fixture.root_value(TimelineLook::Video).room(vec2(WIDTH, 120.0)).settle();
        let ruler = fixture.by_label("Time ruler").expect("the ruler").rect;
        let handed = head.borrow().clone();
        assert_eq!(handed.is_some(), reaches, "at {at} s the head is handed on: {handed:?}");
        if let Some(head) = handed {
            let left = head.shape.iter().map(|point| point.x).fold(f32::INFINITY, f32::min);
            assert!(left < ruler.left(), "the handed head reaches past the ruler's start: {left} against {ruler:?}");
            assert_eq!(head.shape.len(), 5, "the whole pentagon");
        }
    }
}

/// A work-area drag whose ruler turns read-only or disabled mid-drag still ends, as cancelled, and leaves nothing for
/// a later drag: the host never holds a begun drag open.
#[trial]
fn a_work_area_drag_on_a_ruler_that_stops_taking_edits_ends_cancelled() {
    for read_only in [true, false] {
        let off = Rc::new(Cell::new(false));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (flag, report) = (off.clone(), seen.clone());
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let mut playhead = Tick::ZERO;
        let mut fixture = Fixture::new(move |ui| {
            let format = TimeFormat::timecode(FrameRate::FPS_30);
            TimelineView::new("Time", Bind::bound(&mut view), format, secs(60.0)).strip().show(ui, |ui, _| {
                let ruler = TimelineRuler::new("Time ruler", Bind::bound(&mut playhead)).work_area(TimeRange::from_bounds(secs(2.0), secs(6.0)));
                let ruler = if read_only { ruler.read_only(flag.get()) } else { ruler.enabled(!flag.get()) };
                report.borrow_mut().extend(ruler.show(ui).work_area);
            });
        });
        fixture.room(vec2(600.0, 120.0)).settle();
        let bar = fixture.by_label("Work Area").expect("the work-area bar").rect;
        let from = bar.center();
        fixture.drag_hold_at(from, vec2(40.0, 0.0));
        assert!(seen.borrow().iter().any(|event| matches!(event, DragEvent::Begin(_))), "premise: the drag began");
        off.set(true);
        fixture.frame(vec![pointer::moved(from + vec2(60.0, 0.0))]);
        fixture.release_at(from + vec2(60.0, 0.0));
        fixture.settle();
        let ends: Vec<_> = seen.borrow().iter().filter(|event| matches!(event, DragEvent::Commit(_) | DragEvent::Cancel)).cloned().collect();
        assert!(matches!(ends.as_slice(), [DragEvent::Cancel]), "read-only {read_only}: the drag ends once, cancelled: {:?}", seen.borrow());

        // Taking edits again, a click on the bar starts nothing from the old drag.
        off.set(false);
        fixture.settle();
        seen.borrow_mut().clear();
        fixture.click_at(from);
        fixture.frame(vec![pointer::moved(from + vec2(1.0, 0.0))]);
        assert!(seen.borrow().iter().all(|event| !matches!(event, DragEvent::Update(_))), "no stale hold feeds an update: {:?}", seen.borrow());
    }
}

/// A marker's end dragged back onto its start loses its part (a marker of no length has no end), and the drag still
/// commits.
#[trial]
fn a_marker_end_dragged_to_no_length_still_commits() {
    let markers =
        Rc::new(RefCell::new(vec![Marker { id: MarkerId(2), start: secs(2.0), duration: secs(3.0), name: "Swell".into(), ..Marker::default() }]));
    let spans = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (markers.clone(), spans.clone());
    let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
    let mut fixture = Fixture::new(move |ui| {
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), secs(60.0)).strip().show(ui, |ui, _| {
            let now = shown.borrow().clone();
            let out = MarkerStrip::new("Markers", &now).automation_key("markers").show(ui);
            // The host shows the drag as it runs, as an app applies each update.
            if let Some(span) = out.span.as_ref().and_then(|event| event.value()) {
                for marker in shown.borrow_mut().iter_mut().filter(|marker| marker.id == span.id) {
                    marker.duration = span.duration;
                }
            }
            seen.borrow_mut().extend(out.span);
        });
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let end = fixture.tree().find_key("markers.markerEnd.2");
    let at = fixture.tree().bounds_of(end[0]).expect("the end's bounds").center();
    fixture.drag_at(at, vec2(-4.0 * POINTS_PER_SECOND as f32, 0.0));
    fixture.settle();
    let spans = spans.borrow();
    assert!(spans.iter().any(|event| matches!(event, craft_behavior::EditEvent::Begin { .. })), "premise: the end drag began");
    let committed = spans.iter().rev().find_map(|event| match event {
        craft_behavior::EditEvent::Commit { after, .. } => Some(*after),
        _ => None,
    });
    assert_eq!(committed.map(|span| span.duration), Some(Tick::ZERO), "the drag commits the marker with no length: {spans:?}");
}

/// A slow drag smaller than slop moves the work area by the drag, wherever on its bar it begins; a click does nothing, a
/// slow one included.
#[trial]
fn a_slow_small_drag_moves_the_work_area() {
    let mut ruler = ruler_with(Setup { work_area: Some(TimeRange::from_bounds(secs(2.0), secs(6.0))), ..Setup::default() });
    let bar = ruler.fixture.tree().find_key("ruler.workBar");
    let at = ruler.fixture.target(bar[0]).expect("the bar").center();
    ruler.fixture.drag_at(at, vec2(2.5, 0.0)).settle();
    assert!(ruler.seen.borrow().work_area.is_empty(), "a click changes nothing");
    ruler.fixture.advance(1.0).drag_slowly_at(at, vec2(2.5, 0.0)).settle();
    let moved = ruler.seen.borrow().work_area.last().cloned();
    assert!(matches!(moved, Some(DragEvent::Commit(_))), "{moved:?}");
    ruler.seen.borrow_mut().work_area.clear();
    let elsewhere = at + vec2(40.0, 0.0);
    ruler.fixture.advance(1.0).drag_slowly_at(elsewhere, vec2(0.0, 0.0)).settle();
    assert!(ruler.seen.borrow().work_area.is_empty(), "a slow click changes nothing: {:?}", ruler.seen.borrow().work_area);
    ruler.fixture.advance(1.0).drag_slowly_at(elsewhere, vec2(2.5, 0.0)).settle();
    assert_eq!(ruler.seen.borrow().work_area.last(), moved.as_ref(), "the area moves by the drag alone");
}

/// Snapping a scrub to a target that lies between sequence frames must still keep the drag live in a host that stores
/// its playhead on whole frames (`rate.snap(t)`): proposing the unrounded target tick triggers `CancelReason::HostChanged`
/// and marks the gesture dead until release.
#[trial]
fn a_scrub_snapped_between_frames_stays_live_when_the_host_keeps_frames() {
    let rate = FrameRate::FPS_30;
    let subframe_target = secs(5.0) + Tick(rate.frame_duration().0 / 3);
    let late_subframe_target = secs(7.0) + Tick(rate.frame_duration().0 * 2 / 3);
    assert_ne!(rate.snap(subframe_target), subframe_target, "premise: the early target lies between frames");
    assert_ne!(rate.snap(late_subframe_target), late_subframe_target, "premise: the late target lies between frames");
    assert_eq!(rate.snap_nearest(late_subframe_target), secs(7.0) + rate.frame_duration(), "premise: nearest rounding selects the next frame");
    assert_eq!(rate.snap(late_subframe_target), secs(7.0), "premise: flooring selects the earlier frame");
    let ph = Rc::new(RefCell::new(secs(3.0)));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (ph_cell, seen) = (ph.clone(), events.clone());
    let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(TimelineLook::Video);
            },
            |ui| {
                let format = TimeFormat::timecode(rate);
                TimelineView::new("Time", Bind::bound(&mut view), format, secs(60.0)).strip().show(ui, |ui, _| {
                    let mut scrub_targets = SnapTargets::new();
                    scrub_targets.extend([subframe_target, late_subframe_target]);
                    let ruler = TimelineRuler::new("Time ruler", Bind::given(*ph_cell.borrow()))
                        .scrub_snap(&scrub_targets, true)
                        .automation_key("ruler")
                        .show(ui);
                    for ev in ruler.playhead.events {
                        if let Some(t) = ev.value() {
                            // A frame-grid host (FilmCraft's `Session::set_playhead`) floors incoming ticks to frames.
                            *ph_cell.borrow_mut() = rate.snap((*t).max(Tick::ZERO));
                        }
                        seen.borrow_mut().push(ev);
                    }
                });
            },
        );
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let ruler_rect = fixture.by_label("Time ruler").expect("ruler").rect;
    let y = ruler_rect.bottom() - 4.0;
    let start = pos2(3.0 * POINTS_PER_SECOND as f32, y);
    let target_x = (subframe_target.seconds() * POINTS_PER_SECOND) as f32;
    let late_target_x = (late_subframe_target.seconds() * POINTS_PER_SECOND) as f32;
    let end = pos2(8.0 * POINTS_PER_SECOND as f32, y);

    fixture.frame(vec![pointer::moved(start)]);
    fixture.frame(vec![pointer::press(start)]);
    fixture.frame(vec![pointer::moved(pos2(target_x, y))]);
    assert_eq!(*ph.borrow(), secs(5.0), "the scrub snaps onto the nearest frame of the early between-frame target");
    fixture.frame(vec![pointer::moved(pos2(target_x + 40.0, y))]);
    assert!(*ph.borrow() > secs(5.0) + rate.frame_duration(), "the scrub keeps moving during the drag past the snapped target: {:?}", *ph.borrow());
    fixture.frame(vec![pointer::moved(pos2(late_target_x, y))]);
    assert_eq!(*ph.borrow(), secs(7.0) + rate.frame_duration(), "the scrub rounds a two-thirds-frame target to the next frame rather than flooring");
    fixture.frame(vec![pointer::moved(end)]);
    fixture.frame(vec![pointer::release(end)]);
    fixture.settle();

    assert!(
        events.borrow().iter().all(|ev| !matches!(ev, craft_behavior::EditEvent::Cancel { .. })),
        "snapping onto a between-frame target must not cancel the scrub: {:?}",
        events.borrow()
    );
    assert_eq!(*ph.borrow(), secs(8.0), "the drag keeps following the pointer past the snapped target");
}
