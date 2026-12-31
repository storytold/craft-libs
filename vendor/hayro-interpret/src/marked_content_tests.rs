//! Craft patch (language) tests: a marked content sequence's `/Lang` (ISO 32000-2 §14.9.2)
//! reaches the device, from an inline property list or one named in the resources' `/Properties`.
//!
//! Craft patch (XObject groups) tests: a form or image drawn with an `/OC` of its own (§8.11.3.3)
//! reaches the device.
//!
//! Craft patch (annotation layers) tests: an annotation whose `/OC` (§12.5.2) is off isn't drawn.

use crate::font::Glyph;
use crate::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, interpret_page,
};
use hayro_syntax::Pdf;
use hayro_syntax::object::{Dict, Name};
use kurbo::{Affine, BezPath, Rect};

/// A PDF with one 200 by 200 page that draws `content` with the page resources `resources`.
fn pdf(content: &str, resources: &str) -> Pdf {
    pdf_with(content, resources, "", &[])
}

/// [`pdf`] with the entries `catalog` in its catalog and the objects `extra`, numbered from 5.
fn pdf_with(content: &str, resources: &str, catalog: &str, extra: &[String]) -> Pdf {
    let mut bodies = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources {resources} >>"),
        stream("", content),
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

/// A stream object with the entries `dict` and the data `data`.
fn stream(dict: &str, data: &str) -> String {
    format!("<< {dict} /Length {} >>\nstream\n{data}\nendstream", data.len())
}

/// A device that records the marked content and XObject calls and what is drawn, in order.
#[derive(Default)]
struct Marks(Vec<String>);

impl<'a> Device<'a> for Marks {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}

    fn set_blend_mode(&mut self, _: BlendMode) {}

    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {
        self.0.push("path".into());
    }

    fn push_clip_path(&mut self, _: &ClipPath) {
        self.0.push("clip".into());
    }

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {
        self.0.push("group".into());
    }

    fn draw_glyph(&mut self, _: &Glyph<'a>, _: Affine, _: Affine, _: &Paint<'a>, _: &GlyphDrawMode) {}

    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {
        self.0.push("image".into());
    }

    fn pop_clip_path(&mut self) {
        self.0.push("unclip".into());
    }

    fn pop_transparency_group(&mut self) {
        self.0.push("ungroup".into());
    }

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

    fn begin_xobject_optional_content(&mut self, xobject: &Dict<'_>) {
        let kind = xobject.get::<Name<'_>>(b"Subtype").map(|n| String::from_utf8_lossy(&n).into_owned());
        self.0.push(format!("begin {}", kind.unwrap_or_default()));
    }

    fn end_xobject_optional_content(&mut self) {
        self.0.push("end xobject".into());
    }
}

/// The calls the page of `pdf` makes.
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

const SQUARE: &str = "10 10 20 20 re f";

/// The calls of a page that draws `content` with a form `/F` (entries `form`) round `inner` and an
/// image `/I` (entries `image`). Object 5 is a group that is on, 6 one that is off and 7 a
/// membership dictionary of the first.
fn xobject_marks(content: &str, form: &str, inner: &str, image: &str) -> Vec<String> {
    let extra = [
        "<< /Type /OCG /Name (On) >>".to_string(),
        "<< /Type /OCG /Name (Off) >>".to_string(),
        "<< /Type /OCMD /OCGs [5 0 R] >>".to_string(),
        stream(&format!("/Type /XObject /Subtype /Form /BBox [0 0 100 100] {form}"), inner),
        stream(&format!("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 {image}"), "g"),
    ];
    let catalog = "/OCProperties << /OCGs [5 0 R 6 0 R] /D << /OFF [6 0 R] >> >>";
    marks(&pdf_with(content, "<< /XObject << /F 8 0 R /I 9 0 R >> >>", catalog, &extra))
}

#[test]
fn an_annotation_on_a_layer_that_is_off_is_not_drawn() {
    let drawn = |subtype: &str, oc: &str| {
        let extra = [
            "<< /Type /OCG /Name (On) >>".to_string(),
            "<< /Type /OCG /Name (Off) >>".to_string(),
            "<< /Type /OCMD /OCGs [6 0 R] /P /AnyOff >>".to_string(),
            "<< /Type /OCMD /OCGs [5 0 R 6 0 R] /P /AllOn >>".to_string(),
            stream("/Type /XObject /Subtype /Form /BBox [0 0 100 100]", SQUARE),
            format!("<< /Type /Annot /Subtype /{subtype} /Rect [0 0 100 100] {oc} /AP << /N 9 0 R >> >>"),
            // One after it, in no layer: what hid the first must end with it.
            "<< /Type /Annot /Subtype /Stamp /Rect [0 0 100 100] /AP << /N 9 0 R >> >>".to_string(),
        ];
        let catalog = "/OCProperties << /OCGs [5 0 R 6 0 R] /D << /OFF [6 0 R] >> >>";
        let calls = marks(&pdf_with("", "<< >> /Annots [10 0 R 11 0 R]", catalog, &extra));
        calls.iter().filter(|c| *c == "path").count()
    };
    for subtype in ["Square", "Stamp"] {
        for oc in ["", "/OC 5 0 R", "/OC 7 0 R", "/OC << /Type /OCMD /OCGs [5 0 R] >>"] {
            assert_eq!(drawn(subtype, oc), 2, "{subtype} {oc}");
        }
        for oc in ["/OC 6 0 R", "/OC 8 0 R", "/OC << /Type /OCMD /OCGs [6 0 R] >>"] {
            assert_eq!(drawn(subtype, oc), 1, "{subtype} {oc}");
        }
    }
}

