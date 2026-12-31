//! The extended encodings the reader accepts beyond the writer's set: signed BC4/BC5,
//! premultiplied DXT2/DXT4, GIMP's AEXP/YCG1/YCG2 variants, alpha-only A8 and the float
//! pixel formats, plus the `Bc1a` and `A8` stores [`encode`] writes.

use craft_dds::{DdsCompression, DdsOptions, Layout, Texture, encode};

const DDPF_ALPHAPIXELS: u32 = 0x1;
const DDPF_FOURCC: u32 = 0x4;
const DDPF_ALPHA: u32 = 0x2;

/// A DDS_HEADER for a single-level 2D texture, after the `DDS ` signature.
fn header(width: u32, height: u32, pf_flags: u32, fourcc: &[u8; 4], bits: u32, masks: [u32; 4]) -> Vec<u8> {
    let mut b = vec![0u8; 128];
    b[0..4].copy_from_slice(b"DDS ");
    let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(4, 124);
    put(8, 0x1007); // CAPS | HEIGHT | WIDTH | PIXELFORMAT
    put(12, height);
    put(16, width);
    put(76, 32);
    put(80, pf_flags);
    put(88, bits);
    for (i, m) in masks.into_iter().enumerate() {
        put(92 + 4 * i, m);
    }
    put(108, 0x1000); // DDSCAPS_TEXTURE
    b[84..88].copy_from_slice(fourcc);
    b
}

fn compressed(width: u32, height: u32, fourcc: &[u8; 4]) -> Vec<u8> {
    header(width, height, DDPF_FOURCC, fourcc, 0, [0; 4])
}

/// The DX10 extension header after a `DX10` FourCC: format, dimension, misc flags, array size.
fn dx10(width: u32, height: u32, dxgi: u32) -> Vec<u8> {
    let mut b = compressed(width, height, b"DX10");
    for v in [dxgi, 3, 0, 1, 0] {
        b.extend(v.to_le_bytes());
    }
    b
}

/// BC1 colour endpoints as RGB565, then one 2-bit index per pixel, row by row.
fn bc1_block(c0: u16, c1: u16, rows: [u8; 4]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(c0.to_le_bytes());
    b.extend(c1.to_le_bytes());
    b.extend(rows);
    b
}

/// A BC3-style alpha block: two endpoints and six bytes of 3-bit indices.
fn alpha_block(a0: u8, a1: u8, bits: u64) -> Vec<u8> {
    let mut b = vec![a0, a1];
    b.extend(&bits.to_le_bytes()[..6]);
    b
}

const BLACK: u16 = 0x0000;
const WHITE: u16 = 0xffff;

// Texel indices 0, 1 on the top row and 2, 7 below, for the 2x2 corner pixels.
const ALPHA_INDICES: u64 = 1 << 3 | 2 << 12 | 7 << 15;

fn decode(bytes: &[u8]) -> Texture<'_> {
    Texture::parse(bytes).unwrap()
}

#[test]
fn decodes_bc4_as_grayscale() {
    // a0 > a1: eight values, six at sevenths: palette 255, 0, 219, …, 36.
    for fourcc in [b"ATI1", b"BC4U"] {
        let mut b = compressed(2, 2, fourcc);
        b.extend(alpha_block(255, 0, ALPHA_INDICES));
        let texture = decode(&b);
        assert_eq!((texture.layout(), texture.bits_per_channel()), (Layout::Gray, 8), "{fourcc:?}");
        assert_eq!(texture.compression(), Some(DdsCompression::Bc4), "{fourcc:?}");
        assert_eq!(texture.decode().unwrap(), [255, 0, 219, 36], "{fourcc:?}");
    }
    // DXGI BC4_UNORM through the DX10 header.
    let mut b = dx10(2, 2, 80);
    b.extend(alpha_block(255, 0, ALPHA_INDICES));
    assert_eq!(decode(&b).decode().unwrap(), [255, 0, 219, 36]);
}

#[test]
fn decodes_bc4_snorm_biased_to_unsigned() {
    // Signed endpoints 127, -128: the eight-value mode interpolates between them and the
    // output is biased by 128. Indices 0 and 1 give the endpoints exactly: 255 and 0.
    for (mut b, name) in [(compressed(2, 2, b"BC4S"), "BC4S"), (dx10(2, 2, 81), "DXGI BC4_SNORM")] {
        b.extend(alpha_block(127, 128, ALPHA_INDICES));
        let texture = decode(&b);
        assert_eq!(texture.decode().unwrap(), [255, 0, 219, 36], "{name}");
        assert_eq!(texture.compression(), None, "{name} is not writable");
    }
}

