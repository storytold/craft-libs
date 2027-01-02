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

// Look-around and back-references, which the linear-time engine refuses, are found through the
// backtracking engine, case folded as asked; their groups come back for a replacement.
#[trial]
fn look_around_and_back_references_are_found() {
    let regex = FindOptions { regex: true, ..Default::default() };
    let text = r"\section{A} section \Section{B}";
    let behind = compile(r"(?<=\\)section", regex);
    assert_eq!(behind.find_all(text, 10).len(), 2, "case folded, and the plain word left out");
    let cased = compile(r"(?<=\\)section", FindOptions { match_case: true, ..regex });
    assert_eq!(cased.find_all(text, 10).len(), 1);
    let ahead = compile(r"foo(?!bar)", regex);
    assert_eq!(ahead.find_all("foobar foobaz", 10), [span(7, 10)]);
    let twice = compile(r"\b(\w+) \1\b", regex);
    let found = twice.find_all("the the cat cat dog", 10);
    assert_eq!(found.len(), 2);
    let groups = twice.groups("the the cat cat dog", found[1].clone());
    assert_eq!(groups.get(1).cloned().flatten(), Some(span(8, 11)));
    // A named back-reference alone, which regex-syntax reads as an unknown escape.
    let named = compile(r"(?<w>a)\k<w>", regex);
    assert_eq!(named.find_all("xaay", 10), [span(1, 3)]);
    assert!(named.group_index("w").is_some());
    // Python's form, which regex-syntax reads as an unknown flag.
    assert_eq!(compile(r"(?P<w>a)(?P=w)", regex).find_all("xaay", 10), [span(1, 3)]);
    // `\K` is refused rather than giving a replacement empty groups.
    assert!(FindPattern::compile(r"(?=a)(a)\Kb", &regex).is_err());
    // `\G` likewise; the same letters in a comment are text the linear engine skips.
    assert!(FindPattern::compile(r"(?!\G)(a)", &regex).is_err());
    assert!(FindPattern::compile("(?x)a # \\K", &regex).is_ok(), "a comment's \\K");
    for commented in ["(?x)a(?=b) # \\K", "(?x)a(?=b) # \\G"] {
        assert_eq!(compile(commented, regex).find_all("ab", 10), [span(0, 1)], "{commented}");
    }
}

// `(?R)`, which both engines would read as a flag and match something else, is refused; an
// expression that backtracks without end is stopped and says so instead of passing for complete.
#[trial]
fn recursion_is_refused_and_runaway_backtracking_is_reported() {
    let regex = FindOptions { regex: true, ..Default::default() };
    assert_eq!(FindPattern::compile(r"\((?:[^()]|(?R))*\)", &regex).unwrap_err(), FindError::Regex(crate::find::RegexError::Recursion));
    for class in [r"[(?R)]", r"[a[b](?R)]", r"[](?R)]", r"[^](?R)]"] {
        assert!(FindPattern::compile(class, &regex).is_ok(), "(?R) in the class {class} is characters");
    }
    let runaway = compile(r"(a+)+(?=b)\1", regex);
    let text = "a".repeat(40);
    assert_eq!(runaway.try_find_all(&text, 10).unwrap_err(), FindError::Regex(crate::find::RegexError::TooComplex));
    assert_eq!(runaway.try_find_page(&text, 10).unwrap_err(), FindError::Regex(crate::find::RegexError::TooComplex), "a page too");
    assert!(compile(r"a(?=a)", regex).try_find_all(&text, 10).is_ok_and(|found| !found.is_empty()));
}

// The step limit is for one start position, so a long text without a match does not use it up.
// Slow for a unit test because the text has to be longer than the limit.
#[trial]
fn a_long_text_between_two_matches_is_searched_to_its_end() {
    let regex = FindOptions { regex: true, ..Default::default() };
    for (query, found) in [(r"(?<=\\)section", r"\section"), (r"foo(?!bar)", "foo")] {
        let text = format!("{found}{}{found}", "-".repeat(crate::find::BACKTRACK_LIMIT + 1));
        let matches = compile(query, regex).try_find_all(&text, 10).unwrap();
        assert_eq!(matches.len(), 2, "{query}");
        assert_eq!(matches[1].end, text.len(), "{query}");
    }
}

