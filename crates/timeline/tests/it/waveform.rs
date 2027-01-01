//! Waveform reduction, the direction of a drag, the tools' lanes and times, the grips and the In/Out shade.

use super::panel::{FRAME_POINTS_PER_SECOND, MARK_IN_FRAME, MARK_OUT_FRAME, SLACK, fills_from};
use craft_behavior::{EditEvent, GesturePhase, MotionMode};
use craft_timeline::ui::{
    DragEvent, RegionLook, RulerLook, TimelineRuler, TimelineView, WaveData, WaveGrip, WaveInk, WaveRegion, WaveStroke, WaveTool, WaveformStrip,
};
use craft_timeline::{FrameRate, Tick, TimeFormat, TimeRange, TimeView};
use craft_ui::contract::{Bind, Props as _, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::runtime::drag::{self, DragPreview};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, Shape, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone)]
struct Payload;

type Rig = (Fixture, Rc<RefCell<Vec<EditEvent<Tick>>>>, Rc<Cell<Tick>>);

fn rig(start: f64, zoom: f64, source: bool, rerun: bool) -> Rig {
    let events = Rc::new(RefCell::new(Vec::new()));
    let value = Rc::new(Cell::new(Tick::ZERO));
    let (seen, current) = (events.clone(), value.clone());
    let peaks: Vec<_> = (0..1200).map(|i| if i % 2 == 0 { (-0.8, 0.8) } else { (0.0, 0.0) }).collect();
    let mut view = TimeView::new(Tick::from_seconds_f64(start), zoom);
    let mut fixture = Fixture::new(move |ui| {
        if rerun && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise the second pass");
        }
        let mut playhead = current.get();
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(1200.0)).strip().show(
            ui,
            |ui, _| {
                let strip = WaveformStrip::new("Waveform", WaveData::buckets(&peaks, 1.0, Tick::ZERO)).playhead(Bind::bound(&mut playhead));
                let strip = if source { strip.drag_source(Payload, DragPreview::None) } else { strip };
                let out = strip.show(ui);
                seen.borrow_mut().extend(out.playhead.events);
            },
        );
        current.set(playhead);
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    (fixture, events, value)
}

fn columns(shapes: &[Shape], rect: Rect) -> usize {
    shapes
        .iter()
        .map(|shape| match shape {
            Shape::Vec(children) => columns(children, rect),
            Shape::Rect(shape)
                if rect.contains_rect(shape.rect) && shape.rect.width() < rect.width() / 10.0 && shape.rect.height() > rect.height() / 2.0 =>
            {
                1
            }
            _ => 0,
        })
        .sum()
}

#[trial]
fn zooming_in_resolves_the_waveform_in_finer_columns() {
    let (mut whole, _, _) = rig(0.0, 0.5, false, false);
    let rect = whole.by_label("Waveform").expect("waveform").rect;
    assert!(columns(&whole.frame_shapes(), rect) > rect.width() as usize / 2, "whole view reduces loud buckets into its columns");
    let (mut zoomed, _, _) = rig(1.1, 2000.0, false, false);
    let rect = zoomed.by_label("Waveform").expect("waveform").rect;
    assert_eq!(columns(&zoomed.frame_shapes(), rect), 0, "a silent stretch resolves to silent columns");

    let (mut horizontal, events, _) = rig(0.0, 20.0, true, false);
    let at = horizontal.by_label("Waveform").expect("waveform").center();
    horizontal.drag_at(at, vec2(50.0, 0.0));
    let edits = events.borrow();
    assert!(edits.iter().any(|e| matches!(e, EditEvent::Begin { .. })) && edits.iter().any(|e| matches!(e, EditEvent::Commit { .. })));
    drop(edits);
    let (mut vertical, events, value) = rig(0.0, 20.0, true, true);
    let at = vertical.by_label("Waveform").expect("waveform").center();
    vertical.drag_hold_at(at, vec2(0.0, 30.0));
    assert!(drag::active::<Payload>(vertical.ctx()).is_some());
    assert_eq!(vertical.passes(), 2);
    assert_eq!(events.borrow().iter().filter(|e| matches!(e, EditEvent::Cancel { .. })).count(), 1);
    assert_eq!(value.get(), Tick::ZERO);
    let (mut no_source, events, _) = rig(0.0, 20.0, false, false);
    let at = no_source.by_label("Waveform").expect("waveform").center();
    no_source.drag_at(at, vec2(0.0, 30.0));
    assert!(events.borrow().iter().any(|e| matches!(e, EditEvent::Commit { .. })));
}

