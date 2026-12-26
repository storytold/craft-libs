//! A picture in a dialog sized from its content needs no width of its own: the dialog does not follow the window,
//! and the picture spans the width a wider sibling sets. In a panel narrower than the plot's least width, it takes
//! the panel's room.

use craft_ui::buttons::Button;
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::dialog::Dialog;
use craft_ui::display::Text;
use craft_ui::docking::{DockGroup, PanelKey, PanelTitle, Titles};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::patterns::form_dialogs::{PreviewPane, PreviewState, PreviewView};
use craft_ui::testing::snapshot::layer_rects;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Vec2, vec2};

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

/// The preview's rect in a docked panel group `width` wide.
fn in_group(width: f32) -> Rect {
    let panels = vec![PanelTitle::new(PanelKey::new(1), "Flattening")];
    let mut fixture = Fixture::new(move |ui| {
        let group = DockGroup::new(1usize, Titles::from_content(panels.clone()), panels[0].key);
        group.show_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(width, 400.0)), |ui, _| {
            PreviewPane::state("Preview", PreviewState::Pending(None), &PreviewView::fitting()).show(ui);
        });
    });
    fixture.room(vec2(800.0, 600.0));
    fixture.settle();
    fixture.by_label("Preview").expect("the preview").rect
}

// A panel at its narrowest offers its body less room than the plot's least width; the preview takes that room and
// stays inside the panel. A wider panel's preview spans its body as before, wider than the preview of a dialog sized
// from its content, which takes the plot's least width.
#[trial]
fn a_preview_in_a_narrow_panel_stays_inside_it() {
    let narrow = 220.0;
    let preview = in_group(narrow);
    assert!(preview.right() <= 10.0 + narrow + 0.5, "the preview stays inside a panel {narrow} wide: {preview:?}");
    assert!(preview.width() > 0.0, "the preview still shows: {preview:?}");
    let (_, least) = shown(vec2(800.0, 600.0), false);
    let wide = in_group(500.0);
    assert!(wide.width() > least.width() + 1.0, "a wider panel's preview spans its body: {wide:?} vs {least:?}");
    assert!(wide.right() <= 510.5, "and stays inside it: {wide:?}");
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

/// The rects of a preview and of the two buttons in the column after it, in a row sized from its content in a room
/// `width` wide. The column fills its width with `fills`.
fn preview_and_column(width: f32, fills: bool) -> [Rect; 3] {
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| {
            PreviewPane::state("Preview", PreviewState::Pending(None), &PreviewView::fitting()).show(ui);
            let column = if fills { Stack::new().fill_width() } else { Stack::new() };
            column.show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    Button::new("Selection").show(ui);
                    Button::new("Image").show(ui);
                });
            });
        });
    });
    fixture.room(vec2(width, 600.0)).settle();
    ["Preview", "Selection", "Image"].map(|label| fixture.by_label(label).map_or(Rect::NOTHING, |target| target.rect))
}

// A preview takes the width it is offered, but a row sized from its content gives it the width it asks for in no room.
// The column after it, whether it fills its width or not, has the room that width leaves, and shows every control whole.
#[trial]
fn a_column_after_a_preview_in_a_content_sized_row_shows_every_control() {
    for fills in [true, false] {
        let [preview, selection, image] = preview_and_column(800.0, fills);
        assert!(preview.is_positive() && preview.right() <= selection.left(), "in a wide room: {preview:?} {selection:?}");
        assert!(selection.is_positive() && selection.right() <= image.left(), "in a wide room: {selection:?} {image:?}");
        // A room that the preview and the two buttons fill.
        let width = image.right() + 1.0;
        let [preview, short_selection, short_image] = preview_and_column(width, fills);
        assert!(
            short_image.is_positive() && short_image.right() <= width + 0.5,
            "column fills {fills}: the last button at {short_image:?} in {width}"
        );
        assert!(
            preview.is_positive() && preview.right() <= short_selection.left(),
            "column fills {fills}: {preview:?} runs into {short_selection:?}"
        );
        assert!(short_selection.right() <= short_image.left(), "column fills {fills}: {short_selection:?} runs into {short_image:?}");
        for (whole, short) in [(selection, short_selection), (image, short_image)] {
            assert!((short.width() - whole.width()).abs() <= 0.5, "column fills {fills}: {whole:?} narrowed to {short:?}");
        }
    }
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
        fixture.window(room).settle();
        fixture.by_label("Page preview").expect("the preview").rect
    }
    let normal = vec2(1000.0, 800.0);
    let original = pane(normal, None);
    let larger = pane(normal, Some(142.5));
    assert!(larger.width() > original.width(), "only the opted-in thumbnail grows: {original:?} {larger:?}");
    assert!((larger.height() / larger.width() - 4.0 / 3.0).abs() < 0.01);
    let short = pane(vec2(500.0, 240.0), Some(142.5));
    assert!(short.height() <= 240.0 * 0.35 + 1.0, "short windows bound the thumbnail: {short:?}");
}

/// The preview's rect and the list's beside it in a row of a window `width` wide; `content` sizes the preview to its
/// content.
fn beside_a_list(width: f32, content: bool) -> (Rect, Rect) {
    let mut fixture = Fixture::new(move |ui| {
        Row::new().fill_width().show(ui, |ui, _| {
            Stack::new().sizing(Sizing::Fill).show(ui, |ui, _| {
                Text::new("Candidates").show(ui);
            });
            let pane = PreviewPane::state("Preview", PreviewState::Pending(None), &PreviewView::fitting());
            if content { pane.sizing(Sizing::Content) } else { pane }.show(ui);
        });
    });
    fixture.room(vec2(width, 600.0));
    fixture.settle();
    (fixture.by_label("Preview").expect("the preview").rect, fixture.by_label("Candidates").expect("the list's text").rect)
}

// A preview the host sizes to its content keeps its least width beside a filling list, however wide the row, and the
// list takes the rest (row 1587: Link Media's candidates). Without it, the preview takes a share of the row's room it
// does not fill, and stands short of the row's end.
#[trial]
fn a_content_sized_preview_leaves_the_rest_of_its_row_to_the_list_beside_it() {
    let (narrow, wide) = (500.0, 900.0);
    let (preview, _) = beside_a_list(narrow, true);
    let (wide_preview, wide_list) = beside_a_list(wide, true);
    assert!((wide_preview.width() - preview.width()).abs() <= 0.5, "the preview keeps its width in a wider row: {wide_preview:?} vs {preview:?}");
    assert!(wide_preview.right() >= wide * 0.9, "the preview stands at the row's end: {wide_preview:?}");
    assert!(wide_list.left() < wide_preview.left(), "the list stands before the preview: {wide_list:?}");
    let (shared, _) = beside_a_list(wide, false);
    assert!(
        shared.right() < wide_preview.right() - 1.0,
        "a preview not sized to its content stands short of the row's end: {shared:?} vs {wide_preview:?}"
    );
}
