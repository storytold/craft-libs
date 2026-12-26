//! Real pointer drags through the Crop overlay, seen through its public geometry and guide output.

use craft_behavior::Axis;
use craft_behavior::geometry::CropBox;
use craft_ui::testing::trial;
use egui::Vec2;

use super::{RECT, Rig, Setup};

#[trial]
fn ordinary_crop_edges_and_corners_snap_without_reporting_guide_lines() {
    let guide = 140.0;
    for (auto_center, from_y, by) in
        [(false, RECT.center().y, Vec2::new(38.0, 0.0)), (true, RECT.center().y, Vec2::new(19.0, 0.0)), (false, RECT.y0, Vec2::new(38.0, 19.0))]
    {
        let mut setup = Setup::image(0.0, auto_center);
        setup.snap_x = Some(guide);
        let mut rig = Rig::new(CropBox::upright(RECT), setup);
        let from = rig.at(RECT.x0, from_y);
        rig.press(from);
        rig.move_to(from + by);
        assert!((rig.rect().x0 - guide).abs() < 1e-6, "the edge snaps: {:?}", rig.rect());
        assert!(rig.seen.borrow().snapped.is_empty(), "the handle reports no guide lines");
        rig.release(from + by);
        assert!((rig.rect().x0 - guide).abs() < 1e-6, "release keeps the snapped geometry");
        assert_eq!(rig.events().last(), Some(&"commit"));
    }
}

#[trial]
fn drawing_a_new_crop_rectangle_reports_the_guide_that_snapped_its_corner() {
    let guide = 260.0;
    let mut setup = Setup::untouched();
    setup.snap_x = Some(guide);
    let mut rig = Rig::new(CropBox::upright(RECT), setup);
    let from = rig.at(140.0, 110.0);
    let to = rig.at(258.0, 195.0);
    rig.press(from);
    rig.move_to(to);
    assert!((rig.rect().x1 - guide).abs() < 1e-6, "the new corner snaps");
    assert!(
        rig.seen.borrow().snapped.iter().any(|line| line.along == Axis::Y && line.position == guide),
        "the new rectangle still reports the vertical guide"
    );
    rig.release(to);
    assert_eq!(rig.events().last(), Some(&"commit"));
}
