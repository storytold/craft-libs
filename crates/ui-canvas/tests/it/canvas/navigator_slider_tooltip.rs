//! The Navigator's slider and percentage field have distinct names (photocraft#31205).

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::NavigatorZoomRow;
use craft_ui::contract::Bind;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Rect, vec2};

#[trial]
fn zoom_slider_shows_its_own_name_on_hover() {
    let view = CanvasView::new(Rect::ZERO, Point::new(1000.0, 750.0), 1.0);
    let mut fixture = Fixture::new(move |ui| {
        let _ = NavigatorZoomRow::new(Bind::given(view), Size::new(2000.0, 1500.0)).show(ui);
    });
    fixture.room(vec2(420.0, 180.0)).settle();
    let field = fixture.by_label("Zoom").expect("zoom field");
    let slider = fixture.by_label("Zoom slider").expect("zoom slider");
    assert_eq!(fixture.by_role(Role::SPIN_BUTTON)[0].node, field.node);
    assert_eq!(fixture.by_role(Role::SLIDER)[0].node, slider.node);
    fixture.frame(vec![pointer::moved(slider.center())]);
    fixture.advance(craft_ui::contract::tooltip::DELAY).settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Zoom slider"));
}
