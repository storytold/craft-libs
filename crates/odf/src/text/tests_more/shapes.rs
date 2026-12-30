//! Drawing shapes (ODF 1.3 §10.3: `draw:rect`, `draw:ellipse`, `draw:line`, and
//! `draw:custom-shape` with its `draw:enhanced-geometry` type): opened as WordCraft shapes with
//! their size, placement, fill, line and text, and written back as the same elements.

use crate::text::tests::{NS_T, content_of, package};
use crate::text::{export, import};
use craft_wordmodel::para::{InlineObject, OBJ, ShapeKind, Wrap};
use craft_wordmodel::props::Rgb;
use craft_wordmodel::{Document, Paragraph, para_block};

const NS_D: &str =
    r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0""#;

/// A shape as read: (kind, size, fill, line colour and width, floats, drawn bottom-left to top-right, its text).
type Seen = (ShapeKind, (f32, f32), Option<Rgb>, Option<(Rgb, f32)>, bool, bool, String);

fn shapes(d: &Document) -> Vec<Seen> {
    let mut out = Vec::new();
    for b in d.body.iter() {
        let Some(p) = b.as_para() else { continue };
        for o in &p.objects {
            if let InlineObject::Shape { kind, w, h, fill, stroke, stroke_width, float, story, .. } = o {
                let text = story
                    .and_then(|id| d.parts.get(&id))
                    .map(|part| part.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.clone()).collect::<Vec<_>>().join("|"))
                    .unwrap_or_default();
                let size = ((*w * 10.0).round() / 10.0, (*h * 10.0).round() / 10.0);
                let line = stroke.map(|c| (c, (*stroke_width * 100.0).round() / 100.0));
                out.push((*kind, size, fill.as_ref().map(|f| f.main_color()), line, float.wrap != Wrap::Inline, float.flip_h != float.flip_v, text));
            }
        }
    }
    out
}

fn open() -> Document {
    let styles = format!(
        r##"<office:document-styles {NS_T} {NS_D}><office:styles><style:default-style style:family="graphic"><style:graphic-properties svg:stroke-color="#3465a4" draw:fill-color="#729fcf"/></style:default-style></office:styles></office:document-styles>"##
    );
    let content = format!(
        r##"<office:document-content {NS_T} {NS_D}><office:automatic-styles>
<style:style style:name="gr1" style:family="graphic"><style:graphic-properties svg:stroke-width="0.5pt" svg:stroke-color="#0000ff" draw:fill="solid" draw:fill-color="#ffcc00" draw:opacity="50%"/></style:style>
<style:style style:name="gr2" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#00aa00"/></style:style>
<style:style style:name="gr3" style:family="graphic"><style:graphic-properties svg:stroke-color="#000080" draw:fill-color="#99ccff" style:wrap="parallel" style:horizontal-pos="from-left" style:horizontal-rel="paragraph" style:vertical-pos="from-top" style:vertical-rel="paragraph"/></style:style>
<style:style style:name="gr4" style:family="graphic"><style:graphic-properties svg:stroke-width="2pt" svg:stroke-color="#000000" style:wrap="run-through" style:run-through="background"/></style:style>
<style:style style:name="gr5" style:family="graphic"><style:graphic-properties draw:stroke="none" draw:fill="none"/></style:style>
</office:automatic-styles><office:body><office:text>
<text:p>A <draw:rect text:anchor-type="as-char" draw:style-name="gr1" svg:width="1in" svg:height="0.5in"><text:p/></draw:rect> b <draw:ellipse text:anchor-type="as-char" draw:style-name="gr2" svg:width="0.5in" svg:height="0.5in"/> c.</text:p>
<text:p><draw:custom-shape text:anchor-type="paragraph" draw:style-name="gr3" svg:width="2in" svg:height="1in" svg:x="1in" svg:y="0in"><text:p>Shape text</text:p><draw:enhanced-geometry svg:viewBox="0 0 21600 21600" draw:type="round-rectangle" draw:modifiers="3600"><draw:equation draw:name="f0" draw:formula="45"/></draw:enhanced-geometry></draw:custom-shape>Beside.</text:p>
<text:p><draw:line text:anchor-type="paragraph" draw:style-name="gr4" svg:x1="3in" svg:y1="0in" svg:x2="1in" svg:y2="1in"><text:p/></draw:line><draw:custom-shape text:anchor-type="paragraph" draw:style-name="gr5" svg:width="1in" svg:height="1in"><draw:enhanced-geometry draw:type="ooxml-heart"/></draw:custom-shape><draw:custom-shape text:anchor-type="paragraph" draw:style-name="gr5" svg:width="1in" svg:height="1in"><draw:enhanced-geometry draw:type="mso-spt100" draw:enhanced-path="M 0 0 L 21600 21600 N"/></draw:custom-shape>Under.</text:p>
</office:text></office:body></office:document-content>"##
    );
    import(&package(&content, Some(&styles))).unwrap()
}

