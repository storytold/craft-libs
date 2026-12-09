//! A trim drag reports whole frames and cancellation only once per input pass.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_theme::variant::Tone;
use craft_timeline::clips::TrimKind;
use craft_timeline::ui::{DragEvent, FramePreview, OutlineAround, TrimMonitor, TrimPicture, TrimSide};
use craft_ui::contract::Show as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, vec2};

/// The provider is asked for both pictures with their laid-out size, which follows the room the monitor is given.
#[trial]
fn the_frame_provider_is_asked_for_each_picture_at_its_laid_out_size() {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = asked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = TrimMonitor::new("Trim", TrimPicture::new(None, "Left"), TrimPicture::new(None, "Right"), TrimSide::Both, TrimKind::Roll)
            .frame_provider(|index, size| {
                seen.borrow_mut().push((index, size));
                None
            })
            .show(ui);
    });
    let widest =
        |asked: &[(usize, egui::Vec2)], index: usize| asked.iter().filter(|(at, _)| *at == index).map(|(_, size)| size.x).fold(0.0, f32::max);
    fixture.room(vec2(400.0, 300.0)).settle();
    let narrow = [widest(&asked.borrow(), 0), widest(&asked.borrow(), 1)];
    assert!(narrow.iter().all(|width| *width > 0.0), "both pictures are asked for with a laid-out size: {narrow:?}");
    asked.borrow_mut().clear();
    fixture.room(vec2(800.0, 300.0)).settle();
    let wide = [widest(&asked.borrow(), 0), widest(&asked.borrow(), 1)];
    assert!(wide[0] > narrow[0] && wide[1] > narrow[1], "a wider monitor asks for wider pictures: {narrow:?} then {wide:?}");
}

#[trial]
fn a_trim_drag_reports_whole_frames_and_escape_cancels() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let again = Rc::new(Cell::new(false));
    let (seen, rerun) = (events.clone(), again.clone());
    let mut fixture = Fixture::new(move |ui| {
        if rerun.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise a second pass");
        }
        let out = TrimMonitor::new("Trim", TrimPicture::new(None, "Left"), TrimPicture::new(None, "Right"), TrimSide::Both, TrimKind::Roll)
            .automation_key("trimMonitor")
            .show(ui);
        if let Some(event) = out.shift {
            seen.borrow_mut().push(event);
        }
    });
    fixture.room(vec2(800.0, 400.0));
    fixture.settle();
    let at = fixture.by_label("Outgoing").expect("outgoing drag part").rect.center();
    events.borrow_mut().clear();
    again.set(true);
    fixture.frame(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::release(at)]);
    assert!(events.borrow().is_empty(), "a click without a drag changes nothing");
    fixture.idle(60);
    fixture.frame(vec![pointer::press(at)]);
    let mut first = None;
    let mut second = None;
    let mut third = None;
    for distance in 1..100 {
        fixture.frame(vec![pointer::moved(at + vec2(distance as f32, 0.0))]);
        let last = events.borrow().last().cloned();
        if let Some((TrimSide::Outgoing, event)) = last {
            if event.value() == Some(&1) && first.is_none() {
                first = Some(distance);
            }
            if event.value() == Some(&2) {
                second.get_or_insert(distance);
            }
            if event.value() == Some(&3) {
                third = Some(distance);
                break;
            }
        }
    }
    let _first = first.expect("drag reached one frame");
    let second = second.expect("drag reached two frames");
    let third = third.expect("drag reached three frames");
    let step = third - second;
    fixture.frame(vec![pointer::moved(at)]);
    assert!(events.borrow().last().is_some_and(|(_, e)| matches!(e, DragEvent::Update(0))));
    let count = events.borrow().len();
    fixture.frame(vec![pointer::moved(at + vec2(step as f32 * 0.1, 0.0))]);
    assert_eq!(events.borrow().len(), count, "a sub-step move keeps zero");
    let target = at + vec2((third + step) as f32, 0.0);
    fixture.frame(vec![pointer::moved(target)]);
    let count = events.borrow().len();
    fixture.frame(vec![pointer::moved(target)]);
    assert_eq!(events.borrow().len(), count, "an unchanged frame count emits no update");
    fixture.frame(vec![pointer::release(target)]);
    let got = events.borrow();
    assert!(got.iter().any(|(_, e)| matches!(e, DragEvent::Begin(_))));
    assert!(got.iter().any(|(_, e)| matches!(e, DragEvent::Commit(4))));
    assert_eq!(got.iter().filter(|(_, e)| matches!(e, DragEvent::Commit(_))).count(), 1);
    drop(got);
    events.borrow_mut().clear();
    fixture.idle(60);
    fixture.frame(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::moved(target)]);
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.frame(vec![pointer::release(target)]);
    let got = events.borrow();
    assert!(got.iter().any(|(_, e)| matches!(e, DragEvent::Cancel)));
    assert!(!got.iter().any(|(_, e)| matches!(e, DragEvent::Commit(_))));
}

