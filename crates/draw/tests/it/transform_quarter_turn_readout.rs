//! photocraft#19623: command-origin readout, with unchanged transform geometry.
use craft_behavior::geometry::quad::BoxState;
use craft_behavior::kurbo::Rect;
use craft_behavior::{Anchor9, EditEvent, Mixed};
use craft_draw::ui::transform::{TransformBar, TransformEdit, TransformPreset, TransformSession, TransformSettings};
use craft_ui::{
    contract::Bind,
    testing::{Fixture, trial},
};
use egui::{Key, Modifiers};
use std::{cell::RefCell, rc::Rc};
const FRAME: Rect = Rect::new(100.0, 100.0, 400.0, 300.0);
struct Host {
    fixture: Fixture,
    session: Rc<RefCell<TransformSession>>,
}
fn host(opt_in: bool) -> Host {
    host_of(FRAME, opt_in)
}
fn host_of(frame: Rect, opt_in: bool) -> Host {
    host_with(frame, opt_in, TransformSettings::default())
}
fn host_with(frame: Rect, opt_in: bool, settings: TransformSettings) -> Host {
    let mut session = TransformSession::new(frame);
    if opt_in {
        session = session.paired_quarter_turn_readout();
    }
    let session = Rc::new(RefCell::new(session));
    let shown = session.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = TransformBar::new("Transform", &*shown.borrow(), Bind::given(settings.clone())).show(ui);
        for edit in out.edits {
            shown.borrow_mut().apply(edit, 0.0);
        }
        shown.borrow_mut().settle(0.0, false);
    });
    fixture.window(egui::vec2(2400.0, 600.0)).settle();
    Host { fixture, session }
}
fn value(h: &Host, label: &str) -> f64 {
    let node = h.fixture.by_label(label).unwrap();
    let text = h.fixture.tree().value_of(node.node).unwrap();
    text.trim_end_matches(['%', '°']).trim().parse().unwrap()
}
fn readout(h: &Host) -> [f64; 3] {
    [value(h, "Width"), value(h, "Height"), value(h, "Angle")]
}
fn preset(h: &mut Host, p: TransformPreset) {
    h.session.borrow_mut().apply(TransformEdit::Preset(p), 0.0);
    h.session.borrow_mut().settle(0.0, false);
    h.fixture.settle();
}
fn type_into(h: &mut Host, label: &str, text: &str) {
    let target = h.fixture.by_label(label).unwrap();
    h.fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Tab, Modifiers::NONE).settle();
}
#[trial]
fn paired_quarter_turns_both_signs_use_signed_scales_only_on_the_second_click() {
    for (p, sign) in [(TransformPreset::Rotate90Clockwise, 1.0), (TransformPreset::Rotate90CounterClockwise, -1.0)] {
        let mut h = host(true);
        let mut expected = BoxState::from_rect(FRAME);
        for i in 1..=4 {
            let (x, y, a) = p.scale_and_turn();
            expected = expected.scaled_about_pivot(x, y).turned_about_pivot(a);
            preset(&mut h, p);
            assert_eq!(*h.session.borrow().state(), expected, "readout never changes the preset quad");
            let want = match i {
                1 => [100.0, 100.0, sign * 90.0],
                2 => [-100.0, -100.0, 0.0],
                3 => [100.0, 100.0, -sign * 90.0],
                _ => [100.0, 100.0, 0.0],
            };
            for (got, want) in readout(&h).into_iter().zip(want) {
                assert!((got - want).abs() < 0.01, "turn{i}: {got}/{want}");
            }
        }
    }
}
#[trial]
fn direct_and_dragged_half_turns_and_default_sessions_keep_conventional_readout() {
    for opt_in in [false, true] {
        let mut direct = host(opt_in);
        preset(&mut direct, TransformPreset::Rotate180);
        assert_eq!([value(&direct, "Width"), value(&direct, "Height")], [100.0, 100.0]);
        assert!((value(&direct, "Angle").abs() - 180.0).abs() < 0.01);
        let mut dragged = host(opt_in);
        let state = dragged.session.borrow().state().turned_about_pivot(std::f64::consts::PI);
        dragged.session.borrow_mut().apply(TransformEdit::Box(EditEvent::set(Mixed::Mixed, state, "Rotate".into(), None)), 0.0);
        dragged.fixture.settle();
        assert_eq!([value(&dragged, "Width"), value(&dragged, "Height")], [100.0, 100.0]);
        assert!((value(&dragged, "Angle").abs() - 180.0).abs() < 0.01);
    }
    let mut old = host(false);
    preset(&mut old, TransformPreset::Rotate90Clockwise);
    preset(&mut old, TransformPreset::Rotate90Clockwise);
    assert_eq!([value(&old, "Width"), value(&old, "Height")], [100.0, 100.0]);
}
#[trial]
fn paired_turn_hint_follows_undo_redo_and_is_reset_by_a_box_edit() {
    let mut h = host(true);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    assert_eq!(readout(&h), [-100.0, -100.0, 0.0]);
    assert!(h.session.borrow_mut().undo());
    h.fixture.settle();
    assert_eq!(readout(&h), [100.0, 100.0, 90.0]);
    assert!(h.session.borrow_mut().redo());
    h.fixture.settle();
    assert_eq!(readout(&h), [-100.0, -100.0, 0.0]);
    let state = *h.session.borrow().state();
    h.session.borrow_mut().apply(TransformEdit::Box(EditEvent::set(Mixed::Mixed, state, "Box edit".into(), None)), 0.0);
    h.fixture.settle();
    assert_eq!([value(&h, "Width"), value(&h, "Height")], [100.0, 100.0]);
    assert!((value(&h, "Angle").abs() - 180.0).abs() < 0.01);
}
#[trial]
fn unchanged_fields_preserve_exact_quad_and_edits_use_the_displayed_scale_branch() {
    let mut h = host(true);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    let before = *h.session.borrow().state();
    for (label, text) in [("Width", "-100"), ("Height", "-100"), ("Angle", "0")] {
        type_into(&mut h, label, text);
        assert_eq!(*h.session.borrow().state(), before);
    }
    type_into(&mut h, "Width", "-50");
    assert_eq!(value(&h, "Width"), -50.0);
    assert_eq!(value(&h, "Angle"), 0.0);
    let before_angle = *h.session.borrow().state();
    type_into(&mut h, "Angle", "45");
    assert_eq!(value(&h, "Angle"), 45.0);
    assert_eq!(*h.session.borrow().state(), before_angle.turned_about_pivot(45.0_f64.to_radians()), "one displayed angle edit is one rotation");
    let after = *h.session.borrow().state();
    assert_ne!(after, before);
    let mut flip = host(true);
    preset(&mut flip, TransformPreset::Rotate90Clockwise);
    preset(&mut flip, TransformPreset::Rotate90Clockwise);
    let before_flip = *flip.session.borrow().state();
    type_into(&mut flip, "Width", "100");
    assert_eq!(readout(&flip), [100.0, -100.0, 0.0], "changing a displayed sign does not leave a stale inverted readout");
    assert_eq!(*flip.session.borrow().state(), before_flip.scaled_about_pivot(-1.0, 1.0), "the single width sign edit reflects only its axis");
    match h.session.borrow_mut().commit() {
        craft_draw::ui::transform::TransformRequest::Apply(result) => assert_eq!(result.state, after),
        other => panic!("{other:?}"),
    };
}
#[trial]
fn a_straight_lines_length_typed_with_the_other_sign_clears_the_pair_hint() {
    for (frame, label) in [(Rect::new(20.0, 40.0, 220.0, 40.0), "Width"), (Rect::new(20.0, 40.0, 20.0, 240.0), "Height")] {
        let mut h = host_of(frame, true);
        preset(&mut h, TransformPreset::Rotate90Clockwise);
        preset(&mut h, TransformPreset::Rotate90Clockwise);
        assert_eq!((value(&h, label), value(&h, "Angle")), (-100.0, 0.0), "{label} after two quarter turns");
        type_into(&mut h, label, "100");
        assert_eq!((value(&h, label), value(&h, "Angle")), (100.0, 0.0), "{label} typed positive");
    }
}
/// A box skewed onto one line has one length, so a W or H typed with the other sign turns both readings: it reads as typed.
#[trial]
fn a_skewed_lines_length_typed_with_the_other_sign_clears_the_pair_hint() {
    for label in ["Width", "Height"] {
        let mut h = host_of(Rect::new(0.0, 0.0, 100.0, 200.0), true);
        preset(&mut h, TransformPreset::Rotate90Clockwise);
        preset(&mut h, TransformPreset::Rotate90Clockwise);
        type_into(&mut h, "Horizontal skew", "45");
        type_into(&mut h, "Vertical skew", "45");
        assert_eq!((value(&h, label), value(&h, "Angle")), (-100.0, 0.0), "{label} after two quarter turns");
        let line = *h.session.borrow().state();
        type_into(&mut h, label, "50");
        assert_eq!((value(&h, label), value(&h, "Angle")), (50.0, 0.0), "{label} typed positive");
        let got = *h.session.borrow().state();
        let mirrored = |i: usize| line.pivot + (line.quad[i] - line.pivot) * -0.5;
        assert!((0..4).all(|i| got.quad[i].distance(mirrored(i)) < 1e-6), "{label}: {got:?}");
    }
}
/// Against a frame of no width, a W typed with the other sign mirrors a box that got a width once: it then reads as typed.
#[trial]
fn a_width_the_frame_lacks_typed_with_the_other_sign_clears_the_pair_hint() {
    let mut h = host_of(Rect::new(100.0, 100.0, 100.0, 300.0), true);
    let (before, wide) = (*h.session.borrow().state(), BoxState::from_rect(FRAME));
    h.session.borrow_mut().apply(TransformEdit::Box(EditEvent::set(Mixed::Same(before), wide, "Distort".into(), None)), 0.0);
    h.fixture.settle();
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    assert_eq!(value(&h, "Width"), -100.0, "after two quarter turns");
    type_into(&mut h, "Width", "100");
    assert_eq!(value(&h, "Width"), 100.0, "typed positive");
}
#[trial]
fn flip_vertical_keeps_its_signed_height_and_later_presets_clear_the_pair_hint() {
    let mut h = host(true);
    preset(&mut h, TransformPreset::FlipVertical);
    assert_eq!(readout(&h), [100.0, -100.0, 0.0]);
    let mut pair = host(true);
    preset(&mut pair, TransformPreset::Rotate90Clockwise);
    preset(&mut pair, TransformPreset::Rotate90Clockwise);
    preset(&mut pair, TransformPreset::FlipVertical);
    let raw = pair.session.borrow().state().parts(FRAME, 0.0);
    for (got, want) in readout(&pair).into_iter().zip([raw.w * 100.0, raw.h * 100.0, raw.angle]) {
        assert!((got - want).abs() < 0.01);
    }
}

