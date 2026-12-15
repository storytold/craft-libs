//! HTML documents (feature `flow`): the HTML parts of WordCraft's cross-format and MathML tests
//! (`crates/formats/src/tests.rs`, `mathml.rs`): equations through HTML, hostile input, entities.

use craft_flow::{FBlock, Inline};
use craft_html::doc::{import, inlines_html, parse};
use std::time::{Duration, Instant};

fn equations(html: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for b in &parse(html).blocks {
        if let FBlock::Para(p) = b {
            for i in &p.inlines {
                if let Inline::Equation { linear, display } = i {
                    out.push((linear.clone(), *display));
                }
            }
        }
    }
    out
}

#[test]
fn html_export_round_trips_equations() {
    for (linear, display) in [("y=2x_s", false), ("x=(-b±√(b^2-4ac))/2a", true), ("∑_(k=1)^n▒k", false), ("■(a&b@c&d)", false)] {
        let html = inlines_html(&[Inline::Equation { linear: linear.into(), display }]);
        assert!(html.starts_with("<math"), "{html}");
        assert_eq!(equations(&format!("<p>Before {html} after</p>")), vec![(linear.to_string(), display)], "{html}");
    }
    // Text after the equation still arrives; an unclosed element ends with the input.
    assert!(import("<p><math><mi>x</mi></math> tail</p>").plain_text(Default::default()).contains("tail"));
    assert!(!equations("<p><math><mfrac><mi>x").is_empty());
    let deep = format!("<math>{}<mi>x</mi>{}</math>", "<mrow>".repeat(5000), "</mrow>".repeat(5000));
    assert!(equations(&deep).len() <= 1);
}

#[test]
fn math_over_the_token_cap_is_skipped_to_its_end() {
    // Past the cap, the rest of the element is dropped, not read as body text.
    let html = format!("<p><math>{}<mrow><mi>z</mi></mrow></math> tail</p>", "<mi>y</mi>".repeat(craft_math::mathml::MAX_NODES * 2));
    let mut text = String::new();
    for b in &parse(&html).blocks {
        if let FBlock::Para(p) = b {
            for i in &p.inlines {
                if let Inline::Text(t, _) = i {
                    text.push_str(t);
                }
            }
        }
    }
    assert_eq!(text.trim(), "tail");
}

#[test]
fn deep_nesting_is_bounded() {
    let html = "<div><table><tr><td>".repeat(5000) + "x";
    assert!(import(&html).plain_text(Default::default()).contains('x'));
}

#[test]
fn entities_in_text() {
    let d = import("<p>&lt;&amp;&#65;&eacute; &nosuchentity; &#x41;</p>");
    assert_eq!(d.plain_text(Default::default()).trim(), "<&Aé &nosuchentity; A");
    // An entity name longer than the scan window is left alone.
    let long = format!("<p>&{};</p>", "a".repeat(40));
    assert!(import(&long).plain_text(Default::default()).contains(&"a".repeat(40)));
}

#[test]
fn relative_font_sizes_use_the_inherited_size() {
    let doc = import(
        "<style>.relative { font-size: 2em }</style>\
         <p style='font-size: 32px'>parent <span class='relative'>em <b style='font-size: 150%'>nested</b></span> \
         <span style='font-size: 2em; font-size: 150%'>cascade</span> \
         <small style='font-size: 2em'>small</small> <span style='font-size: 2rem'>rem</span> \
         <span style='font-size: 10pt'>absolute</span></p>\
         <p><span style='font-size: 150%'>default</span></p>",
    );
    let sizes = |text: &str| {
        doc.body
            .iter()
            .filter_map(|block| match &**block {
                craft_wordmodel::Block::Para(paragraph) => Some(paragraph),
                _ => None,
            })
            .find_map(|paragraph| {
                paragraph
                    .run_ranges()
                    .find(|(range, _)| paragraph.text[range.clone()].split_whitespace().any(|word| word == text))
                    .and_then(|(_, props)| props.size)
            })
    };
    let parent = sizes("parent").expect("parent font size");
    assert_eq!(sizes("em"), Some(parent * 2.0));
    assert_eq!(sizes("nested"), Some(parent * 3.0));
    assert_eq!(sizes("cascade"), Some(parent * 1.5));
    assert_eq!(sizes("small"), Some(parent * 2.0));
    assert_eq!(sizes("rem"), Some(24.0));
    assert_eq!(sizes("absolute"), Some(10.0));
    assert_eq!(sizes("default"), Some(18.0));
}

