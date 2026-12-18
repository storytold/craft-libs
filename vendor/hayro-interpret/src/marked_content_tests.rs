//! Craft patch (language) tests: a marked content sequence's `/Lang` (ISO 32000-2 §14.9.2)
//! reaches the device, from an inline property list or one named in the resources' `/Properties`.
//! Craft patch (marked text once) tests: a named property list's strings are decoded once per
//! content stream, and the device gets the same calls as when each `BDC` decoded them.
//!
//! The PDFs here are synthetic, written for these tests only.

use crate::font::Glyph;
use crate::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, interpret_page,
};
use hayro_syntax::Pdf;
use kurbo::{Affine, BezPath, Rect};

/// A PDF with one 200 by 200 page that draws `content` with the page resources `resources`.
fn pdf(content: &str, resources: &str) -> Pdf {
    pdf_with(content, resources, &[])
}

/// As [`pdf`], with `extra` as objects 5, 6 and so on, for the resources to refer to.
fn pdf_with(content: &str, resources: &str, extra: &[String]) -> Pdf {
    let mut bodies = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources {resources} >>"),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ];
    bodies.extend_from_slice(extra);
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", bodies.len() + 1).as_bytes());
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", bodies.len() + 1).as_bytes());
    Pdf::new(out).expect("synthetic pdf")
}

/// A device that records the marked content calls, in order.
#[derive(Default)]
struct Marks(Vec<String>);

impl<'a> Device<'a> for Marks {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}

    fn set_blend_mode(&mut self, _: BlendMode) {}

    fn draw_path(&mut self, _: &BezPath, _: Affine, paint: &Paint<'a>, _: &PathDrawMode) {
        // Paint a tiling pattern's cell, as a rendering device does, so its content runs too.
        if let Paint::Pattern(pattern) = paint
            && let crate::pattern::Pattern::Tiling(tiling) = pattern.as_ref()
        {
            tiling.interpret(self, Affine::IDENTITY, false);
        }
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph(&mut self, _: &Glyph<'a>, _: Affine, _: Affine, _: &Paint<'a>, _: &GlyphDrawMode) {}

    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {}

    fn pop_clip_path(&mut self) {}

    fn pop_transparency_group(&mut self) {}

    fn begin_marked_content(&mut self, tag: &[u8], _: Option<i32>) {
        self.0.push(format!("begin {}", String::from_utf8_lossy(tag)));
    }

    fn actual_text(&mut self, text: &[u8]) {
        self.0.push(format!("text {}", String::from_utf8_lossy(text)));
    }

    fn language(&mut self, lang: &[u8]) {
        self.0.push(format!("lang {}", String::from_utf8_lossy(lang)));
    }

    fn end_marked_content(&mut self) {
        self.0.push("end".into());
    }
}

/// The marked content calls the page of `pdf` makes.
fn marks(pdf: &Pdf) -> Vec<String> {
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(Affine::IDENTITY, Rect::new(0.0, 0.0, 200.0, 200.0), &cache, pdf.xref(), InterpreterSettings::default());
    let mut device = Marks::default();
    interpret_page(&pdf.pages()[0], &mut ctx, &mut device);
    device.0
}

#[test]
fn a_sequences_language_reaches_the_device() {
    // An inline property list.
    assert_eq!(marks(&pdf("/Span << /Lang (de-DE) >> BDC EMC", "<< >>")), ["begin Span", "lang de-DE", "end"]);
    // A property list named in the resources, with replacement text before the language.
    assert_eq!(
        marks(&pdf("/Span /P1 BDC EMC", "<< /Properties << /P1 << /ActualText (fi) /Lang (tr) >> >> >>")),
        ["begin Span", "text fi", "lang tr", "end"]
    );
    // Nested sequences each give their own; a sequence without one gives none.
    assert_eq!(
        marks(&pdf("/Span << /Lang (fr) >> BDC /Span << /MCID 0 >> BDC EMC EMC /Artifact BMC EMC", "<< >>")),
        ["begin Span", "lang fr", "begin Span", "end", "end", "begin Artifact", "end"]
    );
    // A `/Lang` that is not a string is not a language.
    assert_eq!(marks(&pdf("/Span << /Lang /de >> BDC EMC", "<< >>")), ["begin Span", "end"]);
}

