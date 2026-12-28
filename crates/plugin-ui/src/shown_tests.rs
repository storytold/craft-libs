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

/// A text at the limit is whole, and a longer one is cut to the limit, never inside an escape.
#[trial]
fn a_long_text_is_cut_to_the_limit() {
    assert_eq!(display_text("abcd", 4), "abcd");
    assert_eq!(display_text("abcde", 4), "abc…");
    assert_eq!(display_text("ab\u{202E}cdef", 6), "ab…");
    assert_eq!(display_text("abc", 0), "");
}
