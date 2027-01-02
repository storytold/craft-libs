//! Opt-in contracts with externally supplied, licensed fonts; see the crate README.
#![cfg(feature = "write")]
#![allow(clippy::unwrap_used, clippy::panic)]

use backend::geom::{Point, Transform};
use backend::num::NormalizedF32;
use backend::page::PageSettings;
use backend::text::{GlyphId, KrillaGlyph};
use craft_pdf::write::{self, Metadata, Writer, backend};
use hayro_cmap::BfString;
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt,
    font::Glyph,
};
use hayro_syntax::{
    Pdf,
    content::ops::TypedInstruction,
    object::{Object, String as PdfString},
};
use kurbo::{Affine, BezPath, Rect};

#[cfg(craft_pdf_unicode_fixtures)]
const INTER: &[u8] = include_bytes!(concat!(env!("CRAFT_PDF_TEST_FONT_DIR"), "/Inter-Regular.ttf"));
#[cfg(craft_pdf_unicode_fixtures)]
const ARABIC: &[u8] = include_bytes!(concat!(env!("CRAFT_PDF_TEST_FONT_DIR"), "/NotoSansArabic.ttf"));
#[cfg(craft_pdf_unicode_fixtures)]
const THAI: &[u8] = include_bytes!(concat!(env!("CRAFT_PDF_TEST_FONT_DIR"), "/NotoSansThai[wdth,wght].ttf"));

#[derive(Default)]
struct TextDevice {
    text: String,
    visible_glyphs: usize,
    outlines: Vec<BezPath>,
}

impl Device<'_> for TextDevice {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
    fn draw_glyph(&mut self, glyph: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
        let Glyph::Outline(outline) = glyph else { panic!("expected an embedded outline font") };
        assert_ne!(outline.glyph_id().to_u32(), 0, "reopened page must not draw .notdef");
        assert!(outline.font_data().is_some(), "expected an embedded font");
        let text = match glyph.as_unicode().unwrap() {
            BfString::Char(c) => c.to_string(),
            BfString::String(s) => s,
        };
        if !text.chars().all(char::is_whitespace) {
            assert!(!outline.outline().elements().is_empty(), "non-space text must have a visible outline");
            self.visible_glyphs += 1;
            self.outlines.push(outline.outline());
        }
        self.text.push_str(&text);
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn mapped_document(font_bytes: &[u8], text: &str, variations: Option<&[([u8; 4], f32)]>) -> Vec<u8> {
    let mut face = ttf_parser::Face::parse(font_bytes, 0).unwrap();
    if let Some(coords) = variations {
        for (tag, value) in coords {
            face.set_variation(ttf_parser::Tag::from_bytes(tag), *value).unwrap();
        }
    }
    // Deliberately test explicit scalar-to-glyph mappings, not shaping or bidi layout.
    // Applications own those operations and supply the final glyph run to the writer.
    let glyphs: Vec<_> = text
        .char_indices()
        .map(|(start, c)| {
            let id = face.glyph_index(c).unwrap();
            assert_ne!(id.0, 0, "fixture font must cover {c}");
            let advance = f32::from(face.glyph_hor_advance(id).unwrap()) / f32::from(face.units_per_em());
            KrillaGlyph::new(GlyphId::new(u32::from(id.0)), advance, 0.0, 0.0, 0.0, start..start + c.len_utf8(), None)
        })
        .collect();
    let font = write::font(font_bytes, 0, variations).unwrap();
    let settings = backend::SerializeSettings { compress_content_streams: false, ..Default::default() };
    // Do not put the source string in metadata: only real page text may satisfy the assertion.
    let mut writer = Writer::new(settings, Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(600.0, 100.0).unwrap());
    let mut surface = page.surface();
    surface.draw_glyphs(Point::from_xy(20.0, 50.0), &glyphs, font, text, 18.0, false);
    surface.finish();
    page.finish();
    writer.finish().unwrap()
}

#[cfg_attr(not(craft_pdf_unicode_fixtures), ignore = "requires hash-verified external fonts and craft_pdf_unicode_fixtures cfg")]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn embedded_unicode_mappings_survive_serialization_and_reopen_as_page_text() {
    let [inter, arabic, thai] = fixture_fonts();
    for (font, text) in [(inter, "Café Ελληνικά Русский Tiếng Việt"), (arabic, "اللغة العربية"), (thai, "ภาษาไทย")]
    {
        let bytes = mapped_document(font, text, None);
        assert!(String::from_utf8_lossy(&bytes).contains("/ToUnicode"));
        let device = reopened_text(&bytes);
        assert_eq!(device.text, text, "saved page text must preserve every requested character");
        assert_eq!(device.visible_glyphs, text.chars().filter(|c| !c.is_whitespace()).count());
    }
}