/// The fills of the waveform columns a loud strip in `ink` paints.
fn column_inks(ink: WaveInk) -> Vec<egui::Color32> {
    fn fills(shapes: &[Shape], rect: Rect, out: &mut Vec<egui::Color32>) {
        for shape in shapes {
            match shape {
                Shape::Vec(children) => fills(children, rect, out),
                Shape::Rect(shape) if rect.contains_rect(shape.rect) && shape.rect.height() > rect.height() / 2.0 => out.push(shape.fill),
                _ => {}
            }
        }
    }
    let peaks = [(-0.8_f32, 0.8_f32); 40];
    let mut view = TimeView::new(Tick::ZERO, 20.0);
    let mut fixture = Fixture::new(move |ui| {
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(40.0))
            .strip()
            .show(ui, |ui, _| WaveformStrip::new("Waveform", WaveData::buckets(&peaks, 1.0, Tick::ZERO)).ink(ink).show(ui));
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let rect = fixture.by_label("Waveform").expect("waveform").rect;
    let mut out = Vec::new();
    fills(&fixture.frame_shapes(), rect, &mut out);
    out
}

/// A sample editor draws its waveform in the accent, as production's audio editor did: under `WaveInk::Accent` the
/// columns take an ink the default data ink's columns do not.
#[trial]
fn an_accent_waveform_paints_its_columns_in_another_ink_than_the_data_waveform() {
    let (data, accent) = (column_inks(WaveInk::Data), column_inks(WaveInk::Accent));
    assert!(!data.is_empty() && !accent.is_empty(), "premise: both strips paint columns");
    assert!(accent.iter().any(|color| !data.contains(color)), "the accent strip's columns take their own ink: {accent:?} against {data:?}");
}

/// A selection over the middle of the waveform must leave its samples visible.
#[trial]
fn the_selection_tints_the_waveform_without_covering_it() {
    assert_translucent_overlay(false);
}

#[trial]
fn a_loop_band_leaves_the_waveform_visible_under_it() {
    assert_translucent_overlay(true);
}

fn assert_translucent_overlay(band: bool) {
    let peaks = [(-0.8_f32, 0.8_f32); 40];
    let mut view = TimeView::new(Tick::ZERO, 20.0);
    let mut fixture = Fixture::new(move |ui| {
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(40.0)).strip().show(
            ui,
            |ui, _| {
                let range = TimeRange::from_bounds(Tick::from_seconds_f64(5.0), Tick::from_seconds_f64(25.0));
                let strip = WaveformStrip::new("Waveform", WaveData::buckets(&peaks, 1.0, Tick::ZERO));
                if band {
                    strip.regions(&[WaveRegion::new(range, RegionLook::Band).caption("Loop")]).show(ui)
                } else {
                    strip.selection(range).show(ui)
                }
            },
        );
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let wave = fixture.by_label("Waveform").expect("waveform").rect;
    let shapes = fixture.frame_shapes();
    assert!(columns(&shapes, wave) > 0, "the strip has samples");
    let wash = shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::Rect(r) if r.rect.contains(wave.center()) && r.rect.width() > wave.width() / 2.0 && r.rect.width() < wave.width() => Some(r.fill),
            _ => None,
        })
        .expect("part of the waveform is shaded");
    assert!(wash.a() > 0 && wash.a() < u8::MAX, "the shading must be translucent: {wash:?}");
}

/// The horizontal segments `shapes` paint, as their x range and y.
fn horizontal_lines(shapes: &[Shape]) -> Vec<(f32, f32, f32)> {
    let mut lines = Vec::new();
    for shape in shapes {
        match shape {
            Shape::Vec(children) => lines.extend(horizontal_lines(children)),
            Shape::LineSegment { points: [a, b], .. } if (a.y - b.y).abs() < 0.01 => lines.push((a.x.min(b.x), a.x.max(b.x), a.y)),
            Shape::Path(path) => {
                for pair in path.points.windows(2) {
                    if let [a, b] = pair
                        && (a.y - b.y).abs() < 0.01
                    {
                        lines.push((a.x.min(b.x), a.x.max(b.x), a.y));
                    }
                }
            }
            _ => {}
        }
    }
    lines
}

/// A silent strip's centre line stops short of its "(no audio)" label on both sides: it never strikes the label.
#[trial]
fn a_silent_strips_centre_line_leaves_its_label_clear() {
    let mut view = TimeView::new(Tick::ZERO, 10.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut playhead = Tick::from_seconds_f64(1000.0);
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(1200.0)).strip().show(
            ui,
            |ui, _| {
                let _ = WaveformStrip::new("Waveform", WaveData::Silent).playhead(Bind::bound(&mut playhead)).show(ui);
            },
        );
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let label = fixture.texts().iter().find(|run| run.text == "(no audio)").expect("the silent strip names itself").rect;
    let lines: Vec<_> = horizontal_lines(&fixture.frame_shapes()).into_iter().filter(|(_, _, y)| label.y_range().contains(*y)).collect();
    assert!(!lines.is_empty(), "the centre line is drawn beside the label");
    for (from, to, y) in lines {
        assert!(to <= label.left() || from >= label.right(), "the line {from}..{to} at {y} crosses the label {label:?}");
    }
}

/// A two-lane strip under `tool` whose view a trial changes between frames, with what it reported. Every frame runs
/// a second pass, which gets no input of its own.
struct LaneRig {
    fixture: Fixture,
    view: Rc<Cell<TimeView>>,
    selection: Rc<RefCell<Vec<DragEvent<Option<TimeRange>>>>>,
    stroke: Rc<RefCell<Vec<DragEvent<WaveStroke>>>>,
}

fn lane_rig(tool: WaveTool) -> LaneRig {
    let view = Rc::new(Cell::new(TimeView::new(Tick::ZERO, 2.0)));
    let (selection, stroke) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let (shown, selected, stroked) = (view.clone(), selection.clone(), stroke.clone());
    let loud: Vec<(f32, f32)> = (0..1200).map(|_| (-0.5, 0.5)).collect();
    let quiet: Vec<(f32, f32)> = (0..1200).map(|_| (-0.1, 0.1)).collect();
    let mut fixture = Fixture::new(move |ui| {
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise the second pass");
        }
        let mut view = shown.get();
        let lanes = [loud.as_slice(), quiet.as_slice()];
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(1200.0)).strip().show(
            ui,
            |ui, _| {
                let out = WaveformStrip::new("Waveform", WaveData::lanes(&lanes, 1.0, Tick::ZERO)).tool(tool).show(ui);
                selected.borrow_mut().extend(out.selection);
                stroked.borrow_mut().extend(out.stroke);
            },
        );
        shown.set(view);
    });
    fixture.room(vec2(600.0, 120.0)).motion(MotionMode::Off).pixels_per_point(1.0).settle();
    LaneRig { fixture, view, selection, stroke }
}

