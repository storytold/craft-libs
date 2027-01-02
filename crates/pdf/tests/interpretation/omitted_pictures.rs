//! A picture the renderer leaves out is reported: `InterpreterWarning::ImageDecodeFailure` where
//! a picture or its mask is lost, `ContentTruncated` where a form holding pictures is. What is
//! left out on purpose (hidden content, nothing to show) stays silent.

use craft_pdf::interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, InterpreterWarning, Paint, PathDrawMode,
    SoftMask, TransformExt, font::Glyph, pattern::Pattern,
};
use kurbo::{Affine, BezPath, Rect};
use std::sync::{Arc, Mutex};

/// What one interpretation drew and reported.
pub(super) struct Drawn {
    /// Images handed to the device whose decode gave pixels.
    pub(super) decoded: usize,
    pub(super) warnings: Vec<InterpreterWarning>,
}

#[derive(Default)]
struct Counter {
    decoded: usize,
    /// Whether the device asks the interpreter to skip what lies outside the view, as the renderer does.
    culls: bool,
}

impl<'a> Device<'a> for Counter {
    fn culls_outside_view(&mut self) -> bool {
        self.culls
    }
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, paint: &Paint<'a>, _: &PathDrawMode) {
        if let Paint::Pattern(pattern) = paint
            && let Pattern::Tiling(cell) = &**pattern
        {
            cell.interpret(self, Affine::IDENTITY, false);
        }
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_glyph(&mut self, glyph: &Glyph<'a>, transform: Affine, glyph_transform: Affine, paint: &Paint<'a>, _: &GlyphDrawMode) {
        if let Glyph::Type3(glyph) = glyph {
            glyph.interpret(self, transform, glyph_transform, paint);
        }
    }
    fn draw_image(&mut self, image: Image<'a, '_>, _: Affine) {
        match image {
            Image::Raster(raster) => raster.with_rgba(|_, _| self.decoded += 1, None),
            Image::Stencil(stencil) => stencil.with_stencil(|_, _| self.decoded += 1, None),
        }
    }
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// A one-page file: `content` under `resources`, with `page_extra` in the page dictionary and the
/// objects `objects` (numbered from 10). Object 9 is an optional content group that is off.
pub(super) fn file(resources: &str, content: &str, page_extra: &str, objects: &str) -> Vec<u8> {
    format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [9 0 R] /D << /OFF [9 0 R] >> >> >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 4 2] /Contents 4 0 R /Resources << {resources} >> {page_extra} >> endobj\n\
         4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n\
         9 0 obj << /Type /OCG /Name (Hidden) >> endobj\n{objects}trailer << /Root 1 0 R >>\n%%EOF",
        content.len()
    )
    .into_bytes()
}

/// An object `n` that is a stream with `dict` and `data`.
pub(super) fn stream(n: u32, dict: &str, data: &str) -> String {
    format!("{n} 0 obj << {dict} /Length {} >> stream\n{data}\nendstream endobj\n", data.len())
}

/// A 2 x 2 RGB image object `n`, with `extra` in its dictionary.
fn rgb_image(n: u32, extra: &str) -> String {
    stream(n, &format!("/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 {extra}"), &"A".repeat(12))
}

/// Interprets the page of `bytes` once for each of `times`, with one cache throughout.
pub(super) fn draw(bytes: &[u8], times: usize) -> Vec<Drawn> {
    draw_on(bytes, times, false)
}

/// As [`draw`], on a device that `culls` what lies outside the view or not.
fn draw_on(bytes: &[u8], times: usize, culls: bool) -> Vec<Drawn> {
    draw_with(bytes, times, culls, |_| {})
}

/// As [`draw_on`], with `settings` adjusted by `tune` first.
pub(super) fn draw_with(bytes: &[u8], times: usize, culls: bool, tune: impl Fn(&mut InterpreterSettings)) -> Vec<Drawn> {
    let pdf = craft_pdf::open_slice(bytes, None).unwrap();
    let page = &pdf.pages()[0];
    let cache = InterpreterCache::new();
    (0..times)
        .map(|_| {
            let warnings = Arc::new(Mutex::new(Vec::new()));
            let sink = warnings.clone();
            let mut settings = InterpreterSettings { warning_sink: Arc::new(move |w| sink.lock().unwrap().push(w)), ..Default::default() };
            tune(&mut settings);
            let mut context = Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, 4.0, 2.0), &cache, page.xref(), settings);
            let mut counter = Counter { culls, ..Counter::default() };
            craft_pdf::interpret_page(page, &mut context, &mut counter).unwrap();
            let warnings = std::mem::take(&mut *warnings.lock().unwrap());
            Drawn { decoded: counter.decoded, warnings }
        })
        .collect()
}

