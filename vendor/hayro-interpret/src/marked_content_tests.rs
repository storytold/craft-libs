//! Craft patch (language) tests: a marked content sequence's `/Lang` (ISO 32000-2 §14.9.2)
//! reaches the device, from an inline property list or one named in the resources' `/Properties`.

use crate::font::Glyph;
use crate::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, interpret_page,
};
use hayro_syntax::Pdf;
use kurbo::{Affine, BezPath, Rect};

/// A PDF with one 200 by 200 page that draws `content` with the page resources `resources`.
fn pdf(content: &str, resources: &str) -> Pdf {
    let bodies = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources {resources} >>"),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ];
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

    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}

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
