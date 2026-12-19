//! Text boxes (ODF 1.3 §10.4.3 `draw:frame` holding a `draw:text-box`): their text opens as a
//! text box's story, in place and floating as the frame says, and is written back the same way.

use crate::text::tests::{NS_T, package};
use crate::text::{export, import};
use craft_wordmodel::para::{InlineObject, OBJ, ShapeKind, Wrap};
use craft_wordmodel::{Document, PartKind};

const NS_D: &str =
    r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0""#;

fn open(frame_attrs: &str, inner: &str) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="fr1" style:family="graphic"><style:graphic-properties style:wrap="parallel" style:horizontal-pos="right" style:horizontal-rel="paragraph"/></style:style></office:automatic-styles><office:body><office:text><text:p>Before<draw:frame draw:style-name="fr1" svg:width="2in" svg:height="1in" {frame_attrs}><draw:text-box>{inner}</draw:text-box></draw:frame> after.</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, None)).unwrap()
}

/// Each text box: (its size, floats, its text).
fn boxes(d: &Document) -> Vec<((f32, f32), bool, String)> {
    let mut out = Vec::new();
    for b in d.body.iter() {
        let Some(p) = b.as_para() else { continue };
        for o in &p.objects {
            if let InlineObject::Shape { kind: ShapeKind::TextBox, w, h, float, story: Some(id), .. } = o {
                let part = d.parts.get(id).expect("the box's story");
                assert_eq!(part.kind, PartKind::TextBox);
                let text = part.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.replace(OBJ, "")).collect::<Vec<_>>().join("|");
                out.push(((*w, *h), float.wrap != Wrap::Inline, text));
            }
        }
    }
    out
}

#[test]
fn a_text_box_keeps_its_text() {
    let d = open(r#"text:anchor-type="paragraph""#, "<text:p>Inside</text:p><text:p>the box</text:p>");
    assert_eq!(boxes(&d), [((144.0, 72.0), true, "Inside|the box".to_string())]);
    // Its text isn't the paragraph's.
    assert_eq!(d.body[0].as_para().unwrap().text.replace(OBJ, "#"), "Before# after.");
}

#[test]
fn a_box_in_line_and_a_picture_inside_it() {
    let d = open(r#"text:anchor-type="as-char""#, "<text:p>Inline box</text:p>");
    assert_eq!(boxes(&d), [((144.0, 72.0), false, "Inline box".to_string())]);
}

/// The shapes in the text of each text box: (its kind, its text).
fn shapes_in_boxes(d: &Document) -> Vec<(ShapeKind, String)> {
    let story_text = |id: &u32| {
        let part = d.parts.get(id).expect("a story");
        part.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.replace(OBJ, "")).collect::<Vec<_>>().join("|")
    };
    let mut out = Vec::new();
    for b in d.body.iter() {
        let Some(p) = b.as_para() else { continue };
        for o in &p.objects {
            let InlineObject::Shape { kind: ShapeKind::TextBox, story: Some(id), .. } = o else { continue };
            for q in d.parts.get(id).expect("the box's story").blocks.iter().filter_map(|b| b.as_para()) {
                for o in &q.objects {
                    if let InlineObject::Shape { kind, story, .. } = o {
                        out.push((*kind, story.as_ref().map(story_text).unwrap_or_default()));
                    }
                }
            }
        }
    }
    out
}

#[test]
fn a_shape_in_a_text_box_keeps_its_text() {
    let d = open(
        r#"text:anchor-type="paragraph""#,
        r#"<text:p>In the box<draw:rect text:anchor-type="paragraph" svg:width="3cm" svg:height="1cm"><text:p>In the rectangle</text:p></draw:rect></text:p>"#,
    );
    // The rectangle is in the box's text, and its text is its own, not the box's.
    assert_eq!(shapes_in_boxes(&d), [(ShapeKind::Rectangle, "In the rectangle".to_string())]);
    assert_eq!(boxes(&d).len(), 1);
    assert_eq!(boxes(&d)[0].2, "In the box");
    // A shape in that shape's text is still left out, with its text.
    let d = open(
        r#"text:anchor-type="paragraph""#,
        r#"<text:p>Box<draw:rect svg:width="3cm" svg:height="1cm"><text:p>Outer<draw:ellipse svg:width="1cm" svg:height="1cm"><text:p>Inner</text:p></draw:ellipse></text:p></draw:rect></text:p>"#,
    );
    assert_eq!(shapes_in_boxes(&d), [(ShapeKind::Rectangle, "Outer".to_string())]);
}

/// A text box after a rectangle (`id1`) and an ellipse (`id2`) anchored to its paragraph, its
/// text `inner`.
fn after_shapes(inner: &str) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p><draw:rect text:anchor-type="paragraph" xml:id="id1" draw:id="id1" svg:width="1in" svg:height="0.5in" svg:x="0in" svg:y="0in"/><draw:ellipse text:anchor-type="paragraph" xml:id="id2" draw:id="id2" svg:width="1in" svg:height="0.5in" svg:x="3in" svg:y="1in"/><draw:frame svg:width="4in" svg:height="3in" text:anchor-type="paragraph"><draw:text-box><text:p>{inner}</text:p></draw:text-box></draw:frame>Text.</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, None)).unwrap()
}

