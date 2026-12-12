//! Document tabs under `DocumentTabLook::Semibold` (VectorCraft's): an inactive tab under the pointer takes a fill apart
//! from the selected tab's, and the selected tab carries the accent bar in the standard contrast.

use craft_theme::{Contrast, Mode};
use craft_ui::tabs::{DocumentTab, DocumentTabLook, DocumentTabs};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Color32, Rect, Shape};

/// Two Semibold document tabs, the first selected, settled in the standard contrast.
fn strip() -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        let tabs = [DocumentTab::new(0, "Poster.svg"), DocumentTab::new(1, "Logo.svg")];
        let _ = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
    });
    fixture.root_value(DocumentTabLook::Semibold);
    fixture.room(egui::vec2(600.0, 100.0));
    fixture.theme(Mode::Dark, Contrast::Standard).settle();
    fixture
}

/// The bounds of the tab named `name`.
fn tab(fixture: &Fixture, name: &str) -> Rect {
    fixture.by_label(name).unwrap_or_else(|| panic!("the tab {name} is in the tree")).rect
}

/// The visible fills painted over the whole of `tab`, in paint order.
fn tab_fills(shapes: &[Shape], tab: Rect) -> Vec<Color32> {
    let mut out = Vec::new();
    collect(shapes, &mut |shape| {
        if let Shape::Rect(rect) = shape
            && rect.fill.a() > 0
            && rect.rect.expand(0.5).contains_rect(tab)
            && tab.expand(0.5).contains_rect(rect.rect)
        {
            out.push(rect.fill);
        }
    });
    out
}

/// The visible fills inside `tab` that span its width but not its height: a bar along an edge.
fn bars(shapes: &[Shape], tab: Rect) -> Vec<(Rect, Color32)> {
    let mut out = Vec::new();
    collect(shapes, &mut |shape| {
        if let Shape::Rect(rect) = shape
            && rect.fill.a() > 0
            && tab.expand(0.5).contains_rect(rect.rect)
            && rect.rect.width() >= tab.width() - 1.0
            && rect.rect.height() < tab.height() / 2.0
        {
            out.push((rect.rect, rect.fill));
        }
    });
    out
}

fn collect(shapes: &[Shape], visit: &mut impl FnMut(&Shape)) {
    for shape in shapes {
        match shape {
            Shape::Vec(inner) => collect(inner, visit),
            other => visit(other),
        }
    }
}

#[trial]
fn a_hovered_semibold_tab_does_not_take_the_selected_fill() {
    let mut fixture = strip();
    let (selected, other) = (tab(&fixture, "Poster.svg"), tab(&fixture, "Logo.svg"));
    let rest = fixture.frame_shapes();
    assert!(tab_fills(&rest, other).is_empty(), "an inactive tab at rest has no fill");
    let selected_fill = *tab_fills(&rest, selected).last().expect("the selected tab has a fill");
    fixture.frame(vec![pointer::moved(other.center())]);
    let hovered = fixture.frame_shapes();
    let hover_fill = *tab_fills(&hovered, other).last().expect("the inactive tab under the pointer takes a fill");
    assert_ne!(hover_fill, selected_fill, "hovering an inactive tab never reads as selecting it");
}

#[trial]
fn the_selected_semibold_tab_carries_the_accent_bar_in_the_standard_contrast() {
    let mut fixture = strip();
    let (selected, other) = (tab(&fixture, "Poster.svg"), tab(&fixture, "Logo.svg"));
    let shapes = fixture.frame_shapes();
    let marked = bars(&shapes, selected);
    let (bar, _) = marked.first().copied().expect("the selected tab carries a bar");
    assert!((bar.top() - selected.top()).abs() < 0.5, "the bar runs along the tab's top edge: {bar:?} in {selected:?}");
    assert!(bars(&shapes, other).is_empty(), "an inactive tab carries no bar");
}