/// A run of `&#` is read in linear time: four times as much takes well under the sixteen times
/// as long a quadratic read would (a ratio, so a busy machine does not fail it).
#[test]
fn a_run_of_references_takes_linear_time() {
    let fastest = |n: usize| {
        let text = "&#".repeat(n);
        (0..3)
            .map(|_| {
                let t = Instant::now();
                let _ = import(&text).plain_text(Default::default());
                t.elapsed()
            })
            .min()
            .unwrap_or_default()
    };
    let (small, large) = (fastest(125_000), fastest(500_000));
    assert!(large < small * 8 + Duration::from_millis(50), "{small:?} for 125,000, {large:?} for 500,000");
}

proptest::proptest! {
    #[test]
    fn fuzz_html(s in "(<(/)?(p|b|i|ul|ol|li|table|tr|td|th|pre|blockquote|a href=x|img src=data:,|br|h2|span style='color:red')>|[a-z &;#<>\"'=]){0,120}") {
        let d = import(&s);
        let _ = craft_html::doc::export(&d);
    }
}

#[test]
fn paragraph_direction_is_written_as_css() {
    use craft_wordmodel::{Document, Path, StoryRef, props::ParagraphTextDirection::*};
    let mut doc = Document::from_text("up\ndown\nleft");
    for (i, dir) in [BtLrV, TbRl, TbLrV].into_iter().enumerate() {
        doc.para_mut(StoryRef::Body, &Path::top(i)).unwrap().props.text_direction = Some(dir);
    }
    let html = craft_html::doc::export_fragment(&doc);
    for mode in ["sideways-lr", "sideways-rl", "vertical-lr"] {
        assert!(html.contains(&format!("writing-mode:{mode}")), "{html}");
    }
}

#[test]
fn single_paragraph_cell_keeps_its_direction_override() {
    use craft_flow::{Cell, FTable, Flow, Para};
    use craft_wordmodel::props::{ParaProps, ParagraphTextDirection, TextDirection};
    let props = ParaProps { text_direction: Some(ParagraphTextDirection::LrTb), ..Default::default() };
    let para = Para { extra: Some(Box::new(props)), ..Default::default() };
    let cell = Cell { direction: TextDirection::Up, blocks: vec![FBlock::Para(para)], ..Default::default() };
    let table = FTable { rows: vec![vec![cell]], ..Default::default() };
    let html = craft_html::doc::export_flow(&Flow { blocks: vec![FBlock::Table(table)], ..Default::default() }, "en");
    assert!(html.contains("writing-mode:sideways-lr"), "{html}");
    assert!(html.contains(r#"<p style="writing-mode:horizontal-tb">"#), "{html}");
}

#[test]
fn nested_table_resets_vertical_writing_mode() {
    use craft_flow::{Cell, FTable, Flow};
    use craft_wordmodel::props::TextDirection;
    let table = |cell| FBlock::Table(FTable { rows: vec![vec![cell]], ..Default::default() });
    let outer = Cell { direction: TextDirection::Up, blocks: vec![table(Cell::default())], ..Default::default() };
    let html = craft_html::doc::export_flow(&Flow { blocks: vec![table(outer)], ..Default::default() }, "en");
    let (_, nested) = html.split_once("writing-mode:sideways-lr").unwrap();
    assert!(nested.split_once("<td").unwrap().0.contains("writing-mode:horizontal-tb"), "{html}");
}
