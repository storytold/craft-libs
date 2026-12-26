//! The Navigator keeps an inactive zoom row before a document opens (photocraft#31212).
use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::navigator_panel::NavigatorPanel;
use craft_ui::contract::Bind;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, pos2, vec2};

#[trial]
fn opening_a_document_keeps_the_zoom_row_in_place() {
    let row = |empty| {
        let mut f = Fixture::new(move |ui| {
            let panel = if empty {
                NavigatorPanel::empty("Navigator")
            } else {
                let view = CanvasView::new(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)), Point::new(500.0, 500.0), 1.0);
                NavigatorPanel::new("Navigator", Bind::given(view), Size::new(1000.0, 1000.0))
            };
            let _ = panel.show(ui);
        });
        f.room(vec2(340.0, 390.0)).settle();
        let field = f.by_role(Role::SPIN_BUTTON)[0];
        if empty {
            assert!(f.tree().value_of(field.node).unwrap_or_default().is_empty());
            for control in [field, f.by_label("Zoom Out").unwrap(), f.by_label("Zoom In").unwrap(), f.by_role(Role::SLIDER)[0]] {
                assert!(f.tree().is_disabled_key(control.node));
            }
        } else {
            assert!(!f.tree().is_disabled_key(field.node));
        }
        field.rect
    };
    assert_eq!(row(true), row(false));
}
