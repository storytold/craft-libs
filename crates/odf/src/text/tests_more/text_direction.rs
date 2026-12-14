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
fn paragraph_direction_is_written_as_a_writing_mode() {
    use craft_wordmodel::{Path, StoryRef, props::ParagraphTextDirection::*};
    let mut doc = Document::from_text("up\ndown\nleft\nplain");
    for (i, dir) in [BtLrV, TbRl, TbLrV, LrTb].into_iter().enumerate() {
        doc.para_mut(StoryRef::Body, &Path::top(i)).unwrap().props.text_direction = Some(dir);
    }
    let bytes = export_model(&doc).unwrap();
    let xml = content_of(&bytes);
    let back = import(&bytes).unwrap();
    let turns: Vec<_> =
        back.body.iter().filter_map(|b| b.as_para()).map(|p| back.styles.resolve_para(&p.props).text_direction.map(|dir| dir.turn())).collect();
    assert_eq!(turns, [Some(TextDirection::Up), Some(TextDirection::Down), Some(TextDirection::DownLeftToRight), Some(TextDirection::Horizontal)]);
    for attr in [r#"loext:writing-mode="bt-lr""#, r#"style:writing-mode="tb-rl""#, r#"style:writing-mode="tb-lr""#] {
        assert!(xml.contains(attr), "{xml}");
    }
}

#[test]
fn vertical_paragraph_keeps_bidi() {
    use craft_wordmodel::{Path, StoryRef, props::ParagraphTextDirection::*};
    let mut doc = Document::from_text("up\ndown\nleft\nrtl\nvertical");
    for (i, dir) in [Some(BtLrV), Some(TbRl), Some(TbLrV), None, Some(BtLrV)].into_iter().enumerate() {
        let props = &mut doc.para_mut(StoryRef::Body, &Path::top(i)).unwrap().props;
        props.text_direction = dir;
        props.bidi = Some(i != 4);
    }
    let back = import(&export_model(&doc).unwrap()).unwrap();
    let result: Vec<_> = back
        .body
        .iter()
        .filter_map(|b| b.as_para())
        .map(|p| {
            let r = back.styles.resolve_para(&p.props);
            (r.bidi, r.text_direction.map(|d| d.turn()).unwrap_or_default())
        })
        .collect();
    use TextDirection::*;
    assert_eq!(result, [(true, Up), (true, Down), (true, DownLeftToRight), (true, Horizontal), (false, Up)]);
}

/// The direction each body paragraph resolves to, and the one its style alone gives (what a
/// new paragraph assigned that style gets).
fn para_turns(d: &Document) -> Vec<(Option<TextDirection>, Option<TextDirection>)> {
    d.body
        .iter()
        .filter_map(|b| b.as_para())
        .map(|p| {
            let style = craft_wordmodel::props::ParaProps { style: p.props.style.clone(), ..Default::default() };
            (d.styles.resolve_para(&p.props).text_direction.map(|t| t.turn()), d.styles.resolve_para(&style).text_direction.map(|t| t.turn()))
        })
        .collect()
}

fn with_styles(common: &str, auto: &str, body: &str) -> Document {
    let styles = format!(
        r#"<office:document-styles {NS_T} {NS_D}><office:styles><style:style style:name="Standard" style:family="paragraph" style:class="text"/>{common}</office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
    );
    import(&package(&content, Some(&styles))).unwrap()
}

/// A custom style's vertical writing mode is the style's, not only its paragraphs': saved from
/// the model, it is still the style's, so a paragraph given the style later runs vertically too.
/// A custom style based on it that turns back across stays across.
#[test]
fn a_custom_styles_writing_mode_is_saved_with_the_style() {
    let common = r#"<style:style style:name="Vertical" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties style:writing-mode="tb-rl"/></style:style><style:style style:name="Across" style:family="paragraph" style:parent-style-name="Vertical"><style:paragraph-properties style:writing-mode="lr-tb"/></style:style><style:style style:name="Upward" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties loext:writing-mode="bt-lr"/></style:style>"#;
    let body =
        r#"<text:p text:style-name="Vertical">v</text:p><text:p text:style-name="Across">a</text:p><text:p text:style-name="Upward">u</text:p>"#;
    let d = with_styles(common, "", body);
    use TextDirection::*;
    let want = [(Some(Down), Some(Down)), (Some(Horizontal), Some(Horizontal)), (Some(Up), Some(Up))];
    assert_eq!(para_turns(&d), want);
    for saved in [export(&d).unwrap(), export_model(&d).unwrap()] {
        assert_eq!(para_turns(&import(&saved).unwrap()), want, "{}", crate::text::tests::styles_of(&saved));
    }
}

