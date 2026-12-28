//! Groups of drawing shapes and pictures (ODF 1.3 §10.3.15 `draw:g`): the group is anchored and
//! wraps as one, its members placed by their own positions in it; opened as a WordCraft group
//! and written back as one.

use crate::text::tests::{NS_T, content_of, package};
use crate::text::{export, import};
use craft_wordmodel::Document;
use craft_wordmodel::para::{InlineObject, ShapeKind, Wrap};

const NS_D: &str =
    r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0""#;

/// A group as read: (size, floats, offset, its members (kind, offset in the group, size, turn, text)).
#[allow(clippy::type_complexity)]
fn groups(d: &Document) -> Vec<((f32, f32), bool, (f32, f32), Vec<(ShapeKind, (f32, f32), (f32, f32), f32, String)>)> {
    let r = |v: f32| (v * 10.0).round() / 10.0;
    let mut out = Vec::new();
    for b in d.body.iter() {
        let Some(p) = b.as_para() else { continue };
        for o in &p.objects {
            let InlineObject::Group { w, h, float, ch_w, ch_h, children, .. } = o else { continue };
            let (sx, sy) = (w / ch_w, h / ch_h);
            let members = children
                .iter()
                .filter_map(|c| match &c.obj {
                    InlineObject::Shape { kind, w, h, float, story, .. } => {
                        let text = story
                            .and_then(|id| d.parts.get(&id))
                            .map(|p| p.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.clone()).collect::<String>())
                            .unwrap_or_default();
                        Some((*kind, (r(c.x * sx), r(c.y * sy)), (r(w * sx), r(h * sy)), r(float.rot), text))
                    }
                    _ => None,
                })
                .collect();
            out.push(((r(*w), r(*h)), float.wrap != Wrap::Inline, (r(float.x), r(float.y)), members));
        }
    }
    out
}

fn open() -> Document {
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="gr1" style:family="graphic"><style:graphic-properties style:wrap="none" style:vertical-pos="from-top" style:vertical-rel="paragraph" style:horizontal-pos="from-left" style:horizontal-rel="paragraph"/></style:style></office:automatic-styles><office:body><office:text>
<text:p>Before<draw:g text:anchor-type="paragraph" draw:style-name="gr1"><draw:custom-shape svg:width="1in" svg:height="1in" svg:x="2in" svg:y="0.5in"><text:p>One</text:p><draw:enhanced-geometry draw:type="ellipse"/></draw:custom-shape><draw:rect svg:width="1in" svg:height="0.5in" svg:x="3in" svg:y="1in"/><draw:g><draw:custom-shape svg:width="0.5in" svg:height="0.5in" draw:transform="rotate (1.5707963267949) translate (2in 2in)"><draw:enhanced-geometry draw:type="star5"/></draw:custom-shape></draw:g></draw:g> after.</text:p>
<text:p>In line <draw:g text:anchor-type="as-char"><draw:rect svg:width="0.5in" svg:height="0.5in" svg:x="0in" svg:y="0in"/><draw:ellipse svg:width="0.5in" svg:height="0.5in" svg:x="1in" svg:y="0in"/></draw:g>.</text:p>
</office:text></office:body></office:document-content>"#
    );
    import(&package(&content, None)).unwrap()
}

#[test]
fn a_group_opens_as_one_object_with_its_members_in_place() {
    let d = open();
    assert_eq!(
        groups(&d),
        [
            (
                // From (2in, 0.5in) to (4in, 2in): the members' boxes (the star's unturned).
                (144.0, 108.0),
                true,
                (144.0, 36.0),
                vec![
                    (ShapeKind::Ellipse, (0.0, 0.0), (72.0, 72.0), 0.0, "One".into()),
                    (ShapeKind::Rectangle, (72.0, 36.0), (72.0, 36.0), 0.0, String::new()),
                    // A group in the group: its members are the group's. The star is turned a
                    // quarter anticlockwise about (2in, 2in): its unturned box is at (2in, 1.5in).
                    (ShapeKind::Star, (0.0, 72.0), (36.0, 36.0), 270.0, String::new()),
                ]
            ),
            (
                (108.0, 36.0),
                false,
                (0.0, 0.0),
                vec![
                    (ShapeKind::Rectangle, (0.0, 0.0), (36.0, 36.0), 0.0, String::new()),
                    (ShapeKind::Ellipse, (72.0, 0.0), (36.0, 36.0), 0.0, String::new())
                ]
            ),
        ]
    );
    // The members' text isn't the paragraph's.
    assert_eq!(d.body[0].as_para().unwrap().text.replace(craft_wordmodel::para::OBJ, "#"), "Before# after.");
}

#[test]
fn groups_round_trip() {
    let d = open();
    let bytes = export(&d).unwrap();
    let c = content_of(&bytes);
    assert_eq!(c.matches("<draw:g ").count(), 2, "{c}");
    assert_eq!(groups(&import(&bytes).unwrap()), groups(&d));
}

