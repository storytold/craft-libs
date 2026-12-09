//! The edge marks of a scrolling view: the soft fades lay a gradient over the content at each edge past which content
//! is hidden; the slight look (`ScrollFades::Slight`) marks the same edges with a thin line and a fainter, shorter
//! gradient.

use craft_ui::primitives::{HiddenContent, ScrollBar};
use craft_ui::testing::trial;
use egui::{Color32, Rect, Shape, pos2, vec2};

fn view() -> Rect {
    Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))
}

/// The view scrolled by `y` over 900 points of rows.
fn hidden(y: f32) -> HiddenContent {
    HiddenContent::new(vec2(400.0, 900.0), vec2(400.0, 300.0), vec2(0.0, y), false)
}

/// The gradients and the plain lines of `shapes`, in paint order.
fn parts(shapes: Vec<Shape>) -> (Vec<Shape>, Vec<Shape>) {
    shapes.into_iter().partition(|shape| matches!(shape, Shape::Mesh(_)))
}

/// The strongest opacity of a gradient.
fn strength(shape: &Shape) -> u8 {
    let Shape::Mesh(mesh) = shape else { panic!("not a gradient: {shape:?}") };
    mesh.vertices.iter().map(|vertex| vertex.color.a()).max().unwrap_or(0)
}

#[trial]
fn the_slight_look_marks_the_hidden_edges_with_a_thin_line_and_a_fainter_fade() {
    let line = (1.0, Color32::from_gray(90));
    // Rows hidden above and below.
    let (soft, _) = parts(ScrollBar::fades(view(), hidden(200.0), Color32::BLACK));
    let (slight, lines) = parts(ScrollBar::slight_edges(view(), hidden(200.0), Color32::BLACK, line));
    assert_eq!((slight.len(), lines.len()), (soft.len(), soft.len()), "a fade and a line at each edge the soft look marks");
    for ((slight, soft), line) in slight.iter().zip(&soft).zip(&lines) {
        let (slight_rect, soft_rect, line) = (slight.visual_bounding_rect(), soft.visual_bounding_rect(), line.visual_bounding_rect());
        assert!(slight_rect.height() < soft_rect.height() / 2.0, "the fade is much shorter: {slight_rect:?} beside {soft_rect:?}");
        assert!(strength(slight) > 0 && strength(slight) < strength(soft), "the fade is there, and fainter");
        assert!(line.width() == view().width() && line.height() < slight_rect.height(), "a thin line along the whole edge: {line:?}");
        assert!(view().contains_rect(line) && slight_rect.contains_rect(line), "the line is inside the view, at the fade's edge: {line:?}");
    }
    // Barely scrolled, or barely short of the end: the fades are still coming in.
    for y in [2.0, 4.0, 8.0, 596.0] {
        let (soft, _) = parts(ScrollBar::fades(view(), hidden(y), Color32::BLACK));
        let (slight, _) = parts(ScrollBar::slight_edges(view(), hidden(y), Color32::BLACK, line));
        assert!(slight.iter().zip(&soft).all(|(slight, soft)| strength(slight) < strength(soft)), "fainter at {y}: {slight:?} beside {soft:?}");
    }
    // Scrolled to the top: nothing is hidden above, so only the bottom edge is marked.
    let (slight, lines) = parts(ScrollBar::slight_edges(view(), hidden(0.0), Color32::BLACK, line));
    assert_eq!((slight.len(), lines.len()), (1, 1), "only the bottom edge");
    assert_eq!(lines[0].visual_bounding_rect().bottom(), view().bottom(), "the line is at the bottom edge");
}