#[trial]
fn cancelled_box_gesture_restores_origin_and_new_session_does_not_inherit_it() {
    let mut h = host(true);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    let state = *h.session.borrow().state();
    let id = craft_behavior::GestureId::new(17);
    h.session.borrow_mut().apply(TransformEdit::Box(EditEvent::begin(id, Mixed::Same(state), "Rotate".into(), None)), 0.0);
    h.session.borrow_mut().apply(TransformEdit::Box(EditEvent::update(id, state.turned_about_pivot(0.2))), 0.0);
    h.session
        .borrow_mut()
        .apply(TransformEdit::Box(EditEvent::cancel(id, craft_behavior::CancelReason::UndoDuringGesture, Some(Mixed::Same(state)))), 0.0);
    h.fixture.settle();
    assert_eq!(*h.session.borrow().state(), state);
    assert_eq!(readout(&h), [-100.0, -100.0, 0.0]);
    *h.session.borrow_mut() = TransformSession::with_state(FRAME, state).paired_quarter_turn_readout();
    h.fixture.settle();
    assert_eq!([value(&h, "Width"), value(&h, "Height")], [100.0, 100.0]);
    assert!((value(&h, "Angle").abs() - 180.0).abs() < 0.01);
}
#[trial]
fn grouped_quarter_turns_read_the_pair_and_undo_together_to_the_start() {
    let mut h = host(true);
    for _ in 0..2 {
        h.session.borrow_mut().apply_grouped_preset(TransformPreset::Rotate90Clockwise);
        h.session.borrow_mut().settle(0.0, false);
        h.fixture.settle();
    }
    assert_eq!(readout(&h), [-100.0, -100.0, 0.0], "a grouped pair reads like an ordinary pair");
    assert!(h.session.borrow_mut().undo());
    h.fixture.settle();
    assert_eq!(readout(&h), [100.0, 100.0, 0.0], "one undo takes back the whole run");
    assert!(h.session.borrow_mut().redo());
    h.fixture.settle();
    assert_eq!(readout(&h), [-100.0, -100.0, 0.0], "redo brings back the pair's readout");
}
fn assert_reads(h: &Host, want: [f64; 3], why: &str) {
    let got = readout(h);
    assert!(got.iter().zip(want).all(|(got, want)| (got - want).abs() < 0.01), "{why}: {got:?} instead of {want:?}");
}
/// The session keeps the open box of each undo step whose W is 0: an undo past a later flat box reads and opens the
/// earlier one with its own angle.
#[trial]
fn a_flat_width_of_an_earlier_undo_step_opens_with_its_own_angle() {
    let mut h = host(false);
    type_into(&mut h, "Width", "0");
    let flat = *h.session.borrow().state();
    for (label, text) in [("Width", "50"), ("X position", "400"), ("Angle", "30"), ("Width", "0")] {
        type_into(&mut h, label, text);
    }
    assert_reads(&h, [0.0, 0.0, 30.0], "the later flat box");
    while *h.session.borrow().state() != flat {
        assert!(h.session.borrow_mut().undo(), "the undo steps lead back to the first flat box");
    }
    h.fixture.settle();
    assert_reads(&h, [0.0, 0.0, 0.0], "the earlier flat box");
    type_into(&mut h, "Width", "25");
    assert_reads(&h, [25.0, 25.0, 0.0], "opened");
}

