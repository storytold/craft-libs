//! PdfCraft patch: `RenderSettings::invisible_text` and which colour wins when it is set.

use super::{ColorReplacement, InterpreterSettings, Pdf, Pixmap, RenderCache, RenderSettings, render};
use vello_cpu::color::palette::css::WHITE;

/// A 200×50 pt page in four 50 pt columns, all in invisible text with a blue fill colour:
/// Helvetica in mode 3, Helvetica in mode 7, a coloured Type 3 glyph (`d0`) that paints its
/// square green itself, and an uncoloured one (`d1`).
fn fixture() -> Vec<u8> {
    let content = "0 0 1 rg BT /F1 40 Tf 3 Tr 2 10 Td (XX) Tj ET \
                   q BT /F1 40 Tf 7 Tr 52 10 Td (XX) Tj ET Q \
                   BT /F2 30 Tf 3 Tr 110 10 Td (a) Tj ET \
                   BT /F2 30 Tf 3 Tr 160 10 Td (b) Tj ET";
    let coloured = "1 0 d0 0 1 0 rg 0 0 1 1 re f";
    let shape = "1 0 0 0 1 1 d1 0 0 1 1 re f";
    let stream = |body: &str| format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len());
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 50] \
         /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> /Contents 4 0 R >>"
            .to_owned(),
        stream(content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] \
         /FirstChar 97 /LastChar 98 /Widths [1 1] /Encoding << /Differences [97 /a /b] >> \
         /CharProcs << /a 7 0 R /b 8 0 R >> >>"
            .to_owned(),
        stream(coloured),
        stream(shape),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

fn render_with(invisible_text: Option<[u8; 3]>, color_replacement: Option<ColorReplacement>) -> Pixmap {
    let pdf = Pdf::new(fixture()).unwrap();
    let settings = RenderSettings { bg_color: WHITE, invisible_text, color_replacement, ..Default::default() };
    render(&pdf.pages()[0], &RenderCache::new(), &InterpreterSettings::default(), &settings)
}

/// Pixels in each 50 px column that `matches`.
fn columns(p: &Pixmap, matches: impl Fn([u8; 3]) -> bool) -> [usize; 4] {
    let mut counts = [0; 4];
    for y in 0..p.height() {
        for x in 0..p.width() {
            let s = p.sample(x, y);
            if matches([s.r, s.g, s.b])
                && let Some(c) = counts.get_mut(usize::from(x / 50))
            {
                *c += 1;
            }
        }
    }
    counts
}

fn red(p: &Pixmap) -> [usize; 4] {
    columns(p, |[r, g, b]| r > 200 && g < 80 && b < 80)
}

/// Pixels that are not red, white or an anti-aliased blend of the two (which keeps green and
/// blue equal): any blue or green paint shows up here.
fn not_red_or_white(p: &Pixmap) -> [usize; 4] {
    columns(p, |[r, g, b]| r < 200 || g.abs_diff(b) > 16)
}

#[test]
fn invisible_text_is_painted_only_when_asked() {
    let hidden = render_with(None, None);
    assert_eq!(not_red_or_white(&hidden), [0; 4], "invisible text paints nothing by default");
    assert_eq!(red(&hidden), [0; 4]);

    let shown = render_with(Some([255, 0, 0]), None);
    let [mode3, mode7, coloured, shape] = red(&shown);
    assert!(mode3 > 100 && mode7 > 100, "modes 3 and 7 are shown: {mode3}, {mode7}");
    assert!(coloured > 400 && shape > 400, "both Type 3 glyphs are shown: {coloured}, {shape}");
}

/// The requested colour wins over the fill colour (blue) and over a coloured Type 3 glyph's
/// own colour (green): nothing but red is painted.
#[test]
fn the_requested_colour_wins_over_the_text_colours() {
    let shown = render_with(Some([255, 0, 0]), None);
    assert_eq!(not_red_or_white(&shown), [0; 4], "only the requested colour, with white between");
}

/// Reading colours that would turn every dark or saturated paint green leave shown invisible
/// text in the requested colour.
#[test]
fn the_requested_colour_wins_over_reading_colours() {
    let reading = ColorReplacement { text: [0, 255, 0], background: [0, 255, 0], only_black: false, line_art: true };
    let shown = render_with(Some([255, 0, 0]), Some(reading));
    let [mode3, mode7, coloured, shape] = red(&shown);
    assert!(mode3 > 100 && mode7 > 100 && coloured > 400 && shape > 400, "red under reading colours: {mode3}, {mode7}, {coloured}, {shape}");
}
