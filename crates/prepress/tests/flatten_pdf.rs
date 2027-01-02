//! The PDF-in adapter on plate-test scenes: opaque items read and written back separate as the
//! source does.
#![cfg(feature = "flatten")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use craft_pdf::write::backend::blend::Overprint as KOverprint;
use craft_pdf::write::backend::geom::PathBuilder;
use craft_pdf::write::backend::page::PageSettings;
use craft_pdf::write::backend::paint::{Fill, FillRule as KFillRule};
use craft_pdf::write::{Metadata, Writer};
use craft_plate_test::reference::{self, Context};
use craft_plate_test::scene;
use craft_prepress::flatten::kurbo::{BezPath, PathEl};
use craft_prepress::flatten::pdf::{ReadOptions, ReadReport, read_page};
use craft_prepress::flatten::{DisplayList, FillRule, GroupItem, ImageItem, Item, Paint};
use craft_prepress::{CmsConversion, Options, plates, to_pdf_color};

use super::plates::{page_pdf, stream};

fn scene_pdf(id: &str) -> Vec<u8> {
    let scenes = scene::load_dir(&scene::scenes_dir()).unwrap();
    let s = scenes.iter().find(|s| s.id == id).unwrap();
    reference::write(s, &Context { scenes: &scenes, font: None }).unwrap().pdf
}

fn read(pdf: &[u8]) -> (DisplayList, ReadReport) {
    read_page(pdf, 0, &ReadOptions::default()).unwrap()
}

/// Every non-group item with the groups it is in, outermost first.
fn leaves(items: &[Item]) -> Vec<(Vec<&GroupItem>, &Item)> {
    fn walk<'a>(items: &'a [Item], path: &mut Vec<&'a GroupItem>, out: &mut Vec<(Vec<&'a GroupItem>, &'a Item)>) {
        for item in items {
            match item {
                Item::Group(g) => {
                    path.push(g);
                    walk(&g.children, path, out);
                    path.pop();
                }
                other => out.push((path.clone(), other)),
            }
        }
    }
    let mut out = Vec::new();
    walk(items, &mut Vec::new(), &mut out);
    out
}

fn write_fills(list: &DisplayList) -> Vec<u8> {
    let cms = CmsConversion::fogra39();
    let mut writer = Writer::new(Default::default(), Metadata::default());
    let size = list.page.size();
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(size.width as f32, size.height as f32).unwrap());
    let mut surface = page.surface();
    for (groups, item) in leaves(&list.items) {
        assert!(groups.iter().all(|g| g.opacity == 1.0 && g.mask.is_none() && g.clip.is_none()), "opaque scenes only");
        let Item::Fill(f) = item else { panic!("{item:?}") };
        let Paint::Solid(color) = &f.paint else { panic!() };
        let o = f.overprint;
        surface.push_overprint(KOverprint { fill: o.fill, stroke: o.stroke, nonzero: o.nonzero });
        let rule = if f.rule == FillRule::EvenOdd { KFillRule::EvenOdd } else { KFillRule::NonZero };
        surface.set_fill(Some(Fill { paint: to_pdf_color(color, &list.inks, &cms).unwrap().into(), rule, ..Default::default() }));
        surface.draw_path(&krilla_path(&f.path));
        surface.pop();
    }
    surface.finish();
    page.finish();
    writer.finish().unwrap()
}

fn krilla_path(path: &BezPath) -> craft_pdf::write::backend::geom::Path {
    let mut b = PathBuilder::new();
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => b.move_to(p.x as f32, p.y as f32),
            PathEl::LineTo(p) => b.line_to(p.x as f32, p.y as f32),
            PathEl::QuadTo(p1, p) => b.quad_to(p1.x as f32, p1.y as f32, p.x as f32, p.y as f32),
            PathEl::CurveTo(p1, p2, p) => b.cubic_to(p1.x as f32, p1.y as f32, p2.x as f32, p2.y as f32, p.x as f32, p.y as f32),
            PathEl::ClosePath => b.close(),
        }
    }
    b.finish().unwrap()
}

