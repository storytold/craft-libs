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

/// A font named with a comma, a quote or a backslash keeps its whole name through a save: the
/// family is written quoted (XSL `font-family`, CSS 2 §15.3) and read as the one family it quotes.
#[test]
fn a_font_name_with_a_comma_or_a_quote_survives_a_save() {
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>"#
    );
    for name in ["ACME, Sans", "O'Neil Sans", r"Back\slash Sans", r#"Say "Hi" Sans"#] {
        let mut d = import(&package(&content, None)).unwrap();
        let named = Some(name.to_string());
        let props = CharProps { font: named.clone(), font_ea: named.clone(), font_cs: named, ..Default::default() };
        d.insert_text(&craft_wordmodel::Pos::body(0, 0), "Named ", &props).unwrap();
        let back = import(&export(&d).unwrap()).unwrap();
        let runs = &back.body[0].as_para().unwrap().runs;
        let run = runs.iter().find(|r| r.props.font.is_some()).map(|r| r.props.clone()).unwrap_or_default();
        assert_eq!((run.font.as_deref(), run.font_ea.as_deref(), run.font_cs.as_deref()), (Some(name), Some(name), Some(name)), "{runs:?}");
    }
}

/// A font family list's first family: a quoted one is one name, commas and all, and a quote left
/// open reads as unquoted.
#[test]
fn a_font_family_list_gives_its_first_family() {
    for (list, family, rest) in [
        ("Arial, serif", "Arial", " serif"),
        ("Arial", "Arial", ""),
        (" 'ACME, Sans' , serif", "ACME, Sans", " serif"),
        (r#""O'Neil Sans""#, "O'Neil Sans", ""),
        (r"'It\'s \\ Sans'", r"It's \ Sans", ""),
        ("'Open, sans", "Open", " sans"),
    ] {
        assert_eq!(crate::text::styles::first_family(list), (family.to_string(), rest), "{list}");
    }
}