const DO: &str = "q 4 0 0 2 0 0 cm /Im0 Do Q";
const IMAGE_RES: &str = "/XObject << /Im0 10 0 R >> /Properties << /Hid 9 0 R >>";

pub(super) fn has(drawn: &Drawn, warning: InterpreterWarning) -> bool {
    drawn.warnings.iter().any(|w| std::mem::discriminant(w) == std::mem::discriminant(&warning))
}

/// Every one of two draws reports `warning` and `decoded` pictures, the second one from the cache.
#[track_caller]
fn assert_reported(bytes: &[u8], warning: InterpreterWarning, decoded: usize) {
    let runs = draw(bytes, 2);
    for (i, run) in runs.iter().enumerate() {
        assert!(has(run, warning), "draw {i}: {:?}", run.warnings);
        assert_eq!(run.decoded, decoded, "draw {i}");
    }
}

#[track_caller]
fn assert_silent(bytes: &[u8], decoded: usize) {
    for (i, run) in draw(bytes, 2).iter().enumerate() {
        assert!(run.warnings.is_empty(), "draw {i}: {:?}", run.warnings);
        assert_eq!(run.decoded, decoded, "draw {i}");
    }
}

const FAILURE: InterpreterWarning = InterpreterWarning::ImageDecodeFailure;

#[test]
fn a_whole_image_is_silent() {
    assert_silent(&file(IMAGE_RES, DO, "", &rgb_image(10, "")), 1);
}

#[test]
fn an_image_with_no_size_is_reported() {
    let image = stream(10, "/Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8", "AAAA");
    assert_reported(&file(IMAGE_RES, DO, "", &image), FAILURE, 0);
}

#[test]
fn an_indexed_image_with_no_table_is_reported() {
    let image = stream(10, "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace [/Indexed /DeviceRGB 1] /BitsPerComponent 8", "AAAA");
    assert_reported(&file(IMAGE_RES, DO, "", &image), FAILURE, 0);
}

#[test]
fn an_image_that_fails_after_its_filter_is_reported() {
    // No data at all; a sample size of no bits; a stencil mask with a `/Decode` that can't be used.
    for dict in [
        "/Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8",
        "/Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 0",
        "/Width 8 /Height 2 /ImageMask true /Decode [0]",
    ] {
        let data = if dict.contains("BitsPerComponent 8") { "" } else { "AAAAAAAAAAAA" };
        let image = stream(10, &format!("/Type /XObject /Subtype /Image {dict}"), data);
        assert_reported(&file(IMAGE_RES, DO, "", &image), FAILURE, 0);
    }
}

#[test]
fn a_mask_that_points_at_nothing_is_reported() {
    for key in ["/SMask 99 0 R", "/Mask 99 0 R"] {
        assert_reported(&file(IMAGE_RES, DO, "", &rgb_image(10, key)), FAILURE, 1);
    }
}

#[test]
fn no_mask_is_silent() {
    assert_silent(&file(IMAGE_RES, DO, "", &rgb_image(10, "/SMask /None")), 1);
}

#[test]
fn a_soft_mask_that_is_dropped_is_reported() {
    // The mask has no size, so it can't be read, and the image would be drawn opaque.
    let mask = stream(11, "/Type /XObject /Subtype /Image /ColorSpace /DeviceGray /BitsPerComponent 8", "AAAA");
    let image = rgb_image(10, "/SMask 11 0 R");
    assert_reported(&file(IMAGE_RES, DO, "", &format!("{image}{mask}")), FAILURE, 1);
}

#[test]
fn a_readable_soft_mask_is_silent() {
    let mask = stream(11, "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8", "AAAA");
    let image = rgb_image(10, "/SMask 11 0 R");
    assert_silent(&file(IMAGE_RES, DO, "", &format!("{image}{mask}")), 1);
}

