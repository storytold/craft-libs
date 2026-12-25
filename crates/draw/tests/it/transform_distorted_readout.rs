//! What the transform fields read of a leaned or distorted box (storytold/photocraft#28330). The numbers were measured in
//! the reference application on a 500 by 300 box at 200, 200.

use craft_behavior::geometry::quad::{BoxState, Parts};
use craft_behavior::kurbo::{Rect, Vec2};
use craft_behavior::{Anchor9, EditEvent, GestureId, Mixed};
use craft_draw::ui::transform::{TransformEdit, TransformPreset, TransformRow, TransformSession};
use craft_ui::testing::trial;
use std::sync::Arc;

const FRAME: Rect = Rect::new(200.0, 200.0, 700.0, 500.0);

/// How far each corner goes, from the top left clockwise. The corners are the box's own, also once it is turned.
type Offsets = [(f64, f64); 4];

const STAY: (f64, f64) = (0.0, 0.0);

fn session() -> TransformSession {
    TransformSession::new(FRAME)
}

fn drag_to(s: &mut TransformSession, states: &[BoxState]) {
    let id = GestureId::new(1);
    s.apply(TransformEdit::Box(EditEvent::begin(id, Mixed::Mixed, Arc::from(""), None)), 0.0);
    for state in states {
        s.apply(TransformEdit::Box(EditEvent::update(id, *state)), 0.0);
    }
    s.apply(TransformEdit::Box(EditEvent::commit(id, Mixed::Mixed, states[states.len() - 1])), 0.0);
    s.settle(0.0, false);
}

fn offset(state: &BoxState, by: Offsets) -> BoxState {
    let mut quad = state.quad;
    for (corner, (x, y)) in quad.iter_mut().zip(by) {
        *corner += Vec2::new(x, y);
    }
    BoxState::new(quad, state.pivot)
}

fn drag(s: &mut TransformSession, by: Offsets) {
    let to = offset(s.state(), by);
    drag_to(s, &[to]);
}

/// Types an angle or a skew, or a size after one.
fn type_fields(s: &mut TransformSession, set: impl Fn(&mut Parts)) {
    edit_fields(s, true, set);
}

fn edit_fields(s: &mut TransformSession, typed: bool, set: impl Fn(&mut Parts)) {
    let mut to = s.state().parts(FRAME, s.skew_v());
    set(&mut to);
    let mut row = TransformRow::new(s.state().with_parts(FRAME, s.skew_v(), to), to.skew_v);
    row.typed = typed;
    s.apply(TransformEdit::Fields(EditEvent::set(Mixed::Mixed, row, Arc::from(""), None)), 0.0);
    s.settle(0.0, false);
}

/// `want` is W and H in percent, then the angle, H skew and V skew in degrees.
#[track_caller]
fn assert_reads(s: &TransformSession, want: [f64; 5], what: &str) {
    let p = s.parts();
    let got = [p.w * 100.0, p.h * 100.0, p.angle, p.skew_h, p.skew_v];
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.011), "{what}: reads {got:?}, not {want:?}");
}

const PLAIN: [f64; 5] = [100.0, 100.0, 0.0, 0.0, 0.0];

