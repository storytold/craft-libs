//! The PDF-in adapter on plate-test scenes and hand-written pages: display list structure, ink
//! colors, overprint and group attributes, and plates of opaque items written back.
#![cfg(feature = "flatten")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use craft_pdf::syntax::object::{Name, Object};
use craft_pdf::write::backend::blend::Overprint as KOverprint;
use craft_pdf::write::backend::geom::PathBuilder;
use craft_pdf::write::backend::page::PageSettings;
use craft_pdf::write::backend::paint::{Fill, FillRule as KFillRule};
use craft_pdf::write::{Metadata, Writer};
use craft_plate_test::reference::{self, Context};
use craft_plate_test::scene;
use craft_prepress::flatten::kurbo::{BezPath, PathEl, Point};
use craft_prepress::flatten::pdf::{ReadOptions, ReadReport, read_page};
use craft_prepress::flatten::write::{WriteError, page_pdf};
use craft_prepress::flatten::{DisplayList, FillItem, FillRule, GroupItem, ImageItem, Item, Paint};
use craft_prepress::flatten::{FlattenPageOptions, Mesh, flatten_page};
use craft_prepress::{CmsConversion, InkColor, InkId, Options, Process, plates, to_pdf_color};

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

fn fill_items(list: &DisplayList) -> Vec<(Vec<&GroupItem>, &FillItem)> {
    leaves(&list.items)
        .into_iter()
        .filter_map(|(groups, item)| match item {
            Item::Fill(f) => Some((groups, f)),
            _ => None,
        })
        .collect()
}

fn ink(p: Process) -> InkId {
    InkId::process(p)
}

fn cmyk_color(c: f32, m: f32, y: f32, k: f32) -> InkColor {
    InkColor::Tints(vec![(ink(Process::Cyan), c), (ink(Process::Magenta), m), (ink(Process::Yellow), y), (ink(Process::Black), k)])
}

/// A one-page PDF from raw content and resources, objects numbered from 5.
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

fn stream(dict: &str, data: &str) -> String {
    format!("<< {dict} /Length {} >> stream\n{data}\nendstream", data.len())
}

fn images(list: &DisplayList) -> Vec<(Vec<&GroupItem>, &ImageItem)> {
    leaves(&list.items)
        .into_iter()
        .filter_map(|(groups, item)| match item {
            Item::Image(im) => Some((groups, im)),
            _ => None,
        })
        .collect()
}

fn tint(tints: &[(InkId, f32)], id: InkId) -> f32 {
    tints.iter().find(|t| t.0 == id).map_or(0.0, |t| t.1)
}

/// A square Coons patch over 0..100 with corners `colors` (hex, in patch order), as a Type 6
/// shading in `space`.
fn coons_square(space: &str, decode: &str, colors: &str) -> String {
    let points = "00 00 00 55 00 AA 00 FF 55 FF AA FF FF FF FF AA FF 55 FF 00 AA 00 55 00";
    hex_image_free(
        &format!("/ShadingType 6 /ColorSpace {space} /BitsPerCoordinate 8 /BitsPerComponent 8 /BitsPerFlag 8 /Decode [0 100 0 100 {decode}]"),
        &format!("00 {points} {colors}"),
    )
}

fn meshes(list: &DisplayList) -> Vec<&Mesh> {
    fill_items(list)
        .into_iter()
        .filter_map(|(_, f)| match &f.paint {
            Paint::Mesh(m) => Some(m.as_ref()),
            _ => None,
        })
        .collect()
}

/// `pdf` read, flattened and written again.
fn flattened(pdf: &[u8]) -> Vec<u8> {
    flatten_page(pdf, 0, &FlattenPageOptions::default()).unwrap().0
}