#[test]
fn shapes_open_with_their_kind_size_look_and_text() {
    let d = open();
    // A line width no style states (the standard gives none): WordCraft's 0.25 pt.
    let blue = Some((Rgb(0x34, 0x65, 0xa4), 0.25));
    assert_eq!(
        shapes(&d),
        [
            (ShapeKind::Rectangle, (72.0, 36.0), Some(Rgb(255, 204, 0)), Some((Rgb(0, 0, 255), 0.5)), false, false, String::new()),
            // No line stated: the default graphic style's, a hairline.
            (ShapeKind::Ellipse, (36.0, 36.0), Some(Rgb(0, 170, 0)), blue, false, false, String::new()),
            // No fill stated: a solid fill in the style's fill colour.
            (
                ShapeKind::RoundedRectangle,
                (144.0, 72.0),
                Some(Rgb(0x99, 0xcc, 0xff)),
                Some((Rgb(0, 0, 0x80), 0.25)),
                true,
                false,
                "Shape text".into()
            ),
            // From (3in, 0) to (1in, 1in): 2in × 1in, rising from its bottom left.
            (ShapeKind::Line, (144.0, 72.0), None, Some((Rgb(0, 0, 0), 2.0)), true, true, String::new()),
            (ShapeKind::Heart, (72.0, 72.0), None, None, true, false, String::new()),
            // A geometry WordCraft has no shape for: drawn from its own path.
            (ShapeKind::Freeform, (72.0, 72.0), None, None, true, false, String::new()),
        ]
    );
    // The shape's text isn't the paragraph's.
    assert_eq!(d.body[1].as_para().unwrap().text.replace(OBJ, "#"), "#Beside.");
    assert_eq!(d.body[0].as_para().unwrap().text.replace(OBJ, "#"), "A # b # c.");
    // The line starts at its leftmost point.
    let Some(InlineObject::Shape { float, .. }) = d.body[2].as_para().unwrap().objects.first() else { panic!() };
    assert_eq!((float.x, float.y), (72.0, 0.0));
    assert_eq!(float.wrap, Wrap::BehindText);
    let Some(InlineObject::Shape { fill: Some(craft_wordmodel::fill::Fill::Solid { transparency, .. }), .. }) =
        d.body[0].as_para().unwrap().objects.first()
    else {
        panic!("the first shape has a solid fill");
    };
    assert_eq!(*transparency, 50.0);
}

#[test]
fn shapes_round_trip() {
    let d = open();
    let bytes = crate::text::tests::export_model(&d).unwrap();
    let c = content_of(&bytes);
    for el in ["<draw:rect ", "<draw:ellipse ", "<draw:line ", r#"draw:type="round-rectangle""#, r#"draw:type="heart""#] {
        assert!(c.contains(el), "{el} in {c}");
    }
    let back = import(&bytes).unwrap();
    assert_eq!(shapes(&back), shapes(&d));
    assert!(c.contains("draw:opacity=\"50%\""));
    let Some(InlineObject::Shape { fill: Some(craft_wordmodel::fill::Fill::Solid { transparency, .. }), .. }) =
        back.body[0].as_para().unwrap().objects.first()
    else {
        panic!("the first shape has a solid fill");
    };
    assert_eq!(*transparency, 50.0);
    assert_eq!(back.body[1].as_para().unwrap().text, d.body[1].as_para().unwrap().text);
}