#[test]
fn actual_text_keeps_the_space_between_forward_multi_glyph_clusters() {
    // Reuse the original synthetic fonts-build fixture. Assign cluster ranges explicitly so the
    // regression needs neither system fonts nor a shaping engine.
    let font_bytes = include_bytes!("../../fonts-build/tests/fixture/subset/Tiny-glyf.ttf");
    let face = ttf_parser::Face::parse(font_bytes, 0).unwrap();
    let text = "é ñ x";
    let glyphs = [('A', 0..2, 0.5), ('、', 0..2, 0.0), (' ', 2..3, 0.25), ('あ', 3..5, 0.5), ('一', 3..5, 0.0), (' ', 5..6, 0.25), ('！', 6..7, 0.5)]
        .map(|(character, range, advance)| {
            let id = face.glyph_index(character).unwrap();
            KrillaGlyph::new(GlyphId::new(u32::from(id.0)), advance, 0.0, 0.0, 0.0, range, None)
        });
    let font = write::font(font_bytes, 0, None).unwrap();
    let mut writer = Writer::new(backend::SerializeSettings::default(), Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(200.0, 100.0).unwrap());
    let mut surface = page.surface();
    surface.draw_glyphs(Point::from_xy(20.0, 50.0), &glyphs, font, text, 18.0, false);
    surface.finish();
    page.finish();

    let output = Pdf::new(std::sync::Arc::new(writer.finish().unwrap())).unwrap();
    let mut operations = output.pages()[0].typed_operations();
    let mut replacements = Vec::new();
    while let Some(operation) = operations.next() {
        if let TypedInstruction::BeginMarkedContentWithProperties(bdc) = operation
            && let Object::Dict(properties) = bdc.1
            && let Some(text) = properties.get::<PdfString<'_>>(b"ActualText")
        {
            replacements.push(text.as_bytes().to_vec());
        }
    }
    // The space between marked clusters belongs to the first replacement. Keep the second
    // space, before ordinary text, on its regular Unicode mapping.
    assert_eq!(replacements, [b"\xfe\xff\x00\xe9\x00\x20".as_slice(), b"\xfe\xff\x00\xf1"]);
}

