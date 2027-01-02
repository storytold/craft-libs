//! HDR JPEG XL files as ordinary sRGB pixels.

use craft_raster_codecs::common::{DecodeLimits, decode_rgba};

/// Four 16-bit pixels in BT.2100 PQ, made with `cjxl` 0.7: black, 18 % grey, diffuse white and twice its light.
const PQ: &[u8] = &[
    255, 10, 0, 0, 6, 8, 248, 1, 200, 163, 71, 28, 14, 0, 0, 0, 0, 1, 8, 2, 1, 0, 72, 0, 75, 24, 139, 21, 66, 130, 6, 238, 193, 7, 192, 193, 164,
    115, 183, 2, 45, 0,
];
/// The same first three in BT.2100 HLG, then a highlight of signal 0.9.
const HLG: &[u8] = &[
    255, 10, 0, 0, 6, 8, 248, 1, 200, 51, 16, 232, 49, 0, 0, 0, 0, 4, 8, 2, 1, 0, 72, 0, 75, 24, 139, 21, 66, 130, 4, 15, 30, 0, 83, 125, 87, 5, 229,
    204, 0, 0,
];

#[test]
fn a_pq_or_hlg_jpeg_xl_file_decodes_to_srgb() {
    for (name, file) in [("PQ", PQ), ("HLG", HLG)] {
        let pixels = decode_rgba(file, DecodeLimits::default()).expect(name);
        let greys: Vec<u8> = pixels.pixels().map(|pixel| pixel.0[1]).collect();
        // sRGB writes 18 % grey as 118. White makes room for the highlight.
        assert!(greys[0] == 0 && greys[1].abs_diff(118) <= 4, "{name}: {greys:?}");
        assert!((200..255).contains(&greys[2]) && greys[3] == 255, "{name}: {greys:?}");
    }
}
