//! `raster::Options::invisible_text` reaches the renderer: text in rendering mode 3 is painted
//! only when a colour is asked for.
#![cfg(feature = "raster")]

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::{
    open_slice,
    raster::{self, Options, RenderCache},
};

/// A 60 × 40 pt page with "XX" in Helvetica, rendering mode 3.
fn page_pdf() -> Vec<u8> {
    let content = "0 0 1 rg BT /F1 30 Tf 3 Tr 2 8 Td (XX) Tj ET";
    let mut out = b"%PDF-1.7\n".to_vec();
    out.extend_from_slice(b"1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n");
    out.extend_from_slice(b"2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n");
    out.extend_from_slice(
        b"3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 60 40] /Contents 4 0 R \
          /Resources << /Font << /F1 5 0 R >> >> >> endobj\n",
    );
    out.extend_from_slice(format!("4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n", content.len()).as_bytes());
    out.extend_from_slice(b"5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n");
    out.extend_from_slice(b"trailer << /Root 1 0 R >>\n%%EOF");
    out
}

/// Pixels of the page rendered over white that are strongly red.
fn red_pixels(invisible_text: Option<[u8; 3]>) -> usize {
    let pdf = page_pdf();
    let doc = open_slice(&pdf, None).unwrap();
    let options = Options { background: [255; 4], invisible_text, ..Default::default() };
    let raster = raster::render(&doc.pages()[0], &RenderCache::new(), &InterpreterSettings::default(), &options).unwrap();
    raster.bytes().as_chunks::<4>().0.iter().filter(|p| p[0] > 200 && p[1] < 80 && p[2] < 80).count()
}

#[test]
fn invisible_text_is_shown_only_in_the_requested_colour() {
    assert_eq!(red_pixels(None), 0, "hidden by default");
    assert!(red_pixels(Some([255, 0, 0])) > 0, "shown when asked");
}