/// The replacement texts of the first page of `pdf`, each with the operators inside it that show text.
fn replacements(pdf: Vec<u8>) -> Vec<(Vec<u8>, usize)> {
    let output = Pdf::new(std::sync::Arc::new(pdf)).unwrap();
    let mut operations = output.pages()[0].typed_operations();
    let (mut found, mut open) = (Vec::new(), Vec::new());
    while let Some(operation) = operations.next() {
        match operation {
            TypedInstruction::BeginMarkedContentWithProperties(bdc) => {
                // The properties of a layer are named, not in the content stream.
                let at = if let Object::Dict(properties) = bdc.1 {
                    found.push((properties.get::<PdfString<'_>>(b"ActualText").unwrap().as_bytes().to_vec(), 0));
                    Some(found.len() - 1)
                } else {
                    None
                };
                open.push(at);
            }
            TypedInstruction::BeginMarkedContent(_) => panic!("glyphs in a replacement text are not reversed"),
            TypedInstruction::EndMarkedContent(_) => {
                open.pop().expect("an end without a start");
            }
            TypedInstruction::ShowText(_) | TypedInstruction::ShowTexts(_) => {
                if let Some(at) = open.iter().flatten().next_back() {
                    let replacement: &mut (Vec<u8>, usize) = &mut found[*at];
                    replacement.1 += 1;
                }
            }
            _ => {}
        }
    }
    assert!(open.is_empty(), "every mark ends");
    found
}

#[test]
fn a_cluster_drawn_in_turned_parts_has_one_replacement_text() {
    let font_bytes = include_bytes!("../../fonts-build/tests/fixture/subset/Tiny-glyf.ttf");
    let face = ttf_parser::Face::parse(font_bytes, 0).unwrap();
    let text = "é!、";
    let glyph = |character: char, range: std::ops::Range<usize>| {
        KrillaGlyph::new(GlyphId::new(u32::from(face.glyph_index(character).unwrap().0)), 0.5, 0.0, 0.0, 0.0, range, None)
    };
    let font = write::font(font_bytes, 0, None).unwrap();
    let settings = backend::SerializeSettings { compress_content_streams: false, ..Default::default() };
    let mut writer = Writer::new(settings, Metadata::default());
    let layer = writer.document_mut().add_optional_content_group("Layer", true);
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(200.0, 100.0).unwrap());
    let mut surface = page.surface();
    let at = Point::from_xy(20.0, 50.0);

    surface.start_replacement_text("é").unwrap();
    assert!(surface.start_replacement_text("é").is_err(), "one replacement text can't be inside another");
    assert!(surface.end_optional_content().is_err(), "the open mark is no optional content");
    surface.draw_glyphs(at, &[glyph('A', 0..2)], font.clone(), text, 18.0, false);
    surface.push_transform(&Transform::from_rotate(10.0));
    // Two glyphs of one cluster get a replacement text of their own outside another.
    surface.draw_glyphs(at, &[glyph('、', 0..0), glyph('一', 0..0)], font.clone(), text, 18.0, false);
    surface.pop();
    surface.push_opacity(NormalizedF32::new(0.5).unwrap());
    assert!(surface.start_replacement_text("é").is_err(), "the group is inside the replacement text");
    surface.draw_glyphs(at, &[glyph('あ', 0..0), glyph('一', 0..0)], font.clone(), text, 18.0, false);
    surface.pop();
    surface.start_optional_content(layer).unwrap();
    assert!(surface.end_replacement_text().is_err(), "the layer started inside it is still open");
    surface.end_optional_content().unwrap();
    surface.end_replacement_text().unwrap();
    assert!(surface.end_replacement_text().is_err(), "no replacement text is open");
    // The part drawn with an empty range set no mapping, so its glyph still gets its own here.
    surface.draw_glyphs(at, &[glyph('！', 2..3), glyph('、', 3..6)], font, text, 18.0, false);
    surface.finish();
    page.finish();

    let bytes = writer.finish().unwrap();
    let marks = |name: &[u8]| bytes.windows(name.len()).filter(|w| *w == name).count();
    assert_eq!((marks(b"/ActualText"), marks(b"/ReversedChars")), (1, 0), "the group writes none of its own");
    let found = replacements(bytes);
    let [(replacement, shown)] = found.as_slice() else { panic!("one replacement text: {found:?}") };
    assert_eq!(replacement, b"\xfe\xff\x00\xe9");
    assert_eq!(*shown, 2, "both parts are inside it and the next characters are not");
}

#[test]
fn a_replacement_text_left_open_is_an_error() {
    let mut writer = Writer::new(backend::SerializeSettings::default(), Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(200.0, 100.0).unwrap());
    let mut surface = page.surface();
    surface.start_replacement_text("é").unwrap();
    surface.finish();
    page.finish();
    assert!(writer.finish().is_err());
}

fn reopened_text(bytes: &[u8]) -> TextDevice {
    let pdf = hayro_syntax::Pdf::new(std::sync::Arc::new(bytes.to_vec())).unwrap();
    let page = &pdf.pages()[0];
    let cache = InterpreterCache::new();
    let mut context =
        Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, 600.0, 100.0), &cache, page.xref(), InterpreterSettings::default());
    let mut device = TextDevice::default();
    hayro_interpret::interpret_page(page, &mut context, &mut device);
    device
}

