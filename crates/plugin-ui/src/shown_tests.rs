//! What a prompt shows of a manifest's text.

use craft_ui::testing::trial;

use crate::display_text;

/// An override, an isolate, a zero-width space and a line break cannot disguise an id; the joiner Persian is written with
/// stays.
#[trial]
fn hidden_characters_are_written_out() {
    assert_eq!(display_text("a\u{202E}b\u{2066}c\u{200B}d\ne", 64), "a\\u{202E}b\\u{2066}c\\u{200B}d\\u{000A}e");
    assert_eq!(display_text("a\u{034F}b", 64), "a\\u{034F}b");
    assert_eq!(display_text("✈\u{FE0F}", 64), "✈\u{FE0F}");
    let persian = "می\u{200C}خواهم";
    assert_eq!(display_text(persian, 64), persian);
}

/// The first and last character of every range Unicode lists as `Default_Ignorable_Code_Point`, and the other characters
/// that draw nothing, are written out. The characters beside those ranges that draw something stay.
#[trial]
fn every_range_of_invisible_characters_is_written_out() {
    let ignorable = "\u{AD}\u{34F}\u{61C}\u{115F}\u{1160}\u{17B4}\u{17B5}\u{180B}\u{180F}\u{200B}\u{200E}\u{200F}\u{202A}\u{202E}\u{2060}\u{206F}\
                     \u{3164}\u{FEFF}\u{FFA0}\u{FFF0}\u{FFF8}\u{1BCA0}\u{1BCA3}\u{1D173}\u{1D17A}\u{E0000}\u{E007F}\u{E0080}\u{E0100}\u{E01EF}\u{E0FFF}";
    let blank = "\u{2028}\u{2029}\u{2800}\u{FFF9}\u{FFFB}\u{13430}\u{1343F}\u{1D159}";
    for c in ignorable.chars().chain(blank.chars()) {
        assert_eq!(display_text(&format!("a{c}b"), 64), format!("a\\u{{{:04X}}}b", u32::from(c)));
    }
    let drawn = "\u{AE}\u{2801}\u{3163}\u{FFFC}\u{1342F}\u{1BC9F}\u{1D158}\u{1D15A}";
    assert_eq!(display_text(drawn, 64), drawn);
}

/// A text at the limit is whole, and a longer one is cut to the limit, never inside an escape.
#[trial]
fn a_long_text_is_cut_to_the_limit() {
    assert_eq!(display_text("abcd", 4), "abcd");
    assert_eq!(display_text("abcde", 4), "abc…");
    assert_eq!(display_text("ab\u{202E}cdef", 6), "ab…");
    assert_eq!(display_text("abc", 0), "");
}
