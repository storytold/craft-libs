//! A panel's strip sits in its header region, outside the body's scroll view: it stays put while the body scrolls.

use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::sections::Panel;
use craft_ui::testing::pointer::{moved, wheel};
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

#[trial]
fn a_panel_strip_stays_put_while_its_body_scrolls() {
    let mut fixture = Fixture::new(|ui| {
        Panel::new("Properties")
            .titled()
            .strip(|ui, _| {
                Button::new("Expand all").show(ui);
            })
            .show(ui, |ui, _| {
                for row in 0..40 {
                    Button::new(format!("Row {row}")).show(ui);
                }
            });
    });
    fixture.room(vec2(320.0, 240.0)).settle();
    let strip = fixture.by_label("Expand all").expect("the strip shows").rect;
    let row = fixture.by_label("Row 3").expect("the body shows its rows").rect;
    assert!(strip.max.y <= row.min.y, "the strip sits over the body");

    fixture.frame(vec![moved(row.center()), wheel(-30.0)]);
    fixture.idle(10);
    let strip_after = fixture.by_label("Expand all").expect("the strip still shows").rect;
    let row_after = fixture.by_label("Row 3").expect("the row is still in view").rect;
    assert!(row_after.min.y < row.min.y, "the body scrolled: {row:?} to {row_after:?}");
    assert_eq!(strip_after, strip, "the strip stays put while the body scrolls");
}