/// A heading style's writing mode (`Heading_20_1`) is the heading's: it opens vertical, and a
/// nearer automatic style that turns it back across wins. Both survive saving from the model.
#[test]
fn a_heading_styles_writing_mode_reaches_its_headings() {
    let common = r#"<style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph" style:parent-style-name="Standard" style:default-outline-level="1"><style:paragraph-properties style:writing-mode="tb-rl"/></style:style>"#;
    let auto = r#"<style:style style:name="P1" style:family="paragraph" style:parent-style-name="Heading_20_1"><style:paragraph-properties style:writing-mode="lr-tb"/></style:style>"#;
    let body =
        r#"<text:h text:style-name="Heading_20_1" text:outline-level="1">v</text:h><text:h text:style-name="P1" text:outline-level="1">a</text:h>"#;
    let d = with_styles(common, auto, body);
    use TextDirection::*;
    let want = [(Some(Down), Some(Down)), (Some(Horizontal), Some(Down))];
    assert_eq!(para_turns(&d), want);
    for saved in [export(&d).unwrap(), export_model(&d).unwrap()] {
        assert_eq!(para_turns(&import(&saved).unwrap()), want, "{}", crate::text::tests::styles_of(&saved));
    }
}

/// A left-to-right paragraph under a right-to-left heading style stays left to right, in the
/// file and saved from the model.
#[test]
fn a_left_to_right_override_of_a_right_to_left_heading_style_is_kept() {
    let common = r#"<style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph" style:parent-style-name="Standard" style:default-outline-level="1"><style:paragraph-properties style:writing-mode="rl-tb"/></style:style>"#;
    let auto = r#"<style:style style:name="P1" style:family="paragraph" style:parent-style-name="Heading_20_1"><style:paragraph-properties style:writing-mode="lr-tb"/></style:style>"#;
    let body =
        r#"<text:h text:style-name="Heading_20_1" text:outline-level="1">r</text:h><text:h text:style-name="P1" text:outline-level="1">l</text:h>"#;
    let bidis = |d: &Document| d.body.iter().filter_map(|b| b.as_para()).map(|p| d.styles.resolve_para(&p.props).bidi).collect::<Vec<_>>();
    let d = with_styles(common, auto, body);
    assert_eq!(bidis(&d), [true, false]);
    for saved in [export(&d).unwrap(), export_model(&d).unwrap()] {
        assert_eq!(bidis(&import(&saved).unwrap()), [true, false], "{}", crate::text::tests::styles_of(&saved));
    }
}

/// A model whose paragraph says only `bidi: Some(false)` under a right-to-left heading style, with
/// no text direction of its own, is still written left to right.
#[test]
fn a_bidi_only_left_to_right_override_of_a_right_to_left_heading_style_is_written() {
    use craft_wordmodel::{Path, StoryRef};
    let common = r#"<style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph" style:parent-style-name="Standard" style:default-outline-level="1"><style:paragraph-properties style:writing-mode="rl-tb"/></style:style>"#;
    let body = r#"<text:h text:style-name="Heading_20_1" text:outline-level="1">r</text:h><text:h text:style-name="Heading_20_1" text:outline-level="1">l</text:h>"#;
    let mut d = with_styles(common, "", body);
    for (i, bidi) in [(0, None), (1, Some(false))] {
        let props = &mut d.para_mut(StoryRef::Body, &Path::top(i)).unwrap().props;
        props.text_direction = None;
        props.bidi = bidi;
    }
    let bidis = |d: &Document| d.body.iter().filter_map(|b| b.as_para()).map(|p| d.styles.resolve_para(&p.props).bidi).collect::<Vec<_>>();
    assert_eq!(bidis(&d), [true, false]);
    let saved = export_model(&d).unwrap();
    assert_eq!(bidis(&import(&saved).unwrap()), [true, false], "{}", crate::text::tests::styles_of(&saved));
}
