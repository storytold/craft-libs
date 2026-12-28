//! Lossless WebP (our VP8L encoder) checked against an independent decoder (`image-webp`, through
//! the crate's `decode`): every layout, size and kind of content comes back exactly; files of
//! compressible content are no larger than `image-webp`'s own encoder writes; metadata and alpha
//! travel in the container.

use crate::common;
use common::*;
use craft_image_codecs::*;

#[derive(Clone, Copy, Debug)]
enum Content {
    Flat,
    Gradient,
    Noise,
    /// Seven colours in small patches: the color cache.
    FewColours,
    /// A 13 × 7 block of noise repeated: backward references at a distance with no short code.
    Pattern,
    /// Each row is the one above shifted by three pixels: diagonal backward references.
    Shifted,
}

#[derive(Clone, Copy, Debug)]
enum Alpha {
    Opaque,
    Translucent,
    Transparent,
}

/// RGBA samples of `content` with `alpha`.
fn rgba(w: u32, h: u32, content: Content, alpha: Alpha) -> Vec<u8> {
    let mut rng = Rng::new(u64::from(w * 7919 + h));
    let tile: Vec<u8> = rng.bytes(13 * 7 * 4);
    let wide: Vec<u8> = rng.bytes((w as usize + 3 * h as usize) * 4);
    let palette = [[0u8, 0, 0], [255, 255, 255], [200, 30, 40], [20, 160, 60], [30, 60, 220], [240, 200, 20], [120, 120, 120]];
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let px: [u8; 4] = match content {
                Content::Flat => [90, 140, 200, 255],
                Content::Gradient => [(x * 255 / w as usize) as u8, (y * 255 / h as usize) as u8, ((x + y) / 3) as u8, 255],
                Content::Noise => {
                    let v = rng.next_u64().to_le_bytes();
                    [v[0], v[1], v[2], v[3]]
                }
                Content::FewColours => {
                    let c = palette[(x / 3 * 31 + y / 5 * 17) % palette.len()];
                    [c[0], c[1], c[2], 255]
                }
                Content::Pattern => tile[((y % 7) * 13 + x % 13) * 4..][..4].try_into().unwrap(),
                Content::Shifted => wide[(x + 3 * (h as usize - y)) * 4..][..4].try_into().unwrap(),
            };
            let a = match alpha {
                Alpha::Opaque => 255,
                Alpha::Translucent => (((x + y) * 255) / (w + h) as usize) as u8 ^ (px[3] & 0x0f),
                Alpha::Transparent => 0,
            };
            out.extend_from_slice(&[px[0], px[1], px[2], a]);
        }
    }
    out
}

fn image(w: u32, h: u32, layout: ChannelLayout, content: Content, alpha: Alpha) -> Image {
    let rgba = Image::from_u8(w, h, ChannelLayout::Rgba, rgba(w, h, content, alpha)).unwrap();
    rgba.convert(layout, SampleType::U8)
}

#[test]
fn raster_inspection_reports_webp_dimensions_and_alpha_channels() {
    for (width, height, layout, alpha, color_type) in [
        (13, 7, ChannelLayout::Rgb, Alpha::Opaque, RasterColorType::Rgb),
        (13, 7, ChannelLayout::Rgba, Alpha::Translucent, RasterColorType::Rgba),
        (16_384, 1, ChannelLayout::Rgb, Alpha::Opaque, RasterColorType::Rgb),
        (1, 16_384, ChannelLayout::Rgb, Alpha::Opaque, RasterColorType::Rgb),
    ] {
        let source = image(width, height, layout, Content::Gradient, alpha);
        let encoded = encode(&source, Format::WebP, &EncodeOptions::default()).unwrap();
        let header = inspect_raster(&encoded).unwrap().expect("WebP raster inspection");
        assert_eq!((header.width, header.height), source.dimensions());
        assert_eq!(usize::from(header.channels), source.layout().channels());
        assert_eq!(header.color_type, color_type);
        assert_eq!(header.bits_per_sample, 8);
    }
}

#[test]
fn raster_inspection_rejects_a_webp_with_truncated_image_data() {
    let source = image(13, 7, ChannelLayout::Rgb, Content::Noise, Alpha::Opaque);
    let mut bytes = encode(&source, Format::WebP, &EncodeOptions::default()).unwrap();
    assert_eq!(bytes.get(12..16), Some(b"VP8L".as_slice()));
    bytes.truncate(25);
    assert!(inspect_raster(&bytes).unwrap().is_none());
}

fn check_exact(img: &Image, what: &str) {
    let bytes = encode(img, Format::WebP, &EncodeOptions::default()).unwrap_or_else(|e| panic!("{what}: {e}"));
    let back = decode(&bytes).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(back.dimensions(), img.dimensions(), "{what}");
    assert_eq!(back.layout().has_alpha(), img.layout().has_alpha(), "{what}");
    assert!(img.convert(back.layout(), SampleType::U8).data() == back.data(), "{what}: pixels differ");
}

