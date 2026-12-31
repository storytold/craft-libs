//! ⌘ on a corner of a box whose content refuses distorting (storytold/photocraft#25351).

use craft_behavior::geometry::{BoxAllow, BoxPart, BoxRules, BoxState, TransformMode, drag};
use craft_keymap::Mods;
use kurbo::{Point, Rect, Vec2};

fn start() -> BoxState {
    BoxState::from_rect(Rect::new(100.0, 100.0, 300.0, 601.0))
}

fn shearing() -> BoxRules {
    BoxRules::default().with_allow(BoxAllow::new(true, true, false).with_corner_shear(true))
}

fn dragged(corner: u8, by: Vec2, mods: Mods, rules: &BoxRules) -> BoxState {
    let start = start();
    let from = start.quad[usize::from(corner)];
    drag(&start, &start, BoxPart::Corner(corner), from, from + by, mods, rules)
}

fn moved_corners(state: &BoxState, by: Vec2) -> [bool; 4] {
    std::array::from_fn(|k| {
        let went: Vec2 = state.quad[k] - start().quad[k];
        assert!(went.hypot() < 1e-9 || (went - by).hypot() < 1e-9, "corner {k} moved by {went:?}, neither still nor with the drag");
        went.hypot() > 1e-9
    })
}

/// The side the drag mostly follows goes with the corner, so the box stays a parallelogram; the reference point keeps
/// its place in it. Measured in the reference application on this box: (100, 50), (30, 100) and (60, 80) from the top
/// left, (80, -20) and (-20, -80) from the bottom right.
#[test]
fn a_cmd_corner_drag_shears_a_box_that_refuses_distorting() {
    let [top, right, bottom, left] = [[true, true, false, false], [false, true, true, false], [false, false, true, true], [true, false, false, true]];
    for (corner, by, side) in [
        (0, (100.0, 50.0), top),
        (0, (30.0, 100.0), left),
        (0, (60.0, 80.0), left),
        // Past the opposite side the box mirrors; the drag does not stop there (measured).
        (0, (260.0, 300.0), left),
        (1, (-60.0, 20.0), top),
        (1, (20.0, -60.0), right),
        (2, (80.0, -20.0), bottom),
        (2, (-20.0, -80.0), right),
        (3, (60.0, 20.0), bottom),
        (3, (20.0, 60.0), left),
    ] {
        let by = Vec2::from(by);
        let state = dragged(corner, by, Mods::CMD, &shearing());
        assert_eq!(moved_corners(&state, by), side, "corner {corner} by {by:?}");
        assert!(state.is_parallelogram(), "corner {corner} by {by:?}");
        let centre: Point = state.quad[0].midpoint(state.quad[2]);
        assert!((state.pivot - centre).hypot() < 1e-6, "corner {corner} by {by:?}: the reference point stays central");
    }
}

/// The sides are the box's own: turned by 30°, a drag down the page runs mostly along its top side (measured).
#[test]
fn a_turned_box_picks_the_side_in_its_own_frame() {
    let start = start().turned_about_pivot(30_f64.to_radians());
    let by = Vec2::new(40.0, 80.0);
    let state = drag(&start, &start, BoxPart::Corner(0), start.quad[0], start.quad[0] + by, Mods::CMD, &shearing());
    let went: [f64; 4] = std::array::from_fn(|k| (state.quad[k] - start.quad[k]).hypot());
    assert!(went[0] > 1.0 && went[1] > 1.0 && went[2] < 1e-9 && went[3] < 1e-9, "the top side moves alone: {went:?}");
}

/// Everything else keeps its drag: other keys, content that distorts, content that does not skew, Scale mode, and a box
/// that does not ask for the shear (the Type tool's, shown only while ⌘ is held).
#[test]
fn only_a_plain_cmd_corner_of_such_a_box_shears() {
    let by = Vec2::new(40.0, 20.0);
    let same = |mods: Mods, plain: Mods, rules: &BoxRules, what: &str| {
        assert_eq!(dragged(0, by, mods, rules), dragged(0, by, plain, rules), "{what} scales as without ⌘");
    };
    same(Mods { shift: true, ..Mods::CMD }, Mods::SHIFT, &shearing(), "⇧");
    same(Mods { alt: true, ..Mods::CMD }, Mods::ALT, &shearing(), "⌥");
    let no_shear = shearing().with_allow(BoxAllow::new(true, true, false));
    same(Mods::CMD, Mods::NONE, &no_shear, "a box that does not ask for it");
    let no_skew = shearing().with_allow(BoxAllow::new(true, false, false).with_corner_shear(true));
    same(Mods::CMD, Mods::NONE, &no_skew, "content that refuses skewing");
    let mut scale = shearing();
    scale.mode = TransformMode::Scale;
    same(Mods::CMD, Mods::NONE, &scale, "Scale mode");

    let distorts = shearing().with_allow(BoxAllow::default().with_corner_shear(true));
    let state = dragged(0, by, Mods::CMD, &distorts);
    assert_eq!(moved_corners(&state, by), [true, false, false, false], "content that distorts moves the corner alone");
}
