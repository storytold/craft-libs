//! Drawing shapes and text boxes read from `\shp` (#6212): the shape's own description,
//! `\shpinst`, is read, and its `\shprslt` copy (for readers without shapes) is not.

use super::*;
use craft_wordmodel::fill::Fill;
use craft_wordmodel::para::{Anchor, FloatAlign, ShapeKind, Wrap, WrapText};

/// The document's shapes, in order: kind, size, fill, outline, placement and text.
/// (kind, width, height, fill, line colour, float, text) of each shape.
type ShapeRow = (ShapeKind, f32, f32, Option<Fill>, Option<Rgb>, craft_wordmodel::para::Float, String);

fn shapes(d: &Document) -> Vec<ShapeRow> {
    d.body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| match o {
            InlineObject::Shape { kind, w, h, fill, stroke, float, story, .. } => {
                let text = story
                    .and_then(|id| d.parts.get(&id))
                    .map(|p| p.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.plain_text()).collect::<Vec<_>>().join("\n"))
                    .unwrap_or_default();
                Some((*kind, *w, *h, fill.clone(), *stroke, float.clone(), text))
            }
            _ => None,
        })
        .collect()
}

fn images(d: &Document) -> usize {
    d.body.iter().filter_map(|b| b.as_para()).flat_map(|p| p.objects.iter()).filter(|o| matches!(o, InlineObject::Image { .. })).count()
}

/// A text box as Word writes one: shape type 202 with its text in `\shptxt`, and an old-style
/// drawing object holding the same text in `\shprslt`.
const TEXT_BOX: &str = r"{\rtf1\ansi Before\par
{\shp{\*\shpinst\shpleft0\shptop0\shpright5000\shpbottom1400\shpbxcolumn\shpbxignore\shpbypara\shpbyignore\shpwr1\shpwrk0\shpfblwtxt0\shpz2
{\sp{\sn shapeType}{\sv 202}}{\sp{\sn fillColor}{\sv 16445672}}
{\shptxt \pard\plain Boxed note\par}}
{\shprslt{\*\do\dobxcolumn\dobypara\dptxbx{\dptxbxtext \pard\plain Boxed note\par}\dpx0\dpy0\dpxsize5000\dpysize1400}}}
After\par}";

#[test]
fn a_text_box_is_read_with_its_text_fill_and_wrapping() {
    let d = import(TEXT_BOX.as_bytes()).unwrap();
    let s = shapes(&d);
    assert_eq!(s.len(), 1, "{s:?}");
    let (kind, w, h, fill, stroke, float, text) = &s[0];
    assert_eq!(*kind, ShapeKind::TextBox);
    // Twips to points.
    assert_eq!((*w, *h), (250.0, 70.0));
    // `fillColor` is 0x00BBGGRR.
    assert_eq!(*fill, Some(Fill::solid(Rgb(232, 240, 250))));
    // A line unless `fLine` turns it off: Word's black hairline.
    assert_eq!(*stroke, Some(Rgb::BLACK));
    assert_eq!(float.wrap, Wrap::TopAndBottom);
    assert_eq!((float.h_rel, float.v_rel), (Anchor::Column, Anchor::Paragraph));
    assert_eq!((float.x, float.y), (0.0, 0.0));
    assert_eq!(text, "Boxed note");
    // Its text is in the box, once: not also in the body.
    assert!(!d.plain_text(craft_wordmodel::StoryRef::Body).contains("Boxed"), "{}", d.plain_text(craft_wordmodel::StoryRef::Body));
}

#[test]
fn text_box_column_controls_do_not_change_the_body_section() {
    let rtf = TEXT_BOX
        .replace(r"\rtf1\ansi Before", r"\rtf1\ansi\sectd\cols2\colsx720\colno1\colw3000\colsr720\colno2\colw5640 Before")
        .replace(r"\shptxt \pard\plain Boxed note", r"\shptxt \pard\plain\colno1\colw9000\colsr50 Boxed note");
    let body_update = rtf.replace(r"After\par", r"\colw5680 After\par");
    for (input, second_width) in [(&rtf, 282.0), (&body_update, 284.0)] {
        let doc = import(input.as_bytes()).unwrap();
        let sections = doc.sections();
        assert_eq!(sections.len(), 1);
        let columns = &sections[0].1.columns;
        assert_eq!((columns.count, columns.space), (2, 36.0));
        assert_eq!(columns.widths, [(150.0, 36.0), (second_width, 0.0)]);
        let imported = shapes(&doc);
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].0, ShapeKind::TextBox);
        assert_eq!(imported[0].6, "Boxed note");
    }
}

