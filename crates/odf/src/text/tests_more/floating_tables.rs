//! Floating tables: written alone in the text box of a frame that sits
//! where the table does (ODF 1.3 §10.4.3), and read back from it.

use crate::text::tests::{NS_T, content_of, export_model, package};
use crate::text::{export, import};
use craft_wordmodel::para::{Anchor, FloatAlign, InlineObject, ShapeKind};
use craft_wordmodel::props::{CharProps, TableFloat};
use craft_wordmodel::{Block, Document, Paragraph, PartKind, Revision, RevisionKind, Table};
use std::sync::Arc;

const NS_D: &str =
    r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0""#;

fn para(text: &str) -> Arc<Block> {
    Arc::new(Block::Para(Paragraph::with_text(text, CharProps::default())))
}

/// A table 200 points wide floating at `float`, `name` in its first cell.
fn floating(name: &str, float: TableFloat) -> Table {
    let mut t = Table::new(2, 2, 200.0);
    t.props.float = Some(float);
    t.props.width = Some(200.0);
    t.rows[0].cells[0].blocks = vec![para(name)];
    t
}

fn doc(blocks: Vec<Arc<Block>>) -> Document {
    let mut d = Document::from_text("");
    d.body = blocks;
    d
}

fn at(x: f32, y: f32) -> TableFloat {
    TableFloat { x, y, v_rel: Anchor::Paragraph, dist: [9.0, 2.0, 7.0, 3.0], overlap: true, ..Default::default() }
}

/// What each block is: `T` a table in the text, `F` a floating one, else a paragraph's text.
fn outline(blocks: &[Arc<Block>]) -> Vec<String> {
    let name = |t: &Table| t.rows[0].cells[0].blocks[0].as_para().map(|p| p.text.to_string()).unwrap_or_default();
    blocks
        .iter()
        .map(|b| match &**b {
            Block::Para(p) => p.text.to_string(),
            Block::Table(t) if t.props.float.is_some() => format!("F:{}", name(t)),
            Block::Table(t) => format!("T:{}", name(t)),
        })
        .collect()
}

fn only_float(d: &Document) -> &Table {
    d.body.iter().find_map(|b| b.as_table()).filter(|t| t.props.float.is_some()).expect("a floating table")
}

fn assert_close(a: &TableFloat, b: &TableFloat) {
    let kind = |f: &TableFloat| (f.h_rel, f.v_rel, f.h_align, f.v_align, f.overlap);
    assert_eq!(kind(a), kind(b));
    let numbers = |f: &TableFloat| [f.x, f.y, f.dist[0], f.dist[1], f.dist[2], f.dist[3]];
    assert!(numbers(a).iter().zip(numbers(b)).all(|(a, b)| (a - b).abs() < 0.02), "{a:?} {b:?}");
}

#[test]
fn a_floating_table_keeps_its_place_and_width() {
    use FloatAlign::{Center, End, Inside, Outside, Start};
    let across = [(None, 31.5), (None, -12.0), (Some(Start), 0.0), (Some(Center), 0.0), (Some(End), 0.0), (Some(Inside), 0.0), (Some(Outside), 0.0)];
    let down = [(None, 0.0), (None, 40.25), (Some(Start), 0.0), (Some(Center), 0.0), (Some(End), 0.0)];
    let mut places = Vec::new();
    for h_rel in [Anchor::Column, Anchor::Margin, Anchor::Page] {
        for v_rel in [Anchor::Paragraph, Anchor::Margin, Anchor::Page] {
            for (h_align, x) in across {
                for (v_align, y) in down {
                    places.push(TableFloat { h_rel, v_rel, h_align, v_align, overlap: places.len() % 2 == 0, ..at(x, y) });
                }
            }
        }
    }
    let blocks = places.iter().enumerate().flat_map(|(i, f)| [Arc::new(Block::Table(floating(&format!("t{i}"), *f))), para("after")]).collect();
    let d = doc(blocks);
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(outline(&back.body), outline(&d.body));
    for (t, place) in back.body.iter().filter_map(|b| b.as_table()).zip(&places) {
        assert_close(&t.props.float.unwrap(), place);
        assert!((t.grid.iter().sum::<f32>() - 200.0).abs() < 0.1 && t.props.width == Some(200.0) && t.props.width_pct.is_none(), "{:?}", t.props);
    }
}