/// The images of a page, in paint order.
fn images(list: &DisplayList) -> Vec<&ImageItem> {
    leaves(&list.items)
        .into_iter()
        .map(|(_, item)| match item {
            Item::Image(image) => image,
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn overlapping_type3_fill_and_stroke_glyphs_share_one_translucent_run() {
    let resources = "/Font << /T 5 0 R >> /ExtGState << /Half << /ca 0.5 /CA 0.5 /TK false >> >>";
    let font = b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] \
        /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /a 6 0 R >> \
        /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 \
        /Widths [500] /Resources << >> >>";
    // The synthetic glyph's 700-unit fill is wider than its 500-unit advance.
    let glyph = stream("", b"500 0 0 0 1000 1000 d1 100 w 100 100 700 700 re B");
    let content = "/Half gs 0 g BT /T 20 Tf 5 5 Td (aa) Tj ET";
    let (list, _) = read(&page_pdf(content, resources, "", &[font.to_vec(), glyph]));

    let [Item::Group(group)] = list.items.as_slice() else { panic!("expected one translucent text run") };
    assert_eq!(group.opacity, 0.5);
    let [Item::Text(run)] = group.children.as_slice() else { panic!("expected the glyph shapes to share one text item") };
    assert_eq!(run.glyphs.len(), 2);
}

/// Text that one operator fills and strokes see-through is read as a knockout group, as a path is, so
/// that the stroke replaces the fill below it on every plate (ISO 32000-2 §11.7.4.4). Opaque text has
/// no group.
#[test]
fn a_see_through_fill_and_stroke_of_text_are_a_knockout_group() {
    let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec();
    let resources = "/Font << /F 5 0 R >> /ExtGState << /G << /ca 0.5 /CA 0.25 >> >>";
    let show = "0 1 0 0 k 1 0 0 0 K 2 w BT /F 20 Tf 2 Tr 5 5 Td (I) Tj ET";
    let (list, _) = read(&page_pdf(&format!("/G gs {show}"), resources, "", std::slice::from_ref(&font)));
    let [Item::Group(group)] = list.items.as_slice() else { panic!("expected one group: {:?}", list.items) };
    assert!(group.knockout);
    assert_eq!(group.opacity, 1.0);
    let painted: Vec<(f32, bool)> = leaves(&group.children)
        .into_iter()
        .map(|(groups, item)| (groups.iter().map(|g| g.opacity).product(), matches!(item, Item::Text(_))))
        .collect();
    assert_eq!(painted, [(0.5, true), (0.25, false)], "the text at its opacity, and then its stroke");

    let (list, _) = read(&page_pdf(show, resources, "", &[font]));
    assert!(matches!(list.items.as_slice(), [Item::Text(_), Item::Fill(_)]), "{:?}", list.items);
}

/// With `AIS` a see-through stroke replaces only a part of the fill below it (ISO 32000-2 §11.4.6), so
/// the two are painted one over the other, for text and for a path.
#[test]
fn a_stroke_whose_alpha_is_shape_keeps_a_part_of_the_fill_below_it() {
    let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec();
    let show = "/G gs 0 1 0 0 k 1 0 0 0 K 2 w";
    for paint in ["BT /F 20 Tf 2 Tr 5 5 Td (I) Tj ET", "5 5 20 20 re B"] {
        for (shape, knockout) in [(true, false), (false, true)] {
            let resources = format!("/Font << /F 5 0 R >> /ExtGState << /G << /ca 0.75 /CA 0.5 /AIS {shape} >> >>");
            let (list, _) = read(&page_pdf(&format!("{show} {paint}"), &resources, "", std::slice::from_ref(&font)));
            let painted = leaves(&list.items);
            assert_eq!(painted.len(), 2, "{paint}");
            for (groups, _) in painted {
                assert_eq!(groups.iter().any(|g| g.knockout), knockout, "{paint}: AIS {shape}");
            }
        }
    }
}

/// Where the stroke overprints and has the opacity of the fill, the group has that opacity and the two
/// in it are opaque, so that the stroke leaves the fill on the plates it has no ink for (ISO 32000-2
/// §11.7.4.4). At another opacity, or without overprint, the stroke replaces the fill.
#[test]
fn an_overprinting_stroke_at_the_opacity_of_the_fill_leaves_the_fill() {
    let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec();
    let pattern = "/Pattern << /P << /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceCMYK \
        /Coords [0 0 40 0] /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0 0] /C1 [0.5 0 0 0] /N 1 >> \
        /Extend [true true] /BBox [0 0 20 20] >> >> >>";
    let unclipped = pattern.replace(" /BBox [0 0 20 20]", "");
    for (paint, stroke, pattern, clips) in [
        ("BT /F 20 Tf 2 Tr 5 5 Td (I) Tj ET", "1 0 0 0 K", "", 0),
        ("5 5 20 20 re B", "1 0 0 0 K", "", 0),
        ("5 5 20 20 re B", "/Pattern CS /P SCN", pattern, 2),
        ("5 5 20 20 re B", "/Pattern CS /P SCN", unclipped.as_str(), 0),
    ] {
        for (state, knockout, opacity, inside) in [
            ("/OP true", false, 1.0, [1.0, 1.0]),
            ("/ca 0.5 /CA 0.5 /OP true", false, 0.5, [1.0, 1.0]),
            ("/ca 0.5 /CA 0.25 /OP true", true, 1.0, [0.5, 0.25]),
            ("/ca 0.5 /CA 0.5", true, 1.0, [0.5, 0.5]),
        ] {
            let resources = format!("/Font << /F 5 0 R >> {pattern} /ExtGState << /G << /OPM 1 {state} >> >>");
            let content = format!("/G gs 0 1 0 0 k {stroke} 2 w {paint}");
            let (list, _) = read(&page_pdf(&content, &resources, "", std::slice::from_ref(&font)));
            let items = if !knockout && opacity == 1.0 {
                assert_eq!(list.items.len(), 2, "{state}: {stroke} {paint}");
                &list.items
            } else {
                let [Item::Group(group)] = list.items.as_slice() else { panic!("{state}: {stroke} {paint}: {:?}", list.items) };
                assert_eq!((group.knockout, group.opacity), (knockout, opacity), "{state}: {stroke} {paint}");
                &group.children
            };
            let painted = leaves(items);
            let opacities: Vec<f32> = painted.iter().map(|(groups, _)| groups.iter().map(|g| g.opacity).product()).collect();
            assert_eq!(opacities, inside, "{state}: {stroke} {paint}");
            let (groups, item) = &painted[1];
            assert_eq!(groups.iter().filter(|g| g.clip.is_some()).count(), clips, "{state}: {stroke} {paint}");
            let Item::Fill(fill) = item else { panic!("expected a stroke outline: {item:?}") };
            assert_eq!(fill.overprint.nonzero, pattern.is_empty(), "{state}: {stroke} {paint}");
        }
    }
}

/// A stroke in a tiling pattern has the stroke's opacity, whether its cells are read as an image or
/// one by one, so over an opaque fill it is in a knockout group. The part of an opaque mesh's image
/// that is left out is no opacity: such a stroke overprints the fill.
#[test]
fn a_tiling_stroke_has_the_opacity_of_the_stroke_and_a_mesh_stroke_overprints() {
    let tiling =
        stream("/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 0.1 0.1] /XStep 0.1 /YStep 0.1 /Resources << >>", b"1 0 0 0 k 0 0 0.1 0.1 re f");
    // A cyan triangle covers only part of the stroke's bounding box.
    let mesh = stream(
        "/ShadingType 4 /ColorSpace /DeviceCMYK /BitsPerCoordinate 8 /BitsPerComponent 8 /BitsPerFlag 8 \
        /Decode [0 40 0 40 0 1 0 1 0 1 0 1]",
        &[0, 0, 0, 255, 0, 0, 0, 0, 255, 0, 255, 0, 0, 0, 0, 0, 255, 255, 0, 0, 0],
    );
    let resources = "/Pattern << /P 5 0 R /M << /PatternType 2 /Shading 6 0 R >> >> \
        /ExtGState << /Half << /OP true /CA 0.5 >> /Opaque << /CA 1 >> >>";
    let content = "/Half gs 0 1 0 0 k /Pattern CS /P SCN 2 w 5 5 20 20 re B /Opaque gs /M SCN 5 5 20 20 re B";
    let (list, report) = read(&page_pdf(content, resources, "", &[tiling, mesh.clone()]));
    assert_eq!(report.rasterized_tilings, 1);
    assert_eq!(report.rasterized_shadings, 1);
    let painted = leaves(&list.items);
    let [_, (tiling_groups, Item::Image(_)), _, (mesh_groups, Item::Image(mesh_image))] = painted.as_slice() else {
        panic!("expected a solid fill before each rasterized stroke")
    };
    let look = |groups: &[&GroupItem]| (groups.iter().any(|g| g.knockout), groups.iter().map(|g| g.opacity).product::<f32>());
    assert_eq!(look(tiling_groups), (true, 0.5));
    assert!(mesh_image.smask.is_some());
    assert_eq!(look(mesh_groups), (false, 1.0));

    let cells =
        stream("/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 40 40] /XStep 40 /YStep 40 /Resources << >>", b"1 0 0 0 k 0 0 40 40 re f");
    let (list, report) = read(&page_pdf(content, resources, "", &[cells, mesh]));
    assert_eq!(report.rasterized_tilings, 0);
    let painted = leaves(&list.items);
    assert!(matches!(painted[1].1, Item::Fill(_)), "{:?}", painted[1].1);
    assert_eq!(look(&painted[1].0), (true, 0.5));
}

/// The text that a glyph of a Type 3 font stands for does not change how its colors overprint: a stroke
/// in a pattern whose cell shows such a glyph leaves the fill as one whose cell has the same outline.
#[test]
fn a_type3_glyph_in_the_cell_of_an_overprinting_stroke_leaves_the_fill() {
    let font = b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] \
        /CharProcs << /a 7 0 R >> /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 \
        /Widths [1000] /Resources << >> >>"
        .to_vec();
    let glyph = stream("", b"1000 0 d0 1 0 0 0 k 0 0 1000 1000 re f");
    let resources = "/Pattern << /P 5 0 R >> /ExtGState << /Half << /OP true /OPM 1 /ca 0.5 /CA 0.5 >> >>";
    let content = "/Half gs 0 1 0 0 k /Pattern CS /P SCN 2 w 5 5 20 20 re B";
    for (cell, text) in [("1 0 0 0 k 0 0 40 40 re f", None), ("BT /T 40 Tf (a) Tj ET", Some("a"))] {
        let cells = stream(
            "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 40 40] /XStep 40 /YStep 40 /Resources << /Font << /T 6 0 R >> >>",
            cell.as_bytes(),
        );
        let (list, report) = read(&page_pdf(content, resources, "", &[cells, font.clone(), glyph.clone()]));
        assert_eq!(report.rasterized_tilings, 0, "{cell}");
        let [Item::Group(group)] = list.items.as_slice() else { panic!("{cell}: {:?}", list.items) };
        assert_eq!((group.knockout, group.opacity), (false, 0.5), "{cell}");
        let painted = leaves(&list.items);
        assert_eq!(painted.len(), 2, "{cell}: {painted:?}");
        assert_eq!(painted[1].0.iter().find_map(|group| group.actual_text.as_deref()), text, "{cell}");
    }
}

/// A glyph of a Type 3 font that takes the color of the text has the opacity of the graphics state once,
/// in a tiling pattern and in a gradient that is clipped, as in a color.
#[test]
fn a_type3_glyph_in_a_pattern_has_the_opacity_of_the_text() {
    let font = b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] \
        /CharProcs << /a 6 0 R >> /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 \
        /Widths [1000] /Resources << >> >>"
        .to_vec();
    let glyph = stream("", b"1000 0 0 0 1000 1000 d1 100 100 700 700 re f");
    let cells =
        stream("/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 40 40] /XStep 40 /YStep 40 /Resources << >>", b"1 0 0 0 k 0 0 40 40 re f");
    let resources = "/Font << /T 5 0 R >> /ExtGState << /Half << /ca 0.5 >> >> \
        /Pattern << /Cells 7 0 R /Clipped << /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceCMYK \
        /Coords [0 0 40 0] /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0 0] /C1 [0.5 0 0 0] /N 1 >> \
        /Extend [true true] /BBox [0 0 20 20] >> >> >>";
    let objects = [font, glyph, cells];
    for color in ["1 0 0 0 k", "/Pattern cs /Cells scn", "/Pattern cs /Clipped scn"] {
        let content = format!("/Half gs {color} BT /T 20 Tf 5 5 Td (a) Tj ET");
        let (list, _) = read(&page_pdf(&content, resources, "", &objects));
        let opacities: Vec<f32> = leaves(&list.items).iter().map(|(groups, _)| groups.iter().map(|g| g.opacity).product()).collect();
        assert_eq!(opacities, [0.5], "{color}");
    }
}

