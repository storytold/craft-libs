//! PdfCraft patch (89) tests: a form that draws itself through a soft mask, a tiling pattern or
//! a Type 3 glyph set inside it is skipped, and the page is not reported truncated. A soft mask,
//! tiling pattern or Type 3 glyph set outside a form draws that form in full when the device
//! interprets it while drawing the form. The tests of a form that draws itself directly or
//! through another form are in `context.rs`.

use crate::context::{MAX_PAGE_CONTENT, charge_content, content_was_truncated};
use crate::font::{Glyph, Type3Glyph};
use crate::pattern::Pattern;
use crate::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache,
    InterpreterSettings, InterpreterWarning, Paint, PathDrawMode, SoftMask, interpret_page,
};
use hayro_syntax::Pdf;
use kurbo::{Affine, BezPath, Rect};
use std::sync::{Arc, Mutex};

/// A PDF with one 100 by 100 page whose resources are `resources` and whose content is
/// `content`, followed by `objects` as objects 5, 6 and so on.
fn pdf(resources: &str, content: &str, objects: &[String]) -> Pdf {
    let mut bodies = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources {resources} >>"
        ),
        stream("", content),
    ];
    bodies.extend_from_slice(objects);
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", bodies.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            bodies.len() + 1
        )
        .as_bytes(),
    );
    Pdf::new(out).expect("synthetic pdf")
}

fn stream(entries: &str, content: &str) -> String {
    format!(
        "<< /Length {} {entries} >>\nstream\n{content}\nendstream",
        content.len()
    )
}

/// A form 10 by 10 that draws `content` with the resources of whatever draws it.
fn form(content: &str) -> String {
    stream("/Type /XObject /Subtype /Form /BBox [0 0 10 10]", content)
}

/// A soft mask group that draws `content` with `resources`.
fn mask_group(resources: &str, content: &str) -> String {
    stream(
        &format!(
            "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Group << /S /Transparency >> /Resources {resources}"
        ),
        content,
    )
}

/// A colored tiling pattern whose cell draws `content` with `resources`.
fn tiling(resources: &str, content: &str) -> String {
    stream(
        &format!(
            "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources {resources}"
        ),
        content,
    )
}

/// A Type 3 font whose glyph `a` is drawn by the procedure in object `proc`, with `resources`.
fn type3(resources: &str, proc: usize) -> String {
    format!(
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /a {proc} 0 R >> /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [1000] /Resources {resources} >>"
    )
}

/// The paths a device was given, by where they were drawn.
#[derive(Default, Debug, PartialEq)]
struct Drawn {
    paths: usize,
    in_masks: usize,
    in_patterns: usize,
    in_glyphs: usize,
}

/// A device that interprets every soft mask it is given, every tiling pattern it fills with and
/// every Type 3 glyph it draws, each into a device of its own, at the time it is given them. With
/// `defer_glyphs`, it keeps the first Type 3 glyph and interprets it at the next path instead.
#[derive(Default)]
struct Recorder<'a> {
    drawn: Drawn,
    defer_glyphs: bool,
    deferred: Option<Box<Type3Glyph<'a>>>,
}

impl Recorder<'_> {
    fn absorb(&mut self, inner: &Recorder<'_>) -> usize {
        let d = &inner.drawn;
        self.drawn.in_masks += d.in_masks;
        self.drawn.in_patterns += d.in_patterns;
        self.drawn.in_glyphs += d.in_glyphs;
        d.paths
    }
}

