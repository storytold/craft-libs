//! The thumbnail and the view box offer the same pointing hand (photocraft#31211).

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::Navigator;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{CursorIcon, Rect, pos2, vec2};

#[trial]
fn both_areas_offer_a_hand_and_ctrl_offers_a_magnifier() {
    let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
    let mut view = CanvasView::new(canvas, Point::new(1000.0, 750.0), 1.0);
    let mut fixture = Fixture::new(move |ui| {
        let _ = Navigator::new("Preview", Bind::bound(&mut view), Size::new(2000.0, 1500.0)).show(ui);
    });
    let os = craft_host::target::Os::Windows;
    fixture.os(os);
    fixture.settle();
    let preview = fixture.by_label("Preview").unwrap();
    let center = preview.center();
    let outside = center + vec2(preview.rect.width() * 0.3, 0.0);
    for at in [center, outside] {
        fixture.hold(egui::Modifiers::NONE).frame(vec![pointer::moved(at)]);
        assert_eq!(fixture.cursor_icon(), CursorIcon::PointingHand);
        fixture.hold(craft_keymap::Mods::CMD.to_egui(os)).frame(vec![pointer::moved(at)]);
        assert_eq!(fixture.cursor_icon(), CursorIcon::ZoomIn);
    }
}
