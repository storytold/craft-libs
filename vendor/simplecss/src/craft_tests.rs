// Copyright 2026 the Craft Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Tests of the local changes that `README.craft.md` lists.

use std::cell::Cell;
use std::vec::Vec;

use crate::{
    AttributeOperator, Declaration, DeclarationTokenizer, Element, Error, PseudoClass, Rule,
    Selector, StyleSheet, TextPos,
};

std::thread_local! {
    /// The bytes walked to find positions, the parts of selectors counted for a specificity, the
    /// specificities read and the elements matched.
    static STEPS: Cell<usize> = const { Cell::new(0) };
}

/// Adds `steps` to the work of this thread.
pub(crate) fn count(steps: usize) {
    STEPS.with(|s| s.set(s.get() + steps));
}

/// The steps `work` takes.
fn steps(work: impl FnOnce()) -> usize {
    STEPS.with(|s| s.set(0));
    work();
    STEPS.with(Cell::get)
}

/// Checks that twice the text takes at most about twice the steps. Four times is quadratic.
fn assert_grows_with_length(work: impl Fn(usize)) {
    let (once, twice) = (steps(|| work(500)), steps(|| work(1000)));
    assert!(
        twice <= once * 5 / 2,
        "{once} steps, then {twice} for twice the text"
    );
}

/// The sheet of `text` when it keeps at most `limit` rules and declarations.
fn within(text: &str, limit: usize) -> StyleSheet<'_> {
    let mut sheet = StyleSheet::new();
    sheet.parse_within(text, limit);
    sheet
}

#[test]
fn a_long_rule_takes_steps_in_step_with_its_length() {
    assert_grows_with_length(|n| {
        let text = format!("a {{ {} }}", "b:1 2;".repeat(n));
        assert_eq!(StyleSheet::parse(&text).rules[0].declarations.len(), n);
    });
}

#[test]
fn a_long_inline_style_takes_steps_in_step_with_its_length() {
    assert_grows_with_length(|n| {
        let text = "b:1 2;".repeat(n);
        assert_eq!(DeclarationTokenizer::from(text.as_str()).count(), n);
    });
}

#[test]
fn many_selectors_that_are_skipped_take_steps_in_step_with_their_length() {
    assert_grows_with_length(|n| {
        let text = "a & b { c:d }\n".repeat(n);
        assert!(StyleSheet::parse(&text).rules.is_empty());
    });
}

#[test]
fn many_texts_are_not_sorted_again_for_each() {
    assert_grows_with_length(|n| {
        let mut sheet = StyleSheet::new();
        for _ in 0..n {
            sheet.parse_more(".a { b:c }");
        }
        assert_eq!(sheet.rules.len(), n);
    });
    // Nor is the specificity of a selector of 1,000 parts worked out again when each text goes
    // before it. That would take more than 100,000 steps.
    let long = format!("{} {{ b:c }}", "#a".repeat(1000));
    let mut sheet = StyleSheet::parse(&long);
    let steps = steps(|| (0..100).for_each(|_| sheet.parse_more("a { b:c }")));
    assert!(steps < 5000, "{steps} steps");
    assert_eq!(sheet.rules.len(), 101);
    assert_eq!(sheet.rules[100].selector.specificity(), [255, 0, 0]);
}

#[test]
fn texts_parsed_one_by_one_give_the_order_of_one_text() {
    let texts = [
        ".b { x:1 }",
        "a { x:2 } #c { x:3 }",
        "",
        "a, .b { x:4 }",
        "* { x:5 }",
    ];
    let mut sheet = StyleSheet::new();
    for text in texts {
        sheet.parse_more(text);
    }
    assert_eq!(
        sheet.to_string(),
        "* { x:5; }\na { x:2; }\na { x:4; }\n*[class~='b'] { x:1; }\n*[class~='b'] { x:4; }\n*[id='c'] { x:3; }"
    );
}

#[test]
fn a_selector_that_the_caller_replaces_keeps_its_place_in_the_order() {
    let mut sheet = StyleSheet::parse("#a { x:1 }");
    sheet.rules[0].selector = Selector::parse("a").unwrap();
    sheet.parse_more(".b { x:2 }");
    assert_eq!(sheet.to_string(), "a { x:1; }\n*[class~='b'] { x:2; }");
}

#[test]
fn rules_that_the_caller_adds_are_put_in_order_and_counted() {
    let rule = |selector, declarations: Vec<Declaration<'static>>| Rule {
        selector: Selector::parse(selector).unwrap(),
        declarations,
    };
    let x = Declaration {
        name: "x",
        value: "1",
        important: false,
    };
    let mut sheet = StyleSheet::new();
    sheet.rules = [
        rule("#c", [x].to_vec()),
        rule("d", Vec::new()),
        rule("a", [x].to_vec()),
    ]
    .into();
    sheet.parse_within(".b { x:2 }", 6);
    assert_eq!(
        sheet.to_string(),
        "a { x:1; }\n*[class~='b'] { x:2; }\n*[id='c'] { x:1; }"
    );
    assert!(!sheet.truncated());
    sheet.parse_within("e { x:3 }", 6);
    assert!(sheet.truncated());
}

