//! Arial Unicode MS holds the characters of Chinese, Japanese and Korean, which Arial does not. A
//! PDF that names it in an Adobe CJK collection without embedding it asks for a font of that
//! collection, not for the Latin stand-in its name shares with Arial (PdfCraft #11907).

use craft_pdf::interpret::font::{FontQuery, StandardFont};
use craft_pdf::interpret::hayro_cmap::CidFamily;
use craft_pdf::interpret::{Context, InterpreterCache, InterpreterSettings, TransformExt};
use kurbo::Rect;
use std::sync::{Arc, Mutex};

/// A page showing 한 (U+D55C) in the CID font `name` of the collection Adobe-`ordering`, which the
/// PDF doesn't embed.
fn pdf(name: &str, encoding: &str, ordering: &str) -> Vec<u8> {
    pdf_with(name, encoding, ordering, "")
}

/// [`pdf`] with `style` in the font descriptor.
fn pdf_with(name: &str, encoding: &str, ordering: &str, style: &str) -> Vec<u8> {
    let content = "BT /F1 40 Tf 20 60 Td <D55C> Tj ET";
    format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /{encoding} /DescendantFonts [6 0 R] >> endobj
6 0 obj << /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} /CIDSystemInfo << /Registry (Adobe) /Ordering ({ordering}) /Supplement 1 >>
  /FontDescriptor 7 0 R /DW 1000 >> endobj
7 0 obj << /Type /FontDescriptor /FontName /{name} /Flags 32 {style} >> endobj
trailer << /Root 1 0 R >>
%%EOF",
        content.len()
    )
    .into_bytes()
}

/// The font the page of `pdf` asks for: its collection, or `None` when it asks for one of the 14
/// standard fonts, and the standard font that stands in when the app has no other.
fn asked_for(pdf: &[u8]) -> (Option<CidFamily>, StandardFont) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let defaults = InterpreterSettings::default();
    let settings = InterpreterSettings {
        font_resolver: Arc::new({
            let (asked, resolver) = (asked.clone(), defaults.font_resolver.clone());
            move |query| {
                asked.lock().unwrap().push(match query {
                    FontQuery::Standard(font) => (None, *font),
                    FontQuery::Fallback(query) => (query.character_collection.as_ref().map(|c| c.family.clone()), query.pick_standard_font()),
                });
                resolver(query)
            }
        }),
        ..defaults
    };
    let pdf = craft_pdf::open_slice(pdf, None).unwrap();
    let page = &pdf.pages()[0];
    let cache = InterpreterCache::new();
    let mut context = Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, 100.0, 100.0), &cache, page.xref(), settings);
    craft_pdf::interpret_page(page, &mut context, &mut super::vertical_forms::Glyphs::default()).unwrap();
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1, "the page has one font");
    asked[0].clone()
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_unembedded_arial_unicode_asks_for_a_font_of_its_cjk_collection() {
    for name in ["ArialUnicodeMS", "ABCDEF+ArialUnicodeMS", "ArialUnicodeMS-Bold", "Arial#20Unicode#20MS,Bold"] {
        assert_eq!(asked_for(&pdf(name, "UniKS-UTF16-H", "Korea1")).0, Some(CidFamily::AdobeKorea1), "{name}");
    }
    assert_eq!(asked_for(&pdf("ArialMT", "UniKS-UTF16-H", "Korea1")).0, None, "Arial keeps its Latin stand-in");
    assert_eq!(asked_for(&pdf("ArialUnicodeMS", "Identity-H", "Identity")).0, None, "no collection to ask for");
}

/// An app without a font for the collection draws the Latin letters in the same standard font as
/// for Arial, whether the style is in the name, in any letter case, or only in the descriptor.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_unembedded_arial_unicode_keeps_the_style_of_its_stand_in() {
    for (suffix, style) in [("", ""), ("-Bold", ""), ("-bold", ""), ("", "/FontWeight 700"), ("-italic", ""), ("", "/ItalicAngle -12")] {
        let stand_in = |name: &str| format!("{:?}", asked_for(&pdf_with(&format!("{name}{suffix}"), "UniKS-UTF16-H", "Korea1", style)).1);
        assert_eq!(stand_in("ArialUnicodeMS"), stand_in("ArialMT"), "{suffix} {style}");
    }
}
