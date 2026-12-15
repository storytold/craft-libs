//! Windows icon and cursor containers: detection, round-trips, DIB frames and malformed input.

use craft_image_codecs::*;

fn rgba_image(width: u32, height: u32, pixels: &[[u8; 4]]) -> Image {
    Image::from_u8(width, height, ChannelLayout::Rgba, pixels.iter().flat_map(|p| p.iter().copied()).collect()).unwrap()
}

fn rgba_pixels(width: u32, height: u32, seed: u8) -> Vec<[u8; 4]> {
    (0..width * height)
        .map(|i| [((i * 7 + u32::from(seed)) % 256) as u8, ((i * 13 + u32::from(seed)) % 256) as u8, ((i * 29 + u32::from(seed)) % 256) as u8, 255])
        .collect()
}

fn le16(value: u16) -> [u8; 2] {
    value.to_le_bytes()
}

fn le32(value: u32) -> [u8; 4] {
    value.to_le_bytes()
}

/// One frame in a test container: width, height, hotspot and payload.
type Frame<'a> = (u8, u8, (u16, u16), &'a [u8]);

/// An icon or cursor container holding the frames, as Windows writes it: `ICONDIR` (reserved,
/// type, count), one `ICONDIRENTRY` per frame, then the frames.
fn multi_container(kind: u16, frames: &[Frame<'_>]) -> Vec<u8> {
    let data_start = 22 + 16 * (frames.len() - 1);
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0]); // reserved
    out.extend_from_slice(&kind.to_le_bytes()); // 1 icon, 2 cursor
    out.extend_from_slice(&(frames.len() as u16).to_le_bytes());
    let mut offset = data_start as u32;
    for (width, height, (hotspot_x, hotspot_y), frame) in frames {
        out.push(*width);
        out.push(*height);
        out.extend_from_slice(&0u16.to_le_bytes()); // reserved
        out.extend_from_slice(&hotspot_x.to_le_bytes());
        out.extend_from_slice(&hotspot_y.to_le_bytes());
        out.extend_from_slice(&(frame.len() as u32).to_le_bytes()); // size
        out.extend_from_slice(&offset.to_le_bytes());
        offset += frame.len() as u32;
    }
    for (_, _, _, frame) in frames {
        out.extend_from_slice(frame);
    }
    out
}

/// An icon container with several directory entries pointing at one frame payload.
fn aliased_container(kind: u16, sizes: &[(u8, u8)], frame: &[u8]) -> Vec<u8> {
    let data_start = 6 + 16 * sizes.len();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0]); // reserved
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    for (width, height) in sizes {
        out.push(*width);
        out.push(*height);
        out.extend_from_slice(&0u16.to_le_bytes()); // reserved
        out.extend_from_slice(&0u16.to_le_bytes()); // hotspot x
        out.extend_from_slice(&0u16.to_le_bytes()); // hotspot y
        out.extend_from_slice(&(frame.len() as u32).to_le_bytes()); // size
        out.extend_from_slice(&(data_start as u32).to_le_bytes()); // offset
    }
    out.extend_from_slice(frame);
    out
}

/// A cursor container with several entries pointing at one frame, each with its own hotspot.
fn aliased_cursor(entries: &[(u8, u8, (u16, u16))], frame: &[u8]) -> Vec<u8> {
    let data_start = 6 + 16 * entries.len();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0]); // reserved
    out.extend_from_slice(&2u16.to_le_bytes()); // cursor
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (width, height, (hotspot_x, hotspot_y)) in entries {
        out.push(*width);
        out.push(*height);
        out.extend_from_slice(&0u16.to_le_bytes()); // reserved
        out.extend_from_slice(&hotspot_x.to_le_bytes());
        out.extend_from_slice(&hotspot_y.to_le_bytes());
        out.extend_from_slice(&(frame.len() as u32).to_le_bytes()); // size
        out.extend_from_slice(&(data_start as u32).to_le_bytes()); // offset
    }
    out.extend_from_slice(frame);
    out
}

/// An icon or cursor container holding one frame.
fn container(kind: u16, width: u8, height: u8, frame: &[u8], hotspot: (u16, u16)) -> Vec<u8> {
    multi_container(kind, &[(width, height, hotspot, frame)])
}

/// A cursor container holding one DIB frame.
fn cur_container(width: u8, height: u8, dib: &[u8], hotspot: (u16, u16)) -> Vec<u8> {
    container(2, width, height, dib, hotspot)
}

/// A 32-bit (BGRA) DIB frame with its doubled `biHeight` and AND mask, as an icon stores it.
fn dib_32(width: usize, height: usize, pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut dib = vec![0u8; 40];
    dib[0..4].copy_from_slice(&le32(40));
    dib[4..8].copy_from_slice(&le32(width as u32));
    dib[8..12].copy_from_slice(&le32((height * 2) as u32)); // the frame height is doubled
    dib[12..14].copy_from_slice(&le16(1)); // planes
    dib[14..16].copy_from_slice(&le16(32)); // bits per pixel
    dib[16..20].copy_from_slice(&le32(0)); // compression: BI_RGB
    let xor_stride = width * 4;
    let and_stride = width.div_ceil(32) * 4;
    let xor_len = xor_stride * height;
    let and_len = and_stride * height;
    let mut xor = vec![0u8; xor_len];
    for y in 0..height {
        let source = height - 1 - y; // XOR rows are bottom-up
        for x in 0..width {
            let p = &pixels[source * width + x];
            let at = y * xor_stride + x * 4;
            xor[at..at + 4].copy_from_slice(&[p[2], p[1], p[0], p[3]]); // BGRA
        }
    }
    let mut and = vec![0u8; and_len];
    if height > 1 && width > 1 {
        and[0] |= 1u8 << 6; // pixel (bottom row, col 1) is transparent
    }
    dib.extend_from_slice(&xor);
    dib.extend_from_slice(&and);
    dib
}

