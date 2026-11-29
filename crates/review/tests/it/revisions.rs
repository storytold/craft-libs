//! The Revisions panel's cards in a narrow pane.

use craft_review::ui::RevisionsPanel;
use craft_review::{Revision, RevisionKind};
use craft_ui::contract::Show as _;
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
