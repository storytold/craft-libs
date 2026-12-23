//! Hostile and generated input, from WordCraft's cross-format tests (`crates/formats/src/tests.rs`):
//! nesting, column specs and labels are bounded and linear, the export carries no TeX commands
//! from the document, and text survives a round trip.

use craft_latex::{export, import, latex_to_linear, linear_to_latex};
use craft_wordmodel::Document;

fn text(tex: &str) -> String {
    import(tex.as_bytes()).plain_text(Default::default())
}

#[test]
fn deep_nesting_is_bounded() {
    assert!(text(&("{\\textbf{".repeat(50_000) + "x")).contains('x'));
    assert!(text(&("\\begin{itemize}\\item ".repeat(10_000) + "deep")).contains("deep"));
    let _ = import(("\\begin{tabular}{l}".repeat(2_000) + "cell").as_bytes());
    let _ = import(format!("${}x{}$", "\\frac{".repeat(10_000), "}".repeat(10_000)).as_bytes());
    // `*{n}{…}` column specs nested 100k deep, and repeats multiplying past what a table holds.
    assert!(text(&format!("\\begin{{tabular}}{{{}l{}}}x\\end{{tabular}}", "*{1}{".repeat(100_000), "}".repeat(100_000))).contains('x'));
    assert!(text(&format!("\\begin{{tabular}}{{{}p{{1cm}}{}}}x\\end{{tabular}}", "*{64}{".repeat(30), "}".repeat(30))).contains('x'));
    // An equation of unmatched `(` and one nested 100k deep convert (craft-math's
    // `hostile_math_is_linear_and_carries_no_commands` counts the characters read).
    assert_eq!(linear_to_latex(&"(".repeat(200_000)).len(), 200_000);
    let nested = format!("{}x{}", "(".repeat(100_000), ")".repeat(100_000));
    assert_eq!(linear_to_latex(&nested).len(), 200_001);
    assert_eq!(linear_to_latex("(a)/(b)"), "\\frac{a}{b}");
    assert_eq!(linear_to_latex("((a)/(b))/(c)"), "\\frac{\\frac{a}{b}}{c}");
}

/// The reader marks fractions with three noncharacters. In a source they are dropped, also after a
/// backslash: they nested without limit (a stack overflow) and doubled the output at each level.
#[test]
fn private_marks_in_the_source_are_dropped() {
    assert_eq!(latex_to_linear("x\\\u{FDD0}a\\\u{FDD1}b\\\u{FDD2}y {c \\over\u{FDD1} d}"), r"x\a \b \y (c)/(d)");
    for n in [20, 20_000] {
        let src = "\\\u{FDD0}\\\u{FDD2}".repeat(n) + &"\\\u{FDD1}".repeat(n);
        assert!(latex_to_linear(&src).len() <= src.len());
    }
    let src = "\\\u{FDD0}".repeat(60_000) + &"\\\u{FDD1}\\\u{FDD2}".repeat(60_000);
    assert!(latex_to_linear(&src).len() <= src.len());
}

/// What a document says in an equation or a bookmark name is not written to the exported file as
/// TeX commands: compiling the export must not read files or run programs the document names.
#[test]
fn latex_export_carries_no_commands_from_the_document() {
    let tex = linear_to_latex("\\input secret.txt \\immediate\\write18\\bgroup id\\egroup \\csname x\\endcsname");
    for cmd in ["\\input", "\\immediate", "\\write", "\\bgroup", "\\egroup", "\\csname", "\\endcsname"] {
        assert!(!tex.contains(cmd), "{cmd} in {tex}");
    }
    assert!(tex.contains("\\backslash input"), "{tex}");
    for linear in ["a^^5cinput secret.txt ", "a^^^^5cinput", "x^(^^5cinput)", "^^5cinput"] {
        assert!(!linear_to_latex(linear).contains("^^"), "{linear}");
    }
    let deep = format!("{}^^5cinput x{}", "x^(".repeat(40), ")".repeat(40));
    assert!(!linear_to_latex(&deep).contains("^^"));
    assert_eq!(linear_to_latex("\\alpha+\\sin x+\\mathbb R"), "\\alpha+\\sin x+\\mathbb R");
    assert_eq!(linear_to_latex("x^2^3"), "x^2^3");
    let d = import("Text $\\input secret.txt $ and \\hypertarget{^^5cinput secret.txt ^^5c}{here}.".as_bytes());
    let out = export(&d);
    assert!(!out.contains("\\input") && !out.contains("^^"), "{out}");
}

proptest::proptest! {
    #[test]
    fn fuzz_latex(s in "(\\\\(begin|end)\\{(itemize|tabular|verbatim|quote|center|x)\\}|\\\\[a-zA-Z]{1,8}\\*?|\\\\[^a-zA-Z]|[{}\\[\\]$&%~^_#]|\n\n|[a-z ]){0,150}") {
        let d = import(s.as_bytes());
        let _ = export(&d);
    }

    #[test]
    fn latex_text_round_trips(words in proptest::collection::vec("[a-zA-Z0-9{}$&%#_~^\\\\<>|`'.!-]{1,8}", 1..8)) {
        let text = words.join(" ");
        let tex = export(&Document::from_text(&text));
        let got = import(tex.as_bytes()).plain_text(Default::default());
        proptest::prop_assert_eq!(got.trim(), text.trim(), "tex: {}", tex);
    }
}