#[test]
fn an_arrow_in_a_shape_field_is_read_in_line() {
    // Word writes a shape in line with text as a SHAPE field whose result is the shape, then a
    // picture of it for readers without shapes.
    let rtf = r"{\rtf1\ansi {\field\fldedit\fldlock{\*\fldinst SHAPE  \\* MERGEFORMAT }{\fldrslt
{\shp{\*\shpinst\shpleft0\shptop0\shpright2400\shpbottom800\shpbxcolumn\shpbxignore\shpbypara\shpbyignore\shpwr3\shpwrk0\shpfblwtxt0
{\sp{\sn shapeType}{\sv 13}}{\sp{\sn fillColor}{\sv 42495}}{\sp{\sn posrelh}{\sv 3}}{\sp{\sn posrelv}{\sv 3}}{\sp{\sn fPseudoInline}{\sv 1}}
{\sp{\sn fLine}{\sv 0}}}
{\shprslt{\*\do\dobxcolumn\dobypara\dppolygon\dppolycount3\dpptx0\dppty0\dpptx2400\dppty400\dpptx0\dppty800\dpx0\dpy0\dpxsize2400\dpysize800}}}}}
caption\par}";
    let d = import(rtf.as_bytes()).unwrap();
    let s = shapes(&d);
    assert_eq!(s.len(), 1, "{s:?}");
    let (kind, w, h, fill, stroke, float, _) = &s[0];
    assert_eq!(*kind, ShapeKind::Arrow);
    assert_eq!((*w, *h), (120.0, 40.0));
    assert_eq!(*fill, Some(Fill::solid(Rgb(255, 165, 0))));
    assert_eq!(*stroke, None);
    assert_eq!(float.wrap, Wrap::Inline);
    assert!(d.plain_text(craft_wordmodel::StoryRef::Body).contains("caption"));
}

/// A placeable WMF: the 9-word header (type 1, version 0x300, 12 words, max record 3), then EOF.
fn wmf_hex() -> String {
    [1u16, 9, 0x300, 12, 0, 0, 3, 0, 0, 3, 0, 0].iter().flat_map(|w| w.to_le_bytes()).map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_picture_after_a_shape_read_is_not_a_second_copy() {
    // After the shape, Word writes a picture of it marked `\defshp` for readers without shapes.
    let pict = format!(r"{{\pict{{\*\picprop\defshp{{\sp{{\sn shapeType}}{{\sv 75}}}}}}\picwgoal2400\pichgoal800\wmetafile8 {}}}", wmf_hex());
    let shape =
        |t: u32| format!(r"{{\shp{{\*\shpinst\shpright2400\shpbottom800{{\sp{{\sn shapeType}}{{\sv {t}}}}}{{\sp{{\sn fPseudoInline}}{{\sv 1}}}}}}}}");
    let field = |t: u32| format!(r"{{\rtf1\ansi {{\field{{\*\fldinst SHAPE }}{{\fldrslt {}{pict}}}}} caption\par}}", shape(t));
    let d = import(field(13).as_bytes()).unwrap();
    assert_eq!((shapes(&d).len(), images(&d)), (1, 0));
    // A shape not read here (a line) keeps its picture.
    let d = import(field(20).as_bytes()).unwrap();
    assert_eq!((shapes(&d).len(), images(&d)), (0, 1));
    // A `\defshp` picture with no shape read before it is kept.
    let d = import(format!(r"{{\rtf1\ansi {pict} caption\par}}").as_bytes()).unwrap();
    assert_eq!(images(&d), 1);
    // Only the picture right after a shape read is its copy: a line read earlier in the same
    // group doesn't take the picture of a later shape not read here.
    let d = import(format!(r"{{\rtf1\ansi {}{}{pict} caption\par}}", shape(13), shape(20)).as_bytes()).unwrap();
    assert_eq!((shapes(&d).len(), images(&d)), (1, 1));
    let d = import(format!(r"{{\rtf1\ansi {}{pict}{pict} caption\par}}", shape(13)).as_bytes()).unwrap();
    assert_eq!((shapes(&d).len(), images(&d)), (1, 1));
    // The picture may come wrapped in `\*\shppict`: still the shape's copy.
    let d = import(format!(r"{{\rtf1\ansi {}{{\*\shppict{pict}}} caption\par}}", shape(13)).as_bytes()).unwrap();
    assert_eq!((shapes(&d).len(), images(&d)), (1, 0));
    let d = import(format!(r"{{\rtf1\ansi {}{{\*\shppict{pict}}} caption\par}}", shape(20)).as_bytes()).unwrap();
    assert_eq!((shapes(&d).len(), images(&d)), (0, 1));
}

#[test]
fn a_shape_behind_text_is_placed_on_the_page() {
    let rtf = r"{\rtf1\ansi {\shp{\*\shpinst\shpleft1440\shptop2880\shpright4320\shpbottom4320\shpbxpage\shpbypage\shpwr3\shpfblwtxt1
{\sp{\sn shapeType}{\sv 3}}{\sp{\sn posh}{\sv 2}}{\sp{\sn fFilled}{\sv 0}}{\sp{\sn lineColor}{\sv 255}}{\sp{\sn lineWidth}{\sv 25400}}
{\sp{\sn fFlipH}{\sv 1}}}}Text\par}";
    let d = import(rtf.as_bytes()).unwrap();
    let s = shapes(&d);
    assert_eq!(s.len(), 1, "{s:?}");
    let (kind, w, h, fill, stroke, float, _) = &s[0];
    assert_eq!(*kind, ShapeKind::Ellipse);
    assert_eq!((*w, *h), (144.0, 72.0));
    assert_eq!(*fill, None);
    assert_eq!(*stroke, Some(Rgb(255, 0, 0)));
    assert_eq!(float.wrap, Wrap::BehindText);
    assert_eq!((float.h_rel, float.v_rel), (Anchor::Page, Anchor::Page));
    assert_eq!((float.x, float.y), (72.0, 144.0));
    assert_eq!(float.h_align, Some(FloatAlign::Center));
    assert!(float.flip_h);
    let width = d.body.iter().filter_map(|b| b.as_para()).flat_map(|p| p.objects.iter()).find_map(|o| match o {
        InlineObject::Shape { stroke_width, .. } => Some(*stroke_width),
        _ => None,
    });
    assert_eq!(width, Some(2.0));
}

