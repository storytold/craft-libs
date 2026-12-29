//! Text that sets back to normal what its paragraph's style gives it.

use std::sync::Arc;

use craft_wordmodel::Document;
use craft_wordmodel::props::CharProps;
use craft_wordmodel::styles::{Style, StyleKind};

use crate::text::import;
use crate::text::tests::{NS_T, export_model, package};

/// A paragraph whose style has every effect, its first character without one of them.
fn styled(style: CharProps, own: CharProps) -> Document {
    let mut d = Document::from_text("ab");
    let st = Style {
        id: "Loud".into(),
        name: "Loud".into(),
        kind: StyleKind::Paragraph,
        based_on: Some("Normal".into()),
        chr: style,
        ..Default::default()
    };
    Arc::make_mut(&mut d.styles).styles.push(st);
    let craft_wordmodel::Block::Para(p) = Arc::make_mut(&mut d.body[0]) else { panic!("a paragraph") };
    p.props.style = Some("Loud".into());
    *p = {
        let mut q = craft_wordmodel::Paragraph { props: p.props.clone(), ..Default::default() };
        q.insert_text(0, "b", &CharProps::default()).unwrap();
        q.insert_text(0, "a", &own).unwrap();
        q
    };
    d
}

/// The look of the text's two characters.
fn looks(d: &Document) -> Vec<(f32, f32, f32, [bool; 5])> {
    let p = d.body[0].as_para().unwrap();
    (0..2)
        .map(|at| {
            let c = d.styles.resolve_char(p.props.style.as_deref(), p.props_of_char(at));
            (c.spacing, c.scale, c.position, [c.outline, c.shadow, c.emboss, c.engrave, c.hidden])
        })
        .collect()
}

#[test]
fn text_back_to_normal_over_its_style_stays_so() {
    let on = Some(true);
    let off = Some(false);
    let cases = [
        (CharProps { spacing: Some(2.0), ..Default::default() }, CharProps { spacing: Some(0.0), ..Default::default() }),
        (CharProps { scale: Some(150.0), ..Default::default() }, CharProps { scale: Some(100.0), ..Default::default() }),
        (CharProps { position: Some(6.0), ..Default::default() }, CharProps { position: Some(0.0), ..Default::default() }),
        (CharProps { outline: on, ..Default::default() }, CharProps { outline: off, ..Default::default() }),
        (CharProps { shadow: on, ..Default::default() }, CharProps { shadow: off, ..Default::default() }),
        (CharProps { emboss: on, ..Default::default() }, CharProps { emboss: off, ..Default::default() }),
        (CharProps { engrave: on, ..Default::default() }, CharProps { engrave: off, ..Default::default() }),
        (CharProps { hidden: on, ..Default::default() }, CharProps { hidden: off, ..Default::default() }),
        // One relief in place of the other.
        (CharProps { emboss: on, ..Default::default() }, CharProps { emboss: off, engrave: on, ..Default::default() }),
        (CharProps { engrave: on, ..Default::default() }, CharProps { engrave: off, emboss: on, ..Default::default() }),
    ];
    for (style, own) in cases {
        let d = styled(style, own.clone());
        let was = looks(&d);
        assert_ne!(was[0], was[1], "{own:?}");
        assert_eq!(looks(&import(&export_model(&d).unwrap()).unwrap()), was, "{own:?}");
    }
}

/// ODF states both reliefs in one property: a style that says it lacks one keeps its parent's other.
#[test]
fn a_style_without_one_relief_keeps_its_parents_other() {
    let (on, off) = (Some(true), Some(false));
    for (parent, own) in [
        (CharProps { emboss: on, ..Default::default() }, CharProps { engrave: off, ..Default::default() }),
        (CharProps { engrave: on, ..Default::default() }, CharProps { emboss: off, ..Default::default() }),
    ] {
        for kind in [StyleKind::Paragraph, StyleKind::Character] {
            let mut d = styled(CharProps::default(), CharProps::default());
            for (id, base, chr) in [("Parent", None, &parent), ("Child", Some("Parent".to_string()), &own)] {
                let st = Style { id: id.into(), name: id.into(), kind, based_on: base, chr: chr.clone(), ..Default::default() };
                Arc::make_mut(&mut d.styles).styles.push(st);
            }
            let craft_wordmodel::Block::Para(p) = Arc::make_mut(&mut d.body[0]) else { panic!("a paragraph") };
            if kind == StyleKind::Paragraph {
                p.props.style = Some("Child".into());
            } else {
                p.runs.iter_mut().for_each(|r| r.props.style = Some("Child".into()));
            }
            let was = looks(&d);
            assert!(was[0].3[2] || was[0].3[3], "{was:?}");
            assert_eq!(looks(&import(&export_model(&d).unwrap()).unwrap()), was, "{kind:?} {own:?}");
        }
    }
}

/// A span's character style gives it what its paragraph's own formatting says it lacks (ODF: the
/// span's style wins).
#[test]
fn a_character_style_wins_over_its_paragraphs_normal() {
    let spans = [
        ("style:text-outline=\"false\"", "style:text-outline=\"true\""),
        ("fo:text-shadow=\"none\"", "fo:text-shadow=\"1pt 1pt\""),
        ("style:font-relief=\"none\"", "style:font-relief=\"embossed\""),
        ("style:font-relief=\"none\"", "style:font-relief=\"engraved\""),
        ("text:display=\"true\"", "text:display=\"none\""),
        ("fo:letter-spacing=\"normal\"", "fo:letter-spacing=\"2pt\""),
        ("style:text-scale=\"100%\"", "style:text-scale=\"150%\""),
        ("style:text-position=\"0% 100%\"", "style:text-position=\"30% 100%\""),
    ];
    for (normal, loud) in spans {
        let styles = format!(
            r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Loud" style:family="text"><style:text-properties {loud}/></style:style></office:styles></office:document-styles>"#
        );
        let content = format!(
            r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph"><style:text-properties {normal}/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">a<text:span text:style-name="Loud">b</text:span></text:p></office:text></office:body></office:document-content>"#
        );
        let was = looks(&import(&package(&content, Some(&styles))).unwrap());
        assert_ne!(was[0], was[1], "{loud}");
    }
}