#[test]
fn every_wordcraft_shape_kind_is_written_and_read_back() {
    use ShapeKind::*;
    let kinds = [
        Rectangle,
        RoundedRectangle,
        Ellipse,
        FlowchartOr,
        Triangle,
        RightTriangle,
        Diamond,
        Line,
        Arrow,
        ArrowLeft,
        ArrowUp,
        ArrowDown,
        Star,
        Heart,
    ];
    let mut p = Paragraph::new();
    for k in kinds {
        p.text.push(OBJ);
        p.objects.push(InlineObject::Shape {
            kind: k,
            w: 50.0,
            h: 40.0,
            fill: Some(craft_wordmodel::fill::Fill::solid(Rgb(1, 2, 3))),
            stroke: Some(Rgb(4, 5, 6)),
            stroke_width: 1.5,
            float: Default::default(),
            story: None,
            freeform: None,
            effects: Default::default(),
            extra: Default::default(),
        });
    }
    p.runs = vec![craft_wordmodel::para::Run { len: p.text.len(), props: Default::default() }];
    let mut d = Document::new();
    d.body = vec![para_block(p)];
    let back = import(&export(&d).unwrap()).unwrap();
    let fill = |k| if k == Line { None } else { Some(Rgb(1, 2, 3)) };
    assert_eq!(shapes(&back), kinds.map(|k| (k, (50.0, 40.0), fill(k), Some((Rgb(4, 5, 6), 1.5)), false, false, String::new())).to_vec());
}

#[test]
fn hostile_shapes_do_not_panic() {
    let deep = r#"<draw:custom-shape svg:width="1in" svg:height="1in"><text:p>"#.repeat(100);
    for inner in [
        deep.as_str(),
        r#"<draw:rect svg:width="-5in" svg:height="NaNin"><text:p>unclosed"#,
        r#"<draw:line svg:x1="1e30in" svg:y1="0" svg:x2="-1e30in"/>"#,
        r#"<draw:rect svg:width="1in" svg:height="1in"><text:p>a<text:note><text:note-body><text:p>n</text:p></text:note-body></text:note></text:p></draw:rect>"#,
        r#"<text:note><text:note-body><text:p><draw:ellipse svg:width="1in" svg:height="1in"><text:p>in a note</text:p></draw:ellipse></text:p></text:note-body></text:note>"#,
    ] {
        let content = format!(
            r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p>x{inner}</text:p></office:text></office:body></office:document-content>"#
        );
        let d = import(&package(&content, None)).unwrap();
        let _ = export(&d).unwrap();
    }
}

