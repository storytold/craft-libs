//! Where the contextual task bar's More menu opens (photocraft#19751): its end edge lines up with the More button's end
//! edge, so the menu reaches back over the bar, both below the button and above it near the window bottom. Near the
//! window's start edge the menu stays on screen.

use craft_behavior::kurbo::Point;
use craft_ui::buttons::Button;
use craft_ui::canvas_controls::{TaskBar, TaskBarPlace};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::access::Role;
use craft_ui::testing::canvas_story::on_canvas;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const SLACK: f32 = 1.5;

/// A crop frame's corners, in document points.
fn corners(left: f64, top: f64, right: f64, bottom: f64) -> Vec<Point> {
    vec![Point::new(left, top), Point::new(right, top), Point::new(right, bottom), Point::new(left, bottom)]
}

/// Opens the More menu of a task bar over `anchor`, in a window `height` points tall, and returns the window, the
/// button's rect and the menu's rect.
fn opened(anchor: Vec<Point>, height: f32) -> (Rect, Rect, Rect) {
    let anchor = Rc::new(RefCell::new((anchor, TaskBarPlace::default())));
    let shared = Rc::clone(&anchor);
    let mut fixture = Fixture::new(move |ui| {
        let _ = on_canvas(ui, |ui, area, _| {
            let mut held = shared.borrow_mut();
            let (points, place) = &mut *held;
            TaskBar::new("Crop", points, Bind::bound(place))
                .show(ui, area, |ui, cx| {
                    cx.more_menu(ui);
                    let _ = Button::new("Done").show(ui);
                })
                .output
        });
    });
    fixture.window(Vec2::new(1120.0, height));
    fixture.settle();
    let more = fixture.by_label("More options").expect("the bar has its More button");
    fixture.click(&more).settle();
    let menu = fixture.by_role(Role::MENU).first().map(|menu| menu.rect).expect("the More button opens its menu");
    (fixture.ctx().content_rect(), more.rect, menu)
}

/// Below the button, and above it when the bar sits at the window bottom, the menu's right edge is the button's.
#[trial]
fn the_more_menu_lines_up_its_end_edge_with_the_more_button() {
    let below = corners(120.0, 40.0, 520.0, 200.0);
    // A frame that fills the canvas puts the bar at the canvas bottom, which a short window ends just below.
    let at_bottom = corners(-2000.0, -2000.0, 3000.0, 3000.0);
    for (case, anchor, height, opens_below) in [("below", below, 720.0, true), ("above", at_bottom, 380.0, false)] {
        let (_, button, menu) = opened(anchor, height);
        let on_its_side = if opens_below { menu.top() >= button.bottom() - SLACK } else { menu.bottom() <= button.top() + SLACK };
        assert!(on_its_side, "{case}: the menu {menu:?} opens on its side of {button:?} without covering it");
        assert!((menu.right() - button.right()).abs() < SLACK, "{case}: the menu {menu:?} ends where the button {button:?} ends");
        assert!(menu.left() < button.left(), "{case}: the menu {menu:?} reaches left of the button {button:?}");
    }
}

/// With the bar at the window's left edge the menu has no room to reach left of the button: it stays on screen.
#[trial]
fn the_more_menu_stays_on_screen_near_the_left_edge() {
    let (window, button, menu) = opened(corners(-3000.0, 40.0, -2600.0, 200.0), 720.0);
    assert!(menu.left() >= window.left() - SLACK, "the menu {menu:?} stays inside the window {window:?}");
    assert!(menu.right() > button.right(), "the menu {menu:?} reaches past the button {button:?} instead");
}
