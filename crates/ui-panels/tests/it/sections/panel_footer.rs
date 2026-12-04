//! A panel's footer: a spaced footer (`FooterEdge::Spaced`) stands its content clear below the end of the body's
//! scrolling view, where an open one meets it.

use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::sections::{FooterEdge, Panel};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// The rect the body's scrolling view shows and the footer button's rect, in a panel with a tall body and `edge`.
fn view_and_button(edge: FooterEdge) -> (Rect, Rect) {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let footer = Cell::new(Rect::NOTHING);
        let mut view = Rect::NOTHING;
        Panel::new("Narration")
            .footer_edge(edge)
            .footer(|ui, _| footer.set(Button::new("Add to timeline").show(ui).response.rect))
            .show(ui, |ui, _| {
                view = ui.clip_rect();
                for row in 0..40 {
                    let _ = Button::new(format!("Row {row}")).show(ui);
                }
            });
        out.set((view, footer.get()));
    });
    fixture.room(Vec2::new(320.0, 240.0)).settle();
    seen.get()
}

#[trial]
fn a_spaced_footer_stands_clear_below_the_bodys_view() {
    let (view, button) = view_and_button(FooterEdge::Spaced);
    assert!(button.is_positive() && view.is_positive(), "the panel shows its body and footer: {view:?} {button:?}");
    assert!(view.max.y < button.min.y - 1.0, "the body's view {view:?} runs on to the spaced footer's button {button:?}");
    let (open_view, open_button) = view_and_button(FooterEdge::Open);
    let (gap, open_gap) = (button.min.y - view.max.y, open_button.min.y - open_view.max.y);
    assert!(gap > open_gap + 1.0, "the spaced footer stands further below the view ({gap}) than an open one ({open_gap})");
}