#[test]
fn decodes_bc5_as_two_channels_with_black_blue() {
    // Red: 255, 0 endpoints (eight values). Green: 0, 255 (six values, plus 0 and 255).
    let want = [255, 0, 0, 0, 255, 0, 219, 51, 0, 36, 255, 0];
    for fourcc in [b"ATI2", b"BC5U", b"A2XY"] {
        let mut b = compressed(2, 2, fourcc);
        b.extend(alpha_block(255, 0, ALPHA_INDICES));
        b.extend(alpha_block(0, 255, ALPHA_INDICES));
        let texture = decode(&b);
        assert_eq!(texture.layout(), Layout::Rgb, "{fourcc:?}");
        assert_eq!(texture.compression(), Some(DdsCompression::Bc5), "{fourcc:?}");
        assert_eq!(texture.decode().unwrap(), want, "{fourcc:?}");
    }
    // DXGI BC5_UNORM, then BC5_SNORM with signed endpoints.
    let mut b = dx10(2, 2, 83);
    b.extend(alpha_block(255, 0, ALPHA_INDICES));
    b.extend(alpha_block(0, 255, ALPHA_INDICES));
    assert_eq!(decode(&b).decode().unwrap(), want);
    let mut b = dx10(2, 2, 84);
    b.extend(alpha_block(127, 128, ALPHA_INDICES));
    b.extend(alpha_block(128, 127, ALPHA_INDICES));
    assert_eq!(decode(&b).decode().unwrap(), want);
}

#[test]
fn decodes_premultiplied_dxt2_and_dxt4_as_straight_alpha() {
    // A solid rgb565 red of 123 (0x7800) stored premultiplied: colour * 255 / alpha.
    let mut b = compressed(2, 2, b"DXT2");
    b.extend([0x88; 8]); // 4-bit alpha of 8: 136 everywhere
    b.extend(bc1_block(0x7800, 0x7800, [0; 4]));
    let texture = decode(&b);
    assert_eq!(texture.layout(), Layout::Rgba);
    assert_eq!(texture.decode().unwrap(), [230, 0, 0, 136].repeat(4));

    let mut b = compressed(2, 2, b"DXT4");
    b.extend(alpha_block(128, 128, 0)); // interpolated alpha of 128 everywhere
    b.extend(bc1_block(0x7800, 0x7800, [0; 4]));
    assert_eq!(decode(&b).decode().unwrap(), [245, 0, 0, 128].repeat(4));
}

#[test]
fn decodes_rxgb_with_red_in_the_alpha_block() {
    // RXGB is a DXT5 file with red and alpha swapped on write: the alpha block holds
    // red, the colour block's red holds the file's alpha. Decode swaps them back.
    let mut b = compressed(2, 2, b"RXGB");
    b.extend([255, 0, 0x08, 0xa0, 0x03, 0, 0, 0]);
    b.extend(bc1_block(BLACK, WHITE, [0x04, 0x0b, 0, 0]));
    let texture = decode(&b);
    assert_eq!(texture.compression(), None);
    // Plain BC3 gives (0,0,0,255) (255,255,255,0) (170,170,170,219) (85,85,85,36);
    // RXGB swaps each texel's red and alpha.
    assert_eq!(texture.decode().unwrap(), [255, 0, 0, 0, 0, 255, 255, 255, 219, 170, 170, 170, 36, 85, 85, 85]);
}

/// A `DXT5` file as GIMP's DDS plug-in marks it: the real compression name sits in the
/// reserved header fields after its `GIMP-DDS` marker.
fn gimp_variant(variant: &[u8; 4], w: u32, h: u32) -> Vec<u8> {
    let mut b = compressed(w, h, b"DXT5");
    b[32..40].copy_from_slice(b"GIMP-DDS");
    b[44..48].copy_from_slice(variant);
    b
}