/// Under the Envelope tool a click off the envelope's keys and line adds a key at the click, as production's envelope
/// click did, and sets no cursor.
#[trial]
fn an_envelope_click_off_a_key_adds_a_key_and_sets_no_cursor() {
    use craft_timeline::ui::ValueLineEdit;
    use craft_timeline::{ValueKey, ValueLineInfo};
    /// The envelope's edits and the cursor times the view reported.
    type Seen = Rc<RefCell<(Vec<EditEvent<ValueLineEdit>>, Vec<Tick>)>>;
    let seen: Seen = Rc::new(RefCell::new((Vec::new(), Vec::new())));
    let captured = seen.clone();
    let lane: Vec<(f32, f32)> = (0..1200).map(|_| (-0.5, 0.5)).collect();
    let mut fixture = Fixture::new(move |ui| {
        let mut view = TimeView::new(Tick::ZERO, 40.0);
        let points = [(Tick::ZERO, 0.8), (Tick::from_seconds_f64(4.0), 0.8), (Tick::from_seconds_f64(12.0), 0.8)];
        let keys = [ValueKey::new(Tick::from_seconds_f64(4.0), 0.8)];
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(12.0)).strip().show(
            ui,
            |ui, _| {
                let out = WaveformStrip::new("Waveform", WaveData::lanes(&[lane.as_slice()], 1.0, Tick::ZERO))
                    .tool(WaveTool::Envelope)
                    .envelope(ValueLineInfo::new(&points, &keys, "strip.envelope"))
                    .show(ui);
                let mut seen = captured.borrow_mut();
                seen.0.extend(out.envelope);
                seen.1.extend(out.cursor);
            },
        );
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let rect = fixture.by_label("Waveform").expect("waveform").rect;
    // Far from the key at 4 s (x 160) and below the line, which stands at 0.8 of the height.
    fixture.click_at(pos2(rect.left() + 320.0, rect.bottom() - 4.0)).settle();
    {
        let seen = seen.borrow();
        assert!(
            seen.0.iter().any(|event| matches!(event, EditEvent::Set { after: ValueLineEdit::AddKey { .. }, .. })),
            "the click adds a key: {:?}",
            seen.0
        );
        assert!(seen.1.is_empty(), "the click sets no cursor: {:?}", seen.1);
    }
    // A drag that starts on the line, which stands at 0.8 of the height, still moves its level.
    seen.borrow_mut().0.clear();
    let on_line = pos2(rect.left() + 320.0, rect.bottom() - 0.8 * rect.height());
    fixture.drag_at(on_line, vec2(0.0, 20.0)).settle();
    let seen = seen.borrow();
    assert!(
        seen.0.iter().any(|event| matches!(event, EditEvent::Begin { before: craft_behavior::Mixed::Same(ValueLineEdit::Level { .. }), .. })),
        "a drag on the line moves its level: {:?}",
        seen.0
    );
}

/// `a` and `b` lie within `slack` of each other.
fn near(a: Tick, b: Tick, slack: Tick) -> bool {
    (a - b).abs() <= slack
}

/// The time one point covers at `view`'s zoom, times `points`.
fn points_of(view: TimeView, points: f64) -> Tick {
    Tick::from_seconds_f64(points / view.points_per_second)
}

/// A Select drag keeps the time it was pressed at and follows the time under the pointer through a zoom; a Draw
/// stroke stays in the lane it began in however far the pointer goes, and a fast drag leaves no gap between points.
#[trial]
fn a_selection_and_a_stroke_keep_their_lane_and_time_across_zoom() {
    let mut select = lane_rig(WaveTool::Select);
    let rect = select.fixture.by_label("Waveform").expect("waveform").rect;
    let (left, old) = (rect.left(), select.view.get());
    let from = pos2(left + 100.0, rect.center().y);
    select.fixture.drag_hold_at(from, vec2(100.0, 0.0));
    let zoomed = TimeView::new(old.start, old.points_per_second * 2.0);
    select.view.set(zoomed);
    let to = pos2(left + 400.0, rect.top() + 2.0);
    select.fixture.frame(vec![pointer::moved(to)]).release_at(to);
    let events = select.selection.borrow();
    assert_eq!(events.iter().filter(|e| matches!(e, DragEvent::Begin(_))).count(), 1, "one drag begins once, second passes too");
    let range = events.iter().find_map(|e| if let DragEvent::Commit(Some(range)) = e { Some(*range) } else { None }).expect("the sweep commits");
    assert!(near(range.start, old.time_at(from.x, left), points_of(old, 1.0)), "the press keeps the time it was made at: {range:?}");
    assert!(near(range.end(), zoomed.time_at(to.x, left), points_of(zoomed, 1.0)), "the end is the time under the pointer at the new zoom");
    assert!(!near(range.end(), old.time_at(to.x, left), points_of(zoomed, 1.0)), "the end is not read at the zoom the press began in");
    drop(events);

    let mut draw = lane_rig(WaveTool::Draw);
    let old = draw.view.get();
    let press = pos2(left + 50.0, rect.top() + rect.height() * 0.25);
    // Four moves of fifty points each: far more than a point between passes.
    draw.fixture.drag_hold_at(press, vec2(200.0, 0.0));
    let zoomed = TimeView::new(old.start, old.points_per_second * 2.0);
    draw.view.set(zoomed);
    let to = pos2(left + 500.0, rect.bottom() - 2.0);
    draw.fixture.frame(vec![pointer::moved(to)]).release_at(to);
    let events = draw.stroke.borrow();
    assert_eq!(events.iter().filter(|e| matches!(e, DragEvent::Begin(_))).count(), 1, "one stroke begins once, second passes too");
    assert_eq!(events.iter().filter(|e| matches!(e, DragEvent::Commit(_))).count(), 1, "one stroke commits once");
    let stroke = events.iter().find_map(|e| if let DragEvent::Commit(stroke) = e { Some(stroke.clone()) } else { None }).expect("committed");
    assert_eq!(stroke.lane, Some(0), "the stroke stays in the upper lane it was pressed in");
    let (first, last) = (stroke.points[0], *stroke.points.last().expect("points"));
    assert!(last.1 <= -0.99, "a pointer in the lower lane holds the stroke at its own lane's floor, not the other lane's level");
    assert!(near(first.0, old.time_at(press.x, left), points_of(old, 1.0)), "the first point keeps its time across the zoom");
    assert!(near(last.0, zoomed.time_at(to.x, left), points_of(zoomed, 1.0)), "the stroke reaches the pointer at the new zoom");
    let widest = points_of(old, 1.5);
    for pair in stroke.points.windows(2) {
        assert!((pair[1].0 - pair[0].0).abs() <= widest, "a gap between {:?} and {:?}", pair[0], pair[1]);
    }
}

/// Three grips over a strip whose extent fills 600 points from its left, with the edits they reported. The last grip
/// resets to [`RESET`]. Every frame runs a second pass, which gets no input of its own.
/// Each grip's index with the edit it reported.
type GripEdits = Rc<RefCell<Vec<(usize, EditEvent<f64>)>>>;

struct GripRig {
    fixture: Fixture,
    events: GripEdits,
    values: Rc<RefCell<Vec<f64>>>,
    rect: Rect,
}

const RESET: f64 = 0.25;

fn grip_rig(values: Vec<f64>) -> GripRig {
    let events = Rc::new(RefCell::new(Vec::new()));
    let values = Rc::new(RefCell::new(values));
    let (seen, held) = (events.clone(), values.clone());
    let peaks: Vec<(f32, f32)> = (0..1200).map(|_| (-0.5, 0.5)).collect();
    let grips = [
        WaveGrip::new("start", "Start"),
        WaveGrip::new("loopStart", "Loop start").shift_fine_arrows(true),
        WaveGrip::new("loopEnd", "Loop end").reset(RESET),
    ];
    let mut fixture = Fixture::new(move |ui| {
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise the second pass");
        }
        let mut view = TimeView::new(Tick::ZERO, 0.5);
        let mut values = held.borrow().clone();
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(1200.0)).strip().show(
            ui,
            |ui, _| {
                let out = WaveformStrip::new("Waveform", WaveData::buckets(&peaks, 1.0, Tick::ZERO))
                    .tool(WaveTool::View)
                    .grips(&grips, Bind::bound(&mut values))
                    .show(ui);
                seen.borrow_mut().extend(out.grips);
            },
        );
        *held.borrow_mut() = values;
    });
    fixture.room(vec2(800.0, 120.0)).motion(MotionMode::Off).pixels_per_point(1.0).settle();
    let rect = fixture.by_label("Waveform").expect("waveform").rect;
    GripRig { fixture, events, values, rect }
}

