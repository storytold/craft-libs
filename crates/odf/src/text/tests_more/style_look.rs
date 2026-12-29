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
fn text_looks_as_the_default_paragraph_style_says() {
    // LibreOffice's Default Paragraph Style (Standard) changed to bold and centered, a style
    // based on it, one that isn't, and a paragraph with text that isn't bold.
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Standard" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/><style:text-properties fo:font-weight="bold" fo:letter-spacing="2pt"/></style:style><style:style style:name="Based" style:family="paragraph" style:parent-style-name="Standard"/><style:style style:name="Apart" style:family="paragraph"/></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="normal"/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="Standard">plain</text:p><text:p text:style-name="Based">based</text:p><text:p text:style-name="Apart">apart</text:p><text:p text:style-name="Standard"><text:span text:style-name="T1">light</text:span></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let shown = |i: usize| {
        let p = d.body[i].as_para().unwrap();
        let c = d.styles.resolve_char(p.props.style.as_deref(), &p.runs[0].props);
        (c.bold, c.spacing > 0.0, d.styles.resolve_para(&p.props).align)
    };
    use craft_wordmodel::Align::{Center, Left};
    assert_eq!(shown(0), (true, true, Center));
    assert_eq!(shown(1), (true, true, Center), "a style takes it from the one it is based on");
    assert_eq!(shown(2), (false, false, Left), "and one based on nothing doesn't");
    assert_eq!(shown(3), (false, true, Center));
    // It is the style's look, not formatting of the text.
    assert!(d.body[0].as_para().unwrap().runs.iter().all(|r| r.props.bold.is_none()));
}

/// A document whose Standard is bold, centered, spaced and stretched, with `styles` next to it and
/// `auto` in the content.
fn over_a_look_of_standard(styles: &str, auto: &str, body: &str) -> craft_wordmodel::Document {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Standard" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/><style:text-properties fo:font-weight="bold" fo:letter-spacing="2pt" style:text-scale="150%" style:text-outline="true"/></style:style>{styles}</office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
    );
    import(&package(&content, Some(&styles))).unwrap()
}

/// How paragraph `i`'s text shows.
fn shown(d: &craft_wordmodel::Document, i: usize) -> craft_wordmodel::resolve::ResolvedChar {
    let p = d.body[i].as_para().unwrap();
    d.styles.resolve_char(p.props.style.as_deref(), &p.runs.last().unwrap().props)
}

#[test]
fn usual_values_undo_the_default_paragraph_styles() {
    const USUAL: &str = r#"<style:text-properties fo:letter-spacing="normal" style:text-scale="100%" style:text-outline="false"/>"#;
    let mut d = over_a_look_of_standard(
        &format!(r#"<style:style style:name="Child" style:family="paragraph" style:parent-style-name="Standard">{USUAL}</style:style>"#),
        &format!(r#"<style:style style:name="T1" style:family="text">{USUAL}</style:style>"#),
        r#"<text:p text:style-name="Child">child</text:p><text:p text:style-name="Standard"><text:span text:style-name="T1">span</text:span></text:p>"#,
    );
    let usual = |d: &craft_wordmodel::Document| {
        for i in 0..2 {
            let c = shown(d, i);
            assert_eq!((c.bold, c.spacing, c.scale, c.outline), (true, 0.0, 100.0, false), "{i}");
        }
    };
    usual(&d);
    for i in 0..2 {
        d.insert_text(&craft_wordmodel::Pos::body(i, 0), "x", &Default::default()).unwrap();
    }
    usual(&import(&export(&d).unwrap()).unwrap());
}

#[test]
fn a_style_based_on_nothing_stays_so_when_edited() {
    let mut d = over_a_look_of_standard(
        r#"<style:style style:name="Apart" style:family="paragraph"/><style:style style:name="Title" style:family="paragraph"/>"#,
        "",
        r#"<text:p text:style-name="Apart">apart</text:p><text:p text:style-name="Title">title</text:p>"#,
    );
    for id in ["Apart", "Title"] {
        std::sync::Arc::make_mut(&mut d.styles).get_mut(id).unwrap().chr.italic = Some(true);
    }
    let back = import(&export(&d).unwrap()).unwrap();
    for i in 0..2 {
        assert_eq!((shown(&back, i).bold, shown(&back, i).italic), (false, true), "{i}");
    }
}

#[test]
fn a_paragraph_whose_own_style_is_based_on_nothing_does_not_look_as_standard() {
    let d =
        over_a_look_of_standard("", r#"<style:style style:name="P1" style:family="paragraph"/>"#, r#"<text:p text:style-name="P1">apart</text:p>"#);
    let c = shown(&d, 0);
    assert_eq!((c.bold, c.spacing, c.scale, c.outline), (false, 0.0, 100.0, false));
    assert_eq!(d.styles.resolve_para(&d.body[0].as_para().unwrap().props).align, craft_wordmodel::Align::Left);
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