/// A 16-bit (XRGB1555) DIB frame with its doubled `biHeight` and AND mask, as an icon stores it.
fn dib_16(width: usize, height: usize, pixels: &[u16]) -> Vec<u8> {
    let mut dib = vec![0u8; 40];
    dib[0..4].copy_from_slice(&le32(40));
    dib[4..8].copy_from_slice(&le32(width as u32));
    dib[8..12].copy_from_slice(&le32((height * 2) as u32)); // the frame height is doubled
    dib[12..14].copy_from_slice(&le16(1)); // planes
    dib[14..16].copy_from_slice(&le16(16)); // bits per pixel
    dib[16..20].copy_from_slice(&le32(0)); // compression: BI_RGB
    let xor_stride = (width * 16).div_ceil(32) * 4;
    let and_stride = width.div_ceil(32) * 4;
    let mut xor = vec![0u8; xor_stride * height];
    for y in 0..height {
        let source = height - 1 - y; // XOR rows are bottom-up
        for x in 0..width {
            let at = y * xor_stride + x * 2;
            xor[at..at + 2].copy_from_slice(&pixels[source * width + x].to_le_bytes());
        }
    }
    let and = vec![0u8; and_stride * height];
    dib.extend_from_slice(&xor);
    dib.extend_from_slice(&and);
    dib
}

fn rgba_bytes(pixels: &[[u8; 4]]) -> Vec<u8> {
    pixels.iter().flat_map(|p| p.iter().copied()).collect()
}

/// A minimal little-endian EXIF block holding only an Orientation tag.
fn orientation_exif(o: u16) -> Vec<u8> {
    let mut v = b"II*\0".to_vec();
    v.extend_from_slice(&8u32.to_le_bytes()); // IFD0 offset
    v.extend_from_slice(&1u16.to_le_bytes()); // one entry
    v.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation
    v.extend_from_slice(&3u16.to_le_bytes()); // SHORT
    v.extend_from_slice(&1u32.to_le_bytes()); // one value
    v.extend_from_slice(&o.to_le_bytes());
    v.extend_from_slice(&[0, 0]);
    v.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
    v
}

/// Inserts a PNG `eXIf` chunk after the image data, before `IEND`.
fn png_with_exif_after_idat(png: &[u8], exif: &[u8]) -> Vec<u8> {
    let at = png.windows(4).position(|w| w == b"IEND").unwrap() - 4;
    let mut chunk = (exif.len() as u32).to_be_bytes().to_vec();
    let mut body = b"eXIf".to_vec();
    body.extend_from_slice(exif);
    let mut crc = flate2::Crc::new();
    crc.update(&body);
    chunk.extend_from_slice(&body);
    chunk.extend_from_slice(&crc.sum().to_be_bytes());
    let mut out = png[..at].to_vec();
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&png[at..]);
    out
}

/// Corrupts the stored checksum of the first chunk of `kind`.
fn corrupt_chunk_crc(png: &mut [u8], kind: &[u8; 4]) {
    let at = png.windows(4).position(|w| w == kind).unwrap() - 4;
    let length = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
    png[at + 8 + length] ^= 0xFF;
}

/// A 32-bit DIB frame built with a BITMAPV4HEADER (108) or BITMAPV5HEADER (124) instead of the
/// 40-byte BITMAPINFOHEADER: the pixel and mask offsets move to the end of the bigger header.
fn dib_with_extended_header(width: usize, height: usize, pixels: &[[u8; 4]], header: usize) -> Vec<u8> {
    let mut dib = dib_32(width, height, pixels);
    dib[0..4].copy_from_slice(&le32(header as u32));
    dib.splice(40..40, vec![0u8; header - 40]);
    dib
}

/// An iCCP chunk body for a profile inflating to `profile` zero bytes, with the given
/// compression method (`0` is the only method the PNG decoder reads).
fn iccp_body(profile: usize, compression: u8) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(&vec![0u8; profile]).unwrap();
    let mut data = b"icc\0".to_vec();
    data.push(compression);
    data.extend_from_slice(&z.finish().unwrap());
    data
}