impl GripRig {
    /// Where fraction `f` of the extent stands: 1200 seconds at half a point a second fill 600 points.
    fn at(&self, f: f32) -> Pos2 {
        pos2(self.rect.left() + 600.0 * f, self.rect.center().y)
    }

    /// The grips the reported edits name.
    fn moved(&self) -> Vec<usize> {
        let mut grips: Vec<usize> = self.events.borrow().iter().map(|(n, _)| *n).collect();
        grips.dedup();
        grips
    }
}

/// Assistive technology sets a grip's value as one `Set`, between 0 and 1; a request during a drag is dropped.
#[trial]
fn a_set_value_request_sets_its_grip() {
    let mut rig = grip_rig(vec![0.2, 0.5, 0.8]);
    let grip = rig.fixture.by_label("Loop start").expect("the grip is in the access tree");
    for (asked, expected) in [(0.625, 0.625), (7.0, 1.0)] {
        rig.events.borrow_mut().clear();
        rig.fixture.access(AccessActionKind::SetValue(asked), &grip).settle();
        assert_eq!(*rig.values.borrow(), [0.2, expected, 0.8]);
        assert!(matches!(rig.events.borrow()[..], [(1, EditEvent::Set { .. })]), "{:?}", rig.events.borrow());
    }
    rig.events.borrow_mut().clear();
    rig.fixture.access(AccessActionKind::SetValue(1.0), &grip).settle();
    assert!(rig.events.borrow().is_empty(), "the value it has is no edit");

    let from = rig.at(0.2);
    rig.fixture.drag_hold_at(from, vec2(20.0, 0.0));
    rig.fixture.access(AccessActionKind::SetValue(0.0), &grip).settle();
    assert_eq!(rig.values.borrow()[1], 1.0, "a request while a grip is dragged is dropped");

    rig.events.borrow_mut().clear();
    let release = pointer::release(from + vec2(20.0, 0.0));
    rig.fixture.frame(vec![release, access_request_on(AccessActionKind::SetValue(0.0), &grip)]).settle();
    assert!(matches!(rig.events.borrow()[..], [(0, EditEvent::Commit { .. })]), "{:?}", rig.events.borrow());

    let mut rig = grip_rig(vec![0.2, 1.1, 0.8]);
    let grip = rig.fixture.by_label("Loop start").expect("the grip is in the access tree");
    let shown = rig.fixture.tree().numeric_of(grip.node).and_then(|number| number.value).expect("the grip has a value");
    rig.fixture.access(AccessActionKind::SetValue(shown), &grip).settle();
    assert!(rig.events.borrow().is_empty());
}

