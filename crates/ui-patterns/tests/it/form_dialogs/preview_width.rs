//! A picture in a dialog sized from its content needs no width of its own: the dialog does not follow the window,
//! and the picture spans the width a wider sibling sets.

use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::patterns::form_dialogs::{PreviewPane, PreviewState, PreviewView};
use craft_ui::testing::snapshot::layer_rects;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2, vec2};

/// The dialog's rect and the preview's, in a window of `room`; `wide` puts a field wider than the preview's least
/// width above it.
fn shown(room: Vec2, wide: bool) -> (Rect, Rect) {
    let mut fixture = Fixture::new(move |ui| {
        Dialog::new("Preview").show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                if wide {
                    Text::new("A caption that sets the column wider than a preview needs").show(ui);
                }
                PreviewPane::state("Preview", PreviewState::Pending(None), &PreviewView::fitting()).show(ui);
            });
        });
    });
    fixture.room(room);
    fixture.settle();
    let layers = layer_rects(fixture.ctx());
    assert_eq!(layers.len(), 1, "one dialog layer");
    (layers[0], fixture.by_label("Preview").expect("the preview").rect)
}

#[trial]
fn a_preview_in_a_dialog_sized_from_its_content_sets_no_width() {
    let (small, large) = (vec2(800.0, 600.0), vec2(1600.0, 1000.0));
    let (dialog, preview) = shown(small, false);
    assert_eq!(dialog.width(), shown(large, false).0.width(), "the dialog's width does not follow the window's");
    assert!(dialog.width() < small.x * 0.8 - 1.0, "the dialog is narrower than its share of the window: {dialog:?}");
    let (wide_dialog, wide_preview) = shown(small, true);
    assert!(wide_preview.width() > preview.width() + 1.0, "the preview spans the wider column: {wide_preview:?} vs {preview:?}");
    assert_eq!(wide_dialog.width(), shown(large, true).0.width());
}

/// The opt-in document thumbnail grows at normal sizes and is capped in a short window.
#[trial]
fn a_document_thumbnail_override_is_scoped_and_window_bounded() {
    fn pane(room: Vec2, width: Option<f32>) -> Rect {
        let mut fixture = Fixture::new(move |ui| {
            let mut pane = PreviewPane::state("Page preview", PreviewState::Pending(None), &PreviewView::fixed()).thumbnail(true);
            if let Some(width) = width {
                pane = pane.thumbnail_width(width);
            }
            pane.show(ui);
        });
        fixture.room(room).settle();
        fixture.by_label("Page preview").expect("the preview").rect
    }
    let normal = vec2(1200.0, 1000.0);
    let original = pane(normal, None);
    let larger = pane(normal, Some(300.0));
    assert!(larger.width() > original.width(), "only the opted-in thumbnail grows: {original:?} {larger:?}");
    assert!((larger.height() / larger.width() - 4.0 / 3.0).abs() < 0.01);
    // Fixture::room keeps its actual screen at least 800×600. Request a thumbnail taller than
    // 35% of that real viewport, rather than treating a smaller layout room as the window.
    let short = pane(vec2(800.0, 600.0), Some(300.0));
    assert!(short.height() <= 600.0 * 0.35 + 1.0, "short windows bound the thumbnail: {short:?}");
    assert!(short.height() < larger.height(), "the smaller viewport actually constrained it");
}
