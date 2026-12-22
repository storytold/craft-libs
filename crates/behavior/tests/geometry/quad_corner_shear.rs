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

/// The corner takes its neighbour on the top or bottom edge along, so the box stays a parallelogram; the reference
/// point keeps its place in it.
#[test]
fn a_cmd_corner_drag_shears_a_box_that_refuses_distorting() {
    let by = Vec2::new(40.0, 20.0);
    for (corner, edge) in
        [(0, [true, true, false, false]), (1, [true, true, false, false]), (2, [false, false, true, true]), (3, [false, false, true, true])]
    {
        let state = dragged(corner, by, Mods::CMD, &shearing());
        assert_eq!(moved_corners(&state, by), edge, "corner {corner}");
        assert!(state.is_parallelogram(), "corner {corner}");
        let centre: Point = state.quad[0].midpoint(state.quad[2]);
        assert!((state.pivot - centre).hypot() < 1e-6, "corner {corner}: the reference point stays central");
    }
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
