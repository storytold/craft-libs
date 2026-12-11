//! Titled panels in a row with a most height (`MostHeight::Share`), under a stack that fills and above a bar: the
//! share is of the flow's whole height, so in the real run, where the stack above has taken its share, the row keeps
//! the content height its measure found and its panels show their content (a 2D view's Information and Histogram row
//! under its image, either panel alone or both).

use craft_ui::buttons::Button;
use craft_ui::contract::{MostHeight, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::sections::{HeaderAction, Panel};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const ROOM: Vec2 = Vec2::new(800.0, 600.0);

#[derive(Clone, Copy, Default)]
struct Seen {
    above: Option<Rect>,
    row: Option<Rect>,
    panels: [Option<Rect>; 2],
    /// The Information panel's wrapping text.
    text: Option<Rect>,
    bar: Option<Rect>,
}

/// What the last real run drew with the Information and Histogram panels as `shown` says.
fn seen(shown: [bool; 2]) -> Seen {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show(ui, |ui, _| {
            let above = Stack::new().fill().show(ui, |ui, _| {
                ui.label("picture");
            });
            let row = Row::new().sizing(Sizing::FillWidth).most_height(MostHeight::Share(0.5)).show(ui, |ui, _| {
                let information = shown[0].then(|| {
                    let panel = Panel::new("Information").titled().actions([HeaderAction::Close]).fill_weight(55.0).show(ui, |ui, _| {
                        Stack::new()
                            .show(ui, |ui, _| Text::new("Move the pointer over the picture to read the colour of the point under it").show(ui).rect)
                            .inner
                    });
                    (panel.output.response.rect, panel.inner.flatten())
                });
                // A plot that fills the height its panel's view shows, beside its read-outs.
                let histogram = shown[1].then(|| {
                    let panel = Panel::new("Histogram").titled().actions([HeaderAction::Close]).fill_weight(45.0).show(ui, |ui, _| {
                        Row::new().fill().show(ui, |ui, _| {
                            Stack::new().fill().show(ui, |ui, _| {
                                ui.label("plot");
                            });
                            Stack::new().show(ui, |ui, _| {
                                ui.label("Mean");
                            });
                        });
                    });
                    panel.output.response.rect
                });
                ([information.map(|(panel, _)| panel), histogram], information.and_then(|(_, text)| text))
            });
            let bar = Button::new("Bar").show(ui);
            if !ui.is_sizing_pass() {
                let (panels, text) = row.inner.unwrap_or_default();
                *out.borrow_mut() = Seen { above: Some(above.output.rect), row: Some(row.output.rect), panels, text, bar: Some(bar.response.rect) };
            }
        });
    });
    fixture.room(ROOM).settle();
    *seen.borrow()
}

#[trial]
fn titled_panels_in_a_share_row_under_a_filling_stack_show_their_content() {
    for shown in [[true, true], [true, false], [false, true]] {
        let seen = seen(shown);
        let (Some(above), Some(row), Some(bar)) = (seen.above, seen.row, seen.bar) else { panic!("everything shows: {shown:?}") };
        assert!(row.height() < ROOM.y * 0.5, "the panels' content fits the share, so the row takes its content height: {shown:?} {row:?}");
        for panel in seen.panels.into_iter().flatten() {
            assert!(row.contains_rect(panel.shrink(0.5)), "a panel draws inside the row it was measured in: {shown:?} {panel:?} in {row:?}");
        }
        if let (Some(panel), Some(text)) = (seen.panels[0], seen.text) {
            assert!(panel.contains_rect(text.shrink(0.5)), "the panel's body shows its text under the header: {shown:?} {text:?} in {panel:?}");
        }
        assert!(shown[0] <= seen.text.is_some(), "the Information panel shows its text: {shown:?}");
        assert!(above.max.y <= row.min.y + 0.5, "the stack above ends where the row starts: {shown:?} {above:?} over {row:?}");
        assert!(row.max.y <= bar.min.y + 0.5, "the bar starts under the row: {shown:?} {row:?} over {bar:?}");
    }
}
