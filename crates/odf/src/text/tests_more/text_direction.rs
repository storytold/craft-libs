//! Turned text (ODF 1.3 §20.404 `style:writing-mode`, and LibreOffice's own
//! `loext:writing-mode="bt-lr"` for text running upwards): a table cell's and a text box's text
//! turned down (`tb-rl`, or `tb-lr` with its lines stacking from left to right) or up opens as
//! WordCraft's cell text direction and text box direction, and is written back the same way.

use crate::text::tests::{NS_T, content_of, export_model, package};
use crate::text::{export, import};
use craft_wordmodel::Document;
use craft_wordmodel::para::InlineObject;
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
            InlineObject::Shape { story: Some(id), .. } => d.parts.get(id).map(|p| p.body.vert),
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

/// A drawing shape's direction is in its graphic properties, or in the paragraph properties of
/// the same style.
#[test]
fn turned_text_in_drawing_shapes_opens_and_saves_turned() {
    let shape_style = |n: &str, graphic: &str, paragraph: &str| {
        format!(
            r#"<style:style style:name="{n}" style:family="graphic"><style:graphic-properties {graphic}/><style:paragraph-properties {paragraph}/></style:style>"#
        )
    };
    let styles = [
        shape_style("a", r#"loext:writing-mode="tb-rl90""#, ""),
        shape_style("b", r#"loext:writing-mode="bt-lr""#, ""),
        shape_style("c", "", ""),
        shape_style("d", r#"style:writing-mode="lr-tb""#, r#"style:writing-mode="tb-rl""#),
        shape_style("e", r#"style:writing-mode="tb-lr""#, ""),
    ]
    .concat();
    let shapes: String = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|s| {
            format!(
                r#"<draw:custom-shape draw:style-name="{s}" text:anchor-type="paragraph" svg:width="1in" svg:height="2in"><text:p>{s}</text:p><draw:enhanced-geometry draw:type="diamond"/></draw:custom-shape>"#
            )
        })
        .collect();
    let d = open(&styles, &format!("<text:p>{shapes}</text:p>"));
    let want = [TextVert::Vert, TextVert::Vert270, TextVert::Horz, TextVert::Vert, TextVert::VertLeftToRight];
    assert_eq!(box_directions(&d), want);
    let saved = export_model(&d).unwrap();
    assert_eq!(box_directions(&import(&saved).unwrap()), want);
    // Text turned down: LibreOffice needs its own value besides the standard's.
    let xml = content_of(&saved);
    assert!(xml.contains(r#"style:writing-mode="tb-rl" loext:writing-mode="tb-rl90""#), "{xml}");
}

/// A shape whose text runs across in a file whose shapes run up by default.
#[test]
fn a_shape_across_stays_so_over_an_upright_default() {
    let styles = format!(
        r#"<office:document-styles {NS_T} {NS_D}><office:styles><style:default-style style:family="graphic"><style:graphic-properties loext:writing-mode="bt-lr"/></style:default-style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="a" style:family="graphic"><style:graphic-properties style:writing-mode="lr-tb"/></style:style></office:automatic-styles><office:body><office:text><text:p><draw:custom-shape draw:style-name="a" text:anchor-type="paragraph" svg:width="1in" svg:height="2in"><text:p>a</text:p><draw:enhanced-geometry draw:type="diamond"/></draw:custom-shape>Text</text:p></office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&content, Some(&styles))).unwrap();
    assert_eq!(box_directions(&d), [TextVert::Horz]);
    // Edited, so its paragraph is written anew.
    let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!("a paragraph") };
    p.text.push('!');
    p.runs.last_mut().unwrap().len += 1;
    assert_eq!(box_directions(&import(&export(&d).unwrap()).unwrap()), [TextVert::Horz]);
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
