//! A resizable dialog whose body fills its room opens at the default body size it names, its title and footer around
//! that body.

use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::layout_components::Stack;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::snapshot::layer_rects;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// The body a filling stack took and the dialog's layer, in a dialog whose default body size is `body`.
fn shown(body: Vec2) -> (Rect, Rect) {
    let took = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&took);
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        Dialog::new("Export")
            .opened(Bind::bound(&mut open))
            .resizable(true)
            .default_body_size(body)
            .buttons([FooterButton::new("OK", DialogRole::Accept)])
            .show(ui, |ui, _| {
                let fill = Stack::new().fill().show(ui, |_, _| {});
                if !ui.is_sizing_pass() {
                    seen.set(fill.output.rect);
                }
            });
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).settle();
    let layers = layer_rects(fixture.ctx());
    assert_eq!(layers.len(), 1, "one dialog layer");
    (took.get(), layers[0])
}

/// q188: a filling body measures no size, so a resizable dialog sized from its content gave it no height. The default
/// body size gives it room: a larger default grows the body by as much, inside a layer that also holds the title and
/// the footer.
#[trial]
fn a_filling_body_takes_the_dialogs_default_body_size() {
    let grow = Vec2::new(120.0, 90.0);
    let (small, small_layer) = shown(Vec2::new(500.0, 300.0));
    let (large, large_layer) = shown(Vec2::new(500.0, 300.0) + grow);
    assert!(small.height() > 0.0 && small.width() > 0.0, "the filling body has room: {small:?}");
    assert!(((large.size() - small.size()) - grow).abs().max_elem() <= 1.0, "the body follows the default: {small:?} {large:?}");
    for (body, layer) in [(small, small_layer), (large, large_layer)] {
        assert!(layer.contains_rect(body) && layer.height() > body.height(), "the title and footer stand around the body: {body:?} {layer:?}");
    }
}
