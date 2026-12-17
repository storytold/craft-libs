//! #17970: the Zoom checkbox explains continuous drag zoom through the words service.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{NavigateBar, NavigationOptions};
use craft_ui::contract::Bind;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::env::{Words, WordsOverride, with_env};
use craft_ui::testing::{Fixture, pointer, trial};

#[trial]
fn scrubby_zoom_hover_explains_both_directions_and_uses_localized_words() {
    for localized in [false, true] {
        let words = Arc::new(Words::new(move |word| {
            (localized && word.id == "navigateBar.scrubbyZoomTip").then(|| "Localized continuous zoom hint".to_owned())
        }));
        let state = Rc::new(RefCell::new((CanvasView::new(egui::Rect::ZERO, Point::new(1000.0, 750.0), 1.0), NavigationOptions::default(), false)));
        let shown = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |env| env.words = Some(WordsOverride::Replace(Arc::clone(&words))),
                |ui| {
                    let (view, options, out) = &mut *shown.borrow_mut();
                    NavigateBar::zoom(Bind::bound(view), Size::new(2000.0, 1500.0), options, Bind::bound(out)).show(ui);
                },
            );
        });
        fixture.room(egui::vec2(1400.0, 180.0)).settle();
        let before = *state.borrow();
        let scrubby = fixture.by_label("Scrubby Zoom").expect("the Zoom checkbox is present");
        assert!(fixture.by_role(Role::CHECK_BOX).iter().any(|checkbox| checkbox.node == scrubby.node));
        fixture.frame(vec![pointer::moved(scrubby.center())]);
        fixture.advance(craft_ui::contract::tooltip::DELAY).settle();
        let visible = fixture.texts().iter().any(|run| {
            if localized {
                run.text == "Localized continuous zoom hint"
            } else {
                ["drag", "left", "right", "zoom out", "zoom in", "continuous"].iter().all(|part| run.text.contains(*part))
            }
        });
        assert!(visible, "hover shows the direction explanation, with English fallback or the supplied translation");
        assert_eq!(*state.borrow(), before, "hover changes neither navigation options nor the view");
    }
}