impl<'a> Device<'a> for Recorder<'a> {
    fn set_soft_mask(&mut self, mask: Option<SoftMask<'a>>) {
        if let Some(mask) = mask {
            let mut inner = Recorder::default();
            mask.interpret(&mut inner);
            self.drawn.in_masks += self.absorb(&inner);
        }
    }

    fn set_blend_mode(&mut self, _: BlendMode) {}

    fn draw_path(&mut self, _: &BezPath, transform: Affine, paint: &Paint<'a>, _: &PathDrawMode) {
        self.drawn.paths += 1;
        if let Paint::Pattern(pattern) = paint
            && let Pattern::Tiling(tiling) = &**pattern
        {
            let mut inner = Recorder::default();
            tiling.interpret(&mut inner, transform, false);
            self.drawn.in_patterns += self.absorb(&inner);
        }
        if let Some(glyph) = self.deferred.take() {
            let mut inner = Recorder::default();
            glyph.interpret(&mut inner, Affine::IDENTITY, Affine::IDENTITY, paint);
            self.drawn.in_glyphs += self.absorb(&inner);
        }
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph(
        &mut self,
        glyph: &Glyph<'a>,
        transform: Affine,
        glyph_transform: Affine,
        paint: &Paint<'a>,
        _: &GlyphDrawMode,
    ) {
        let Glyph::Type3(glyph) = glyph else {
            return;
        };
        if self.defer_glyphs {
            self.deferred = Some(glyph.clone());
            return;
        }
        let mut inner = Recorder::default();
        glyph.interpret(&mut inner, transform, glyph_transform, paint);
        self.drawn.in_glyphs += self.absorb(&inner);
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {}

    fn pop_clip_path(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// Draws the page of `pdf` and returns what was drawn and whether the page was reported
/// truncated.
fn draw(pdf: &Pdf, defer_glyphs: bool) -> (Drawn, bool) {
    draw_within(pdf, defer_glyphs, MAX_PAGE_CONTENT)
}

/// [`draw`], when forms may decode only `content_left` bytes.
fn draw_within(pdf: &Pdf, defer_glyphs: bool, content_left: usize) -> (Drawn, bool) {
    let cache = InterpreterCache::new();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let sink = warnings.clone();
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |warning| sink.lock().expect("warnings").push(warning)),
        ..InterpreterSettings::default()
    };
    let mut ctx = Context::new(
        Affine::IDENTITY,
        Rect::new(0.0, 0.0, 100.0, 100.0),
        &cache,
        pdf.xref(),
        settings,
    );
    charge_content(MAX_PAGE_CONTENT - content_left);
    let mut device = Recorder {
        defer_glyphs,
        ..Recorder::default()
    };
    let page = &pdf.pages()[0];
    interpret_page(page, &mut ctx, &mut device);
    let warnings = warnings.lock().expect("warnings");
    let truncated = warnings
        .iter()
        .any(|w| matches!(w, InterpreterWarning::ContentTruncated));
    assert_eq!(truncated, content_was_truncated());
    (device.drawn, truncated)
}

const SQUARE: &str = "0 0 10 10 re f";

// The forms below have no resources of their own and reach themselves through the page's.

#[test]
fn a_soft_mask_set_outside_a_form_draws_that_form() {
    // The mask is set on the page and draws the form the page then draws; the device interprets
    // it while it draws that form.
    let pdf = pdf(
        "<< /XObject << /F 5 0 R >> /ExtGState << /GS << /SMask << /S /Alpha /G 6 0 R >> >> >> >>",
        "/GS gs /F Do",
        &[
            form(SQUARE),
            mask_group("<< /XObject << /F 5 0 R >> >>", "/F Do"),
        ],
    );
    let (drawn, truncated) = draw(&pdf, false);
    assert!(drawn.in_masks > 0, "{drawn:?}");
    assert_eq!(drawn.paths, 1);
    assert!(!truncated);
}

#[test]
fn a_soft_mask_set_inside_a_form_that_it_draws_skips_that_form() {
    let pdf = pdf(
        "<< /XObject << /F 5 0 R >> /ExtGState << /GS << /SMask << /S /Alpha /G 6 0 R >> >> >> >>",
        "/F Do",
        &[
            form("/GS gs 0 0 10 10 re f"),
            mask_group("<< /XObject << /F 5 0 R >> >>", "/F Do"),
        ],
    );
    let (drawn, truncated) = draw(&pdf, false);
    assert_eq!(
        drawn,
        Drawn {
            paths: 1,
            ..Drawn::default()
        }
    );
    assert!(!truncated);
}

#[test]
fn a_tiling_pattern_set_outside_a_form_draws_that_form() {
    let pdf = pdf(
        "<< /XObject << /F 5 0 R >> /Pattern << /P 6 0 R >> >>",
        "/Pattern cs /P scn /F Do",
        &[
            form(SQUARE),
            tiling("<< /XObject << /F 5 0 R >> >>", "/F Do"),
        ],
    );
    let (drawn, truncated) = draw(&pdf, false);
    assert!(drawn.in_patterns > 0, "{drawn:?}");
    assert!(!truncated);
}

#[test]
fn a_tiling_pattern_set_inside_a_form_that_it_draws_skips_that_form() {
    let pdf = pdf(
        "<< /XObject << /F 5 0 R >> /Pattern << /P 6 0 R >> >>",
        "/F Do",
        &[
            form("/Pattern cs /P scn 0 0 10 10 re f"),
            tiling("<< /XObject << /F 5 0 R >> >>", "/F Do"),
        ],
    );
    let (drawn, truncated) = draw(&pdf, false);
    assert_eq!(
        drawn,
        Drawn {
            paths: 1,
            ..Drawn::default()
        }
    );
    assert!(!truncated);
}

#[test]
fn a_type3_glyph_shown_outside_a_form_draws_that_form() {
    // The device keeps the glyph shown on the page and interprets it while it draws the form.
    let pdf = pdf(
        "<< /XObject << /F 5 0 R >> /Font << /T 6 0 R >> >>",
        "BT /T 10 Tf (a) Tj ET /F Do",
        &[
            form(SQUARE),
            type3("<< /XObject << /F 5 0 R >> >>", 7),
            stream("", "1000 0 d0 /F Do"),
        ],
    );
    let (drawn, truncated) = draw(&pdf, true);
    assert!(drawn.in_glyphs > 0, "{drawn:?}");
    assert!(!truncated);
}

#[test]
fn a_type3_glyph_shown_inside_a_form_that_it_draws_skips_that_form() {
    let pdf = pdf(
        "<< /XObject << /F 5 0 R >> /Font << /T 6 0 R >> >>",
        "/F Do",
        &[
            form("BT /T 10 Tf (a) Tj ET 0 0 10 10 re f"),
            type3("<< /XObject << /F 5 0 R >> >>", 7),
            stream("", "1000 0 d0 /F Do"),
        ],
    );
    let (drawn, truncated) = draw(&pdf, false);
    assert_eq!(
        drawn,
        Drawn {
            paths: 1,
            ..Drawn::default()
        }
    );
    assert!(!truncated);
}

// Craft patch (shared resources): a file may give a page and the forms, patterns and fonts it uses
// one resource object, which names those same forms, patterns and fonts. LibreOffice does so for
// the forms it writes see-through text into.

/// The page's resources are object 5; `through` is what the page draws, reached through them, and
/// it names them as its own to draw the square, form 6. A second case shares only the `/XObject`
/// dictionary inside.
fn draw_through(lists: &str, content: &str, through: impl Fn(&str) -> Vec<String>) -> [Drawn; 2] {
    [("5 0 R", "5 0 R"), ("5 0 R", "<< /XObject 7 0 R >>")].map(|(page, own)| {
        let mut objects = vec![
            format!("<< /XObject 7 0 R {lists} >>"),
            form(SQUARE),
            "<< /Square 6 0 R /F 8 0 R >>".to_string(),
        ];
        objects.extend(through(own));
        let (drawn, truncated) = draw(&pdf(page, content, &objects), false);
        assert!(!truncated);
        drawn
    })
}

#[test]
fn a_form_draws_with_the_resources_it_was_found_in() {
    let form = |own: &str| {
        let entries = format!("/Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources {own}");
        vec![stream(&entries, "/Square Do")]
    };
    for drawn in draw_through("", "/F Do", form) {
        assert_eq!(drawn.paths, 1);
    }
}

#[test]
fn a_tiling_pattern_draws_with_the_resources_it_was_found_in() {
    let pattern = |own: &str| vec![tiling(own, "/Square Do")];
    let content = "/Pattern cs /P scn 0 0 10 10 re f";
    for drawn in draw_through("/Pattern << /P 8 0 R >>", content, pattern) {
        assert!(drawn.in_patterns > 0, "{drawn:?}");
    }
}

#[test]
fn a_type3_font_draws_with_the_font_list_it_was_found_in() {
    // The page and the font share a `/Font` list; the font's glyph shows one of the list's others.
    // The font names the list, or its glyph's procedure does.
    let list = "<< /Font 5 0 R >>";
    for (font, procedure) in [(list, ""), ("<< >>", "/Resources << /Font 5 0 R >>")] {
        let pdf = pdf(
            list,
            "BT /T 10 Tf (a) Tj ET",
            &[
                "<< /T 6 0 R /U 8 0 R >>".to_string(),
                type3(font, 7),
                stream(procedure, "1000 0 d0 BT /U 1000 Tf (a) Tj ET"),
                type3("<< >>", 9),
                stream("", &format!("1000 0 d0 {SQUARE}")),
            ],
        );
        let (drawn, truncated) = draw(&pdf, false);
        assert_eq!(drawn.in_glyphs, 1, "{font} {procedure}");
        assert!(!truncated);
    }
}

#[test]
fn a_tiling_pattern_that_paints_itself_leaves_the_rest_of_the_page() {
    // The cell fills with its own pattern: nested to the depth limit two fills spend the page's
    // nested paints, and so do as many skipped fills as it has, if they count. The form inside
    // the form drawn after it is then lost.
    let own = "<< /Pattern << /P 5 0 R >> >>";
    for fills in [2, crate::context::MAX_NESTED_PAINTS as usize] {
        let cell = format!("/Pattern cs /P scn {}", "0 0 10 10 re f ".repeat(fills));
        let pdf = pdf(
            "<< /Pattern << /P 5 0 R >> /XObject << /F 6 0 R /Inner 7 0 R >> >>",
            "/Pattern cs /P scn 0 0 10 10 re f /F Do",
            &[tiling(own, &cell), form("/Inner Do"), form(SQUARE)],
        );
        let (drawn, _) = draw(&pdf, false);
        assert_eq!(drawn.paths, 2, "{fills} fills");
    }
}

#[test]
fn forms_that_draw_each_other_through_shared_resources_are_each_drawn_once() {
    let form = |draws: &str| {
        stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources 5 0 R",
            &format!("{SQUARE} /{draws} Do"),
        )
    };
    let resources = "<< /XObject << /A 6 0 R /B 7 0 R >> >>".to_string();
    let pdf = pdf("5 0 R", "/A Do", &[resources, form("B"), form("A")]);
    let (drawn, truncated) = draw(&pdf, false);
    assert_eq!(drawn.paths, 2);
    assert!(!truncated);
}