#[test]
fn a_sheet_keeps_what_fits_and_says_when_it_does_not() {
    // Two selectors with two declarations each: six places.
    let two = "a, b { c:d; e:f }";
    let full = within(two, 6);
    assert!(!full.truncated());
    assert_eq!(full.rules.len(), 2);

    let short = within(two, 5);
    assert!(short.truncated());
    assert!(short.rules.is_empty());
}

#[test]
fn a_rule_set_past_the_limit_is_left_out_whole() {
    let kept = "x { y:z; }";
    // Too many declarations, too many selectors, and both at once.
    for next in [
        "a { b:1; b:2; b:3 }",
        "a, b, c, d { e:f }",
        "a, b { c:1; c:2 }",
    ] {
        let text = format!("x {{ y:z }} {next} w {{ y:z }}");
        let sheet = within(&text, 5);
        assert!(sheet.truncated(), "{next}");
        assert_eq!(sheet.to_string(), kept, "{next}");
    }
}

#[test]
fn a_full_sheet_still_skips_what_it_would_not_keep() {
    let sheet = within("x { y:z } a, b {} & { c:d } @e { f { g:h } } /* i */", 2);
    assert!(!sheet.truncated());
    assert_eq!(sheet.rules.len(), 1);
}

#[test]
fn the_limit_covers_all_the_texts_of_a_sheet() {
    let mut sheet = StyleSheet::new();
    sheet.parse_within("a { b:c }", 4);
    sheet.parse_within("d { b:c }", 4);
    assert!(!sheet.truncated());
    sheet.parse_within("e { b:c }", 4);
    assert!(sheet.truncated());
    // Nothing is read after the first rule set that is missing.
    sheet.parse_within("f { b:c }", 100);
    assert_eq!(sheet.to_string(), "a { b:c; }\nd { b:c; }");
}

#[test]
fn a_parsed_sheet_has_the_documented_limit() {
    let text = |selectors: usize, declarations: usize| {
        format!(
            "{} {{ {} }}",
            ["a"].repeat(selectors).join(","),
            "b:c;".repeat(declarations)
        )
    };
    // 2,000 rules of 1,999 declarations take 4,000,000 places, and one more declaration in each
    // takes 2,000 more.
    let past = text(2000, 2000);
    assert!(StyleSheet::parse(&past).truncated());
    let fits = text(2000, 1999);
    assert!(!StyleSheet::parse(&fits).truncated());
    // A sheet made with a higher limit keeps what the others leave out.
    let mut sheet = StyleSheet::with_limit(4_002_000);
    sheet.parse_more(&past);
    assert!(!sheet.truncated());
    assert_eq!(sheet.rules.len(), 2000);
}

#[test]
fn a_sheet_keeps_its_own_limit_over_all_its_texts() {
    let mut sheet = StyleSheet::with_limit(4);
    sheet.parse_more("a { b:c }");
    sheet.parse_more("d { b:c }");
    assert!(!sheet.truncated());
    sheet.parse_more("e { b:c }");
    assert!(sheet.truncated());
    assert_eq!(sheet.to_string(), "a { b:c; }\nd { b:c; }");
}

#[test]
fn a_run_of_comments_in_a_selector_is_skipped() {
    let run = "/**/".repeat(200_000);
    let spaced = "/**/ ".repeat(200_000);
    for (text, selector) in [
        (format!("a{run}.b {{ c:d }}"), "a[class~='b']"),
        (format!("a{run} b {{ c:d }}"), "a b"),
        (format!("a >{run}b {{ c:d }}"), "a > b"),
        (format!("a >{spaced}b {{ c:d }}"), "a > b"),
        (format!("a {spaced}b {{ c:d }}"), "a b"),
    ] {
        assert_eq!(
            StyleSheet::parse(&text).to_string(),
            format!("{selector} {{ c:d; }}")
        );
    }
}

/// The element `a` with this many parents and as many siblings before it, all of them `a` but the
/// first, which is `b`.
struct Nth(usize);

impl Element for Nth {
    fn parent_element(&self) -> Option<Self> {
        self.0.checked_sub(1).map(Nth)
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.parent_element()
    }

    fn has_local_name(&self, name: &str) -> bool {
        name == if self.0 == 0 { "b" } else { "a" }
    }

