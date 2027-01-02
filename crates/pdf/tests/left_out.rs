#![cfg(all(feature = "raster", feature = "test-support"))]
#![allow(clippy::unwrap_used)]

//! What a render reports about artwork that it leaves out or draws in another color: streams that
//! keep their data in another file, and images whose color space can't be read. The PDFs are
//! synthetic and built here.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use craft_pdf::{
    interpret::{ExtendedWarning, InterpreterSettings},
    open_slice,
    raster::{self, Options, RenderCache},
    testing::Pdf,
};

static RED: [u8; 3] = [255, 0, 0];
const IMAGE: &str = "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8";
const STENCIL: &str = "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ImageMask true /BitsPerComponent 1";
const DRAW: &str = "q 40 0 0 40 0 0 cm /X Do Q";

/// What a render reported, and the RGB in the middle of the page.
#[derive(Debug, PartialEq)]
struct Render {
    image_failed: bool,
    content_truncated: bool,
    color_fallback: bool,
    middle: [u8; 3],
}

/// Renders a 40 × 40 pt page over white that runs `content`. Object 6, `x`, is the X object `/X` and
/// the pattern `/P`, and the group of the soft mask that `/Masked gs` sets. Object 7 is `other`, the X
/// object `/Y` and the glyph `a` of the font `/T3`. `/Red` is a shading. `/CS0` is DeviceRGB, and `/OC /Off BDC` begins content on a layer that is off.
fn render(content: &str, x: (&str, &[u8]), other: (&str, &[u8])) -> Render {
    render_with_font_bbox(content, x, other, "0 0 1 1")
}

