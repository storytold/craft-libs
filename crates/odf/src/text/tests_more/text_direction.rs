//! Turned text (ODF 1.3 §20.404 `style:writing-mode`, and LibreOffice's own
//! `loext:writing-mode="bt-lr"` for text running upwards): a table cell's and a text box's text
//! turned down (`tb-rl`, or `tb-lr` with its lines stacking from left to right) or up opens as
//! WordCraft's cell text direction and text box direction, and is written back the same way.

use crate::text::tests::{NS_T, content_of, export_model, package};
use crate::text::{export, import};
use craft_wordmodel::Document;
use craft_wordmodel::para::{InlineObject, ShapeKind};
use craft_wordmodel::props::{TextDirection, TextVert};

const NS_D: &str = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:loext="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0""#;

fn open(styles: &str, body: &str) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
    );
    import(&package(&content, None)).unwrap()
}

fn cell_directions(d: &Document) -> Vec<TextDirection> {
    let t = d.body.iter().find_map(|b| b.as_table()).expect("a table");
    t.rows.iter().flat_map(|r| r.cells.iter()).map(|c| c.props.text_direction).collect()
}

fn box_directions(d: &Document) -> Vec<TextVert> {
    d.body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| match o {
            InlineObject::Shape { kind: ShapeKind::TextBox, story: Some(id), .. } => d.parts.get(id).map(|p| p.body.vert),
            _ => None,
        })
        .collect()
}

#[test]
fn turned_cells_open_and_save_turned() {
    let cell_style =
        |n: &str, a: &str| format!(r#"<style:style style:name="{n}" style:family="table-cell"><style:table-cell-properties {a}/></style:style>"#);
    let styles = [
        cell_style("A", r#"style:writing-mode="lr-tb""#),
        cell_style("B", r#"style:writing-mode="tb-rl""#),
        cell_style("C", r#"loext:writing-mode="bt-lr""#),
        cell_style("E", r#"style:writing-mode="tb-lr""#),
    ]
    .concat();
    let cell = |s: &str| format!(r#"<table:table-cell table:style-name="{s}"><text:p>{s}</text:p></table:table-cell>"#);
    let body = format!(
        r#"<table:table><table:table-row>{}{}{}<table:table-cell><text:p>D</text:p></table:table-cell>{}</table:table-row></table:table>"#,
        cell("A"),
        cell("B"),
        cell("C"),
        cell("E")
    );
    let d = open(&styles, &body);
    let want = [TextDirection::Horizontal, TextDirection::Down, TextDirection::Up, TextDirection::Horizontal, TextDirection::DownLeftToRight];
    assert_eq!(cell_directions(&d), want);
    // As read (retained markup) and from the model alone (the writer's own mappings).
    for saved in [export(&d).unwrap(), export_model(&d).unwrap()] {
        let c = content_of(&saved);
        assert!(
            c.contains(r#"style:writing-mode="tb-rl""#) && c.contains(r#"loext:writing-mode="bt-lr""#) && c.contains(r#"style:writing-mode="tb-lr""#),
            "{c}"
        );
        assert_eq!(cell_directions(&import(&saved).unwrap()), want);
    }
}

#[test]
fn turned_text_boxes_open_and_save_turned() {
    let frame_style =
        |n: &str, a: &str| format!(r#"<style:style style:name="{n}" style:family="graphic"><style:graphic-properties {a}/></style:style>"#);
    let styles = [
        frame_style("down", r#"style:writing-mode="tb-rl""#),
        frame_style("up", r#"loext:writing-mode="bt-lr""#),
        frame_style("across", ""),
        frame_style("rightwards", r#"style:writing-mode="tb-lr""#),
    ]
    .concat();
    let frame = |s: &str| {
        format!(
            r#"<draw:frame draw:style-name="{s}" text:anchor-type="as-char" svg:width="1in" svg:height="2in"><draw:text-box><text:p>{s}</text:p></draw:text-box></draw:frame>"#
        )
    };
    let d = open(&styles, &format!("<text:p>{}{}{}{}</text:p>", frame("down"), frame("up"), frame("across"), frame("rightwards")));
    let want = [TextVert::Vert, TextVert::Vert270, TextVert::Horz, TextVert::VertLeftToRight];
    assert_eq!(box_directions(&d), want);
    for saved in [export(&d).unwrap(), export_model(&d).unwrap()] {
        assert_eq!(box_directions(&import(&saved).unwrap()), want);
    }
}

#[test]
fn unknown_writing_modes_run_across() {
    let styles =
        r#"<style:style style:name="X" style:family="table-cell"><style:table-cell-properties style:writing-mode="sideways-??"/></style:style>"#;
    let d = open(
        styles,
        r#"<table:table><table:table-row><table:table-cell table:style-name="X"><text:p>x</text:p></table:table-cell></table:table-row></table:table>"#,
    );
    assert_eq!(cell_directions(&d), [TextDirection::Horizontal]);
}

#[test]
fn horizontal_shape_text_overrides_a_retained_vertical_graphic_default() {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:default-style style:family="graphic"><style:graphic-properties style:writing-mode="tb-rl"/></style:default-style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p><draw:rect svg:width="1in" svg:height="1in"><text:p>Across</text:p></draw:rect></text:p></office:text></office:body></office:document-content>"#
    );
    let mut doc = import(&package(&content, Some(&styles))).unwrap();
    let story = |d: &Document| {
        let InlineObject::Shape { story: Some(id), .. } = &d.body[0].as_para().unwrap().objects[0] else { panic!("missing text shape") };
        *id
    };
    let id = story(&doc);
    assert_eq!(doc.parts[&id].body.vert, TextVert::Vert);
    doc.parts.get_mut(&id).unwrap().body.vert = TextVert::Horz;
    let saved = export(&doc).unwrap();
    assert!(crate::text::tests::styles_of(&saved).contains(r#"style:writing-mode="tb-rl""#));
    let reopened = import(&saved).unwrap();
    assert_eq!(reopened.parts[&story(&reopened)].body.vert, TextVert::Horz);
}

#[test]
fn editing_text_direction_preserves_inherited_vertical_alignment() {
    use craft_wordmodel::props::VAlign;
    let styles = r#"<style:style style:name="Centered" style:family="graphic"><style:graphic-properties draw:textarea-vertical-align="middle"/></style:style><style:style style:name="Child" style:family="graphic" style:parent-style-name="Centered"/>"#;
    for shape in [
        r#"<draw:frame draw:style-name="Child"><draw:text-box><text:p>Text</text:p></draw:text-box></draw:frame>"#,
        r#"<draw:rect draw:style-name="Child"><text:p>Text</text:p></draw:rect>"#,
    ] {
        let mut doc = open(styles, &format!("<text:p>{shape}</text:p>"));
        let body = &mut doc.parts.values_mut().next().unwrap().body;
        body.vert = TextVert::Vert;
        let back = import(&export(&doc).unwrap()).unwrap();
        let body = &back.parts.values().next().unwrap().body;
        assert_eq!((body.vert, body.anchor), (TextVert::Vert, VAlign::Center));
    }
}
