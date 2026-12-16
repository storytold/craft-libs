//! Waveform reduction, the direction of a drag and the In/Out shade.

use super::panel::{FRAME_POINTS_PER_SECOND, MARK_IN_FRAME, MARK_OUT_FRAME, SLACK, fills_from};
use craft_behavior::EditEvent;
use craft_timeline::ui::{RulerLook, TimelineRuler, TimelineView, WaveData, WaveformStrip};
use craft_timeline::{FrameRate, Tick, TimeFormat, TimeView};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::runtime::drag::{self, DragPreview};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Shape, vec2};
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

/// A scrub along the strip names whole frames, as the ruler's does, even where a point is no whole frame: a host that
/// keeps its playhead on a frame then finds the time it was sent, and does not end the drag by correcting it.
#[trial]
fn a_scrub_along_the_strip_names_whole_frames() {
    let (mut strip, events, _) = rig(0.0, 20.0, false, false);
    let at = strip.by_label("Waveform").expect("waveform").center();
    strip.drag_at(at + vec2(0.4, 0.0), vec2(51.3, 0.0));
    let named: Vec<Tick> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            EditEvent::Update { value, .. } => Some(*value),
            EditEvent::Commit { after, .. } => Some(*after),
            _ => None,
        })
        .collect();
    assert!(named.len() > 1 && named.first() != named.last(), "the drag scrubs: {named:?}");
    let off: Vec<_> = named.iter().filter(|time| FrameRate::FPS_30.snap(**time) != **time).collect();
    assert!(off.is_empty(), "times between two frames: {off:?}");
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