/// The type, color space family and colorants of each shading in `pdf`, and whether `pdf`
/// holds an image.
fn shadings(pdf: &[u8]) -> (Vec<(i32, String, Vec<String>)>, bool) {
    let doc = craft_pdf::syntax::Pdf::new(Arc::new(pdf.to_vec())).unwrap();
    let (mut found, mut image) = (Vec::new(), false);
    let name = |o: Option<&Object<'_>>| match o {
        Some(Object::Name(n)) => n.as_str().to_owned(),
        _ => String::new(),
    };
    for object in doc.objects() {
        let Object::Stream(stream) = object else { continue };
        let dict = stream.dict();
        image |= dict.get::<Name<'_>>(b"Subtype".as_slice()).is_some_and(|n| n.as_str() == "Image");
        let Some(kind) = dict.get::<i32>(b"ShadingType".as_slice()) else { continue };
        let (family, names) = match dict.get::<Object<'_>>(b"ColorSpace".as_slice()) {
            Some(Object::Array(a)) => {
                let items: Vec<Object<'_>> = a.iter::<Object<'_>>().collect();
                let names = match items.get(1) {
                    Some(Object::Array(names)) => names.iter::<Name<'_>>().map(|n| n.as_str().to_owned()).collect(),
                    other => vec![name(other)],
                };
                (name(items.first()), names)
            }
            other => (name(other.as_ref()), Vec::new()),
        };
        found.push((kind, family, names));
    }
    (found, image)
}

#[test]
fn cmyk_coons_mesh_is_written_as_a_type_6_shading() {
    let objects = [coons_square("/DeviceCMYK", "0 1 0 1 0 1 0 1", "FF000000 00FF0000 0000FF00 000000FF")];
    let pdf = raw_pdf("q 1 0 0 1 10 10 cm /Sh1 sh Q", "/Shading << /Sh1 5 0 R >>", &objects);
    let (list, report) = read(&pdf);
    assert!(images(&list).is_empty());
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (1, 0));
    let found = meshes(&list);
    assert_eq!(found.len(), 1);
    // DeviceCMYK is its inks, so the patch isn't split.
    let [patch] = found[0].patches.as_slice() else { panic!("{:?}", found[0]) };
    // Page space runs down from the top of the 120 pt page.
    assert_eq!((patch.points[0], patch.points[6]), (Point::new(10.0, 110.0), Point::new(110.0, 10.0)));
    let expect = [cmyk_color(1.0, 0.0, 0.0, 0.0), cmyk_color(0.0, 1.0, 0.0, 0.0), cmyk_color(0.0, 0.0, 1.0, 0.0), cmyk_color(0.0, 0.0, 0.0, 1.0)];
    assert_eq!(patch.colors, expect);

    let (found, image) = shadings(&flattened(&pdf));
    assert_eq!(found, vec![(6, "DeviceCMYK".to_owned(), vec![])]);
    assert!(!image);
}

#[test]
fn a_tensor_mesh_is_a_vector_only_where_it_is_a_coons_mesh() {
    // The square, its inner points p11, p12, p22 and p21 after the boundary.
    let tensor = |inner: &str| {
        let boundary = "00 00 00 55 00 AA 00 FF 55 FF AA FF FF FF FF AA FF 55 FF 00 AA 00 55 00";
        let shading = hex_image_free(
            "/ShadingType 7 /ColorSpace /DeviceCMYK /BitsPerCoordinate 8 /BitsPerComponent 8 /BitsPerFlag 8 /Decode [0 100 0 100 0 1 0 1 0 1 0 1]",
            &format!("00 {boundary} {inner} FF000000 00FF0000 0000FF00 000000FF"),
        );
        raw_pdf("q 1 0 0 1 10 10 cm /Sh1 sh Q", "/Shading << /Sh1 5 0 R >>", &[shading])
    };
    let pdf = tensor("55 55 55 AA AA AA AA 55");
    let (list, report) = read(&pdf);
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (1, 0));
    assert_eq!(meshes(&list)[0].patches.len(), 1);
    assert!(!separates_like_the_source(&pdf), "no image");
    // p11 pulled off the implied point.
    let pdf = tensor("90 20 55 AA AA AA AA 55");
    let (list, report) = read(&pdf);
    assert_eq!((report.vector_meshes, report.rasterized_shadings, images(&list).len()), (0, 1, 1));
    assert!(separates_like_the_source(&pdf), "an image");
}

