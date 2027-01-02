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
    for name in ["ACME, Sans", "O'Neil Sans", "O'Neil, Sans", r"Back\slash Sans", r#"Say "Hi" Sans"#] {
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

/// A font family list's first family, as LibreOffice reads it: the list ends at a comma outside
/// quotes, where any quote opens and the same quote closes; a family in a pair of the same quotes
/// is the text between them. A quote has no escape, so a backslash is part of the name, and so is
/// a quote that is not that pair. LibreOffice 26.8 read each of these so (`soffice --convert-to
/// fodt`: the font face it writes is named with the first family it read).
#[test]
fn a_font_family_list_gives_its_first_family() {
    for (list, family, rest) in [
        ("Arial, serif", "Arial", " serif"),
        ("Arial", "Arial", ""),
        (" 'ACME, Sans' , serif", "ACME, Sans", " serif"),
        (r#""O'Neil Sans""#, "O'Neil Sans", ""),
        (r#""O'Neil, Sans", serif"#, "O'Neil, Sans", " serif"),
        ("'O'Brien Sans'", "O'Brien Sans", ""),
        (r"'O\'Brien Sans'", r"O\'Brien Sans", ""),
        (r"'Back\slash Sans'", r"Back\slash Sans", ""),
        (r"'Back\\slash Sans'", r"Back\\slash Sans", ""),
        (r"'\41 BC'", r"\41 BC", ""),
        // A quote left open: the list has no comma outside quotes, so it is one family, quote and
        // all.
        ("'Open, sans", "'Open, sans", ""),
        (r#"'A'B"C,D'"#, r#"A'B"C,D"#, ""),
        (r#"'A'", B'"#, r#"A'", B"#, ""),
        (r#"A', B", C"#, r#"A', B", C"#, ""),
        ("O'Neil Sans, serif", "O'Neil Sans, serif", ""),
        // The apostrophe in O'Neil closes the first quote, so the comma in the second family ends
        // the first one.
        ("'O'Neil Sans', 'Other, Font'", "'O'Neil Sans', 'Other", " Font'"),
        (r#""A'", B""#, "A'", r#" B""#),
        ("'O'Brien, Sans'", "'O'Brien", " Sans'"),
    ] {
        assert_eq!(crate::text::styles::first_family(list), (family.to_string(), rest), "{list}");
    }
}

/// A font family is written so LibreOffice reads the same name back (it has no escapes: a name
/// with an apostrophe goes in double quotes), and so is this reader ([`first_family`]).
///
/// [`first_family`]: crate::text::styles::first_family
#[test]
fn a_font_family_is_written_as_libreoffice_reads_it() {
    for (name, written) in [
        ("Arial", "'Arial'"),
        ("ACME, Sans", "'ACME, Sans'"),
        ("O'Brien Sans", "&quot;O&apos;Brien Sans&quot;"),
        ("O'Brien, Sans", "&quot;O&apos;Brien, Sans&quot;"),
        (r#"Say "Hi" Sans"#, "'Say &quot;Hi&quot; Sans'"),
        (r"Back\slash Sans", r"'Back\slash Sans'"),
        // Double quotes would end at the second one, before the comma; apostrophes hold it whole.
        (r#"A'B"C,D"#, "'A&apos;B&quot;C,D'"),
        (r#"A'", B"#, "'A&apos;&quot;, B'"),
        // No quotes hold it whole; unquoted, the apostrophe opens a quote that holds both commas.
        (r#"A', B", C"#, "A&apos;, B&quot;, C"),
    ] {
        let quoted = crate::text::writer::quoted_family(name);
        assert_eq!(quoted, written, "{name}");
        let attr = quoted.replace("&apos;", "'").replace("&quot;", "\"");
        assert_eq!(crate::text::styles::first_family(&attr), (name.to_string(), ""), "{name}");
    }
}

/// Every font name reads back as itself unless it has a comma, an apostrophe and a double quote
/// all three: without a double quote it goes in double quotes, without an apostrophe in
/// apostrophes, without a comma in either. Here every name of up to six of `A`, space, comma and
/// both quotes is written and read back.
#[test]
fn a_font_name_without_a_comma_an_apostrophe_and_a_quote_all_reads_back() {
    let chars = ['A', ' ', ',', '\'', '"'];
    let (mut names, mut longest) = (Vec::new(), vec![String::new()]);
    for _ in 0..6 {
        longest = longest.iter().flat_map(|n| chars.iter().map(move |c| format!("{n}{c}"))).collect();
        names.extend(longest.iter().cloned());
    }
    let mut lost = 0;
    for name in names.iter().filter(|n| n.trim() == n.as_str()) {
        let attr = crate::text::writer::quoted_family(name).replace("&apos;", "'").replace("&quot;", "\"");
        if crate::text::styles::first_family(&attr) != (name.clone(), "") {
            assert!(name.contains(',') && name.contains('\'') && name.contains('"'), "{name:?} written {attr}");
            lost += 1;
        }
    }
    // Some names with all three have no form LibreOffice reads back (below).
    assert!(lost > 0);
}

/// A name with a comma, an apostrophe and a double quote may have no form LibreOffice reads back
/// as it: ODF's font family list has no escape LibreOffice reads, and here each of `'…'`, `"…"`
/// and the bare name has a comma outside quotes (LibreOffice 26.8 read all three as `A, B`, `A`
/// and `A, B', C`). It is written in apostrophes, as LibreOffice writes it, and reads back cut
/// short at that comma, as LibreOffice reads it.
#[test]
fn a_font_name_no_quotes_hold_is_written_as_libreoffice_writes_it() {
    let name = r#"A, B', C", D"#;
    let quoted = crate::text::writer::quoted_family(name);
    assert_eq!(quoted, "'A, B&apos;, C&quot;, D'");
    let attr = quoted.replace("&apos;", "'").replace("&quot;", "\"");
    assert_eq!(crate::text::styles::first_family(&attr), ("A, B".to_string(), r#" C", D'"#));
}

/// A font face named with a comma (`svg:font-family="'ACME, Symbols'"`) keeps its whole name
/// where a style names it only by its face (`style:font-name`): the default font, a run's font in
/// each script and a bullet's font alike.
#[test]
fn a_font_face_named_with_a_comma_keeps_its_whole_name() {
    const SVG: &str = r#"xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0""#;
    let faces = r#"<office:font-face-decls><style:font-face style:name="F" svg:font-family="'ACME, Symbols'"/></office:font-face-decls>"#;
    let styles = format!(
        r#"<office:document-styles {NS_T} {SVG}>{faces}<office:styles><style:default-style style:family="paragraph"><style:text-properties style:font-name="F"/></style:default-style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T} {SVG}>{faces}<office:automatic-styles><style:style style:name="T" style:family="text"><style:text-properties style:font-name="F" style:font-name-asian="F" style:font-name-complex="F"/></style:style><text:list-style style:name="L"><text:list-level-style-bullet text:level="1" text:bullet-char="✓"><style:text-properties style:font-name="F"/></text:list-level-style-bullet></text:list-style></office:automatic-styles><office:body><office:text><text:list text:style-name="L"><text:list-item><text:p><text:span text:style-name="T">x</text:span></text:p></text:list-item></text:list></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let name = Some("ACME, Symbols");
    assert_eq!(d.styles.default_chr.font.as_deref(), name, "the default font");
    let p = d.body[0].as_para().unwrap();
    let run = p.runs.iter().map(|r| &r.props).find(|r| r.font_ea.is_some()).expect("the run");
    assert_eq!((run.font.as_deref(), run.font_ea.as_deref(), run.font_cs.as_deref()), (name, name, name), "the run's fonts");
    let n = p.props.numbering.expect("a list item");
    assert_eq!(d.numbering.level(n.num, n.level).unwrap().chr.font.as_deref(), name, "the bullet's font");
}
