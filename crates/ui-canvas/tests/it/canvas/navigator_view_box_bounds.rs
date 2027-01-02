//! The upright Navigator view box stops at the picture, not at the panel (photocraft#31197).
use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, PartKey};
use craft_ui::canvas::{AppPaint, Navigator, NavigatorPreview};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Rect, pos2, vec2};
use std::cell::Cell;
use std::rc::Rc;

#[trial]
fn the_view_box_matches_the_visible_part_of_the_picture() {
    for (w, h) in [(1200.0, 900.0), (1200.0, 100.0), (400.0, 100.0)] {
        let seen = Rc::new(Cell::new((Id::NULL, Rect::NOTHING)));
        let kept = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let view = CanvasView::new(Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h)), Point::new(500.0, 125.0), 1.0);
            let target = Rc::clone(&kept);
            let paint = AppPaint::new(move |_, rect| target.set((target.get().0, rect)));
            let out = Navigator::new("Preview", Bind::given(view), Size::new(1000.0, 250.0)).preview(NavigatorPreview::Paint(paint)).show(ui);
            kept.set((out.response.id, kept.get().1));
        });
        fixture.room(vec2(380.0, 320.0)).settle();
        let (id, image) = seen.get();
        let proxy = fixture.part_rect(id, PartKey::new("proxy")).unwrap();
        let scale = image.width() / 1000.0;
        assert!((proxy.width() - w.min(1000.0) * scale).abs() < 1.0, "{proxy:?} {image:?}");
        assert!((proxy.height() - h.min(250.0) * scale).abs() < 1.0, "{proxy:?} {image:?}");
    }
}