/// Coincident grips give the press to the later index and a nearer grip beats both; a drag is one gesture under one
/// id that Escape cancels; the fine modifier moves a grip less than the same drag without it; a double click resets.
#[trial]
fn coincident_grips_give_the_press_to_the_later_grip_and_each_drag_is_one_gesture() {
    // Grip 0 at 0.52 (12 points right of 0.5); grips 1 and 2 both at 0.5.
    let coincident = vec![0.52, 0.5, 0.5];
    let mut tie = grip_rig(coincident.clone());
    let from = tie.at(0.5);
    tie.fixture.drag_at(from, vec2(20.0, 0.0));
    assert_eq!(tie.moved(), vec![2], "at one centre the later grip takes the press");
    let events = tie.events.borrow();
    let count = |kind: fn(&EditEvent<f64>) -> bool| events.iter().filter(|(_, e)| kind(e)).count();
    assert_eq!(count(|e| matches!(e, EditEvent::Begin { .. })), 1, "one drag begins once, second passes too");
    assert_eq!(count(|e| matches!(e, EditEvent::Commit { .. })), 1, "one drag commits once");
    assert!(count(|e| matches!(e, EditEvent::Update { .. })) > 0, "the drag proposes values on the way");
    let ids: Vec<_> = events.iter().filter_map(|(_, e)| e.id()).collect();
    assert!(ids.windows(2).all(|pair| pair[0] == pair[1]), "every edit of the drag is one gesture");
    drop(events);
    assert!(tie.values.borrow()[2] > 0.5 && tie.values.borrow()[1] == 0.5, "the dragged grip moved and its twin stayed");

    // Nine points right of 0.5: three from grip 0, nine from grips 1 and 2, inside all three's areas.
    let mut nearest = grip_rig(coincident.clone());
    let from = nearest.at(0.5) + vec2(9.0, 0.0);
    for name in ["Start", "Loop start", "Loop end"] {
        let area = nearest.fixture.by_label(name).expect("the grip is in the access tree").rect;
        assert!(area.contains(from), "the press at {from:?} lies inside the area of {name} {area:?}, so the rank is what decides");
    }
    nearest.fixture.drag_at(from, vec2(20.0, 0.0));
    assert_eq!(nearest.moved(), vec![0], "the nearest grip takes the press though a later one lies under it");

    let mut escaped = grip_rig(coincident);
    let from = escaped.at(0.5);
    escaped.fixture.drag_hold_at(from, vec2(20.0, 0.0)).key(Key::Escape, Modifiers::NONE).release_at(from + vec2(20.0, 0.0));
    let events = escaped.events.borrow();
    assert!(events.iter().any(|(_, e)| matches!(e, EditEvent::Cancel { .. })), "Escape cancels the drag");
    assert!(!events.iter().any(|(_, e)| matches!(e, EditEvent::Commit { .. })), "a cancelled drag commits nothing");
    drop(events);
    assert_eq!(escaped.values.borrow()[2], 0.5, "the cancel restores the value the drag began from");

    // Grip 2 alone at 0.5, the others out of reach.
    let alone = vec![0.9, 0.9, 0.5];
    let mut plain = grip_rig(alone.clone());
    let from = plain.at(0.5);
    plain.fixture.drag_at(from, vec2(60.0, 0.0));
    let mut fine = grip_rig(alone.clone());
    fine.fixture.hold(Modifiers::ALT).drag_at(from, vec2(60.0, 0.0)).hold(Modifiers::NONE);
    let (plain_moved, fine_moved) = (plain.values.borrow()[2] - 0.5, fine.values.borrow()[2] - 0.5);
    assert!(fine_moved > 0.0 && fine_moved < plain_moved, "the fine drag moves {fine_moved}, less than the plain {plain_moved}");
    assert!((fine_moved * 10.0 - plain_moved).abs() < 1e-6, "Alt gives one tenth of the travel");

    let mut reset = grip_rig(alone);
    let from = reset.at(0.5);
    reset.fixture.click_at(from).click_at(from);
    assert_eq!(reset.values.borrow()[2], RESET, "a double click puts the grip at its reset");
    assert!(
        reset.events.borrow().iter().any(|(n, e)| *n == 2 && matches!(e, EditEvent::Set { after, .. } if *after == RESET)),
        "the reset is one step of the grip"
    );
}

/// Moving through the same distance three times, Alt down only in the middle, must preserve the travel before each modifier change.
#[trial]
fn a_grip_scales_only_the_travel_made_with_alt_down() {
    let mut rig = grip_rig(vec![0.1, 0.3, 0.5]);
    let from = rig.at(0.5);
    let by = vec2(60.0, 0.0);
    rig.fixture.drag_hold_at(from, by);
    let first = rig.values.borrow()[2];
    let plain = first - 0.5;
    assert!(plain > 0.0);
    rig.fixture.hold(Modifiers::ALT).frame(vec![pointer::moved(from + by * 2.0)]);
    let fine = rig.values.borrow()[2];
    assert!(((fine - first) * 10.0 - plain).abs() < 1e-6, "pressing Alt slows only the second move");
    let end = from + by * 3.0;
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(end)]).release_at(end);
    assert!((rig.values.borrow()[2] - fine - plain).abs() < 1e-6, "releasing Alt keeps the fine adjustment");
}

/// The middle grip opts into Shift as a fine modifier. In particular, Command+Arrow on macOS
/// steps over the waveform instead of jumping to one of the ends.
#[trial]
fn a_grip_can_take_fine_shift_and_coarse_command_arrows() {
    use craft_host::target::Os;
    for os in [Os::Mac, Os::Windows, Os::Linux] {
        let start = 0.5;
        let mut rig = grip_rig(vec![0.1, start, 0.9]);
        rig.fixture.os(os).settle();
        let node = rig.fixture.by_label("Loop start").expect("loop start grip").node;
        for _ in 0..rig.fixture.tree().keys().len() {
            if rig.fixture.tree().focused_key() == node {
                break;
            }
            rig.fixture.key(Key::Tab, Modifiers::NONE);
        }
        let mut press = |key, mods| {
            rig.fixture.key(key, mods);
            assert_eq!(rig.fixture.tree().focused_key(), node, "{os:?} {key:?} keeps grip focus");
            rig.values.borrow()[1]
        };
        let plain = press(Key::ArrowRight, Modifiers::NONE) - start;
        let fine = press(Key::ArrowUp, Modifiers::SHIFT) - start - plain;
        assert!(fine > 0.0 && fine < plain);
        assert!((press(Key::ArrowLeft, Modifiers::ALT) - start - plain).abs() < 1e-9);
        assert!((press(Key::ArrowDown, Modifiers::NONE) - start).abs() < 1e-9);
        let coarse = press(Key::ArrowRight, Modifiers::COMMAND) - start;
        assert!(coarse > plain && start + coarse < 1.0);
        assert!((press(Key::ArrowLeft, Modifiers::COMMAND) - start).abs() < 1e-9);
        assert!((press(Key::ArrowUp, Modifiers::COMMAND) - start - coarse).abs() < 1e-9);
        assert!((press(Key::ArrowDown, Modifiers::COMMAND) - start).abs() < 1e-9);
        assert!(press(Key::Home, Modifiers::NONE) < start - coarse);
        assert!(press(Key::End, Modifiers::NONE) > start + coarse);
    }
}

