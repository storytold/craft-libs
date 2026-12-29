//! A picture's crop and wrap outline are measured in the picture's own size.

use craft_wordmodel::Document;
use craft_wordmodel::para::{InlineObject, Wrap};
use craft_wordmodel::wrap::WrapPolygon;

use crate::text::tests::{NS_T, content_of, export_model, zip_of};

/// A 400 × 200 pixel picture, a JPEG or a PNG, stating `ppi` pixels per inch, if any.
fn picture(jpeg: bool, ppi: Option<u16>) -> Vec<u8> {
    picture_of(400, 200, jpeg, ppi)
}

/// [`picture`], `w` × `h` pixels.
fn picture_of(w: u32, h: u32, jpeg: bool, ppi: Option<u16>) -> Vec<u8> {
    let mut b = Vec::new();
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([200, 80, 40]));
    img.write_to(&mut std::io::Cursor::new(&mut b), if jpeg { image::ImageFormat::Jpeg } else { image::ImageFormat::Png }).unwrap();
    if jpeg {
        // The JFIF density: its unit (1 = inch, 0 = none), then across and down.
        assert_eq!(&b[6..10], b"JFIF");
        b[13] = u8::from(ppi.is_some());
        let d = ppi.unwrap_or(1).to_be_bytes();
        b[14..18].copy_from_slice(&[d[0], d[1], d[0], d[1]]);
    } else if let Some(ppi) = ppi {
        // A `pHYs` chunk after the header chunk.
        let per_metre = (f32::from(ppi) / 0.0254).round() as u32;
        let mut chunk = b"pHYs".to_vec();
        chunk.extend(per_metre.to_be_bytes());
        chunk.extend(per_metre.to_be_bytes());
        chunk.push(1);
        let mut crc = flate2::Crc::new();
        crc.update(&chunk);
        chunk.extend(crc.sum().to_be_bytes());
        b.splice(33..33, 9u32.to_be_bytes().into_iter().chain(chunk));
    }
    b
}

/// A document of one picture 2 inches wide with `style`, and `inner` in its frame.
fn document(picture: &[u8], style: &str, inner: &str) -> Document {
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink"><office:automatic-styles><style:style style:name="fr1" style:family="graphic"><style:graphic-properties style:wrap="parallel" style:horizontal-pos="left" style:horizontal-rel="paragraph" {style}/></style:style></office:automatic-styles><office:body><office:text><text:p><draw:frame draw:style-name="fr1" text:anchor-type="paragraph" svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/p"/>{inner}</draw:frame>Text around it.</text:p></office:text></office:body></office:document-content>"#
    );
    crate::text::import(&zip_of(&[("content.xml", content.as_bytes()), ("Pictures/p", picture)])).unwrap()
}

/// `attr`'s value in `xml`.
fn value<'a>(xml: &'a str, attr: &str) -> &'a str {
    let at = xml.find(&format!("{attr}=\"")).unwrap_or_else(|| panic!("no {attr}: {xml}")) + attr.len() + 2;
    xml[at..].split('"').next().unwrap()
}

/// The first picture's crop, wrap and outline.
fn look(d: &Document) -> ([f32; 4], Wrap, Option<Vec<[i32; 2]>>) {
    let p = d.body[0].as_para().unwrap();
    p.objects
        .iter()
        .find_map(|o| match o {
            InlineObject::Image { crop, float, .. } => Some((*crop, float.wrap, float.wrap_polygon.as_ref().map(|p| p.points.clone()))),
            _ => None,
        })
        .unwrap()
}

