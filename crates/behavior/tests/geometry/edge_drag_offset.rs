//! An edge scales by the distance dragged, wherever beside it the press landed (storytold/photocraft#28326).

use craft_behavior::geometry::{BoxPart, BoxRules, BoxState, drag};
use craft_keymap::Mods;
use kurbo::{Affine, Point, Rect, Vec2};

fn upright() -> BoxState {
    BoxState::from_rect(Rect::new(200.0, 200.0, 400.0, 350.0))
}

/// The middle of edge `i` and the way out of the box across it.
fn edge(state: &BoxState, i: u8) -> (Point, Vec2) {
    let (a, b) = (state.quad[usize::from(i)], state.quad[(usize::from(i) + 1) % 4]);
    let along = (b - a).normalize();
    (a.midpoint(b), Vec2::new(along.y, -along.x))
}

fn dragged(start: &BoxState, i: u8, press: Point, by: Vec2, mods: Mods) -> BoxState {
    drag(start, start, BoxPart::Edge(i), press, press + by, mods, &BoxRules::default())
}

fn assert_same(a: &BoxState, b: &BoxState, what: &str) {
    assert!(a.quad.iter().zip(&b.quad).all(|(a, b)| (*a - *b).hypot() < 1e-6), "{what}: {:?} is not {:?}", a.quad, b.quad);
}

/// Measured in the reference application: +40, 0 from 5 px outside the right edge and from 6 px inside its middle handle.
#[test]
fn a_press_beside_the_right_edge_gives_the_measured_box() {
    let start = upright();
    let want = BoxState::from_rect(Rect::new(200.0, 185.0, 440.0, 365.0));
    for x in [405.0, 394.0] {
        assert_same(&dragged(&start, 1, Point::new(x, 275.0), Vec2::new(40.0, 0.0), Mods::NONE), &want, &format!("pressed at x {x}"));
    }
}

#[test]
fn every_edge_moves_by_the_drag_wherever_the_press_landed() {
    let upright_box = upright();
    let turned = BoxState::new(upright_box.quad.map(|c| Affine::rotate_about(0.5, Point::new(300.0, 275.0)) * c), upright_box.pivot);
    for start in [upright(), turned] {
        for i in 0..4u8 {
            let (middle, out) = edge(&start, i);
            let along = Vec2::new(-out.y, out.x);
            for mods in [Mods::NONE, Mods::SHIFT, Mods::ALT] {
                let exact = dragged(&start, i, middle, out * 40.0, mods);
                let moved = (edge(&exact, i).0 - middle).dot(out);
                assert!((moved - 40.0).abs() < 1e-6, "edge {i} moved by {moved}");
                for (across, beside) in [(5.0, 0.0), (-6.0, 0.0), (5.0, 50.0), (-6.0, -50.0)] {
                    let press = middle + out * across + along * beside;
                    let what = format!("edge {i} with {mods:?}, pressed {across} across and {beside} along");
                    assert_same(&dragged(&start, i, press, out * 40.0, mods), &exact, &what);
                }
            }
        }
    }
}

#[test]
fn a_tiny_drag_beside_an_edge_does_not_jump() {
    let start = upright();
    for i in 0..4u8 {
        let (middle, out) = edge(&start, i);
        for across in [5.0, -6.0] {
            let state = dragged(&start, i, middle + out * across, out * 0.01, Mods::NONE);
            let most = state.quad.iter().zip(&start.quad).map(|(a, b)| (*a - *b).hypot()).fold(0.0, f64::max);
            assert!(most > 0.0 && most < 0.1, "edge {i} pressed {across} px across it moved a corner by {most}");
        }
    }
}

/// On a box in perspective a press on the edge itself, also away from its middle, still has the edge pass through the
/// pointer.
#[test]
fn a_press_on_a_perspective_edge_keeps_the_edge_under_the_pointer() {
    let quad = [Point::new(0.0, 0.0), Point::new(100.0, 10.0), Point::new(100.0, 60.0), Point::new(0.0, 80.0)];
    let start = BoxState::new(quad, Point::new(50.0, 40.0));
    let press = quad[1].lerp(quad[2], 0.2);
    let to = press + Vec2::new(15.0, 3.0);
    let state = dragged(&start, 1, press, to - press, Mods::SHIFT);
    let (a, b) = (state.quad[1], state.quad[2]);
    let off = (to - a).cross((b - a).normalize());
    assert!(off.abs() < 1e-6, "the edge passes {off} beside the pointer");
}
