//! Craft patch (re start) tests: a segment after `re` begins a new subpath at the rectangle's
//! corner (ISO 32000-2 Table 59), not at the origin.

use crate::font::Glyph;
use crate::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, interpret_page,
};
use hayro_syntax::Pdf;
use kurbo::{Affine, BezPath, PathEl, Rect, Shape};

/// A PDF with one 200 by 200 page that draws `content`.
fn pdf(content: &str) -> Pdf {
    let bodies = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources << >> >>".to_string(),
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

/// A device that keeps every path it is asked to draw.
#[derive(Default)]
struct Bounds(Vec<BezPath>);

impl<'a> Device<'a> for Bounds {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}

    fn set_blend_mode(&mut self, _: BlendMode) {}

    fn draw_path(&mut self, path: &BezPath, transform: Affine, _: &Paint<'a>, _: &PathDrawMode) {
        self.0.push(transform * path.clone());
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph(&mut self, _: &Glyph<'a>, _: Affine, _: Affine, _: &Paint<'a>, _: &GlyphDrawMode) {}

    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {}

    fn pop_clip_path(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// The paths the page of `pdf` draws.
fn drawn(pdf: &Pdf) -> Vec<BezPath> {
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(Affine::IDENTITY, Rect::new(0.0, 0.0, 200.0, 200.0), &cache, pdf.xref(), InterpreterSettings::default());
    let mut device = Bounds::default();
    interpret_page(&pdf.pages()[0], &mut ctx, &mut device);
    device.0
}

#[test]
fn a_segment_after_a_rectangle_starts_at_its_corner() {
    // The rectangle spans (150, 150) to (160, 160); the line runs from its corner to (100, 150).
    // A line from anywhere else, such as the origin, reaches outside what the two span.
    let spanned = Rect::new(100.0, 150.0, 160.0, 160.0);
    for content in [
        "0 0 0 RG 150 150 10 10 re 100 150 l S",
        // A negative width puts the corner on the right.
        "0 0 0 RG 160 150 -10 10 re 100 150 l S",
        // After a path that ended somewhere else.
        "0 0 0 RG 20 30 m 40 50 l S 150 150 10 10 re 100 150 l S",
    ] {
        let paths = drawn(&pdf(content));
        let path = paths.last().expect("the page strokes a path");
        let last = path.bounding_box();
        assert!(spanned.inflate(0.01, 0.01).contains_rect(last), "{content}: stroked {last:?}, outside {spanned:?}");
        let elements = path.elements();
        let Some(PathEl::MoveTo(corner)) = elements.first() else {
            panic!("{content}: rectangle has no starting point");
        };
        let Some([PathEl::MoveTo(start), PathEl::LineTo(_)]) = elements.get(elements.len().saturating_sub(2)..) else {
            panic!("{content}: expected a new line subpath after the rectangle");
        };
        assert_eq!(start, corner, "{content}: line starts at the rectangle's written corner");
    }
}