#[test]
fn a_form_reached_inside_itself_is_not_decoded_again() {
    // Form 5 is filtered, and the page's budget holds what it decodes to only once. It reaches
    // itself by name, through form 6, and as the group of a soft mask.
    let resources = "<< /XObject << /F 5 0 R >> >>";
    let mask = "/ExtGState << /M << /SMask << /S /Alpha /G 5 0 R >> >> >>";
    for (own, content) in [
        ("", "/F Do"),
        ("/Resources << /XObject << /F 5 0 R >> >>", "/F Do"),
        ("/Resources << /XObject << /Other 6 0 R >> >>", "/Other Do"),
        (&*format!("/Resources << {mask} >>"), "/M gs"),
    ] {
        let content = format!("{content} {SQUARE}");
        let hex: String = content.bytes().map(|byte| format!("{byte:02x}")).collect();
        let entries = format!(
            "/Type /XObject /Subtype /Form /BBox [0 0 10 10] /Group << /S /Transparency >> /Filter /ASCIIHexDecode {own}"
        );
        let other = format!("/Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources {resources}");
        let pdf = pdf(resources, "/F Do", &[stream(&entries, &hex), stream(&other, "/F Do")]);
        let (drawn, truncated) = draw_within(&pdf, false, content.len() * 3 / 2);
        assert_eq!((drawn.paths, truncated), (1, false), "{own}");
    }
}