/// The plates of `pdf` and of `pdf` flattened, within three levels at each pixel `edge` gives
/// for 3 to 97 (in points), all of them painted in the source.
fn edge_is_painted_like_the_source(pdf: &[u8], edge: impl Fn(f64) -> (f64, f64)) {
    let flat = flattened(pdf);
    for dpi in [72.0, 144.0] {
        let (source, written) = (plates(pdf, 0, dpi, &Options::default()).unwrap(), plates(&flat, 0, dpi, &Options::default()).unwrap());
        let scale = f64::from(dpi) / 72.0;
        for k in 0..=(94.0 * scale) as u32 {
            let (x, y) = edge(3.0 + f64::from(k) / scale);
            let (x, y) = ((x * scale).floor() as u32, (y * scale).floor() as u32);
            // The pixels on the edge and to its left and right.
            for x in x - 1..=x + 1 {
                let at = Process::ALL.map(|p| (source.tint(ink(p), x, y).unwrap(), written.tint(ink(p), x, y).unwrap()));
                assert!(at.iter().any(|(a, _)| *a > 0), "unpainted at ({x}, {y}), {dpi} dpi");
                assert!(at.iter().all(|(a, b)| a.abs_diff(*b) <= 3), "at ({x}, {y}), {dpi} dpi: {at:?}");
            }
        }
    }
}

#[test]
fn triangle_meshes_stay_images_and_keep_their_shared_edge() {
    let corners = "/ColorSpace /DeviceCMYK /BitsPerCoordinate 8 /BitsPerComponent 8 /Decode [0 100 0 100 0 1 0 1 0 1 0 1]";
    // A lattice of two vertices a row, and the same two triangles free-form.
    let lattice =
        hex_image_free(&format!("/ShadingType 5 /VerticesPerRow 2 {corners}"), "00 00 FF000000  FF 00 00FF0000  00 FF 0000FF00  FF FF 000000FF");
    let free_form = hex_image_free(
        &format!("/ShadingType 4 /BitsPerFlag 8 {corners}"),
        "00 00 00 FF000000  00 00 FF 0000FF00  00 FF 00 00FF0000  00 FF FF 000000FF  00 00 FF 0000FF00  00 FF 00 00FF0000",
    );
    for mesh in [lattice, free_form] {
        // The shared edge runs through pixel corners, down the page's diagonal from (10, 10).
        let pdf = raw_pdf("q 1 0 0 1 10 10 cm /Sh1 sh Q", "/Shading << /Sh1 5 0 R >>", &[mesh]);
        let (list, report) = read(&pdf);
        assert_eq!((report.vector_meshes, report.rasterized_shadings, images(&list).len()), (0, 1, 1));
        edge_is_painted_like_the_source(&pdf, |t| (10.0 + t, 10.0 + t));
        assert!(separates_like_the_source(&pdf), "an image");
    }
}

#[test]
fn patches_split_differently_keep_their_shared_edge() {
    // Two patches either side of a bulging edge from (50, 0) to (50, 100): a uniform one, left
    // whole, and one whose conversion splits it.
    let left = "00 00 00 21 00 43 00 64 11 64 21 64 32 64 50 43 50 21 32 00 21 00 11 00 808080 808080 808080 808080";
    let right = "32 00 50 21 50 43 32 64 43 64 53 64 64 64 64 43 64 21 64 00 53 00 43 00 808080 808080 CC6666 66CC66";
    let mesh = hex_image_free(
        "/ShadingType 6 /ColorSpace /DeviceRGB /BitsPerCoordinate 8 /BitsPerComponent 8 /BitsPerFlag 8 /Decode [0 255 0 255 0 1 0 1 0 1]",
        &format!("00 {left} 00 {right}"),
    );
    let pdf = raw_pdf("q 1 0 0 1 10 10 cm /Sh1 sh Q", "/Shading << /Sh1 5 0 R >>", &[mesh]);
    let (list, report) = read(&pdf);
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (1, 0));
    assert!(meshes(&list)[0].patches.len() > 2);
    edge_is_painted_like_the_source(&pdf, |t| (60.0 + 0.9 * t * (1.0 - t / 100.0), 10.0 + t));
    assert!(!separates_like_the_source(&pdf), "no image");
}