#[test]
fn a_stencil_mask_image_that_is_whole_is_silent() {
    let image = stream(10, "/Type /XObject /Subtype /Image /Width 8 /Height 2 /ImageMask true /BitsPerComponent 1", "AA");
    assert_silent(&file(IMAGE_RES, DO, "", &image), 1);
}

#[test]
fn an_inline_image_that_is_lost_is_reported() {
    let content = "q 4 0 0 2 0 0 cm BI /CS [/I /RGB 1] /BPC 8 /W 2 /H 2 ID AAAA EI Q";
    assert_reported(&file(IMAGE_RES, content, "", ""), FAILURE, 0);
}

#[test]
fn an_inline_image_that_is_whole_is_silent() {
    let content = "q 4 0 0 2 0 0 cm BI /CS /RGB /BPC 8 /W 2 /H 2 ID AAAAAAAAAAAA EI Q";
    assert_silent(&file(IMAGE_RES, content, "", ""), 1);
}

#[test]
fn a_picture_lost_inside_a_form_is_reported() {
    let form = stream(12, "/Type /XObject /Subtype /Form /BBox [0 0 4 2] /Resources << /XObject << /Im0 10 0 R >> >>", DO);
    let image = stream(10, "/Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8", "AAAA");
    let bytes = file("/XObject << /Fm0 12 0 R >>", "/Fm0 Do", "", &format!("{form}{image}"));
    assert_reported(&bytes, FAILURE, 0);
}

#[test]
fn a_form_with_no_box_is_reported() {
    let form = stream(10, "/Type /XObject /Subtype /Form", "0 0 4 2 re f");
    assert_reported(&file("/XObject << /Im0 10 0 R >>", "/Im0 Do", "", &form), InterpreterWarning::ContentTruncated, 0);
}

#[test]
fn an_annotation_appearance_with_no_box_is_reported() {
    let annot = "11 0 obj << /Type /Annot /Subtype /Square /Rect [0 0 4 2] /AP << /N 12 0 R >> >> endobj\n";
    let form = stream(12, "/Type /XObject /Subtype /Form", "0 0 4 2 re f");
    let bytes = file("", "", "/Annots [11 0 R]", &format!("{annot}{form}"));
    assert_reported(&bytes, InterpreterWarning::ContentTruncated, 0);
}

#[test]
fn forms_nested_past_the_limit_are_reported() {
    // Each form draws the next, 60 deep; the ones past the limit are left out.
    let mut objects = String::new();
    for n in 0..60u32 {
        let next = if n == 59 { "/Im0 Do".to_owned() } else { format!("/F{} Do", n + 1) };
        let resources = format!("/XObject << /F{} {} 0 R /Im0 10 0 R >>", n + 1, 20 + n + 1);
        objects.push_str(&stream(20 + n, &format!("/Type /XObject /Subtype /Form /BBox [0 0 4 2] /Resources << {resources} >>"), &next));
    }
    objects.push_str(&rgb_image(10, ""));
    let bytes = file("/XObject << /F1 21 0 R >>", "/F1 Do", "", &objects);
    assert_reported(&bytes, InterpreterWarning::ContentTruncated, 0);
}

// What is left out on purpose stays silent.

#[test]
fn a_lost_picture_in_hidden_optional_content_is_silent() {
    let image = stream(10, "/Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8", "AAAA");
    // Hidden by marked content, and by the picture's own `/OC`.
    assert_silent(&file(IMAGE_RES, &format!("/OC /Hid BDC {DO} EMC"), "", &image), 0);
    let own = stream(10, "/Type /XObject /Subtype /Image /OC 9 0 R /ColorSpace /DeviceRGB /BitsPerComponent 8", "AAAA");
    assert_silent(&file(IMAGE_RES, DO, "", &own), 0);
    let inline = "/OC /Hid BDC q 4 0 0 2 0 0 cm BI /CS [/I /RGB 1] /BPC 8 /W 2 /H 2 ID AAAA EI Q EMC";
    assert_silent(&file(IMAGE_RES, inline, "", ""), 0);
}

