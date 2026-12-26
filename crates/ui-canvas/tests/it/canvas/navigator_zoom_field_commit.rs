use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::buttons::Button;
use craft_ui::canvas::NavigatorZoomRow;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, vec2};
use std::cell::Cell;
use std::rc::Rc;

pub(super) fn editing(text: &str) -> (Fixture, Rc<Cell<CanvasView>>, Rc<Cell<usize>>) {
    let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::ORIGIN, 1.0)));
    let alerts = Rc::new(Cell::new(0));
    let shown = view.clone();
    let reported = alerts.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        let output = NavigatorZoomRow::new(Bind::bound(&mut current), Size::new(1600.0, 1000.0)).show(ui);
        if output.invalid_zoom.is_some() {
            reported.set(reported.get() + 1);
        }
        shown.set(current);
        Button::new("Elsewhere").show(ui);
    });
    if text.contains(',') {
        use craft_host::{AppInfo, Host};
        use std::sync::Arc;

        let (i18n, problems) = craft_i18n::I18n::from_owned([("de".to_owned(), String::new(), "@id\ttrial.zoom\tZoom\n".to_owned())], &["de"]);
        assert!(problems.is_empty());
        i18n.set_format(craft_i18n::Format::from_tag("de"));
        let host = Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build();
        fixture.host(Arc::new(host));
    }
    fixture.room(vec2(600.0, 200.0)).settle();
    let field = fixture.by_role(Role::SPIN_BUTTON)[0];
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).settle();
    (fixture, view, alerts)
}

pub(super) fn displayed(fixture: &Fixture) -> String {
    fixture.tree().run_texts_of(fixture.by_role(Role::SPIN_BUTTON)[0].node).concat()
}

#[trial]
fn typing_waits_for_enter_or_blur_and_escape_discards_it() {
    let (mut fixture, view, _) = editing("250");
    assert_eq!(view.get().zoom, 1.0);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(view.get().zoom, 1.0);
    assert_eq!(displayed(&fixture), "100");
    for blur in [true, false] {
        let (mut fixture, view, _) = editing("250");
        assert_eq!(view.get().zoom, 1.0);
        if blur {
            let outside = fixture.by_label("Elsewhere").unwrap();
            fixture.click(&outside).settle();
        } else {
            fixture.key(Key::Enter, Modifiers::NONE).settle();
        }
        assert_eq!(view.get().zoom, 2.5);
    }
}