#[test]
fn device_n_mesh_keeps_its_inks() {
    let objects = [
        coons_square("[/DeviceN [/Gold /Magenta] /DeviceCMYK 6 0 R]", "0 1 0 1", "FF00 00FF 8080 8080"),
        stream("/FunctionType 4 /Domain [0 1 0 1] /Range [0 1 0 1 0 1 0 1]", "{ pop pop 0 0 0 1 }"),
    ];
    let pdf = raw_pdf("q 1 0 0 1 10 10 cm /Sh1 sh Q", "/Shading << /Sh1 5 0 R >>", &objects);
    let (list, report) = read(&pdf);
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (1, 0));
    let gold = list.inks.lookup("Gold").unwrap();
    let [patch] = meshes(&list)[0].patches.as_slice() else { panic!() };
    let tints = |k: usize| {
        let InkColor::Tints(t) = &patch.colors[k] else { panic!() };
        (tint(t, gold), tint(t, ink(Process::Magenta)))
    };
    assert_eq!((tints(0), tints(1)), ((1.0, 0.0), (0.0, 1.0)));
    assert_eq!(tints(2), tints(3));

    let (found, image) = shadings(&flattened(&pdf));
    assert_eq!(found, vec![(6, "DeviceN".to_owned(), vec!["Magenta".to_owned(), "Gold".to_owned()])]);
    assert!(!image);
}

#[test]
fn rgb_mesh_is_split_where_its_conversion_bends_and_separates_like_the_source() {
    // Saturated corners bend the conversion past what the pieces resolve; see
    // `meshes_that_cant_be_vectors_stay_images`.
    let mesh = coons_square("/DeviceRGB", "0 1 0 1 0 1", "CC6666 66CC66 6666CC 999999");
    let pdf = raw_pdf("q 1 0 0 1 10 10 cm /Sh1 sh Q", "/Shading << /Sh1 5 0 R >>", &[mesh]);
    let (list, report) = read(&pdf);
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (1, 0));
    let pieces = meshes(&list)[0].patches.len();
    assert!(pieces > 1, "RGB to CMYK isn't linear");

    assert!(!separates_like_the_source(&pdf), "no image");

    let uniform = coons_square("/DeviceRGB", "0 1 0 1 0 1", "336699 336699 336699 336699");
    let (list, _) = read(&raw_pdf("/Sh1 sh", "/Shading << /Sh1 5 0 R >>", &[uniform]));
    assert_eq!(meshes(&list)[0].patches.len(), 1, "a uniform mesh isn't split");
}

/// Every process plate of `pdf` and of `pdf` flattened, within a level or three, over 10..110;
/// whether the flattened page holds an image.
fn separates_like_the_source(pdf: &[u8]) -> bool {
    let flat = flattened(pdf);
    let (source, written) = (plates(pdf, 0, 72.0, &Options::default()).unwrap(), plates(&flat, 0, 72.0, &Options::default()).unwrap());
    for y in (15..110).step_by(10) {
        for x in (15..110).step_by(10) {
            for p in Process::ALL {
                let (a, b) = (source.tint(ink(p), x, y).unwrap(), written.tint(ink(p), x, y).unwrap());
                assert!(a.abs_diff(b) <= 3, "{p:?} at ({x}, {y}): {a} written as {b}");
            }
        }
    }
    shadings(&flat).1
}

#[test]
fn meshes_keep_their_overprint_and_sit_under_transparency() {
    let cyan_magenta = coons_square("[/DeviceN [/Cyan /Magenta] /DeviceCMYK 6 0 R]", "0 1 0 1", "FF00 00FF FFFF 0000");
    let tint = stream("/FunctionType 4 /Domain [0 1 0 1] /Range [0 1 0 1 0 1 0 1]", "{ 0 0 }");
    let gs = "/ExtGState << /OP << /OP true /op true >> /Half << /ca 0.5 >> >>";
    // Overprinted, the mesh leaves the black under it.
    let pdf = raw_pdf(
        "0 0 0 1 k 0 0 300 120 re f /OP gs q 1 0 0 1 10 10 cm /Sh1 sh Q",
        &format!("/Shading << /Sh1 5 0 R >> {gs}"),
        &[cyan_magenta.clone(), tint.clone()],
    );
    let (_, report) = read(&pdf);
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (1, 0));
    assert!(!separates_like_the_source(&pdf), "no image");
    // Under a half-transparent yellow square, whose region is flattened to an image.
    let pdf = raw_pdf(
        "q 1 0 0 1 10 10 cm /Sh1 sh Q /Half gs 0 0 1 0 k 30 30 50 50 re f",
        &format!("/Shading << /Sh1 5 0 R >> {gs}"),
        &[cyan_magenta, tint],
    );
    assert!(separates_like_the_source(&pdf), "the transparent region is an image");
}

