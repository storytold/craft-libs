//! Rotate View's label scrubs the view in physical screen pixels, without changing field typing.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_host::{AppInfo, Host};
use craft_i18n::{Format, I18n};
use craft_ui::canvas::NavigateBar;
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

fn bar(start: f64, ppp: f32) -> (Fixture, Rc<Cell<CanvasView>>) {
    let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(25.0, 17.0), 0.75).rotation(start)));
    let shown = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        NavigateBar::rotate_view(Bind::bound(&mut current)).show(ui);
        shown.set(current);
    });
    fixture.pixels_per_point(ppp).room(vec2(900.0, 180.0)).settle();
    (fixture, view)
}

fn caption(fixture: &Fixture) -> Pos2 {
    fixture.texts().iter().find(|text| text.text == "Rotation Angle").expect("the visible Rotation Angle label").rect.center()
}

#[trial]
fn rotation_label_updates_live_by_screen_pixels_at_each_display_scale() {
    for ppp in [1.0, 2.0] {
        let (mut fixture, view) = bar(0.0, ppp);
        let before = view.get();
        let from = caption(&fixture);
        fixture.frame(vec![pointer::moved(from)]).settle();
        assert_eq!(fixture.cursor_icon(), egui::CursorIcon::ResizeHorizontal, "the standard scrub cursor");
        let by = vec2(20.0 / ppp, 0.0);
        fixture.drag_hold_at(from, by).settle();
        assert_eq!(view.get().rotation, 20.0, "twenty physical pixels turn twenty degrees before release at {ppp}x");
        fixture.release_at(from + by).settle();
        assert_eq!(view.get().rotation, 20.0, "release keeps the live angle");
        let from = caption(&fixture);
        fixture.drag_at(from, vec2(-40.0 / ppp, 0.0)).settle();
        assert_eq!(view.get().rotation, -20.0, "left subtracts at the same rate");
        assert_eq!(view.get().center, before.center);
        assert_eq!(view.get().zoom, before.zoom);
    }
}

#[trial]
fn rotation_label_shift_drag_is_ten_times_faster() {
    let (mut fixture, view) = bar(0.0, 1.0);
    let from = caption(&fixture);
    fixture.hold(Modifiers::SHIFT).drag_at(from, vec2(10.0, 0.0)).settle();
    assert_eq!(view.get().rotation, 100.0, "ten screen pixels with Shift add one hundred degrees");
}

#[trial]
fn rotation_label_stops_at_both_signed_endpoints_without_wrapping() {
    for (start, by, end) in [(170.0, 60.0, 180.0), (-170.0, -60.0, -180.0)] {
        let (mut fixture, view) = bar(start, 1.0);
        let from = caption(&fixture);
        fixture.drag_hold_at(from, vec2(by, 0.0)).settle();
        assert_eq!(view.get().rotation, end, "live scrub stays at the nearest bound");
        fixture.release_at(from + vec2(by, 0.0)).settle();
        assert_eq!(view.get().rotation, end, "commit must not fold -180 to +180");
    }
}

#[trial]
fn rotation_field_preserves_main_commit_rules_and_signed_endpoints() {
    for (tag, positive, negative) in [("en-US", "12.5", "-12.5"), ("de-DE", "12,5", "-12,5")] {
        let (mut fixture, view) = bar(0.0, 1.0);
        let (i18n, problems) = I18n::from_owned(Vec::new(), &["en"]);
        assert!(problems.is_empty(), "{problems:?}");
        i18n.set_format(Format::from_tag(tag));
        let app = AppInfo { id: "rotate-angle-test", name: "Rotate Angle test", version: "0" };
        fixture.host(Arc::new(Host::builder(app).i18n(Arc::new(i18n)).build())).settle();
        for (text, expected) in [(positive, 13.0), (negative, -13.0), ("+20", 20.0), ("-180", -180.0), ("180", 180.0)] {
            let field = fixture.by_label("Rotation Angle").expect("the angle field");
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(view.get().rotation, expected, "{tag}, {text}: label scrubbing preserves the existing commit rules");
        }
    }
}