#[test]
fn an_xobject_with_a_group_of_its_own_reaches_the_device() {
    let image = ["begin Image", "group", "image", "ungroup", "end xobject"];
    // A group and a membership dictionary, by reference and in place.
    for oc in ["/OC 5 0 R", "/OC 7 0 R", "/OC << /Type /OCMD /OCGs [5 0 R] >>"] {
        assert_eq!(xobject_marks("/F Do", oc, SQUARE, ""), ["begin Form", "clip", "path", "unclip", "end xobject"], "{oc}");
        assert_eq!(xobject_marks("/I Do", "", SQUARE, oc), image, "{oc}");
    }
    // An inline image with the entry is drawn or hidden by it too. Its dictionary has no subtype.
    let inline = "BI /W 1 /H 1 /CS /G /BPC 8 /OC << /Type /OCMD >> ID g EI";
    assert_eq!(xobject_marks(inline, "", SQUARE, ""), ["begin ", "group", "image", "ungroup", "end xobject"]);
    // One without a group of its own isn't told.
    assert_eq!(xobject_marks("/F Do /I Do", "", SQUARE, ""), ["clip", "path", "unclip", "group", "image", "ungroup"]);
    // Nor is one that is hidden, by its own group or by the content round it.
    assert_eq!(xobject_marks("/F Do /I Do", "/OC 6 0 R", SQUARE, "/OC 6 0 R"), [""; 0]);
    // The calls nest.
    let nested = xobject_marks("/F Do", "/OC 5 0 R /Resources << /XObject << /I 9 0 R >> >>", "/I Do", "/OC 5 0 R");
    let expected = ["begin Form", "clip", "begin Image", "group", "image", "ungroup", "end xobject", "unclip", "end xobject"];
    assert_eq!(nested, expected);
}

#[test]
fn a_form_ends_after_its_clip_and_group() {
    let isolated = xobject_marks("/F Do", "/OC 5 0 R /Group << /S /Transparency /I true >>", SQUARE, "");
    assert_eq!(isolated, ["begin Form", "group", "clip", "path", "unclip", "ungroup", "end xobject"]);
    // A clip the form's content sets, and a knockout group.
    let clipped = xobject_marks("/F Do", "/OC 5 0 R", &format!("0 0 50 50 re W n {SQUARE}"), "");
    assert_eq!(clipped, ["begin Form", "clip", "clip", "path", "unclip", "unclip", "end xobject"]);
    let knockout = xobject_marks("/F Do", "/OC 5 0 R /Group << /S /Transparency /K true >>", SQUARE, "");
    assert_eq!(knockout, ["begin Form", "group", "clip", "path", "unclip", "ungroup", "end xobject"]);
}

/// Hidden content that a knockout group leaves open ends with the group, also on a device that can't
/// start a group from what is under it.
#[test]
fn hidden_content_ends_with_its_knockout_group() {
    let group = "/Group << /S /Transparency /K true >> /Resources << /Properties << /H 6 0 R >> >>";
    let marks = xobject_marks(&format!("/F Do {SQUARE}"), group, &format!("/OC /H BDC {SQUARE}"), "");
    assert_eq!(marks.iter().filter(|mark| *mark == "path").count(), 1, "{marks:?}");
    assert_eq!(marks.last().map(String::as_str), Some("path"), "{marks:?}");
}

/// A path that a form's content leaves without painting it ends with the form.
#[test]
fn an_unpainted_path_ends_with_its_form() {
    let open = "0 0 50 50 re";
    assert_eq!(xobject_marks("/F Do S", "", open, ""), ["clip", "unclip"]);
    let knockout = "/Group << /S /Transparency /K true >>";
    assert_eq!(xobject_marks("/F Do S", knockout, open, ""), ["group", "clip", "unclip", "ungroup"]);
}

/// A `W` waits for the operator that ends its path. One that waits when a form's content ends is not
/// the caller's, and one that waits when the form begins is not the form's.
#[test]
fn a_pending_clip_stays_in_its_content() {
    let twice = format!("{SQUARE} {SQUARE}");
    for clip in ["W", "W*"] {
        let open = format!("0 0 50 50 re {clip}");
        for (form, expected) in [
            ("", ["clip", "unclip", "path", "path"].as_slice()),
            ("/Group << /S /Transparency /K true >>", &["group", "clip", "unclip", "ungroup", "path", "path"]),
        ] {
            assert_eq!(xobject_marks(&format!("/F Do {twice}"), form, &open, ""), expected, "{clip} {form}");
        }
        assert_eq!(xobject_marks(&format!("{open} /F Do"), "", &twice, ""), ["clip", "path", "path", "unclip"], "{clip}");
    }
}

/// A form's content can't leave marked content open for its caller, nor end the caller's (ISO 32000-2
/// §14.6.1).
#[test]
fn marked_content_stays_in_its_content() {
    let form = "/Resources << /Properties << /H 6 0 R >> >>";
    let open = xobject_marks(&format!("/F Do {SQUARE}"), form, &format!("/OC /H BDC {SQUARE} /P BMC"), "");
    assert_eq!(open, ["clip", "begin OC", "begin P", "end", "end", "unclip", "path"]);
    let closed = xobject_marks("/Span BMC /F Do EMC EMC", form, &format!("/P BMC EMC EMC {SQUARE}"), "");
    assert_eq!(closed, ["begin Span", "clip", "begin P", "end", "path", "unclip", "end"]);
    // The group of the form itself is not the content's either.
    let hidden = xobject_marks(&format!("/F Do {SQUARE}"), "/OC 5 0 R", "EMC", "");
    assert_eq!(hidden, ["begin Form", "clip", "unclip", "end xobject", "path"]);
}