/// The trim readouts are read at a glance while trimming: the timecodes and shift counters are set larger than the
/// buttons' captions under them.
#[trial]
fn the_trim_readouts_are_set_larger_than_the_button_captions() {
    let mut fixture = Fixture::new(|ui| {
        let _ = TrimMonitor::new("Trim", TrimPicture::new(None, "Left"), TrimPicture::new(None, "Right"), TrimSide::Both, TrimKind::Roll)
            .counters(("00:00:04:22".into(), "+7".into(), "-7".into(), "00:00:04:23".into()))
            .show(ui);
    });
    fixture.room(vec2(800.0, 400.0)).settle();
    let height = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect.height()).unwrap_or_default();
    let caption = height("+1");
    assert!(caption > 0.0, "the +1 button's caption is painted");
    for readout in ["00:00:04:22", "+7", "00:00:04:23"] {
        assert!(height(readout) > caption, "{readout} is larger than the button captions");
    }
}

/// The outline of `around` on a 4:3 frame in a wide preview: the bounds and the stroke's alpha of every stroked rect
/// the preview paints.
fn outlines(around: OutlineAround) -> (egui::Rect, Vec<(egui::Rect, u8)>) {
    let mut fixture = Fixture::new(move |ui| {
        let frame = Some((egui::TextureId::default(), vec2(640.0, 480.0)));
        FramePreview::new("Reference", frame).outline(Tone::Accent).outline_around(around).show(ui);
    });
    fixture.room(vec2(640.0, 300.0)).settle();
    let view = fixture.by_label("Reference").expect("the preview").rect;
    let strokes = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(r) if r.stroke.width > 0.0 && r.fill.a() == 0 => Some((shape.visual_bounding_rect(), r.stroke.color.a())),
            _ => None,
        })
        .collect();
    (view, strokes)
}

/// A ganged view is outlined round the whole view, past the room a narrower picture leaves beside it; a trim side's
/// outline stays round its picture, narrower than the view. The view's outline, a mark that the view follows another,
/// is quieter than the picture's (half-strength focus line against the tone's full ink).
#[trial]
fn a_view_outline_runs_round_the_whole_view_and_a_picture_outline_round_the_picture() {
    let (view, round_view) = outlines(OutlineAround::View);
    let spanning: Vec<u8> =
        round_view.iter().filter(|(r, _)| view.expand(0.5).contains_rect(*r) && r.width() > view.width() - 1.0).map(|(_, a)| *a).collect();
    assert!(!spanning.is_empty(), "the outline spans the view {view:?}: {round_view:?}");
    let (view, round_picture) = outlines(OutlineAround::Picture);
    assert!(!round_picture.is_empty(), "the picture is outlined");
    assert!(round_picture.iter().all(|(r, _)| r.width() < view.width() - 1.0), "the outline stays round the narrower picture: {round_picture:?}");
    let loudest_picture = round_picture.iter().map(|(_, a)| *a).max().unwrap_or_default();
    assert!(spanning.iter().all(|a| *a < loudest_picture), "the view's outline {spanning:?} is quieter than the picture's {loudest_picture}");
}