#[test]
fn a_lost_inline_image_hidden_by_its_own_membership_is_silent() {
    let inline = |oc: &str| format!("q 4 0 0 2 0 0 cm BI {oc} /CS [/I /RGB 1] /BPC 8 /W 2 /H 2 ID AAAA EI Q");
    assert_silent(&file(IMAGE_RES, &inline("/OC << /OCGs [9 0 R] >>"), "", ""), 0);
    // The same image with no membership, and content after the hidden one, are reported.
    assert_reported(&file(IMAGE_RES, &inline(""), "", ""), FAILURE, 0);
    let both = format!("{} {}", inline("/OC << /OCGs [9 0 R] >>"), inline(""));
    assert_reported(&file(IMAGE_RES, &both, "", ""), FAILURE, 0);
}

#[test]
fn a_form_with_no_box_in_hidden_optional_content_is_silent() {
    let form = stream(10, "/Type /XObject /Subtype /Form /OC 9 0 R", "0 0 4 2 re f");
    assert_silent(&file("/XObject << /Im0 10 0 R >>", "/Im0 Do", "", &form), 0);
}

#[test]
fn an_image_with_a_zero_size_is_silent() {
    let image = stream(10, "/Type /XObject /Subtype /Image /Width 0 /Height 0 /ColorSpace /DeviceRGB /BitsPerComponent 8", "");
    assert_silent(&file(IMAGE_RES, DO, "", &image), 0);
}

#[test]
fn a_lost_picture_off_the_canvas_is_silent() {
    // Culled before it is read, as the renderer does: the page never shows it.
    let image = stream(10, "/Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8", "AAAA");
    let content = "q 4 0 0 2 100 100 cm /Im0 Do Q";
    for (i, run) in draw_on(&file(IMAGE_RES, content, "", &image), 2, true).iter().enumerate() {
        assert!(run.warnings.is_empty(), "draw {i}: {:?}", run.warnings);
        assert_eq!(run.decoded, 0, "draw {i}");
    }
}

#[test]
fn a_hidden_annotation_with_no_box_in_its_appearance_is_silent() {
    let annot = "11 0 obj << /Type /Annot /Subtype /Square /F 2 /Rect [0 0 4 2] /AP << /N 12 0 R >> >> endobj\n";
    let form = stream(12, "/Type /XObject /Subtype /Form", "0 0 4 2 re f");
    assert_silent(&file("", "", "/Annots [11 0 R]", &format!("{annot}{form}")), 0);
}

#[test]
fn a_form_that_draws_itself_is_silent() {
    let form = stream(10, "/Type /XObject /Subtype /Form /BBox [0 0 4 2] /Resources << /XObject << /Im0 10 0 R >> >>", "/Im0 Do");
    assert_silent(&file("/XObject << /Im0 10 0 R >>", "/Im0 Do", "", &form), 0);
}

#[test]
fn tiling_patterns_nested_past_the_limit_are_reported() {
    // Each pattern's cell fills with the next, 30 deep; the levels past the limit are left out.
    let mut objects = String::new();
    for n in 0..30u32 {
        let content = if n == 29 { "0 0 4 2 re f".to_owned() } else { format!("/Pattern cs /P{} scn 0 0 4 2 re f", n + 1) };
        let resources = format!("/Pattern << /P{} {} 0 R >>", n + 1, 20 + n + 1);
        let dict = format!("/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 4 2] /XStep 4 /YStep 2 /Resources << {resources} >>");
        objects.push_str(&stream(20 + n, &dict, &content));
    }
    let bytes = file("/Pattern << /P1 20 0 R >>", "/Pattern cs /P1 scn 0 0 4 2 re f", "", &objects);
    assert_reported(&bytes, InterpreterWarning::ContentTruncated, 0);
}

const TRUNCATED: InterpreterWarning = InterpreterWarning::ContentTruncated;

/// A chain of 60 forms, each drawing the next, the last drawing a picture. Forms from `hidden_from`
/// on carry a hidden `/OC`, those from `clipped_from` on start with a clip that leaves no area, and
/// the form at `empty_at` holds no content.
fn chain(hidden_from: u32, clipped_from: u32, empty_at: u32) -> Vec<u8> {
    chain_with(hidden_from, clipped_from, empty_at, "")
}

