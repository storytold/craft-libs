//! Document tabs under `DocumentTabLook::Shrinking` (PdfCraft's): rounded at the top only, and an inactive tab under
//! the pointer takes a fill apart from the selected tab's. The default look keeps its square tabs.

use craft_ui::style::SurfaceLook;
use craft_ui::tabs::{DocumentTab, DocumentTabLook, DocumentTabs, Tab};
use craft_ui::testing::{Fixture, trial};

/// The resolved surface of a document tab under `look`.
fn surface(look: DocumentTabLook) -> SurfaceLook {
    let mut fixture = Fixture::new(|ui| {
        let tabs = [DocumentTab::new(0, "Report.pdf"), DocumentTab::new(1, "Invoice.pdf")];
        let _ = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
    });
    fixture.root_value(look);
    fixture.rounded_theme().room(egui::vec2(600.0, 100.0)).settle();
    let style = fixture.styles_of(std::any::type_name::<Tab<'static>>()).into_iter().next().expect("a tab resolved its style");
    style.looks.surface.clone().expect("a document tab has a surface")
}

#[trial]
fn shrinking_document_tabs_round_their_top_corners_only() {
    let radius = surface(DocumentTabLook::Shrinking).radius;
    assert!(radius.nw > 0 && radius.ne > 0, "the top corners are rounded: {radius:?}");
    assert_eq!((radius.sw, radius.se), (0, 0), "the bottom corners stay square, on the bar under the tab");
    let whole = surface(DocumentTabLook::Whole).radius;
    assert_eq!(whole, egui::CornerRadius::ZERO, "the default look keeps square tabs");
}

#[trial]
fn a_hovered_shrinking_tab_does_not_take_the_selected_fill() {
    let fill = surface(DocumentTabLook::Shrinking).fill;
    let selected = fill.on.as_ref().expect("a selected look").rest;
    assert_ne!(fill.off.hover, selected, "hovering an inactive tab never reads as selecting it");
}
