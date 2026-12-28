//! Ctrl-click zooms to the maximum but a rectangle still fits its bounds (photocraft#31210).

use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::Navigator;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Modifiers, Rect, Vec2, pos2, vec2};

fn zoom(by: Option<Vec2>) -> CanvasView {
    let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
    let view = Rc::new(Cell::new(CanvasView::new(canvas, Point::new(900.0, 700.0), 1.0)));
    let shown = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        let _ = Navigator::new("Preview", Bind::bound(&mut given), Size::new(2000.0, 1500.0)).show(ui);
        shown.set(given);
    });
    fixture.settle();
    let preview = fixture.by_label("Preview").unwrap();
    fixture.hold(Modifiers::COMMAND);
    if by == Some(Vec2::ZERO) {
        fixture.drag_hold_at(preview.center(), vec2(24.0, 18.0)).release_at(preview.center());
    } else if let Some(delta) = by {
        fixture.drag(&preview, delta);
    } else {
        fixture.click(&preview);
    }
    fixture.settle();
    view.get()
}

#[trial]
fn click_and_rectangle_have_distinct_zoom_targets() {
    let click = zoom(None);
    assert_eq!(click.zoom, 128.0);
    assert!((click.center.x - 1000.0).abs() < 0.1);
    assert!((click.center.y - 750.0).abs() < 0.1);
    let returned = zoom(Some(Vec2::ZERO));
    assert!(returned.zoom > 1.0 && returned.zoom < click.zoom);
    let rect = zoom(Some(vec2(24.0, 18.0)));
    assert!(rect.zoom > 1.0 && rect.zoom < click.zoom);
    assert!(rect.center.x > click.center.x && rect.center.y > click.center.y);
}