/// A pivot edit on a flat box holds the picked corner in place when the width opens.
#[trial]
fn a_pivot_edit_on_a_flat_box_holds_the_corner_when_width_opens() {
    let mut h = host(false);
    type_into(&mut h, "Width", "0");
    let anchor = Anchor9::BottomRight;
    let flat_x = h.session.borrow().state().point_at(anchor).x;
    assert!((flat_x - 250.0).abs() < 1e-6, "the flat box is at x = {flat_x}");
    h.session.borrow_mut().apply(TransformEdit::Pivot(anchor), 0.0);
    h.session.borrow_mut().settle(0.0, false);
    h.fixture.settle();
    type_into(&mut h, "Width", "100");
    let state = *h.session.borrow().state();
    let corner = state.point_at(anchor);
    assert!(state.pivot.distance(corner) < 1e-6, "the pivot is at the bottom-right corner: {state:?}");
    assert!((corner.x - flat_x).abs() < 1e-6, "the corner stays at x = {flat_x}: {corner:?}");
}

/// A box that replaced a flat one and is then collapsed elsewhere does not open as the replaced one.
#[trial]
fn a_box_collapsed_after_replacing_a_flat_box_stays_collapsed() {
    let mut h = host(false);
    type_into(&mut h, "Angle", "30");
    type_into(&mut h, "Width", "0");
    assert_reads(&h, [0.0, 0.0, 30.0], "the original flat box");

    let replacement = BoxState::from_rect(Rect::new(440.0, 140.0, 520.0, 260.0));
    h.session.borrow_mut().apply(TransformEdit::Box(EditEvent::set(Mixed::Mixed, replacement, "Replace box".into(), None)), 0.0);
    h.fixture.settle();

    let point = BoxState::from_rect(Rect::new(550.0, 350.0, 550.0, 350.0));
    h.session.borrow_mut().apply(TransformEdit::Box(EditEvent::set(Mixed::Mixed, point, "Collapse box".into(), None)), 0.0);
    h.fixture.settle();
    assert_reads(&h, [0.0, 0.0, 0.0], "the collapsed replacement");
    type_into(&mut h, "Width", "50");
    assert_eq!(*h.session.borrow().state(), point);
}
/// A flat box keeps the paired readout it was flattened with when it is moved, so its angle stays and a W typed negative
/// opens the box the way it faced.
#[trial]
fn a_flat_box_moved_after_a_pair_of_turns_keeps_its_readout() {
    let mut h = host(true);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    let turned = *h.session.borrow().state();
    type_into(&mut h, "Width", "0");
    let by = craft_behavior::kurbo::Vec2::new(10.0, 0.0);
    let moved = h.session.borrow().state().moved(by);
    h.session.borrow_mut().apply(TransformEdit::Box(EditEvent::set(Mixed::Mixed, moved, "Move".into(), None)), 0.0);
    h.fixture.settle();
    assert_reads(&h, [0.0, 0.0, 0.0], "moved");
    type_into(&mut h, "Width", "-100");
    let (got, want) = (*h.session.borrow().state(), turned.moved(by));
    assert!((0..4).all(|i| got.quad[i].distance(want.quad[i]) < 1e-6), "{got:?} instead of {want:?}");
}
/// The session's parts read a mirrored flat box as the fields show it: before and after a turn past a quarter turn, after
/// an undo and once the flat side is open again.
#[trial]
fn the_parts_of_a_turned_flat_box_are_the_ones_the_fields_show() {
    fn assert_parts(h: &Host, want: [f64; 3], why: &str) {
        let parts = h.session.borrow().parts();
        let got = [parts.w * 100.0, parts.h * 100.0, parts.angle];
        assert!(got.iter().zip(want).all(|(got, want)| (got - want).abs() < 1e-6), "{why}: {got:?} instead of {want:?}");
    }
    let settings = TransformSettings { aspect_linked: false, ..TransformSettings::default() };
    for paired in [false, true] {
        let mut h = host_with(FRAME, paired, settings.clone());
        for (label, text) in [("Angle", "10"), ("Width", "-100"), ("Height", "0")] {
            type_into(&mut h, label, text);
        }
        assert_reads(&h, [-100.0, 0.0, 10.0], "flat");
        assert_parts(&h, [-100.0, 0.0, 10.0], "flat");
        let turned = h.session.borrow().state().turned_about_pivot(100f64.to_radians());
        h.session.borrow_mut().apply(TransformEdit::Box(EditEvent::set(Mixed::Mixed, turned, "Rotate".into(), None)), 0.0);
        assert_parts(&h, [-100.0, 0.0, 110.0], "turned, before the session settles");
        h.fixture.settle();
        assert_reads(&h, [-100.0, 0.0, 110.0], "turned");
        assert_parts(&h, [-100.0, 0.0, 110.0], "turned");
        assert!(h.session.borrow_mut().undo());
        h.fixture.settle();
        assert_parts(&h, [-100.0, 0.0, 10.0], "after an undo");
        assert!(h.session.borrow_mut().redo());
        h.fixture.settle();
        type_into(&mut h, "Height", "50");
        // An open rectangle reads as its half turn only with the paired readout, in the fields as in the parts.
        let opened = if paired { [-100.0, 50.0, 110.0] } else { [100.0, -50.0, -70.0] };
        assert_reads(&h, opened, "opened");
        assert_parts(&h, opened, "opened");
    }
}
/// A field edit that changes nothing after a flat box was moved records no undo step: the next undo takes the move back.
#[trial]
fn an_edit_without_effect_on_a_moved_flat_box_records_no_step() {
    let mut h = host_of(Rect::new(100.0, 200.0, 400.0, 200.0), false);
    type_into(&mut h, "Width", "0");
    let flat = *h.session.borrow().state();
    let moved = flat.moved(craft_behavior::kurbo::Vec2::new(10.0, 5.0));
    h.session.borrow_mut().apply(TransformEdit::Box(EditEvent::set(Mixed::Mixed, moved, "Move".into(), None)), 0.0);
    h.fixture.settle();
    type_into(&mut h, "Height", "50");
    assert_eq!(*h.session.borrow().state(), moved, "a line has no height to scale");
    assert!(h.session.borrow_mut().undo());
    assert_eq!(*h.session.borrow().state(), flat);
}
/// The bar's fields do not show in the Warp phase; a W left at 0 still opens after the warp is left.
#[trial]
fn a_flat_width_opens_after_the_warp_phase() {
    let mut h = host(false);
    type_into(&mut h, "Angle", "30");
    type_into(&mut h, "Width", "0");
    h.session.borrow_mut().apply(TransformEdit::Warp(()), 0.0);
    h.fixture.settle();
    assert!(h.fixture.by_label("Width").is_none(), "the Warp phase hides the fields");
    h.session.borrow_mut().apply(TransformEdit::LeaveWarp, 0.0);
    h.fixture.settle();
    assert_reads(&h, [0.0, 0.0, 30.0], "after the warp");
    type_into(&mut h, "Width", "50");
    assert_reads(&h, [50.0, 50.0, 30.0], "opened");
}
/// A box leaned by a typed H skew still reads two quarter turns the same way as the pair.
#[trial]
fn two_quarter_turns_of_a_box_with_a_typed_skew_read_the_pair() {
    let mut h = host(true);
    type_into(&mut h, "Horizontal skew", "10");
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    assert_eq!(readout(&h), [-100.0, -100.0, 0.0]);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    let raw = h.session.borrow().state().parts(FRAME, 0.0);
    assert!((value(&h, "Width") - raw.w * 100.0).abs() < 0.01, "a third turn ends the pair");
}
/// A typed skew after the pair keeps no half turn through a flip: the readout is the corners'.
#[trial]
fn a_flip_after_a_typed_skew_on_a_pair_reads_the_corners() {
    let mut h = host(true);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    preset(&mut h, TransformPreset::Rotate90Clockwise);
    type_into(&mut h, "Horizontal skew", "10");
    preset(&mut h, TransformPreset::FlipHorizontal);
    let [w, height, angle] = readout(&h);
    assert!((w - 100.0).abs() < 0.01 && (height + 100.0).abs() < 0.01 && angle.abs() < 0.01, "{w} {height} {angle}");
}
/// A negative size typed on a box turned past a quarter turn keeps its typed half-turn reading only with the opt-in:
/// a default session reads the geometric decomposition, in the bar and in `parts`.
#[trial]
fn a_default_session_reads_a_mirrored_rectangle_geometrically() {
    let mut h = host(false);
    type_into(&mut h, "Angle", "120");
    type_into(&mut h, "Width", "-50");
    let raw = h.session.borrow().state().parts(FRAME, 0.0);
    for (got, want) in readout(&h).into_iter().zip([raw.w * 100.0, raw.h * 100.0, raw.angle]) {
        assert!((got - want).abs() < 0.01, "{got}/{want}");
    }
    let parts = h.session.borrow().parts();
    assert!((parts.w - raw.w).abs() < 1e-9 && (parts.h - raw.h).abs() < 1e-9 && (parts.angle - raw.angle).abs() < 1e-9, "{parts:?}");
}