/// A page draws one image three times, and then one that differs in one sample. The first three
/// draws hold the same samples and the same alpha, also when the soft mask is resampled.
#[test]
fn draws_of_the_same_image_share_their_samples() {
    let image = |mask: u32, data: &[u8]| {
        let dict = format!("/Type /XObject /Subtype /Image /Width 2 /Height 2 /BitsPerComponent 8 /ColorSpace /DeviceCMYK /SMask {mask} 0 R");
        stream(&dict, data)
    };
    let alpha = |width: u32, data: &[u8]| {
        stream(&format!("/Type /XObject /Subtype /Image /Width {width} /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray"), data)
    };
    let samples: Vec<u8> = (0..16).collect();
    let mut other = samples.clone();
    other[15] = 99;
    let content = "10 0 0 10 0 0 cm /A Do 1 0 0 1 1 0 cm /A Do 1 0 0 1 1 0 cm /A Do 1 0 0 1 0 1 cm /B Do";
    let resources = "/XObject << /A 5 0 R /B 6 0 R >>";
    let pdf = page_pdf(content, resources, "", &[image(7, &samples), image(7, &other), alpha(1, &[128])]);
    let (list, report) = read(&pdf);
    let drawn = images(&list);
    assert_eq!((drawn.len(), report.images, report.resampled_masks), (4, 4, 4));
    assert_eq!(drawn[0].samples[..], samples[..]);
    assert_eq!(drawn[3].samples[..], other[..]);
    let first_alpha = drawn[0].smask.as_ref().unwrap();
    assert_eq!(first_alpha[..], [128; 4]);
    for (at, shares) in [(1, true), (2, true), (3, false)] {
        assert_eq!(Arc::ptr_eq(&drawn[at].samples, &drawn[0].samples), shares, "draw {at}");
        assert!(Arc::ptr_eq(drawn[at].smask.as_ref().unwrap(), first_alpha), "draw {at}");
    }
    let places: Vec<f64> = drawn.iter().map(|image| image.transform.translation().x).collect();
    assert_eq!(places, [0.0, 10.0, 20.0, 20.0], "each draw keeps its place");
}

