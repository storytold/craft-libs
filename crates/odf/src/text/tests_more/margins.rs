//! The space above and below paragraphs.

use std::sync::Arc;

use craft_wordmodel::Document;
use craft_wordmodel::props::ParaProps;
use craft_wordmodel::styles::{Style, StyleKind};

use crate::text::import;
use crate::text::tests::{content_of, export_model, styles_of};

/// LibreOffice takes a paragraph's two margins and its contextual spacing as one: with one of
/// them stated, the others are the document's defaults, whatever the style says.
#[test]
fn a_paragraph_with_a_margin_of_its_own_states_all_of_them() {
    let mut d = Document::from_text("Above\nBelow\nApart\nIndented\nIn a heading");
    let para = ParaProps { space_before: Some(24.0), space_after: Some(18.0), contextual_spacing: Some(true), ..Default::default() };
    let sheet = Arc::make_mut(&mut d.styles);
    sheet.get_mut("Heading1").unwrap().para = ParaProps { outline_level: Some(0), ..para.clone() };
    sheet.styles.push(Style {
        id: "Spaced".into(),
        name: "Spaced".into(),
        kind: StyleKind::Paragraph,
        based_on: Some("Normal".into()),
        para,
        ..Default::default()
    });
    let own = [
        ParaProps { space_before: Some(3.0), ..Default::default() },
        ParaProps { space_after: Some(3.0), ..Default::default() },
        ParaProps { contextual_spacing: Some(false), ..Default::default() },
        ParaProps { indent_left: Some(40.0), ..Default::default() },
        ParaProps { space_after: Some(5.0), ..Default::default() },
    ];
    for (i, props) in own.into_iter().enumerate() {
        let craft_wordmodel::Block::Para(p) = Arc::make_mut(&mut d.body[i]) else { panic!("a paragraph") };
        p.props = ParaProps { style: Some(if i == 4 { "Heading1" } else { "Spaced" }.into()), ..props };
    }
    let file = export_model(&d).unwrap();
    let content = content_of(&file);
    let has = |props: &str, name: &str| props.contains(name);
    let stated: Vec<[bool; 3]> = content
        .split("<style:paragraph-properties")
        .skip(1)
        .map(|s| s.split('>').next().unwrap())
        .map(|s| [has(s, "fo:margin-top="), has(s, "fo:margin-bottom="), has(s, "style:contextual-spacing=")])
        .collect();
    // An indent of its own is no reason to state them.
    assert_eq!(stated, [[true; 3], [true; 3], [true; 3], [false; 3], [true; 3]], "{content}");
    let looks = |d: &Document| {
        d.body
            .iter()
            .map(|b| d.styles.resolve_para(&b.as_para().unwrap().props))
            .map(|p| (p.space_before, p.space_after, p.contextual_spacing))
            .collect::<Vec<_>>()
    };
    assert_eq!(looks(&import(&file).unwrap()), looks(&d));
}

/// The same goes for a style and the one it is based on.
#[test]
fn a_style_with_a_margin_of_its_own_states_all_of_them() {
    let mut d = Document::from_text("Child");
    let sheet = Arc::make_mut(&mut d.styles);
    let parent = ParaProps { space_before: Some(24.0), space_after: Some(18.0), contextual_spacing: Some(true), ..Default::default() };
    let child = ParaProps { space_after: Some(3.0), ..Default::default() };
    for (id, based_on, para) in [("Parent", "Normal", parent), ("Child", "Parent", child)] {
        sheet.styles.push(Style {
            id: id.into(),
            name: id.into(),
            kind: StyleKind::Paragraph,
            based_on: Some(based_on.into()),
            para,
            ..Default::default()
        });
    }
    let craft_wordmodel::Block::Para(p) = Arc::make_mut(&mut d.body[0]) else { panic!("a paragraph") };
    p.props.style = Some("Child".into());
    let styles = styles_of(&export_model(&d).unwrap());
    let child = styles.split("style:name=\"Child\"").nth(1).unwrap().split("</style:style>").next().unwrap();
    for stated in ["fo:margin-top=\"24pt\"", "fo:margin-bottom=\"3pt\"", "style:contextual-spacing=\"true\""] {
        assert!(child.contains(stated), "{child}");
    }
}

/// A style based on none has the document's defaults, not Normal's margins.
#[test]
fn a_style_on_no_other_states_the_documents_defaults() {
    let mut d = Document::from_text("Root");
    let sheet = Arc::make_mut(&mut d.styles);
    (sheet.default_para.space_before, sheet.default_para.contextual_spacing) = (Some(2.0), Some(false));
    let normal = &mut sheet.get_mut("Normal").unwrap().para;
    (normal.space_before, normal.contextual_spacing) = (Some(9.0), Some(true));
    let para = ParaProps { space_after: Some(3.0), ..Default::default() };
    sheet.styles.push(Style { id: "Root".into(), name: "Root".into(), kind: StyleKind::Paragraph, para, ..Default::default() });
    let craft_wordmodel::Block::Para(p) = Arc::make_mut(&mut d.body[0]) else { panic!("a paragraph") };
    p.props.style = Some("Root".into());
    let look = |d: &Document| {
        let p = d.styles.resolve_para(&d.body[0].as_para().unwrap().props);
        (p.space_before, p.space_after, p.contextual_spacing)
    };
    assert_eq!(look(&import(&export_model(&d).unwrap()).unwrap()), look(&d));
}
