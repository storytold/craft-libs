//! The real corner-click preview paints the same handles as the finished quad.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{Canvas, ToolHost, tool_pass};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Color32, CornerRadius, Pos2, Shape, Vec2};

use super::{PerspectiveCropTool, PerspectiveInput};

fn filled_square(shapes: &[Shape], at: Pos2) -> Option<(Vec2, Color32)> {
    shapes.iter().find_map(|shape| match shape {
        Shape::Rect(rect)
            if rect.rect.center().distance(at) < 0.5 && rect.corner_radius == CornerRadius::ZERO && rect.fill != Color32::TRANSPARENT =>
        {
            Some((rect.rect.size(), rect.fill))
        }
        _ => None,
    })
}

#[trial]
fn clicked_and_pointer_handles_match_finished_quad_with_or_without_the_grid() {
    for show_grid in [false, true] {
        let size = Size::new(400.0, 300.0);
        let mut tool = PerspectiveCropTool::new();
        let mut fixture = Fixture::new(move |ui| {
            let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(200.0, 150.0), 1.0);
            let mut pass = tool.pass(PerspectiveInput { show_grid, ..Default::default() });
            let _ = Canvas::new("Document").document(size).view(view).show(ui, |ui, body| {
                let _ = pass.show_quad(ui, body.rect);
                if let Some(canvas) = tool_pass(&body.env) {
                    let _ = ToolHost::new().run(ui, &canvas, &mut pass);
                }
            });
        });
        fixture.settle();
        let center = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").center();
        let corners =
            [center + Vec2::new(-80.0, -65.0), center + Vec2::new(85.0, -55.0), center + Vec2::new(75.0, 60.0), center + Vec2::new(-65.0, 55.0)];
        let mut previews = Vec::new();

        for (i, corner) in corners.into_iter().enumerate() {
            fixture.frame(vec![pointer::moved(corner)]);
            fixture.frame(vec![pointer::press(corner)]);
            fixture.frame(vec![pointer::release(corner)]);
            if let Some(next) = corners.get(i + 1).copied() {
                let shapes = fixture.frame_shapes_with(vec![pointer::moved(next)]);
                for placed in &corners[..=i] {
                    previews.push(filled_square(&shapes, *placed).expect("each placed corner has a filled square"));
                }
                if i == 0 {
                    assert!(filled_square(&shapes, next).is_none(), "one click has no pointer corner yet");
                } else {
                    previews.push(filled_square(&shapes, next).expect("the preview pointer corner has a filled square"));
                }
            }
        }

        let shapes = fixture.frame_shapes_with(vec![pointer::moved(center)]);
        let finished = filled_square(&shapes, corners[0]).expect("finished quad has a filled square");
        assert_eq!(finished.0.x, finished.0.y);
        for preview in previews {
            assert_eq!(preview, finished, "preview and finished handles use the same size and fill");
        }
    }
}