#[test]
fn every_layout_size_and_content_comes_back_exactly() {
    let contents = [Content::Flat, Content::Gradient, Content::Noise, Content::FewColours, Content::Pattern, Content::Shifted];
    let layouts = [
        (ChannelLayout::Gray, Alpha::Opaque),
        (ChannelLayout::GrayA, Alpha::Translucent),
        (ChannelLayout::Rgb, Alpha::Opaque),
        (ChannelLayout::Rgba, Alpha::Opaque),
        (ChannelLayout::Rgba, Alpha::Translucent),
        (ChannelLayout::Rgba, Alpha::Transparent),
    ];
    for (w, h) in [(1, 1), (2, 3), (33, 1), (1, 47), (31, 33), (64, 64), (97, 70)] {
        for content in contents {
            for (layout, alpha) in layouts {
                check_exact(&image(w, h, layout, content, alpha), &format!("{w}x{h} {layout:?} {content:?} {alpha:?}"));
            }
        }
    }
}

/// Several parallel match-search pieces (2^18 pixels each): references stop at the piece
/// boundary and the next piece starts with an empty hash table.
#[test]
fn a_large_image_comes_back_exactly() {
    for content in [Content::Pattern, Content::Noise] {
        check_exact(&image(1030, 1024, ChannelLayout::Rgba, content, Alpha::Translucent), &format!("1030x1024 {content:?}"));
    }
}

/// On these compressible pictures the file is no larger than `image-webp`'s encoder
/// (subtract-green, the top predictor, one Huffman code per channel, backward references only for
/// runs of one repeated pixel, no color cache) makes it. Noise can come out slightly larger.
#[test]
fn compressible_files_are_no_larger_than_image_webp_writes() {
    let (w, h) = (256u32, 192u32);
    let photo = synth(w, h, ChannelLayout::Rgba, SampleType::U8, 4, 0.08);
    let cases = [
        ("photo-like", photo.data().to_vec()),
        ("gradient", rgba(w, h, Content::Gradient, Alpha::Translucent)),
        ("few colours", rgba(w, h, Content::FewColours, Alpha::Opaque)),
        ("pattern", rgba(w, h, Content::Pattern, Alpha::Opaque)),
    ];
    for (what, data) in cases {
        let ours = encode(&Image::from_u8(w, h, ChannelLayout::Rgba, data.clone()).unwrap(), Format::WebP, &EncodeOptions::default()).unwrap();
        let mut theirs = Vec::new();
        image_webp::WebPEncoder::new(&mut theirs).encode(&data, w, h, image_webp::ColorType::Rgba8).unwrap();
        assert!(ours.len() <= theirs.len(), "{what}: {} bytes, image-webp {}", ours.len(), theirs.len());
    }
}

/// The FourCCs of a WebP file's top-level chunks, in order.
pub(crate) fn chunk_ids(bytes: &[u8]) -> Vec<[u8; 4]> {
    let mut ids = Vec::new();
    let mut at = 12;
    while at + 8 <= bytes.len() {
        ids.push(bytes[at..at + 4].try_into().unwrap());
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        at += 8 + size + size % 2;
    }
    ids
}

#[test]
fn alpha_and_metadata_travel_in_the_extended_container() {
    let mut img = image(40, 30, ChannelLayout::Rgba, Content::Gradient, Alpha::Translucent);
    img.icc = Some(sample_icc(400));
    img.meta.exif = Some(sample_exif());
    img.meta.xmp = Some(SAMPLE_XMP.to_owned());
    let bytes = encode(&img, Format::WebP, &EncodeOptions::default()).unwrap();
    assert_eq!(chunk_ids(&bytes), [*b"VP8X", *b"ICCP", *b"VP8L", *b"EXIF", *b"XMP "]);
    assert_eq!(bytes[20] & 0x3c, 0x3c, "ICC, alpha, EXIF and XMP flags");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize, bytes.len() - 8, "RIFF size");
    let back = decode(&bytes).unwrap();
    assert_eq!(back.data(), img.data());
    assert_eq!(back.icc, img.icc);
    assert_eq!(back.meta.xmp, img.meta.xmp);
    assert!(back.meta.exif.is_some());
    // Without metadata: the simple container, alpha still in the VP8L bitstream.
    let plain = encode(&img, Format::WebP, &EncodeOptions { embed_icc: false, embed_metadata: false, ..Default::default() }).unwrap();
    assert_eq!(chunk_ids(&plain), [*b"VP8L"]);
    assert_eq!(decode(&plain).unwrap().data(), img.data());
}
