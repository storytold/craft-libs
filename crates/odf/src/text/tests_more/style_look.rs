//! The look of the styles WordCraft maps ODT's to (Heading 1–6, Title, Quotations, Preformatted
//! Text): read from the file's own definitions on open, written from the document's on save, so
//! headings look in each program as they did in the other.

use crate::text::tests::{NS_T, package};
use crate::text::{export, import};
use craft_wordmodel::props::{CharProps, ParaProps, TextColor};
use craft_wordmodel::{Document, Paragraph, Rgb, para_block};

fn libreoffice_styles(heading1: &str) -> String {
    format!(
        r#"<office:document-styles {NS_T}><office:styles><style:default-style style:family="paragraph"><style:text-properties fo:font-size="12pt"/></style:default-style><style:style style:name="Standard" style:family="paragraph"/><style:style style:name="Heading" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:margin-top="12pt" fo:margin-bottom="6pt" fo:keep-with-next="always"/><style:text-properties style:font-name="Liberation Sans" fo:font-family="'Liberation Sans'" fo:font-size="14pt"/></style:style><style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph" style:parent-style-name="Heading" style:default-outline-level="1">{heading1}</style:style><style:style style:name="Quotations" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:margin-left="1cm" fo:margin-right="1cm"/></style:style></office:styles></office:document-styles>"#
    )
}

fn open(styles: &str) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:h text:style-name="Heading_20_1" text:outline-level="1">Title</text:h><text:p text:style-name="Quotations">Quote</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, Some(styles))).unwrap()
}

fn style_look(d: &Document, id: &str) -> (ParaProps, CharProps) {
    d.styles.para_style_props(id)
}