#[trial]
fn a_dragged_box_reads_its_longer_sides() {
    let cases: [(&str, Offsets, [f64; 5]); 17] = [
        ("top left inward", [(100.0, 50.0), STAY, STAY, STAY], PLAIN),
        ("top right inward", [STAY, (-100.0, 50.0), STAY, STAY], PLAIN),
        ("bottom right inward", [STAY, STAY, (-100.0, -50.0), STAY], PLAIN),
        ("bottom left inward", [STAY, STAY, STAY, (100.0, -50.0)], PLAIN),
        ("top left outward", [(-100.0, -50.0), STAY, STAY, STAY], [120.42, 113.50, 4.76, 20.71, 0.0]),
        ("top right outward", [STAY, (100.0, -50.0), STAY, STAY], [120.42, 113.50, -4.76, -20.71, 0.0]),
        ("bottom right outward", [STAY, STAY, (100.0, 50.0), STAY], [120.42, 113.50, 4.76, 20.71, 0.0]),
        ("bottom left outward", [STAY, STAY, STAY, (-100.0, 50.0)], [120.42, 113.50, -4.76, -20.71, 0.0]),
        ("top right up", [STAY, (0.0, -90.0), STAY, STAY], [100.0, 130.0, 0.0, 0.0, -10.20]),
        ("top edge along itself", [(100.0, 0.0), (100.0, 0.0), STAY, STAY], [100.0, 100.0, 0.0, -18.43, 0.0]),
        ("left edge along itself", [(0.0, 50.0), STAY, STAY, (0.0, 50.0)], [100.0, 100.0, 0.0, 0.0, -5.71]),
        ("right edge along itself", [STAY, (0.0, 50.0), (0.0, 50.0), STAY], [100.0, 100.0, 0.0, 0.0, 5.71]),
        ("perspective, top narrower", [(100.0, 0.0), (-100.0, 0.0), STAY, STAY], [100.0, 100.0, 0.0, 18.43, 0.0]),
        ("perspective, top wider", [(-100.0, 0.0), (100.0, 0.0), STAY, STAY], [140.0, 100.0, 0.0, -18.43, 0.0]),
        ("perspective, right taller", [STAY, (0.0, -50.0), (0.0, 50.0), STAY], [100.0, 133.33, 0.0, 0.0, -5.71]),
        ("two corners inward", [(100.0, 50.0), (-60.0, 20.0), STAY, STAY], [100.0, 93.33, 0.0, 12.09, 0.0]),
        ("opposite corners outward", [(-60.0, -20.0), STAY, (80.0, 40.0), STAY], [116.28, 111.23, 3.95, 17.19, 0.0]),
    ];
    for (what, by, want) in cases {
        let mut s = session();
        drag(&mut s, by);
        assert_reads(&s, want, what);

        // One corner after the other, in either order, and a box opened on those corners.
        for order in [[0, 1, 2, 3], [3, 2, 1, 0]] {
            let mut s = session();
            for corner in order {
                let mut one = [STAY; 4];
                one[corner] = by[corner];
                drag(&mut s, one);
            }
            assert_reads(&s, want, &format!("{what}, corners {order:?}"));
        }
        assert_reads(&TransformSession::with_state(FRAME, *s.state()), want, &format!("{what}, opened"));
    }
}

#[trial]
fn a_turned_or_flipped_box_reads_its_own_sides() {
    let along = |degrees: f64, by: f64| {
        let v = Vec2::from_angle(degrees.to_radians()) * by;
        (v.x, v.y)
    };
    // (turned by, flipped across, flipped down, then the corners go, reads)
    let cases: [(f64, bool, bool, Offsets, [f64; 5]); 9] = [
        (30.0, false, false, [STAY, along(120.0, 60.0), along(120.0, 60.0), STAY], [100.72, 99.29, 36.85, 6.85, 0.0]),
        (30.0, false, false, [along(30.0, 60.0), along(30.0, 60.0), STAY, STAY], [100.0, 100.0, 30.0, -11.31, 0.0]),
        (90.0, false, false, [(0.0, 50.0), (0.0, 50.0), STAY, STAY], [100.0, 100.0, 90.0, -9.46, 0.0]),
        (90.0, false, false, [STAY, (60.0, 0.0), (60.0, 0.0), STAY], [100.72, 99.29, 83.16, -6.84, 0.0]),
        (180.0, false, false, [(60.0, 0.0), (60.0, 0.0), STAY, STAY], [-100.0, -100.0, 0.0, 11.31, 0.0]),
        (0.0, true, false, [(60.0, 0.0), (60.0, 0.0), STAY, STAY], [-100.0, 100.0, 0.0, -11.31, 0.0]),
        (0.0, true, false, [(0.0, 50.0), STAY, STAY, (0.0, 50.0)], [-100.0, 100.0, 0.0, 0.0, 5.71]),
        (0.0, true, false, [(100.0, -50.0), STAY, STAY, STAY], [120.42, -113.50, 175.24, -20.71, 0.0]),
        (0.0, false, true, [STAY, (0.0, 50.0), (0.0, 50.0), STAY], [100.0, -100.0, 0.0, 0.0, 5.71]),
    ];
    for (angle, across, down, by, want) in cases {
        let mut s = session();
        if across {
            s.apply(TransformEdit::Preset(TransformPreset::FlipHorizontal), 0.0);
        }
        if down {
            s.apply(TransformEdit::Preset(TransformPreset::FlipVertical), 0.0);
        }
        type_fields(&mut s, |to| to.angle = angle);
        // Without a lean the fields show what was typed.
        assert_reads(&s, [if across { -100.0 } else { 100.0 }, if down { -100.0 } else { 100.0 }, angle, 0.0, 0.0], "before the drag");
        drag(&mut s, by);
        assert_reads(&s, want, &format!("turned {angle}, flipped {across} {down}, {by:?}"));
        // Moving the box changes none of it.
        drag(&mut s, [(13.0, -7.0); 4]);
        assert_reads(&s, want, "moved");
    }
}