#[test]
fn a_picture_shape_keeps_one_picture() {
    // Shape type 75 (a picture frame) has its picture in `pib` and a copy in `\shprslt`.
    let png = "89504e470d0a1a0a0000000d4948445200000001000000010806000000";
    let rtf = format!(
        r"{{\rtf1\ansi {{\shp{{\*\shpinst\shpleft0\shptop0\shpright1440\shpbottom1440\shpbxcolumn\shpbypara\shpwr2
{{\sp{{\sn shapeType}}{{\sv 75}}}}{{\sp{{\sn pib}}{{\sv {{\pict\pngblip\picwgoal1440\pichgoal1440 {png}}}}}}}}}
{{\shprslt\par\pard{{\pict\pngblip\picwgoal1440\pichgoal1440 {png}}}\par}}}}Text\par}}"
    );
    let d = import(rtf.as_bytes()).unwrap();
    assert!(shapes(&d).is_empty());
    assert_eq!(images(&d), 1);
    // The copy is the only picture when the frame's own can't be read.
    let d = import(rtf.replacen("\\pngblip", "\\macpict", 1).as_bytes()).unwrap();
    assert_eq!(images(&d), 1);
    // A copy that can be read goes in the frame when its own picture is damaged.
    let copy = format!("{png}1f15c4890000000d49444154789c6360000000020001e221bc330000000049454e44ae426082");
    let d = import(format!("{}{copy}{}", &rtf[..rtf.rfind(png).unwrap()], &rtf[rtf.rfind(png).unwrap() + png.len()..]).as_bytes()).unwrap();
    assert_eq!(images(&d), 1);
    assert!(d.media.values().all(|data| craft_flow::image_px(data).is_some()));
    assert_eq!(placed(&d).2.wrap, Wrap::Square);
}