#[test]
fn decodes_gimps_aexp_ycg1_and_ycg2_variants() {
    // AEXP: colour scaled by the interpolated channel, opaque out. Red of 206 (0xc800)
    // times 128/256 is 103.
    let mut b = gimp_variant(b"AEXP", 2, 2);
    b.extend(alpha_block(128, 128, 0));
    b.extend(bc1_block(0xc800, 0xc800, [0; 4]));
    let texture = decode(&b);
    assert_eq!(texture.layout(), Layout::Rgb);
    assert_eq!(texture.decode().unwrap(), [103, 0, 0].repeat(4));

    // YCG1: near-neutral chroma and full luma give near-white, and the blue channel is
    // the alpha. 0x843f is r 132, g 134, b 255: co ≈ 0.016, cg ≈ 0.024, so the decode is
    // r ≈ 253, g = 255, b ≈ 245, alpha 255.
    let mut b = gimp_variant(b"YCG1", 2, 2);
    b.extend(alpha_block(255, 255, 0)); // luma 1.0
    b.extend(bc1_block(0x843f, 0x843f, [0; 4]));
    let texture = decode(&b);
    assert_eq!(texture.layout(), Layout::Rgba);
    for px in texture.decode().unwrap().chunks(4) {
        assert!(px[0].abs_diff(253) <= 3 && px[1].abs_diff(255) <= 3 && px[2].abs_diff(245) <= 3 && px[3] == 255, "{px:?}");
    }

    // YCG2: the chroma is divided by the blue channel's scale — full blue flattens it,
    // so the same block decodes to plain opaque white.
    let mut b = gimp_variant(b"YCG2", 2, 2);
    b.extend(alpha_block(255, 255, 0));
    b.extend(bc1_block(0x843f, 0x843f, [0; 4]));
    let texture = decode(&b);
    assert_eq!(texture.layout(), Layout::Rgb);
    for px in texture.decode().unwrap().chunks(3) {
        assert!(px[0].abs_diff(255) <= 2 && px[1].abs_diff(255) <= 2 && px[2].abs_diff(255) <= 2, "{px:?}");
    }
}

#[test]
fn decodes_float_pixel_formats_keeping_their_depth() {
    // Legacy D3DFMT numbers in the FourCC field: 113 is A16B16G16R16F, 116 A32B32G32R32F.
    let mut b = compressed(1, 1, &113u32.to_le_bytes());
    for v in [0x3c00u16, 0x3800, 0x3400, 0x3c00] {
        b.extend(v.to_le_bytes());
    }
    let texture = decode(&b);
    assert!((texture.layout(), texture.is_float()) == (Layout::Rgba, true));
    assert_eq!(texture.bits_per_channel(), 16);
    assert_eq!(texture.decode_f32().unwrap(), [1.0, 0.5, 0.25, 1.0]);
    let expected_f32: Vec<u8> = [1.0f32, 0.5, 0.25, 1.0].into_iter().flat_map(f32::to_ne_bytes).collect();
    assert_eq!(texture.decode_f32_ne_bytes_with_limit(16).unwrap(), expected_f32);
    assert!(texture.decode_f32_ne_bytes_with_limit(15).is_err());
    let expected: Vec<u8> = [u16::MAX, 32768, 16384, u16::MAX].into_iter().flat_map(u16::to_ne_bytes).collect();
    assert_eq!(texture.decode16_ne_bytes_with_limit(8).unwrap(), expected);
    assert!(texture.decode16_ne_bytes_with_limit(7).is_err());

    let mut b = compressed(1, 1, &116u32.to_le_bytes());
    for v in [1.0f32, 0.5, 0.25, 1.0] {
        b.extend(v.to_le_bytes());
    }
    let texture = decode(&b);
    assert!(texture.is_float());
    assert_eq!(texture.bits_per_channel(), 32);
    assert_eq!(texture.decode_f32().unwrap(), [1.0, 0.5, 0.25, 1.0]);
    let expected_f32: Vec<u8> = [1.0f32, 0.5, 0.25, 1.0].into_iter().flat_map(f32::to_ne_bytes).collect();
    assert_eq!(texture.decode_f32_ne_bytes_with_limit(16).unwrap(), expected_f32);
    assert!(texture.decode_f32_ne_bytes_with_limit(15).is_err());
    let expected: Vec<u8> = [u16::MAX, 32768, 16384, u16::MAX].into_iter().flat_map(u16::to_ne_bytes).collect();
    assert_eq!(texture.decode16_ne_bytes_with_limit(8).unwrap(), expected);
    assert!(texture.decode16_ne_bytes_with_limit(7).is_err());

    // The same through DXGI 10 and 2.
    let mut b = dx10(1, 1, 10);
    for v in [0x3c00u16, 0x3800, 0x3400, 0x3c00] {
        b.extend(v.to_le_bytes());
    }
    assert_eq!(decode(&b).decode_f32().unwrap(), [1.0, 0.5, 0.25, 1.0]);
    let mut b = dx10(1, 1, 2);
    for v in [1.0f32, 0.5, 0.25, 1.0] {
        b.extend(v.to_le_bytes());
    }
    assert_eq!(decode(&b).decode_f32().unwrap(), [1.0, 0.5, 0.25, 1.0]);
}