#[test]
fn a_heading_looks_as_the_file_defines_it() {
    let d = open(&libreoffice_styles(r#"<style:text-properties fo:font-size="18pt" fo:font-weight="bold"/>"#));
    assert_eq!(d.body[0].as_para().unwrap().props.style.as_deref(), Some("Heading1"));
    let (pp, cp) = style_look(&d, "Heading1");
    assert_eq!(cp.font.as_deref(), Some("Liberation Sans"));
    assert_eq!((cp.size, cp.bold), (Some(18.0), Some(true)));
    // Not WordCraft's blue: the file's heading has no colour of its own.
    assert!(!matches!(cp.color, Some(TextColor::Rgb(c)) if c != Rgb(0, 0, 0)), "{:?}", cp.color);
    assert_eq!((pp.space_before, pp.space_after, pp.keep_next), (Some(12.0), Some(6.0), Some(true)));
    // The body text isn't touched: direct formatting stays empty.
    let h = d.body[0].as_para().unwrap();
    assert!(h.runs.iter().all(|r| r.props.size.is_none() && r.props.bold.is_none() && r.props.font.is_none()), "{:?}", h.runs);
    let (qp, _) = style_look(&d, "Quote");
    assert!(qp.indent_left.is_some_and(|l| (l - 28.35).abs() < 0.01));
}

#[test]
fn a_size_in_percent_is_of_the_parent_size() {
    let d = open(&libreoffice_styles(r#"<style:text-properties fo:font-size="130%"/>"#));
    let (_, cp) = style_look(&d, "Heading1");
    assert!(cp.size.is_some_and(|s| (s - 18.2).abs() < 0.01), "{:?}", cp.size);
}

#[test]
fn relative_size_uses_a_common_parent_in_the_same_family() {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles>
        <style:default-style style:family="paragraph"><style:text-properties fo:font-size="14pt"/></style:default-style>
        <style:style style:name="Standard" style:family="paragraph"><style:text-properties fo:font-size="20pt"/></style:style>
        <style:style style:name="Parent" style:family="paragraph"/>
        <style:style style:name="Relative" style:family="paragraph" style:parent-style-name="Parent">
          <style:text-properties style:font-size-rel="-3pt"/>
        </style:style>
        <style:style style:name="OtherFamily" style:family="text"><style:text-properties fo:font-size="24pt"/></style:style>
        <style:style style:name="WrongFamily" style:family="paragraph" style:parent-style-name="OtherFamily">
          <style:text-properties style:font-size-rel="6pt"/>
        </style:style>
        </office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles>
        <style:style style:name="Auto" style:family="paragraph" style:parent-style-name="Relative">
          <style:text-properties style:font-size-rel="6pt"/>
        </style:style>
        </office:automatic-styles><office:body><office:text>
          <text:p text:style-name="Relative">Uses the default under its parent</text:p>
          <text:p text:style-name="Auto">Automatic style inherits without adjusting</text:p>
          <text:p text:style-name="WrongFamily">Mismatched parent</text:p>
        </office:text></office:body></office:document-content>"#
    );
    let doc = import(&package(&content, Some(&styles))).unwrap();
    assert_eq!(doc.styles.get("Relative").unwrap().chr.size, Some(11.0));
    assert_eq!(doc.styles.get("WrongFamily").unwrap().chr.size, None);
    for block in &doc.body[..2] {
        let para = block.as_para().unwrap();
        let run = &para.runs.first().unwrap().props;
        assert_eq!(doc.styles.resolve_char(para.props.style.as_deref(), run).size, 11.0);
    }
}

#[test]
fn heading_styles_round_trip() {
    // A new document's headings (WordCraft's look) keep it through an ODT save.
    let mut d = Document::new();
    let mut p = Paragraph::new();
    p.text = "Head".into();
    p.runs = vec![craft_wordmodel::para::Run { len: 4, props: Default::default() }];
    p.props.style = Some("Heading2".into());
    d.body = vec![para_block(p)];
    let back = import(&export(&d).unwrap()).unwrap();
    for id in ["Heading1", "Heading2", "Heading3", "Title", "Quote"] {
        let (pa, ca) = style_look(&d, id);
        let (pb, cb) = style_look(&back, id);
        assert_eq!((ca.font, ca.size, ca.bold, ca.italic, ca.color), (cb.font, cb.size, cb.bold, cb.italic, cb.color), "{id}");
        assert_eq!((pa.space_before, pa.space_after, pa.keep_next), (pb.space_before, pb.space_after, pb.keep_next), "{id}");
    }
}

/// A document whose Normal has a font, colour, weight and alignment of its own: a plain
/// paragraph with an automatic-colour run, one in a style based on Normal, one in a style that
/// isn't.
fn with_normal_look() -> Document {
    use craft_wordmodel::styles::{Style, StyleKind};
    let mut d = Document::new();
    let sheet = std::sync::Arc::make_mut(&mut d.styles);
    sheet.default_chr.font = Some("Liberation Serif".into());
    let normal = sheet.get_mut("Normal").unwrap();
    normal.chr = CharProps {
        font: Some("Liberation Mono".into()),
        color: Some(TextColor::Rgb(Rgb(200, 0, 0))),
        bold: Some(true),
        spacing: Some(2.0),
        ..Default::default()
    };
    normal.para.align = Some(craft_wordmodel::Align::Right);
    for (id, based_on) in [("Based", Some("Normal".to_string())), ("Apart", None)] {
        sheet.styles.push(Style { id: id.into(), name: id.into(), kind: StyleKind::Paragraph, based_on, ..Default::default() });
    }
    let para = |text: &str, style: Option<&str>, color| {
        let mut p = Paragraph::new();
        p.text = text.into();
        p.runs = vec![craft_wordmodel::para::Run { len: text.len(), props: CharProps { color, ..Default::default() } }];
        p.props.style = style.map(Into::into);
        para_block(p)
    };
    d.body = vec![
        para("plain", None, None),
        para("auto", None, Some(TextColor::Auto)),
        para("based", Some("Based"), None),
        para("apart", Some("Apart"), None),
    ];
    d
}

/// The definition of the common paragraph style `name` in `styles`.
fn definition<'a>(styles: &'a str, name: &str) -> &'a str {
    let at = styles.find(&format!("<style:style style:name=\"{name}\"")).unwrap_or_else(|| panic!("{name} in {styles}"));
    let rest = &styles[at..];
    &rest[..rest.find("</style:style>").unwrap()]
}

#[test]
fn text_takes_the_tab_stops_of_the_normal_style() {
    use craft_wordmodel::props::{TabAlign, TabStop};
    let stop = |pos, align| TabStop { pos, align, leader: Default::default() };
    // One of the document's defaults and one of Normal's.
    let mut d = with_normal_look();
    let sheet = std::sync::Arc::make_mut(&mut d.styles);
    sheet.default_para.tabs = Some(vec![stop(85.0, TabAlign::Left)]);
    sheet.get_mut("Normal").unwrap().para.tabs = Some(vec![stop(400.0, TabAlign::Right)]);
    let bytes = export(&d).unwrap();
    let styles = crate::text::tests::styles_of(&bytes);
    assert_eq!(definition(&styles, "Standard").matches("<style:tab-stop ").count(), 2);

    let back = import(&bytes).unwrap();
    let plain = back.styles.resolve_para(&back.body[0].as_para().unwrap().props);
    assert_eq!(plain.tabs, [stop(85.0, TabAlign::Left), stop(400.0, TabAlign::Right)]);
}

#[test]
fn text_takes_the_alignment_of_the_document_defaults() {
    use craft_wordmodel::Align;
    let mut d = with_normal_look();
    let sheet = std::sync::Arc::make_mut(&mut d.styles);
    sheet.default_para.align = Some(Align::Justify);
    let aligns = |d: &Document| d.body.iter().map(|b| d.styles.resolve_para(&b.as_para().unwrap().props).align).collect::<Vec<_>>();
    // Normal's own wins; a style that isn't based on Normal has the default.
    let (right, justify) = (Align::Right, Align::Justify);
    assert_eq!(aligns(&d), [right, right, right, justify]);
    assert_eq!(aligns(&import(&export(&d).unwrap()).unwrap())[3], justify);
    std::sync::Arc::make_mut(&mut d.styles).get_mut("Normal").unwrap().para.align = None;
    assert_eq!(aligns(&import(&export(&d).unwrap()).unwrap()), [justify; 4]);
}

#[test]
fn text_takes_the_look_of_the_normal_style() {
    let bytes = export(&with_normal_look()).unwrap();
    let styles = crate::text::tests::styles_of(&bytes);
    let standard = definition(&styles, "Standard");
    for look in ["Liberation Mono", "fo:color=\"#c80000\"", "fo:font-weight=\"bold\"", "fo:letter-spacing=", "fo:text-align=\"end\""] {
        assert!(standard.contains(look), "{look} in {standard}");
    }
    // The styles based on Normal take it from Standard, the others don't.
    assert!(definition(&styles, "Based").contains("style:parent-style-name=\"Standard\""));
    assert!(!definition(&styles, "Apart").contains("style:parent-style-name"));
    // Nor does preformatted text, which the document has no style for.
    assert!(!definition(&styles, "Preformatted_20_Text").contains("style:parent-style-name"));
    // Automatic text isn't Normal's colour.
    assert!(crate::text::tests::content_of(&bytes).contains("style:use-window-font-color=\"true\""));

    let back = import(&bytes).unwrap();
    let shown_in = |back: &Document, i: usize| {
        let p = back.body[i].as_para().unwrap();
        let c = back.styles.resolve_char(p.props.style.as_deref(), &p.runs[0].props);
        (c.font.to_string(), c.color)
    };
    let shown = |i| shown_in(&back, i);
    let red = TextColor::Rgb(Rgb(200, 0, 0));
    assert_eq!(shown(0), ("Liberation Mono".to_string(), red));
    assert_eq!(shown(1).1, TextColor::Auto);
    assert_eq!(shown(2), ("Liberation Mono".to_string(), red));
    assert_eq!(shown(3), ("Liberation Serif".to_string(), TextColor::Auto));
    // And again, now that the colour is the document's default.
    let again = import(&export(&back).unwrap()).unwrap();
    assert_eq!((0..4).map(|i| shown_in(&again, i).1).collect::<Vec<_>>(), [red, TextColor::Auto, red, TextColor::Auto]);
}