/// LibreOffice writes a floating picture as a picture frame without a `\shprslt` copy.
#[test]
fn a_floating_picture_keeps_its_place_and_size() {
    let png = "89504e470d0a1a0a0000000d4948445200000001000000010806000000";
    let frame = |words: &str, props: &str| {
        format!(
            r"{{\rtf1\ansi Before {{\shp{{\*\shpinst\shpleft1134\shptop283\shpright2835\shpbottom1417\shpbypara\shpbxcolumn{words}{{\sp{{\sn shapeType}}{{\sv 75}}}}{props}{{\sp{{\sn pib}}{{\sv {{\pict\picscalex189\picscaley189\picwgoal900\pichgoal600\pngblip {png}}}}}}}}}}}after\par}}"
        )
    };
    let read = |rtf: String| {
        let d = import(rtf.as_bytes()).unwrap();
        assert_eq!(d.body[0].as_para().unwrap().plain_text(), "Before after");
        placed(&d)
    };
    let (w, h, float) = read(frame(r"\shpwr2\shpwrk1", ""));
    assert_eq!((w, h), (1701.0 / 20.0, 1134.0 / 20.0));
    assert_eq!((float.wrap, float.wrap_text), (Wrap::Square, WrapText::Left));
    assert_eq!((float.h_rel, float.v_rel, float.x, float.y), (Anchor::Column, Anchor::Paragraph, 1134.0 / 20.0, 283.0 / 20.0));
    let (.., float) = read(frame(r"\shpwr3\shpfblwtxt1", r"{\sp{\sn posh}{\sv 3}}"));
    assert_eq!((float.wrap, float.h_align), (Wrap::BehindText, Some(FloatAlign::End)));
    let (.., float) = read(frame("", r"{\sp{\sn fPseudoInline}{\sv 1}}"));
    assert_eq!(float.wrap, Wrap::Inline);
}

/// The size and place of the only picture of `d`.
fn placed(d: &Document) -> (f32, f32, craft_wordmodel::para::Float) {
    let objects: Vec<&InlineObject> = d.body.iter().filter_map(|b| b.as_para()).flat_map(|p| &p.objects).collect();
    match &objects[..] {
        [InlineObject::Image { w, h, float, .. }] => (*w, *h, float.clone()),
        o => panic!("{o:?}"),
    }
}

#[test]
fn a_floating_picture_is_saved_with_its_place() {
    let start =
        import(br"{\rtf1\ansi Before {\pict\pngblip\picwgoal1440\pichgoal720 89504e470d0a1a0a0000000d4948445200000001000000010806000000} after\par}")
            .unwrap();
    let saved = |float: craft_wordmodel::para::Float| {
        let mut d = start.clone();
        let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!() };
        let InlineObject::Image { float: f, .. } = p.objects.first_mut().unwrap() else { panic!() };
        *f = float;
        export(&d)
    };
    let float = craft_wordmodel::para::Float {
        wrap: Wrap::Tight,
        wrap_text: WrapText::Right,
        h_rel: Anchor::Character,
        v_rel: Anchor::Margin,
        x: 90.0,
        y: -18.0,
        dist: 9.0,
        dist_bottom: 4.5,
        rot: 30.0,
        flip_v: true,
        ..Default::default()
    };
    let aligned = craft_wordmodel::para::Float {
        wrap: Wrap::BehindText,
        h_rel: Anchor::Page,
        v_rel: Anchor::Line,
        h_align: Some(FloatAlign::Outside),
        v_align: Some(FloatAlign::Center),
        ..Default::default()
    };
    for f in [float.clone(), aligned] {
        let d = import(saved(f.clone()).as_bytes()).unwrap();
        assert_eq!(placed(&d), (72.0, 36.0, f));
        assert_eq!(d.body[0].as_para().unwrap().plain_text(), "Before  after");
    }
    // A hidden picture has no visible copy.
    let hidden = craft_wordmodel::para::Float { hidden: true, ..float.clone() };
    let rtf = saved(hidden.clone());
    assert_eq!(placed(&import(rtf.as_bytes()).unwrap()).2, hidden);
    assert!(!rtf.contains("\\shprslt"), "{rtf}");
    // A deleted one is left out, as one in line is.
    let mut d = import(saved(float.clone()).as_bytes()).unwrap();
    let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!() };
    for r in &mut p.runs {
        r.props.del = Some(0);
    }
    assert_eq!(images(&import(export(&d).as_bytes()).unwrap()), 0);
    // A place RTF has no word for, and no place at all: in line, as the text is.
    for f in [craft_wordmodel::para::Float { h_rel: Anchor::RightMargin, ..float }, Default::default()] {
        let rtf = saved(f);
        assert!(!rtf.contains("\\shp"), "{rtf}");
        assert_eq!(placed(&import(rtf.as_bytes()).unwrap()).2.wrap, Wrap::Inline);
    }
}