/// A moving grip must keep keyboard focus, with a single edit for the focused grip even on a second pass.
#[trial]
fn a_grip_keeps_focus_through_fine_and_coarse_steps_limits_and_reset() {
    let mut rig = grip_rig(vec![0.1, 0.3, 0.5]);
    let node = rig.fixture.by_label("Loop end").expect("loop end grip").node;
    for _ in 0..rig.fixture.tree().keys().len() {
        if rig.fixture.tree().focused_key() == node {
            break;
        }
        rig.fixture.key(Key::Tab, Modifiers::NONE);
    }
    assert_eq!(rig.fixture.tree().focused_key(), node, "Tab reaches the loop end");
    let range = rig.fixture.tree().numeric_of(node).expect("slider range").range;
    let mut press = |key, mods| {
        rig.events.borrow_mut().clear();
        rig.fixture.key(key, mods);
        let value = rig.values.borrow()[2];
        assert_eq!(rig.fixture.tree().focused_key(), node, "{key:?} keeps focus on the moving grip");
        assert!(matches!(rig.events.borrow().as_slice(), [(2, EditEvent::Set { after, .. })] if *after == value), "one edit for {key:?}");
        value
    };
    let right = press(Key::ArrowRight, Modifiers::NONE);
    let back = press(Key::ArrowLeft, Modifiers::NONE);
    let plain = right - back;
    assert!(plain > 0.0 && (back - 0.5).abs() < 1e-9);
    let up = press(Key::ArrowUp, Modifiers::ALT);
    let down = press(Key::ArrowDown, Modifiers::SHIFT);
    assert!(((up - back) * 10.0 - plain).abs() < 1e-9, "Alt steps up finely");
    assert!((up - down - plain * 10.0).abs() < 1e-9, "Shift steps down coarsely");
    assert_eq!(press(Key::Home, Modifiers::NONE), *range.start());
    assert_eq!(press(Key::End, Modifiers::NONE), *range.end());
    assert_eq!(press(Key::Delete, Modifiers::NONE), RESET);
}

/// A strip under one tool in a scrolling column, with whether it is read-only and the phase of each edit it reported
/// (`None` for a `Set`). Its grips stand at 0.25 and 0.5 of the extent, and its envelope line at 0.8 of the height.
struct EditRig {
    fixture: Fixture,
    read_only: Rc<Cell<bool>>,
    edits: Rc<RefCell<Vec<Option<GesturePhase>>>>,
}

fn edit_rig(tool: WaveTool, read_only: bool) -> EditRig {
    use craft_timeline::{ValueKey, ValueLineInfo};
    let read_only = Rc::new(Cell::new(read_only));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let (locked, seen) = (read_only.clone(), edits.clone());
    let mut values = vec![0.25, 0.5];
    let peaks: Vec<(f32, f32)> = (0..1200).map(|_| (-0.5, 0.5)).collect();
    let grips = [WaveGrip::new("start", "Start"), WaveGrip::new("end", "End").reset(RESET)];
    let mut fixture = Fixture::new(move |ui| {
        let mut view = TimeView::new(Tick::ZERO, 0.5);
        let points = [(Tick::ZERO, 0.8), (Tick::from_seconds_f64(400.0), 0.8), (Tick::from_seconds_f64(1200.0), 0.8)];
        let keys = [ValueKey::new(Tick::from_seconds_f64(400.0), 0.8)];
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            let time = TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(1200.0));
            time.strip().show(ui, |ui, _| {
                let strip = WaveformStrip::new("Waveform", WaveData::buckets(&peaks, 1.0, Tick::ZERO)).tool(tool).read_only(locked.get());
                let strip = match tool {
                    WaveTool::View => strip.grips(&grips, Bind::bound(&mut values)),
                    WaveTool::Envelope => strip.envelope(ValueLineInfo::new(&points, &keys, "strip.envelope")),
                    _ => strip,
                };
                let out = strip.show(ui);
                let mut seen = seen.borrow_mut();
                seen.extend(out.grips.iter().map(|(_, edit)| edit.phase()));
                seen.extend(out.stroke.iter().map(|stroke| match stroke {
                    DragEvent::Begin(_) => Some(GesturePhase::Begin),
                    DragEvent::Update(_) => Some(GesturePhase::Update),
                    DragEvent::Commit(_) => Some(GesturePhase::Commit),
                    DragEvent::Cancel => Some(GesturePhase::Cancel),
                    _ => None,
                }));
                seen.extend(out.envelope.iter().map(EditEvent::phase));
            });
            for n in 0..20 {
                Text::new(format!("Line {n}")).show(ui);
            }
        });
    });
    fixture.room(vec2(800.0, 120.0)).motion(MotionMode::Off).pixels_per_point(1.0).settle();
    EditRig { fixture, read_only, edits }
}

impl EditRig {
    fn rect(&self) -> Rect {
        self.fixture.by_label("Waveform").expect("waveform").rect
    }

    /// Moves the focus to the grip "End" with Tab.
    fn focus_grip(&mut self) {
        let grip = self.fixture.by_label("End").expect("the end grip").node;
        for _ in 0..self.fixture.tree().keys().len() {
            if self.fixture.tree().focused_key() == grip {
                break;
            }
            self.fixture.key(Key::Tab, Modifiers::NONE);
        }
        assert_eq!(self.fixture.tree().focused_key(), grip, "Tab reaches the grip");
    }
}

/// How many edits a strip under `tool`, read-only or not, reports for `act`, given the rig and the strip's rect.
fn edits_of(tool: WaveTool, read_only: bool, act: impl Fn(&mut EditRig, Rect)) -> usize {
    let mut rig = edit_rig(tool, read_only);
    let rect = rig.rect();
    act(&mut rig, rect);
    rig.fixture.settle();
    rig.edits.take().len()
}

