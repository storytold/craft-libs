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

const MYANMAR_EXTENDED_B: &str = "\u{A9E0}\u{A9E0}\u{A9E0}\u{A9E0}\u{A9E0}\u{A9E0}\u{A9E0}\u{A9E0}";
const MYANMAR_EXTENDED_C: &str = "\u{116D0}\u{116D0}\u{116D0}\u{116D0}\u{116D0}\u{116D0}\u{116D0}\u{116D0}";
const KANA_SUPPLEMENT: &str = "\u{1B001}\u{1B001}\u{1B001}\u{1B001}\u{1B001}\u{1B001}\u{1B001}\u{1B001}";
const FULLWIDTH: &str = "\u{FF21}\u{FF22}\u{FF23}\u{FF24}\u{FF25}\u{FF26}\u{FF27}\u{FF28}";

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
    narrow: bool,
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
        let cases = if self.narrow {
            vec![("Underpainting", width("\u{2026}"))]
        } else {
            vec![
                // One word too wide for the room.
                ("Underpainting", width("Underpainting") * 0.6),
                // One word of letters with combining accents too wide for the room.
                (DECOMPOSED, width(DECOMPOSED) * 0.6),
                (GEORGIAN, width(GEORGIAN) * 0.6),
                (MYANMAR_EXTENDED_A, width(MYANMAR_EXTENDED_A) * 0.7),
                (MYANMAR_EXTENDED_B, width(MYANMAR_EXTENDED_B) * 0.7),
                (MYANMAR_EXTENDED_C, width(MYANMAR_EXTENDED_C) * 0.7),
                (KANA_SUPPLEMENT, width(KANA_SUPPLEMENT) * 0.7),
                (FULLWIDTH, width(FULLWIDTH) * 0.6),
                // A word that fits, then one too wide for the room.
                ("Dry Underpainting", width("Underpainting") * 0.6),
                // Two words that each fit the room.
                ("Rough Pastels", width("Pastels") * 1.2),
                ("Dry\nPastels", width("Pastels") * 1.2),
                ("", width("\u{2026}")),
            ]
        };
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

fn observe(narrow: bool) -> Vec<Seen> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let output = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        Probe { common: Common::new(), seen: output.clone(), narrow }.id_salt("clamp-probe").show(ui);
    });
    fixture.frame(Vec::new());
    seen.borrow().clone()
}

#[trial]
fn a_clamped_run_cuts_a_word_too_wide_for_the_room_with_an_ellipsis() {
    let seen = observe(false);
    assert_eq!(seen.len(), 12, "every case was laid out");
    for (text, rows, elided, width, room) in seen.iter() {
        assert!(*width <= *room + 0.5, "{text:?} stays inside its room: {width} in {room}");
        match *text {
            "Underpainting" | DECOMPOSED | GEORGIAN | FULLWIDTH => {
                assert_eq!(rows.len(), 1, "{text:?} is not split onto a second line: {rows:?}");
                assert!(rows[0].ends_with('\u{2026}'), "{text:?} ends its line with the ellipsis: {rows:?}");
                assert!(*elided, "{text:?} is reported cut");
            }
            MYANMAR_EXTENDED_A | MYANMAR_EXTENDED_B | MYANMAR_EXTENDED_C | KANA_SUPPLEMENT => {}
            "" => {
                assert_eq!(rows.concat(), "");
                assert!(!*elided);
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

#[trial]
fn a_clamped_word_ends_on_its_first_row_when_only_the_ellipsis_fits() {
    let seen = observe(true);
    let (_, rows, elided, width, room) = &seen[0];
    assert_eq!(rows.len(), 1, "the word ends on its first row: {rows:?}");
    assert!(rows[0].ends_with('\u{2026}'), "the row ends with an ellipsis: {rows:?}");
    assert!(*elided);
    assert!(*width <= *room + 0.5);
}

#[trial]
fn a_clamped_run_preserves_unspaced_script_wrapping() {
    let seen = observe(false);
    let scripts: Vec<_> =
        seen.iter().filter(|(text, ..)| matches!(*text, MYANMAR_EXTENDED_A | MYANMAR_EXTENDED_B | MYANMAR_EXTENDED_C | KANA_SUPPLEMENT)).collect();
    assert_eq!(scripts.len(), 4);
    for (text, rows, elided, width, room) in scripts {
        assert_eq!(rows.len(), 2, "{text:?} wraps onto two lines: {rows:?}");
        assert_eq!(rows.concat(), *text, "{text:?} keeps every letter: {rows:?}");
        assert!(!*elided, "{text:?} shows whole");
        assert!(*width <= *room + 0.5);
    }
}