#[test]
fn a_named_property_list_is_decoded_once_per_stream() {
    // A long `/ActualText`, as hex, that 500 sequences name.
    let hex: String = "0041".repeat(4096);
    let content = "/Span /P0 BDC EMC\n".repeat(500);
    let resources = format!("<< /Properties << /P0 << /ActualText <FEFF{hex}> /Lang (en) >> >> >>");
    let pdf = pdf(&content, &resources);
    let before = crate::context::named_marked_text_decodes();
    let marks = marks(&pdf);
    let decodes = crate::context::named_marked_text_decodes() - before;
    // Every sequence still gets the text and the language...
    let texts = marks.iter().filter(|m| m.starts_with("text ")).count();
    let langs = marks.iter().filter(|m| *m == "lang en").count();
    assert_eq!((texts, langs), (500, 500));
    assert!(marks.iter().filter(|m| m.starts_with("text ")).all(|m| *m == marks[1]));
    // ...from one decode, not one per sequence.
    assert_eq!(decodes, 1);
}

#[test]
fn the_device_gets_the_same_marked_text_from_the_cache() {
    // The page names `/P0` twice around a form whose own `/Properties` has another `/P0`, and
    // uses an inline list in between.
    let form = "/Span /P0 BDC EMC /Span /P0 BDC EMC";
    let extra = [format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources << /Properties << /P0 << /ActualText (inner) /Lang (fr) >> >> >> /Length {} >>\nstream\n{form}\nendstream",
        form.len()
    )];
    let pdf = pdf_with(
        "/Span /P0 BDC EMC /Span << /ActualText (inline) >> BDC EMC /Fm0 Do /Span /P0 BDC EMC /Span /P1 BDC EMC",
        "<< /XObject << /Fm0 5 0 R >> /Properties << /P0 << /ActualText (outer) /Lang (de) >> /P1 << /MCID 3 >> >> >>",
        &extra,
    );
    assert_eq!(
        marks(&pdf),
        [
            "begin Span",
            "text outer",
            "lang de",
            "end",
            "begin Span",
            "text inline",
            "end",
            "begin Span",
            "text inner",
            "lang fr",
            "end",
            "begin Span",
            "text inner",
            "lang fr",
            "end",
            "begin Span",
            "text outer",
            "lang de",
            "end",
            "begin Span",
            "end",
        ]
    );
}

#[test]
fn property_lists_past_the_cache_limit_still_reach_the_device() {
    // More names than the cache keeps, each used twice: the ones it doesn't keep are decoded
    // at each use, and none loses its text.
    let names = crate::context::MAX_MARKED_TEXT_ENTRIES + 8;
    let properties: String = (0..names).map(|i| format!("/P{i} << /ActualText (t{i}) >> ")).collect();
    let content: String = (0..names).chain(0..names).map(|i| format!("/Span /P{i} BDC EMC\n")).collect();
    let marks = marks(&pdf(&content, &format!("<< /Properties << {properties}>> >>")));
    let expected: Vec<String> =
        (0..names).chain(0..names).flat_map(|i| ["begin Span".to_string(), format!("text t{i}"), "end".to_string()]).collect();
    assert_eq!(marks, expected);
}

#[test]
fn a_pattern_painted_inside_a_page_shares_the_pages_cache_limit() {
    // The page keeps one list with replacement text a little over half the byte limit, then
    // fills with a tiling pattern whose own list is as long. Together they are over the limit,
    // so the pattern's list is decoded at each use instead of kept beside the page's.
    let long = |c: char| c.to_string().repeat(crate::context::MAX_MARKED_TEXT_BYTES / 2 + 1);
    let cell = "/Span /Q BDC EMC /Span /Q BDC EMC";
    let extra = [format!(
        "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources << /Properties << /Q << /ActualText ({}) >> >> >> /Length {} >>\nstream\n{cell}\nendstream",
        long('b'),
        cell.len()
    )];
    let pdf = pdf_with(
        "/Span /P BDC EMC /Pattern cs /Pt0 scn 0 0 10 10 re f /Span /P BDC EMC",
        &format!("<< /Pattern << /Pt0 5 0 R >> /Properties << /P << /ActualText ({}) >> >> >>", long('a')),
        &extra,
    );
    crate::context::take_marked_text_peak_bytes();
    let marks = marks(&pdf);
    let peak = crate::context::take_marked_text_peak_bytes();
    // Every sequence, the pattern's too, still gets its text...
    let texts: Vec<char> = marks.iter().filter_map(|m| m.strip_prefix("text ")).filter_map(|t| t.chars().next()).collect();
    assert_eq!(texts, ['a', 'b', 'b', 'a']);
    // ...and the page's and the pattern's caches together kept no more than the limit.
    assert!(peak <= crate::context::MAX_MARKED_TEXT_BYTES, "kept {peak} bytes at once");
}