#[test]
fn meshes_that_cant_be_vectors_stay_images() {
    // A step in the function: no split brings the blend within tolerance.
    let step = "/Function << /FunctionType 3 /Domain [0 1] /Bounds [0.5] /Encode [0 1 0 1] /Functions [\
                << /FunctionType 2 /Domain [0 1] /C0 [1 0 0 0] /C1 [1 0 0 0] /N 1 >> \
                << /FunctionType 2 /Domain [0 1] /C0 [0 1 0 0] /C1 [0 1 0 0] /N 1 >> ] >>";
    let objects = [coons_square(&format!("/DeviceCMYK {step}"), "0 1", "00 FF FF 00")];
    let (list, report) = read(&raw_pdf("/Sh1 sh", "/Shading << /Sh1 5 0 R >>", &objects));
    assert_eq!((report.vector_meshes, report.rasterized_shadings, images(&list).len()), (0, 1, 1));

    // A conversion that still bends at the smallest piece.
    let mesh = coons_square("/DeviceRGB", "0 1 0 1 0 1", "FF0000 00FF00 0000FF FFFFFF");
    let (list, report) = read(&raw_pdf("/Sh1 sh", "/Shading << /Sh1 5 0 R >>", &[mesh]));
    assert_eq!((report.vector_meshes, report.rasterized_shadings, images(&list).len()), (0, 1, 1));

    // In a tiling cell.
    let objects = [
        stream(
            "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 100 100] /XStep 200 /YStep 200 /Resources << /Shading << /Sh1 6 0 R >> >>",
            "/Sh1 sh",
        ),
        coons_square("/DeviceCMYK", "0 1 0 1 0 1 0 1", "FF000000 00FF0000 0000FF00 000000FF"),
    ];
    let (list, report) = read(&raw_pdf("/Pattern cs /P1 scn 0 0 100 100 re f", "/Pattern << /P1 5 0 R >>", &objects));
    assert_eq!((report.tiling_cells, report.vector_meshes, report.rasterized_shadings, images(&list).len()), (1, 0, 1, 1));

    // Function-based.
    let objects = [
        stream("/ShadingType 1 /ColorSpace /DeviceGray /Domain [0 1 0 1] /Matrix [100 0 0 100 0 0] /Function 6 0 R", ""),
        stream("/FunctionType 4 /Domain [0 1 0 1] /Range [0 1]", "{ pop }"),
    ];
    let (list, report) = read(&raw_pdf("/Sh1 sh", "/Shading << /Sh1 5 0 R >>", &objects));
    assert_eq!((report.vector_meshes, report.rasterized_shadings, images(&list).len()), (0, 1, 1));
}

#[test]
fn a_narrow_band_in_a_mesh_function_is_kept() {
    // Cyan only for t in 0.125..0.375, a band no corner, edge midpoint or center of the
    // patch samples.
    let constant = |c: &str| format!("<< /FunctionType 2 /Domain [0 1] /C0 [{c}] /C1 [{c}] /N 1 >>");
    let (zero, cyan) = (constant("0 0 0 0"), constant("1 0 0 0"));
    let band = format!("/Function << /FunctionType 3 /Domain [0 1] /Bounds [0.125 0.375] /Encode [0 1 0 1 0 1] /Functions [{zero} {cyan} {zero}] >>");
    let mesh = coons_square(&format!("/DeviceCMYK {band}"), "0 1", "00 FF FF 00");
    let pdf = raw_pdf("q 1 0 0 1 10 10 cm /Sh1 sh Q", "/Shading << /Sh1 5 0 R >>", &[mesh]);
    let source = plates(&pdf, 0, 72.0, &Options::default()).unwrap();
    // t = 0.25, 85 pt up from the page's top edge.
    assert_eq!(source.tint(ink(Process::Cyan), 60, 85), Some(255));
    separates_like_the_source(&pdf);
    // The band's edges are jumps, which no piece fits, so the shading is read as an image.
    let (_, report) = read(&pdf);
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (0, 1));
    // So is a band between any two points a fixed grid over t would sample.
    let narrow = band.replace("0.125 0.375", "0.126 0.127");
    let mesh = coons_square(&format!("/DeviceCMYK {narrow}"), "0 1", "00 FF FF 00");
    let (_, report) = read(&raw_pdf("/Sh1 sh", "/Shading << /Sh1 5 0 R >>", &[mesh]));
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (0, 1));

    // A linear function stays one patch.
    let ramp = "/Function << /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [1 0 0 0] /N 1 >>";
    let mesh = coons_square(&format!("/DeviceCMYK {ramp}"), "0 1", "00 FF FF 00");
    let (list, report) = read(&raw_pdf("/Sh1 sh", "/Shading << /Sh1 5 0 R >>", &[mesh]));
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (1, 0));
    assert_eq!(meshes(&list)[0].patches.len(), 1);
}

