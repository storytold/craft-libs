//! A popover's most width (`Popover::max_width`): a popover that names one keeps its content to it, a long path
//! eliding instead of widening the popover; a popover that names none is as wide as its content.

use craft_ui::buttons::Link;
use craft_ui::contract::{Bind, LeastWidth, Show as _, ShowContainer as _};
use craft_ui::popover::Popover;
use craft_ui::primitives::Wrap;
use craft_ui::testing::{Frames, trial};
use egui::Rect;
use std::cell::Cell;

const SNAP: f32 = 1.0;
const PATH: &str = "/Volumes/Archive/Documents/Projects/Broadcaster/Episodes/Season Two/Deliverables/Final cut";

/// The popover's rect and its link's, with or without a most width, and the most width the theme names.
fn shown(most: bool) -> (Rect, Rect, f32) {
    let (frame, link, points) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(0.0));
    Frames::new().idle(4, |ui| {
        points.set(LeastWidth::Popover.points(craft_ui::runtime::env::Env::of(ui).tokens.tokens()));
        let popover = Popover::new("Export", Bind::given(true));
        let popover = if most { popover.max_width(LeastWidth::Popover) } else { popover };
        let shown = popover.show(ui, |ui, _| {
            link.set(Link::new(PATH).wrap(Wrap::ElidePath).show(ui).response.rect);
        });
        frame.set(shown.output.response.rect);
    });
    (frame.get(), link.get(), points.get())
}

/// A long path in a popover that names its most width elides inside it; the same popover without one widens to the
/// whole path.
#[trial]
fn a_popover_with_a_most_width_keeps_a_long_path_inside_it() {
    let (capped, capped_link, most) = shown(true);
    let (free, free_link, _) = shown(false);
    assert!(capped.is_positive() && free.is_positive() && most > 0.0, "both popovers show: {capped:?} {free:?}");
    assert!(capped.width() <= most + SNAP, "the popover is no wider than its most width: {} > {most}", capped.width());
    assert!(capped_link.right() <= capped.right() + SNAP, "the path stays inside the popover: {capped_link:?} in {capped:?}");
    assert!(free.width() > capped.width() + SNAP, "without a most width the popover widens to the path: {free:?} vs {capped:?}");
    assert!(free_link.width() > capped_link.width(), "the capped path is shown shorter, elided: {free_link:?} vs {capped_link:?}");
}
