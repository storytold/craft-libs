//! A display equation's justification (`m:oMathParaPr/m:jc`) written as its paragraph's
//! alignment, which is what places a formula object in ODF (§10.4.3, §20.223), and read back
//! from it (storytold/wordcraft#7233).

use crate::text::tests::{NS_T, zip_of};
use crate::text::{export, import};
use craft_wordmodel::math::{Math, MathJc};
use craft_wordmodel::para::{InlineObject, OBJ};
use craft_wordmodel::{Align, Document, Paragraph, para_block};

fn eq_para(before: &str, display: bool, jc: MathJc, align: Option<Align>) -> std::sync::Arc<craft_wordmodel::Block> {
    let mut p = Paragraph::new();
    p.text = format!("{before}{OBJ}");
    p.objects.push(InlineObject::Equation { linear: "a/b".into(), display, math: Math { jc, ..Default::default() } });
    p.runs = vec![craft_wordmodel::para::Run { len: p.text.len(), props: Default::default() }];
    p.props.align = align;
    para_block(p)
}

/// Each body paragraph's equation justification and resolved alignment.
fn placed(d: &Document) -> Vec<(MathJc, Align)> {
    let paras = d.body.iter().filter_map(|b| b.as_para());
    paras
        .filter_map(|p| match p.objects.first() {
            Some(InlineObject::Equation { math, .. }) => Some((math.jc, d.styles.resolve_para(&p.props).align)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_display_equation_keeps_its_justification() {
    let mut d = Document::new();
    d.body = vec![
        eq_para("", true, MathJc::Left, None),
        eq_para("", true, MathJc::Center, None),
        eq_para("", true, MathJc::Right, None),
        // Centred as a group unless it says otherwise.
        eq_para("", true, MathJc::CenterGroup, None),
        // The equation's own justification, not its paragraph's alignment, places it.
        eq_para("", true, MathJc::Left, Some(Align::Right)),
    ];
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(
        placed(&back),
        [
            (MathJc::Left, Align::Left),
            (MathJc::Center, Align::Center),
            (MathJc::Right, Align::Right),
            (MathJc::Center, Align::Center),
            (MathJc::Left, Align::Left)
        ]
    );
}

/// Normal's alignment does not reach the file, so it cannot be what places the equation there:
/// the paragraph says where its equation is.
#[test]
fn a_display_equation_placed_by_normals_alignment_keeps_its_justification() {
    for align in [Align::Center, Align::Right] {
        let mut d = Document::new();
        std::sync::Arc::make_mut(&mut d.styles).get_mut("Normal").unwrap().para.align = Some(align);
        d.body = vec![
            eq_para("", true, MathJc::Center, None),
            eq_para("", true, MathJc::CenterGroup, None),
            eq_para("", true, MathJc::Right, None),
            eq_para("", true, MathJc::Left, None),
        ];
        let back = import(&export(&d).unwrap()).unwrap();
        let jc: Vec<MathJc> = placed(&back).into_iter().map(|(jc, _)| jc).collect();
        assert_eq!(jc, [MathJc::Center, MathJc::Center, MathJc::Right, MathJc::Left], "{align:?}");
    }
}

/// A display equation alone in a paragraph of style `style`, justified `jc`, with no alignment
/// of the paragraph's own.
fn styled_eq(style: &str, jc: MathJc) -> std::sync::Arc<craft_wordmodel::Block> {
    let mut p = Paragraph::new();
    p.text = OBJ.to_string();
    p.objects.push(InlineObject::Equation { linear: "a/b".into(), display: true, math: Math { jc, ..Default::default() } });
    p.runs = vec![craft_wordmodel::para::Run { len: p.text.len(), props: Default::default() }];
    p.props.style = Some(style.into());
    para_block(p)
}

/// What Normal says is not in the file, but what the paragraph's own style says is, also when
/// the two agree: the style's alignment places the equation unless the paragraph says otherwise.
#[test]
fn a_display_equation_in_a_style_aligned_as_normal_keeps_its_justification() {
    use craft_wordmodel::styles::{Style, StyleKind};
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    styles.get_mut("Normal").unwrap().para.align = Some(Align::Center);
    let mut sums =
        Style { id: "Sums".into(), name: "Sums".into(), kind: StyleKind::Paragraph, based_on: Some("Normal".into()), ..Default::default() };
    sums.para.align = Some(Align::Center);
    styles.styles.push(sums);
    d.body = vec![styled_eq("Sums", MathJc::Left), styled_eq("Sums", MathJc::Center), styled_eq("Sums", MathJc::Right)];
    let back = import(&export(&d).unwrap()).unwrap();
    let jc: Vec<MathJc> = placed(&back).into_iter().map(|(jc, _)| jc).collect();
    assert_eq!(jc, [MathJc::Left, MathJc::Center, MathJc::Right]);
}

/// A heading's style is written with all it resolves to, Normal's alignment included, so there
/// Normal's alignment is in the file and the equation's has to be said against it.
#[test]
fn a_display_equation_in_a_heading_under_an_aligned_normal_keeps_its_justification() {
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    styles.get_mut("Normal").unwrap().para.align = Some(Align::Right);
    assert!(styles.get("Heading1").is_some_and(|s| s.para.align.is_none()));
    // The last is a heading by its outline level alone, in Normal.
    let mut by_level = styled_eq("Normal", MathJc::Left);
    if let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut by_level) {
        p.props.style = None;
        p.props.outline_level = Some(0);
    }
    d.body = vec![styled_eq("Heading1", MathJc::Left), styled_eq("Heading1", MathJc::Center), styled_eq("Heading1", MathJc::Right), by_level];
    let back = import(&export(&d).unwrap()).unwrap();
    let jc: Vec<MathJc> = placed(&back).into_iter().map(|(jc, _)| jc).collect();
    assert_eq!(jc, [MathJc::Left, MathJc::Center, MathJc::Right, MathJc::Left]);
}

/// A paragraph in a style the file has no style of its own for (a note's text here) that is a
/// heading by its own outline level is written in that heading's style, so what places its
/// equation is the heading style's alignment, Normal's included, not its own style's.
#[test]
fn a_display_equation_in_a_heading_by_level_in_a_note_text_style_keeps_its_justification() {
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    styles.get_mut("Normal").unwrap().para.align = Some(Align::Right);
    assert!(styles.get("FootnoteText").is_some_and(|s| s.para.align.is_none()));
    d.body = [MathJc::Left, MathJc::Center, MathJc::Right]
        .into_iter()
        .map(|jc| {
            let mut b = styled_eq("FootnoteText", jc);
            if let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut b) {
                p.props.outline_level = Some(0);
            }
            b
        })
        .collect();
    let back = import(&export(&d).unwrap()).unwrap();
    let jc: Vec<MathJc> = placed(&back).into_iter().map(|(jc, _)| jc).collect();
    assert_eq!(jc, [MathJc::Left, MathJc::Center, MathJc::Right]);
}

#[test]
fn an_equation_in_a_sentence_leaves_its_paragraph_alone() {
    let mut d = Document::new();
    d.body = vec![eq_para("Since ", false, MathJc::Right, Some(Align::Center)), eq_para("So ", true, MathJc::Right, None)];
    let back = import(&export(&d).unwrap()).unwrap();
    let aligns: Vec<Align> = placed(&back).into_iter().map(|(_, a)| a).collect();
    assert_eq!(aligns, [Align::Center, Align::Left]);
}

/// A formula alone in a paragraph of a file made elsewhere, in a paragraph aligned by `props`
/// (direct) and `parent` (its named style).
fn foreign(parent: &str, props: &str) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"><office:automatic-styles><style:style style:name="P1" style:family="paragraph"{parent}><style:paragraph-properties{props}/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1"><draw:frame text:anchor-type="as-char"><draw:object xlink:href="./Object 1"/></draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    let styles = format!(
        r#"<office:document-styles {NS_T} xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"><office:styles><style:style style:name="Formula" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/></style:style></office:styles></office:document-styles>"#
    );
    let math = br#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="block"><mi>x</mi></math>"#;
    let bytes = zip_of(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", content.as_bytes()),
        ("styles.xml", styles.as_bytes()),
        ("Object 1/content.xml", math),
    ]);
    import(&bytes).unwrap()
}