/// A stencil mask of too many rectangles to trace is read as an image, and its draws share it too.
#[test]
fn draws_of_the_same_detailed_stencil_share_it() {
    let rows: Vec<u8> = (0..128).flat_map(|row| [if row % 2 == 0 { 0xaa } else { 0x55 }; 16]).collect();
    let stencil = stream("/Type /XObject /Subtype /Image /ImageMask true /Width 128 /Height 128 /BitsPerComponent 1", &rows);
    let content = "0 0 0 1 k 10 0 0 10 0 0 cm /A Do 1 0 0 1 1 0 cm /A Do";
    let (list, report) = read(&page_pdf(content, "/XObject << /A 5 0 R >>", "", &[stencil]));
    let drawn = images(&list);
    assert_eq!((drawn.len(), report.stencils), (2, 2));
    assert!(Arc::ptr_eq(&drawn[0].samples, &drawn[1].samples));
    assert!(Arc::ptr_eq(drawn[0].smask.as_ref().unwrap(), drawn[1].smask.as_ref().unwrap()));
}

/// Sixteen draws of an image with 4 MiB of samples take less than twice the peak memory of one.
#[cfg(target_os = "linux")]
#[test]
fn a_page_that_repeats_a_large_image_holds_it_once() {
    use craft_testkit::peak_memory;

    peak_memory::isolated("integration::flatten_pdf::a_page_that_repeats_a_large_image_holds_it_once", || {
        const SIDE: usize = 1024;
        let image = stream(
            &format!("/Type /XObject /Subtype /Image /Width {SIDE} /Height {SIDE} /BitsPerComponent 8 /ColorSpace /DeviceCMYK"),
            &vec![7; SIDE * SIDE * 4],
        );
        let page = |draws: usize| page_pdf(&"/A Do ".repeat(draws), "/XObject << /A 5 0 R >>", "", std::slice::from_ref(&image));
        let (one, many) = (page(1), page(16));
        let grown = |pdf: &[u8], draws: usize| {
            let (list, grown) = peak_memory::growth(|| read(pdf).0);
            assert_eq!(images(&list).len(), draws);
            grown
        };
        // Read once before the measurement: what the first read sets up is kept.
        grown(&one, 1);
        let once = grown(&one, 1);
        let repeated = grown(&many, 16);
        assert!(repeated < 2 * once, "one draw took {once} bytes, 16 draws {repeated}");
    });
}