/// ODF has no vertical inside and outside: the top and the bottom.
#[test]
fn a_vertical_inside_or_outside_becomes_the_top_or_the_bottom() {
    for (side, edge) in [(FloatAlign::Inside, FloatAlign::Start), (FloatAlign::Outside, FloatAlign::End)] {
        let d = doc(vec![Arc::new(Block::Table(floating("t", TableFloat { v_align: Some(side), ..at(0.0, 0.0) }))), para("after")]);
        assert_eq!(only_float(&import(&export(&d).unwrap()).unwrap()).props.float.unwrap().v_align, Some(edge));
    }
}

#[test]
fn a_floating_tables_other_settings_stay() {
    for (width_pct, bidi_visual) in [(None, false), (Some(40.0), false), (None, true), (Some(100.0), true)] {
        let mut t = floating("t", at(5.0, 6.0));
        (t.props.width_pct, t.props.bidi_visual) = (width_pct, bidi_visual);
        let back = import(&export(&doc(vec![Arc::new(Block::Table(t)), para("after")])).unwrap()).unwrap();
        let props = &only_float(&back).props;
        assert_eq!((props.width_pct, props.bidi_visual, props.align), (width_pct, bidi_visual, None));
        assert_eq!(props.width.is_some(), width_pct.is_none(), "one width, not two");
    }
}

#[test]
fn a_floating_table_goes_with_the_paragraph_after_it() {
    let float = |name: &str| Arc::new(Block::Table(floating(name, at(5.0, 6.0))));
    let inline = || {
        let mut t = floating("in the text", at(0.0, 0.0));
        t.props.float = None;
        Arc::new(Block::Table(t))
    };
    let heading = || {
        let mut p = Paragraph::with_text("Heading", CharProps::default());
        p.props.style = Some("Heading1".into());
        p.props.page_break_before = Some(true);
        Arc::new(Block::Para(p))
    };
    // Beside each other and before a heading that starts a page: no paragraph is added.
    let d = doc(vec![para("before"), float("a"), float("b"), heading(), para("end")]);
    let bytes = export(&d).unwrap();
    let back = import(&bytes).unwrap();
    assert_eq!(outline(&back.body), ["before", "F:a", "F:b", "Heading", "end"]);
    let p = back.body[3].as_para().unwrap();
    assert_eq!((p.props.style.as_deref(), p.props.page_break_before), (Some("Heading1"), Some(true)));
    // Before a table in the text, which can't anchor a frame: an empty one is.
    let d = doc(vec![float("a"), inline(), para("end")]);
    assert_eq!(outline(&import(&export(&d).unwrap()).unwrap().body), ["F:a", "", "T:in the text", "end"]);
}

#[test]
fn tables_float_in_cells_and_headers() {
    let mut outer = Table::new(1, 1, 400.0);
    let inner = floating("inner", at(5.0, 6.0));
    outer.rows[0].cells[0].blocks = vec![Arc::new(Block::Table(inner)), para("in the cell")];
    let mut d = doc(vec![Arc::new(Block::Table(outer)), para("end")]);
    let id = d.add_part(PartKind::Header, vec![Arc::new(Block::Table(floating("header", at(7.0, 8.0)))), para("in the header")]);
    d.last_section.headers.default = Some(id);
    let back = import(&export(&d).unwrap()).unwrap();
    let cell = &back.body[0].as_table().unwrap().rows[0].cells[0];
    assert_eq!(outline(&cell.blocks), ["F:inner", "in the cell"]);
    let header = &back.parts[&back.last_section.headers.default.unwrap()];
    assert_eq!(outline(&header.blocks), ["F:header", "in the header"]);
}

