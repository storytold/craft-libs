//! #2938: `Limits::max_alloc` budgets the decoded pixel buffer, so the PNM decoder must not build a
//! wider scratch copy (it used to collect one `u32` per sample, four times an 8-bit image) next to it.

use crate::common::peak_memory;

#[test]
fn pnm_decode_peak_memory_stays_near_the_output_size() {
    peak_memory::isolated("pnm_peak_memory::pnm_decode_peak_memory_stays_near_the_output_size", measure_peak_memory);
}

fn measure_peak_memory() {
    use craft_image_codecs::*;

    const SIDE: u32 = 4096; // 16 MiB of 8-bit gray output
    let out_bytes = (SIDE * SIDE) as u64;
    let mut file = format!("P5\n{SIDE} {SIDE}\n255\n").into_bytes();
    file.extend((0..out_bytes).map(|i| (i % 251) as u8));
    let Some((img, grown)) = peak_memory::growth(|| decode(&file).unwrap()) else { return };
    assert_eq!(img.data().len() as u64, out_bytes);
    assert_eq!(img.data()[300], (300 % 251) as u8);
    // The output buffer plus slack; a `u32`-per-sample scratch copy alone would be 4× it.
    assert!(grown < 2 * out_bytes, "decoding a {out_bytes} byte image raised peak RSS by {grown} bytes");
}
