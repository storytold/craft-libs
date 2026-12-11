//! A run clamped to a number of lines in a room narrower than one of its words.

use craft_behavior::Sense;
use craft_ui::contract::{Common, Component, Cx, MeasureCx, Props as _, Role, Show as _};
use craft_ui::primitives::{TextLayout, TextRun, Wrap};
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Response, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// One word of twelve letters, each an `e` followed by a combining acute accent.
const DECOMPOSED: &str = "e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}";

/// One word of a script that separates its words with spaces.
const GEORGIAN: &str = "საქართველო";

/// Letters of a script that may wrap between any two of them.
const MYANMAR_EXTENDED_A: &str = "\u{AA60}\u{AA60}\u{AA60}\u{AA60}\u{AA60}\u{AA60}\u{AA60}\u{AA60}";

/// The rows of a layout as text, the ellipsis included.
fn rows(layout: &TextLayout) -> Vec<String> {
    layout.galley.rows.iter().map(|placed| placed.row.glyphs.iter().map(|glyph| glyph.chr).collect()).collect()
}

/// What `Probe` saw for one text: its rows, whether it was cut, its width and the room.
type Seen = (&'static str, Vec<String>, bool, f32, f32);

/// Lays each text out clamped to two lines in room narrower than its longest word, or in room that fits each of its
/// words but not the whole text.
#[derive(Component)]
struct Probe {
    #[common]
    common: Common,
    seen: Rc<RefCell<Vec<Seen>>>,
}

impl Component for Probe {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ProbeStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let width = |text: &str| cx.layout_at(&TextRun::new(text), f32::INFINITY).size().x;
        let cases = [
            // One word too wide for the room.
            ("Underpainting", width("Underpainting") * 0.6),
            // One word of letters with combining accents too wide for the room.
            (DECOMPOSED, width(DECOMPOSED) * 0.6),
            // One Georgian word too wide for the room, then Myanmar letters that wrap between any two of them.
            (GEORGIAN, width(GEORGIAN) * 0.6),
            (MYANMAR_EXTENDED_A, width(MYANMAR_EXTENDED_A) * 0.7),
            // A word that fits, then one too wide for the room.
            ("Dry Underpainting", width("Underpainting") * 0.6),
            // Two words that each fit the room.
            ("Rough Pastels", width("Pastels") * 1.2),
        ];
        let mut seen = Vec::new();
        for (text, room) in cases {
            let layout = cx.layout_at(&TextRun::new(text).wrap(Wrap::Clamp(2)), room);
            seen.push((text, rows(&layout), layout.elided, layout.size().x, room));
        }
        *self.seen.borrow_mut() = seen;
        Vec2::ZERO
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A word wider than the room ends its line with an ellipsis and the run reports itself cut, so its full text can be
/// the tooltip; the rest of the word does not go on to the next line. Words that fit still wrap whole.
#[trial]
fn a_clamped_run_cuts_a_word_too_wide_for_the_room_with_an_ellipsis() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let output = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        Probe { common: Common::new(), seen: output.clone() }.id_salt("clamp-probe").show(ui);
    });
    fixture.frame(Vec::new());
    let seen = seen.borrow();
    assert_eq!(seen.len(), 6, "every case was laid out");
    for (text, rows, elided, width, room) in seen.iter() {
        assert!(*width <= *room + 0.5, "{text:?} stays inside its room: {width} in {room}");
        match *text {
            "Underpainting" | DECOMPOSED | GEORGIAN => {
                assert_eq!(rows.len(), 1, "{text:?} is not split onto a second line: {rows:?}");
                assert!(rows[0].ends_with('\u{2026}'), "{text:?} ends its line with the ellipsis: {rows:?}");
                assert!(*elided, "{text:?} is reported cut");
            }
            MYANMAR_EXTENDED_A => {
                assert_eq!(rows.len(), 2, "{text:?} wraps onto two lines: {rows:?}");
                assert_eq!(rows.concat(), MYANMAR_EXTENDED_A, "{text:?} keeps every letter: {rows:?}");
                assert!(!*elided, "{text:?} shows whole");
            }
            "Dry Underpainting" => {
                assert_eq!(rows.len(), 2, "{text:?} keeps the word that fits on its own line: {rows:?}");
                assert_eq!(rows[0].trim_end(), "Dry", "{text:?} wraps after the first word: {rows:?}");
                assert!(rows[1].ends_with('\u{2026}'), "{text:?} cuts the long word with the ellipsis: {rows:?}");
                assert!(*elided, "{text:?} is reported cut");
            }
            _ => {
                assert_eq!(rows.len(), 2, "{text:?} wraps onto two lines: {rows:?}");
                assert_eq!(rows[1], "Pastels", "{text:?} wraps between its words: {rows:?}");
                assert!(!*elided, "{text:?} shows whole");
            }
        }
    }
}
