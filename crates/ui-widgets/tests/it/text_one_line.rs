//! A `Text` kept on one line at its own width.

use craft_ui::contract::Show as _;
use craft_ui::display::{Elide, Text};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Ui};
use std::cell::Cell;
use std::rc::Rc;

const WORDS: &str = "Searching the fonts of the document";
/// The width of the column, in points: less than the words take on one line.
const COLUMN: f32 = 120.0;

/// The rect `show` returns in a stock egui column `COLUMN` wide, the number of lines the words are painted on, and
/// whether they were cut.
fn shown(show: fn(&mut Ui) -> Rect) -> (Rect, usize, bool) {
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let held = Rc::clone(&rect);
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(COLUMN);
        held.set(show(ui));
    });
    fixture.settle();
    let cut = fixture.texts().iter().any(|text| text.text == WORDS && text.elided);
    let lines = fixture.frame_clipped_shapes().into_iter().find_map(|(_, shape)| match shape {
        egui::Shape::Text(text) => Some(text.galley.rows.len()),
        _ => None,
    });
    (rect.get(), lines.expect("the words are painted"), cut)
}

/// In a column narrower than its words a text wraps, a text with `one_line` stays on one whole line that is wider than
/// the column, as a stock label with `extend` does, and a text that also elides is cut to the column instead. Guards
/// the port of an `extend` label: without the prop the column decides, and the words wrap.
#[trial]
fn a_one_line_text_neither_wraps_nor_is_cut() {
    let (wrapped, lines, _) = shown(|ui| Text::new(WORDS).show(ui).rect);
    assert!(lines > 1 && wrapped.width() <= COLUMN, "a text wraps in the column: {lines} lines in {wrapped:?}");

    let (label, label_lines, _) = shown(|ui| ui.add(egui::Label::new(WORDS).extend()).rect);
    let (whole, lines, cut) = shown(|ui| Text::new(WORDS).one_line().show(ui).rect);
    assert_eq!((lines, cut), (1, false), "a one-line text is one whole line");
    assert_eq!(label_lines, 1, "the stock label is one line");
    assert!(whole.width() > COLUMN && label.width() > COLUMN, "both run past the column: {whole:?}, {label:?}");
    assert!(whole.height() < wrapped.height(), "one line is lower than the wrapped text: {whole:?}, {wrapped:?}");

    let (elided, lines, cut) = shown(|ui| Text::new(WORDS).one_line().elide(Elide::End).show(ui).rect);
    assert!(lines == 1 && cut && elided.width() <= COLUMN, "an elided text is cut to the column: {lines} lines, cut {cut}, {elided:?}");
}
