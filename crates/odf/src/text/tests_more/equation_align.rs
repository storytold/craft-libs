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