    fn attribute_matches(&self, _: &str, _: AttributeOperator<'_>) -> bool {
        false
    }

    fn pseudo_class_matches(&self, _: PseudoClass<'_>) -> bool {
        false
    }
}

#[test]
fn a_selector_of_many_steps_is_followed_in_a_loop() {
    const STEPS: usize = 100_000;
    for combinator in ["+", ">"] {
        let text = format!("b{}", format!("{combinator}a").repeat(STEPS));
        let selector = Selector::parse(&text).unwrap();
        assert!(selector.matches(&Nth(STEPS)));
        // One element more ends at an `a`, and one less has no element for the `b`.
        assert!(!selector.matches(&Nth(STEPS + 1)));
        assert!(!selector.matches(&Nth(STEPS - 1)));
    }
    assert!(Selector::parse("b a > a + a").unwrap().matches(&Nth(5)));
    assert!(!Selector::parse("b + a > a").unwrap().matches(&Nth(5)));
}

#[test]
fn a_selector_of_many_ancestors_looks_at_each_element_a_few_times() {
    // No element is a `c`. Trying the rest of the selector again from every ancestor would take
    // more than 10,000 steps.
    let selector = Selector::parse("c a a a").unwrap();
    let steps = steps(|| assert!(!selector.matches(&Nth(50))));
    assert!(steps <= 100, "{steps} steps");
    // Of the ancestors that could be the first `a`, only the farthest is a child of the `b`.
    assert!(Selector::parse("b > a a > a a").unwrap().matches(&Nth(5)));
    assert!(!Selector::parse("b > a a > a a").unwrap().matches(&Nth(3)));
}

/// An element without a parent or siblings.
struct Alone<'a> {
    name: &'a str,
    attributes: &'a [(&'a str, &'a str)],
}

impl Element for Alone<'_> {
    fn parent_element(&self) -> Option<Self> {
        None
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        None
    }

    fn has_local_name(&self, name: &str) -> bool {
        name == self.name
    }

    fn attribute_matches(&self, name: &str, operator: AttributeOperator<'_>) -> bool {
        let mut attributes = self.attributes.iter();
        attributes.any(|(n, value)| *n == name && operator.matches(value))
    }

    fn pseudo_class_matches(&self, class: PseudoClass<'_>) -> bool {
        class == PseudoClass::FirstChild
    }
}

/// The index gives every rule that matches, in order, and leaves out those that ask for something
/// else.
#[test]
fn an_index_gives_the_rules_that_an_element_may_match() {
    let selectors = [
        "a",
        "*",
        ".b",
        ".b.c",
        "#d",
        "[e]",
        "[e='f g']",
        "[e~='g']",
        "[e|='f']",
        "a.b:first-child",
        "a[e]",
        "h .b",
        "h",
        "[class~='']",
    ];
    // Not parsed as one sheet, which would put them in order of specificity.
    let rules = selectors.map(|selector| Rule {
        selector: Selector::parse(selector).unwrap(),
        declarations: Vec::new(),
    });
    let mut sheet = StyleSheet::new();
    sheet.rules.extend(rules);
    let index = sheet.index();
    let elements: [(&str, &[(&str, &str)], &[usize]); 6] = [
        ("a", &[], &[0, 1]),
        ("a", &[("class", "b")], &[0, 1, 2, 9, 11]),
        ("x", &[("class", "c b  b")], &[1, 2, 3, 9, 11, 13]),
        ("h", &[("id", "d"), ("id", "d")], &[1, 4, 12]),
        ("x", &[("e", "f g")], &[1, 5, 6, 7, 8, 10]),
        ("x", &[("e", "f-g"), ("b", "c")], &[1, 5, 8, 10]),
    ];
    for (name, attributes, expected) in elements {
        let found = index.candidates(name, attributes.iter().copied());
        assert_eq!(found, expected, "{name} {attributes:?}");
        let element = Alone { name, attributes };
        for (position, rule) in sheet.rules.iter().enumerate() {
            let matches = rule.selector.matches(&element);
            assert!(!matches || found.contains(&position), "{}", rule.selector);
        }
    }
}

#[test]
fn an_index_finds_one_rule_among_many() {
    let text: String = (0..1000)
        .map(|n| format!("a.b{n} {{ c:d }} a#b{n} {{ c:d }}"))
        .collect();
    let index = StyleSheet::parse(&text).index();
    let found = index.candidates("a", [("class", "b7 b7"), ("id", "b8")]);
    assert_eq!(found, [7, 1008]);
}

#[test]
fn the_selector_tokenizer_still_gives_positions() {
    let error = crate::SelectorTokenizer::from("a\n&").find(Result::is_err);
    assert_eq!(error, Some(Err(Error::InvalidIdent(TextPos::new(2, 1)))));
}
