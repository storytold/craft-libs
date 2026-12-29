//! Paragraph borders, their padding and background (ODF 1.3 §20.182 `fo:background-color`,
//! §20.183 `fo:border*`, §20.217–20.221 `fo:padding*` on `style:paragraph-properties`).

use crate::text::tests::{NS_T, package};
use crate::text::{export, import};
use craft_wordmodel::props::{Border, BorderStyle, Borders, ParaProps};
use craft_wordmodel::{Document, Paragraph, Rgb, para_block};

fn open(props: &str, text: &str) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph"><style:paragraph-properties {props}/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">{text}</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, None)).unwrap()
}

fn props(d: &Document) -> ParaProps {
    d.body[0].as_para().unwrap().props.clone()
}

#[test]
fn borders_padding_and_background_are_read() {
    let d = open(
        r##"fo:border-top="1pt solid #000080" fo:border-bottom="1pt solid #000080" fo:border-left="none" fo:padding="2pt" fo:background-color="#eeeeee""##,
        "Boxed",
    );
    let p = props(&d);
    let b = p.borders.expect("borders");
    let top = b.top.expect("top");
    assert_eq!((top.style, top.width, top.color, top.space), (BorderStyle::Single, 1.0, Some(Rgb(0, 0, 0x80)), 2.0));
    assert!(b.bottom.is_some_and(|x| x.is_visible()));
    assert!(!b.left.is_some_and(|x| x.is_visible()));
    // The right side has no line but keeps its padding (LibreOffice gives it room).
    let right = b.right.expect("the right side's padding");
    assert_eq!((right.is_visible(), right.space), (false, 2.0));
    assert_eq!(p.shading, Some(Rgb(0xee, 0xee, 0xee)));
    // A transparent background is none.
    assert_eq!(props(&open(r#"fo:background-color="transparent""#, "x")).shading, None);
}

#[test]
fn padding_without_a_border_keeps_its_room() {
    // LibreOffice's report templates: padding on a side without a line still takes room
    // (measured: 0.5 in of padding and no border moves the text 0.5 in in and down).
    let d = open(r#"fo:padding="0.5in""#, "Padded");
    let p = props(&d);
    let b = p.borders.expect("the padding");
    assert!(!b.any_visible() && b.takes_room());
    assert_eq!(d.styles.resolve_para(&p).padding, [36.0; 4]);
    assert!(d.settings.odf.is_some());
    // Written back as padding.
    let out = crate::text::tests::content_of(&crate::text::tests::export_model(&d).unwrap());
    assert!(out.contains(r#"fo:border-top="none" fo:padding-top="36pt""#), "{out}");
    let back = crate::text::import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
    assert_eq!(back.styles.resolve_para(&props(&back)).padding, [36.0; 4]);
}

/// storytold/wordcraft#5065: a DOCX paragraph or character border without `w:sz` is width 0 —
/// Word draws it at its thinnest line, an eighth of a point, and gives it no room. ODF has no
/// border that is drawn and still takes no room, so it keeps the thinnest line rather than losing
/// the border. An ODF `0pt` side is no line, as XSL/CSS has it.
#[test]
fn a_width_0_border_is_written_as_the_thinnest_line() {
    let line = Border { style: BorderStyle::Single, width: 0.0, color: Some(Rgb(0xc0, 0, 0)), space: 0.0 };
    let mut p = Paragraph::new();
    p.text = "Edged".into();
    p.runs = vec![craft_wordmodel::para::Run { len: 5, props: craft_wordmodel::props::CharProps { border: Some(line), ..Default::default() } }];
    p.props.borders = Some(Borders { bottom: Some(line), ..Default::default() });
    let mut d = Document::new();
    d.body = vec![para_block(p)];
    let out = crate::text::tests::content_of(&export(&d).unwrap());
    let thinnest = crate::text::writer::pt(Border::THINNEST);
    assert!(out.contains(&format!(r#"fo:border-bottom="{thinnest} solid #c00000""#)), "{out}");
    assert!(out.contains(&format!(r#"loext:border="{thinnest} solid #c00000""#)), "{out}");
    // Read back, both are borders again.
    let back = import(&export(&d).unwrap()).unwrap();
    let p = back.body[0].as_para().expect("a paragraph");
    assert!(p.props.borders.and_then(|b| b.bottom).is_some_and(|b| b.is_visible()), "{:?}", p.props.borders);
    assert!(p.props_of_char(0).border.is_some_and(|b| b.is_visible()), "{:?}", p.props_of_char(0));
    // An ODF side of no width is no line at all, whatever style it names.
    let none = props(&open(r#"fo:border-bottom="0pt solid #c00000""#, "Flat"));
    assert!(!none.borders.and_then(|b| b.bottom).is_some_and(|b| b.is_drawn()), "{:?}", none.borders);
}

/// storytold/wordcraft#5065: a width-0 border a named style carries keeps the thinnest line as
/// well, around its paragraph and around its text. The common style is written from the document's
/// styles rather than from the flow model, so it needs the same conversion direct formatting gets.
#[test]
fn a_named_styles_width_0_border_is_written_as_the_thinnest_line() {
    let line = Border { style: BorderStyle::Single, width: 0.0, color: Some(Rgb(0, 0x80, 0)), space: 0.0 };
    let mut d = Document::new();
    std::sync::Arc::make_mut(&mut d.styles).upsert(craft_wordmodel::styles::Style {
        id: "Edged".into(),
        name: "Edged".into(),
        kind: craft_wordmodel::styles::StyleKind::Paragraph,
        para: ParaProps { borders: Some(Borders { bottom: Some(line), ..Default::default() }), ..Default::default() },
        chr: craft_wordmodel::props::CharProps { border: Some(line), ..Default::default() },
        ..Default::default()
    });
    let mut p = Paragraph::new();
    p.text = "Edged".into();
    p.runs = vec![craft_wordmodel::para::Run { len: 5, props: Default::default() }];
    p.props.style = Some("Edged".into());
    d.body = vec![para_block(p)];
    let out = crate::text::tests::styles_of(&export(&d).unwrap());
    let thinnest = crate::text::writer::pt(Border::THINNEST);
    assert!(out.contains(&format!(r#"fo:border-bottom="{thinnest} solid #008000""#)), "{out}");
    assert!(out.contains(&format!(r#"loext:border="{thinnest} solid #008000""#)), "{out}");
}

#[test]
fn an_empty_paragraph_with_only_a_bottom_border_is_still_a_rule() {
    let d = open(r#"fo:border-bottom="0.75pt solid #a0a0a0""#, "");
    let p = props(&d);
    assert!(p.borders.and_then(|b| b.bottom).is_some_and(|b| b.is_visible()));
}

#[test]
fn borders_and_background_round_trip() {
    let line = Border { style: BorderStyle::Double, width: 1.5, color: Some(Rgb(200, 0, 0)), space: 3.0 };
    let want = ParaProps {
        borders: Some(Borders { top: Some(line), left: Some(line), bottom: Some(line), right: Some(line), ..Default::default() }),
        shading: Some(Rgb(255, 255, 204)),
        ..Default::default()
    };
    let mut p = Paragraph::new();
    p.text = "Boxed".into();
    p.runs = vec![craft_wordmodel::para::Run { len: 5, props: Default::default() }];
    p.props = want.clone();
    let mut d = Document::new();
    d.body = vec![para_block(p)];
    let got = props(&import(&export(&d).unwrap()).unwrap());
    assert_eq!(got.shading, want.shading);
    let (g, w) = (got.borders.expect("borders"), want.borders.expect("borders"));
    for (a, b) in [(g.top, w.top), (g.left, w.left), (g.bottom, w.bottom), (g.right, w.right)] {
        let (a, b) = (a.expect("side"), b.expect("side"));
        assert_eq!((a.style, a.width, a.color, a.space), (b.style, b.width, b.color, b.space));
    }
}

/// The line under a Title is its style's, and stays there through a file, with the paragraph
/// itself still saying nothing of it.
#[test]
fn borders_of_built_in_styles_round_trip() {
    let line = Border { color: Some(Rgb(0x4F, 0x81, 0xBD)), space: 4.0, ..Border::single(1.0) };
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    for id in ["Title", "Heading1"] {
        styles.get_mut(id).unwrap().para.borders = Some(Borders { bottom: Some(line), ..Default::default() });
    }
    d.body = ["Title", "Heading1", "Heading2"]
        .map(|id| {
            let mut p = Paragraph::with_text(id, Default::default());
            p.props.style = Some(id.into());
            para_block(p)
        })
        .to_vec();
    let r = import(&export(&d).unwrap()).unwrap();
    let props: Vec<_> = r.body.iter().filter_map(|b| b.as_para()).map(|p| &p.props).collect();
    assert_eq!(props.iter().map(|p| p.style.as_deref()).collect::<Vec<_>>(), [Some("Title"), Some("Heading1"), Some("Heading2")]);
    assert!(props.iter().all(|p| p.borders.is_none()), "{props:?}");
    let under = |p: &&ParaProps| r.styles.resolve_para(p).borders.and_then(|b| b.bottom).filter(|b| b.is_visible()).map(|b| (b.color, b.space));
    let want = Some((line.color, line.space));
    assert_eq!(props.iter().map(under).collect::<Vec<_>>(), [want, want, None]);
}

/// `fo:border="none"` over a bordered Title turns its line off, in the paragraph's own style and in
/// a custom style, and stays so through a save.
#[test]
fn a_title_without_its_styles_border_stays_borderless() {
    let styles = format!(
        r##"<office:document-styles {NS_T}><office:styles><style:style style:name="Title" style:family="paragraph"><style:paragraph-properties fo:border-bottom="1pt solid #4f81bd"/></style:style><style:style style:name="Plain" style:family="paragraph" style:parent-style-name="Title"><style:paragraph-properties fo:border="none"/></style:style></office:styles></office:document-styles>"##
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Title"><style:paragraph-properties fo:border="none"/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="Title">a</text:p><text:p text:style-name="P1">b</text:p><text:p text:style-name="Plain">c</text:p></office:text></office:body></office:document-content>"#
    );
    let lined = |d: &Document| -> Vec<bool> {
        d.body.iter().filter_map(|b| b.as_para()).map(|p| d.styles.resolve_para(&p.props).borders.is_some_and(|b| b.any_visible())).collect()
    };
    let d = import(&package(&content, Some(&styles))).unwrap();
    assert_eq!(lined(&d), [true, false, false]);
    let back = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
    assert_eq!(lined(&back), [true, false, false]);
}

/// Each side a style leaves unstated comes from the style under it (ODF 1.3 §16.2).
#[test]
fn a_built_in_style_inherits_the_border_sides_it_leaves_out() {
    let styles = format!(
        r##"<office:document-styles {NS_T}><office:styles><style:style style:name="Heading" style:family="paragraph"><style:paragraph-properties fo:border-bottom="1pt solid #4f81bd" fo:border-left="1pt solid #4f81bd"/></style:style><style:style style:name="Title" style:family="paragraph" style:parent-style-name="Heading"><style:paragraph-properties fo:border-top="1pt solid #4f81bd" fo:border-left="none"/></style:style></office:styles></office:document-styles>"##
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p text:style-name="Title">a</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let b = d.styles.resolve_para(&props(&d)).borders.expect("borders");
    assert_eq!([b.top, b.bottom, b.left].map(|s| s.is_some_and(|s| s.is_visible())), [true, true, false]);
}
