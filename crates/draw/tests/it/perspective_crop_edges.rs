//! The Perspective Crop quad's edge midpoint handles and its turn outside the quad (photocraft#11801), and the edge
//! drag's snap to the document bounds (photocraft#18081), through the tool's canvas.

use craft_behavior::geometry::SnapOptions;
use craft_behavior::kurbo::Point;
use craft_ui::testing::trial;
use egui::Modifiers;

use super::perspective_crop::{ALT, Rig, SHIFT, near};

/// An upright quad well inside the 400 x 300 document.
const UPRIGHT: [(f64, f64); 4] = [(100.0, 100.0), (300.0, 100.0), (300.0, 200.0), (100.0, 200.0)];

fn rig_with(quad: [(f64, f64); 4], snap: Option<SnapOptions>) -> Rig {
    let mut rig = Rig::snapping(snap);
    rig.set(quad);
    rig.fixture.frame(Vec::new());
    rig
}

fn shown(rig: &Rig) -> [Point; 4] {
    rig.quad().expect("the quad stays")
}

/// How far `p` lies off the line through `a` and `b`.
fn off_line(p: Point, a: Point, b: Point) -> f64 {
    ((b - a).cross(p - a) / (b - a).hypot()).abs()
}

#[trial]
fn an_edge_midpoint_drag_moves_that_edge_and_keeps_the_others() {
    let mut rig = rig_with(UPRIGHT, None);
    rig.drag((200.0, 200.0), (200.0, 150.0), Modifiers::NONE);
    assert!(near(rig.quad(), [(100.0, 100.0), (300.0, 100.0), (300.0, 150.0), (100.0, 150.0)]), "{:?}", rig.quad());

    // A slanted right side: both bottom corners stay on the lines through their sides, and move by different amounts.
    let slanted = [(100.0, 50.0), (300.0, 50.0), (320.0, 250.0), (100.0, 250.0)];
    let mut rig = rig_with(slanted, None);
    rig.drag((210.0, 250.0), (210.0, 200.0), Modifiers::NONE);
    let q = shown(&rig);
    let p = slanted.map(|(x, y)| Point::new(x, y));
    assert!(q[2].y < p[2].y && q[3].y < p[3].y, "the bottom edge moved up: {q:?}");
    assert!(off_line(q[3], p[0], p[3]) < 1e-6 && off_line(q[2], p[1], p[2]) < 1e-6, "the corners slide along their sides: {q:?}");
    assert!(q[2].x < p[2].x && q[3].x == p[3].x, "the slanted side's corner moves in, the upright one straight up: {q:?}");
    assert_eq!(q[..2], p[..2], "the top edge stays");
}

#[trial]
fn a_corner_wins_over_an_edge_midpoint_within_both_reaches() {
    // On a quad 6 units wide the top edge's midpoint is within a corner's reach of the top left corner.
    let small = [(100.0, 100.0), (106.0, 100.0), (106.0, 200.0), (100.0, 200.0)];
    let mut rig = rig_with(small, None);
    rig.drag((100.0, 100.0), (90.0, 80.0), Modifiers::NONE);
    assert!(near(rig.quad(), [(90.0, 80.0), (106.0, 100.0), (106.0, 200.0), (100.0, 200.0)]), "{:?}", rig.quad());
}

#[trial]
fn shift_scales_from_the_opposite_edge_and_alt_moves_it_the_other_way() {
    // 200 x 100 dragged to a height of 87.5 keeps its aspect: 175 x 87.5 about the top edge's centre.
    let mut rig = rig_with(UPRIGHT, None);
    rig.drag((200.0, 200.0), (200.0, 187.5), SHIFT);
    assert!(near(rig.quad(), [(112.5, 100.0), (287.5, 100.0), (287.5, 187.5), (112.5, 187.5)]), "{:?}", rig.quad());

    let mut rig = rig_with(UPRIGHT, None);
    rig.drag((200.0, 200.0), (200.0, 180.0), ALT);
    assert!(near(rig.quad(), [(100.0, 120.0), (300.0, 120.0), (300.0, 180.0), (100.0, 180.0)]), "{:?}", rig.quad());
}

