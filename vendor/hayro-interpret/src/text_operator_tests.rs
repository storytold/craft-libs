//! Craft patch (text operators) tests: the device receives the start and the end of each text
//! object and text-showing operator, with the text knockout and the painting of the operator
//! (ISO 32000-2 §9.3.8, §9.4), and the glyphs of the operator come between the two.

use crate::font::Glyph;
use crate::pattern::Pattern;
use crate::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, TextShow,
    interpret_page,
};
use hayro_syntax::Pdf;
use kurbo::{Affine, BezPath, Rect};

fn stream(entries: &str, content: &str) -> String {
    format!("<< /Length {} {entries} >>\nstream\n{content}\nendstream", content.len())
}

/// A PDF with one 200 by 200 page that draws `content`, followed by the objects that its
/// resources name: `/F1` Helvetica, `/F3` a Type 3 font whose glyphs `a` and `b` are shapes that show
/// text of their own, stroked and filled and stroked, `/On` and `/Off` with `TK` true and false,
/// `/Alpha` with `ca` and `CA`, `/Multiply` with that blend mode, `/Fm` a form that shows text with
/// knockout off, and `/P` an uncolored tiling pattern whose cell shows text.
fn pdf(content: &str) -> Pdf {
    let resources = "<< /Font << /F1 5 0 R /F3 6 0 R >> /ExtGState << /On << /TK true >> /Off << /TK false >> /Alpha << /ca 0.5 /CA 0.25 >> /Multiply << /BM /Multiply >> >> /XObject << /Fm 8 0 R >> /Pattern << /P 9 0 R >> /ColorSpace << /CS [/Pattern /DeviceGray] >> >>";
    let font = "<< /Font << /F1 5 0 R >> /ExtGState << /Off << /TK false >> >> >>";
    let bodies = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources {resources} >>"),
        stream("", content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /a 7 0 R /b 10 0 R >> /Encoding << /Type /Encoding /Differences [97 /a /b] >> /FirstChar 97 /LastChar 98 /Widths [1000 1000] /Resources {font} >>"
        ),
        stream("", "1000 0 0 0 1000 1000 d1 BT /F1 900 Tf 1 Tr (i) Tj ET"),
        stream(&format!("/Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources {font}"), "/Off gs BT /F1 10 Tf (f) Tj ET"),
        stream(
            &format!("/Type /Pattern /PatternType 1 /PaintType 2 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources {font}"),
            "BT /F1 10 Tf (p) Tj ET",
        ),
        stream("", "1000 0 0 0 1000 1000 d1 BT /F1 900 Tf 2 Tr (i) Tj ET"),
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

/// A device that records the calls about text, in order: `BT` and `ET`; `(` and `)` for an
/// operator, the first with `f` when it fills and `s` when it strokes, each with its alpha unless
/// that is 1, and with `!` when text knockout is off; `fill`, `stroke`, `clip` or `none` for a
/// glyph; and `[` and `]` for the group of a fill and a stroke, which it takes for text when
/// `groups_text` is set. With `in_knockout` it is within a knockout group. It draws the content of each
/// Type 3 glyph that isn't invisible, and of each tiling pattern it fills with, into itself.
#[derive(Default)]
struct Calls {
    list: Vec<String>,
    groups_text: bool,
    in_knockout: bool,
}

impl Calls {
    fn call(&mut self, name: &str) {
        self.list.push(name.to_string());
    }
}

impl<'a> Device<'a> for Calls {
    fn groups_text_fill_and_stroke(&self) -> bool {
        self.groups_text
    }

    fn in_knockout_group(&mut self) -> bool {
        self.in_knockout
    }

    fn push_fill_stroke_group(&mut self, _: Option<SoftMask<'a>>, _: BlendMode) {
        self.call("[");
    }

    fn pop_fill_stroke_group(&mut self) {
        self.call("]");
    }

    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}

    fn set_blend_mode(&mut self, _: BlendMode) {}

    fn draw_path(&mut self, _: &BezPath, transform: Affine, paint: &Paint<'a>, _: &PathDrawMode) {
        if let Paint::Pattern(pattern) = paint
            && let Pattern::Tiling(tiling) = &**pattern
        {
            tiling.interpret(self, transform, false);
        }
    }

    fn push_clip_path(&mut self, _: &ClipPath) {
        self.call("clip path");
    }

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph(&mut self, glyph: &Glyph<'a>, transform: Affine, glyph_transform: Affine, paint: &Paint<'a>, mode: &GlyphDrawMode) {
        self.call(match mode {
            GlyphDrawMode::Fill => "fill",
            GlyphDrawMode::Stroke(_) => "stroke",
            GlyphDrawMode::Clip => "clip",
            GlyphDrawMode::Invisible => "none",
        });
        if let (Glyph::Type3(glyph), false) = (glyph, matches!(mode, GlyphDrawMode::Invisible)) {
            glyph.interpret(self, transform, glyph_transform, paint);
        }
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {}

    fn pop_clip_path(&mut self) {}

    fn pop_transparency_group(&mut self) {}

    fn begin_text_object(&mut self) {
        self.call("BT");
    }

    fn end_text_object(&mut self) {
        self.call("ET");
    }

    fn begin_text_show(&mut self, show: TextShow) {
        let paints = [(show.fill, "f"), (show.stroke, "s")].into_iter().filter_map(|(alpha, mark)| {
            let alpha = alpha?;
            Some(if alpha == 1.0 { mark.to_string() } else { format!("{mark}{alpha}") })
        });
        let marks: String = paints.chain((!show.knockout).then(|| "!".to_string())).collect();
        self.call(&format!("({marks}"));
    }

    fn end_text_show(&mut self) {
        self.call(")");
    }
}

/// The calls about text that the page drawing `content` makes, less the clip to the page.
fn calls(content: &str) -> String {
    calls_of(Calls::default(), content)
}

/// [`calls`] to a device that takes the group of the text it fills and strokes.
fn grouped_calls(content: &str) -> String {
    calls_of(Calls { groups_text: true, ..Calls::default() }, content)
}

fn calls_of(mut device: Calls, content: &str) -> String {
    let pdf = pdf(content);
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(Affine::IDENTITY, Rect::new(0.0, 0.0, 200.0, 200.0), &cache, pdf.xref(), InterpreterSettings::default());
    interpret_page(&pdf.pages()[0], &mut ctx, &mut device);
    let from = device.list.iter().position(|call| call != "clip path").unwrap_or(device.list.len());
    device.list.split_off(from).join(" ")
}

/// A see-through fill and stroke of one operator are a knockout group (ISO 32000-2 §11.7.4.4): one for
/// all of its glyphs with text knockout on, and one for each glyph with it off (§9.3.8).
#[test]
fn a_see_through_fill_and_stroke_of_one_operator_are_a_group() {
    let show = "BT /F1 10 Tf 2 Tr [(a) -200 (b)] TJ ET";
    for (state, want) in [
        ("/Alpha gs", "BT (f0.5s0.25 [ fill fill stroke stroke ] ) ET"),
        ("/Alpha gs /Off gs", "BT (f0.5s0.25! [ fill stroke ] [ fill stroke ] ) ET"),
        ("/Multiply gs", "BT (fs [ fill fill stroke stroke ] ) ET"),
        // Opaque, the stroke hides the fill below it without one.
        ("", "BT (fs fill fill stroke stroke ) ET"),
        ("/Off gs", "BT (fs! fill fill stroke stroke ) ET"),
    ] {
        assert_eq!(grouped_calls(&format!("{state} {show}")), want, "{state}");
    }
    // Text that clips too is painted alike, and its clip comes after the group.
    assert_eq!(grouped_calls("/Alpha gs BT /F1 10 Tf 6 Tr (a) Tj ET"), "BT (f0.5s0.25 [ fill stroke ] ) ET clip path");
    assert_eq!(grouped_calls("/Alpha gs /Off gs BT /F1 10 Tf 6 Tr (a) Tj ET"), "BT (f0.5s0.25! [ fill stroke ] ) ET clip path");
    // Text that is only filled or only stroked has none.
    assert_eq!(grouped_calls("/Alpha gs BT /F1 10 Tf (a) Tj 1 Tr (a) Tj ET"), "BT (f0.5 fill ) (s0.25 stroke ) ET");
    // Nor does a device get one that doesn't ask for it.
    assert_eq!(calls(&format!("/Alpha gs {show}")), "BT (f0.5s0.25 fill fill stroke stroke ) ET");
}

/// The elements of a knockout group replace each other, so the text in it needs no group of its own.
/// With text knockout off the fill of a glyph comes after the stroke of the one before, also when both
/// are opaque.
#[test]
fn text_in_a_knockout_group_keeps_the_order_of_its_objects() {
    for (state, want) in [
        ("/Alpha gs", "BT (f0.5s0.25 fill fill stroke stroke ) ET"),
        ("/Alpha gs /Off gs", "BT (f0.5s0.25! fill stroke fill stroke ) ET"),
        ("/Off gs", "BT (fs! fill stroke fill stroke ) ET"),
    ] {
        let device = Calls { groups_text: true, in_knockout: true, ..Calls::default() };
        assert_eq!(calls_of(device, &format!("{state} BT /F1 10 Tf 2 Tr (ab) Tj ET")), want, "{state}");
    }
}

/// A Type 3 glyph is painted once in any mode, so its operator has no group. Text in its procedure
/// has one, also where the glyph is a shape in the paint of the text.
#[test]
fn text_in_a_glyph_procedure_has_a_group_and_the_glyph_has_none() {
    assert_eq!(grouped_calls("/Alpha gs BT /F3 10 Tf 2 Tr (a) Tj ET"), "BT (f0.5 fill BT (s0.25 stroke ) ET ) ET");
    assert_eq!(grouped_calls("/Alpha gs BT /F3 10 Tf (b) Tj ET"), "BT (f0.5 fill BT (f0.5s0.25 [ fill stroke ] ) ET ) ET");
}

#[test]
fn each_text_operator_is_one_show_of_its_glyphs() {
    for (operators, want) in [
        ("(ab) Tj", "(f fill fill )"),
        ("(a) Tj (b) Tj", "(f fill ) (f fill )"),
        // Every string of an array is of the same operator.
        ("[(a) -200 (b)] TJ", "(f fill fill )"),
        ("(a) ' 1 2 (b) \"", "(f fill ) (f fill )"),
        // One that draws no glyph is told of too.
        ("() Tj [] TJ [-200] TJ (a) Tj", "(f ) (f ) (f ) (f fill )"),
    ] {
        assert_eq!(calls(&format!("BT /F1 10 Tf {operators} ET")), format!("BT {want} ET"), "{operators}");
    }
}

#[test]
fn a_show_tells_what_its_rendering_mode_paints() {
    let shows = ["(f fill )", "(s stroke )", "(fs fill stroke )", "( none )", "(f fill )", "(s stroke )", "(fs fill stroke )", "( clip )"];
    for (mode, show) in shows.iter().enumerate() {
        let clips = if mode < 4 { "" } else { " clip path" };
        assert_eq!(calls(&format!("BT /F1 10 Tf {mode} Tr (a) Tj ET")), format!("BT {show} ET{clips}"), "{mode}");
    }
    // Each kind of paint has its own alpha, told only when the operator paints so.
    assert_eq!(calls("/Alpha gs BT /F1 10 Tf 2 Tr (a) Tj 0 Tr (a) Tj 1 Tr (a) Tj ET"), "BT (f0.5s0.25 fill stroke ) (f0.5 fill ) (s0.25 stroke ) ET");
    // The operator's fills all come before its strokes.
    assert_eq!(calls("BT /F1 10 Tf 2 Tr [(a) (b)] TJ ET"), "BT (fs fill fill stroke stroke ) ET");
}

#[test]
fn a_show_has_the_text_knockout_of_its_graphics_state() {
    // It is on at the start of a page.
    assert_eq!(calls("BT /F1 10 Tf (a) Tj ET /Off gs BT (a) Tj ET /On gs BT (a) Tj ET"), "BT (f fill ) ET BT (f! fill ) ET BT (f fill ) ET");
    // Set within a text object it counts from the next operator on.
    assert_eq!(calls("BT /F1 10 Tf (a) Tj /Off gs (a) Tj ET"), "BT (f fill ) (f! fill ) ET");
    // `Q` restores it, and a form's own setting ends with the form.
    assert_eq!(calls("/F1 10 Tf q /Off gs BT (a) Tj ET Q BT (a) Tj ET"), "BT (f! fill ) ET BT (f fill ) ET");
    let form = calls("/F1 10 Tf /Fm Do BT (a) Tj ET");
    let form: Vec<&str> = form.split(' ').filter(|call| !matches!(*call, "clip" | "path")).collect();
    assert_eq!(form, ["BT", "(f!", "fill", ")", "ET", "BT", "(f", "fill", ")", "ET"]);
}

#[test]
fn each_text_object_that_begins_ends_once() {
    // Without an `ET` it ends at the next `BT`, or with the content.
    assert_eq!(calls("BT /F1 10 Tf (a) Tj BT (a) Tj ET"), "BT (f fill ) ET BT (f fill ) ET");
    assert_eq!(calls("BT /F1 10 Tf (a) Tj"), "BT (f fill ) ET");
    // An `ET` without a `BT` ends none.
    assert_eq!(calls("ET BT /F1 10 Tf (a) Tj ET ET"), "BT (f fill ) ET");
}

/// The text of a Type 3 glyph procedure, and of the cell of an uncolored pattern, reaches the device
/// through one that sets its paint. The first is nested in the operator that shows the glyph.
#[test]
fn text_in_a_glyph_procedure_and_in_a_pattern_cell_is_shown_too() {
    // The glyph is filled in mode 1, as a Type 3 glyph is, and its procedure takes the text
    // knockout in force.
    assert_eq!(calls("BT /F3 10 Tf 1 Tr (a) Tj ET"), "BT (f fill BT (s stroke ) ET ) ET");
    assert_eq!(calls("/Off gs BT /F3 10 Tf (a) Tj ET"), "BT (f! fill BT (s! stroke ) ET ) ET");
    assert_eq!(calls("BT /F3 10 Tf 3 Tr (a) Tj ET"), "BT ( none ) ET");
    let cell = calls("/CS cs 0.5 /P scn 0 0 10 10 re f");
    let cell: Vec<&str> = cell.split(' ').filter(|call| !matches!(*call, "clip" | "path")).collect();
    assert_eq!(cell, ["BT", "(f", "fill", ")", "ET"]);
}