/// As [`chain`], with `box_and_matrix` (for example `/BBox [0 0 0 0]`) in the dictionary of the
/// form that meets the limit, in place of its `/BBox [0 0 4 2]` when it names a box.
fn chain_with(hidden_from: u32, clipped_from: u32, empty_at: u32, box_and_matrix: &str) -> Vec<u8> {
    let mut objects = String::new();
    for n in 0..60u32 {
        let next = if n == 59 { "/Im0 Do".to_owned() } else { format!("/F{} Do", n + 1) };
        let next = if n == empty_at { String::new() } else { next };
        let clip = if n >= clipped_from { "0 0 1 1 re W n 3 0 1 1 re W n " } else { "" };
        let oc = if n >= hidden_from { "/OC 9 0 R" } else { "" };
        let resources = format!("/XObject << /F{} {} 0 R /Im0 10 0 R >>", n + 1, 20 + n + 1);
        let shape = if n == 51 && !box_and_matrix.is_empty() { box_and_matrix } else { "/BBox [0 0 4 2]" };
        let dict = format!("/Type /XObject /Subtype /Form {shape} {oc} /Resources << {resources} >>");
        objects.push_str(&stream(20 + n, &dict, &format!("{clip}{next}")));
    }
    objects.push_str(&rgb_image(10, ""));
    file("/XObject << /F1 21 0 R >>", "/F1 Do", "", &objects)
}

#[test]
fn forms_past_the_limit_that_paint_nothing_are_silent() {
    // The form that meets the limit is the 51st. Hidden, clipped away or empty, it leaves nothing out.
    assert_reported(&chain(99, 99, 99), TRUNCATED, 0);
    for (what, bytes) in [("hidden", chain(51, 99, 99)), ("clipped away", chain(99, 2, 99)), ("empty", chain(99, 99, 51))] {
        for (i, run) in draw(&bytes, 2).iter().enumerate() {
            assert!(!has(run, TRUNCATED), "{what}, draw {i}: {:?}", run.warnings);
        }
    }
}

#[test]
fn a_form_with_no_box_and_nothing_to_paint_is_silent() {
    for content in ["", "  \n ", "% nothing here\n", "q Q", "/Tx BMC EMC", "q 1 0 0 1 0 0 cm Q /OC /Hid BDC EMC"] {
        let form = stream(10, "/Type /XObject /Subtype /Form", content);
        assert_silent(&file("/XObject << /Im0 10 0 R >>", "/Im0 Do", "", &form), 0);
        let annot = "11 0 obj << /Type /Annot /Subtype /Widget /Rect [0 0 4 2] /AP << /N 12 0 R >> >> endobj\n";
        let appearance = stream(12, "/Type /XObject /Subtype /Form", content);
        assert_silent(&file("", "", "/Annots [11 0 R]", &format!("{annot}{appearance}")), 0);
    }
}

#[test]
fn forms_with_no_box_that_are_too_long_to_judge_are_reported_not_dropped() {
    // Each form is a comment that paints nothing, and the page reads only so many bytes to tell:
    // the ones it did not read are reported, not passed over.
    let form = stream(10, "/Type /XObject /Subtype /Form", &format!("%{}", "x".repeat(1 << 20)));
    let one = file("/XObject << /Im0 10 0 R >>", "/Im0 Do", "", &form);
    assert_silent(&one, 0);
    // The page reads 8 MiB of content in all to judge forms: seven of these, and the remainder
    // of the eighth is too short, so the other five of twelve are reported.
    let many = file("/XObject << /Im0 10 0 R >>", &"/Im0 Do ".repeat(12), "", &form);
    for (i, run) in draw(&many, 2).iter().enumerate() {
        let cuts = run.warnings.iter().filter(|w| std::mem::discriminant(*w) == std::mem::discriminant(&TRUNCATED)).count();
        assert_eq!(cuts, 5, "draw {i}: {:?}", run.warnings);
    }
}