/// The connectors in text boxes' text: (frame x, y, w, h, the drawing ids its ends are glued to).
fn connectors_in_boxes(d: &Document) -> Vec<([f32; 4], Option<u32>, Option<u32>)> {
    d.parts
        .values()
        .filter(|p| p.kind == PartKind::TextBox)
        .flat_map(|p| p.blocks.iter().filter_map(|b| b.as_para()))
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| match o {
            InlineObject::Shape { kind, w, h, float, extra, .. } if kind.is_connector() => {
                Some(([float.x, float.y, *w, *h], extra.start.map(|e| e.id), extra.end.map(|e| e.id)))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_connector_in_a_text_box_is_not_glued_to_the_paragraphs_shapes() {
    let line = r#"<draw:connector text:anchor-type="paragraph" svg:x1="2in" svg:y1="2in" svg:x2="3in" svg:y2="2.5in""#;
    let glued = format!(r#"{line} draw:start-shape="id1" draw:start-glue-point="2" draw:end-shape="id2" draw:end-glue-point="0"/>"#);
    // Glued to the shapes beside the box: unglued, and where its own coordinates put it.
    let unglued = connectors_in_boxes(&after_shapes(&format!("{line}/>")));
    assert_eq!(unglued.len(), 1);
    assert_eq!(connectors_in_boxes(&after_shapes(&glued)), unglued);
    // Glued to a shape in the box too: that end stays glued.
    let d = after_shapes(&format!(
        r#"<draw:rect text:anchor-type="paragraph" xml:id="in" draw:id="in" svg:width="1in" svg:height="1in"/>{line} draw:start-shape="in" draw:start-glue-point="2" draw:end-shape="id2" draw:end-glue-point="0"/>"#
    ));
    let c = connectors_in_boxes(&d);
    assert_eq!(c.len(), 1);
    assert!(c[0].1.is_some() && c[0].2.is_none(), "{c:?}");
}

#[test]
fn a_connector_in_a_text_box_is_not_glued_to_another_boxs_shapes() {
    let frame = |inner: &str| {
        format!(
            r#"<draw:frame svg:width="4in" svg:height="3in" text:anchor-type="paragraph"><draw:text-box><text:p>{inner}</text:p></draw:text-box></draw:frame>"#
        )
    };
    let rect = |id: &str| format!(r#"<draw:rect text:anchor-type="paragraph" xml:id="{id}" draw:id="{id}" svg:width="1in" svg:height="1in"/>"#);
    // Box B's connector runs from box A's rectangle to box B's own.
    let a = frame(&rect("a"));
    let b = frame(&format!(
        r#"{}<draw:connector text:anchor-type="paragraph" svg:x1="2in" svg:y1="2in" svg:x2="3in" svg:y2="2.5in" draw:start-shape="a" draw:start-glue-point="2" draw:end-shape="b" draw:end-glue-point="0"/>"#,
        rect("b")
    ));
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p>{a}{b}Text.</text:p></office:text></office:body></office:document-content>"#
    );
    let c = connectors_in_boxes(&import(&package(&content, None)).unwrap());
    assert_eq!(c.len(), 1);
    assert!(c[0].1.is_none() && c[0].2.is_some(), "{c:?}");
}

#[test]
fn an_index_entry_over_a_shape_in_a_text_box_is_kept() {
    let d = open(
        r#"text:anchor-type="paragraph""#,
        r#"<text:p><text:alphabetical-index-mark-start text:id="m1"/>pear<draw:rect text:anchor-type="paragraph" svg:width="3cm" svg:height="1cm"><text:p>In the rectangle</text:p></draw:rect> tart<text:alphabetical-index-mark-end text:id="m1"/></text:p>"#,
    );
    assert_eq!(shapes_in_boxes(&d), [(ShapeKind::Rectangle, "In the rectangle".to_string())]);
    let xe: Vec<&String> = d
        .parts
        .values()
        .flat_map(|p| p.blocks.iter().filter_map(|b| b.as_para()))
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| if let InlineObject::Field { instr, .. } = o { Some(instr) } else { None })
        .collect();
    assert_eq!(xe.len(), 1, "{xe:?}");
    assert!(xe[0].starts_with("XE ") && xe[0].contains("pear"), "{xe:?}");
}

#[test]
fn text_boxes_round_trip() {
    let d = open(r#"text:anchor-type="paragraph""#, "<text:p>Inside</text:p><text:p>the box</text:p>");
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(boxes(&back), boxes(&d));
    assert_eq!(back.body[0].as_para().unwrap().text, d.body[0].as_para().unwrap().text);
}

#[test]
fn hostile_text_boxes_do_not_panic() {
    let deep = r#"<draw:frame svg:width="1in" svg:height="1in"><draw:text-box><text:p>"#.repeat(100);
    for inner in [
        deep.as_str(),
        "<text:p>unclosed",
        r#"<text:p>a<draw:rect svg:width="1cm" svg:height="1cm"><text:p>unclosed"#,
        "<text:p>a<text:note><text:note-body><text:p>n</text:p></text:note-body></text:note></text:p>",
    ] {
        let d = open(r#"text:anchor-type="paragraph""#, inner);
        let _ = export(&d).unwrap();
    }
}

/// Each text box's look: (fill, outline colour and width, inner margins in points, grows to fit).
#[allow(clippy::type_complexity)]
fn looks(d: &Document) -> Vec<(Option<craft_wordmodel::props::Rgb>, Option<(craft_wordmodel::props::Rgb, f32)>, [f32; 4], bool)> {
    let mut out = Vec::new();
    for b in d.body.iter() {
        let Some(p) = b.as_para() else { continue };
        for o in &p.objects {
            if let InlineObject::Shape { kind: ShapeKind::TextBox, fill, stroke, stroke_width, story: Some(id), .. } = o {
                let body = &d.parts.get(id).expect("the box's story").body;
                let inset = body.insets_pt().map(|v| (v * 100.0).round() / 100.0);
                out.push((fill.as_ref().map(|f| f.main_color()), stroke.map(|c| (c, *stroke_width)), inset, body.auto_fit));
            }
        }
    }
    out
}

/// Two boxes: one in LibreOffice's Frame style (hairline, no fill), one with its own look and
/// growing to its text (no `svg:height`, a `fo:min-height`).
fn open_styled() -> Document {
    let styles = format!(
        r##"<office:document-styles {NS_T} {NS_D}><office:styles><style:style style:name="Frame" style:family="graphic"><style:graphic-properties style:wrap="parallel" draw:fill="none" fo:padding="0.0591in" fo:border="0.06pt solid #000000"/></style:style></office:styles></office:document-styles>"##
    );
    let content = format!(
        r##"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="fr1" style:family="graphic" style:parent-style-name="Frame"><style:graphic-properties style:horizontal-pos="left"/></style:style><style:style style:name="fr2" style:family="graphic" style:parent-style-name="Frame"><style:graphic-properties fo:border="2pt solid #0000ff" fo:padding="3pt" fo:padding-left="10pt" draw:fill="solid" draw:fill-color="#ffff00"/></style:style></office:automatic-styles><office:body><office:text><text:p>A<draw:frame draw:style-name="fr1" text:anchor-type="paragraph" svg:width="2in" svg:height="1in"><draw:text-box><text:p>One</text:p></draw:text-box></draw:frame> b<draw:frame draw:style-name="fr2" text:anchor-type="paragraph" svg:width="2in"><draw:text-box fo:min-height="0.5in"><text:p>Two</text:p></draw:text-box></draw:frame></text:p></office:text></office:body></office:document-content>"##
    );
    import(&package(&content, Some(&styles))).unwrap()
}

#[test]
fn a_box_keeps_its_frame_look() {
    use craft_wordmodel::props::Rgb;
    let d = open_styled();
    assert_eq!(
        looks(&d),
        [
            (None, Some((Rgb(0, 0, 0), 0.06)), [4.26, 4.26, 4.26, 4.26], false),
            (Some(Rgb(255, 255, 0)), Some((Rgb(0, 0, 255), 2.0)), [10.0, 3.0, 3.0, 3.0], true),
        ]
    );
    // A box growing to its text is at least as tall as its minimum.
    assert_eq!(boxes(&d)[1].0, (144.0, 36.0));
}

#[test]
fn a_box_look_round_trips() {
    let d = open_styled();
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(looks(&back), looks(&d));
    assert_eq!(boxes(&back), boxes(&d));
}

#[test]
fn a_box_without_a_style_has_no_line_or_fill() {
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p><draw:frame text:anchor-type="as-char" svg:width="1in" svg:height="1in"><draw:text-box><text:p>x</text:p></draw:text-box></draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, None)).unwrap();
    assert_eq!(looks(&d).first().map(|l| (l.0, l.1, l.2)), Some((None, None, [0.0; 4])), "ODF's defaults: no line, fill or padding");
}

#[test]
fn a_box_growing_from_nothing_stays_that_way() {
    // LibreOffice's own: no height, a least height of zero.
    let d = open(r#"text:anchor-type="paragraph""#, "<text:p>x</text:p>");
    assert!(!looks(&d)[0].3);
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p><draw:frame text:anchor-type="paragraph" svg:width="1in"><draw:text-box fo:min-height="0in"><text:p>x</text:p></draw:text-box></draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, None)).unwrap();
    assert!(looks(&d)[0].3);
    assert_eq!(boxes(&d)[0].0, (72.0, 1.0));
    let saved = crate::text::tests::content_of(&crate::text::tests::export_model(&d).unwrap());
    assert!(saved.contains(r#"<draw:text-box fo:min-height="1pt">"#) && !saved.contains("svg:height"), "{saved}");
}

#[test]
fn a_text_box_frame_derives_from_the_frame_style() {
    // LibreOffice draws a frame's border (`fo:border`) only when its style derives from the
    // Frame style; otherwise it outlines the box in its default shape line instead.
    let d = open(r#"text:anchor-type="paragraph" svg:width="2in""#, "<text:p>In the box.</text:p>");
    let pkg = crate::text::tests::export_model(&d).unwrap();
    let content = crate::text::tests::content_of(&pkg);
    let style = content.split("<style:style ").find(|s| s.contains("fo:border")).unwrap_or_default();
    assert!(style.contains(r#"style:parent-style-name="Frame""#), "{content}");
    assert!(crate::text::tests::styles_of(&pkg).contains(r#"<style:style style:name="Frame" style:family="graphic"/>"#));
}

/// Each text box's story id and the box its text continues in.
fn links(d: &Document) -> Vec<(u32, Option<u32>)> {
    d.body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter_map(
            |o| if let InlineObject::Shape { story: Some(id), .. } = o { Some((*id, d.parts.get(id).and_then(|p| p.body.next))) } else { None },
        )
        .collect()
}

fn linked(frames: &str) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p>{frames}</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, None)).unwrap()
}

#[test]
fn linked_text_boxes_stay_linked() {
    // `draw:chain-next-name` names the frame the text continues in.
    let d = linked(
        r#"<draw:frame draw:name="A" text:anchor-type="paragraph" svg:width="1in" svg:height="1in"><draw:text-box draw:chain-next-name="B"><text:p>Text that flows on.</text:p></draw:text-box></draw:frame><draw:frame draw:name="B" text:anchor-type="paragraph" svg:x="2in" svg:width="1in" svg:height="1in"><draw:text-box/></draw:frame>"#,
    );
    let l = links(&d);
    assert_eq!(l.len(), 2);
    assert_eq!(l[0].1, Some(l[1].0), "{l:?}");
    let saved = crate::text::tests::export_model(&d).unwrap();
    let c = crate::text::tests::content_of(&saved);
    assert!(c.contains(&format!(r#"draw:chain-next-name="Frame{}""#, l[1].0)), "{c}");
    let back = links(&import(&saved).unwrap());
    assert_eq!(back[0].1, Some(back[1].0));
}

#[test]
fn snipped_box_keeps_its_cut_mirroring_and_vertical_text() {
    use craft_wordmodel::props::TextVert;

    for (horizontal, vertical) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut d = open(r#"text:anchor-type="paragraph""#, "<text:p>Turned text</text:p>");
        let id = links(&d)[0].0;
        d.parts.get_mut(&id).unwrap().body.vert = TextVert::Vert;
        d.objects_mut(&|_| true, &mut |o| {
            if let InlineObject::Shape { kind, float, .. } = o {
                *kind = ShapeKind::Snip1Rect;
                float.flip_h = horizontal;
                float.flip_v = vertical;
            }
        });
        let saved = crate::text::tests::export_model(&d).unwrap();
        let back = import(&saved).unwrap();
        let o = &back.body[0].as_para().unwrap().objects[0];
        let InlineObject::Shape { kind: ShapeKind::Freeform, freeform: Some(path), float, story: Some(id), .. } = o else {
            panic!("expected an editable clipped outline with a text story")
        };
        assert_eq!((float.flip_h, float.flip_v), (horizontal, vertical));
        assert_eq!(back.parts[id].body.vert, TextVert::Vert);
        let pts = &path.paths[0].pts;
        assert!(path.paths[0].closed && pts.len() >= 5);
        // Default cut is 16667/100000 of the short side in both directions.
        let cut = (path.w.min(path.h) * 0.16667).round();
        assert_eq!((path.w - pts[1][0], pts[2][1]), (cut, cut), "cut in the integer ODF view box");
    }
}

#[test]
fn overflow_reaches_and_continues_through_snipped_frames() {
    let mut d = linked(
        r#"<draw:frame draw:name="A"><draw:text-box draw:chain-next-name="B"><text:p>Overflow text</text:p></draw:text-box></draw:frame><draw:frame draw:name="B"><draw:text-box draw:chain-next-name="C"/></draw:frame><draw:frame draw:name="C"><draw:text-box/></draw:frame>"#,
    );
    let head = links(&d)[0].0;
    d.objects_mut(&|_| true, &mut |o| {
        if let InlineObject::Shape { kind, story: Some(id), .. } = o
            && *id != head
        {
            *kind = ShapeKind::Snip1Rect;
        }
    });
    let saved = crate::text::tests::export_model(&d).unwrap();
    let xml = crate::text::tests::content_of(&saved);
    assert_eq!(xml.matches("<draw:path ").count(), 2);
    assert_eq!(xml.matches("Overflow text").count(), 1);
    let back = import(&saved).unwrap();
    let chains = back.text_box_chains();
    assert_eq!(chains.len(), 1);
    assert_eq!(chains[0].len(), 3);
    assert_eq!(back.parts[&chains[0][0]].blocks[0].as_para().unwrap().text, "Overflow text");
}

#[test]
fn linked_inline_outline_preserves_its_baseline() {
    for raise in [-8.0, 0.0, 12.0] {
        let mut d = linked(
            r#"<draw:frame draw:name="A"><draw:text-box draw:chain-next-name="B"><text:p>Overflow</text:p></draw:text-box></draw:frame><draw:frame draw:name="B"><draw:text-box/></draw:frame>"#,
        );
        let head = links(&d)[0].0;
        d.objects_mut(&|_| true, &mut |o| {
            if let InlineObject::Shape { kind, float, story: Some(id), .. } = o
                && *id == head
            {
                *kind = ShapeKind::Snip1Rect;
                float.y = raise;
                float.z = 3;
            }
        });
        for _ in 0..2 {
            d = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
            let InlineObject::Group { float, children, .. } = &d.body[0].as_para().unwrap().objects[0] else { panic!("missing outline and frame") };
            assert_eq!(float.wrap, Wrap::Inline);
            let position = d.body[0].as_para().unwrap().props_of_char(0).position.unwrap_or(0.0);
            assert!((position - raise).abs() < 0.01, "expected {raise}, got {position}");
            assert_eq!((children[0].x, children[0].y), (children[1].x, children[1].y));
        }
    }
}

#[test]
fn a_linked_shape_in_a_full_group_keeps_its_text_and_stacking_order() {
    let count = craft_wordmodel::para::MAX_GROUP_CHILDREN;
    let rects = r#"<draw:rect draw:z-index="2" svg:width="1in" svg:height="1in"/>"#.repeat(count - 1);
    let mut d = linked(&format!(
        r#"<draw:g>{rects}<draw:frame draw:name="A" draw:z-index="1" svg:width="1in" svg:height="1in"><draw:text-box draw:chain-next-name="B"><text:p>Grouped overflow</text:p></draw:text-box></draw:frame></draw:g><draw:frame draw:name="B"><draw:text-box/></draw:frame>"#
    ));
    d.objects_mut(&|o| matches!(o, InlineObject::Group { .. }), &mut |o| {
        let InlineObject::Group { children, .. } = o else { return };
        let InlineObject::Shape { kind, .. } = &mut children.last_mut().unwrap().obj else { panic!("missing frame") };
        *kind = ShapeKind::Snip1Rect;
    });
    for _ in 0..2 {
        d = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
        let InlineObject::Group { children, .. } = &d.body[0].as_para().unwrap().objects[0] else { panic!("missing group") };
        assert_eq!(children.len(), count);
        let InlineObject::Shape { kind: ShapeKind::Freeform, float, story: Some(id), .. } = &children[count - 1].obj else {
            panic!("missing clipped text frame")
        };
        let InlineObject::Shape { float: sibling, .. } = &children[0].obj else { panic!("missing sibling") };
        assert!(float.z > 0 && float.z < sibling.z);
        assert_eq!(d.parts[id].blocks[0].as_para().unwrap().text, "Grouped overflow");
        assert!(d.parts[id].body.next.is_some());
    }
}

#[test]
fn a_chain_to_nothing_itself_or_round_is_not_linked() {
    let d = linked(
        r#"<draw:frame draw:name="A" text:anchor-type="paragraph" svg:width="1in" svg:height="1in"><draw:text-box draw:chain-next-name="A"><text:p>x</text:p></draw:text-box></draw:frame><draw:frame draw:name="B" text:anchor-type="paragraph" svg:width="1in" svg:height="1in"><draw:text-box draw:chain-next-name="missing"/></draw:frame><draw:frame draw:name="C" text:anchor-type="paragraph" svg:width="1in" svg:height="1in"><draw:text-box draw:chain-next-name="D"/></draw:frame><draw:frame draw:name="D" text:anchor-type="paragraph" svg:width="1in" svg:height="1in"><draw:text-box draw:chain-next-name="C"/></draw:frame>"#,
    );
    let l = links(&d);
    assert_eq!((l[0].1, l[1].1), (None, None));
    // C → D → C: one of the two links is undone.
    assert!(l[2].1.is_none() || l[3].1.is_none(), "{l:?}");
}

#[test]
fn a_picture_in_a_section_in_a_page_anchored_text_box_is_kept() {
    // LibreOffice's fax templates: page-anchored text boxes before the first paragraph, the
    // last holding the company logo in a section.
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[7u8; 300]].concat();
    let boxes = r#"<draw:frame text:anchor-type="page" text:anchor-page-number="1" svg:x="1in" svg:y="2in" svg:width="4in"><draw:text-box fo:min-height="0.4in"><text:p/><text:p>Important!</text:p></draw:text-box></draw:frame><draw:frame text:anchor-type="page" text:anchor-page-number="1" svg:x="1in" svg:y="0.8in" svg:width="1.5in"><draw:text-box fo:min-height="1.2in"><text:p/><text:section text:name="Company Logo"><text:p><draw:frame draw:style-name="fr4" text:anchor-type="paragraph" svg:width="1in" svg:height="0.7in"><draw:image xlink:href="Pictures/logo.png"/></draw:frame></text:p></text:section></draw:text-box></draw:frame>"#;
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D} xmlns:xlink="http://www.w3.org/1999/xlink"><office:automatic-styles><style:style style:name="fr4" style:family="graphic"><style:graphic-properties style:wrap="parallel" style:horizontal-pos="center" style:horizontal-rel="paragraph"/></style:style></office:automatic-styles><office:body><office:text>{boxes}<text:p>Fax.</text:p></office:text></office:body></office:document-content>"#
    );
    let pkg = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("Pictures/logo.png", &png)]);
    let d = import(&pkg).unwrap();
    let pictures: usize = d
        .parts
        .values()
        .flat_map(|p| p.blocks.iter())
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter(|o| matches!(o, InlineObject::Image { .. }))
        .count();
    assert_eq!(pictures, 1, "the logo in its box");
    assert_eq!(boxes_of(&d), 2);
    // And saved in it: as read, and from the model.
    let c = crate::text::tests::content_of(&export(&d).unwrap());
    assert_eq!(c.matches("<draw:image ").count(), 1, "{c}");
    let c = crate::text::tests::content_of(&crate::text::tests::export_model(&d).unwrap());
    assert_eq!(c.matches("<draw:image ").count(), 1, "{c}");
    // Its frame's style derives from Graphics: LibreOffice shows a floating picture in a text box
    // only so.
    assert!(c.contains(r#"style:family="graphic" style:parent-style-name="Graphics""#), "{c}");
}

/// A tiny placeable Windows metafile, 1 in × 0.5 in: its header and its end record.
fn wmf() -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&[0xd7, 0xcd, 0xc6, 0x9a, 0, 0]);
    for n in [0i16, 0, 1440, 720] {
        v.extend_from_slice(&n.to_le_bytes());
    }
    v.extend_from_slice(&1440u16.to_le_bytes());
    v.extend_from_slice(&[0, 0, 0, 0]);
    let check = v.chunks(2).take(10).fold(0u16, |a, c| a ^ u16::from_le_bytes([c[0], c[1]]));
    v.extend_from_slice(&check.to_le_bytes());
    // The standard header: a memory metafile, 9 words, version 3, its size, no objects.
    for w in [1u16, 9, 0x300] {
        v.extend_from_slice(&w.to_le_bytes());
    }
    v.extend_from_slice(&12u32.to_le_bytes());
    v.extend_from_slice(&0u16.to_le_bytes());
    v.extend_from_slice(&3u32.to_le_bytes());
    v.extend_from_slice(&0u16.to_le_bytes());
    // The end record.
    v.extend_from_slice(&3u32.to_le_bytes());
    v.extend_from_slice(&0u16.to_le_bytes());
    v
}

#[test]
fn a_windows_metafile_picture_is_kept() {
    // LibreOffice keeps clip art and logos as WMF or EMF: they were dropped.
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D} xmlns:xlink="http://www.w3.org/1999/xlink"><office:body><office:text><text:p><draw:frame text:anchor-type="as-char"><draw:image xlink:href="Pictures/logo.wmf"/></draw:frame> and <draw:frame text:anchor-type="as-char" svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/logo.wmf"/></draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    let pkg = crate::text::tests::zip_of(&[("content.xml", content.as_bytes()), ("Pictures/logo.wmf", &wmf())]);
    let d = import(&pkg).unwrap();
    let sizes: Vec<(f32, f32)> = d.body[0]
        .as_para()
        .unwrap()
        .objects
        .iter()
        .filter_map(|o| if let InlineObject::Image { w, h, .. } = o { Some((*w, *h)) } else { None })
        .collect();
    // Its own size (1 in × 0.5 in) when the frame gives none, else the frame's.
    assert_eq!(sizes, [(72.0, 36.0), (144.0, 72.0)]);
    // Saved with its own media type.
    let saved = export(&d).unwrap();
    assert!(crate::text::tests::entry(&saved, "META-INF/manifest.xml").contains("image/x-wmf"));
    assert_eq!(import(&saved).unwrap().body[0].as_para().unwrap().objects.len(), 2);
}

fn boxes_of(d: &Document) -> usize {
    d.body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter(|o| matches!(o, InlineObject::Shape { kind: ShapeKind::TextBox, .. }))
        .count()
}

#[test]
fn a_custom_style_only_in_a_text_box_is_kept() {
    // LibreOffice's fax template: "Frame contents" (centred) names only paragraphs in a text box.
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p>Before<draw:frame svg:width="2in" svg:height="1in" text:anchor-type="paragraph"><draw:text-box><text:p text:style-name="Frame_20_contents">Important!</text:p></draw:text-box></draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Standard" style:family="paragraph"/><style:style style:name="Frame_20_contents" style:display-name="Frame contents" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center"/></style:style></office:styles></office:document-styles>"#
    );
    let centred = |d: &Document| {
        let part = d.parts.values().find(|p| p.kind == PartKind::TextBox).expect("the box's story");
        let p = part.blocks[0].as_para().unwrap();
        let style = p.props.style.clone().expect("a style");
        assert!(d.styles.get(&style).is_some(), "{style} is defined");
        d.styles.resolve_para(&p.props).align
    };
    let d = import(&package(&content, Some(&styles))).unwrap();
    assert_eq!(centred(&d), craft_wordmodel::props::Align::Center);
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(centred(&back), craft_wordmodel::props::Align::Center);
}

#[test]
fn a_frames_drawn_stroke_is_its_line_when_it_has_no_border() {
    // LibreOffice's letter logo box: `draw:stroke="solid"` with a 0 width (a hairline) and no
    // `fo:border`; an explicit "none" border still has no line.
    let open_with = |props: &str| {
        let content = format!(
            r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="g" style:family="graphic"><style:graphic-properties {props}/></style:style></office:automatic-styles><office:body><office:text><text:p><draw:frame draw:style-name="g" svg:width="2in" svg:height="1in" text:anchor-type="paragraph"><draw:text-box><text:p>Logo</text:p></draw:text-box></draw:frame></text:p></office:text></office:body></office:document-content>"#
        );
        import(&package(&content, None)).unwrap()
    };
    let line = |d: &Document| looks(d).first().map(|l| l.1).expect("a box");
    let stroke = r##"draw:stroke="solid" svg:stroke-width="0cm" svg:stroke-color="#000000""##;
    // A 0 width draws at a hairline, 0.25 pt.
    assert_eq!(line(&open_with(stroke)), Some((craft_wordmodel::props::Rgb::BLACK, 0.25)));
    assert_eq!(line(&open_with(&format!(r#"{stroke} fo:border="none""#))), None);
    assert_eq!(line(&open_with("")), None);
}

#[test]
fn a_rotated_growing_linked_frame_stays_with_its_outline() {
    let mut d = linked(
        r#"<draw:g><draw:rect svg:width="1in" svg:height="1in"/><draw:frame draw:name="A" svg:x="18pt" svg:y="24pt" svg:width="1in" svg:height="0.5in"><draw:text-box draw:chain-next-name="B"><text:p>Overflow</text:p></draw:text-box></draw:frame></draw:g><draw:frame draw:name="B"><draw:text-box/></draw:frame>"#,
    );
    let mut head = None;
    d.objects_mut(&|o| matches!(o, InlineObject::Group { .. }), &mut |o| {
        let InlineObject::Group { children, .. } = o else { return };
        let InlineObject::Shape { kind, float, story, .. } = &mut children[1].obj else { panic!("missing text frame") };
        *kind = ShapeKind::Snip1Rect;
        float.rot = 30.0;
        head = *story;
    });
    d.parts.get_mut(&head.unwrap()).unwrap().body.auto_fit = true;
    for _ in 0..2 {
        d = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
        let InlineObject::Group { children, .. } = &d.body[0].as_para().unwrap().objects[0] else { panic!("missing group") };
        assert_eq!(children.len(), 2, "the outline and its text must reopen as one member");
        let member = &children[1];
        let InlineObject::Shape { kind: ShapeKind::Freeform, float, story: Some(id), .. } = &member.obj else { panic!("missing clipped text frame") };
        assert!((member.x - 18.0).abs() < 0.01 && (member.y - 24.0).abs() < 0.01);
        assert!((float.rot - 30.0).abs() < 0.01);
        assert!(d.parts[id].body.auto_fit && d.parts[id].body.next.is_some());
        assert_eq!(d.parts[id].blocks[0].as_para().unwrap().text, "Overflow");
    }
}

#[test]
fn an_inline_text_box_uses_its_effective_height_for_baseline_alignment() {
    let baseline = |frame_height: &str, box_height: &str| {
        let content = format!(
            r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles>
            <style:style style:name="middle" style:family="graphic"><style:graphic-properties style:vertical-rel="baseline" style:vertical-pos="middle"/></style:style>
            </office:automatic-styles><office:body><office:text><text:p><draw:frame draw:style-name="middle" text:anchor-type="as-char" svg:width="1in" {frame_height}>
            <draw:text-box {box_height}/></draw:frame></text:p></office:text></office:body></office:document-content>"#
        );
        let d = import(&package(&content, None)).unwrap();
        d.body[0].as_para().unwrap().props_of_char(0).position.unwrap_or_default()
    };
    let fixed = baseline(r#"svg:height="36pt""#, "");
    assert!(fixed < 0.0);
    assert_eq!(baseline("", r#"fo:min-height="36pt""#), fixed);
    assert_eq!(baseline(r#"svg:height="36pt""#, r#"fo:min-height="12pt""#), fixed);
}

#[test]
fn newly_linked_frames_keep_their_connection_after_save() {
    fn frame(name: &str, next: &str) -> String {
        format!(r#"<text:p><draw:frame draw:name="{name}"><draw:text-box{next}><text:p>{name}</text:p></draw:text-box></draw:frame></text:p>"#)
    }
    for target_in_table in [false, true] {
        let target = frame("Destination", "");
        let target = if target_in_table {
            format!("<table:table><table:table-row><table:table-cell>{target}</table:table-cell></table:table-row></table:table>")
        } else {
            target
        };
        let content = format!(
            r#"<office:document-content {NS_T} {NS_D}><office:body><office:text>{}{}{}{target}</office:text></office:body></office:document-content>"#,
            frame("Unrelated", r#" draw:chain-next-name="OriginalTarget""#),
            frame("OriginalTarget", ""),
            frame("Source", "")
        );
        let mut doc = import(&package(&content, None)).unwrap();
        let id = |d: &Document, name: &str| *d.parts.iter().find(|(_, p)| p.blocks[0].as_para().unwrap().text == name).unwrap().0;
        let (source, dest) = (id(&doc, "Source"), id(&doc, "Destination"));
        doc.parts.get_mut(&source).unwrap().body.next = Some(dest);
        let saved = export(&doc).unwrap();
        let xml = crate::text::tests::content_of(&saved);
        assert!(xml.contains(r#"draw:chain-next-name="OriginalTarget""#));
        let back = import(&saved).unwrap();
        assert_eq!(back.parts[&id(&back, "Unrelated")].body.next, Some(id(&back, "OriginalTarget")));
        assert_eq!(back.parts[&id(&back, "Source")].body.next, Some(id(&back, "Destination")), "target in table: {target_in_table}");
    }
}
