//! Transparent text: LibreOffice's `loext:opacity` on `style:text-properties` is the model's solid text fill.

use crate::text::import;
use crate::text::tests::{NS_T, export_model, package};
use craft_wordmodel::Document;
use craft_wordmodel::props::{CharProps, Rgb, TextColor};
use craft_wordmodel::wordart::{TextEffects, TextFill};

const LOEXT: &str = r#"xmlns:loext="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0""#;
const RED: Rgb = Rgb(255, 0, 0);
const BLUE: Rgb = Rgb(0, 0, 255);

/// A document with `named` common styles and `auto` automatic ones around the paragraphs `body`.
fn open(named: &str, auto: &str, body: &str) -> Document {
    let styles = format!("<office:document-styles {NS_T} {LOEXT}><office:styles>{named}</office:styles></office:document-styles>");
    let content = format!(
        "<office:document-content {NS_T} {LOEXT}><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"
    );
    import(&package(&content, Some(&styles))).unwrap()
}

fn style(name: &str, family: &str, parent: &str, props: &str) -> String {
    let parent = if parent.is_empty() { String::new() } else { format!(r#" style:parent-style-name="{parent}""#) };
    format!(r#"<style:style style:name="{name}" style:family="{family}"{parent}><style:text-properties {props}/></style:style>"#)
}

/// Each run's text with the colour and transparency it is drawn in.
fn drawn(d: &Document) -> Vec<(String, Rgb, f32)> {
    let mut out = Vec::new();
    for p in d.body.iter().filter_map(|b| b.as_para()) {
        for (at, props) in p.run_ranges() {
            let c = d.styles.resolve_char(p.props.style.as_deref(), props);
            let (color, transparency) = match (c.text_effects.and_then(|fx| fx.fill), c.color) {
                (Some(TextFill::Solid { color, transparency }), _) => (color, transparency),
                (_, TextColor::Rgb(color)) => (color, 0.0),
                (_, TextColor::Auto) => (Rgb::BLACK, 0.0),
            };
            out.push((p.text[at].to_string(), color, transparency));
        }
    }
    out
}

#[test]
fn transparent_text_reads_and_saves_through_styles_and_spans() {
    let named = [
        style("Faint", "paragraph", "", r##"fo:color="#ff0000" loext:opacity="25%""##),
        style("Solid", "paragraph", "Faint", r##"fo:color="#ff0000" loext:opacity="100%""##),
        style("Glass", "text", "", r##"fo:color="#0000ff" loext:opacity="40%""##),
    ]
    .concat();
    let auto = [
        style("P1", "paragraph", "", r##"fo:color="#ff0000""##),
        style("Opaque", "text", "", r##"fo:color="#ff0000" loext:opacity="100%""##),
        style("Blue", "text", "", r##"fo:color="#0000ff""##),
        style("Half", "text", "", r#"loext:opacity="50%""#),
        style("Clear", "text", "Glass", r##"fo:color="#0000ff" loext:opacity="100%""##),
    ]
    .concat();
    let body = r#"<text:p text:style-name="Faint">styled<text:span text:style-name="Opaque">opaque</text:span><text:span text:style-name="Blue">recoloured</text:span></text:p><text:p text:style-name="Solid">child</text:p><text:p text:style-name="P1">red<text:span text:style-name="Half">half</text:span></text:p><text:p><text:span text:style-name="Glass">glass</text:span><text:span text:style-name="Clear">clear</text:span></text:p>"#;
    let d = open(&named, &auto, body);
    let expected = [
        ("styled", RED, 75.0),
        ("opaque", RED, 0.0),
        ("recoloured", BLUE, 75.0),
        ("child", RED, 0.0),
        ("red", RED, 0.0),
        ("half", RED, 50.0),
        ("glass", BLUE, 60.0),
        ("clear", BLUE, 0.0),
    ]
    .map(|(text, color, transparency)| (text.to_string(), color, transparency));
    assert_eq!(drawn(&d), expected, "as read");
    assert_eq!(drawn(&import(&export_model(&d).unwrap()).unwrap()), expected, "after a save");
    let styled = &d.body[0].as_para().unwrap().runs[0].props;
    assert_eq!(styled.text_effects, None, "the style's fill stays in the style, so a change to the style shows");
}

/// LibreOffice states an opacity with every colour, and 0% with the automatic colour, which it draws opaque. A fill
/// for those would hide the text or, being drawn over the run's colour, a colour the user gives it later.
#[test]
fn opaque_text_gets_no_fill() {
    let named = style("Auto", "paragraph", "", r#"style:use-window-font-color="true" loext:opacity="0%""#);
    let auto = style("T1", "text", "", r##"fo:color="#ff0000" loext:opacity="100%""##);
    let d = open(&named, &auto, r#"<text:p text:style-name="Auto">auto<text:span text:style-name="T1">red</text:span></text:p>"#);
    for p in d.body.iter().filter_map(|b| b.as_para()) {
        for r in &p.runs {
            assert_eq!(d.styles.resolve_char(p.props.style.as_deref(), &r.props).text_effects, None);
        }
    }
    assert_eq!(drawn(&d), [("auto".to_string(), Rgb::BLACK, 0.0), ("red".to_string(), RED, 0.0)]);
}

#[test]
fn the_documents_default_style_makes_its_text_transparent() {
    let named = [
        style("Standard", "paragraph", "", r##"fo:color="#ff0000" loext:opacity="25%""##),
        style("Solid", "paragraph", "Standard", r##"fo:color="#ff0000" loext:opacity="100%""##),
    ]
    .concat();
    let d = open(&named, "", r#"<text:p text:style-name="Standard">default</text:p><text:p text:style-name="Solid">solid</text:p>"#);
    let expected = [("default".to_string(), RED, 75.0), ("solid".to_string(), RED, 0.0)];
    assert_eq!(drawn(&d), expected, "as read");
    assert_eq!(drawn(&import(&export_model(&d).unwrap()).unwrap()), expected, "after a save");
}

/// The fill is what is drawn, whatever the run's colour (a DOCX can give both).
#[test]
fn a_fill_saves_its_own_colour() {
    let mut d = open("", "", "<text:p>filled</text:p>");
    craft_wordmodel::walk::each_para_mut(std::sync::Arc::make_mut(&mut d.body[0]), 0, &mut |p| {
        for r in &mut p.runs {
            let fill = Some(TextFill::Solid { color: BLUE, transparency: 30.0 });
            r.props = CharProps {
                color: Some(TextColor::Rgb(RED)),
                text_effects: Some(Box::new(TextEffects { fill, ..Default::default() })),
                ..Default::default()
            };
        }
    });
    assert_eq!(drawn(&import(&export_model(&d).unwrap()).unwrap()), [("filled".to_string(), BLUE, 30.0)]);
}

fn run(text: &str, color: Rgb, transparency: f32) -> (String, Rgb, f32) {
    (text.to_string(), color, transparency)
}

/// What a character style states shows in any paragraph, and what it leaves out comes from the paragraph.
#[test]
fn character_styles_mix_with_the_opacity_of_their_paragraph() {
    let named = [
        style("Faint", "paragraph", "", r##"fo:color="#ff0000" loext:opacity="25%""##),
        style("Opaque", "text", "", r##"fo:color="#ff0000" loext:opacity="100%""##),
        style("Blue", "text", "", r##"fo:color="#0000ff""##),
        style("Half", "text", "", r#"loext:opacity="50%""#),
    ]
    .concat();
    let spans = r#"<text:span text:style-name="Opaque">opaque</text:span><text:span text:style-name="Blue">blue</text:span><text:span text:style-name="Half">half</text:span>"#;
    let d = open(&named, "", &format!(r#"<text:p text:style-name="Faint">{spans}</text:p><text:p>{spans}</text:p>"#));
    let expected = [
        run("opaque", RED, 0.0),
        run("blue", BLUE, 75.0),
        run("half", RED, 50.0),
        run("opaque", RED, 0.0),
        run("blue", BLUE, 0.0),
        run("half", Rgb::BLACK, 50.0),
    ];
    assert_eq!(drawn(&d), expected, "as read");
    assert_eq!(drawn(&import(&export_model(&d).unwrap()).unwrap()), expected, "after a save");
}

#[test]
fn a_coloured_character_style_stays_opaque_in_an_opaque_paragraph_of_a_transparent_document() {
    let named = [
        style("Standard", "paragraph", "", r##"fo:color="#ff0000" loext:opacity="25%""##),
        style("Solid", "paragraph", "Standard", r##"fo:color="#ff0000" loext:opacity="100%""##),
        style("Blue", "text", "", r##"fo:color="#0000ff""##),
    ]
    .concat();
    let span = r#"<text:span text:style-name="Blue">blue</text:span>"#;
    let d = open(&named, "", &format!(r#"<text:p text:style-name="Solid">{span}</text:p><text:p text:style-name="Standard">{span}</text:p>"#));
    let expected = [run("blue", BLUE, 0.0), run("blue", BLUE, 75.0)];
    assert_eq!(drawn(&d), expected, "as read");
    let blue = d.styles.styles.iter().find(|s| s.name == "Blue").unwrap();
    assert_eq!(blue.chr.text_effects, None, "a style that states no opacity gives none to the text it is used on");
    assert_eq!(drawn(&import(&export_model(&d).unwrap()).unwrap()), expected, "after a save");
}

/// A style with no parent inherits the default style, not Standard.
#[test]
fn a_style_with_no_parent_leaves_the_opacity_of_standard() {
    let named = [
        r##"<style:default-style style:family="paragraph"><style:text-properties fo:color="#ff0000" loext:opacity="100%"/></style:default-style>"##
            .to_string(),
        style("Standard", "paragraph", "", r##"fo:color="#ff0000" loext:opacity="25%""##),
        style("Alone", "paragraph", "", r#"fo:font-weight="bold""#),
        style("Heading_20_1", "paragraph", "", r#"fo:font-weight="bold""#),
    ]
    .concat();
    let auto = style("P1", "paragraph", "", r#"fo:font-weight="bold""#);
    let body = ["Standard", "Alone", "Heading_20_1", "P1"].map(|s| format!(r#"<text:p text:style-name="{s}">{s}</text:p>"#)).concat();
    let d = open(&named, &auto, &body);
    let expected = [run("Standard", RED, 75.0), run("Alone", RED, 0.0), run("Heading_20_1", RED, 0.0), run("P1", RED, 0.0)];
    assert_eq!(drawn(&d), expected, "as read");
    assert_eq!(drawn(&import(&export_model(&d).unwrap()).unwrap()), expected, "after a save");
}

/// An inherited fill is drawn over the colour of the text itself, so the colour saved is the fill's.
#[test]
fn an_inherited_fill_saves_over_the_colour_of_its_text() {
    let named = [
        style("Faint", "paragraph", "", r##"fo:color="#ff0000" loext:opacity="25%""##),
        style("Child", "paragraph", "Faint", r#"fo:font-weight="bold""#),
        style("Blue", "text", "", r##"fo:color="#0000ff""##),
        style("Glass", "text", "", r##"fo:color="#ff0000" loext:opacity="40%""##),
        style("Strong", "text", "Glass", r#"fo:font-weight="bold""#),
    ]
    .concat();
    let body = r#"<text:p text:style-name="Faint">styled</text:p><text:p>default</text:p><text:p text:style-name="Child">child</text:p><text:p>plain<text:span text:style-name="Blue">named</text:span><text:span text:style-name="Strong">strong</text:span></text:p>"#;
    let mut d = open(&named, "", body);
    let fill = Some(TextFill::Solid { color: RED, transparency: 50.0 });
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    styles.default_chr.text_effects = Some(Box::new(TextEffects { fill, ..Default::default() }));
    for s in styles.styles.iter_mut().filter(|s| ["Child", "Strong"].contains(&s.name.as_str())) {
        s.chr.color = Some(TextColor::Rgb(BLUE));
    }
    for b in &mut d.body[..2] {
        craft_wordmodel::walk::each_para_mut(std::sync::Arc::make_mut(b), 0, &mut |p| {
            p.runs.iter_mut().for_each(|r| r.props.color = Some(TextColor::Rgb(BLUE)));
        });
    }
    let expected = [
        run("styled", RED, 75.0),
        run("default", RED, 50.0),
        run("child", RED, 75.0),
        run("plain", RED, 50.0),
        run("named", RED, 50.0),
        run("strong", RED, 60.0),
    ];
    assert_eq!(drawn(&d), expected, "as drawn");
    assert_eq!(drawn(&import(&export_model(&d).unwrap()).unwrap()), expected, "after a save");
}

/// The flow alone, for a caller that builds its own document from it.
#[test]
fn a_parsed_flow_has_the_colours_of_its_text() {
    let auto = [
        style("Red", "text", "", r##"fo:color="#ff0000" loext:opacity="100%""##),
        style("Half", "text", "", r##"fo:color="#0000ff" loext:opacity="50%""##),
    ]
    .concat();
    let body = r#"<text:p><text:span text:style-name="Red">red</text:span><text:span text:style-name="Half">half<text:page-number text:select-page="current">1</text:page-number><text:ruby><text:ruby-base>base</text:ruby-base><text:ruby-text>top</text:ruby-text></text:ruby><text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>note</text:p></text:note-body></text:note></text:span></text:p>"#;
    let content = format!(
        "<office:document-content {NS_T} {LOEXT}><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"
    );
    let flow = crate::text::parse(&package(&content, None)).unwrap();
    // The field, the ruby text and the note's reference are an object character each.
    let shown: Vec<_> = drawn(&craft_flow::to_doc(&flow))
        .into_iter()
        .flat_map(|(text, color, transparency)| text.chars().map(|c| (c, color, transparency)).collect::<Vec<_>>())
        .collect();
    let expected: Vec<_> = "red".chars().map(|c| (c, RED, 0.0)).chain("half\u{FFFC}\u{FFFC}\u{FFFC}".chars().map(|c| (c, BLUE, 50.0))).collect();
    assert_eq!(shown, expected);
}

/// ODF doesn't say what tracked formatting replaced, so the text as it is stands in for it: with the same fill.
#[test]
fn rejecting_tracked_formatting_keeps_the_colour_of_transparent_text() {
    let auto = style("Half", "text", "", r##"fo:color="#0000ff" loext:opacity="50%""##);
    let changes = r#"<text:tracked-changes><text:changed-region text:id="c1"><text:format-change><office:change-info><dc:creator>A</dc:creator><dc:date>2026-01-01T00:00:00</dc:date></office:change-info></text:format-change></text:changed-region></text:tracked-changes>"#;
    let body = r#"<text:p><text:change-start text:change-id="c1"/><text:span text:style-name="Half">half</text:span><text:change-end text:change-id="c1"/></text:p>"#;
    let d = open("", &auto, &format!("{changes}{body}"));
    let props = &d.body[0].as_para().unwrap().runs[0].props;
    assert!(props.text_effects.is_some());
    assert_eq!(props.fmt_change.as_ref().unwrap().old.text_effects, props.text_effects);
}
