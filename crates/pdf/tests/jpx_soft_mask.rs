//! `/SMaskInData` of a JPEG 2000 image and the soft mask of the graphics state.
#![cfg(feature = "raster")]

use craft_pdf::{
    open_slice,
    raster::{self, Options, RenderCache},
};

/// A 1 × 1 raw codestream of `components` 8-bit components and no packet data, so every sample is
/// the midpoint, 128.
fn codestream(components: u8) -> Vec<u8> {
    let mut out = vec![0xff, 0x4f, 0xff, 0x51, 0, 38 + 3 * components, 0, 0]; // SOC, SIZ.
    // The image and tile areas: size, offset, tile size, tile offset.
    for value in [1_u32, 1, 0, 0, 1, 1, 0, 0] {
        out.extend(value.to_be_bytes());
    }
    out.extend([0, components]);
    for _ in 0..components {
        out.extend([7, 1, 1]); // Eight bits, no subsampling.
    }
    out.extend([0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 0, 4, 4, 0, 1]); // COD: no decomposition levels.
    out.extend([0xff, 0x5c, 0, 4, 0x40, 0x40]); // QCD: no quantization.
    out.extend([0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 14 + components, 0, 1, 0xff, 0x93]); // SOT, SOD.
    out.extend(std::iter::repeat_n(0, usize::from(components))); // An empty packet for each.
    out.extend([0xff, 0xd9]); // EOC.
    out
}

/// A 40 × 40 pt page over white that sets the content `gs` and draws a JPEG 2000 image of
/// `components` components, with `keys` in its dictionary, over the whole page. `/G gs` sets a soft
/// mask that shows the left half only.
fn render(gs: &str, components: u8, keys: &str) -> Vec<u8> {
    let content = format!("{gs} 40 0 0 40 0 0 cm /Im Do");
    let data = codestream(components);
    let mut pdf = format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R /Resources << /ExtGState << /G << /SMask << /S /Luminosity /G 5 0 R >> >> >> /XObject << /Im 6 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 40 40] /Group << /S /Transparency /CS /DeviceGray >> /Length 18 >> stream
1 g 0 0 20 40 re f
endstream endobj
6 0 obj << /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB {keys} /Filter /JPXDecode /Length {} >> stream
",
        content.len(),
        data.len()
    )
    .into_bytes();
    pdf.extend(data);
    pdf.extend(b"\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF");
    let doc = open_slice(&pdf, None).unwrap();
    let options = Options { background: [255; 4], ..Default::default() };
    raster::render(&doc.pages()[0], &RenderCache::new(), &Default::default(), &options).unwrap().bytes().to_vec()
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn only_a_nonzero_smask_in_data_replaces_the_soft_mask() {
    let red = |page: &[u8], x: usize| page[(20 * 40 + x) * 4];
    let masked = render("/G gs", 3, "");
    assert!(red(&masked, 10) < 255 && red(&masked, 30) == 255, "the image shows on the left only");
    assert_eq!(render("/G gs", 3, "/SMaskInData 0"), masked);
    // The opacity in the data replaces the soft mask.
    let own = render("", 4, "/SMaskInData 1");
    assert!(red(&own, 30) < 255);
    assert_eq!(render("/G gs", 4, "/SMaskInData 1"), own);
}
