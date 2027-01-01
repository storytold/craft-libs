//! Find patterns, replacements and the matches across pages.
// Unwrapping, expecting and panicking on failure is fine in tests, unlike in shipped code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::find::{FindError, FindOptions, FindPattern, PARAGRAPH_MARK};
use craft_ui::testing::trial;

fn span(start: usize, end: usize) -> std::ops::Range<usize> {
    start..end
}

#[expect(clippy::unwrap_used, reason = "a test pattern that does not compile fails the test")]
fn compile(query: &str, options: FindOptions) -> FindPattern {
    let compiled = FindPattern::compile(query, &options);
    assert!(compiled.is_ok(), "{query:?} does not compile: {compiled:?}");
    compiled.ok().unwrap()
}

// ^p matches a paragraph mark and makes the pattern span paragraphs; <(c?t)> with wildcards finds "cat" and "cut" as whole words; an unclosed [ is a Wildcards error.
#[trial]
fn word_codes_and_wildcards_compile() {
    let paragraph = compile("a^pb", FindOptions::default());
    assert!(paragraph.spans_paragraphs());
    assert_eq!(paragraph.find_all(&format!("xa{PARAGRAPH_MARK}b"), 10), [span(1, 4)]);

    let wild = FindOptions { wildcards: true, ..Default::default() };
    let pattern = compile("<(c?t)>", wild);
    assert_eq!(pattern.find_all("cat cut cart concat", 10), [0..3, 4..7]);

    assert!(matches!(FindPattern::compile("a[b", &wild), Err(FindError::Wildcards(_))));
    assert!(matches!(FindPattern::compile("(", &FindOptions { regex: true, ..Default::default() }), Err(FindError::Regex(_))));
    assert_eq!(FindPattern::compile(&"a".repeat(2000), &FindOptions::default()).unwrap_err(), FindError::TooLong);
}

// An expression that can match a paragraph or section mark spans paragraphs, however it spells the mark (#6987).
#[trial]
fn an_expression_spans_paragraphs_when_it_can_match_a_mark() {
    let regex = FindOptions { regex: true, ..Default::default() };
    for query in [r"a\rb", r"\s", r"\x{1D}", "a\rb", r"\x0D", r"\u000D", r"[\x0D]", r"a[^b]c", r"\W", r"\D", r"\S", r"(?s).", r"\p{Cc}", "a.c"] {
        assert!(compile(query, regex).spans_paragraphs(), "{query:?}");
    }
    for query in ["abc", r"\w+", r"[a-z]", r"\d", r"\bword\b", r"\r{0}"] {
        assert!(!compile(query, regex).spans_paragraphs(), "{query:?}");
    }
    assert_eq!(compile(r"a[^b]c", regex).find_all(&format!("xa{PARAGRAPH_MARK}c"), 10), [span(1, 4)]);
}

// A page with more matches than the limit keeps `limit` of them and says so; setting the page again
// without the signal clears it.

// A pattern lists its named groups with their numbers; the lookup resolves `${name}` in a replacement.