#[test]
fn actual_text_keeps_a_combining_cluster_with_its_next_letter() {
    use hayro_syntax::{
        Pdf,
        content::ops::TypedInstruction,
        object::{Object, String as PdfString},
    };

    // Derived from fonts-build's synthetic Tiny-glyf font. Its existing synthetic glyphs
    // for A, 、 and ！ represent a, U+0303 and o. The mark has zero advance and GDEF class 3.
    // `fixtures/README.md` records the derivation and `fixtures/make-tiny-combining.py` rebuilds it.
    let font_bytes = include_bytes!("fixtures/Tiny-combining.ttf");
    let face = ttf_parser::Face::parse(font_bytes, 0).unwrap();
    let text = "ão ã o";
    let glyphs = [
        ('a', 0..2, 0.8),
        ('\u{0303}', 0..2, 0.2),
        ('o', 2..3, 1.0),
        (' ', 3..4, 1.0),
        ('a', 4..6, 0.8),
        ('\u{0303}', 4..6, 0.2),
        (' ', 6..7, 1.0),
        ('o', 7..8, 1.0),
    ]
    .map(|(character, range, advance)| {
        let id = face.glyph_index(character).unwrap();
        KrillaGlyph::new(GlyphId::new(u32::from(id.0)), advance, 0.0, 0.0, 0.0, range, None)
    });
    assert_eq!(face.glyph_hor_advance(face.glyph_index('\u{0303}').unwrap()), Some(0));
    let font = write::font(font_bytes, 0, None).unwrap();
    let mut writer = Writer::new(backend::SerializeSettings::default(), Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(200.0, 100.0).unwrap());
    let mut surface = page.surface();
    surface.draw_glyphs(Point::from_xy(20.0, 50.0), &glyphs, font, text, 18.0, false);
    surface.finish();
    page.finish();

    let output = Pdf::new(std::sync::Arc::new(writer.finish().unwrap())).unwrap();
    let mut operations = output.pages()[0].typed_operations();
    let mut replacements = Vec::new();
    let mut inside_replacement = false;
    let mut origins = Vec::new();
    while let Some(operation) = operations.next() {
        match operation {
            TypedInstruction::BeginMarkedContentWithProperties(bdc) => {
                if let Object::Dict(properties) = bdc.1
                    && let Some(text) = properties.get::<PdfString<'_>>(b"ActualText")
                {
                    replacements.push(text.as_bytes().to_vec());
                    inside_replacement = true;
                }
            }
            TypedInstruction::SetTextMatrix(matrix) if inside_replacement && replacements.len() == 1 => {
                origins.push(matrix.4.as_f32());
            }
            TypedInstruction::EndMarkedContent(_) => inside_replacement = false,
            _ => {}
        }
    }
    // The space between the two marked clusters belongs to the first replacement, so PDFium keeps it
    // between the spans. The space before the single letter `o` stays outside, as ordinary text.
    assert_eq!(replacements, [b"\xfe\xff\x00\xe3\x00o\x00\x20".as_slice(), b"\xfe\xff\x00\xe3"]);
    assert_eq!(origins.len(), 3, "the following letter and the space after it keep their own drawing operations");
    assert!((origins[0] - 20.0).abs() < 0.01);
    assert!((origins[1] - 38.0).abs() < 0.01, "the original glyph advance positions the letter");
    assert!((origins[2] - 56.0).abs() < 0.01, "the letter's advance positions the space");
}