#[test]
fn a_crop_is_measured_by_the_resolution_the_picture_states() {
    for jpeg in [true, false] {
        for ppi in [None, Some(72), Some(300)] {
            // The left half cut off, in lengths of the picture's own size.
            let half = 200.0 / f32::from(ppi.unwrap_or(96));
            let doc = document(&picture(jpeg, ppi), &format!(r#"fo:clip="rect(0in, 0in, 0in, {half}in)""#), "");
            let (crop, ..) = look(&doc);
            assert!((crop[0] - 0.5).abs() < 0.01 && crop[1..] == [0.0; 3], "{jpeg} {ppi:?} {crop:?}");
            let saved = export_model(&doc).unwrap();
            let xml = content_of(&saved);
            let left: f32 = value(&xml, "fo:clip").trim_end_matches("pt)").rsplit(' ').next().unwrap().parse().unwrap();
            assert!((left - half * 72.0).abs() < 0.1, "{jpeg} {ppi:?} {left}");
            let (back, ..) = look(&crate::text::import(&saved).unwrap());
            assert!((back[0] - crop[0]).abs() < 0.01, "{jpeg} {ppi:?} {back:?}");
        }
    }
}

#[test]
fn a_wrap_outline_is_measured_in_the_pictures_own_size() {
    const TIGHT: &str = r#"style:wrap-contour="true" style:wrap-contour-mode="outside""#;
    // With no outline of its own, a tightly wrapped picture gets its rectangle, which reads back
    // as none.
    for (ppi, width) in [(None, "400px"), (Some(300), "96pt")] {
        let saved = export_model(&document(&picture(true, ppi), TIGHT, "")).unwrap();
        let xml = content_of(&saved);
        let outline = &xml[xml.find("<draw:contour-polygon").expect("an outline")..];
        assert_eq!(value(outline, "svg:width"), width);
        let (_, wrap, polygon) = look(&crate::text::import(&saved).unwrap());
        assert_eq!((wrap, polygon), (Wrap::Tight, None));
    }
    // A cropped picture's own outline is kept, on the part shown.
    let mut doc = document(&picture(true, None), &format!(r#"{TIGHT} fo:clip="rect(0px, 0px, 0px, 200px)""#), "");
    let triangle = [(0, 0), (21600, 21600), (0, 21600)];
    doc.objects_mut(&|_| true, &mut |o| {
        if let Some(f) = o.float_mut() {
            f.wrap_polygon = WrapPolygon::new(true, triangle).map(std::sync::Arc::new);
        }
    });
    let saved = export_model(&doc).unwrap();
    let xml = content_of(&saved);
    let xs: Vec<i32> = value(&xml, "draw:points").split(' ').map(|p| p.split(',').next().unwrap().parse().unwrap()).collect();
    assert!(xs.iter().all(|x| *x >= 10_000), "right of what is cut off: {xs:?}");
    let (_, _, polygon) = look(&crate::text::import(&saved).unwrap());
    let polygon = polygon.expect("the outline");
    assert!(polygon.iter().zip(triangle).all(|(a, b)| (i64::from(a[0]) - b.0).abs() < 100 && (i64::from(a[1]) - b.1).abs() < 100), "{polygon:?}");
}

/// A picture whose own size is larger than a frame can be keeps its crop, and one whose size is
/// under a hundredth of a point has an outline with a size.
#[test]
fn pictures_of_extreme_own_sizes_keep_their_crop_and_outline() {
    let saved = export_model(&document(&picture_of(4000, 20, true, Some(72)), r#"fo:clip="rect(0pt, 0pt, 0pt, 2000pt)""#, "")).unwrap();
    let (crop, ..) = look(&crate::text::import(&saved).unwrap());
    assert!((crop[0] - 0.5).abs() < 0.01, "{crop:?}");
    let saved = export_model(&document(&picture_of(1, 1, true, Some(15_000)), r#"style:wrap-contour="true""#, "")).unwrap();
    let xml = content_of(&saved);
    let outline = &xml[xml.find("<draw:contour-polygon").expect("an outline")..];
    let width: f32 = value(outline, "svg:width").trim_end_matches("pt").parse().unwrap();
    assert!(width > 0.0, "{outline}");
}

/// Only an outline that goes round the picture's rectangle says no more than having none.
#[test]
fn an_outline_through_the_corners_that_crosses_is_kept() {
    let outline = |points: &str| {
        let polygon = format!(
            r#"<draw:contour-polygon svg:width="400px" svg:height="200px" svg:viewBox="0 0 21600 21600" draw:points="{points}" draw:recreate-on-edit="false"/>"#
        );
        look(&document(&picture(true, None), r#"style:wrap-contour="true""#, &polygon)).2
    };
    assert_eq!(outline("21600,0 21600,21600 0,21600 0,0"), None);
    assert_eq!(outline("0,21600 21600,21600 21600,0 0,0"), None);
    assert!(outline("0,0 21600,21600 0,21600 21600,0").is_some());
}