/// An iCCP chunk carrying `body`, with a checksum the decoder accepts.
fn iccp_chunk(body: &[u8]) -> Vec<u8> {
    let mut crc = flate2::Crc::new();
    crc.update(b"iCCP");
    crc.update(body);
    let mut chunk = (body.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(b"iCCP");
    chunk.extend_from_slice(body);
    chunk.extend_from_slice(&crc.sum().to_be_bytes());
    chunk
}

/// A PNG carrying an iCCP chunk inflating to `profile` zero bytes.
fn png_with_profile(profile: usize) -> Vec<u8> {
    png_with_icc_chunks(&[iccp_chunk(&iccp_body(profile, 0))])
}

/// A PNG carrying `chunks` between its header and its image data.
fn png_with_icc_chunks(chunks: &[Vec<u8>]) -> Vec<u8> {
    let img = rgba_image(8, 6, &rgba_pixels(8, 6, 1));
    let png = encode(&img, Format::Png, &EncodeOptions::default()).unwrap();
    // Signature (8) and IHDR (25), then the chunks, then the image data.
    let mut png_icc = png[..33].to_vec();
    for chunk in chunks {
        png_icc.extend_from_slice(chunk);
    }
    png_icc.extend_from_slice(&png[33..]);
    png_icc
}

/// An icon whose one PNG frame carries an iCCP chunk inflating to `profile` zero bytes.
fn icon_with_profile(profile: usize) -> Vec<u8> {
    let png_icc = png_with_profile(profile);
    let mut ico = vec![0, 0, 1, 0, 1, 0, 8, 6, 0, 0, 0, 0, 0, 0];
    ico.extend_from_slice(&(png_icc.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(&png_icc);
    ico
}

/// An 8-bit paletted DIB frame with its doubled `biHeight`, `biClrUsed` palette and AND mask.
fn dib_8(width: usize, height: usize, indices: &[u8], palette: &[[u8; 3]]) -> Vec<u8> {
    let mut dib = vec![0u8; 40];
    dib[0..4].copy_from_slice(&le32(40));
    dib[4..8].copy_from_slice(&le32(width as u32));
    dib[8..12].copy_from_slice(&le32((height * 2) as u32)); // the frame height is doubled
    dib[12..14].copy_from_slice(&le16(1)); // planes
    dib[14..16].copy_from_slice(&le16(8)); // bits per pixel
    dib[16..20].copy_from_slice(&le32(0)); // compression: BI_RGB
    dib[32..36].copy_from_slice(&le32(palette.len() as u32)); // biClrUsed
    for [r, g, b] in palette {
        dib.extend_from_slice(&[*b, *g, *r, 0]); // palette entries are BGRA
    }
    let xor_stride = width.div_ceil(4) * 4;
    let and_stride = width.div_ceil(32) * 4;
    let mut xor = vec![0u8; xor_stride * height];
    for y in 0..height {
        let source = height - 1 - y; // XOR rows are bottom-up
        xor[y * xor_stride..y * xor_stride + width].copy_from_slice(&indices[source * width..source * width + width]);
    }
    let mut and = vec![0u8; and_stride * height];
    and[0] |= 1u8 << 7; // the bottom row's first pixel is transparent
    dib.extend_from_slice(&xor);
    dib.extend_from_slice(&and);
    dib
}

#[test]
fn ico_roundtrips_a_png_frame_losslessly() {
    let pixels = rgba_pixels(9, 7, 3);
    let img = rgba_image(9, 7, &pixels);
    let bytes = encode(&img, Format::Ico, &EncodeOptions::default()).unwrap();
    assert_eq!(detect(&bytes), Some(Format::Ico));
    let back = decode_as_with(Format::Ico, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (9, 7));
    assert_eq!(back.data(), rgba_bytes(&pixels).as_slice());
}

#[test]
fn an_rgb_png_frame_widens_to_rgba() {
    let rgb = Image::from_u8(2, 2, ChannelLayout::Rgb, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 10, 20, 30]).unwrap();
    let png = encode(&rgb, Format::Png, &EncodeOptions::default()).unwrap();
    let icon = container(1, 2, 2, &png, (0, 0));
    let back = decode_as_with(Format::Ico, &icon, &DecodeOptions::default()).unwrap();
    assert_eq!(back.layout(), ChannelLayout::Rgba);
    assert_eq!(back.dimensions(), (2, 2));
    let want: Vec<u8> = [[255u8, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [10, 20, 30, 255]].concat();
    assert_eq!(back.data(), &want[..]);
}

#[test]
fn cur_roundtrips_a_png_frame_and_keeps_its_hotspot() {
    let pixels = rgba_pixels(8, 6, 5);
    let img = rgba_image(8, 6, &pixels);
    let bytes = encode(&img.with_cursor_hotspot((3, 2)), Format::Cur, &EncodeOptions::default()).unwrap();
    assert_eq!(detect(&bytes), Some(Format::Cur));
    let back = decode_as_with(Format::Cur, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (8, 6));
    assert_eq!(back.cursor_hotspot(), Some((3, 2)));
    assert_eq!(back.data(), rgba_bytes(&pixels).as_slice());
}

#[test]
fn a_cursor_hotspot_outside_the_frame_is_refused() {
    let img = rgba_image(8, 6, &rgba_pixels(8, 6, 5));
    // A hotspot names a pixel of the frame; x == width or y == height has none.
    for hotspot in [(8, 5), (7, 6)] {
        let error = encode(&img.clone().with_cursor_hotspot(hotspot), Format::Cur, &EncodeOptions::default());
        assert!(matches!(error, Err(CodecError::Encode { .. })), "hotspot {hotspot:?} is outside the frame");
    }
}

#[test]
fn icon_and_cursor_registry_and_detection() {
    assert_eq!(detect(&[0, 0, 1, 0, 1, 0, 16, 16]), Some(Format::Ico));
    assert_eq!(detect(&[0, 0, 2, 0, 1, 0, 16, 16]), Some(Format::Cur));
    assert_eq!(detect(&[0, 0, 2, 0, 0, 0]), None, "a cursor with no images");
    assert_eq!(from_extension("icon.ico"), Some(Format::Ico));
    assert_eq!(from_extension("arrow.cur"), Some(Format::Cur));
    assert!(caps(Format::Ico).read && caps(Format::Ico).write);
    assert!(caps(Format::Cur).read && caps(Format::Cur).write);
    assert_eq!(Format::Cur.max_dimensions(), Some((256, 256)));
}

#[test]
fn cursor_dib_32bit_frame_decodes_bgra_and_keeps_stored_alpha() {
    let pixels: &[[u8; 4]] = &[
        [255, 0, 0, 255], // top-left: red
        [0, 0, 255, 128], // top-right: blue, translucent through its alpha
        [0, 255, 0, 255], // bottom-left: green
        [0, 0, 0, 255],   // bottom-right: the AND mask is ignored while alpha is present
    ];
    let dib = dib_32(2, 2, pixels);
    let bytes = cur_container(2, 2, &dib, (1, 1));
    let back = decode_as_with(Format::Cur, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
    assert_eq!(back.cursor_hotspot(), Some((1, 1)));
    // The rows decode bottom-up XOR data to top-down RGBA, and BGRA to RGBA. The stored alpha,
    // 128 included, is authoritative: the AND mask only matters to frames without alpha.
    let want: Vec<u8> = [[255u8, 0, 0, 255], [0, 0, 255, 128], [0, 255, 0, 255], [0, 0, 0, 255]].concat();
    assert_eq!(back.data(), &want[..], "the DIB's BGRA rows decode to RGBA");
}

#[test]
fn legacy_dib_32bit_frame_without_alpha_uses_the_and_mask() {
    let pixels: &[[u8; 4]] = &[
        [255, 0, 0, 0], // top-left: red
        [0, 0, 255, 0], // top-right: blue
        [0, 255, 0, 0], // bottom-left: green
        [0, 0, 0, 0],   // bottom-right: made transparent by the AND mask
    ];
    let dib = dib_32(2, 2, pixels);
    let bytes = cur_container(2, 2, &dib, (0, 0));
    let back = decode_as_with(Format::Cur, &bytes, &DecodeOptions::default()).unwrap();
    // Every alpha byte is zero, so the frame is a legacy 32-bit icon: clear mask bits are
    // opaque, and the set bit is transparent.
    let want: Vec<u8> = [[255u8, 0, 0, 255], [0, 0, 255, 255], [0, 255, 0, 255], [0, 0, 0, 0]].concat();
    assert_eq!(back.data(), &want[..]);
}

#[test]
fn dib_32bit_frame_without_an_and_mask_uses_its_alpha() {
    let pixels: &[[u8; 4]] = &[
        [255, 0, 0, 255], // top-left: red
        [0, 0, 255, 128], // top-right: blue, translucent through its alpha
        [0, 255, 0, 255], // bottom-left: green
        [0, 0, 0, 0],     // bottom-right: fully transparent through its alpha
    ];
    let mut dib = dib_32(2, 2, pixels);
    let and_len = 2usize.div_ceil(32) * 4 * 2;
    dib.truncate(dib.len() - and_len); // some 32-bit writers omit the AND mask
    let bytes = container(1, 2, 2, &dib, (0, 0));
    let back = decode_as_with(Format::Ico, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.data(), rgba_bytes(pixels).as_slice());
    assert_eq!(probe_size(&bytes).unwrap(), (2, 2));
}

#[test]
fn a_corrupt_largest_frame_falls_back_to_a_smaller_valid_one() {
    let good = encode(&rgba_image(2, 2, &rgba_pixels(2, 2, 7)), Format::Png, &EncodeOptions::default()).unwrap();
    let big = encode(&rgba_image(4, 4, &rgba_pixels(4, 4, 9)), Format::Png, &EncodeOptions::default()).unwrap();
    // Signature and IHDR only: selection sees 4x4, but the pixel decode cannot finish.
    let broken = &big[..33];
    let bytes = multi_container(1, &[(4, 4, (0, 0), broken), (2, 2, (0, 0), &good)]);
    let back = decode_as_with(Format::Ico, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
    assert_eq!(probe_size(&bytes).unwrap(), (2, 2), "probing falls through with decoding");
}

#[test]
fn a_decodable_frame_ignores_a_later_oversized_one() {
    let good = encode(&rgba_image(8, 8, &rgba_pixels(8, 8, 7)), Format::Png, &EncodeOptions::default()).unwrap();
    let over_wide = encode(&rgba_image(16, 2, &rgba_pixels(16, 2, 9)), Format::Png, &EncodeOptions::default()).unwrap();
    // The 8x8 frame is the largest by declared area and fits `max_width`; it decodes before the
    // 16x2 frame, which only the width limit excludes, is even measured.
    let bytes = multi_container(1, &[(8, 8, (0, 0), &good), (16, 2, (0, 0), &over_wide)]);
    let opts = DecodeOptions { limits: Limits { max_width: 8, max_height: 8, ..Limits::default() }, ..DecodeOptions::default() };
    let back = decode_as_with(Format::Ico, &bytes, &opts).unwrap();
    assert_eq!(back.dimensions(), (8, 8));
}

#[test]
fn a_frame_must_match_its_declared_size_to_be_selected() {
    let small = encode(&rgba_image(2, 2, &rgba_pixels(2, 2, 5)), Format::Png, &EncodeOptions::default()).unwrap();
    let medium = encode(&rgba_image(4, 4, &rgba_pixels(4, 4, 6)), Format::Png, &EncodeOptions::default()).unwrap();
    // The first entry declares 8x8 for a 2x2 payload, so it is not accepted; the 4x4 frame is.
    let bytes = multi_container(1, &[(8, 8, (0, 0), &small), (4, 4, (0, 0), &medium)]);
    let back = decode_as_with(Format::Ico, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (4, 4));
    assert_eq!(probe_size(&bytes).unwrap(), (4, 4));
}

#[test]
fn a_mismatched_alias_does_not_hide_the_correct_entry() {
    let frame = encode(&rgba_image(4, 4, &rgba_pixels(4, 4, 8)), Format::Png, &EncodeOptions::default()).unwrap();
    // Both entries point at the same 4x4 payload; the first declares 8x8, so only the second
    // is accepted. The bad alias must not reserve the payload and hide the good one.
    let bytes = aliased_container(1, &[(8, 8), (4, 4)], &frame);
    let back = decode_as_with(Format::Ico, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (4, 4));
    assert_eq!(probe_size(&bytes).unwrap(), (4, 4));
}

#[test]
fn an_oversized_unsupported_frame_falls_through_to_the_next_frame() {
    // A 16x16 DIB frame in BI_BITFIELDS — an unsupported variant — over the caller's 8x8
    // limits. The variant is checked before the limits, so the frame is skipped and the valid
    // 2x2 frame decodes instead of the fallback aborting with LimitExceeded.
    let mut dib = dib_32(16, 16, &[[7, 8, 9, 255]; 16 * 16]);
    dib[16..20].copy_from_slice(&3u32.to_le_bytes()); // compression: BI_BITFIELDS
    let good = encode(&rgba_image(2, 2, &rgba_pixels(2, 2, 7)), Format::Png, &EncodeOptions::default()).unwrap();
    let bytes = multi_container(1, &[(16, 16, (0, 0), &dib), (2, 2, (0, 0), &good)]);
    let opts = DecodeOptions { limits: Limits { max_width: 8, max_height: 8, ..Limits::default() }, ..DecodeOptions::default() };
    let back = decode_as_with(Format::Ico, &bytes, &opts).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
}

#[test]
fn an_oversized_frame_that_mismatches_its_entry_falls_through() {
    // The entry declares 8x8 but its payload's header claims 16x16, over the caller's limits.
    // The mismatch is refused as malformed before the limits are measured, so the fallback
    // reaches the valid 2x2 frame instead of aborting with LimitExceeded.
    let dib = dib_32(16, 16, &[[7, 8, 9, 255]; 16 * 16]); // the header claims 16x16
    let good = encode(&rgba_image(2, 2, &rgba_pixels(2, 2, 7)), Format::Png, &EncodeOptions::default()).unwrap();
    let bytes = multi_container(1, &[(8, 8, (0, 0), &dib), (2, 2, (0, 0), &good)]);
    let opts = DecodeOptions { limits: Limits { max_width: 8, max_height: 8, ..Limits::default() }, ..DecodeOptions::default() };
    let back = decode_as_with(Format::Ico, &bytes, &opts).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
    assert_eq!(probe_size(&bytes).unwrap(), (2, 2), "probing falls through with decoding");
}

#[test]
fn a_truncated_png_frame_falls_through_to_the_next_frame() {
    // A 16x16 PNG cut to 24 bytes: signature, the IHDR length and type, width and height — but
    // no depth, colour type, compression, filter, interlace or checksum. The header is malformed,
    // so the frame is refused before its 16x16 size meets the caller's 8x8 limits, and the
    // fallback reaches the valid 2x2 frame instead of aborting with LimitExceeded.
    let mut truncated = Vec::new();
    truncated.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    truncated.extend_from_slice(&[0, 0, 0, 13]); // the IHDR length
    truncated.extend_from_slice(b"IHDR");
    truncated.extend_from_slice(&16u32.to_be_bytes());
    truncated.extend_from_slice(&16u32.to_be_bytes());
    assert_eq!(truncated.len(), 24);
    let good = encode(&rgba_image(2, 2, &rgba_pixels(2, 2, 7)), Format::Png, &EncodeOptions::default()).unwrap();
    let bytes = multi_container(1, &[(16, 16, (0, 0), &truncated), (2, 2, (0, 0), &good)]);
    let opts = DecodeOptions { limits: Limits { max_width: 8, max_height: 8, ..Limits::default() }, ..DecodeOptions::default() };
    let back = decode_as_with(Format::Ico, &bytes, &opts).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
    assert_eq!(probe_size(&bytes).unwrap(), (2, 2), "probing falls through with decoding");
}

#[test]
fn a_png_frame_with_a_broken_ihdr_checksum_falls_through() {
    // A valid 16x16 PNG whose IHDR checksum is corrupted: on its own its size would overdraw
    // the caller's 8x8 limits, but the checksum refuses the frame as malformed first, so the
    // fallback reaches the valid 2x2 frame instead of aborting with LimitExceeded.
    let mut frame = encode(&rgba_image(16, 16, &rgba_pixels(16, 16, 3)), Format::Png, &EncodeOptions::default()).unwrap();
    frame[32] ^= 0xFF; // a bit of the IHDR checksum
    let good = encode(&rgba_image(2, 2, &rgba_pixels(2, 2, 7)), Format::Png, &EncodeOptions::default()).unwrap();
    let bytes = multi_container(1, &[(16, 16, (0, 0), &frame), (2, 2, (0, 0), &good)]);
    let opts = DecodeOptions { limits: Limits { max_width: 8, max_height: 8, ..Limits::default() }, ..DecodeOptions::default() };
    let back = decode_as_with(Format::Ico, &bytes, &opts).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
}

#[test]
fn paletted_dib_frame_uses_its_palette_and_and_mask() {
    let palette = [[255u8, 0, 0], [0, 255, 0], [0, 0, 255]];
    let dib = dib_8(2, 2, &[0, 1, 2, 0], &palette);
    let bytes = cur_container(2, 2, &dib, (0, 0));
    let back = decode_as_with(Format::Cur, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
    let want: Vec<u8> = [
        [255u8, 0, 0, 255], // top-left: red from index 0
        [0, 255, 0, 255],   // top-right: green from index 1
        [0, 0, 255, 0],     // bottom-left: blue from index 2, transparent through the AND mask
        [255, 0, 0, 255],   // bottom-right: red from index 0
    ]
    .concat();
    assert_eq!(back.data(), &want[..]);
}

#[test]
fn an_index_past_the_palette_still_follows_the_and_mask() {
    // A two-entry palette, but the bottom row's pixels index past it: the colour is undefined
    // black, and the AND mask still decides transparency, as for every other paletted pixel.
    let palette = [[255u8, 0, 0], [0, 255, 0]];
    let dib = dib_8(2, 2, &[0, 1, 5, 3], &palette);
    let bytes = container(1, 2, 2, &dib, (0, 0));
    let back = decode_as_with(Format::Ico, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
    let want: Vec<u8> = [
        [255u8, 0, 0, 255], // top-left: red from index 0
        [0, 255, 0, 255],   // top-right: green from index 1
        [0, 0, 0, 0],       // bottom-left: index 5 is past the palette, transparent via the mask
        [0, 0, 0, 255],     // bottom-right: index 3 is past the palette, opaque
    ]
    .concat();
    assert_eq!(back.data(), &want[..]);
}

#[test]
fn a_16bit_dib_frame_decodes_its_rgb555_samples() {
    // XRGB1555: top row white then red; bottom row green then blue.
    let pixels = [0x7FFF, 0x7C00, 0x03E0, 0x001F];
    let dib = dib_16(2, 2, &pixels);
    let bytes = container(1, 2, 2, &dib, (0, 0));
    let back = decode_as_with(Format::Ico, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
    assert_eq!(probe_size(&bytes).unwrap(), (2, 2), "a single 16-bit frame is probed without decoding");
    let want: Vec<u8> = [
        [255u8, 255, 255, 255], // top-left: white 0x7FFF
        [255, 0, 0, 255],       // top-right: red 0x7C00
        [0, 255, 0, 255],       // bottom-left: green 0x03E0
        [0, 0, 255, 255],       // bottom-right: blue 0x001F
    ]
    .concat();
    assert_eq!(back.data(), &want[..]);
}

#[test]
fn an_odd_stored_dib_height_is_malformed() {
    // A frame's stored height is twice its image height, so 5 halves to a non-integer.
    let mut dib = dib_32(2, 2, &[[1, 2, 3, 255]; 4]);
    dib[8..12].copy_from_slice(&5u32.to_le_bytes());
    let bytes = container(1, 2, 2, &dib, (0, 0));
    assert!(decode_as_with(Format::Ico, &bytes, &DecodeOptions::default()).is_err());
}

#[test]
fn an_impossible_png_colour_combination_falls_through_to_the_next_frame() {
    // A 16x16 frame whose IHDR claims colour type 2 at bit depth 1: no such PNG exists, and the
    // decoder would reject it. It must fall through before the caller's limits measure it, so
    // the 2x2 frame decodes instead of the icon failing with LimitExceeded.
    let rgb = Image::from_u8(16, 16, ChannelLayout::Rgb, [10u8, 20, 30].repeat(16 * 16)).unwrap();
    let mut impossible = encode(&rgb, Format::Png, &EncodeOptions::default()).unwrap();
    impossible[24] = 1; // bit depth 1
    let mut crc = flate2::Crc::new();
    crc.update(&impossible[12..29]);
    impossible[29..33].copy_from_slice(&crc.sum().to_be_bytes());
    let good = encode(&rgba_image(2, 2, &rgba_pixels(2, 2, 7)), Format::Png, &EncodeOptions::default()).unwrap();
    let bytes = multi_container(1, &[(16, 16, (0, 0), &impossible), (2, 2, (0, 0), &good)]);
    let opts = DecodeOptions { limits: Limits { max_width: 8, max_height: 8, ..Limits::default() }, ..DecodeOptions::default() };
    let back = decode_as_with(Format::Ico, &bytes, &opts).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
}

#[test]
fn a_valid_oversized_png_frame_still_refuses_the_icon() {
    // The same 16x16 size in a supported variant (RGB, 8 bits) is over 8x8 limits: unlike the
    // impossible combination above, it must refuse rather than quietly decode a smaller frame.
    let rgb = Image::from_u8(16, 16, ChannelLayout::Rgb, [10u8, 20, 30].repeat(16 * 16)).unwrap();
    let png = encode(&rgb, Format::Png, &EncodeOptions::default()).unwrap();
    let bytes = container(1, 16, 16, &png, (0, 0));
    let opts = DecodeOptions { limits: Limits { max_width: 8, max_height: 8, ..Limits::default() }, ..DecodeOptions::default() };
    assert!(matches!(decode_as_with(Format::Ico, &bytes, &opts), Err(CodecError::LimitExceeded(_))));
}

#[test]
fn a_directory_past_the_frame_work_cap_says_so() {
    // More distinct frames than a fallback may decode, none of them complete: the error names the
    // work cap (LimitExceeded) instead of claiming the directory has no valid image.
    let big = encode(&rgba_image(4, 4, &rgba_pixels(4, 4, 9)), Format::Png, &EncodeOptions::default()).unwrap();
    let broken = &big[..33];
    let frames: Vec<Frame<'_>> = (0..33).map(|_| (4, 4, (0, 0), broken)).collect();
    let bytes = multi_container(1, &frames);
    assert!(matches!(decode_as_with(Format::Ico, &bytes, &DecodeOptions::default()), Err(CodecError::LimitExceeded(_))));
}

#[test]
fn probe_size_reads_a_png_icons_trailing_exif_orientation() {
    let png = encode(&rgba_image(8, 6, &rgba_pixels(8, 6, 3)), Format::Png, &EncodeOptions::default()).unwrap();
    let png = png_with_exif_after_idat(&png, &orientation_exif(6)); // after IDAT, before IEND
    let icon = container(1, 8, 6, &png, (0, 0));
    let back = decode_as_with(Format::Ico, &icon, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (6, 8), "decode turns the frame upright");
    assert_eq!(probe_size(&icon).unwrap(), (6, 8), "the probe finds the same trailing EXIF");
}

#[test]
fn probe_size_ignores_exif_after_a_broken_critical_chunk() {
    // The decoder fails at an IDAT whose checksum does not match, so it never reaches a trailing
    // eXIf; the probe must not accept that EXIF's orientation either.
    let png = encode(&rgba_image(8, 6, &rgba_pixels(8, 6, 3)), Format::Png, &EncodeOptions::default()).unwrap();
    let mut png = png_with_exif_after_idat(&png, &orientation_exif(6));
    corrupt_chunk_crc(&mut png, b"IDAT");
    let icon = container(1, 8, 6, &png, (0, 0));
    assert_eq!(probe_size(&icon).unwrap(), (8, 6), "stored size, not the unreachable EXIF orientation");
}

#[test]
fn a_v4_or_v5_dib_header_moves_the_pixel_data() {
    let pixels = [[255u8, 0, 0, 255], [0, 0, 255, 128], [0, 255, 0, 255], [0, 0, 0, 255]];
    for header in [108usize, 124] {
        let dib = dib_with_extended_header(2, 2, &pixels, header);
        let bytes = container(1, 2, 2, &dib, (0, 0));
        let back = decode_as_with(Format::Ico, &bytes, &DecodeOptions::default()).unwrap();
        assert_eq!(back.data(), rgba_bytes(&pixels).as_slice(), "header {header}");
        assert_eq!(probe_size(&bytes).unwrap(), (2, 2), "header {header}");
    }
}

#[test]
fn a_cursor_frame_with_an_out_of_frame_hotspot_falls_through() {
    let larger = encode(&rgba_image(4, 4, &rgba_pixels(4, 4, 9)), Format::Png, &EncodeOptions::default()).unwrap();
    let smaller = encode(&rgba_image(2, 2, &rgba_pixels(2, 2, 7)), Format::Png, &EncodeOptions::default()).unwrap();
    // The largest frame's hotspot has x == width, so it has no pixel; the 2x2 frame's is valid.
    let bytes = multi_container(2, &[(4, 4, (4, 0), &larger), (2, 2, (1, 1), &smaller)]);
    let back = decode_as_with(Format::Cur, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
    assert_eq!(back.cursor_hotspot(), Some((1, 1)));
}

#[test]
fn an_out_of_frame_hotspot_is_refused_before_the_size_limits() {
    // The largest entry's hotspot names no pixel of the 16x16 frame it declares, so that entry is
    // malformed rather than merely over budget: it falls through to the 2x2 frame instead of
    // refusing the cursor for exceeding `max_width`.
    let larger = encode(&rgba_image(16, 16, &rgba_pixels(16, 16, 9)), Format::Png, &EncodeOptions::default()).unwrap();
    let smaller = encode(&rgba_image(2, 2, &rgba_pixels(2, 2, 7)), Format::Png, &EncodeOptions::default()).unwrap();
    let bytes = multi_container(2, &[(16, 16, (16, 0), &larger), (2, 2, (1, 1), &smaller)]);
    let opts = DecodeOptions { limits: Limits { max_width: 8, max_height: 8, ..Limits::default() }, ..DecodeOptions::default() };
    let back = decode_as_with(Format::Cur, &bytes, &opts).unwrap();
    assert_eq!(back.dimensions(), (2, 2));
    assert_eq!(back.cursor_hotspot(), Some((1, 1)));
    // The same entry with a hotspot inside its frame is over budget, so it still refuses.
    let valid = multi_container(2, &[(16, 16, (0, 0), &larger), (2, 2, (1, 1), &smaller)]);
    assert!(matches!(decode_as_with(Format::Cur, &valid, &opts), Err(CodecError::LimitExceeded(_))));
}

#[test]
fn an_out_of_frame_hotspot_does_not_spend_a_shared_frame() {
    // Two cursor entries name one payload. The first entry's hotspot has no pixel in it, so it is
    // malformed for that entry alone; the second entry, valid, still gets to decode the frame
    // instead of being dropped as an already-attempted alias.
    let frame = encode(&rgba_image(4, 4, &rgba_pixels(4, 4, 9)), Format::Png, &EncodeOptions::default()).unwrap();
    let bytes = aliased_cursor(&[(4, 4, (4, 0)), (4, 4, (1, 1))], &frame);
    let back = decode_as_with(Format::Cur, &bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.dimensions(), (4, 4));
    assert_eq!(back.cursor_hotspot(), Some((1, 1)));
}

#[test]
fn an_unreadable_first_profile_is_the_one_bounded() {
    // The PNG decoder keeps the first iCCP it sees before the image data and ignores later
    // duplicates, whatever the first one holds. A first profile it cannot read therefore still
    // stands in for the icon's profile: the second, oversized one is never its input, so it must
    // not inflate it or refuse the icon.
    let png = png_with_icc_chunks(&[iccp_chunk(&iccp_body(64, 1)), iccp_chunk(&iccp_body(255 * 65_519 + 1, 0))]);
    let icon = container(1, 8, 6, &png, (0, 0));
    let back = decode(&icon).unwrap_or_else(|error| panic!("the unreadable profile must not bound the frame: {error}"));
    assert_eq!(back.dimensions(), (8, 6));
    assert_eq!(back.icc, None, "the decoder reads no profile from the pair");
    assert_eq!(probe_size(&icon).unwrap(), (8, 6));
}

#[test]
fn an_icon_frame_profile_is_bounded_by_max_alloc() {
    let icon = icon_with_profile(4096);
    let back = decode(&icon).unwrap();
    assert_eq!(back.dimensions(), (8, 6));
    assert_eq!(back.icc.as_deref().map(<[u8]>::len), Some(4096));
    // An embedded iCCP profile inflates under the same allocation budget as the frame's pixels:
    // one past `max_alloc` refuses the icon instead of inflating it.
    let tight = DecodeOptions { limits: Limits { max_alloc: 2048, ..Limits::default() }, ..DecodeOptions::default() };
    assert!(matches!(decode_with(&icon, &tight), Err(CodecError::LimitExceeded(_))));
}

#[test]
fn an_icon_frame_profile_past_its_own_cap_is_refused_under_default_limits() {
    // 255 JPEG APP2 segments are the largest profile any of our formats carries; under the
    // default (8 GiB) max_alloc only the profile cap can refuse this one, so the test proves the
    // cap, not `max_alloc`, is what bounds an icon's iCCP inflation.
    let icon = icon_with_profile(255 * 65_519 + 1);
    assert!(matches!(decode(&icon), Err(CodecError::LimitExceeded(_))));
    // A probe reads no profile, so it still reports the frame's size.
    assert_eq!(probe_size(&icon).unwrap(), (8, 6));
}

#[test]
fn truncated_icon_frames_error_without_panicking() {
    let img = rgba_image(3, 2, &rgba_pixels(3, 2, 11));
    let bytes = encode(&img, Format::Ico, &EncodeOptions::default()).unwrap();
    let mut truncated = bytes.clone();
    let size = u32::from_le_bytes([truncated[14], truncated[15], truncated[16], truncated[17]]);
    truncated.truncate(22 + size as usize - 1);
    assert!(decode_as_with(Format::Ico, &truncated, &DecodeOptions::default()).is_err());
}

#[test]
fn malformed_containers_error_without_panicking() {
    let img = rgba_image(2, 2, &rgba_pixels(2, 2, 5));
    let png = encode(&img, Format::Png, &EncodeOptions::default()).unwrap();
    let valid = container(1, 2, 2, &png, (0, 0));

    // A directory entry whose frame runs past the end of the file.
    let mut past_the_end = valid.clone();
    past_the_end[14..18].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_as_with(Format::Ico, &past_the_end, &DecodeOptions::default()).is_err());

    // More entries than the file has room for.
    let mut too_many = valid.clone();
    too_many[4..6].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(decode_as_with(Format::Ico, &too_many, &DecodeOptions::default()).is_err());

    // A header too short for ICONDIR, and a directory cut off inside its entry.
    assert!(decode_as_with(Format::Ico, &valid[..4], &DecodeOptions::default()).is_err());
    assert!(decode_as_with(Format::Ico, &valid[..12], &DecodeOptions::default()).is_err());

    // A DIB frame that declares no pixels in one direction.
    for field in [4..8, 8..12] {
        let mut dib = dib_32(2, 2, &[[1, 2, 3, 255]; 4]);
        dib[field].copy_from_slice(&0u32.to_le_bytes());
        let bytes = container(1, 2, 2, &dib, (0, 0));
        assert!(decode_as_with(Format::Ico, &bytes, &DecodeOptions::default()).is_err());
    }
}
