//! The width the panel's cards and rows are measured at.

use craft_behavior::Proposal;
use egui::Vec2;

/// The width a card or row is measured at: the one its list proposes, else the room it is offered.
pub(super) fn given_width(proposal: Proposal, room: Option<f32>) -> Option<f32> {
    match proposal {
        Proposal::Width(width) | Proposal::Size(Vec2 { x: width, .. }) => Some(width),
        _ => room,
    }
}