/// Keys on a read-only strip's grip move nothing: neither the grip nor the column that scrolls the strip. The grip's
/// node offers no action that would set its value.
#[trial]
fn a_read_only_grip_offers_no_step_and_its_keys_scroll_nothing() {
    use craft_ui::runtime::egui::access::Declared;
    for read_only in [false, true] {
        let mut rig = edit_rig(WaveTool::View, read_only);
        let grip = rig.fixture.by_label("End").expect("the end grip").node;
        for action in [Declared::Increment, Declared::Decrement, Declared::SetValue] {
            let offered = rig.fixture.tree().declares_key(grip, action);
            assert!(!(read_only && offered), "a read-only grip offers {action:?}");
            assert!(read_only || offered || !matches!(action, Declared::SetValue), "a grip offers to set its value");
        }
        rig.focus_grip();
        let before = rig.rect();
        rig.fixture.key(Key::End, Modifiers::NONE).settle();
        assert_eq!(rig.rect(), before, "End on a grip scrolls the column (read-only: {read_only})");
    }
}

/// An envelope, grip or Draw drag under way when the strip turns read-only ends with one cancel, as a clip lane's does,
/// and its later moves and release report nothing. One that begins on a read-only strip reports nothing, its Escape
/// included.
#[trial]
fn a_drag_on_a_strip_that_turns_read_only_ends_cancelled() {
    for tool in [WaveTool::Envelope, WaveTool::View, WaveTool::Draw] {
        let mut rig = edit_rig(tool, false);
        let rect = rig.rect();
        let (from, by) = match tool {
            WaveTool::Envelope => (pos2(rect.left() + 400.0, rect.bottom() - 0.8 * rect.height()), vec2(0.0, 8.0)),
            _ => (pos2(rect.left() + 300.0, rect.center().y), vec2(40.0, 4.0)),
        };
        rig.fixture.drag_hold_at(from, by);
        let begun = rig.edits.take();
        assert_eq!(begun.first(), Some(&Some(GesturePhase::Begin)), "{tool:?}: the drag began: {begun:?}");
        rig.read_only.set(true);
        rig.fixture.frame(Vec::new()).release_at(from + by * 1.5).settle();
        assert_eq!(rig.edits.take(), [Some(GesturePhase::Cancel)], "{tool:?}: the drag ends cancelled");

        rig.fixture.drag_hold_at(from, by).key(Key::Escape, Modifiers::NONE).release_at(from + by).settle();
        assert_eq!(rig.edits.take(), [], "{tool:?}: a drag on a read-only strip");
    }
}

/// A read-only strip reports no edit: its grips take no drag, double click or key, the Draw tool begins no stroke and
/// the Envelope tool changes no key. The same input edits a strip that is not read-only.
#[trial]
fn a_read_only_strip_reports_no_edit() {
    type Act = fn(&mut EditRig, Rect);
    let drag_grip: Act = |rig, rect| {
        rig.fixture.drag_at(pos2(rect.left() + 300.0, rect.center().y), vec2(40.0, 0.0));
    };
    let double_click_grip: Act = |rig, rect| {
        let grip = pos2(rect.left() + 300.0, rect.center().y);
        rig.fixture.click_at(grip).click_at(grip);
    };
    let key_grip: Act = |rig, _| {
        rig.focus_grip();
        rig.fixture.key(Key::ArrowRight, Modifiers::NONE);
    };
    let draw: Act = |rig, rect| {
        rig.fixture.drag_at(rect.center(), vec2(40.0, 10.0));
    };
    let add_key: Act = |rig, rect| {
        rig.fixture.click_at(pos2(rect.left() + 400.0, rect.bottom() - 4.0));
    };
    let cases = [
        ("a grip's drag", WaveTool::View, drag_grip),
        ("a grip's double click", WaveTool::View, double_click_grip),
        ("a grip's key", WaveTool::View, key_grip),
        ("a stroke", WaveTool::Draw, draw),
        ("an envelope key", WaveTool::Envelope, add_key),
    ];
    for (what, tool, act) in cases {
        assert!(edits_of(tool, false, act) > 0, "{what} edits the strip");
        assert_eq!(edits_of(tool, true, act), 0, "{what} edits a read-only strip");
    }
}

