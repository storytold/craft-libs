//! The Revisions panel's cards in a narrow pane.

use craft_review::ui::RevisionsPanel;
use craft_review::{Revision, RevisionKind};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};

/// The bounds of the card's Reject button with the panel in a room `width` wide.
fn reject_in(width: f32) -> Rect {
    let changes = vec![Revision { kind: RevisionKind::Inserted, heading: "Slide inserted after 1".into(), details: vec!["What we'll cover".into()] }];
    let mut fixture = Fixture::new(move |ui| {
        let _ = RevisionsPanel::new("Revisions", "Budget v2.pptx", &changes).show(ui);
    });
    fixture.room(Vec2::new(width, 400.0)).settle();
    fixture.by_label("Reject").expect("the card's Reject button").rect
}

/// A heading too long for a narrow pane elides: the card's buttons keep their whole width.
#[trial]
fn a_long_heading_leaves_the_card_buttons_whole() {
    let wide = reject_in(900.0);
    let narrow = reject_in(220.0);
    assert!(narrow.width() >= wide.width() - 0.5, "Reject keeps its width: {narrow:?} against {wide:?}");
    assert!(narrow.right() <= 220.5, "Reject stays inside the pane: {narrow:?}");
}

/// Only the heading gives way as the pane narrows, at every width between a card that fits whole and one whose heading
/// is cut well short: the button at the row's end is never left the rest of the room.
#[trial]
fn the_heading_gives_way_before_the_buttons_at_every_width() {
    let wide = reject_in(900.0);
    for width in (200..=300).step_by(10) {
        let reject = reject_in(width as f32);
        assert!(reject.width() >= wide.width() - 0.5, "Reject keeps its width in {width}: {reject:?} against {wide:?}");
        assert!(reject.right() <= width as f32 + 0.5, "Reject stays inside a pane {width} wide: {reject:?}");
    }
}