#[test]
fn a_shape_keeps_its_size_unless_it_grows_to_its_text() {
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="g" style:family="graphic"><style:graphic-properties draw:auto-grow-height="true"/></style:style></office:automatic-styles><office:body><office:text><text:p><draw:rect svg:width="1in" svg:height="1in"><text:p>fixed</text:p></draw:rect><draw:rect draw:style-name="g" svg:width="1in" svg:height="1in"><text:p>grows</text:p></draw:rect></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, None)).unwrap();
    let fits = |d: &Document| -> Vec<bool> {
        d.body[0].as_para().unwrap().objects.iter().filter_map(|o| o.text_box()).map(|id| d.parts.get(&id).unwrap().body.auto_fit).collect()
    };
    assert_eq!(fits(&d), [false, true]);
    let bytes = crate::text::tests::export_model(&d).unwrap();
    // LibreOffice resizes a shape with text to it unless told not to.
    assert!(content_of(&bytes).contains(r#"draw:auto-grow-height="false" draw:auto-grow-width="false""#));
    assert_eq!(fits(&import(&bytes).unwrap()), [false, true]);
}

#[test]
fn a_shape_with_only_an_empty_paragraph_has_no_text() {
    // LibreOffice writes `<text:p/>` in every shape; only the round rectangle holds text.
    let d = open();
    let stories: Vec<bool> = d.body.iter().filter_map(|b| b.as_para()).flat_map(|p| p.objects.iter()).map(|o| o.text_box().is_some()).collect();
    assert_eq!(stories, [false, false, true, false, false, false]);
}

/// A frame shape (a letterhead's page border, from DOCX `frame`), which ODT has no shape for,
/// is written as the outline it draws: its outer edge and its hole, so LibreOffice doesn't fill
/// the whole box; read back, it is that freeform, hole and all.
#[test]
fn a_frame_shape_is_written_as_a_border_with_a_hole() {
    let mut p = Paragraph::new();
    p.text.push(OBJ);
    p.objects.push(InlineObject::Shape {
        kind: ShapeKind::Frame,
        w: 200.0,
        h: 100.0,
        fill: Some(craft_wordmodel::fill::Fill::solid(Rgb(1, 2, 3))),
        stroke: None,
        stroke_width: 0.0,
        float: Default::default(),
        story: None,
        freeform: None,
        effects: Default::default(),
        // A border a tenth of the shorter side: 10 pt.
        extra: craft_wordmodel::connector::ShapeExtra { corner: Some(10_000), ..Default::default() },
    });
    p.runs = vec![craft_wordmodel::para::Run { len: p.text.len(), props: Default::default() }];
    let mut d = Document::new();
    d.body = vec![para_block(p)];
    let odt = export(&d).unwrap();
    let content = content_of(&odt);
    assert!(content.contains("<draw:path"), "{content}");
    let back = import(&odt).unwrap();
    let Some(InlineObject::Shape { kind, freeform, fill, .. }) = back.body[0].as_para().and_then(|p| p.objects.first()) else {
        panic!("the frame comes back as a shape");
    };
    assert_eq!(*kind, ShapeKind::Freeform);
    assert!(fill.is_some(), "it stays filled");
    let f = freeform.as_deref().unwrap();
    assert_eq!(f.paths.len(), 2, "its outline and its hole: {f:?}");
    // The hole starts 10 pt in, in the freeform's own coordinates.
    let hole = &f.paths[1];
    let (sx, sy) = (f.w / 200.0, f.h / 100.0);
    assert!(hole.pts.iter().all(|[x, y]| *x >= 9.5 * sx && *x <= 190.5 * sx && *y >= 9.5 * sy && *y <= 90.5 * sy), "{hole:?}");
}

/// An ellipse holding `label`, its text sitting at `anchor` between its top and bottom, with
/// inner margins `inset` (EMU; `None` is the default's).
fn labelled_ellipse(label: &str, anchor: craft_wordmodel::props::VAlign, inset: Option<[u32; 4]>) -> Document {
    let mut d = Document::new();
    let mut text = Paragraph::new();
    text.text.push_str(label);
    text.runs = vec![craft_wordmodel::para::Run { len: text.text.len(), props: Default::default() }];
    let story = d.try_add_part(craft_wordmodel::PartKind::TextBox, vec![para_block(text)]).unwrap();
    let body = &mut d.parts.get_mut(&story).unwrap().body;
    body.anchor = anchor;
    body.inset = inset;
    let mut p = Paragraph::new();
    p.text.push(OBJ);
    p.objects.push(InlineObject::Shape {
        kind: ShapeKind::Ellipse,
        w: 144.0,
        h: 72.0,
        fill: Some(craft_wordmodel::fill::Fill::solid(Rgb(1, 2, 3))),
        stroke: None,
        stroke_width: 0.0,
        float: Default::default(),
        story: Some(story),
        freeform: None,
        effects: Default::default(),
        extra: Default::default(),
    });
    p.runs = vec![craft_wordmodel::para::Run { len: p.text.len(), props: Default::default() }];
    d.body = vec![para_block(p)];
    d
}

/// The text body of the first shape with text in `d`.
fn label_body(d: &Document) -> craft_wordmodel::TextBody {
    let story = d.body.iter().filter_map(|b| b.as_para()).flat_map(|p| p.objects.iter()).find_map(|o| o.text_box()).expect("a shape with text");
    d.parts.get(&story).unwrap().body
}

#[test]
fn a_shapes_text_keeps_where_it_sits_between_top_and_bottom() {
    use craft_wordmodel::props::VAlign;
    for (anchor, written) in [(VAlign::Center, "middle"), (VAlign::Bottom, "bottom"), (VAlign::Top, "top")] {
        let odt = export(&labelled_ellipse("Fixture oval", anchor, None)).unwrap();
        let content = content_of(&odt);
        // §20.141: what LibreOffice and Word read. The top is said too (a style the written one
        // derives from may say otherwise).
        assert!(content.contains(&format!(r#"draw:textarea-vertical-align="{written}""#)), "{anchor:?}: {content}");
        assert_eq!(label_body(&import(&odt).unwrap()).anchor, anchor);
    }
    // A shape without text has none to place, and says nothing of it.
    let mut bare = labelled_ellipse("", VAlign::Top, None);
    for b in bare.body.iter_mut() {
        if let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(b) {
            for o in &mut p.objects {
                if let InlineObject::Shape { story, .. } = o {
                    *story = None;
                }
            }
        }
    }
    let content = content_of(&export(&bare).unwrap());
    assert!(!content.contains("draw:textarea-vertical-align"), "{content}");
}

/// A text box at the top whose style derives from one of the file's that says the bottom is
/// still at the top when the paragraph it is in was edited, and so is written from the model
/// beside the file's styles, kept as read.
#[test]
fn text_at_the_top_stays_there_under_a_kept_style_that_says_otherwise() {
    use craft_wordmodel::props::VAlign;
    let styles = format!(
        r#"<office:document-styles {NS_T} {NS_D}><office:styles><style:style style:name="Frame" style:family="graphic"><style:graphic-properties draw:textarea-vertical-align="bottom"/></style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="fr1" style:family="graphic" style:parent-style-name="Frame"><style:graphic-properties draw:textarea-vertical-align="top"/></style:style></office:automatic-styles><office:body><office:text><text:p>Beside <draw:frame draw:style-name="fr1" text:anchor-type="as-char" svg:width="2in" svg:height="1in"><draw:text-box><text:p>box</text:p></draw:text-box></draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&content, Some(&styles))).unwrap();
    assert_eq!(label_body(&d).anchor, VAlign::Top);
    if let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) {
        p.text.insert_str(0, "Edited ");
        p.runs[0].len += "Edited ".len();
    }
    let saved = export(&d).unwrap();
    assert!(crate::text::tests::styles_of(&saved).contains(r#"draw:textarea-vertical-align="bottom""#), "the file's Frame style is kept");
    let back = import(&saved).unwrap();
    assert!(back.body[0].as_para().unwrap().text.starts_with("Edited Beside"));
    assert_eq!(label_body(&back).anchor, VAlign::Top);
}

/// A text box whose styles say nothing of where its text sits has it where the file's default
/// graphic style puts it, as a shape has, and keeps it there when the paragraph it is in was
/// edited and it is written from the model.
#[test]
fn a_text_boxs_text_sits_where_the_default_graphic_style_says() {
    use craft_wordmodel::props::VAlign;
    let styles = format!(
        r#"<office:document-styles {NS_T} {NS_D}><office:styles><style:default-style style:family="graphic"><style:graphic-properties draw:textarea-vertical-align="bottom"/></style:default-style><style:style style:name="Frame" style:family="graphic"><style:graphic-properties fo:padding="0.1in"/></style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="fr1" style:family="graphic" style:parent-style-name="Frame"><style:graphic-properties fo:padding="0.2in"/></style:style></office:automatic-styles><office:body><office:text><text:p>Beside <draw:frame draw:style-name="fr1" text:anchor-type="as-char" svg:width="2in" svg:height="1in"><draw:text-box><text:p>box</text:p></draw:text-box></draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&content, Some(&styles))).unwrap();
    assert_eq!(label_body(&d).anchor, VAlign::Bottom);
    if let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) {
        p.text.insert_str(0, "Edited ");
        p.runs[0].len += "Edited ".len();
    }
    let back = import(&export(&d).unwrap()).unwrap();
    assert!(back.body[0].as_para().unwrap().text.starts_with("Edited Beside"));
    assert_eq!(label_body(&back).anchor, VAlign::Bottom);
}

#[test]
fn a_shapes_text_alignment_is_read_from_its_style_and_the_styles_parent() {
    use craft_wordmodel::props::VAlign;
    let styles = format!(
        r#"<office:document-styles {NS_T} {NS_D}><office:styles><style:style style:name="Low" style:family="graphic"><style:graphic-properties draw:textarea-vertical-align="bottom"/></style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="g1" style:family="graphic"><style:graphic-properties draw:textarea-vertical-align="middle"/></style:style><style:style style:name="g2" style:family="graphic" style:parent-style-name="Low"><style:graphic-properties draw:fill="none"/></style:style><style:style style:name="g3" style:family="graphic" style:parent-style-name="Low"><style:graphic-properties draw:textarea-vertical-align="justify"/></style:style></office:automatic-styles><office:body><office:text><text:p><draw:ellipse draw:style-name="g1" svg:width="1in" svg:height="1in"><text:p>middle</text:p></draw:ellipse><draw:ellipse draw:style-name="g2" svg:width="1in" svg:height="1in"><text:p>bottom</text:p></draw:ellipse><draw:ellipse draw:style-name="g3" svg:width="1in" svg:height="1in"><text:p>justified</text:p></draw:ellipse><draw:frame draw:style-name="g1" svg:width="1in" svg:height="1in"><draw:text-box><text:p>box</text:p></draw:text-box></draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let anchors = |d: &Document| -> Vec<VAlign> {
        d.body[0].as_para().unwrap().objects.iter().filter_map(|o| o.text_box()).map(|id| d.parts.get(&id).unwrap().body.anchor).collect()
    };
    // Spread over the height (`justify`) has no WordCraft form: the top, where its first line
    // is, whatever the style's parent says.
    assert_eq!(anchors(&d), [VAlign::Center, VAlign::Bottom, VAlign::Top, VAlign::Center]);
    assert_eq!(anchors(&import(&crate::text::tests::export_model(&d).unwrap()).unwrap()), anchors(&d));
}

#[test]
fn a_shape_with_text_and_the_default_inner_margins_states_them() {
    use craft_wordmodel::props::VAlign;
    // Word's default margins are not in its file; a reader of the ODT takes unstated padding as none.
    let odt = export(&labelled_ellipse("Fixture oval", VAlign::Top, None)).unwrap();
    let default = craft_wordmodel::TextBody::default().insets_pt();
    assert!(default.iter().all(|v| *v > 0.0));
    assert_eq!(label_body(&import(&odt).unwrap()).insets_pt(), default, "{}", content_of(&odt));
    // Its own margins stay its own.
    let own = [12.0, 6.0, 9.0, 8.0];
    let odt = export(&labelled_ellipse("Fixture oval", VAlign::Top, Some(own.map(|v| (v * 12_700.0) as u32)))).unwrap();
    assert_eq!(label_body(&import(&odt).unwrap()).insets_pt(), own);
    // A shape without text has no padding to state.
    let mut bare = labelled_ellipse("", VAlign::Top, None);
    for b in bare.body.iter_mut() {
        if let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(b) {
            for o in &mut p.objects {
                if let InlineObject::Shape { story, .. } = o {
                    *story = None;
                }
            }
        }
    }
    assert!(!content_of(&export(&bare).unwrap()).contains("fo:padding"));
}