/// A table in the text of a shape, its elements in namespace `ns`.
fn table_in(ns: &str) -> String {
    format!(
        r#"<{ns}:table table:name="T"><{ns}:table-column table:number-columns-repeated="2"/><{ns}:table-row><{ns}:table-cell><text:p>Item</text:p></{ns}:table-cell><{ns}:table-cell><text:p>Price</text:p></{ns}:table-cell></{ns}:table-row><{ns}:table-row><{ns}:table-cell table:number-columns-spanned="2"><text:p>Sum</text:p></{ns}:table-cell><{ns}:covered-table-cell/></{ns}:table-row></{ns}:table><text:p>Below</text:p>"#
    )
}

/// A document of one paragraph with `drawing` in it.
fn with_drawing(drawing: &str) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D} xmlns:loext="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0"><office:body><office:text><text:p>Bill{drawing}</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, None)).unwrap()
}

/// Whether a story of `d` holds [`table_in`]'s table and the paragraph after it.
fn has_the_table(d: &Document) -> bool {
    let text = |c: &craft_wordmodel::Cell| c.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.clone()).collect::<String>();
    d.parts.values().any(|p| {
        let below = p.blocks.iter().filter_map(|b| b.as_para()).any(|p| p.text == "Below");
        let rows = |t: &craft_wordmodel::Table| t.rows.iter().map(|r| r.cells.iter().map(text).collect()).collect::<Vec<Vec<String>>>();
        below && p.blocks.iter().filter_map(|b| b.as_table()).any(|t| rows(t) == [vec!["Item", "Price"], vec!["Sum"]])
    })
}