/// The masks of stencils whose pattern paints nothing are not kept: eight different ones of 1 MiB take
/// less than twice the peak memory of one.
#[cfg(target_os = "linux")]
#[test]
fn stencils_of_an_empty_pattern_are_not_kept() {
    use craft_testkit::peak_memory;

    peak_memory::isolated("integration::flatten_pdf::stencils_of_an_empty_pattern_are_not_kept", || {
        const SIDE: usize = 1024;
        // Object 5 is a pattern with an empty cell, and object 6 + k a stencil. Its rows alternate, so it
        // has too many rectangles to trace, and row k is full.
        let page = |stencils: usize| {
            let pattern = "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 20 20] /XStep 20 /YStep 20 /Resources << >>";
            let mut objects = vec![stream(pattern, b"")];
            for k in 0..stencils {
                let row = |row: usize| if row == k { 0xff } else { [0xaa, 0x55][row % 2] };
                let data: Vec<u8> = (0..SIDE).flat_map(|at| [row(at); SIDE / 8]).collect();
                let dict = format!("/Type /XObject /Subtype /Image /ImageMask true /Width {SIDE} /Height {SIDE} /BitsPerComponent 1");
                objects.push(stream(&dict, &data));
            }
            let content: String = (0..stencils).map(|k| format!("/A{k} Do ")).collect();
            let named: String = (0..stencils).map(|k| format!("/A{k} {} 0 R ", 6 + k)).collect();
            let resources = format!("/Pattern << /P 5 0 R >> /XObject << {named}>>");
            page_pdf(&format!("/Pattern cs /P scn 40 0 0 40 0 0 cm {content}"), &resources, "", &objects)
        };
        let (one, many) = (page(1), page(8));
        let grown = |pdf: &[u8], stencils: usize| {
            let ((list, report), grown) = peak_memory::growth(|| read(pdf));
            assert_eq!((list.items.len(), report.stencils), (0, stencils));
            grown
        };
        // Read once before the measurement: what the first read sets up is kept.
        grown(&one, 1);
        let once = grown(&one, 1);
        let repeated = grown(&many, 8);
        assert!(repeated < 2 * once, "one stencil took {once} bytes, 8 stencils {repeated}");
    });
}

