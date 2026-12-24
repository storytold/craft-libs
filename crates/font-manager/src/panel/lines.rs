//! Controls on as many lines as their width takes, for the cards and rows of a narrow panel.

use craft_behavior::Proposal;
use egui::Vec2;

/// The width a card or row is measured at: the one its list proposes, else the room it is offered.
pub(super) fn given_width(proposal: Proposal, room: Option<f32>) -> Option<f32> {
    match proposal {
        Proposal::Width(width) | Proposal::Size(Vec2 { x: width, .. }) => Some(width),
        _ => room,
    }
}

/// How many of the pieces `widths` go on each line of `width`, `gap` apart, in order; a piece wider than a line has one
/// of its own.
pub(super) fn wrapped(widths: impl IntoIterator<Item = f32>, width: f32, gap: f32) -> Vec<usize> {
    let mut lines: Vec<usize> = Vec::new();
    let mut used = 0.0;
    for piece in widths {
        match lines.last_mut() {
            Some(count) if used + gap + piece <= width => {
                *count += 1;
                used += gap + piece;
            }
            _ => {
                lines.push(1);
                used = piece;
            }
        }
    }
    lines
}

/// The pieces of each line, `counts` of them in order.
pub(super) fn split<'a, T>(pieces: &'a [T], counts: &[usize]) -> Vec<&'a [T]> {
    let mut rest = pieces;
    counts
        .iter()
        .map(|count| {
            let (line, after) = rest.split_at(*count);
            rest = after;
            line
        })
        .collect()
}