#[test]
fn mesh_functions_are_vectors_only_where_their_pieces_are_known() {
    let read_mesh = |function: &str, objects: &[String]| {
        let mut all = vec![coons_square(&format!("/DeviceCMYK /Function {function}"), "0 1", "00 FF FF 00")];
        all.extend_from_slice(objects);
        let pdf = raw_pdf("q 1 0 0 1 10 10 cm /Sh1 sh Q", "/Shading << /Sh1 5 0 R >>", &all);
        let (list, report) = read(&pdf);
        let pieces = meshes(&list).first().map(|m| m.patches.len());
        (pdf, report.vector_meshes, report.rasterized_shadings, pieces)
    };
    // Sampled, cyan rising to t = 0.5 and falling back: split at the middle sample.
    let sampled = hex_image_free("/FunctionType 0 /Domain [0 1] /Range [0 1 0 1 0 1 0 1] /Size [3] /BitsPerSample 8", "00000000 FF000000 00000000");
    let (pdf, vectors, images, pieces) = read_mesh("6 0 R", &[sampled]);
    assert_eq!((vectors, images, pieces), (1, 0, Some(4)));
    assert!(!separates_like_the_source(&pdf), "no image");
    // Stitched linear pieces with a bend at their bound.
    let rise = |c0: &str, c1: &str| format!("<< /FunctionType 2 /Domain [0 1] /C0 [{c0} 0 0 0] /C1 [{c1} 0 0 0] /N 1 >>");
    let stitched =
        format!("<< /FunctionType 3 /Domain [0 1] /Bounds [0.5] /Encode [0 1 0 1] /Functions [{} {}] >>", rise("0", "0.8"), rise("0.8", "1"));
    let (pdf, vectors, images, pieces) = read_mesh(&stitched, &[]);
    assert_eq!((vectors, images, pieces), (1, 0, Some(4)));
    assert!(!separates_like_the_source(&pdf), "no image");
    // PostScript, linear or not, has no known pieces.
    let calculator = stream("/FunctionType 4 /Domain [0 1] /Range [0 1 0 1 0 1 0 1]", "{ 0 0 0 }");
    let (_, vectors, images, _) = read_mesh("6 0 R", &[calculator]);
    assert_eq!((vectors, images), (0, 1));
}

#[test]
fn a_mesh_function_clamped_by_its_space_is_split_where_it_clamps() {
    // Gray -0.5 to 1.5 over t: clamped to 0 below t = 0.25 and to 1 above t = 0.75, the two
    // bends cancelling at t = 0.5, the only t the unsplit patch samples between its corners.
    let ramp = "/Function << /FunctionType 2 /Domain [0 1] /C0 [-0.5] /C1 [1.5] /N 1 >>";
    let mesh = coons_square(&format!("/DeviceGray {ramp}"), "0 1", "00 FF FF 00");
    let pdf = raw_pdf("q 1 0 0 1 10 10 cm /Sh1 sh Q", "/Shading << /Sh1 5 0 R >>", &[mesh]);
    let (list, report) = read(&pdf);
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (1, 0));
    assert!(meshes(&list)[0].patches.len() > 1);
    assert!(!separates_like_the_source(&pdf), "no image");

    // The same ramp inside the space's range stays one patch.
    let ramp = "/Function << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >>";
    let mesh = coons_square(&format!("/DeviceGray {ramp}"), "0 1", "00 FF FF 00");
    let (list, report) = read(&raw_pdf("/Sh1 sh", "/Shading << /Sh1 5 0 R >>", &[mesh]));
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (1, 0));
    assert_eq!(meshes(&list)[0].patches.len(), 1);
}