// Matches and start positions that each stay within the step limit add up, so the call as a whole
// has a limit too. The clock is the test's, so the result does not depend on the machine.
#[trial]
fn many_expensive_matches_or_positions_are_stopped_when_the_calls_time_is_over() {
    let regex = FindOptions { regex: true, ..Default::default() };
    let too_complex = Some(FindError::Regex(crate::find::RegexError::TooComplex));
    let matching = "aaaaaaaa x\n".repeat(20);
    let without_match = "a".repeat(1000);
    for (query, text, matches) in [(r"(a+)+\1b|x", &matching, 20), (r"(?s)(?=.*zzz)a", &without_match, 0)] {
        let pattern = compile(query, regex);
        let (found, error) = pattern.find_while(text, 100, || false);
        assert_eq!((found.len(), error), (matches, None), "{query} with time enough");
        let mut asked = 0;
        let (found, error) = pattern.find_while(text, 100, || {
            asked += 1;
            asked > 50
        });
        assert_eq!(error, too_complex, "{query}");
        assert!(found.len() <= matches / 2, "{query} kept on after its time");
    }
}

// An expression the backtracking engine refuses names what is wrong with it, as the linear-time
// engine does for the same mistake without look-around.
#[trial]
fn a_refusal_after_look_around_says_what_is_wrong() {
    let regex = FindOptions { regex: true, ..Default::default() };
    let kind = |query: &str| match FindPattern::compile(query, &regex) {
        Err(FindError::Regex(kind)) => kind,
        other => panic!("{query:?} is not refused as an expression: {other:?}"),
    };
    for mistake in [r"(?P<>x)", r"x(?Z)", "x\\", r"x\q", r"[z-a]", r"(x", r"[x", "x)", r"(?<w>x)(?<w>y)", r"(?P<1>x)", r"x{2,1}"] {
        let alone = kind(mistake);
        assert_ne!(alone, crate::find::RegexError::Unsupported, "{mistake}");
        assert_eq!(kind(&format!("(?=a){mistake}")), alone, "{mistake} after a look-ahead");
    }
}

// `(?R)` in an extended-mode comment is text, as both engines read it; once the mode ends, it is
// recursion again.
#[trial]
fn recursion_in_an_extended_mode_comment_is_text() {
    let regex = FindOptions { regex: true, ..Default::default() };
    // In a class: after white space before `^` and `]`, and past a comment holding a `]`.
    for commented in ["(?x)a # (?R)", "(?x)a(?=b) # (?R)", "(?xi)a # (?R)\nb", "(?x)[ ^ ](?R)]", "(?x)[a # ] (?R)\nb]"] {
        assert!(FindPattern::compile(commented, &regex).is_ok(), "{commented:?}");
    }
    // Also where a flag group follows white space, and after a look-around.
    for live in [
        "(?x)a (?-x)# (?R)",
        "(?x:a)# (?R)",
        "(?x)a(?-x:#(?R))",
        "(?x)( ?-x:# (?R))",
        "(?=a)a(?R)",
        "(?x)(?=a)( ?-x:# (?R))",
        "(?x)(?=a)a(?R#c\n)",
        "(?=a)a(?R(?#c))",
        "(?x)(?=a)a(?R #c\n )",
        "(?x)(?=a)(? #c\n R)a",
    ] {
        assert_eq!(FindPattern::compile(live, &regex).unwrap_err(), FindError::Regex(crate::find::RegexError::Recursion), "{live:?}");
    }
}

#[trial]
fn a_look_behind_too_big_to_build_is_refused() {
    let regex = FindOptions { regex: true, ..Default::default() };
    // A variable-length look-behind's reverse automaton of a million states.
    assert_eq!(FindPattern::compile(r"(?<=(?:a{1000}){1000}b*)x", &regex).unwrap_err(), FindError::Regex(crate::find::RegexError::TooBig));
    // A mistake in a variable-length look-behind is that mistake, as without the look-behind.
    let refused = |query: &str| FindPattern::compile(query, &regex).unwrap_err();
    assert_eq!(refused(r"(?<=[z-a]*)x"), refused(r"[z-a]*x"));
    assert_eq!(compile(r"(?<=ab*)x", regex).find_all("abbx ax x", 10), [span(3, 4), span(6, 7)]);
}

// A subroutine call, which the backtracking engine inlines while compiling (each call doubling the
// program in the first), is refused before anything is built; `\K` and `\G` are refused the same way.
// All are `Unsupported` also without a look-around, where regex-syntax reads an unknown escape or flag.
#[trial]
fn subroutine_calls_and_match_start_escapes_are_refused() {
    let regex = FindOptions { regex: true, ..Default::default() };
    for call in [r"(?=a)(a|b\g<1>\g<1>)", r"(?=a)(a)\g<1>", r"(?=a)(?<w>a)(?P>w)", r"(a)\g<1>", r"(?P<w>a)(?P>w)", r"(?=a)a\K", r"a\K", r"\Ga"] {
        assert_eq!(FindPattern::compile(call, &regex).unwrap_err(), FindError::Regex(crate::find::RegexError::Unsupported), "{call}");
    }
    assert_eq!(FindPattern::compile(r"a\q\K", &regex).unwrap_err(), FindError::Regex(crate::find::RegexError::BadEscape), "a mistake is still one");
}