/// Tiling patterns with so many cells that each is read as an image do not keep the 4 MiB of samples in
/// their cells: eight of them take less than twice the peak memory of one.
#[cfg(target_os = "linux")]
#[test]
fn images_in_the_cells_of_rasterized_tilings_are_not_kept() {
    use craft_testkit::peak_memory;

    peak_memory::isolated("integration::flatten_pdf::images_in_the_cells_of_rasterized_tilings_are_not_kept", || {
        const SIDE: usize = 1024;
        // Object 5 + 2k is a pattern, and the next one the image that it draws, all of the value k.
        let page = |patterns: usize| {
            let mut objects = Vec::new();
            for k in 0..patterns {
                let dict = format!(
                    "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 0.1 0.1] /XStep 0.1 /YStep 0.1 /Resources << /XObject << /A {} 0 R >> >>",
                    6 + 2 * k
                );
                objects.push(stream(&dict, b"0.1 0 0 0.1 0 0 cm /A Do"));
                let dict = format!(
                    "/Type /XObject /Subtype /Image /Width {SIDE} /Height {SIDE} /BitsPerComponent 8 /ColorSpace /DeviceCMYK /Filter /RunLengthDecode"
                );
                // 128 copies of the value each time, then the end of the data.
                let mut data = [129, u8::try_from(k).unwrap()].repeat(SIDE * SIDE * 4 / 128);
                data.push(128);
                objects.push(stream(&dict, &data));
            }
            let content: String = (0..patterns).map(|k| format!("/Pattern cs /P{k} scn 0 0 40 40 re f ")).collect();
            let named: String = (0..patterns).map(|k| format!("/P{k} {} 0 R ", 5 + 2 * k)).collect();
            page_pdf(&content, &format!("/Pattern << {named}>>"), "", &objects)
        };
        let (one, many) = (page(1), page(8));
        let options = ReadOptions { raster_dpi: 72.0, ..Default::default() };
        let grown = |pdf: &[u8], patterns: usize| {
            let ((_, report), grown) = peak_memory::growth(|| read_page(pdf, 0, &options).unwrap());
            assert_eq!((report.images, report.rasterized_tilings), (patterns, patterns));
            grown
        };
        // Read once before the measurement: what the first read sets up is kept.
        grown(&one, 1);
        let once = grown(&one, 1);
        let repeated = grown(&many, 8);
        assert!(repeated < 2 * once, "one pattern took {once} bytes, 8 patterns {repeated}");
    });
}

