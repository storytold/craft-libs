//! Long style chains (ODF 1.3 §16.2 `style:parent-style-name`): what a paragraph or a span takes
//! from a style far up its chain is read as from a near one, and a hostile chain costs little.
//! The fixtures are written here by hand.

use crate::text::tests::{NS_T, package};
use crate::text::{import, parse};
use craft_flow::{FBlock, Inline, Kind};
use craft_wordmodel::Document;

/// Styles `{prefix}0` … `{prefix}{n-1}` of `family`, each based on the next and the last on `top`
/// (on nothing when `top` is empty), where style `i` has the content `own(i)` gives.
fn chain_of(prefix: &str, family: &str, n: usize, top: &str, own: impl Fn(usize) -> &'static str) -> String {
    (0..n)
        .map(|i| {
            let parent = if i + 1 == n { top.to_string() } else { format!("{prefix}{}", i + 1) };
            let parent = if parent.is_empty() { parent } else { format!(r#" style:parent-style-name="{parent}""#) };
            format!(r#"<style:style style:name="{prefix}{i}" style:family="{family}"{parent}>{}</style:style>"#, own(i))
        })
        .collect()
}

/// A text document with the common styles `defs`, the automatic styles `autos` and the body
/// `body`. Its default paragraph style states 10pt.
fn odt(defs: &str, autos: &str, body: &str) -> Vec<u8> {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:default-style style:family="paragraph"><style:text-properties fo:font-size="10pt"/></style:default-style><style:style style:name="Standard" style:family="paragraph"/>{defs}</office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles>{autos}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
    );
    package(&content, Some(&styles))
}

/// The kind of each paragraph of the body.
fn kinds(bytes: &[u8]) -> Vec<Kind> {
    let flow = parse(bytes).unwrap();
    flow.blocks.iter().filter_map(|b| if let FBlock::Para(p) = b { Some(p.kind) } else { None }).collect()
}

/// The size of each run of text in body paragraph `i`.
fn run_sizes(bytes: &[u8], i: usize) -> Vec<Option<f32>> {
    let flow = parse(bytes).unwrap();
    let Some(FBlock::Para(p)) = flow.blocks.get(i) else { panic!("paragraph {i}") };
    p.inlines.iter().filter_map(|i| if let Inline::Text(_, f) = i { Some(f.size) } else { None }).collect()
}

const HEADING: &str = r#"<style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph" style:parent-style-name="Standard"><style:text-properties fo:font-size="20pt"/></style:style>"#;
const TITLE: &str = r#"<style:style style:name="Title" style:family="paragraph" style:parent-style-name="Standard"><style:text-properties fo:font-size="28pt"/></style:style>"#;
/// Automatic text styles: half as large again, and 20pt.
const SPANS: &str = r#"<style:style style:name="T1" style:family="text"><style:text-properties fo:font-size="150%"/></style:style><style:style style:name="T2" style:family="text"><style:text-properties fo:font-size="20pt"/></style:style>"#;

#[test]
fn a_paragraph_is_a_heading_or_a_title_through_a_long_chain() {
    // Heading 1 and Title as the 3rd style of the paragraph's chain, and as the 21st and 41st.
    for n in [2, 20, 40] {
        let defs =
            format!("{HEADING}{TITLE}{}{}", chain_of("H", "paragraph", n, "Heading_20_1", |_| ""), chain_of("T", "paragraph", n, "Title", |_| ""));
        let got = kinds(&odt(&defs, "", r#"<text:p text:style-name="H0">h</text:p><text:p text:style-name="T0">t</text:p>"#));
        assert_eq!(got, [Kind::Heading(1), Kind::Title], "through {n} styles");
    }
}

#[test]
fn a_paragraph_keeps_the_heading_style_through_a_long_chain_of_automatic_styles() {
    // No custom style between: the paragraph is in the document's heading style itself.
    let style = |n: usize| {
        let autos = chain_of("P", "paragraph", n, "Heading_20_1", |_| "");
        let d: Document = import(&odt(HEADING, &autos, r#"<text:p text:style-name="P0">h</text:p>"#)).unwrap();
        d.body[0].as_para().unwrap().props.style.clone()
    };
    let near = style(2);
    assert!(near.is_some());
    assert_eq!(style(20), near);
}

#[test]
fn a_percent_size_in_a_far_heading_is_of_the_headings_size() {
    // "150%" in a heading is of the heading's size, however far up the chain Heading 1 is.
    let sizes = |n: usize| {
        let defs = format!("{HEADING}{}", chain_of("S", "paragraph", n, "Heading_20_1", |_| ""));
        run_sizes(&odt(&defs, SPANS, r#"<text:p text:style-name="S0">x<text:span text:style-name="T1">big</text:span></text:p>"#), 0)
    };
    let near = sizes(2);
    assert!(near[1] > Some(20.0), "{near:?}");
    assert_eq!(sizes(20), near);
}

#[test]
fn a_size_stated_far_up_a_headings_chain_is_the_headings() {
    // Heading 1 based on `n` styles, the farthest stating 20pt: a percent is of that size, and
    // text stating the same size has the style's size, not one of its own.
    let sizes = |n: usize| {
        let head = r#"<style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph" style:parent-style-name="S0"/>"#;
        let own = move |i: usize| if i + 1 == n { r#"<style:text-properties fo:font-size="20pt"/>"# } else { "" };
        let defs = format!("{head}{}", chain_of("S", "paragraph", n, "", own));
        let body = r#"<text:p text:style-name="Heading_20_1">x<text:span text:style-name="T1">big</text:span><text:span text:style-name="T2">same</text:span></text:p>"#;
        run_sizes(&odt(&defs, SPANS, body), 0)
    };
    let near = sizes(2);
    assert!(near[1] > Some(20.0) && near[2].is_none(), "{near:?}");
    assert_eq!(sizes(20), near);
}

#[test]
fn a_custom_styles_percent_size_is_of_a_size_stated_far_up() {
    // S0 states 50% and the farthest style 20pt.
    let size = |n: usize| {
        let own = move |i: usize| match i {
            0 => r#"<style:text-properties fo:font-size="50%"/>"#,
            i if i + 1 == n => r#"<style:text-properties fo:font-size="20pt"/>"#,
            _ => "",
        };
        let d = import(&odt(&chain_of("S", "paragraph", n, "Standard", own), "", r#"<text:p text:style-name="S0">x</text:p>"#)).unwrap();
        let id = d.body[0].as_para().unwrap().props.style.clone().expect("the custom style");
        d.styles.para_style_props(&id).1.size
    };
    let near = size(3);
    assert!(near.is_some_and(|s| s > 5.0), "{near:?}");
    assert_eq!(size(20), near);
}

#[test]
fn direct_formatting_stated_far_up_a_chain_of_automatic_styles_is_read() {
    // The farthest automatic paragraph style centres and the farthest text style is bold.
    let read = |n: usize| {
        let para = move |i: usize| if i + 1 == n { r#"<style:paragraph-properties fo:text-align="center"/>"# } else { "" };
        let text = move |i: usize| if i + 1 == n { r#"<style:text-properties fo:font-weight="bold"/>"# } else { "" };
        let autos = format!("{}{}", chain_of("P", "paragraph", n, "Standard", para), chain_of("C", "text", n, "", text));
        let d = import(&odt("", &autos, r#"<text:p text:style-name="P0"><text:span text:style-name="C0">x</text:span></text:p>"#)).unwrap();
        let p = d.body[0].as_para().unwrap();
        (p.props.align, p.runs.iter().map(|r| r.props.bold).collect::<Vec<_>>())
    };
    let near = read(2);
    assert!(near.0.is_some() && near.1.contains(&Some(true)), "{near:?}");
    assert_eq!(read(20), near);
}

#[test]
fn a_loop_and_a_very_long_chain_are_read_without_following_them_for_every_paragraph() {
    // A loop of 40 styles with Heading 1 in it, 30 styles from where the paragraph enters it.
    let ring: String = (0..40)
        .map(|i| {
            let shown = if i == 30 { r#" style:display-name="Heading 1""# } else { "" };
            format!(r#"<style:style style:name="R{i}"{shown} style:family="paragraph" style:parent-style-name="R{}"/>"#, (i + 1) % 40)
        })
        .collect();
    // And a chain of 3000 styles, with 3000 paragraphs and spans at its start: following it to
    // its end for each of them would be millions of steps.
    let long = format!("{}{}", chain_of("S", "paragraph", 3000, "Standard", |_| ""), chain_of("C", "text", 3000, "", |_| ""));
    let paras = r#"<text:p text:style-name="S0"><text:span text:style-name="C0">x</text:span></text:p>"#.repeat(3000);
    let bytes = odt(&format!("{ring}{long}"), "", &format!(r#"<text:p text:style-name="R0">r</text:p>{paras}"#));
    let got = kinds(&bytes);
    assert_eq!(got.len(), 3001);
    assert_eq!(got[0], Kind::Heading(1), "the heading in the loop");
    assert_eq!(import(&bytes).unwrap().body.len(), 3001);
}

#[test]
fn text_stating_a_far_kinds_size_or_font_has_it_in_the_document() {
    // The document gets 16 custom styles of a chain. Past that the kind's style isn't under the
    // paragraph's, so text that states what the kind's style states has to keep it.
    let code = r#"<style:style style:name="Preformatted_20_Text" style:family="paragraph" style:parent-style-name="Standard"><style:text-properties fo:font-family="'Courier New'"/></style:style>"#;
    let mono = r#"<style:style style:name="T3" style:family="text"><style:text-properties fo:font-family="'Courier New'"/></style:style>"#;
    for n in [2, 16, 17, 20, 33, 63] {
        let last = |defs: &str, top: &str, span: &str| {
            let defs = format!("{defs}{}", chain_of("S", "paragraph", n, top, |_| ""));
            let body = format!(r#"<text:p text:style-name="S0">x<text:span text:style-name="{span}">same</text:span></text:p>"#);
            let d = import(&odt(&defs, &format!("{SPANS}{mono}"), &body)).unwrap();
            let p = d.body[0].as_para().unwrap();
            d.styles.resolve_char(p.props.style.as_deref(), &p.runs.last().expect("a run").props)
        };
        assert_eq!(last(HEADING, "Heading_20_1", "T2").size, 20.0, "through {n} styles");
        assert_eq!(last(code, "Preformatted_20_Text", "T3").font, "Courier New", "through {n} styles");
    }
}