#[test]
fn decodes_a8_alpha_only_masks() {
    // The legacy DDPF_ALPHA pixel format: a single channel of mask, mask in the A slot.
    let mut b = header(2, 2, DDPF_ALPHA, &[0; 4], 8, [0, 0, 0, 0xff]);
    b.extend([10, 40, 90, 200]);
    let texture = decode(&b);
    assert_eq!(texture.layout(), Layout::Rgba);
    assert_eq!(texture.compression(), Some(DdsCompression::A8));
    assert_eq!(texture.decode().unwrap(), [0, 0, 0, 10, 0, 0, 0, 40, 0, 0, 0, 90, 0, 0, 0, 200]);

    // DXGI A8_UNORM through the DX10 header.
    let mut b = dx10(2, 1, 65);
    b.extend([10, 40]);
    assert_eq!(decode(&b).decode().unwrap(), [0, 0, 0, 10, 0, 0, 0, 40]);
}

#[test]
fn bc1a_promises_punch_through_alpha() {
    let pixels: Vec<u8> = (0..16).flat_map(|p| [p * 16, 255 - p * 16, p * 8, 255]).collect();
    let b = encode(4, 4, Layout::Rgba, &pixels, DdsOptions { compression: DdsCompression::Bc1a, mipmaps: false }).unwrap();
    assert_eq!(&b[84..88], b"DXT1");
    assert_eq!(u32::from_le_bytes(b[80..84].try_into().unwrap()) & DDPF_ALPHAPIXELS, DDPF_ALPHAPIXELS);
    assert_eq!(decode(&b).compression(), Some(DdsCompression::Bc1a), "reads back as bc1a");

    let b = encode(4, 4, Layout::Rgba, &pixels, DdsOptions { compression: DdsCompression::Bc1, mipmaps: false }).unwrap();
    assert_eq!(u32::from_le_bytes(b[80..84].try_into().unwrap()) & DDPF_ALPHAPIXELS, 0, "bc1 makes no promise");
    assert_eq!(decode(&b).compression(), Some(DdsCompression::Bc1));
}

#[test]
fn a8_writes_an_alpha_only_mask() {
    let pixels: Vec<u8> = (0..16).flat_map(|p| [10, 20, 30, p * 16]).collect();
    let b = encode(4, 4, Layout::Rgba, &pixels, DdsOptions { compression: DdsCompression::A8, mipmaps: false }).unwrap();
    assert_eq!(u32::from_le_bytes(b[80..84].try_into().unwrap()) & DDPF_ALPHA, DDPF_ALPHA, "DDPF_ALPHA pixel format");
    assert_eq!(b.len(), 128 + 16, "one byte per pixel");
    let back = decode(&b);
    assert_eq!(back.layout(), Layout::Rgba);
    assert_eq!(back.compression(), Some(DdsCompression::A8));
    let decoded = back.decode().unwrap();
    assert!(decoded.chunks(4).all(|p| p[..3] == [0, 0, 0]));
    assert_eq!(decoded.chunks(4).map(|p| p[3]).collect::<Vec<_>>(), pixels.chunks(4).map(|p| p[3]).collect::<Vec<_>>());
}

#[test]
fn a8_reads_alpha_from_any_layout_and_16_bits() {
    // A gray source has no alpha: the mask is all-opaque.
    let b = encode(2, 2, Layout::Gray, &[7, 8, 9, 10], DdsOptions { compression: DdsCompression::A8, mipmaps: false }).unwrap();
    assert_eq!(decode(&b).decode().unwrap(), [0, 0, 0, 255].repeat(4));
    // 16-bit pixels narrow to 8 bits on the way in.
    let b =
        craft_dds::encode16(2, 1, Layout::GrayA, &[0, 0xffff, 0, 0x8000], DdsOptions { compression: DdsCompression::A8, mipmaps: false }).unwrap();
    assert_eq!(decode(&b).decode().unwrap(), [0, 0, 0, 255, 0, 0, 0, 128]);
}

#[test]
fn float_and_signed_encodings_report_no_writable_compression() {
    for (mut b, payload, name) in [
        (compressed(1, 1, &113u32.to_le_bytes()), 8, "Float16"),
        (compressed(1, 1, &116u32.to_le_bytes()), 16, "Float32"),
        (compressed(2, 2, b"BC4S"), 8, "BC4S"),
        (compressed(2, 2, b"DXT2"), 16, "DXT2"),
        (gimp_variant(b"YCG1", 2, 2), 16, "YCG1"),
    ] {
        b.resize(128 + payload, 0);
        assert_eq!(decode(&b).compression(), None, "{name}");
    }
}
