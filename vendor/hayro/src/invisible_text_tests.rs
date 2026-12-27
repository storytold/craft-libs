//! PdfCraft patch: `RenderSettings::invisible_text` and which colour wins when it is set.

use super::{ColorReplacement, InterpreterSettings, Pdf, Pixmap, RenderCache, RenderSettings, render};
use vello_cpu::color::palette::css::WHITE;

/// A 300×50 pt page in six 50 pt columns, all in invisible text with a blue fill colour:
/// Helvetica in mode 3, Helvetica in mode 7, then four Type 3 glyphs: a coloured one (`d0`) that
/// paints its square green itself, an uncoloured one (`d1`), an uncoloured one whose procedure
/// shows the coloured glyph from a second font, and one that shows it in modes 1 and 2. The
/// interpreter draws a Type 3 glyph in fill mode whatever the mode, so the last one pins that
/// the requested colour still wins.
fn fixture() -> Vec<u8> {
    let content = "0 0 1 rg BT /F1 40 Tf 3 Tr 2 10 Td (X) Tj ET \
                   q BT /F1 40 Tf 7 Tr 52 10 Td (X) Tj ET Q \
                   BT /F2 30 Tf 3 Tr 110 10 Td (a) Tj ET \
                   BT /F2 30 Tf 3 Tr 160 10 Td (b) Tj ET \
                   BT /F2 30 Tf 3 Tr 210 10 Td (c) Tj ET \
                   BT /F2 30 Tf 3 Tr 260 10 Td (d) Tj ET";
    let coloured = "1 0 d0 0 1 0 rg 0 0 1 1 re f";
    let shape = "1 0 0 0 1 1 d1 0 0 1 1 re f";
    let nesting = "1 0 0 0 1 1 d1 BT /F3 1 Tf 0 Tr (a) Tj ET";
    let stroked = "1 0 0 0 1 1 d1 BT /F3 1 Tf 1 Tr (a) Tj 2 Tr (a) Tj ET";
    let stream = |body: &str| format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len());
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 50] \
         /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> /Contents 4 0 R >>"
            .to_owned(),
        stream(content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] \
         /FirstChar 97 /LastChar 100 /Widths [1 1 1 1] /Encoding << /Differences [97 /a /b /c /d] >> \
         /CharProcs << /a 7 0 R /b 8 0 R /c 9 0 R /d 11 0 R >> /Resources << /Font << /F3 10 0 R >> >> >>"
            .to_owned(),
        stream(coloured),
        stream(shape),
        stream(nesting),
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] \
         /FirstChar 97 /LastChar 97 /Widths [1] /Encoding << /Differences [97 /a] >> /CharProcs << /a 7 0 R >> >>"
            .to_owned(),
        stream(stroked),
    ];
    assemble(&objs)
}

/// The objects as a PDF file, object 1 first and the catalog.
fn assemble(objs: &[String]) -> Vec<u8> {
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
fn columns(p: &Pixmap, matches: impl Fn([u8; 3]) -> bool) -> [usize; 6] {
    let mut counts = [0; 6];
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

fn red(p: &Pixmap) -> [usize; 6] {
    columns(p, |[r, g, b]| r > 200 && g < 80 && b < 80)
}

/// Pixels that are not red, white or an anti-aliased blend of the two (which keeps green and
/// blue equal): any blue or green paint shows up here.
fn not_red_or_white(p: &Pixmap) -> [usize; 6] {
    columns(p, |[r, g, b]| r < 200 || g.abs_diff(b) > 16)
}

/// A 100×50 pt page whose content is one isolated, non-knockout `/DeviceCMYK` transparency
/// group holding a mode 3 `X` under a blue fill colour.
fn cmyk_group_fixture() -> Vec<u8> {
    let page = "/Fm Do";
    let form = "0 0 1 rg BT /F1 40 Tf 3 Tr 2 10 Td (X) Tj ET";
    let stream = |dict: &str, body: &str| format!("<< {dict} /Length {} >>\nstream\n{body}\nendstream", body.len());
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 50] /Resources << /XObject << /Fm 5 0 R >> >> /Contents 4 0 R >>".to_owned(),
        stream("", page),
        stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 100 50] /Group << /S /Transparency /I true /CS /DeviceCMYK >> \
             /Resources << /Font << /F1 6 0 R >> >>",
            form,
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    assemble(&objs)
}

/// Inside an isolated `/DeviceCMYK` group the requested colour is not mapped through the CMYK
/// profile, which would dull a colour outside its gamut: pure red is painted as it was asked.
#[test]
fn the_requested_colour_is_exact_in_an_isolated_cmyk_group() {
    let pdf = Pdf::new(cmyk_group_fixture()).unwrap();
    let settings = RenderSettings { bg_color: WHITE, invisible_text: Some([255, 0, 0]), ..Default::default() };
    let shown = render(&pdf.pages()[0], &RenderCache::new(), &InterpreterSettings::default(), &settings);
    let mut exact = 0;
    for y in 0..shown.height() {
        for x in 0..shown.width() {
            let s = shown.sample(x, y);
            let [r, g, b] = [s.r, s.g, s.b];
            assert!(r > 200 && g.abs_diff(b) <= 16, "only red and white are painted: {:?}", [r, g, b]);
            exact += usize::from([r, g, b] == [255, 0, 0]);
        }
    }
    assert!(exact > 0, "some pixel is exactly the requested colour");
}

#[test]
fn invisible_text_is_painted_only_when_asked() {
    let hidden = render_with(None, None);
    assert_eq!(not_red_or_white(&hidden), [0; 6], "invisible text paints nothing by default");
    assert_eq!(red(&hidden), [0; 6]);

    let shown = red(&render_with(Some([255, 0, 0]), None));
    assert!(shown.iter().all(|&n| n > 0), "every column is shown: {shown:?}");
}

/// The requested colour wins over the fill colour (blue) and over a coloured Type 3 glyph's
/// own colour (green), shown directly or from another glyph: nothing but red is painted.
#[test]
fn the_requested_colour_wins_over_the_text_colours() {
    let shown = render_with(Some([255, 0, 0]), None);
    assert_eq!(not_red_or_white(&shown), [0; 6], "only the requested colour, with white between");
}

/// Reading colours that would turn text and line art green leave shown invisible text in the
/// requested colour.
#[test]
fn the_requested_colour_wins_over_reading_colours() {
    let reading = ColorReplacement { text: [0, 255, 0], background: [255, 255, 255], only_black: false, line_art: true };
    let shown = render_with(Some([255, 0, 0]), Some(reading));
    assert_eq!(not_red_or_white(&shown), [0; 6], "only the requested colour under reading colours");
    let red = red(&shown);
    assert!(red.iter().all(|&n| n > 0), "every column is shown: {red:?}");
}