#[test]
fn an_annotation_appearance_that_is_not_seen_is_silent() {
    // An empty box, a box off the page, and an appearance under hidden optional content.
    // A box just past the page, or only touching its edge, has no area on it.
    for (rect, extra) in [("0 0 0 0", ""), ("100 100 104 102", ""), ("4.25 0 5 2", ""), ("4 0 5 2", ""), ("0 0 4 2", "/OC 9 0 R")] {
        let annot = format!("11 0 obj << /Type /Annot /Subtype /Square /Rect [{rect}] /AP << /N 12 0 R >> >> endobj\n");
        let form = stream(12, &format!("/Type /XObject /Subtype /Form {extra}"), "0 0 4 2 re f");
        assert_silent(&file("", "", "/Annots [11 0 R]", &format!("{annot}{form}")), 0);
    }
}

#[test]
fn a_do_that_names_nothing_readable_is_reported() {
    let no_subtype = stream(10, "/Type /XObject", "0 0 4 2 re f");
    for (what, resources, objects) in [
        ("no such name", "/XObject << >>", String::new()),
        ("the object is missing", "/XObject << /Im0 99 0 R >>", String::new()),
        ("no subtype", "/XObject << /Im0 10 0 R >>", no_subtype),
    ] {
        let run = &draw(&file(resources, DO, "", &objects), 1)[0];
        assert!(has(run, TRUNCATED), "{what}: {:?}", run.warnings);
    }
}

#[test]
fn a_do_that_names_nothing_readable_under_hidden_content_is_silent() {
    assert_silent(&file("/XObject << >> /Properties << /Hid 9 0 R >>", &format!("/OC /Hid BDC {DO} EMC"), "", ""), 0);
}

#[test]
fn a_subtype_that_paints_nothing_is_silent() {
    let postscript = stream(10, "/Type /XObject /Subtype /PS", "0 0 4 2 re f");
    assert_silent(&file("/XObject << /Im0 10 0 R >>", DO, "", &postscript), 0);
}

#[test]
fn a_null_mask_is_silent() {
    for key in ["/SMask null", "/Mask null"] {
        assert_silent(&file(IMAGE_RES, DO, "", &rgb_image(10, key)), 1);
    }
}

#[test]
fn a_size_of_zero_is_silent_whatever_else_the_image_lacks() {
    let tableless = "/ColorSpace [/Indexed /DeviceRGB 1] /BitsPerComponent 8";
    for dict in [
        "/Width 0 /ColorSpace /DeviceRGB /BitsPerComponent 8".to_string(),
        "/Height 0 /ColorSpace /DeviceRGB /BitsPerComponent 8".to_string(),
        format!("/Width 0 /Height 2 {tableless}"),
        format!("/Width 2 /Height 0 {tableless}"),
    ] {
        let image = stream(10, &format!("/Type /XObject /Subtype /Image {dict}"), "");
        assert_silent(&file(IMAGE_RES, DO, "", &image), 0);
    }
}

#[test]
fn a_tableless_indexed_image_with_a_size_is_still_reported() {
    let dict = "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace [/Indexed /DeviceRGB 1] /BitsPerComponent 8";
    assert_reported(&file(IMAGE_RES, DO, "", &stream(10, dict, "AAAA")), FAILURE, 0);
}

#[test]
fn a_mask_entry_that_is_no_stream_is_reported() {
    for key in ["/SMask []", "/SMask [1 2]", "/SMask /Broken", "/Mask /Broken", "/SMask << /A 1 >>"] {
        assert_reported(&file(IMAGE_RES, DO, "", &rgb_image(10, key)), FAILURE, 1);
    }
}

/// A two-page file whose pages draw `first` and `second` under the same resources.
fn two_pages(resources: &str, first: &str, second: &str, objects: &str) -> Vec<u8> {
    let page = |n: u32, c: u32| {
        format!("{n} 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 4 2] /Contents {c} 0 R /Resources << {resources} >> >> endobj\n")
    };
    format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >> endobj\n{}{}{}{}{objects}trailer << /Root 1 0 R >>\n%%EOF",
        page(3, 4),
        stream(4, "", first),
        page(5, 6),
        stream(6, "", second)
    )
    .into_bytes()
}