#[trial]
fn a_drag_outside_the_quad_turns_it_about_its_centre() {
    let mut rig = rig_with(UPRIGHT, None);
    let centre = Point::new(200.0, 150.0);
    let (from, to) = (Point::new(380.0, 150.0), Point::new(380.0, 250.0));
    rig.drag((from.x, from.y), (to.x, to.y), Modifiers::NONE);
    let q = shown(&rig);
    let (sin, cos) = ((to - centre).atan2() - (from - centre).atan2()).sin_cos();
    let want = UPRIGHT.map(|(x, y)| {
        let v = Point::new(x, y) - centre;
        (centre.x + v.x * cos - v.y * sin, centre.y + v.x * sin + v.y * cos)
    });
    assert!(near(Some(q), want), "turned by the pointer's angle about the centre: {q:?}");
}

#[trial]
fn an_edge_with_a_side_of_no_length_moves_straight() {
    // The bottom left corner sits on the top left: the left side has no length.
    let folded = [(100.0, 100.0), (300.0, 100.0), (300.0, 200.0), (100.0, 100.0)];
    let mut rig = rig_with(folded, None);
    rig.drag((200.0, 150.0), (200.0, 180.0), Modifiers::NONE);
    assert!(near(rig.quad(), [(100.0, 100.0), (300.0, 100.0), (300.0, 230.0), (100.0, 130.0)]), "{:?}", rig.quad());
}

#[trial]
fn an_edge_drag_snaps_its_midpoint_within_eight_points_of_the_document_edge() {
    let snap = SnapOptions::default();
    let mut off = snap;
    off.on = false;
    let mut no_bounds = snap;
    no_bounds.document_bounds = false;
    // The right edge's midpoint (300, 150) dropped near the document's right edge at x 400.
    for (options, end, lands) in [(snap, 393.0, 400.0), (snap, 390.0, 390.0), (off, 393.0, 393.0), (no_bounds, 393.0, 393.0)] {
        let mut rig = rig_with(UPRIGHT, Some(options));
        rig.drag((300.0, 150.0), (end, 150.0), Modifiers::NONE);
        let want = [(100.0, 100.0), (lands, 100.0), (lands, 200.0), (100.0, 200.0)];
        assert!(near(rig.quad(), want), "snap {}, bounds {}, end {end}: {:?}", options.on, options.document_bounds, rig.quad());
    }
}

#[trial]
fn an_edge_on_slanted_sides_snaps_its_midpoint_onto_the_bound_it_reached() {
    // The bottom edge's sides run diagonally, so its midpoint (300, 250) can only move along (1, 1): dropped at
    // (343, 293), within reach of the bottom bound only, the edge slides until its midpoint is on y 300.
    let slanted = [(50.0, 50.0), (150.0, 50.0), (350.0, 250.0), (250.0, 250.0)];
    let want = [(50.0, 50.0), (150.0, 50.0), (400.0, 300.0), (300.0, 300.0)];
    let mut rig = rig_with(slanted, Some(SnapOptions::default()));
    rig.drag((300.0, 250.0), (343.0, 293.0), Modifiers::NONE);
    assert!(near(rig.quad(), want), "{:?}", rig.quad());
    let mut rig = rig_with(slanted, None);
    rig.drag((300.0, 250.0), (343.0, 293.0), Modifiers::NONE);
    assert!(!near(rig.quad(), want), "without snap the drag is projected: {:?}", rig.quad());
}

#[trial]
fn an_edge_dropped_exactly_on_a_bound_keeps_its_midpoint_there() {
    let slanted = [(50.0, 50.0), (150.0, 50.0), (350.0, 250.0), (250.0, 250.0)];
    let mut rig = rig_with(slanted, Some(SnapOptions::default()));
    rig.drag((300.0, 250.0), (343.0, 300.0), Modifiers::NONE);
    assert!(near(rig.quad(), [(50.0, 50.0), (150.0, 50.0), (400.0, 300.0), (300.0, 300.0)]), "{:?}", rig.quad());
}

#[trial]
fn a_snap_that_would_throw_the_edge_far_along_a_shallow_path_is_dropped() {
    // The bottom edge's sides run almost upright, so reaching x 400 would carry the midpoint far down: the drag stays
    // as it would without snap.
    let steep = [(385.0, 10.0), (385.0, 110.0), (393.0, 290.0), (393.0, 190.0)];
    let mut snapped = rig_with(steep, Some(SnapOptions::default()));
    snapped.drag((393.0, 240.0), (398.0, 245.0), Modifiers::NONE);
    let mut free = rig_with(steep, None);
    free.drag((393.0, 240.0), (398.0, 245.0), Modifiers::NONE);
    let (a, b) = (shown(&snapped), shown(&free));
    assert!(a.iter().zip(b).all(|(p, q)| p.distance(q) < 1e-6), "snapped {a:?}, free {b:?}");
}