/// A waveform strip and a monitor's ruler given the same marks shade the same span: the strip's shade starts and ends
/// where the ruler's band does, the Out frame in.
#[trial]
fn a_strip_shades_the_span_a_monitor_ruler_marks() {
    let rate = FrameRate::FPS_30;
    let marks = (Some(rate.tick_of(MARK_IN_FRAME)), Some(rate.tick_of(MARK_OUT_FRAME)));
    let view = TimeView::new(Tick::ZERO, FRAME_POINTS_PER_SECOND);
    let mut fixture = Fixture::new(move |ui| {
        let (mut view, mut playhead) = (view, Tick::ZERO);
        TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(rate), Tick::from_seconds_f64(60.0)).strip().show(ui, |ui, _| {
            let _ = WaveformStrip::new("Waveform", WaveData::Silent).in_out(marks).show(ui);
            let _ = TimelineRuler::new("Time ruler", Bind::bound(&mut playhead)).look(RulerLook::Monitor).in_out(marks).show(ui);
        });
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let strip = fixture.by_label("Waveform").expect("the strip").rect;
    let ruler = fixture.by_label("Time ruler").expect("the ruler").rect;
    let x = |frame: i64| view.x_of(rate.tick_of(frame), strip.left());
    let fills = fills_from(&fixture.frame_shapes(), x(MARK_IN_FRAME), (x(MARK_IN_FRAME + 1) - x(MARK_IN_FRAME)) / 2.0);
    let within = |rect: Rect| fills.iter().copied().find(|fill| rect.expand(SLACK).contains_rect(*fill));
    let shade = within(strip).expect("the strip shades the marked span");
    let band = within(ruler).expect("the ruler shades the marked span");
    assert!(
        (shade.left() - band.left()).abs() < SLACK && (shade.right() - band.right()).abs() < SLACK,
        "the strip's shade {shade:?} and the ruler's band {band:?} share both edges"
    );
}

/// A slow click on a grip beside its middle leaves it where it is, still or with a drift smaller than slop: a drag puts
/// the grip under the pointer. A drag past slop moves it, and a double click resets it however long its second press is
/// held.
#[trial]
fn a_slow_click_moves_no_grip_and_a_slow_double_click_resets_it() {
    let mut grips = grip_rig(vec![0.9, 0.9, 0.5]);
    let beside = grips.at(0.5) + vec2(2.0, 0.0);
    for drift in [egui::Vec2::ZERO, vec2(1.0, 0.0)] {
        grips.fixture.advance(1.0).drag_slowly_at(beside, drift).settle();
        assert!(grips.events.borrow().is_empty(), "a slow click that drifts by {drift:?} edits nothing: {:?}", grips.events.borrow());
    }
    grips.fixture.advance(1.0).drag_at(beside, vec2(30.0, 0.0)).settle();
    let moved = grips.values.borrow()[2];
    assert!(moved > 0.5, "a drag past slop moves it");
    let at = grips.at(moved as f32);
    grips.fixture.advance(1.0).click_at(at).drag_slowly_at(at, egui::Vec2::ZERO).settle();
    assert_eq!(grips.values.borrow()[2], RESET, "a slow double click resets it");
}

/// A click on one grip and the next on the grip beside it, within the reach of a double click, reset neither. One more click
/// on the second grip makes a double click on it, which resets it.
#[trial]
fn a_click_on_the_grip_beside_resets_no_grip() {
    let mut grips = grip_rig(vec![0.9, 0.9, 0.5]);
    let width = grips.fixture.by_label("Loop end").expect("loop end grip").rect.width();
    // The first grip ends where the third begins.
    grips.values.borrow_mut()[0] = 0.5 - f64::from(width / 600.0);
    grips.fixture.settle();
    let edge = grips.at(0.5) - vec2(width / 2.0, 0.0);
    let (first, third) = (edge - vec2(1.0, 0.0), edge + vec2(1.0, 0.0));
    grips.fixture.click_at(first).click_at(third).settle();
    assert!(grips.events.borrow().is_empty(), "a click on each grip edits nothing: {:?}", grips.events.borrow());
    grips.fixture.click_at(third).settle();
    assert_eq!((grips.moved(), grips.values.borrow()[2]), (vec![2], RESET), "the double click resets its own grip");
}

/// The release of a double click on a grip resets it, also when the next press goes down elsewhere in the same pass.
#[trial]
fn a_double_click_resets_its_grip_when_the_next_press_comes_in_the_pass_of_its_release() {
    let mut grips = grip_rig(vec![0.9, 0.9, 0.5]);
    let (at, elsewhere) = (grips.at(0.5), grips.at(0.2));
    grips.fixture.click_at(at).frame(vec![pointer::press(at)]);
    grips.fixture.frame(vec![pointer::release(at), pointer::moved(elsewhere), pointer::press(elsewhere)]);
    grips.fixture.frame(vec![pointer::release(elsewhere)]).settle();
    assert_eq!(grips.values.borrow()[2], RESET, "the release of the second press resets the grip");
}

/// The second press of a double click on a grip resets it at its release, also when it is held past the time of a double
/// click and another button is clicked meanwhile.
#[trial]
fn a_held_second_press_resets_its_grip_after_a_secondary_click() {
    let mut grips = grip_rig(vec![0.9, 0.9, 0.5]);
    let at = grips.at(0.5);
    grips.fixture.click_at(at).frame(vec![pointer::press(at)]);
    grips.fixture.advance(1.0).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]);
    grips.fixture.frame(vec![pointer::release(at)]).settle();
    assert_eq!(grips.values.borrow()[2], RESET, "the release of the second press resets the grip");
}

/// The middle of the strip a fixture shows.
fn middle(fixture: &Fixture) -> Pos2 {
    fixture.by_label("Waveform").expect("waveform").center()
}

/// A slow drag smaller than slop scrubs on from where the press set the playhead; over a drag source it is a click that
/// sets the playhead and begins no drag of the source.
#[trial]
fn a_slow_small_drag_scrubs() {
    let by = vec2(2.0, 0.0);
    let (mut fixture, _, playhead) = rig(0.0, 1.0, false, false);
    let at = middle(&fixture);
    fixture.click_at(at).settle();
    let clicked = playhead.get();
    assert!(clicked > Tick::ZERO, "premise: a click sets the playhead");
    fixture.advance(1.0).drag_slowly_at(at, by).settle();
    assert!(playhead.get() > clicked, "a slow small drag scrubs on");
    let (mut fixture, _, playhead) = rig(0.0, 1.0, true, false);
    fixture.drag_slowly_at(at, vec2(0.0, 2.0)).settle();
    assert_eq!(playhead.get(), clicked, "a slow click sets the playhead over a drag source");
}

/// A slow click draws no stroke and selects no range, still or with a drift smaller than slop; a drag past slop draws.
#[trial]
fn a_slow_click_draws_and_selects_nothing() {
    let by = vec2(2.0, 0.0);
    let mut draw = lane_rig(WaveTool::Draw);
    let at = middle(&draw.fixture);
    for drift in [egui::Vec2::ZERO, by] {
        draw.fixture.advance(1.0).drag_slowly_at(at, drift).settle();
        assert!(draw.stroke.borrow().is_empty(), "a slow click that drifts by {drift:?} draws nothing: {:?}", draw.stroke.borrow());
    }
    draw.fixture.advance(1.0).drag_at(at, vec2(30.0, 0.0)).settle();
    assert!(draw.stroke.borrow().iter().any(|event| matches!(event, DragEvent::Commit(_))), "a drag past slop draws");
    let mut select = lane_rig(WaveTool::Select);
    select.fixture.drag_slowly_at(at, by).settle();
    assert!(select.selection.borrow().is_empty(), "a slow click selects no range: {:?}", select.selection.borrow());
}