#[test]
fn a_mesh_decoded_past_its_space_is_split_where_it_clamps() {
    // As above, without a function: the corners themselves decode to -0.5 and 1.5.
    let mesh = coons_square("/DeviceGray", "-0.5 1.5", "00 FF FF 00");
    let pdf = raw_pdf("q 1 0 0 1 10 10 cm /Sh1 sh Q", "/Shading << /Sh1 5 0 R >>", &[mesh]);
    let (list, report) = read(&pdf);
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (1, 0));
    assert!(meshes(&list)[0].patches.len() > 1);
    assert!(!separates_like_the_source(&pdf), "no image");

    let mesh = coons_square("/DeviceGray", "0 1", "00 FF FF 00");
    let (list, _) = read(&raw_pdf("/Sh1 sh", "/Shading << /Sh1 5 0 R >>", &[mesh]));
    assert_eq!(meshes(&list)[0].patches.len(), 1);
}

#[test]
fn spots_aliased_onto_one_ink_combine_across_the_mesh() {
    // Gold and Silver both run 0 to 1 along v; on one plate they combine as overlapping
    // halftones, 1 - (1 - v)^2, which a single patch's bilinear blend doesn't follow.
    let spots = coons_square("[/DeviceN [/Gold /Silver] /DeviceCMYK 6 0 R]", "0 1 0 1", "0000 FFFF FFFF 0000");
    let tint = stream("/FunctionType 4 /Domain [0 1 0 1] /Range [0 1 0 1 0 1 0 1]", "{ pop pop 0 0 0 1 }");
    let pdf = raw_pdf("q 1 0 0 1 10 10 cm /Sh1 sh Q", "/Shading << /Sh1 5 0 R >>", &[spots, tint]);
    let (mut list, report) = read(&pdf);
    assert_eq!((report.vector_meshes, report.rasterized_shadings), (1, 0));
    assert_eq!(meshes(&list)[0].patches.len(), 1, "the spots are the mesh's inks");
    let (gold, silver) = (list.inks.lookup("Gold").unwrap(), list.inks.lookup("Silver").unwrap());
    assert!(list.inks.alias(gold, ink(Process::Cyan)) && list.inks.alias(silver, ink(Process::Cyan)));
    let out = page_pdf(&list, Default::default(), &CmsConversion::fogra39()).unwrap();
    assert!(!shadings(&out).1, "still a mesh, not an image");
    let written = plates(&out, 0, 72.0, &Options::default()).unwrap();
    for y in (15..110).step_by(10) {
        let v = (110.0 - y as f32) / 100.0;
        let want = (255.0 * (1.0 - (1.0 - v) * (1.0 - v))).round() as i32;
        let got = i32::from(written.tint(ink(Process::Cyan), 60, y).unwrap());
        assert!((got - want).abs() <= 3, "v = {v}: {got}, not {want}");
    }

    // The writer has no image fallback: a mesh it can't split within the patch limit, or
    // with an All corner, is an error, each with its own message.
    fn each_mesh(items: &mut [Item], edit: &dyn Fn(&mut Mesh)) -> usize {
        let mut n = 0;
        for item in items {
            match item {
                Item::Group(g) => n += each_mesh(&mut g.children, edit),
                Item::Fill(f) => {
                    if let Paint::Mesh(m) = &mut f.paint {
                        edit(Arc::make_mut(m));
                        n += 1;
                    }
                }
                _ => {}
            }
        }
        n
    }
    let edited = |list: &DisplayList, edit: &dyn Fn(&mut Mesh)| {
        let mut list = list.clone();
        assert_eq!(each_mesh(&mut list.items, edit), 1);
        page_pdf(&list, Default::default(), &CmsConversion::fogra39())
    };
    let error = |r: Result<Vec<u8>, WriteError>| match r {
        Err(WriteError::Unsupported(what)) => what,
        other => panic!("{:?}", other.map(|_| ())),
    };
    let many = edited(&list, &|m| m.patches = vec![m.patches[0].clone(); 65536]);
    assert_eq!(error(many), "a mesh whose inks combine past the patch limit");
    let all = edited(&list, &|m| m.patches[0].colors[0] = InkColor::All(1.0));
    assert_eq!(error(all), "a mesh corner of the All or None colorant");
}

fn hex_image_free(dict: &str, hex: &str) -> String {
    stream(&format!("{dict} /Filter /ASCIIHexDecode"), &format!("{hex}>"))
}
