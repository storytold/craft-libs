//! Drawing shapes and text boxes read from `\shp` (#6212): the shape's own description,
//! `\shpinst`, is read, and its `\shprslt` copy (for readers without shapes) is not.

use super::*;
use craft_wordmodel::fill::Fill;
use craft_wordmodel::para::{Anchor, FloatAlign, ShapeKind, Wrap};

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

/// A drawing object as Word 6 and 95 write them, on its own.
#[test]
fn a_word_95_drawing_is_read() {
    let d = import(
        br"{\rtf1\ansi Before
{\*\do\dobxpage\dobypara\dodhgt7\dptxbx\dptxbxmar40{\dptxbxtext\pard\plain Boxed note\par}\dpx200\dpy100\dpxsize5000\dpysize1400\dplinehollow}
{\*\do\dobxcolumn\dobypage\dodhgt8\dprect\dproundr\dpx0\dpy0\dpxsize400\dpysize200\dpfillfgcr255\dpfillbgcr79\dpfillbgcg129\dpfillbgcb189\dpfillpat1\dplinecor242\dplinew60}
{\*\do\dobxpage\dobypage\dpellipse\dpx0\dpy0\dpxsize400\dpysize200\dpfillbgcr79\dpfillpat0}
{\*\do\dobxpage\dobypage\dodhgt9\dpline\dpptx0\dppty90\dpptx400\dppty0\dpx0\dpy0\dpxsize400\dpysize90}
After\par}",
    )
    .unwrap();
    let s = shapes(&d);
    let kinds: Vec<_> = s.iter().map(|s| s.0).collect();
    assert_eq!(kinds, [ShapeKind::TextBox, ShapeKind::RoundedRectangle, ShapeKind::Ellipse, ShapeKind::Line]);
    let (_, w, h, fill, line, float, text) = &s[0];
    assert_eq!((*w, *h, float.x, float.y), (250.0, 70.0, 10.0, 5.0));
    assert_eq!((float.h_rel, float.v_rel), (Anchor::Page, Anchor::Paragraph));
    assert_eq!((fill, line), (&None, &None));
    assert_eq!(text, "Boxed note");
    // A solid pattern shows the background colour.
    assert_eq!((&s[1].3, s[1].4), (&Some(Fill::solid(Rgb(79, 129, 189))), Some(Rgb(242, 0, 0))));
    assert!(s[1].5.z > float.z);
    // Without a pattern there is no fill; without a place in the stack it is behind the text.
    assert_eq!((&s[2].3, s[2].5.wrap), (&None, Wrap::BehindText));
    assert_eq!((float.wrap, s[3].5.wrap), (Wrap::InFrontOfText, Wrap::InFrontOfText));
    assert!(s[3].5.flip_v, "the line rises");
    // Its text is in the box, once: not also in the body.
    let body: String = d.body.iter().filter_map(|b| b.as_para()).map(|p| p.plain_text()).collect();
    assert!(body.contains("Before") && body.contains("After") && !body.contains("Boxed"), "{body}");
}

/// The copy of a shape for older readers isn't a second shape, nor is a picture after a drawing
/// object its copy.
#[test]
fn a_drawing_object_is_read_once() {
    assert_eq!(shapes(&import(TEXT_BOX.as_bytes()).unwrap()).len(), 1);
    let picture = r"{\pict\pngblip\picwgoal200\pichgoal200 89504E470D0A1A0A0000000D4948445200000001000000010802000000907753DE0000000C49444154789C63F8CFC0000003010100C9FE92EF0000000049454E44AE426082}";
    let d = import(format!(r"{{\rtf1 {{\*\do\dprect\dpxsize400\dpysize200}}{picture}\par}}").as_bytes()).unwrap();
    assert_eq!((shapes(&d).len(), images(&d)), (1, 1));
}

/// A drawing has the first text given, without what its groups say only to readers that know them,
/// and the columns set in it are not the page's.
#[test]
fn the_text_of_a_drawing_is_its_own() {
    let d = import(
        br"{\rtf1\ansi\sectd\cols2\colsx300\linebetcol Before{\*\do\dptxbx{\dptxbxtext\cols1\colsx900\linebetcol0 Box{\*\dpcustom hidden}\dpxsize1000 ed}{\dptxbxtext again}\dpysize400} after\par}",
    )
    .unwrap();
    let s = shapes(&d);
    assert_eq!(s.iter().map(|s| (s.1, s.6.as_str())).collect::<Vec<_>>(), [(50.0, "Boxed")]);
    let columns = &d.last_section.columns;
    assert_eq!((columns.count, columns.space, columns.separator), (2, 15.0, true));
    assert_eq!(d.body[0].as_para().unwrap().plain_text(), "Before after");
}

/// Groups of drawings aren't read, and broken ones do no harm.
#[test]
fn drawings_not_read_leave_the_text_alone() {
    for drawing in [
        r"{\*\do\dpgroup\dpcount2\dprect\dpx0\dpendgroup}",
        r"{\*\do\dodhgt-2147483648\dpx2147483647\dpxsize-2147483648{\dptxbxtext a{\dptxbxtext b}{\*\do\dprect}}{\dptxbxtext c}}",
        r"{\*\do}",
    ] {
        let d = import(format!(r"{{\rtf1 One {drawing}two\par}}").as_bytes()).unwrap();
        assert!(shapes(&d).is_empty());
        assert_eq!(d.body[0].as_para().unwrap().plain_text(), "One two");
    }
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
    // Shape type 75 (a picture frame) stays on its `\shprslt` copy: its `pib` picture isn't
    // read a second time.
    let png = "89504e470d0a1a0a0000000d4948445200000001000000010806000000";
    let rtf = format!(
        r"{{\rtf1\ansi {{\shp{{\*\shpinst\shpleft0\shptop0\shpright1440\shpbottom1440\shpbxcolumn\shpbypara\shpwr2
{{\sp{{\sn shapeType}}{{\sv 75}}}}{{\sp{{\sn pib}}{{\sv {{\pict\pngblip\picwgoal1440\pichgoal1440 {png}}}}}}}}}}}
{{\shprslt\par\pard{{\pict\pngblip\picwgoal1440\pichgoal1440 {png}}}\par}}}}Text\par}}"
    );
    let d = import(rtf.as_bytes()).unwrap();
    assert!(shapes(&d).is_empty());
    assert_eq!(images(&d), 1);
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