/// Shapes and text boxes are saved: what they are, where they are, how they look and their text.
#[test]
fn text_boxes_and_shapes_are_saved() {
    let shape = |place: &str, shape_type: u8, props: &str, text: &str| {
        let sp = |name: &str, value: &str| format!(r"{{\sp{{\sn {name}}}{{\sv {value}}}}}");
        let props: String = props.split(' ').filter_map(|p| p.split_once('=')).map(|(n, v)| sp(n, v)).collect();
        let text = if text.is_empty() { String::new() } else { format!(r"{{\shptxt {text}}}") };
        let shape_type = sp("shapeType", &shape_type.to_string());
        format!(r"{{\shp{{\*\shpinst\shpleft-200\shptop400\shpright5000\shpbottom1800{place}{shape_type}{props}{text}}}}}")
    };
    let page = r"\shpbxpage\shpbxignore\shpbypage\shpbyignore\shpwr2\shpwrk1";
    let text = r"\pard\plain One {\b two}\par \pard\plain\qc Three\par";
    let look = "posrelh=1 posrelv=1 posh=3 rotation=1966080 fFlipV=1 fillColor=16445672 lineColor=255 lineWidth=25400 dxTextLeft=0 fFitShapeToText=1";
    let rtf = format!(
        r"{{\rtf1\ansi{{\stylesheet{{\s1\b\fs40 heading 1;}}}}\pard\s1\b\fs40 Title {}{} end\par\pard\plain {}{}after\par}}",
        shape(page, 202, look, text),
        shape(page, 12, "fLine=0 fFilled=0", ""),
        shape(r"\shpwr3\shpfblwtxt1", 3, "posrelh=0 posrelv=3 dxWrapDistLeft=0 dyWrapDistTop=25400", r"\pard\plain Round\par"),
        shape(r"\shpwr3", 1, "fPseudoInline=1", r"\pard\plain In line\par"),
    );
    let d = import(rtf.as_bytes()).unwrap();
    let saved = export(&d);
    let again = import(saved.as_bytes()).unwrap();
    let (a, b) = (shapes(&d), shapes(&again));
    assert_eq!(a.iter().map(|s| s.0).collect::<Vec<_>>(), [ShapeKind::TextBox, ShapeKind::Star, ShapeKind::Ellipse, ShapeKind::Rectangle]);
    assert_eq!(a.iter().map(|s| s.6.as_str()).collect::<Vec<_>>(), ["One two\nThree", "", "Round", "In line"]);
    assert_eq!(a, b, "{saved}");
    let objects = |d: &Document| -> Vec<InlineObject> { d.body.iter().filter_map(|b| b.as_para()).flat_map(|p| p.objects.clone()).collect() };
    let widths = |d: &Document| -> Vec<f32> {
        objects(d).iter().filter_map(|o| if let InlineObject::Shape { stroke_width, .. } = o { Some(*stroke_width) } else { None }).collect()
    };
    assert_eq!(widths(&d), widths(&again));
    let bodies = |d: &Document| d.parts.values().map(|p| (p.body.auto_fit, p.body.insets_pt())).collect::<Vec<_>>();
    assert_eq!(bodies(&d), bodies(&again));
    // The formatting of the box's text, and of the heading's after the box.
    for d in [&d, &again] {
        let box_text = d.parts.values().filter_map(|p| p.blocks.first()?.as_para()).find(|p| p.text.starts_with("One")).unwrap();
        assert_eq!(box_text.props_at(4).bold, None);
        assert_eq!(box_text.props_at(7).bold, Some(true));
    }
    assert_eq!(parse(saved.as_bytes()).unwrap().blocks.len(), parse(rtf.as_bytes()).unwrap().blocks.len());
}

/// A picture that doesn't show, as its run is deleted or hidden, isn't saved as one that does.
#[test]
fn a_deleted_or_hidden_picture_does_not_come_back() {
    let picture = "{\\pict\\pngblip\\picwgoal1440\\pichgoal720 89504e470d0a1a0a0000000d4948445200000001000000010806000000}";
    let format = |p: &mut craft_wordmodel::Paragraph, f: &dyn Fn(&mut craft_wordmodel::CharProps)| {
        let at = p.object_offsets()[0];
        p.format(at, at + craft_wordmodel::para::OBJ.len_utf8(), f).unwrap();
    };
    let mut d = import(format!(r"{{\rtf1\ansi Before {picture} after\par}}").as_bytes()).unwrap();
    let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!() };
    let InlineObject::Image { float, .. } = p.objects.first_mut().unwrap() else { panic!() };
    *float = craft_wordmodel::para::Float { wrap: Wrap::Square, h_rel: Anchor::Page, v_rel: Anchor::Page, ..Default::default() };
    assert!(export(&d).contains("\\pict"));
    let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!() };
    format(p, &|c| c.del = Some(0));
    assert!(!export(&d).contains("\\pict"));

    let mut d = import(TEXT_BOX.replace("Boxed note", &format!("Boxed note{picture}")).as_bytes()).unwrap();
    assert!(export(&d).contains("\\pict"));
    for part in d.parts.values_mut() {
        for b in &mut part.blocks {
            if let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(b)
                && !p.objects.is_empty()
            {
                format(p, &|c| c.hidden = Some(true));
            }
        }
    }
    let saved = export(&d);
    assert!(!saved.contains("\\pict") && saved.contains("Boxed note"), "{saved}");
}

