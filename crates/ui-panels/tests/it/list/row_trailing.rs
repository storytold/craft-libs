//! Trailing items: required items stay and optional text drops first.

use craft_behavior::IconId;
use craft_ui::list::{ListRow, TrailingFace, TrailingPart};
use craft_ui::testing::internals::place_row;
use craft_ui::testing::trial;

const PART: TrailingPart = TrailingPart::new(7);

/// Required items stay in a narrow row while an optional text drops, and the label keeps its least width.
#[trial]
fn required_trailing_items_stay_and_optional_text_drops_first() {
    let row = || {
        ListRow::new("Layer")
            .trailing_icon(IconId::new("lock"), "Locked")
            .trailing_part(PART, TrailingFace::disclosure(true), "Effects")
            .optional("Multiply")
    };
    let wide = place_row(&row(), 400.0, false);
    assert!(wide.items.iter().all(Option::is_some), "everything fits in a wide row");
    let narrow = place_row(&row(), 130.0, false);
    assert!(narrow.items[0].is_some() && narrow.items[1].is_some(), "the icon and the part stay");
    assert!(narrow.items[2].is_none(), "the optional text dropped");
    assert!(narrow.label.width() >= narrow.min_label);
}

/// With `trailing_after_label`, the trailing items stand right after the label's text, not at the row's end edge, in
/// either direction; without it they keep the end edge.
#[trial]
fn trailing_items_can_follow_the_label() {
    let row = |after: bool| ListRow::new("Sunset").trailing_named("Edit", "Edit").trailing_named("Remove", "Remove").trailing_after_label(after);
    for rtl in [false, true] {
        let at_end = place_row(&row(false), 400.0, rtl);
        let after = place_row(&row(true), 400.0, rtl);
        let (Some(end_edit), Some(after_edit)) = (at_end.items[1], after.items[1]) else { panic!("both rows show Edit") };
        let gap = if rtl { after.label.left() - after_edit.right() } else { after_edit.left() - after.label.right() };
        assert!((0.0..=8.0).contains(&gap), "Edit follows the label (rtl {rtl}): {gap}");
        if rtl {
            assert!(after_edit.left() > end_edit.left() + 100.0, "moved off the end edge");
        } else {
            assert!(after_edit.left() < end_edit.left() - 100.0, "moved off the end edge");
        }
    }
}
