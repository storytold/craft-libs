//! A row's stripe: an inset bar keeps the label clear of it.

use craft_ui::list::{ListRow, StripeLook};
use craft_ui::primitives::StrokeWidth;
use craft_ui::style::DataColor;
use craft_ui::testing::internals::place_row;
use craft_ui::testing::trial;

/// An inset bar (`StripeLook::Bar`) stands in the room before the label, so the label starts past it in either
/// direction; the label of a row whose stripe is the edge line (`StripeLook::Edge`) keeps its place.
#[trial]
fn a_bar_stripe_moves_the_label_past_itself_and_an_edge_stripe_does_not() {
    let colour = DataColor::new(egui::Color32::from_rgb(200, 60, 60));
    for rtl in [false, true] {
        let plain = place_row(&ListRow::new("Music hit"), 300.0, rtl).label;
        let edge = place_row(&ListRow::new("Music hit").stripe(colour, StrokeWidth::Heavy), 300.0, rtl).label;
        let bar = place_row(&ListRow::new("Music hit").stripe(colour, StrokeWidth::Heavy).stripe_look(StripeLook::Bar), 300.0, rtl).label;
        assert!((edge.left() - plain.left()).abs() < 0.5 && (edge.right() - plain.right()).abs() < 0.5, "an edge stripe takes no room: {edge:?}");
        let past = if rtl { plain.right() - bar.right() } else { bar.left() - plain.left() };
        assert!(past > 1.0, "the label starts past the bar: {bar:?} against {plain:?}");
        assert!(bar.width() < plain.width(), "the bar's room comes out of the label: {bar:?} against {plain:?}");
    }
}