#[test]
fn a_table_in_a_shapes_text_is_kept() {
    // LibreOffice writes a table in a shape, alone or in a group, in its own namespace.
    let anchor = r#"text:anchor-type="paragraph""#;
    let at = r#"svg:width="3in" svg:height="1in" svg:x="1in" svg:y="1in""#;
    let shape = |attrs: &str| {
        format!(r#"<draw:custom-shape {attrs} {at}>{}<draw:enhanced-geometry draw:type="ellipse"/></draw:custom-shape>"#, table_in("loext"))
    };
    let boxed = format!(r#"<draw:frame {at}><draw:text-box>{}</draw:text-box></draw:frame>"#, table_in("table"));
    for drawing in [shape(anchor), format!("<draw:g {anchor}>{}</draw:g>", shape("")), format!("<draw:g {anchor}>{boxed}</draw:g>")] {
        let d = with_drawing(&drawing);
        assert!(has_the_table(&d), "{drawing}");
        // Written so too: ODF has no table in a shape, and LibreOffice drops one in a group's box.
        let saved = crate::text::tests::export_model(&d).unwrap();
        let c = content_of(&saved);
        assert!(c.contains("<loext:table ") && !c.contains("<table:"), "{c}");
        assert!(has_the_table(&import(&saved).unwrap()), "{c}");
    }
}

#[test]
fn a_groups_box_with_a_table_keeps_its_direction_and_its_links() {
    use craft_wordmodel::props::TextVert;
    let at = r#"svg:width="1in" svg:height="1in""#;
    let framed = |name: &str, next: &str, text: &str| {
        format!(r#"<draw:frame draw:name="{name}" {at}><draw:text-box{next}>{text}</draw:text-box></draw:frame>"#)
    };
    let group = |members: String| with_drawing(&format!(r#"<draw:g text:anchor-type="paragraph">{members}</draw:g>"#));
    let resaved = |d: &Document| import(&crate::text::tests::export_model(d).unwrap()).unwrap();

    let mut d = group(framed("A", "", &table_in("table")));
    for vert in [TextVert::Vert, TextVert::Vert270, TextVert::VertLeftToRight] {
        d.parts.values_mut().for_each(|p| p.body.vert = vert);
        let back = resaved(&d);
        assert!(has_the_table(&back) && back.parts.values().all(|p| p.body.vert == vert), "{vert:?}");
    }

    // The table in the box that goes on in the other, then in the other.
    let next = r#" draw:chain-next-name="B""#;
    let table = table_in("table");
    for (first, second) in [(table.as_str(), ""), ("", table.as_str())] {
        let d = group(framed("A", next, first) + &framed("B", "", second));
        for d in [&d, &resaved(&d)] {
            let links: Vec<_> = d.parts.values().filter_map(|p| p.body.next).collect();
            assert!(links.len() == 1 && d.parts.contains_key(&links[0]) && has_the_table(d), "{links:?}");
        }
    }
}

#[test]
fn hostile_groups_do_not_panic() {
    let deep = "<draw:g>".repeat(200);
    for inner in [
        format!("{deep}<draw:rect svg:width=\"1in\" svg:height=\"1in\"/>"),
        "<draw:g text:anchor-type=\"paragraph\"></draw:g>".to_string(),
        "<draw:g text:anchor-type=\"paragraph\"><draw:rect svg:width=\"1in\" svg:height=\"1in\" svg:x=\"1e30in\" svg:y=\"-1e30in\"/><draw:rect svg:width=\"1in\" svg:height=\"1in\" svg:x=\"-1e30in\"/>".to_string(),
        format!("<draw:g text:anchor-type=\"paragraph\">{}</draw:g>", "<draw:rect svg:width=\"1in\" svg:height=\"1in\"/>".repeat(1500)),
        "<text:note><text:note-body><text:p><draw:g><draw:rect svg:width=\"1in\" svg:height=\"1in\"/></draw:g></text:p></text:note-body></text:note>".to_string(),
    ] {
        let content = format!(r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p>x{inner}</text:p></office:text></office:body></office:document-content>"#);
        let d = import(&package(&content, None)).unwrap();
        for g in groups(&d) {
            assert!(g.0.0.is_finite() && g.0.1.is_finite() && g.3.len() <= craft_wordmodel::para::MAX_GROUP_CHILDREN, "{g:?}");
        }
        let _ = export(&d).unwrap();
    }
}

#[test]
fn a_diagram_is_saved_as_a_group_of_its_drawing() {
    // A SmartArt diagram (ODF has none): saved as a group of its shapes and its text in text
    // boxes, so every reader draws it; WordCraft opens it back as a group.
    use craft_wordmodel::graphic::{Graphic, GraphicItem, GraphicKind, TextAlign};
    use craft_wordmodel::props::Rgb;
    let blue = Rgb(0x15, 0x60, 0x82);
    let graphic = Graphic {
        kind: GraphicKind::Diagram,
        items: vec![
            GraphicItem::Shape {
                rect: [0.0, 0.0, 72.0, 36.0],
                kind: ShapeKind::RoundedRectangle,
                fill: Some(blue),
                stroke: None,
                stroke_width: 0.0,
                alpha: 1.0,
            },
            GraphicItem::Text {
                rect: [0.0, 0.0, 72.0, 36.0],
                text: "Plan".into(),
                size: 12.0,
                color: Rgb::WHITE,
                bold: false,
                align: TextAlign::Center,
                font: None,
                angle: 0.0,
            },
            GraphicItem::Shape {
                rect: [90.0, 9.0, 18.0, 18.0],
                kind: ShapeKind::Arrow,
                fill: Some(blue),
                stroke: None,
                stroke_width: 0.0,
                alpha: 1.0,
            },
        ],
        w: 108.0,
        h: 36.0,
        ..Graphic::default()
    };
    let mut d = Document::new();
    let mut p = craft_wordmodel::Paragraph::new();
    let obj = InlineObject::Graphic { w: 216.0, h: 72.0, alt: "Steps".into(), float: Default::default(), graphic: std::sync::Arc::new(graphic) };
    p.insert_object(0, obj, &Default::default()).unwrap();
    d.body = vec![craft_wordmodel::para_block(p)];
    let saved = export(&d).unwrap();
    assert!(content_of(&saved).contains("<draw:g"), "{}", content_of(&saved));
    let g = groups(&import(&saved).unwrap());
    assert_eq!(g.len(), 1);
    let ((w, h), _, _, members) = &g[0];
    assert_eq!((*w, *h), (216.0, 72.0), "drawn at the object's size: twice the graphic's");
    let kinds: Vec<ShapeKind> = members.iter().map(|m| m.0).collect();
    assert!(kinds.contains(&ShapeKind::RoundedRectangle) && kinds.contains(&ShapeKind::Arrow), "{kinds:?}");
    assert!(members.iter().any(|m| m.4 == "Plan"), "its text: {members:?}");
}

/// A group anchored to a page stays on that page, and a number on another anchor says nothing.
#[test]
fn a_group_anchored_to_a_page_stays_on_that_page() {
    let saved = |attrs: &str| {
        let content = format!(
            r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><draw:g {attrs}><draw:rect svg:x="3cm" svg:y="3cm" svg:width="2cm" svg:height="2cm"/><draw:rect svg:x="6cm" svg:y="3cm" svg:width="2cm" svg:height="2cm"/></draw:g><text:p>One</text:p></office:text></office:body></office:document-content>"#
        );
        let d = import(&package(&content, None)).unwrap();
        crate::text::tests::export_model(&d).unwrap()
    };
    let on_two = saved(r#"text:anchor-type="page" text:anchor-page-number="2""#);
    let c = content_of(&on_two);
    assert!(c.contains(r#"text:anchor-type="page" text:anchor-page-number="2""#), "{c}");
    let back = import(&on_two).unwrap();
    let again = content_of(&crate::text::tests::export_model(&back).unwrap());
    assert!(again.contains(r#"text:anchor-page-number="2""#), "again: {again}");
    let c = content_of(&saved(r#"text:anchor-type="paragraph" text:anchor-page-number="2""#));
    assert!(!c.contains(r#"text:anchor-type="page""#) && !c.contains("anchor-page-number"), "{c}");
}