/// The replacement texts of the page, each with the x origins of the drawing operations inside it.
fn replacement_origins(text: &str, glyphs: &[(char, std::ops::Range<usize>, f32)]) -> Vec<(Vec<u8>, Vec<f32>)> {
    use hayro_syntax::{
        Pdf,
        content::ops::TypedInstruction,
        object::{Object, String as PdfString},
    };

    let font_bytes = include_bytes!("fixtures/Tiny-combining.ttf");
    let face = ttf_parser::Face::parse(font_bytes, 0).unwrap();
    let glyphs = glyphs.iter().map(|(character, range, advance)| {
        let id = face.glyph_index(*character).unwrap();
        KrillaGlyph::new(GlyphId::new(u32::from(id.0)), *advance, 0.0, 0.0, 0.0, range.clone(), None)
    });
    let glyphs: Vec<_> = glyphs.collect();
    let font = write::font(font_bytes, 0, None).unwrap();
    let mut writer = Writer::new(backend::SerializeSettings::default(), Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(200.0, 100.0).unwrap());
    let mut surface = page.surface();
    surface.draw_glyphs(Point::from_xy(20.0, 50.0), &glyphs, font, text, 18.0, false);
    surface.finish();
    page.finish();

    let output = Pdf::new(std::sync::Arc::new(writer.finish().unwrap())).unwrap();
    let mut operations = output.pages()[0].typed_operations();
    let mut replacements: Vec<(Vec<u8>, Vec<f32>)> = Vec::new();
    let mut inside_replacement = false;
    while let Some(operation) = operations.next() {
        match operation {
            TypedInstruction::BeginMarkedContentWithProperties(bdc) => {
                if let Object::Dict(properties) = bdc.1
                    && let Some(text) = properties.get::<PdfString<'_>>(b"ActualText")
                {
                    replacements.push((text.as_bytes().to_vec(), Vec::new()));
                    inside_replacement = true;
                }
            }
            TypedInstruction::SetTextMatrix(matrix) if inside_replacement => {
                if let Some((_, origins)) = replacements.last_mut() {
                    origins.push(matrix.4.as_f32());
                }
            }
            TypedInstruction::EndMarkedContent(_) => inside_replacement = false,
            _ => {}
        }
    }
    replacements
}

#[test]
fn actual_text_covers_a_whole_word_with_a_combining_cluster() {
    // "oáoa" has a combining cluster between its letters, and "áo" starts with one. Each word is one
    // replacement. Its letters, the cluster and the space after it keep their own drawing operations.
    let actual_text = |text: &str| {
        let mut bytes = b"\xfe\xff".to_vec();
        bytes.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        bytes
    };
    let glyphs = [
        ('o', 0..1, 1.0),
        ('a', 1..3, 0.8),
        ('\u{0303}', 1..3, 0.2),
        ('o', 3..4, 1.0),
        ('a', 4..5, 0.8),
        (' ', 5..6, 1.0),
        ('a', 6..8, 0.8),
        ('\u{0303}', 6..8, 0.2),
        ('o', 8..9, 1.0),
    ];
    let found = replacement_origins("oáoa áo", &glyphs);
    // Origins: the word's prefix, cluster, following letter and remainder, then the space. The space
    // is inside the first replacement because the next word starts with a cluster.
    assert_eq!(found.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>(), [actual_text("oáoa "), actual_text("áo")]);
    let [(_, first), (_, second)] = found.as_slice() else { panic!("two replacements: {found:?}") };
    for (origins, expected) in [(first, [20.0, 38.0, 56.0, 74.0, 88.4].as_slice()), (second, [106.4, 124.4].as_slice())] {
        assert_eq!(origins.len(), expected.len(), "one drawing operation per run: {origins:?}");
        for (origin, expected) in origins.iter().zip(expected) {
            assert!((origin - expected).abs() < 0.01, "{origins:?}");
        }
    }

    // A word that starts after a space: the space is unspanned, and the word is still spanned whole.
    let mut leading = vec![(' ', 0..1, 1.0)];
    leading.extend(glyphs.iter().map(|(c, r, a)| (*c, r.start + 1..r.end + 1, *a)));
    let found = replacement_origins(" oáoa áo", &leading);
    assert_eq!(found.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>(), [actual_text("oáoa "), actual_text("áo")]);
    assert!(found[0].1.first().is_some_and(|origin| (origin - 38.0).abs() < 0.01), "the space before the word keeps its place: {found:?}");
}

fn fixture_fonts() -> [&'static [u8]; 3] {
    #[cfg(craft_pdf_unicode_fixtures)]
    {
        [INTER, ARABIC, THAI]
    }
    #[cfg(not(craft_pdf_unicode_fixtures))]
    {
        panic!("enable craft_pdf_unicode_fixtures and supply CRAFT_PDF_TEST_FONT_DIR to run this contract")
    }
}