#[trial]
fn a_flip_after_the_drag_reads_the_corners_it_gives() {
    let mut s = session();
    drag(&mut s, [(-100.0, -50.0), STAY, STAY, STAY]);
    s.apply(TransformEdit::Preset(TransformPreset::FlipHorizontal), 0.0);
    let p = TransformSession::<()>::with_state(FRAME, *s.state()).parts();
    assert!(p.w > 0.0 && p.h < 0.0, "{p:?}");
    assert_reads(&s, [p.w * 100.0, p.h * 100.0, p.angle, p.skew_h, p.skew_v], "flipped after the drag");
}

#[trial]
fn a_typed_v_skew_stays_until_a_drag_leans_the_box() {
    let mut s = session();
    type_fields(&mut s, |to| to.skew_v = 10.0);
    assert_reads(&s, [100.0, 100.0, 0.0, 0.0, 10.0], "typed");
    drag(&mut s, [(60.0, 0.0), (60.0, 0.0), STAY, STAY]);
    assert_reads(&s, [101.54, 101.95, 10.0, -1.31, 0.0], "then leaned");

    // A V skew typed beside an angle is no reading the corners give: moving and turning the box keep it.
    let mut s = session();
    type_fields(&mut s, |to| to.angle = 30.0);
    type_fields(&mut s, |to| to.skew_v = 10.0);
    let typed = s.parts();
    drag(&mut s, [(13.0, -7.0); 4]);
    assert_reads(&s, [100.0, 100.0, 30.0, typed.skew_h, 10.0], "moved");
    let turned = s.state().turned_about_pivot(20f64.to_radians());
    drag_to(&mut s, &[turned]);
    assert_reads(&s, [100.0, 100.0, 50.0, typed.skew_h, 10.0], "turned");

    // On an unturned box the typed V skew is also what the corners give. Turned, it is still the typed one.
    let mut s = session();
    type_fields(&mut s, |to| to.skew_v = 10.0);
    let turned = s.state().turned_about_pivot(20f64.to_radians());
    drag_to(&mut s, &[turned]);
    assert_reads(&s, [100.0, 100.0, 20.0, 0.0, 10.0], "typed, then turned");

    // The same box leaned by a drag reads its corners once turned, also after a typed width.
    let mut s = session();
    drag(&mut s, [STAY, (0.0, 50.0), (0.0, 50.0), STAY]);
    edit_fields(&mut s, false, |to| to.w = 1.5);
    assert!(s.parts().skew_v > 1.0, "the slope is the V skew: {:?}", s.parts());
    let turned = s.state().turned_about_pivot(20f64.to_radians());
    drag_to(&mut s, &[turned]);
    assert!(s.skew_v() == 0.0 && s.parts().angle > 21.0, "the slope went into the angle: {:?}", s.parts());
}

#[trial]
fn a_box_without_a_width_keeps_its_typed_v_skew_when_moved() {
    let mut s = session();
    type_fields(&mut s, |to| to.skew_v = 10.0);
    type_fields(&mut s, |to| to.w = 0.0);
    drag(&mut s, [(13.0, -7.0); 4]);
    assert_eq!(s.skew_v(), 10.0);

    // Collapsed by the drag itself, the right edge onto the left one.
    let mut s = session();
    type_fields(&mut s, |to| to.skew_v = 10.0);
    let [top_left, _, _, bottom_left] = s.state().quad;
    let pivot = s.state().pivot;
    drag_to(&mut s, &[BoxState::new([top_left, top_left, bottom_left, bottom_left], pivot)]);
    assert_eq!(s.skew_v(), 10.0);
}

#[trial]
fn a_typed_v_skew_of_a_distorted_box_stays_when_the_box_is_only_turned() {
    let mut s = session();
    drag(&mut s, [(100.0, 50.0), STAY, STAY, STAY]);
    type_fields(&mut s, |to| to.skew_v = 10.0);
    let typed = s.parts();
    let turned = s.state().turned_about_pivot(20f64.to_radians());
    drag_to(&mut s, &[turned]);
    let want = |angle: f64| [typed.w * 100.0, typed.h * 100.0, typed.angle + angle, typed.skew_h, 10.0];
    assert_reads(&s, want(20.0), "turned by a drag");
    s.apply(TransformEdit::Preset(TransformPreset::Rotate90Clockwise), 0.0);
    assert_reads(&s, want(110.0), "and by a quarter turn");
    // Distorted further, it reads its corners.
    drag(&mut s, [STAY, STAY, (90.0, 40.0), STAY]);
    assert_eq!(s.skew_v(), 0.0);
}