/// Put into a document read from a file, whose other markup is written as it was: before each of
/// its blocks, among them list items and an index, and after the last.
#[test]
fn a_floating_table_can_be_put_anywhere_in_a_document() {
    let body = r#"<text:p>one</text:p><text:list text:style-name="L"><text:list-item><text:p>first</text:p></text:list-item><text:list-item><text:p>second</text:p></text:list-item></text:list><text:table-of-content text:name="Contents1"><text:table-of-content-source text:outline-level="1"/><text:index-body><text:p>entry</text:p></text:index-body></text:table-of-content><text:section text:name="S"><text:p>in a section</text:p></text:section><text:p>last</text:p>"#;
    let content =
        format!(r#"<office:document-content {NS_T}><office:body><office:text>{body}</office:text></office:body></office:document-content>"#);
    let d = import(&package(&content, None)).unwrap();
    let names = outline(&d.body);
    assert_eq!(names.len(), 6, "{names:?}");
    for i in 0..=names.len() {
        let mut d = d.clone();
        d.body.insert(i, Arc::new(Block::Table(floating("t", at(5.0, 6.0)))));
        let back = import(&export(&d).unwrap()).unwrap();
        let (mut found, mut want) = (outline(&back.body), names.clone());
        want.insert(i, "F:t".into());
        // The one paragraph that may be new is the table's own.
        if found.len() > want.len() {
            assert_eq!(found.remove(i + 1), "", "at {i}");
        }
        assert_eq!(found, want);
        let numbered = |d: &Document| d.body.iter().filter_map(|b| b.as_para()).filter(|p| p.props.numbering.is_some()).count();
        assert_eq!(numbered(&back), numbered(&d), "at {i}");
    }
}

/// The tracked changes of the paragraph a table floats at stay with its text.
#[test]
fn a_table_floats_at_a_paragraph_with_tracked_changes() {
    let mark = |kind| Revision { kind, author: "Ada".into(), date: "2026-11-01T11:29:13Z".into(), ..Default::default() };
    let mut d = doc(vec![Arc::new(Block::Table(floating("t", at(5.0, 6.0))))]);
    d.revisions = vec![mark(RevisionKind::Insert), mark(RevisionKind::Delete)];
    let mut p = Paragraph::with_text("added", CharProps { ins: Some(0), ..Default::default() });
    p.push_text(" removed", &CharProps { del: Some(1), ..Default::default() });
    p.push_text(" kept", &CharProps::default());
    d.body.push(Arc::new(Block::Para(p)));
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(outline(&back.body), ["F:t", "added removed kept"]);
    let p = back.body[1].as_para().unwrap();
    let changes = p.runs.iter().map(|r| (r.props.ins.is_some(), r.props.del.is_some())).collect::<Vec<_>>();
    assert_eq!(changes, [(true, false), (false, true), (false, false)]);
}

/// A frame's text isn't read inside a note's or another frame's: the table stays, in the text.
#[test]
fn a_floating_table_in_another_floating_table_is_not_lost() {
    let mut outer = floating("outer", at(5.0, 6.0));
    outer.rows[1].cells[1].blocks = vec![Arc::new(Block::Table(floating("inner", at(1.0, 2.0)))), para("in the cell")];
    let back = import(&export(&doc(vec![Arc::new(Block::Table(outer)), para("end")])).unwrap()).unwrap();
    assert_eq!(outline(&only_float(&back).rows[1].cells[1].blocks), ["T:inner", "in the cell"]);
}

const TABLE: &str = r#"<table:table table:style-name="T"><table:table-column table:style-name="C" table:number-columns-repeated="2"/><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row></table:table>"#;

/// A two-inch frame of properties `graphic` and attributes `attrs` holding `inner`, in the second
/// of three paragraphs, as another program writes it.
fn framed(graphic: &str, attrs: &str, inner: &str) -> Vec<u8> {
    let border = if graphic.contains("fo:border") { "" } else { r#"fo:border="none""# };
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D} xmlns:loext="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0"><office:automatic-styles><style:style style:name="T" style:family="table"><style:table-properties style:width="2in" table:align="left"/></style:style><style:style style:name="Low" style:family="table-row"><style:table-row-properties style:row-height="5pt"/></style:style><style:style style:name="Ruled" style:family="paragraph"><style:paragraph-properties fo:border-bottom="1pt solid #000000"/></style:style><style:style style:name="Above" style:family="paragraph"><style:paragraph-properties fo:margin-top="0.2in"/></style:style><style:style style:name="Below" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.2in"/></style:style><style:style style:name="Indented" style:family="paragraph"><style:paragraph-properties fo:margin-left="0.5in"/></style:style><style:style style:name="C" style:family="table-column"><style:table-column-properties style:column-width="1in"/></style:style><style:style style:name="fr1" style:family="graphic"><style:graphic-properties fo:margin-left="0.125in" fo:margin-right="0.0694in" style:wrap="parallel" style:vertical-pos="from-top" style:vertical-rel="paragraph" style:horizontal-pos="from-left" style:horizontal-rel="page" fo:padding="0in" {border} {graphic}/></style:style></office:automatic-styles><office:body><office:text><text:p>before</text:p><text:p>The <draw:frame draw:style-name="fr1" draw:name="Frame1" svg:x="2in" svg:y="0.25in" svg:width="2in" loext:may-break-between-pages="true" {attrs}>{inner}</draw:frame>anchor.</text:p><text:p>end</text:p></office:text></office:body></office:document-content>"#
    );
    package(&content, None)
}