#[test]
fn opaque_items_separate_as_the_source() {
    for id in ["S01", "S04", "D06", "S13"] {
        let source = scene_pdf(id);
        let (list, _) = read(&source);
        let copy = write_fills(&list);
        let (a, b) = (plates(&source, 0, 36.0, &Options::default()).unwrap(), plates(&copy, 0, 36.0, &Options::default()).unwrap());
        assert_eq!(a.planes.len(), b.planes.len(), "{id}: plates");
        for (k, (pa, pb)) in a.planes.iter().zip(&b.planes).enumerate() {
            let differ = pa.iter().zip(pb).filter(|(x, y)| x.abs_diff(**y) > 8).count();
            assert!(differ * 100 < pa.len(), "{id}: plate {k} differs in {differ} of {} pixels", pa.len());
        }
    }
}

/// A one-page PDF with `content` and `resources`; `objects` are numbered from 5.
fn raw_pdf(content: &str, resources: &str, objects: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    out.extend_from_slice(b"1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n");
    out.extend_from_slice(b"2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n");
    out.extend_from_slice(
        format!("3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 120] /Contents 4 0 R /Resources << {resources} >> >> endobj\n").as_bytes(),
    );
    out.extend_from_slice(format!("4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n", content.len()).as_bytes());
    for (i, body) in objects.iter().enumerate() {
        out.extend_from_slice(format!("{} 0 obj {body} endobj\n", i + 5).as_bytes());
    }
    out.extend_from_slice(b"trailer << /Root 1 0 R >>\n%%EOF");
    out
}

#[test]
fn page_overprint_is_set_and_takes_effect_as_read() {
    use craft_prepress::flatten::PageOverprint;
    let page = |gs: &str| {
        let pdf = raw_pdf("/GS1 gs 0 0 0 1 k 10 10 50 50 re f", &format!("/ExtGState << /GS1 << {gs} >> >>"), &[]);
        read(&pdf).0.overprint()
    };
    let answer = |set, takes_effect| PageOverprint { set, takes_effect };
    assert_eq!(page("/CA 1"), answer(false, false), "no overprint");
    assert_eq!(page("/op true"), answer(true, false), "DeviceCMYK at mode 0 over process plates alone");
    assert_eq!(page("/op true /OPM 1"), answer(true, true), "mode 1 leaves the zero components");
    assert_eq!(read(&scene_pdf("S04")).0.overprint(), answer(true, true), "a spot over the page");
}

#[test]
fn stencil_fallback_keeps_a_small_tints_ink_as_the_traced_fill_does() {
    use craft_prepress::flatten::PageOverprint;
    // A tint that rounds to zero as an 8-bit sample; every component nonzero, so under nonzero
    // overprint mode the paint names all four process plates and leaves none.
    let page = |w: usize, rows: [&str; 2]| {
        let hex: String = (0..w).map(|y| rows[y % 2]).collect();
        let mask = format!(
            "<< /Type /XObject /Subtype /Image /Width {w} /Height {w} /ImageMask true /BitsPerComponent 1 /Filter /ASCIIHexDecode /Length {} >> stream\n{hex}>\nendstream",
            hex.len() + 1
        );
        let pdf = raw_pdf(
            "/GS1 gs 0.001 1 1 1 k q 100 0 0 100 10 10 cm /Im1 Do Q",
            "/ExtGState << /GS1 << /op true /OPM 1 >> >> /XObject << /Im1 5 0 R >>",
            &[mask],
        );
        let (list, _) = read(&pdf);
        let image = leaves(&list.items).iter().any(|(_, item)| matches!(item, Item::Image(_)));
        (image, list.overprint())
    };
    let solid = page(2, ["00", "00"]);
    // A 128-pixel checkerboard: 8,192 one-pixel runs, past the traced-rectangle cap.
    let rows = ["55".repeat(16), "AA".repeat(16)];
    let checker = page(128, [&rows[0], &rows[1]]);
    let expect = PageOverprint { set: true, takes_effect: false };
    assert_eq!(solid, (false, expect), "traced into a fill");
    assert_eq!(checker, (true, expect), "the image fallback names the same inks");
}