/// What each page of `bytes` reports, all drawn with one context.
fn reused_context(bytes: &[u8]) -> Vec<Vec<InterpreterWarning>> {
    let pdf = craft_pdf::open_slice(bytes, None).unwrap();
    let cache = InterpreterCache::new();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let sink = warnings.clone();
    let settings = InterpreterSettings { warning_sink: Arc::new(move |w| sink.lock().unwrap().push(w)), ..Default::default() };
    let first = &pdf.pages()[0];
    let mut context = Context::new(first.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, 4.0, 2.0), &cache, first.xref(), settings);
    pdf.pages()
        .iter()
        .map(|page| {
            craft_pdf::interpret_page(page, &mut context, &mut Counter::default()).unwrap();
            std::mem::take(&mut *warnings.lock().unwrap())
        })
        .collect()
}

#[test]
fn a_cut_reported_on_one_page_does_not_taint_the_next() {
    // Page one names nothing readable; page two holds only a form with no box that paints nothing.
    let form = stream(10, "/Type /XObject /Subtype /Form", "%nothing");
    let bytes = two_pages("/XObject << /Im0 10 0 R >>", "/Gone Do", "/Im0 Do", &form);
    let pages = reused_context(&bytes);
    assert!(pages[0].iter().any(|w| matches!(w, InterpreterWarning::ContentTruncated)), "{:?}", pages[0]);
    assert!(pages[1].is_empty(), "{:?}", pages[1]);
}

#[test]
fn each_page_reads_its_own_allowance_to_judge_forms() {
    // Five of these per page are read within the 8 MiB allowance; ten would not be, from one page.
    let form = stream(10, "/Type /XObject /Subtype /Form", &format!("%{}", "x".repeat(1 << 20)));
    let five = "/Im0 Do ".repeat(5);
    let pages = reused_context(&two_pages("/XObject << /Im0 10 0 R >>", &five, &five, &form));
    assert!(pages.iter().all(Vec::is_empty), "{pages:?}");
}

#[test]
fn an_annotation_appearance_that_cannot_be_decoded_is_reported() {
    // The appearance holds data its filter rejects, so its content cannot be read; the page's
    // own content ended before the annotations were read.
    let form = stream(12, "/Type /XObject /Subtype /Form /BBox [0 0 4 2] /Filter /ASCII85Decode", "}}}}}~>");
    let page = |rect: &str| {
        let annot = format!("11 0 obj << /Type /Annot /Subtype /Square /Rect [{rect}] /AP << /N 12 0 R >> >> endobj\n{form}");
        file("", "", "/Annots [11 0 R]", &annot)
    };
    assert_reported(&page("0 0 4 2"), TRUNCATED, 0);
    // Off the page, the same appearance leaves nothing out.
    assert_silent(&page("100 100 104 102"), 0);
}

#[test]
fn an_undecodable_appearance_off_the_page_does_not_make_a_later_empty_one_paint() {
    // The first appearance fails to decode and is not seen; the second, on the page, has no box and
    // holds nothing. Neither leaves anything out.
    let bad = stream(12, "/Type /XObject /Subtype /Form /BBox [0 0 4 2] /Filter /ASCII85Decode", "}}}}}~>");
    let empty = stream(14, "/Type /XObject /Subtype /Form", "");
    let annots = |first: &str, second: &str| {
        let a = format!("11 0 obj << /Type /Annot /Subtype /Square /Rect [{first}] /AP << /N 12 0 R >> >> endobj\n");
        let b = format!("13 0 obj << /Type /Annot /Subtype /Square /Rect [{second}] /AP << /N 14 0 R >> >> endobj\n");
        file("", "", "/Annots [11 0 R 13 0 R]", &format!("{a}{b}{bad}{empty}"))
    };
    assert_silent(&annots("100 100 104 102", "0 0 4 2"), 0);
    // A visible one that cannot be decoded is still reported.
    assert_reported(&annots("0 0 4 2", "0 0 4 2"), TRUNCATED, 0);
}

#[test]
fn a_cut_the_page_reported_still_counts_for_later_forms() {
    // The page names nothing readable, which is reported as a cut; the form with no box that holds a
    // long comment is then not read again to be judged.
    let form = stream(10, "/Type /XObject /Subtype /Form", &format!("%{}", "x".repeat(1 << 20)));
    let bytes = file("/XObject << /Im0 10 0 R >>", &format!("/Gone Do {}", "/Im0 Do ".repeat(12)), "", &form);
    for (i, run) in draw(&bytes, 2).iter().enumerate() {
        let cuts = run.warnings.iter().filter(|w| std::mem::discriminant(*w) == std::mem::discriminant(&TRUNCATED)).count();
        assert_eq!(cuts, 13, "draw {i}: {:?}", run.warnings);
    }
}