const ANCHOR: &str = r#"text:anchor-type="paragraph""#;

fn text_box(inner: &str) -> String {
    format!(r#"<draw:text-box fo:min-height="0in">{inner}</draw:text-box>"#)
}

#[test]
fn a_frame_holding_only_a_table_opens_as_a_floating_table() {
    for inner in [TABLE.to_string(), format!("{TABLE}<text:p/>")] {
        for overlap in ["true", "false"] {
            let d = import(&framed(&format!(r#"loext:allow-overlap="{overlap}""#), ANCHOR, &text_box(&inner))).unwrap();
            assert_eq!(outline(&d.body), ["before", "F:a", "The anchor.", "end"]);
            let want = TableFloat { h_rel: Anchor::Page, dist: [9.0, 0.0, 5.0, 0.0], overlap: overlap == "true", ..at(144.0, 18.0) };
            assert_close(&only_float(&d).props.float.unwrap(), &want);
            assert_eq!(only_float(&d).props.width, Some(144.0));
        }
    }
}

/// What a floating table can't be or keep leaves the frame the text box it is.
#[test]
fn a_frame_with_more_than_a_table_stays_a_text_box() {
    let alone = text_box(TABLE);
    let beside = |text: &str| text_box(&format!("{TABLE}<text:p>{text}</text:p>"));
    let fixed = format!("<draw:text-box>{TABLE}</draw:text-box>");
    let before = |style: &str| text_box(&format!(r#"{TABLE}<text:p text:style-name="{style}"/>"#));
    let low = alone.replace("<table:table-row>", r#"<table:table-row table:style-name="Low">"#);
    let cases = [
        ("more text", "", ANCHOR, beside("more")),
        ("two tables", "", ANCHOR, text_box(&format!("{TABLE}{TABLE}"))),
        ("a border", r##"fo:border="1pt solid #ff0000""##, ANCHOR, alone.clone()),
        ("a border below", r##"fo:border-bottom="1pt solid #ff0000""##, ANCHOR, alone.clone()),
        ("a border at the right", r##"fo:border-right="1pt solid #ff0000""##, ANCHOR, alone.clone()),
        ("a line after the table", "", ANCHOR, before("Ruled")),
        ("space above the last paragraph", "", ANCHOR, before("Above")),
        ("space below the last paragraph", "", ANCHOR, before("Below")),
        ("room below a low row", "", ANCHOR, low.replace(r#""0in""#, r#""10pt""#)),
        ("a fill", r##"draw:fill="solid" draw:fill-color="#ffff00""##, ANCHOR, alone.clone()),
        ("padding", r#"fo:padding-left="0.1in""#, ANCHOR, alone.clone()),
        ("a description", "", ANCHOR, format!("{alone}<svg:desc>Sales</svg:desc>")),
        ("a height of its own", "", r#"text:anchor-type="paragraph" svg:height="3in""#, fixed),
        ("room below the table", "", ANCHOR, alone.replace(r#""0in""#, r#""2in""#)),
        ("in line", "", r#"text:anchor-type="as-char""#, alone.clone()),
        ("on a page", "", r#"text:anchor-type="page" text:anchor-page-number="2""#, alone.clone()),
        ("turned", "", r#"text:anchor-type="paragraph" draw:transform="rotate (0.5) translate (1in 1in)""#, alone),
    ];
    for (what, graphic, attrs, inner) in cases {
        let d = import(&framed(graphic, attrs, &inner)).unwrap();
        assert!(d.body.iter().all(|b| b.as_table().is_none()), "{what}");
        let boxes = d.body[1].as_para().unwrap().objects.iter().filter_map(|o| match o {
            InlineObject::Shape { kind: ShapeKind::TextBox, story: Some(id), .. } => Some(&d.parts[id]),
            _ => None,
        });
        assert_eq!(boxes.filter(|p| p.blocks.iter().any(|b| b.as_table().is_some())).count(), 1, "{what}");
    }
}

/// A frame placed from its paragraph's text area, indents left out, holds a floating table too.
#[test]
fn a_frame_placed_from_the_paragraphs_text_area_opens_as_a_floating_table() {
    let content = content_of(&framed("", ANCHOR, &text_box(TABLE)));
    let content = content.replace(r#"horizontal-rel="page""#, r#"horizontal-rel="paragraph-content""#);
    let d = import(&package(&content, None)).unwrap();
    assert_eq!(only_float(&d).props.float.map(|f| f.h_rel), Some(Anchor::Column));
    // An indent moves that area away from the column a floating table is placed from.
    let indented = |start: &str| content.replace("<text:p>The ", &format!("{start}The "));
    let styled = |name: &str| indented(&format!(r#"<text:p text:style-name="{name}">"#));
    let listed = |before: &str| {
        let item = indented(&format!(r#"<text:list><text:list-item>{before}<text:p>"#));
        item.replace("anchor.</text:p>", "anchor.</text:p></text:list-item></text:list>")
    };
    for (what, content, floats) in [
        ("its own indent", styled("Indented"), false),
        ("its style's", styled("Quote"), false),
        ("its style's parent's", styled("Inner_20_quote"), false),
        ("its style's, taken back", styled("Flush"), true),
        ("a list item's", listed(""), false),
        ("a list item's, in its second paragraph", listed("<text:p>first</text:p>"), false),
    ] {
        let d = import(&package(&content, Some(&common_styles()))).unwrap();
        assert_eq!(d.body.iter().any(|b| b.as_table().is_some()), floats, "{what}");
    }
}

/// Common styles: two with an indent, one whose child takes it back, and the space every paragraph has below it.
fn common_styles() -> String {
    let style = |name: &str, parent: &str, props: &str| {
        format!(
            r#"<style:style style:name="{name}" style:family="paragraph" style:parent-style-name="{parent}"><style:paragraph-properties {props}/></style:style>"#
        )
    };
    let styles = [
        r#"<style:style style:name="Standard" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="8pt"/></style:style>"#
            .to_string(),
        style("Quote", "Standard", r#"fo:margin-left="0.5in""#),
        style("Inner_20_quote", "Quote", r#"fo:text-align="end""#),
        style("Flush", "Quote", r#"fo:margin-left="0in""#),
        style("Frame_20_contents", "Standard", r#"fo:text-align="end""#),
        style("Roomy", "Standard", r#"fo:margin-bottom="30pt""#),
    ];
    format!(r#"<office:document-styles {NS_T}><office:styles>{}</office:styles></office:document-styles>"#, styles.concat())
}

/// The empty paragraph after the table keeps the frame a text box only for space the document's other paragraphs don't have.
#[test]
fn the_documents_own_paragraph_spacing_does_not_stop_a_floating_table() {
    for (style, floats) in [("Standard", true), ("Frame_20_contents", true), ("Roomy", false), ("Below", false)] {
        let inner = text_box(&format!(r#"{TABLE}<text:p text:style-name="{style}"/>"#));
        let content = content_of(&framed("", ANCHOR, &inner));
        let d = import(&package(&content, Some(&common_styles()))).unwrap();
        assert_eq!(d.body.iter().any(|b| b.as_table().is_some()), floats, "{style}");
    }
}

/// A frame in a link stays the text box it is, and a save keeps the link around it.
#[test]
fn a_linked_frame_keeps_its_link() {
    let link = r#"<draw:a xlink:type="simple" xlink:href="https://example.org/"><draw:frame"#;
    let content = content_of(&framed("", ANCHOR, &text_box(TABLE))).replace("<draw:frame", link).replace("</draw:frame>", "</draw:frame></draw:a>");
    let d = import(&package(&content, None)).unwrap();
    assert_eq!(outline(&d.body).len(), 3, "no floating table");
    assert!(content_of(&export(&d).unwrap()).contains(link));
}

/// A frame's text is read without these, so a table with one of them stays in line, where it keeps it.
#[test]
fn a_floating_table_loses_no_note_comment_or_text_box() {
    let note = r#"<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>story</text:p></text:note-body></text:note>"#;
    let comment = "<office:annotation><text:p>story</text:p></office:annotation>";
    let boxed = r#"<draw:frame text:anchor-type="as-char" svg:width="1in"><draw:text-box fo:min-height="1in"><text:p>story</text:p></draw:text-box></draw:frame>"#;
    for story in [note, comment, boxed] {
        let table = |cell: &str| TABLE.replace("<text:p>a</text:p>", &format!("<text:p>a</text:p>{cell}"));
        for cell in [format!("<text:p>b{story}</text:p>"), table(&format!("<text:p>b{story}</text:p>"))] {
            let content = format!(
                r#"<office:document-content {NS_T} {NS_D}><office:body><office:text>{}<text:p>end</text:p></office:text></office:body></office:document-content>"#,
                table(&cell)
            );
            let mut d = import(&package(&content, None)).unwrap();
            let Block::Table(t) = Arc::make_mut(&mut d.body[0]) else { panic!("a table first") };
            t.props.float = Some(at(10.0, 10.0));
            let kept = import(&export_model(&d).unwrap()).unwrap();
            let stories = |d: &Document| {
                d.parts.values().filter(|p| p.blocks.iter().any(|b| b.as_para().is_some_and(|p| p.text.to_string().contains("story")))).count()
            };
            assert_eq!((stories(&d), stories(&kept)), (1, 1), "{story}");
        }
    }
}

/// A text box with no text of its own stays in a floating table's cell.
#[test]
fn a_floating_table_loses_no_empty_text_box() {
    let boxed = r#"<draw:frame text:anchor-type="as-char" svg:width="1in"><draw:text-box fo:min-height="1in"/></draw:frame>"#;
    let table = TABLE.replace("<text:p>b</text:p>", &format!("<text:p>b{boxed}</text:p>"));
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:body><office:text>{table}<text:p>end</text:p></office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&content, None)).unwrap();
    let boxes = |d: &Document| {
        let table = d.body[0].as_table().expect("a table first");
        let objects = table.rows[0].cells[1].blocks.iter().filter_map(|b| b.as_para()).flat_map(|p| &p.objects);
        objects.filter(|o| matches!(o, InlineObject::Shape { kind: ShapeKind::TextBox, .. })).count()
    };
    assert_eq!(boxes(&d), 1);
    let Block::Table(t) = Arc::make_mut(&mut d.body[0]) else { panic!("a table first") };
    t.props.float = Some(at(10.0, 10.0));
    let Block::Para(p) = Arc::make_mut(&mut t.rows[0].cells[1].blocks[0]) else { panic!("a paragraph") };
    for o in &mut p.objects {
        let InlineObject::Shape { story, .. } = o else { panic!("a text box") };
        *story = None;
    }
    assert_eq!(boxes(&import(&export_model(&d).unwrap()).unwrap()), 1);
}

/// A table narrower than its frame stands elsewhere than the frame's edge, with room beside it.
#[test]
fn a_table_narrower_than_its_frame_stays_in_a_text_box() {
    let narrow =
        text_box(&TABLE.replace(r#"table:number-columns-repeated="2""#, "").replace("<table:table-cell><text:p>b</text:p></table:table-cell>", ""));
    assert_eq!(outline(&import(&framed("", ANCHOR, &narrow)).unwrap().body).len(), 3);
}

#[test]
fn an_unedited_floating_table_is_saved_as_it_was_read() {
    // What the model has no place for shows whether the markup is the file's own.
    let table = TABLE.replace("<table:table ", r#"<table:table table:protected="true" "#);
    let bytes = framed(r#"style:shadow="none""#, ANCHOR, &text_box(&table));
    let d = import(&bytes).unwrap();
    let frame = |xml: &str| xml[xml.find("<draw:frame").expect("a frame")..xml.find("</draw:frame>").unwrap()].to_string();
    let saved = content_of(&export(&d).unwrap());
    assert_eq!(frame(&saved), frame(&content_of(&bytes)));
    assert_eq!(saved.matches("<draw:frame").count(), 1);
    assert_eq!(outline(&import(&export(&d).unwrap()).unwrap().body), outline(&d.body));

    // Without the table its paragraph doesn't bring it back; without the paragraph the table stays.
    let without = |i: usize| {
        let mut d = d.clone();
        d.body.remove(i);
        import(&export(&d).unwrap()).unwrap()
    };
    assert_eq!(outline(&without(1).body), ["before", "The anchor.", "end"]);
    assert_eq!(outline(&without(2).body), ["before", "F:a", "end"]);

    // Moved, it stands where it was moved to.
    let mut moved = d.clone();
    if let Block::Table(t) = Arc::make_mut(&mut moved.body[1]) {
        t.props.float.as_mut().unwrap().x = 10.0;
    }
    let back = import(&export(&moved).unwrap()).unwrap();
    assert!((only_float(&back).props.float.unwrap().x - 10.0).abs() < 0.02);
    assert_eq!(outline(&back.body), outline(&d.body));
}

#[test]
fn a_floating_table_saved_twice_stays_the_same() {
    let d = import(&framed("", ANCHOR, &text_box(TABLE))).unwrap();
    let once = import(&export_model(&d).unwrap()).unwrap();
    let twice = import(&export_model(&once).unwrap()).unwrap();
    assert_eq!(outline(&once.body), outline(&d.body));
    assert_eq!(only_float(&twice).props, only_float(&once).props);
}

/// A table as wide as its frame whatever its columns say (`style:rel-width`), in a frame half the
/// text's width.
#[test]
fn a_table_that_fills_its_frame_has_the_frames_share() {
    let table = TABLE.replace(r#""T""#, r#""Full""#);
    let bytes = framed("", r#"text:anchor-type="paragraph" style:rel-width="50%""#, &text_box(&table));
    let full =
        r#"<style:style style:name="Full" style:family="table"><style:table-properties style:rel-width="100%" table:align="left"/></style:style>"#;
    let content = content_of(&bytes)
        .replace("</office:automatic-styles>", &format!("{full}</office:automatic-styles>"))
        .replace("column-width=\"1in\"", "column-width=\"3in\"");
    let d = import(&package(&content, None)).unwrap();
    let t = only_float(&d);
    assert_eq!((t.props.width, t.props.width_pct), (None, Some(50.0)));
    assert!((t.grid.iter().sum::<f32>() - 144.0).abs() < 0.1, "{:?}", t.grid);
}

/// One aligned at the foot of the page has no room to go on from: some programs never finish
/// laying out a frame there that may break.
#[test]
fn a_floating_table_may_break_between_pages_but_at_their_foot() {
    let may_break = |v_rel, v_align| {
        let float = TableFloat { v_rel, v_align, ..at(1.0, 2.0) };
        let d = doc(vec![Arc::new(Block::Table(floating("t", float))), para("after")]);
        content_of(&export(&d).unwrap()).contains(r#"loext:may-break-between-pages="true""#)
    };
    for v_rel in [Anchor::Paragraph, Anchor::Margin, Anchor::Page] {
        assert!([None, Some(FloatAlign::Start), Some(FloatAlign::Center)].iter().all(|a| may_break(v_rel, *a)));
        assert_eq!(may_break(v_rel, Some(FloatAlign::End)), v_rel == Anchor::Paragraph);
    }
}
