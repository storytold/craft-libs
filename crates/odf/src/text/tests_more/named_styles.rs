//! Custom paragraph styles (ODF 1.3 §16.2 common `style:style` of family paragraph): kept as
//! document styles with their name, parent and own formatting, the paragraphs in them keeping
//! the style rather than its formatting as direct formatting; written back as common styles.

use crate::text::tests::{NS_T, package};
use crate::text::{export, import};
use craft_wordmodel::props::{LineSpacing, TextColor};
use craft_wordmodel::{Document, Rgb};

fn open() -> Document {
    let styles = format!(
        r##"<office:document-styles {NS_T}><office:styles><style:style style:name="Standard" style:family="paragraph"/><style:style style:name="Text_20_body" style:display-name="Text body" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:margin-top="0cm" fo:margin-bottom="0.247cm" fo:line-height="115%"/></style:style><style:style style:name="My_20_Custom" style:display-name="My Custom" style:family="paragraph" style:parent-style-name="Text_20_body"><style:paragraph-properties fo:margin-left="1cm"/><style:text-properties fo:color="#0000aa" fo:font-weight="bold"/></style:style></office:styles></office:document-styles>"##
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="My_20_Custom"><style:paragraph-properties fo:text-align="center"/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="Text_20_body">Body</text:p><text:p text:style-name="My_20_Custom">Custom</text:p><text:p text:style-name="P1">Centred custom</text:p><text:p>Plain</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, Some(&styles))).unwrap()
}

fn styles_of(d: &Document) -> Vec<Option<String>> {
    d.body.iter().filter_map(|b| b.as_para()).map(|p| p.props.style.clone()).collect()
}

/// "a link", a link with `props`.
fn linked(props: craft_wordmodel::CharProps) -> Document {
    let mut d = Document::from_text("a link");
    let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!("a paragraph") };
    p.runs[0].props = craft_wordmodel::CharProps { link: Some("https://example.com/".into()), ..props };
    d
}

/// The `text:style-name` of the link in `xml`.
fn link_style(xml: &str) -> Option<&str> {
    let tag = xml.split("<text:a ").nth(1).expect("a link").split('>').next()?;
    tag.split("text:style-name=\"").nth(1)?.split('"').next()
}