fn render_with_font_bbox(content: &str, x: (&str, &[u8]), other: (&str, &[u8]), font_bbox: &str) -> Render {
    let resources = format!(
        "/Resources << /XObject << /X 6 0 R /Y 7 0 R >> /Pattern << /P 6 0 R >> /ColorSpace << /CS0 /DeviceRGB >> \
        /Shading << /Red << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 40 0] /Extend [true true] \
        /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [1 0 0] /N 1 >> >> >> \
        /Font << /T3 << /Type /Font /Subtype /Type3 /FontBBox [{font_bbox}] /FontMatrix [1 0 0 1 0 0] /FirstChar 97 /LastChar 97 \
        /Widths [1] /Encoding << /Type /Encoding /Differences [97 /a] >> /CharProcs << /a 7 0 R >> >> >> \
        /Properties << /Off 5 0 R >> /ExtGState << /Masked << /SMask << /S /Luminosity /G 6 0 R >> >> >> >>"
    );
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R] /D << /OFF [5 0 R] >> >> >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R {resources} >>"))
        .stream("", content)
        .obj("<< /Type /OCG /Name (Off) >>")
        .stream(x.0, x.1)
        .stream(other.0, other.1)
        .build();
    let pdf = open_slice(&bytes, None).unwrap();
    let fallback = Arc::new(AtomicBool::new(false));
    let noted = fallback.clone();
    let settings = InterpreterSettings {
        extended_warning_sink: Arc::new(move |warning| {
            if warning == ExtendedWarning::ColorFallback {
                noted.store(true, Ordering::Relaxed);
            }
        }),
        ..Default::default()
    };
    let options = Options { background: [255; 4], ..Default::default() };
    let page = raster::render(&pdf.pages()[0], &RenderCache::new(), &settings, &options).unwrap();
    Render {
        image_failed: page.diagnostics.image_decode_failed,
        content_truncated: page.diagnostics.content_truncated,
        color_fallback: fallback.load(Ordering::Relaxed),
        middle: page.bytes()[(20 * 40 + 20) * 4..][..3].try_into().unwrap(),
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn artwork_in_another_file_is_reported() {
    let image = format!("{IMAGE} /ColorSpace /DeviceRGB");
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 40 40]";
    let group = format!("{form} /Group << /S /Transparency /CS /DeviceGray >>");
    let pattern = "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 40 40] /XStep 40 /YStep 40 /Resources << >>";
    let fill = &b"1 0 0 rg 0 0 40 40 re f"[..];
    for (content, dict, data, reports_image) in [
        (DRAW, image.as_str(), &RED[..], true),
        ("/X Do", form, fill, false),
        ("/Pattern cs /P scn 0 0 40 40 re f", pattern, fill, false),
        ("/Pattern CS /P SCN 40 w 0 20 m 40 20 l S", pattern, fill, false),
        ("/Masked gs 1 0 0 rg 0 0 40 40 re f", group.as_str(), b"1 g 0 0 40 40 re f", false),
    ] {
        let here = render(content, (dict, data), ("", b""));
        assert_eq!(here, Render { image_failed: false, content_truncated: false, color_fallback: false, middle: RED }, "{content}");

        let external = format!("{dict} /F (art.bin)");
        let elsewhere = render(content, (&external, b""), ("", b""));
        assert_eq!((elsewhere.image_failed, elsewhere.content_truncated), (reports_image, !reports_image), "{content}");

        // Nothing of it would show on a layer that is off. A soft mask is reported where it is set.
        if !content.contains("gs") {
            let hidden = render(&format!("/OC /Off BDC {content} EMC"), (&external, b""), ("", b""));
            assert_eq!((hidden.image_failed, hidden.content_truncated), (false, false), "{content}");
        }
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn artwork_in_another_file_that_would_not_show_is_not_reported() {
    let image = format!("{IMAGE} /ColorSpace /DeviceRGB /F (art.bin)");
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 40 40] /F (art.bin)";
    let pattern = "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 40 40] /XStep 40 /YStep 40 /Resources << >> /F (art.bin)";
    for (content, dict) in [
        // Beside the page.
        ("q 40 0 0 40 100 0 cm /X Do Q", image.clone()),
        ("q 1 0 0 1 100 0 cm /X Do Q", form.to_owned()),
        // On a layer of its own that is off.
        (DRAW, format!("{image} /OC 5 0 R")),
        ("/X Do", format!("{form} /OC 5 0 R")),
        // Neither an image nor a form.
        ("/X Do", "/Type /XObject /Subtype /PS /F (art.bin)".to_owned()),
        // Selected, and not painted with.
        ("q /Pattern cs /P scn Q 0 0 40 40 re f", pattern.to_owned()),
        ("/Pattern cs /P scn 1 0 0 rg 0 0 40 40 re f", pattern.to_owned()),
        ("/Pattern cs /P scn 1 0 0 rg /Pattern cs 0 0 40 40 re f", pattern.to_owned()),
        ("/Pattern cs /P scn 0 0 40 40 re S", pattern.to_owned()),
        ("/Pattern cs /P scn /Red sh", pattern.to_owned()),
        // A line without length and round caps is not painted.
        ("/Pattern CS /P SCN 40 w 20 20 m 20 20 l S", pattern.to_owned()),
        // Two clips that have nothing in common.
        ("0 0 5 5 re W n 30 30 5 5 re W n q 40 0 0 40 0 0 cm /X Do Q", image.clone()),
        ("0 0 5 5 re W n 30 30 5 5 re W n /X Do", form.to_owned()),
        // An image collapsed to a point and to lines, one of them slanted.
        ("q 0 0 0 0 20 20 cm /X Do Q", image.clone()),
        ("q 40 0 0 0 0 20 cm /X Do Q", image.clone()),
        ("q 20 20 10 10 0 0 cm /X Do Q", image.clone()),
    ] {
        let drawn = render(content, (&dict, b""), ("", b""));
        assert_eq!((drawn.image_failed, drawn.content_truncated), (false, false), "{content} {dict}");
    }
}

/// A form or a pattern in another file is reported exactly when the same one in this file paints.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_form_or_a_pattern_without_an_area_is_neither_drawn_nor_reported() {
    let form = "/Type /XObject /Subtype /Form";
    let pattern = "/Type /Pattern /PatternType 1 /TilingType 1 /Resources << >>";
    let steps = "/PaintType 1 /XStep 40 /YStep 40";
    let fill = "/Pattern cs /P scn 0 0 40 40 re f";
    let stroke = "/Pattern CS /P SCN 40 w 0 20 m 40 20 l S";
    for (content, dict, paints) in [
        ("/X Do", format!("{form} /BBox [0 0 40 40]"), true),
        // The corners in another order.
        ("/X Do", format!("{form} /BBox [40 0 0 40]"), true),
        ("/X Do", format!("{form} /BBox [0 0 0 0]"), false),
        ("/X Do", format!("{form} /BBox [20 0 20 40]"), false),
        ("/X Do", format!("{form} /BBox [0 20 40 20]"), false),
        ("/X Do", form.to_owned(), false),
        // Collapsed to a line by its own matrix and by the page's.
        ("/X Do", format!("{form} /BBox [0 0 40 40] /Matrix [1 0 0 0 0 20]"), false),
        ("q 1 0 0 0 0 20 cm /X Do Q", format!("{form} /BBox [0 0 40 40]"), false),
        (fill, format!("{pattern} {steps} /BBox [40 40 0 0]"), true),
        (fill, format!("{pattern} {steps} /BBox [0 0 0 40]"), false),
        (stroke, format!("{pattern} {steps} /BBox [0 0 40 0]"), false),
        (fill, format!("{pattern} {steps}"), false),
        (fill, format!("{pattern} /PaintType 1 /XStep 0 /YStep 40 /BBox [0 0 40 40]"), false),
        (fill, format!("{pattern} /PaintType 1 /XStep 40 /YStep 0 /BBox [0 0 40 40]"), false),
        (fill, format!("{pattern} /XStep 40 /YStep 40 /BBox [0 0 40 40]"), false),
    ] {
        let here = render(content, (&dict, b"1 0 0 rg 0 0 40 40 re f"), ("", b""));
        let middle = if paints { RED } else { [255; 3] };
        assert_eq!(here, Render { image_failed: false, content_truncated: false, color_fallback: false, middle }, "{content} {dict}");

        let elsewhere = render(content, (&format!("{dict} /F (art.bin)"), b""), ("", b""));
        assert_eq!((elsewhere.image_failed, elsewhere.content_truncated), (false, paints), "{content} {dict}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_pattern_in_another_file_is_reported_only_where_it_would_show() {
    let pattern = "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 40 40] /XStep 40 /YStep 40 /Resources << >> /F (art.bin)";
    let stencil = "BI /W 1 /H 1 /IM true /BPC 1 /F /AHx ID 00> EI";
    let select = "/Pattern cs /P scn /Pattern CS /P SCN";
    let text = "BT /T3 40 Tf (a) Tj ET";
    let truncated = |content: &str, glyph: &str, font_bbox: &str| {
        render_with_font_bbox(content, (pattern, b""), ("", glyph.as_bytes()), font_bbox).content_truncated
    };
    let page_clip = "0 0 5 5 re W n 30 30 5 5 re W n";
    for (ops, collapsed) in [
        ("0 0 40 40 re f".to_owned(), false),
        ("4 w 0 20 m 40 20 l S".to_owned(), false),
        ("4 w 10 10 20 20 re B".to_owned(), false),
        (format!("q 40 0 0 40 0 0 cm {stencil} Q"), false),
        (format!("q 0 0 0 0 20 20 cm {stencil} Q"), true),
    ] {
        assert_eq!(truncated(&format!("{select} {ops}"), "", "0 0 1 1"), !collapsed, "{ops}");
        assert!(!truncated(&format!("{select} {page_clip} {ops}"), "", "0 0 1 1"), "{ops}");
        assert_eq!(truncated(&format!("{select} q {page_clip} Q {ops}"), "", "0 0 1 1"), !collapsed, "{ops}");
    }

    // Text that its own matrix or the page's collapses to a line still paints a thin band.
    for flat_text in ["BT /T3 40 Tf 1 0 0 0 0 20 Tm (a) Tj ET", "1 0 0 0 0 20 cm BT /T3 40 Tf (a) Tj ET"] {
        let glyph = "1 0 0 0 1 1 d1 0 0 1 1 re f";
        assert!(truncated(&format!("{select} {flat_text}"), glyph, "0 0 1 1"), "{flat_text}");
        assert!(!truncated(&format!("{select} {page_clip} {flat_text}"), glyph, "0 0 1 1"), "{flat_text}");
    }

    // In an uncolored glyph, whose shapes have the pattern of the text.
    let glyph_clip = "0 0 .25 .25 re W n .5 .5 .25 .25 re W n";
    for font_bbox in ["0 0 1 1", "0 0 0 0", "0 0 0 1"] {
        for (ops, collapsed) in [
            ("0 0 1 1 re f".to_owned(), false),
            (".5 w 0 .5 m 1 .5 l S".to_owned(), false),
            (stencil.to_owned(), false),
            (format!("q 0 0 0 0 .5 .5 cm {stencil} Q"), true),
        ] {
            let shown = format!("{select} {text}");
            let glyph = format!("1 0 0 0 1 1 d1 {ops}");
            assert_eq!(truncated(&shown, &glyph, font_bbox), !collapsed, "{glyph} [{font_bbox}]");
            let clipped_glyph = format!("1 0 0 0 1 1 d1 {glyph_clip} {ops}");
            assert!(!truncated(&shown, &clipped_glyph, font_bbox), "{clipped_glyph} [{font_bbox}]");
            assert!(!truncated(&format!("{select} {page_clip} {text}"), &glyph, font_bbox), "{glyph} [{font_bbox}]");
        }
    }
}

/// A glyph procedure that starts with `d1` is painted in the color of the text, and one that starts
/// with `d0` in its own.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn text_is_reported_when_its_glyphs_use_a_pattern_in_another_file() {
    let pattern = "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 40 40] /XStep 40 /YStep 40 /Resources << >> /F (art.bin)";
    for (mode, glyph, reported, middle) in [
        ("0 Tr", "1 0 0 0 1 1 d1 0 0 1 1 re f", true, [255; 3]),
        ("3 Tr", "1 0 0 0 1 1 d1 0 0 1 1 re f", false, [255; 3]),
        ("0 Tr", "1 0 d0 1 0 0 rg 0 0 1 1 re f", false, RED),
    ] {
        let content = format!("/Pattern cs /P scn BT /T3 40 Tf {mode} (a) Tj ET");
        let drawn = render(&content, (pattern, b""), ("", glyph.as_bytes()));
        assert_eq!(drawn, Render { image_failed: false, content_truncated: reported, color_fallback: false, middle }, "{mode} {glyph}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn type3_shapes_report_the_pattern_the_device_uses() {
    let pattern = "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 40 40] /XStep 40 /YStep 40 /Resources << >> /F (art.bin)";
    for (paint, ops, reported) in [
        ("/Pattern cs /P scn", "0.5 w 0 0.5 m 1 0.5 l S", true),
        ("/Pattern cs /P scn", "1 0 0 rg 0 0 1 1 re f", true),
        ("/Pattern cs /P scn", "1 0 0 rg BI /W 1 /H 1 /IM true /BPC 1 /F /AHx ID 00> EI", true),
        ("/Pattern CS /P SCN", "0.5 w 0 0.5 m 1 0.5 l S", false),
        ("", "/Pattern cs /P scn 0 0 1 1 re f", false),
        ("/Pattern cs /P scn", "0 0 m 0 0 l 1 1 m S", false),
    ] {
        let content = format!("{paint} BT /T3 40 Tf (a) Tj ET");
        let glyph = format!("1 0 0 0 1 1 d1 {ops}");
        let drawn = render(&content, (pattern, b""), ("", glyph.as_bytes()));
        assert_eq!(drawn.content_truncated, reported, "{paint} {glyph}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn zero_type3_font_bbox_does_not_clip_external_xobjects() {
    let image = format!("{IMAGE} /ColorSpace /DeviceRGB");
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 1 1]";
    let show = "BT /T3 40 Tf (a) Tj ET";
    let glyph = b"1 0 d0 /X Do";
    for (dict, data, reports_image) in [(image.as_str(), &RED[..], true), (form, &b"1 0 0 rg 0 0 1 1 re f"[..], false)] {
        let external = format!("{dict} /F (art.bin)");
        // A box without width has no area either, and the last box holds the whole glyph.
        for font_bbox in ["0 0 0 0", "0 0 0 1", "0 0 1 1"] {
            let here = render_with_font_bbox(show, (dict, data), ("", glyph), font_bbox);
            assert_eq!(here.middle, RED, "{dict} [{font_bbox}]");
            let drawn = render_with_font_bbox(show, (&external, b""), ("", glyph), font_bbox);
            assert_eq!((drawn.image_failed, drawn.content_truncated), (reports_image, !reports_image), "{dict} [{font_bbox}]");

            let clipped_show = format!("0 0 10 10 re W n 20 20 10 10 re W n {show}");
            let local_clip = b"1 0 d0 0 0 0.25 0.25 re W n 0.5 0.5 0.25 0.25 re W n /X Do";
            for (content, proc) in [(clipped_show.as_str(), &glyph[..]), (show, &local_clip[..])] {
                let clipped = render_with_font_bbox(content, (&external, b""), ("", proc), font_bbox);
                assert_eq!((clipped.image_failed, clipped.content_truncated), (false, false), "{content} {dict} [{font_bbox}]");
            }
        }
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn external_pattern_requires_drawable_path_segments() {
    let pattern = "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 40 40] /XStep 40 /YStep 40 /Resources << >> /F (art.bin)";
    for (ops, reported) in [
        ("0 J 20 20 m 20 20 l 25 25 m S", false),
        ("2 J 20 20 m 20 20 l 25 25 m S", false),
        ("1 J 20 20 m 20 20 l 25 25 m S", true),
        ("1 J 25 25 m S", false),
        ("20 20 m 30 30 l 25 25 m S", true),
        ("25 25 m B", false),
    ] {
        let content = format!("/Pattern CS /P SCN /Pattern cs /P scn 4 w {ops}");
        let drawn = render(&content, (pattern, b""), ("", b""));
        assert_eq!(drawn.content_truncated, reported, "{ops}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_image_is_drawn_and_reported_without_a_mask_in_another_file() {
    let soft = format!("{IMAGE} /ColorSpace /DeviceGray");
    let external = |dict: &str| format!("{dict} /F (mask.bin)");
    for (keys, mask, data, reported) in [
        ("/SMask 7 0 R", soft.clone(), &[255][..], false),
        ("/SMask 7 0 R", external(&soft), &[], true),
        ("/Mask 7 0 R", STENCIL.to_owned(), &[0], false),
        ("/Mask 7 0 R", external(STENCIL), &[], true),
        // The colors that a color key hides are not in this image.
        ("/Mask [0 0 0 0 0 0]", external(STENCIL), &[], false),
    ] {
        let image = format!("{IMAGE} /ColorSpace /DeviceRGB {keys}");
        let drawn = render(DRAW, (&image, &RED), (&mask, data));
        assert_eq!(drawn, Render { image_failed: reported, content_truncated: false, color_fallback: false, middle: RED }, "{keys} {mask}");
    }
}

/// ISO 32000-2 §8.9.7: only an inline image may name a color space of the resources.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_image_whose_color_space_cannot_be_read_is_reported() {
    let inline = |space: &str| format!("q 40 0 0 40 0 0 cm BI /W 1 /H 1 /BPC 8 /CS {space} /F /AHx ID FF0000> EI Q");
    let flat_inline = format!("q 0 0 0 0 20 20 cm {} Q", inline("/Missing"));
    let clipped = format!("0 0 5 5 re W n 30 30 5 5 re W n {DRAW}");
    let none = (String::new(), &b""[..]);
    let image = |keys: &str| (format!("{IMAGE} {keys}"), &RED[..]);
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 40 40] /Resources << /XObject << /X 7 0 R >> /ColorSpace << /CS0 /DeviceRGB >> >>";
    for (content, x, other, reported) in [
        (DRAW, image("/ColorSpace /CS0"), none.clone(), true),
        (DRAW, image("/ColorSpace /Missing"), none.clone(), true),
        (DRAW, image("/ColorSpace [/Unknown 1]"), none.clone(), true),
        ("/X Do", (form.to_owned(), DRAW.as_bytes()), image("/ColorSpace /CS0"), true),
        (inline("/Missing").as_str(), none.clone(), none.clone(), true),
        (inline("/CS0").as_str(), none.clone(), none.clone(), false),
        (DRAW, image("/ColorSpace /DeviceRGB"), none.clone(), false),
        (DRAW, image("/ColorSpace null"), none.clone(), false),
        (DRAW, image(""), none.clone(), false),
        // Not drawn.
        ("/OC /Off BDC q 40 0 0 40 0 0 cm /X Do Q EMC", image("/ColorSpace /CS0"), none.clone(), false),
        (DRAW, image("/ColorSpace /CS0 /OC 5 0 R"), none.clone(), false),
        // Collapsed to a point or a line, and in two clips that have nothing in common.
        ("q 0 0 0 0 20 20 cm /X Do Q", image("/ColorSpace /Missing"), none.clone(), false),
        ("q 20 20 10 10 0 0 cm /X Do Q", image("/ColorSpace /Missing"), none.clone(), false),
        (flat_inline.as_str(), none.clone(), none.clone(), false),
        (clipped.as_str(), image("/ColorSpace /Missing"), none.clone(), false),
        // A mask has one component whatever its color space.
        (DRAW, image("/ColorSpace /DeviceRGB /SMask 7 0 R"), image("/ColorSpace /CS0"), false),
        (DRAW, (format!("{STENCIL} /ColorSpace /CS0"), &[0][..]), none.clone(), false),
    ] {
        let drawn = render(content, (&x.0, x.1), (&other.0, other.1));
        assert_eq!(drawn.color_fallback, reported, "{content} {} {}", x.0, other.0);
        assert!(!drawn.image_failed && !drawn.content_truncated, "{content} {} {}", x.0, other.0);
    }
}