#[trial]
fn a_typed_v_skew_of_a_distorted_box_stays_when_the_box_is_only_scaled() {
    // About its centre a distorted box scales in the document, about any other point through its perspective.
    let cases = [Anchor9::Centre, Anchor9::TopLeft].into_iter().flat_map(|at| [(1.5, 1.0), (1.0, 0.6), (-0.8, 1.3)].map(|by| (at, by)));
    for (at, (kx, ky)) in cases {
        let mut s = session();
        let mut distorted = offset(s.state(), [(100.0, 50.0), STAY, STAY, STAY]);
        distorted.pivot = distorted.point_at(at);
        drag_to(&mut s, &[distorted]);
        type_fields(&mut s, |to| to.skew_v = 10.0);
        let scaled = s.state().scaled_about_pivot(kx, ky);
        drag_to(&mut s, &[scaled]);
        assert_eq!(s.skew_v(), 10.0, "scaled by {kx} and {ky} about {at:?}");
        // A corner pulled out of the scaled box leans it anew.
        drag(&mut s, [STAY, STAY, (90.0, 40.0), STAY]);
        assert_eq!(s.skew_v(), 0.0, "distorted after a scale by {kx} and {ky} about {at:?}");
    }
}

#[trial]
fn a_drag_reads_the_same_whatever_way_the_pointer_took() {
    let start = *session().state();
    let slid = offset(&start, [STAY, (0.0, 50.0), (0.0, 50.0), STAY]);
    let mut s = session();
    drag_to(&mut s, &[slid, start]);
    assert_reads(&s, PLAIN, "there and back");
    drag_to(&mut s, &[offset(&start, [(-100.0, -50.0), STAY, STAY, STAY]), slid]);
    assert_reads(&s, [100.0, 100.0, 0.0, 0.0, 5.71], "through a distorted box");
    // Slid back in a second drag, the box is a rectangle again and has no skew left.
    drag_to(&mut s, &[start]);
    assert_reads(&s, PLAIN, "slid back");
    assert!(s.undo());
    assert_reads(&s, [100.0, 100.0, 0.0, 0.0, 5.71], "undone");
}

#[trial]
fn a_lean_survives_the_warp_phase_and_two_flips() {
    let mut s = session();
    type_fields(&mut s, |to| to.angle = 180.0);
    drag(&mut s, [(60.0, 0.0), (60.0, 0.0), STAY, STAY]);
    let want = [-100.0, -100.0, 0.0, 11.31, 0.0];
    s.apply(TransformEdit::Warp(()), 0.0);
    s.apply(TransformEdit::LeaveWarp, 0.0);
    assert_reads(&s, want, "after the warp");
    s.settle(0.0, false);
    let revision = s.revision();
    for _ in 0..2 {
        s.apply_grouped_preset(TransformPreset::FlipHorizontal);
    }
    assert_reads(&s, want, "after two flips");
    assert!(s.revision() > revision);
}

#[trial]
fn two_quarter_turns_of_a_box_with_a_typed_skew_read_both_sides_negative() {
    let paired = || TransformSession::new(FRAME).paired_quarter_turn_readout();
    let mut s = paired();
    type_fields(&mut s, |to| to.skew_h = 20.0);
    let typed = s.parts();
    assert_reads(&s, [100.0, 100.0, 0.0, typed.skew_h, 0.0], "typed");
    for turn in [TransformPreset::Rotate90Clockwise, TransformPreset::Rotate90CounterClockwise] {
        let mut s = paired();
        type_fields(&mut s, |to| to.skew_h = 20.0);
        s.apply(TransformEdit::Preset(turn), 0.0);
        s.apply(TransformEdit::Preset(turn), 0.0);
        let p = s.parts();
        assert!(p.w < 0.0 && p.h < 0.0 && p.angle.abs() < 0.011, "two quarter turns: {p:?}");
        s.apply(TransformEdit::Preset(turn), 0.0);
        let p = s.parts();
        assert!(p.w > 0.0 && p.h > 0.0, "a third turn: {p:?}");
    }
    // The grouped path reads the same.
    let mut s = paired();
    type_fields(&mut s, |to| to.skew_h = 20.0);
    s.apply_grouped_preset(TransformPreset::Rotate90Clockwise);
    s.apply_grouped_preset(TransformPreset::Rotate90Clockwise);
    let p = s.parts();
    assert!(p.w < 0.0 && p.h < 0.0 && p.angle.abs() < 0.011, "grouped: {p:?}");
}