/// LibreOffice shows a link that names no style underlined and blue.
#[test]
fn a_link_that_looks_like_text_stays_so() {
    use craft_wordmodel::props::{Rgb, TextColor, Underline};
    let red = Some(TextColor::Rgb(Rgb(200, 0, 0)));
    let single = Some(Underline::Single);
    for (props, own_look) in [
        (craft_wordmodel::CharProps { style: Some("Hyperlink".into()), ..Default::default() }, true),
        (craft_wordmodel::CharProps { color: red, underline: single, ..Default::default() }, true),
        (craft_wordmodel::CharProps::default(), false),
        (craft_wordmodel::CharProps { color: red, ..Default::default() }, false),
        (craft_wordmodel::CharProps { underline: single, ..Default::default() }, false),
    ] {
        let d = linked(props.clone());
        let look = |d: &Document| {
            let p = d.body[0].as_para().unwrap();
            let c = d.styles.resolve_char(p.props.style.as_deref(), &p.runs[0].props);
            (c.link.is_some(), c.color, c.underline)
        };
        let saved = crate::text::tests::export_model(&d).unwrap();
        let xml = crate::text::tests::content_of(&saved);
        match link_style(&xml) {
            // LibreOffice's own look, under the underline and colour of this link.
            None => assert!(own_look, "{props:?} {xml}"),
            Some(name) => {
                assert!(!own_look, "{props:?} {xml}");
                let defined = format!(r#"<style:style style:name="{name}""#);
                assert_eq!(crate::text::tests::styles_of(&saved).matches(&defined).count(), 1, "{props:?}");
            }
        }
        let back = import(&saved).unwrap();
        assert_eq!(look(&back), look(&d), "{props:?}");
        // Written again: the style is there once.
        let again = crate::text::tests::export_model(&back).unwrap();
        assert_eq!(link_style(&crate::text::tests::content_of(&again)), link_style(&xml), "{props:?}");
        assert!(crate::text::tests::styles_of(&again).matches("style:name=\"Plain_20_Link\"").count() <= 1);
    }
}

/// A file's own style by the name of the one plain links are in keeps its look, and gives it to no
/// link.
#[test]
fn a_plain_link_does_not_take_the_look_of_a_style_of_the_files() {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Plain_20_Link" style:display-name="Plain Link" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p>One <text:span text:style-name="Plain_20_Link">bold</text:span></text:p><text:p>Two</text:p></office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&content, Some(&styles))).unwrap();
    d.body[1] = linked(Default::default()).body[0].clone();
    let saved = export(&d).unwrap();
    let (content, styles) = (crate::text::tests::content_of(&saved), crate::text::tests::styles_of(&saved));
    let look = |name: &str| styles.split(&format!(r#"style:name="{name}""#)).nth(1).and_then(|s| s.split("<style:style").next()).map(String::from);
    let link = look(link_style(&content).unwrap()).expect("the link's style");
    assert!(!link.contains("font-weight"), "{styles}");
    assert!(look("Plain_20_Link").unwrap().contains("font-weight"), "{styles}");
}

#[test]
fn paragraphs_keep_their_custom_style() {
    let d = open();
    let ids = styles_of(&d);
    let (body, custom) = (ids[0].clone().expect("Text body"), ids[1].clone().expect("My Custom"));
    assert_eq!(ids[2].as_ref(), Some(&custom), "an automatic style keeps its common parent");
    assert_eq!(ids[3], None);
    let st = d.styles.get(&custom).expect("the style");
    assert_eq!(st.name, "My Custom");
    assert_eq!(st.based_on.as_ref(), Some(&body));
    assert_eq!(d.styles.get(&body).map(|s| s.name.as_str()), Some("Text body"));
    // The style's own formatting is in the style, not on the paragraph.
    let p = d.body[1].as_para().unwrap();
    assert!(p.props.indent_left.is_none() && p.props.space_after.is_none(), "{:?}", p.props);
    assert!(p.runs.iter().all(|r| r.props.bold.is_none() && r.props.color.is_none()), "{:?}", p.runs);
    // Resolved, it looks as before: its own and inherited formatting.
    let r = d.styles.resolve_para(&p.props);
    assert!((r.indent_left - 28.35).abs() < 0.01 && (r.space_after - 7.0).abs() < 0.01 && r.line_spacing == LineSpacing::Multiple(1.15), "{r:?}");
    let (_, cp) = d.styles.para_style_props(&custom);
    assert_eq!((cp.bold, cp.color), (Some(true), Some(TextColor::Rgb(Rgb(0, 0, 0xaa)))));
    // The automatic style's own formatting is direct.
    assert_eq!(d.body[2].as_para().unwrap().props.align, Some(craft_wordmodel::Align::Center));
}

#[test]
fn custom_styles_round_trip() {
    let d = open();
    let back = import(&export(&d).unwrap()).unwrap();
    let names = |d: &Document| styles_of(d).into_iter().map(|id| id.and_then(|id| d.styles.get(&id).map(|s| s.name.clone()))).collect::<Vec<_>>();
    assert_eq!(names(&back), names(&d));
    for (a, b) in d.body.iter().zip(back.body.iter()) {
        let (a, b) = (a.as_para().unwrap(), b.as_para().unwrap());
        let (ra, rb) = (d.styles.resolve_para(&a.props), back.styles.resolve_para(&b.props));
        assert!(
            (ra.indent_left - rb.indent_left).abs() < 0.01 && (ra.space_after - rb.space_after).abs() < 0.01 && ra.align == rb.align,
            "{ra:?} {rb:?}"
        );
    }
    let id = styles_of(&back)[1].clone().unwrap();
    let (_, cp) = back.styles.para_style_props(&id);
    assert_eq!((cp.bold, cp.color), (Some(true), Some(TextColor::Rgb(Rgb(0, 0, 0xaa)))));
}

#[test]
fn hostile_style_chains_do_not_panic() {
    // A loop, a missing parent and a very long name.
    let long = "n".repeat(5000);
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="A" style:family="paragraph" style:parent-style-name="B"/><style:style style:name="B" style:family="paragraph" style:parent-style-name="A"/><style:style style:name="C" style:family="paragraph" style:parent-style-name="Missing"/><style:style style:name="{long}" style:family="paragraph"/></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p text:style-name="A">a</text:p><text:p text:style-name="C">c</text:p><text:p text:style-name="{long}">l</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let _ = export(&d).unwrap();
}

#[test]
fn style_names_are_xml_names() {
    use crate::text::writer::odf_name;
    assert_eq!(odf_name("MyCustom"), "MyCustom");
    assert_eq!(odf_name("My Style-2"), "My_x20_Style-2");
    assert_eq!(odf_name("1st"), "_x31_st");
    assert_eq!(odf_name(""), "Custom");
}

#[test]
fn no_style_is_written_twice() {
    // A custom style named like one the writer writes itself (Footnote) made two styles of one
    // name, and LibreOffice dropped the note text's indent.
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Footnote" style:family="paragraph"><style:paragraph-properties fo:margin-left="0.6cm" fo:text-indent="-0.6cm"/></style:style><style:style style:name="Standard_20_x" style:display-name="Standard" style:family="paragraph"/></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p>x<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p text:style-name="Footnote">n</text:p></text:note-body></text:note></text:p><text:p text:style-name="Standard_20_x">y</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let xml = crate::text::tests::styles_of(&export(&d).unwrap());
    for name in ["Footnote", "Standard", "Endnote"] {
        let paragraph_styles = xml
            .split("<style:style ")
            .filter(|s| s.starts_with(&format!(r#"style:name="{name}""#)) && s.contains(r#"style:family="paragraph""#))
            .count();
        assert_eq!(paragraph_styles, 1, "{name}");
    }
}

#[test]
fn many_paragraphs_in_custom_styles_build_each_style_once() {
    // Each paragraph checked its style chain by building every custom style in it.
    let tabs: String = (0..60).map(|i| format!(r#"<style:tab-stop style:position="{i}pt"/>"#)).collect();
    let chain: String = (0..15)
        .map(|i| {
            let parent = if i == 0 { "Standard".to_string() } else { format!("S{}", i - 1) };
            format!(r#"<style:style style:name="S{i}" style:family="paragraph" style:parent-style-name="{parent}"><style:paragraph-properties><style:tab-stops>{tabs}</style:tab-stops></style:paragraph-properties></style:style>"#)
        })
        .collect();
    let styles = format!(r#"<office:document-styles {NS_T}><office:styles>{chain}</office:styles></office:document-styles>"#);
    let built = |paragraphs: usize| {
        let body = r#"<text:p text:style-name="S14">x</text:p>"#.repeat(paragraphs);
        let content =
            format!(r#"<office:document-content {NS_T}><office:body><office:text>{body}</office:text></office:body></office:document-content>"#);
        crate::text::styles::BUILT.with(|n| n.set(0));
        let d = import(&package(&content, Some(&styles))).unwrap();
        assert_eq!(d.body.len(), paragraphs);
        crate::text::styles::BUILT.with(|n| n.get())
    };
    let one = built(1);
    assert!(one >= 15, "the chain's 15 styles are built: {one}");
    assert_eq!(built(20_000), one, "styles built for 20,000 paragraphs and for one");
}

#[test]
fn a_style_based_on_libreoffices_heading_keeps_it() {
    // LibreOffice's headings and index headings are based on its "Heading" style, which gives
    // their font and spacing; saving keeps it, and keeps them based on it.
    let styles = format!(
        r#"<office:document-styles {}><office:styles><style:style style:name="Heading" style:family="paragraph"><style:paragraph-properties fo:margin-top="0.17in"/><style:text-properties fo:font-size="14pt"/></style:style><style:style style:name="Plaque" style:family="paragraph" style:parent-style-name="Heading"><style:text-properties fo:font-weight="bold"/></style:style></office:styles></office:document-styles>"#,
        crate::text::tests::NS_T
    );
    let content = format!(
        r#"<office:document-content {}><office:body><office:text><text:p text:style-name="Plaque">On the wall</text:p></office:text></office:body></office:document-content>"#,
        crate::text::tests::NS_T
    );
    let d = import(&crate::text::tests::package(&content, Some(&styles))).unwrap();
    let s = crate::text::tests::styles_of(&crate::text::tests::export_model(&d).unwrap());
    assert!(
        s.contains(r#"style:name="Heading""#)
            && s.contains(r#"style:name="Plaque" style:display-name="Plaque" style:family="paragraph" style:parent-style-name="Heading""#),
        "{s}"
    );
}

#[test]
fn what_a_style_turns_off_stays_off() {
    // LibreOffice's agenda: "AgendaDate" is based on the bold "AgendaTitles" and turns bold off.
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Titles" style:family="paragraph"><style:text-properties fo:font-weight="bold" fo:font-style="italic" style:text-underline-style="solid"/></style:style><style:style style:name="Date" style:family="paragraph" style:parent-style-name="Titles"><style:text-properties fo:font-weight="normal" fo:font-style="normal" style:text-underline-style="none"/></style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p text:style-name="Titles">T</text:p><text:p text:style-name="Date">D</text:p></office:text></office:body></office:document-content>"#
    );
    let saved = export(&import(&package(&content, Some(&styles))).unwrap()).unwrap();
    let s = crate::text::tests::entry(&saved, "styles.xml");
    let date = s.split(r#"style:name="Date""#).nth(1).and_then(|r| r.split("</style:style>").next()).unwrap_or("missing");
    for want in [r#"fo:font-weight="normal""#, r#"fo:font-style="normal""#, r#"style:text-underline-style="none""#] {
        assert!(date.contains(want), "{want} in {date}");
    }
}
