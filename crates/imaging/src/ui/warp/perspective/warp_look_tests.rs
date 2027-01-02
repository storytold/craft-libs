//! The Warp view leaves the picture clear inside the plane (photocraft#31102).

use super::{PerspectiveWarp, Plane, PlaneMode, Point};
use craft_behavior::CanvasView;
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, trial};
use egui::Shape;

#[trial]
fn layout_has_thirds_and_filled_pins_while_warp_has_rings() {
    let plane = Plane::identity([Point::new(60.0, 60.0), Point::new(300.0, 60.0), Point::new(300.0, 240.0), Point::new(60.0, 240.0)]);
    for (mode, grid, filled) in [(PlaneMode::Layout, 4, 4), (PlaneMode::Warp, 0, 0)] {
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
            Canvas::new("Document")
                .view(view)
                .show(ui, |ui, body| PerspectiveWarp::new("Planes", Bind::given(vec![plane]), mode, 0).show_at(ui, body.rect));
        });
        fixture.room(egui::vec2(400.0, 300.0)).settle();
        let shapes = fixture.frame_shapes();
        let mut thirds = 0;
        let mut discs = 0;
        let mut rings = 0;
        for shape in shapes {
            match shape {
                Shape::Circle(pin) if pin.fill.a() > 0 => discs += 1,
                Shape::Circle(pin) if pin.stroke.width > 0.0 => rings += 1,
                Shape::Path(path) if path.points.len() == 2 => thirds += 1,
                Shape::LineSegment { .. } => thirds += 1,
                _ => {}
            }
        }
        assert_eq!(thirds, grid, "{mode:?}");
        assert_eq!(discs, filled, "{mode:?}");
        assert!(rings >= 4, "{mode:?}");
    }
}