#[test]
fn a_formula_alone_in_its_paragraph_is_justified_as_the_paragraph_is_aligned() {
    let jc = |d: &Document| placed(d).first().map(|p| p.0);
    assert_eq!(jc(&foreign("", r#" fo:text-align="end""#)), Some(MathJc::Right));
    assert_eq!(jc(&foreign("", r#" fo:text-align="center""#)), Some(MathJc::Center));
    // A paragraph that states no alignment starts at the start edge (§20.223).
    assert_eq!(jc(&foreign("", "")), Some(MathJc::Left));
    // The alignment its named style gives it.
    assert_eq!(jc(&foreign(r#" style:parent-style-name="Formula""#, "")), Some(MathJc::Center));
}

#[test]
fn a_formula_read_and_written_again_stays_where_it_was() {
    for (props, at) in [("", MathJc::Left), (r#" fo:text-align="end""#, MathJc::Right)] {
        let d = foreign("", props);
        let back = import(&export(&d).unwrap()).unwrap();
        assert_eq!(placed(&back).first().map(|p| p.0), Some(at), "{props}");
        assert_eq!(placed(&back), placed(&d), "{props}");
    }
}

/// A paragraph style `id` based on `based`, stating `align`.
fn style(id: &str, based: &str, align: Option<Align>) -> craft_wordmodel::styles::Style {
    use craft_wordmodel::styles::{Style, StyleKind};
    let mut s = Style { id: id.into(), name: id.into(), kind: StyleKind::Paragraph, based_on: Some(based.into()), ..Default::default() };
    s.para.align = align;
    s
}

/// The justifications read back from `d` with equations justified left, centre and right, each
/// alone in a paragraph made by `para`.
fn sides_back(mut d: Document, para: impl Fn(MathJc) -> std::sync::Arc<craft_wordmodel::Block>) -> Vec<MathJc> {
    d.body = vec![para(MathJc::Left), para(MathJc::Center), para(MathJc::Right)];
    placed(&import(&export(&d).unwrap()).unwrap()).into_iter().map(|(jc, _)| jc).collect()
}

/// A custom style whose id only looks like a heading's is written as itself, with what it says.
#[test]
fn a_display_equation_in_a_style_named_like_a_heading_keeps_its_justification() {
    let mut d = Document::new();
    std::sync::Arc::make_mut(&mut d.styles).styles.push(style("Heading01", "Normal", Some(Align::Right)));
    assert_eq!(sides_back(d, |jc| styled_eq("Heading01", jc)), [MathJc::Left, MathJc::Center, MathJc::Right]);
}

/// As the parent of another style, though, such a style is named in the file as the heading's
/// own, so what it says itself is not what the paragraph gets.
#[test]
fn a_display_equation_in_a_style_based_on_one_named_like_a_heading_keeps_its_justification() {
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    styles.styles.push(style("Heading01", "Normal", Some(Align::Right)));
    styles.styles.push(style("Sums", "Heading01", None));
    assert_eq!(sides_back(d, |jc| styled_eq("Sums", jc)), [MathJc::Left, MathJc::Center, MathJc::Right]);
}

/// The file names a parent by its id alone, so a style based on one the document doesn't have,
/// whose id reads as a heading's, is written with the heading's style as its parent, and gets
/// that style's alignment.
#[test]
fn a_display_equation_in_a_style_based_on_an_absent_one_named_like_a_heading_keeps_its_justification() {
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    match styles.get_mut("Heading1") {
        Some(heading) => heading.para.align = Some(Align::Center),
        None => styles.styles.push(style("Heading1", "Normal", Some(Align::Center))),
    }
    assert!(styles.get("Heading01").is_none());
    styles.styles.push(style("Sums", "Heading01", None));
    assert_eq!(sides_back(d, |jc| styled_eq("Sums", jc)), [MathJc::Left, MathJc::Center, MathJc::Right]);
}

/// A style that is not written (the footnote text's) ends the chain in the file: what a custom
/// style beyond it says does not reach the paragraph.
#[test]
fn a_display_equation_in_a_style_cut_off_from_an_aligned_one_keeps_its_justification() {
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    styles.styles.push(style("CentredBase", "Normal", Some(Align::Center)));
    match styles.get_mut("FootnoteText") {
        Some(note) => note.based_on = Some("CentredBase".into()),
        None => styles.styles.push(style("FootnoteText", "CentredBase", None)),
    }
    styles.styles.push(style("Sums", "FootnoteText", None));
    assert_eq!(sides_back(d, |jc| styled_eq("Sums", jc)), [MathJc::Left, MathJc::Center, MathJc::Right]);
}

/// A heading by its outline level in a document without that heading's style is written in a
/// style that says no alignment, whatever Normal says.
#[test]
fn a_display_equation_in_a_heading_without_its_style_keeps_its_justification() {
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    styles.get_mut("Normal").unwrap().para.align = Some(Align::Center);
    styles.styles.retain(|s| s.id != "Heading1");
    let by_level = |jc| {
        let mut b = styled_eq("Normal", jc);
        if let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut b) {
            p.props.style = None;
            p.props.outline_level = Some(0);
        }
        b
    };
    assert_eq!(sides_back(d, by_level), [MathJc::Left, MathJc::Center, MathJc::Right]);
}