/// A shape RTF has no type for is saved as a text box when it has text, and one placed by an area
/// RTF has no name for goes in line.
#[test]
fn a_shape_without_an_rtf_type_or_place_keeps_its_text() {
    let mut d = import(TEXT_BOX.as_bytes()).unwrap();
    for b in &mut d.body {
        if let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(b) {
            for o in &mut p.objects {
                if let InlineObject::Shape { kind, float, .. } = o {
                    *kind = ShapeKind::Frame;
                    float.h_rel = Anchor::RightMargin;
                }
            }
        }
    }
    let again = import(export(&d).as_bytes()).unwrap();
    let s = shapes(&again);
    assert_eq!(s.len(), 1, "{s:?}");
    assert_eq!((s[0].0, s[0].5.wrap, s[0].6.as_str()), (ShapeKind::TextBox, Wrap::Inline, "Boxed note"));
}

#[test]
fn shapes_inside_a_group_are_left_to_the_groups_copy() {
    // A group's members are placed in the group's own coordinates: they stay on the group's
    // `\shprslt` copy rather than being read at the wrong place.
    let rtf = r"{\rtf1\ansi {\shpgrp{\*\shpinst\shpleft0\shptop0\shpright2000\shpbottom2000\shpbxcolumn\shpbypara\shpwr3}
{\shp{\*\shpinst\shpleft0\shptop0\shpright1000\shpbottom1000{\sp{\sn shapeType}{\sv 1}}}}
{\shprslt kept}}Text\par}";
    let d = import(rtf.as_bytes()).unwrap();
    assert!(shapes(&d).is_empty());
    assert!(d.plain_text(craft_wordmodel::StoryRef::Body).contains("kept"));
}

#[test]
fn truncated_and_hostile_shapes_do_not_crash() {
    for rtf in [
        r"{\rtf1 Before\par{\shp{\*\shpinst{\shptxt Inside",
        r"{\rtf1 Before\par{\shp{\*\shpinst\shpleft-2147483648\shpright2147483647{\sp{\sn shapeType}{\sv 202}}{\shptxt A\par}}}}",
        r"{\rtf1 Before\par{\shp{\*\shpinst{\sp{\sn shapeType}{\sv 99999999999999999999}}{\sp{\sn fillColor}{\sv -5}}}}}",
        r"{\rtf1 Before\par{\shp{\*\shpinst{\sp{\sn shapeType}{\sv 202}}{\shptxt {\shp{\*\shpinst{\sp{\sn shapeType}{\sv 202}}{\shptxt deeper\par}}}\par}}}}",
        r"{\rtf1 Before\par{\footnote{\shp{\*\shpinst{\sp{\sn shapeType}{\sv 202}}{\shptxt in a note\par}}}}}",
    ] {
        let d = import(rtf.as_bytes()).unwrap();
        assert!(d.plain_text(craft_wordmodel::StoryRef::Body).contains("Before"), "{rtf}");
    }
    // A shape too large for a page is held to Word's largest.
    let d = import(r"{\rtf1 {\shp{\*\shpinst\shpleft-2147483648\shpright2147483647\shpbottom100{\sp{\sn shapeType}{\sv 1}}}}}".as_bytes()).unwrap();
    assert!(shapes(&d).iter().all(|s| s.1 <= 1584.0 && s.2 >= 1.0));
}

#[test]
fn the_flow_reader_is_unchanged() {
    // The public flow reader, `parse`, asks for no shapes: the box's text is left out as before.
    let f = parse(TEXT_BOX.as_bytes()).unwrap();
    let all: String = f.blocks.iter().filter_map(|b| if let FBlock::Para(p) = b { Some(p.text()) } else { None }).collect();
    assert!(!all.contains("Boxed"), "{all}");
    assert!(f.blocks.iter().all(|b| match b {
        FBlock::Para(p) => p.inlines.iter().all(|i| !matches!(i, Inline::Shape { .. })),
        FBlock::Table(_) => true,
    }));
}