#[test]
fn a_lost_image_with_no_area_is_silent() {
    // The renderer draws nothing of a readable image placed like this. A point, a line along either
    // axis, and a line at an angle.
    let image = stream(10, "/Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8", "AAAA");
    for cm in ["0 0 0 0 1 1", "4 0 0 0 0 0", "0 0 0 2 1 1", "2 2 1 1 0 0"] {
        let content = format!("q {cm} cm /Im0 Do Q");
        assert_silent(&file(IMAGE_RES, &content, "", &image), 0);
    }
}

#[test]
fn a_lost_image_with_an_area_is_still_reported() {
    let image = stream(10, "/Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8", "AAAA");
    for cm in ["4 0 0 2 0 0", "0 2 4 0 0 0", "1 1 -1 1 2 0", "0.01 0 0 0.01 1 1", "0.0001 0 0 0.0001 1 1"] {
        let content = format!("q {cm} cm /Im0 Do Q");
        assert_reported(&file(IMAGE_RES, &content, "", &image), FAILURE, 0);
    }
}

#[test]
fn a_lost_inline_image_with_no_area_is_silent() {
    for cm in ["0 0 0 0 1 1", "4 0 0 0 0 0"] {
        let content = format!("q {cm} cm BI /CS [/I /RGB 1] /BPC 8 /W 2 /H 2 ID AAAA EI Q");
        assert_silent(&file(IMAGE_RES, &content, "", ""), 0);
    }
    let content = "q 4 0 0 2 0 0 cm BI /CS [/I /RGB 1] /BPC 8 /W 2 /H 2 ID AAAA EI Q";
    assert_reported(&file(IMAGE_RES, content, "", ""), FAILURE, 0);
}

#[test]
fn a_lost_inline_image_off_the_canvas_is_silent_on_a_culling_device() {
    let content = "q 4 0 0 2 100 100 cm BI /CS [/I /RGB 1] /BPC 8 /W 2 /H 2 ID AAAA EI Q";
    let bytes = file(IMAGE_RES, content, "", "");
    for (i, run) in draw_on(&bytes, 2, true).iter().enumerate() {
        assert!(run.warnings.is_empty(), "draw {i}: {:?}", run.warnings);
    }
    // A device that keeps every image is given this one, so the loss is reported.
    assert_reported(&bytes, FAILURE, 0);
}

#[test]
fn a_lost_inline_image_on_the_canvas_is_reported_on_a_culling_device() {
    let content = "q 4 0 0 2 0 0 cm BI /CS [/I /RGB 1] /BPC 8 /W 2 /H 2 ID AAAA EI Q";
    for (i, run) in draw_on(&file(IMAGE_RES, content, "", ""), 2, true).iter().enumerate() {
        assert!(has(run, FAILURE), "draw {i}: {:?}", run.warnings);
    }
}

#[test]
fn a_form_past_the_limit_with_no_area_is_silent() {
    // Drawn, its own clip would leave nothing: an empty box, a box of one line, a matrix that
    // collapses it.
    for shape in ["/BBox [0 0 0 0]", "/BBox [3 0 3 2]", "/BBox [0 0 4 2] /Matrix [0 0 0 0 1 1]", "/BBox [0 0 4 2] /Matrix [2 1 4 2 0 0]"] {
        for (i, run) in draw(&chain_with(99, 99, 99, shape), 2).iter().enumerate() {
            assert!(!has(run, TRUNCATED), "{shape}, draw {i}: {:?}", run.warnings);
        }
    }
}

#[test]
fn a_form_past_the_limit_with_an_area_is_still_reported() {
    for shape in ["/BBox [0 0 4 2]", "/BBox [0 0 0.01 0.01]", "/BBox [4 2 0 0] /Matrix [1 0 0 1 1 1]", "/BBox [0 0 4 2] /Matrix [1 1 -1 1 0 0]"] {
        assert_reported(&chain_with(99, 99, 99, shape), TRUNCATED, 0);
    }
}
