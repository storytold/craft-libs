//! PdfCraft patch tests: the fallback query for a Type 0 font the PDF does not embed says whether
//! its descendant is a TrueType (`CIDFontType2`) CIDFont. In the Identity collection used here,
//! the CIDs of such a font are glyph ids of the font it names, and those of a CFF one are not.

use crate::font::cid::Type0Font;
use crate::font::{FallbackFontQuery, FontQuery};
use crate::{CMapResolverFn, FontResolverFn};
use hayro_syntax::Pdf;
use hayro_syntax::object::{Dict, ObjectIdentifier};
use std::sync::{Arc, Mutex};

/// The fallback query the resolver is asked for a non-embedded Identity-H Type 0 `SimSun`
/// (not one of the standard fonts) whose descendant CIDFont is `subtype`.
fn fallback_query(subtype: &str) -> FallbackFontQuery {
    let pdf = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >> endobj\n\
         5 0 obj << /Type /Font /Subtype /Type0 /BaseFont /SimSun /Encoding /Identity-H /DescendantFonts [6 0 R] >> endobj\n\
         6 0 obj << /Type /Font /Subtype /{subtype} /BaseFont /SimSun /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 7 0 R >> endobj\n\
         7 0 obj << /Type /FontDescriptor /FontName /SimSun /Flags 6 >> endobj\n\
         trailer << /Root 1 0 R >>\n%%EOF\n"
    );
    let pdf = Pdf::new(pdf.into_bytes()).expect("synthetic pdf");
    let dict = pdf
        .xref()
        .get::<Dict<'_>>(ObjectIdentifier::new(5, 0))
        .expect("font dictionary");
    let seen = Arc::new(Mutex::new(None));
    let record = Arc::clone(&seen);
    let resolver: FontResolverFn = Arc::new(move |query| {
        if let FontQuery::Fallback(query) = query {
            *record.lock().unwrap() = Some(query.clone());
        }
        None
    });
    let cmaps: CMapResolverFn = Arc::new(|_| None);
    let _ = Type0Font::new(&dict, &resolver, &cmaps);
    seen.lock()
        .unwrap()
        .take()
        .expect("the resolver was asked a fallback query")
}

#[test]
fn a_fallback_query_says_whether_the_cid_font_is_truetype() {
    assert!(fallback_query("CIDFontType2").is_cid_font_type2);
    assert!(!fallback_query("CIDFontType0").is_cid_font_type2);
}
