//! The lines of a wrapped `Text`, placed by `align`.

use craft_ui::contract::Show as _;
use craft_ui::display::Text;
use craft_ui::fonts::FontRef;
use craft_ui::primitives::{DocRun, HAlign};
use craft_ui::style::DataColor;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rangef, Rect};
use std::cell::Cell;
use std::rc::Rc;

const WORDS: &str = "Adjust the text selection box to include up to 3 lines of text.";
/// How far two edges may differ and still line up, in points: a row is placed on a whole pixel.
const SAME: f32 = 1.0;

/// The rect of a text of `WORDS` aligned by `align` (`None` leaves the default) in a centred stock egui column too
/// narrow for one line, and the span of each of its lines. `doc` shows the words as document spans.
fn lines(align: Option<HAlign>, doc: bool) -> (Rect, Vec<Rangef>) {
    let shown = Rc::new(Cell::new(Rect::NOTHING));
    let held = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(300.0);
        ui.vertical_centered(|ui| {
            let text =
                if doc { Text::spans(&[DocRun::new(WORDS, FontRef::proportional(), 11.0, DataColor::new(Color32::GRAY))]) } else { Text::new(WORDS) };
            let text = match align {
                Some(align) => text.align(align),
                None => text,
            };
            held.set(text.show(ui).rect);
        });
    });
    fixture.settle();
    let rows = fixture.frame_clipped_shapes().into_iter().find_map(|(_, shape)| match shape {
        egui::Shape::Text(text) => {
            Some(text.galley.rows.iter().map(|row| Rangef::new(text.pos.x + row.pos.x, text.pos.x + row.pos.x + row.size.x)).collect())
        }
        _ => None,
    });
    (shown.get(), rows.expect("the text is painted"))
}

/// A wrapped text centres each of its lines under `HAlign::Center` and ends each at the end edge under `HAlign::End`,
/// as plain text and as document spans; a text that asks for nothing starts every line at the start edge, as before.
/// Guards the port of a stock label from `ui.vertical_centered`, whose second line sat at the left edge of the block.
#[trial]
fn a_wrapped_text_places_its_lines_by_its_align() {
    for doc in [false, true] {
        let (rect, rows) = lines(None, doc);
        assert!(rows.len() > 1, "doc {doc}: the text wraps: {rows:?}");
        assert!(rows.iter().all(|row| (row.min - rect.left()).abs() <= SAME), "doc {doc}: every line starts at the start edge of {rect:?}: {rows:?}");
        let short = rows.iter().map(|row| row.span()).fold(f32::INFINITY, f32::min);
        assert!(rect.width() - short > 4.0 * SAME, "doc {doc}: one line is shorter than the text: {rows:?}");

        let (rect, rows) = lines(Some(HAlign::Center), doc);
        assert!(rows.len() > 1, "doc {doc}: the centred text wraps: {rows:?}");
        assert!(rows.iter().all(|row| (row.center() - rect.center().x).abs() <= SAME), "doc {doc}: every line is centred in {rect:?}: {rows:?}");

        let (rect, rows) = lines(Some(HAlign::End), doc);
        assert!(rows.len() > 1, "doc {doc}: the end-aligned text wraps: {rows:?}");
        assert!(rows.iter().all(|row| (row.max - rect.right()).abs() <= SAME), "doc {doc}: every line ends at the end edge of {rect:?}: {rows:?}");
    }
}
