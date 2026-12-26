//! Decode warnings: a file that holds more than was decoded (#523: animations, multi-page
//! TIFF) or less than it should (#518: truncated JPEG) says so; complete single images don't.

use crate::common;
use common::*;
use craft_image_codecs::*;

const W: u32 = 24;
const H: u32 = 16;

fn solid(rgb: [u8; 3]) -> Image {
    Image::from_u8(W, H, ChannelLayout::Rgb, rgb.repeat((W * H) as usize)).unwrap()
}

const COLOURS: [[u8; 3]; 3] = [[200, 30, 10], [10, 200, 30], [30, 10, 200]];

// ---------------------------------------------------------------------------
// #518: truncated JPEG
// ---------------------------------------------------------------------------

fn jpeg(layout: ChannelLayout, progressive: bool) -> Vec<u8> {
    let img = synth(64, 48, layout, SampleType::U8, 3, 0.3);
    let ct = match layout {
        ChannelLayout::Gray => jpeg_encoder::ColorType::Luma,
        ChannelLayout::Cmyk => jpeg_encoder::ColorType::Cmyk,
        _ => jpeg_encoder::ColorType::Rgb,
    };
    let mut out = Vec::new();
    let mut enc = jpeg_encoder::Encoder::new(&mut out, 90);
    enc.set_progressive(progressive);
    enc.encode(img.data(), 64, 48, ct).unwrap();
    out
}

/// Offset of the first byte of entropy-coded data (just past the first SOS header).
fn scan_start(b: &[u8]) -> usize {
    let sos = b.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
    sos + 2 + u16::from_be_bytes([b[sos + 2], b[sos + 3]]) as usize
}

const TRUNCATED: DecodeWarning = DecodeWarning::Truncated { format: Format::Jpeg };

#[test]
fn truncated_jpeg_decodes_with_a_warning() {
    for layout in [ChannelLayout::Gray, ChannelLayout::Rgb, ChannelLayout::Cmyk] {
        for progressive in [false, true] {
            let full = jpeg(layout, progressive);
            assert_eq!(decode(&full).unwrap().warnings, [], "{layout:?} progressive {progressive}");
            let half = decode(&full[..full.len() / 2]).unwrap();
            assert_eq!(half.warnings, [TRUNCATED], "{layout:?} progressive {progressive}");
            assert_eq!(half.dimensions(), (64, 48));
            // One byte short: the end-of-image marker is incomplete.
            assert_eq!(decode(&full[..full.len() - 1]).unwrap().warnings, [TRUNCATED]);
            // A few bytes of scan data still decode, with the warning.
            let start = scan_start(&full);
            assert_eq!(decode(&full[..start + 8]).unwrap().warnings, [TRUNCATED]);
        }
    }
}

#[test]
fn truncated_jpeg_message_names_the_problem() {
    let s = TRUNCATED.to_string();
    assert!(s.starts_with("JPEG data ends early") && s.contains("truncated"), "{s}");
}

#[test]
fn jpeg_without_any_scan_data_is_an_error() {
    let full = jpeg(ChannelLayout::Rgb, false);
    let start = scan_start(&full);
    for cut in [start - 3, start - 1, start] {
        let e = decode(&full[..cut]).unwrap_err().to_string();
        assert!(e.contains("before any image data"), "cut {cut}: {e}");
    }
}

#[test]
fn data_after_the_end_of_image_is_not_truncation() {
    let mut b = jpeg(ChannelLayout::Rgb, false);
    b.extend_from_slice(b"\0\0trailing bytes \xFF\xD8\xFF");
    assert_eq!(decode(&b).unwrap().warnings, []);
}

#[test]
fn an_end_marker_inside_metadata_does_not_hide_truncation() {
    // An EXIF block holding FF D9 (as an embedded thumbnail does) must be skipped as a segment.
    let mut img = synth(64, 48, ChannelLayout::Rgb, SampleType::U8, 3, 0.3);
    let mut exif = sample_exif();
    exif.extend_from_slice(&[0xFF, 0xD8, 0x00, 0xFF, 0xD9]);
    img.meta.exif = Some(exif);
    let full = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    assert_eq!(decode(&full).unwrap().warnings, []);
    assert_eq!(decode(&full[..full.len() * 2 / 3]).unwrap().warnings, [TRUNCATED]);
}

#[test]
fn restart_markers_and_fill_bytes_are_scan_data() {
    // Restart markers (FF D0–D7) and fill bytes (FF FF) inside a scan don't end it.
    let full = jpeg(ChannelLayout::Rgb, false);
    let start = scan_start(&full);
    let mut b = full[..start].to_vec();
    b.extend_from_slice(&[0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56, 0xFF, 0xFF, 0xD7, 0x78]);
    assert_eq!(decode(&b).unwrap().warnings, [TRUNCATED]);
    b.extend_from_slice(&[0xFF, 0xFF, 0xD9]);
    assert_eq!(decode(&b).unwrap().warnings, []);
}

// ---------------------------------------------------------------------------
// #523: only the first frame or page is decoded
// ---------------------------------------------------------------------------

fn more_frames(n: u32) -> Vec<DecodeWarning> {
    vec![DecodeWarning::MoreFrames { total: Some(n) }]
}

fn gif(frames: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = image::codecs::gif::GifEncoder::new(&mut out);
    let frames = COLOURS.iter().take(frames).map(|c| image::Frame::new(image::RgbaImage::from_pixel(W, H, image::Rgba([c[0], c[1], c[2], 255]))));
    enc.encode_frames(frames).unwrap();
    drop(enc);
    out
}

#[test]
fn animated_gif_warns_and_keeps_the_first_frame() {
    let one = decode(&gif(1)).unwrap();
    assert_eq!(one.warnings, []);
    for n in [2, 3] {
        let img = decode(&gif(n)).unwrap();
        assert_eq!(img.warnings, more_frames(n as u32));
        assert_eq!(img.to_rgba8(), one.to_rgba8(), "{n} frames: first frame pixels");
    }
    // A single-frame GIF written by our own encoder.
    let ours = encode(&solid(COLOURS[0]), Format::Gif, &EncodeOptions::default()).unwrap();
    assert_eq!(decode(&ours).unwrap().warnings, []);
}

#[test]
fn gif_without_a_trailer_warns_without_a_total() {
    let b = gif(3);
    assert_eq!(b.last(), Some(&0x3B));
    let img = decode(&b[..b.len() - 1]).unwrap();
    assert_eq!(img.warnings, [DecodeWarning::MoreFrames { total: None }]);
    assert_eq!(img.warnings[0].to_string(), "only the first frame of the animation was imported");
}

/// An APNG of `frames` solid frames at 8 or 16 bits; with `separate_default` the IDAT image is
/// an extra default image outside the animation.
fn apng(frames: u32, sixteen: bool, separate_default: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, W, H);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(if sixteen { png::BitDepth::Sixteen } else { png::BitDepth::Eight });
    let images = frames + u32::from(separate_default);
    if frames > 0 {
        enc.set_animated(frames, 0).unwrap();
        enc.set_sep_def_img(separate_default).unwrap();
    }
    let mut w = enc.write_header().unwrap();
    for c in COLOURS.iter().cycle().take(images.max(1) as usize) {
        let px: Vec<u8> =
            if sixteen { c.iter().flat_map(|&v| [v, v]).collect::<Vec<u8>>().repeat((W * H) as usize) } else { c.repeat((W * H) as usize) };
        w.write_image_data(&px).unwrap();
    }
    w.finish().unwrap();
    out
}

#[test]
fn apng_warns_and_keeps_the_first_frame() {
    for sixteen in [false, true] {
        let still = decode(&apng(0, sixteen, false)).unwrap();
        assert_eq!(still.warnings, []);
        assert_eq!(decode(&apng(1, sixteen, false)).unwrap().warnings, [], "a one-frame APNG is a still");
        let img = decode(&apng(3, sixteen, false)).unwrap();
        assert_eq!(img.warnings, more_frames(3), "16-bit {sixteen}");
        assert_eq!((img.sample_type(), img.data()), (still.sample_type(), still.data()), "16-bit {sixteen}: first frame pixels");
        // Default image + 2 animation frames: three images, the default one kept.
        let img = decode(&apng(2, sixteen, true)).unwrap();
        assert_eq!(img.warnings, more_frames(3));
        assert_eq!(img.data(), still.data());
    }
}

#[cfg(feature = "webp")]
fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut c = id.to_vec();
    c.extend_from_slice(&(data.len() as u32).to_le_bytes());
    c.extend_from_slice(data);
    if data.len() % 2 == 1 {
        c.push(0);
    }
    c
}

#[cfg(feature = "webp")]
fn u24(v: u32) -> [u8; 3] {
    let b = v.to_le_bytes();
    [b[0], b[1], b[2]]
}

/// An animated WebP: each frame is a full-canvas lossless still wrapped in an ANMF chunk.
#[cfg(feature = "webp")]
fn animated_webp(frames: &[Image]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    let mut vp8x = vec![0x02, 0, 0, 0]; // animation flag
    vp8x.extend_from_slice(&u24(W - 1));
    vp8x.extend_from_slice(&u24(H - 1));
    body.extend(chunk(b"VP8X", &vp8x));
    body.extend(chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
    for f in frames {
        let still = encode(f, Format::WebP, &EncodeOptions::default()).unwrap();
        let at = still.windows(4).position(|w| w == b"VP8L").unwrap();
        let len = u32::from_le_bytes(still[at + 4..at + 8].try_into().unwrap()) as usize;
        let mut anmf = vec![0; 6]; // frame x, y
        anmf.extend_from_slice(&u24(W - 1));
        anmf.extend_from_slice(&u24(H - 1));
        anmf.extend_from_slice(&u24(100)); // duration
        anmf.push(0);
        anmf.extend(chunk(b"VP8L", &still[at + 8..at + 8 + len]));
        body.extend(chunk(b"ANMF", &anmf));
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

#[cfg(feature = "webp")]
#[test]
fn animated_webp_warns_and_keeps_the_first_frame() {
    let frames: Vec<Image> = COLOURS.iter().map(|&c| solid(c)).collect();
    let still = decode(&encode(&frames[0], Format::WebP, &EncodeOptions::default()).unwrap()).unwrap();
    assert_eq!(still.warnings, []);
    assert_eq!(decode(&animated_webp(&frames[..1])).unwrap().warnings, [], "a one-frame animation");
    for n in [2, 3] {
        let img = decode(&animated_webp(&frames[..n])).unwrap();
        assert_eq!(img.warnings, more_frames(n as u32));
        // The animation decoder composites the frame onto its canvas: within one level.
        let (a, b) = (img.to_rgba8(), still.to_rgba8());
        assert!(a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= 1), "{n} frames: first frame pixels");
    }
}

/// A TIFF with one IFD per entry: `(NewSubfileType, sample type)`.
#[cfg(feature = "tiff")]
fn tiff(ifds: &[(u32, SampleType)]) -> Vec<u8> {
    use tiff::encoder::{TiffEncoder, colortype};
    use tiff::tags::Tag;
    let mut out = std::io::Cursor::new(Vec::new());
    let mut enc = TiffEncoder::new(&mut out).unwrap();
    let n = (W * H) as usize;
    // Each page is a flat grey at its own level (`k`), written at `sample` depth.
    for (k, &(kind, sample)) in ifds.iter().enumerate() {
        macro_rules! page {
            ($ct:ty, $data:expr) => {{
                let mut im = enc.new_image::<$ct>(W, H).unwrap();
                if kind != 0 {
                    im.encoder().write_tag(Tag::NewSubfileType, kind).unwrap();
                }
                im.write_data($data).unwrap();
            }};
        }
        let v = 40 * k as u8 + 10;
        match sample {
            SampleType::U8 => page!(colortype::Gray8, &vec![v; n]),
            SampleType::U16 => page!(colortype::Gray16, &vec![u16::from(v) * 257; n]),
            _ => page!(colortype::Gray32Float, &vec![f32::from(v) / 255.0; n]),
        }
    }
    out.into_inner()
}

#[test]
#[cfg(feature = "tiff")]
fn multi_page_tiff_warns_and_keeps_the_first_page() {
    for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let one = decode(&tiff(&[(0, sample)])).unwrap();
        assert_eq!(one.warnings, [], "{sample:?}");
        let img = decode(&tiff(&[(0, sample), (2, sample)])).unwrap();
        assert_eq!(img.warnings, [DecodeWarning::MorePages { total: Some(2) }], "{sample:?}");
        assert_eq!(img.data(), one.data(), "{sample:?}: first page pixels");
        let img = decode(&tiff(&[(0, sample), (0, sample), (0, sample)])).unwrap();
        assert_eq!(img.warnings, [DecodeWarning::MorePages { total: Some(3) }], "{sample:?}");
        assert_eq!(img.warnings[0].to_string(), "only the first of 3 pages was imported");
    }
}

#[test]
#[cfg(feature = "tiff")]
fn tiff_thumbnails_and_masks_are_not_pages() {
    let u8 = SampleType::U8;
    // A reduced-resolution copy (bit 0) or a transparency mask (bit 2) is part of the page.
    assert_eq!(decode(&tiff(&[(0, u8), (1, u8)])).unwrap().warnings, []);
    assert_eq!(decode(&tiff(&[(0, u8), (4, u8)])).unwrap().warnings, []);
    assert_eq!(decode(&tiff(&[(0, u8), (1, u8), (0, u8)])).unwrap().warnings, [DecodeWarning::MorePages { total: Some(2) }]);
}

#[test]
fn feature_config_single_images_carry_no_warnings() {
    for f in rw_formats() {
        let img = synth(9, 7, ChannelLayout::Rgba, SampleType::U8, 5, 0.2);
        let Ok(bytes) = encode(&img, f, &EncodeOptions::default()) else { continue };
        assert_eq!(decode(&bytes).unwrap().warnings, [], "{f:?}");
    }
}

#[test]
fn warnings_survive_orientation() {
    let mut img = synth(8, 4, ChannelLayout::Rgb, SampleType::U8, 1, 0.0);
    img.warnings.push(DecodeWarning::MorePages { total: None });
    for o in 1..=8 {
        assert_eq!(img.clone().oriented(o).unwrap().warnings, img.warnings, "orientation {o}");
    }
    assert_eq!(img.convert(ChannelLayout::Rgba, SampleType::U16).warnings, img.warnings);
}

#[cfg(feature = "dds")]
/// A flagless depth still declares slices the flat reader and writer cannot retain.
#[test]
fn dds_depth_probe_refuses_unretained_slices_without_volume_flags() {
    let single = encode(&solid(COLOURS[0]), Format::Dds, &Default::default()).unwrap();
    let expected = decode(&single).unwrap();
    let mut second = single[128..].to_vec();
    second[0] ^= 0xff;
    for depth in [0u32, 1, 2, 3] {
        let mut bytes = single.clone();
        bytes[24..28].copy_from_slice(&depth.to_le_bytes());
        for _ in 1..depth {
            bytes.extend_from_slice(&second);
        }
        let flags = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        let caps = u32::from_le_bytes(bytes[112..116].try_into().unwrap());
        assert_eq!(flags & 0x0080_0000, 0);
        assert_eq!(caps & 0x0020_0000, 0);
        // Decoding remains permissive for preview; only source replacement is refused.
        assert_eq!(decode(&bytes).unwrap().data(), expected.data());
        assert_eq!(has_unretained_source_data(&bytes).unwrap(), depth > 1);
    }
}

/// Header-only inspection protects unretained source payloads while allowing stills and thumbnails.
#[test]
fn additional_images_probe_uses_container_structure_without_decoding_pixels() {
    use craft_image_codecs::has_unretained_source_data;
    #[cfg(feature = "webp")]
    let frames: Vec<_> = COLOURS.iter().take(2).map(|&c| solid(c)).collect();
    for (bytes, multiple) in [
        (gif(1), false),
        (gif(2), true),
        (apng(0, false, false), false),
        (apng(1, false, false), false),
        (apng(1, false, true), true),
        (apng(2, true, false), true),
        #[cfg(feature = "webp")]
        (animated_webp(&frames[..1]), false),
        #[cfg(feature = "webp")]
        (animated_webp(&frames), true),
        #[cfg(feature = "tiff")]
        (tiff(&[(0, SampleType::U8)]), false),
        #[cfg(feature = "tiff")]
        (tiff(&[(0, SampleType::U8), (2, SampleType::U8)]), true),
        #[cfg(feature = "tiff")]
        (tiff(&[(0, SampleType::U8), (1, SampleType::U8)]), false),
        #[cfg(feature = "tiff")]
        (tiff(&[(4, SampleType::U8)]), false),
        #[cfg(feature = "tiff")]
        (tiff(&[(0, SampleType::U8), (4, SampleType::U8)]), true),
        #[cfg(feature = "tiff")]
        (tiff(&[(4, SampleType::U8), (0, SampleType::U8)]), true),
        #[cfg(feature = "tiff")]
        (tiff(&[(0, SampleType::U8), (1, SampleType::U8), (4, SampleType::U8)]), true),
    ] {
        assert_eq!(has_unretained_source_data(&bytes).unwrap(), multiple);
    }
    // A GIF whose blocks break off before the trailer after one frame may hide later frames:
    // the probe refuses it instead of reporting a still.
    let one = gif(1);
    assert!(has_unretained_source_data(&one[..one.len() - 1]).is_err(), "trailer cut off");
    let two = gif(2);
    let mut broken = gif(1);
    broken.pop();
    broken.push(0x99);
    broken.extend_from_slice(&two[two.len() - 10..]);
    assert!(has_unretained_source_data(&broken).is_err(), "junk block after the first frame");
    assert!(has_unretained_source_data(&two[..two.len() - 1]).unwrap(), "two frames seen, trailer cut off");
    let image = solid(COLOURS[0]);
    #[cfg(feature = "dds")]
    for mipmaps in [false, true] {
        let mut options = EncodeOptions::default();
        options.dds.mipmaps = mipmaps;
        let bytes = encode(&image, Format::Dds, &options).unwrap();
        assert_eq!(has_unretained_source_data(&bytes).unwrap(), mipmaps);
        if mipmaps {
            let mut flagless = bytes;
            let flags = u32::from_le_bytes(flagless[8..12].try_into().unwrap());
            flagless[8..12].copy_from_slice(&(flags & !0x0002_0000).to_le_bytes());
            decode(&flagless).unwrap();
            // Microsoft DDS_HEADER: readers cannot rely on DDSD_MIPMAPCOUNT being set.
            assert!(has_unretained_source_data(&flagless).unwrap());
        }
    }
    #[cfg(feature = "dpx")]
    let dpx = encode(&image, Format::Dpx, &Default::default()).unwrap();
    #[cfg(feature = "dpx")]
    for little in [false, true] {
        let mut bytes = dpx.clone();
        if little {
            bytes[..4].copy_from_slice(b"XPDS");
            for at in [4, 772, 776, 780, 808, 812] {
                bytes[at..at + 4].reverse();
            }
            for at in [768, 770, 804, 806] {
                bytes[at..at + 2].reverse();
            }
        }
        assert!(!has_unretained_source_data(&bytes).unwrap());
        for count in [2u16, 8] {
            bytes[770..772].copy_from_slice(&if little { count.to_le_bytes() } else { count.to_be_bytes() });
            assert!(has_unretained_source_data(&bytes).unwrap());
        }
        bytes[770..772].fill(0);
        assert!(has_unretained_source_data(&bytes).is_err());
        assert!(has_unretained_source_data(&bytes[..771]).is_err());
    }
    let one = encode(&image, Format::Ico, &Default::default()).unwrap();
    assert!(!has_unretained_source_data(&one).unwrap());
    let mut multiple = one[..6].to_vec();
    multiple[4..6].copy_from_slice(&2u16.to_le_bytes());
    let mut entry = one[6..22].to_vec();
    let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) + 16;
    entry[12..16].copy_from_slice(&offset.to_le_bytes());
    multiple.extend_from_slice(&entry);
    multiple.extend_from_slice(&entry);
    multiple.extend_from_slice(&one[22..]);
    decode(&multiple).unwrap();
    assert!(has_unretained_source_data(&multiple).unwrap());
    assert!(has_unretained_source_data(b"\x89PNG\r\n\x1a\n").is_err());
}

#[cfg(feature = "fits")]
/// FITS RGB planes form one image; other cubes and later image HDUs would be discarded.
#[test]
fn fits_additional_images_probe_distinguishes_color_planes_and_hdus() {
    let hdu = |primary: bool, axes: &[usize]| {
        let mut cards = vec![
            if primary { "SIMPLE  = T".to_string() } else { "XTENSION= 'IMAGE'".to_string() },
            "BITPIX  = 8".into(),
            format!("NAXIS   = {}", axes.len() + 2),
            "NAXIS1  = 1".into(),
            "NAXIS2  = 1".into(),
        ];
        cards.extend(axes.iter().enumerate().map(|(index, n)| format!("NAXIS{}  = {n}", index + 3)));
        cards.push("END".into());
        let mut bytes = Vec::new();
        for card in cards.drain(..) {
            bytes.extend_from_slice(format!("{card:<80}").as_bytes());
        }
        bytes.resize(bytes.len().div_ceil(2880) * 2880, b' ');
        bytes.extend((0..axes.iter().product::<usize>()).map(|i| i as u8 + 1));
        bytes.resize(bytes.len().div_ceil(2880) * 2880, 0);
        bytes
    };
    for (axes, multiple) in [(vec![1], false), (vec![2], true), (vec![3], false), (vec![4], true), (vec![1, 3], true), (vec![3, 1], false)] {
        let bytes = hdu(true, &axes);
        let image = decode(&bytes).unwrap();
        assert_eq!(image.warnings.iter().any(|w| matches!(w, DecodeWarning::MorePages { .. })), multiple);
        assert_eq!(has_unretained_source_data(&bytes).unwrap(), multiple);
    }
    let mut bytes = hdu(true, &[1]);
    bytes.extend(hdu(false, &[1]));
    decode(&bytes).unwrap();
    assert!(has_unretained_source_data(&bytes).unwrap());
    let mut incomplete = hdu(true, &[1]);
    incomplete.extend_from_slice(b"XTENSION= 'IMAGE'");
    assert!(has_unretained_source_data(&incomplete).is_err());
}

/// Tables and extension heaps are source data even though the flat image decoder skips them.
#[cfg(feature = "fits")]
#[test]
fn fits_source_probe_preserves_nonimage_payload_and_allows_empty_extensions() {
    let primary = encode(&solid(COLOURS[0]), Format::Fits, &Default::default()).unwrap();
    for (kind, rows, heap, unretained) in
        [("BINTABLE", 1, 0, true), ("TABLE", 1, 0, true), ("OTHER", 1, 0, true), ("BINTABLE", 0, 4, true), ("BINTABLE", 0, 0, false)]
    {
        let mut bytes = primary.clone();
        for card in [
            format!("XTENSION= '{kind}'"),
            "BITPIX  = 8".into(),
            "NAXIS   = 2".into(),
            "NAXIS1  = 4".into(),
            format!("NAXIS2  = {rows}"),
            format!("PCOUNT  = {heap}"),
            "GCOUNT  = 1".into(),
            "TFIELDS = 1".into(),
            "TTYPE1  = 'DATA'".into(),
            "TFORM1  = '4B'".into(),
            "END".into(),
        ] {
            bytes.extend_from_slice(format!("{card:<80}").as_bytes());
        }
        bytes.resize(bytes.len().div_ceil(2880) * 2880, b' ');
        bytes.extend(std::iter::repeat_n(0xa5, rows * 4 + heap));
        bytes.resize(bytes.len().div_ceil(2880) * 2880, 0);
        assert_eq!(decode(&bytes).unwrap().data(), decode(&primary).unwrap().data());
        assert_eq!(has_unretained_source_data(&bytes).unwrap(), unretained, "{kind} rows={rows} heap={heap}");
    }
    let mut heap = primary.clone();
    let end = heap.as_chunks::<80>().0.iter().position(|c| c.starts_with(b"END ")).unwrap() * 80;
    heap[end..end + 160].fill(b' ');
    heap[end..end + 11].copy_from_slice(b"PCOUNT  = 1");
    heap[end + 80..end + 83].copy_from_slice(b"END");
    heap[2880 + (W * H * 3) as usize] = 0xa5;
    decode(&heap).unwrap();
    assert!(has_unretained_source_data(&heap).unwrap());
    for data in [false, true] {
        let mut bytes = Vec::new();
        for card in ["SIMPLE  = T", "BITPIX  = 8", if data { "NAXIS   = 1" } else { "NAXIS   = 0" }, "NAXIS1  = 2", "END"] {
            bytes.extend_from_slice(format!("{card:<80}").as_bytes());
        }
        bytes.resize(2880, b' ');
        if data {
            bytes.extend_from_slice(&[0x11, 0x22]);
            bytes.resize(5760, 0);
        }
        let mut image = primary.clone();
        image[..80].fill(b' ');
        image[..17].copy_from_slice(b"XTENSION= 'IMAGE'");
        bytes.extend(image);
        decode(&bytes).unwrap();
        assert_eq!(has_unretained_source_data(&bytes).unwrap(), data, "empty primary versus skipped one-dimensional payload");
    }
}

// ---------------------------------------------------------------------------
// A PNG cut off inside its image data
// ---------------------------------------------------------------------------

const PNG_TRUNCATED: DecodeWarning = DecodeWarning::Truncated { format: Format::Png };

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut crc = flate2::Crc::new();
    crc.update(kind);
    crc.update(data);
    [&(data.len() as u32).to_be_bytes()[..], kind, data, &crc.sum().to_be_bytes()].concat()
}

/// A `side`×`side` PNG of colour type `color` at `depth` bits, `extra` chunks (PLTE, tRNS) before
/// its one IDAT of `zlib`.
fn png_file(side: u32, color: u8, depth: u8, extra: &[Vec<u8>], zlib: &[u8]) -> Vec<u8> {
    let ihdr = [&side.to_be_bytes()[..], &side.to_be_bytes(), &[depth, color, 0, 0, 0]].concat();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(png_chunk(b"IHDR", &ihdr));
    extra.iter().for_each(|c| out.extend_from_slice(c));
    out.extend(png_chunk(b"IDAT", zlib));
    out.extend(png_chunk(b"IEND", &[]));
    out
}

/// Rows of noise behind filter byte 0; palette indices stay below 4.
fn png_rows(side: u32, color: u8, depth: u8, seed: u64) -> Vec<Vec<u8>> {
    let channels = [1, 0, 3, 1, 2, 0, 4][usize::from(color)];
    let len = (side as usize * channels * usize::from(depth)).div_ceil(8);
    let mut rng = Rng::new(seed);
    (0..side).map(|_| std::iter::once(0).chain((0..len).map(|_| rng.next_u64() as u8 & if color == 3 { 3 } else { 0xFF })).collect()).collect()
}

fn zlib(raw: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(raw).unwrap();
    z.finish().unwrap()
}

/// Where the IDAT data starts, and how long it is.
fn idat(png: &[u8]) -> (usize, usize) {
    let i = png.windows(4).position(|w| w == b"IDAT").unwrap();
    (i + 4, u32::from_be_bytes(png[i - 4..i].try_into().unwrap()) as usize)
}

/// The first 4-entry palette colour is not black, so a fill that leaks index 0 shows.
fn plte() -> Vec<u8> {
    png_chunk(b"PLTE", &[200, 100, 50, 10, 20, 30, 40, 50, 60, 70, 80, 90])
}

#[test]
fn a_png_cut_off_in_its_image_data_keeps_its_rows_and_fills_the_rest() {
    let trns_gray = png_chunk(b"tRNS", &[0, 7]);
    let trns_index = png_chunk(b"tRNS", &[0, 128]);
    let cases = [
        ("gray8", 0, 8, vec![], ChannelLayout::Gray),
        ("gray1", 0, 1, vec![], ChannelLayout::Gray),
        ("gray8 tRNS", 0, 8, vec![trns_gray], ChannelLayout::GrayA),
        ("gray-alpha", 4, 8, vec![], ChannelLayout::GrayA),
        ("rgb8", 2, 8, vec![], ChannelLayout::Rgb),
        ("rgb16", 2, 16, vec![], ChannelLayout::Rgb),
        ("rgba8", 6, 8, vec![], ChannelLayout::Rgba),
        ("palette", 3, 8, vec![plte()], ChannelLayout::Rgb),
        ("palette tRNS", 3, 8, vec![plte(), trns_index], ChannelLayout::Rgba),
    ];
    for (name, color, depth, extra, layout) in cases {
        let whole = png_file(64, color, depth, &extra, &zlib(&png_rows(64, color, depth, 7).concat()));
        let full = decode(&whole).unwrap();
        assert_eq!((full.layout(), full.warnings.as_slice()), (layout, &[][..]), "{name}");
        let (at, len) = idat(&whole);
        let cut = decode(&whole[..at + len / 2]).unwrap();
        assert_eq!(cut.warnings, [PNG_TRUNCATED], "{name}");
        assert_eq!((cut.dimensions(), cut.layout(), cut.sample_type()), (full.dimensions(), layout, full.sample_type()), "{name}");
        let line = full.data().len() / 64;
        let (got, want): (Vec<_>, Vec<_>) = (cut.data().chunks(line).collect(), full.data().chunks(line).collect());
        let kept = got.iter().zip(&want).take_while(|(a, b)| a == b).count();
        assert!(kept > 0 && kept < 64, "{name}: {kept} rows kept");
        // Zero samples: opaque black without alpha, transparent with it (never palette entry 0).
        assert!(got[kept..].iter().all(|row| row.iter().all(|&v| v == 0)), "{name}: rows past the cut are filled");
    }
}

#[test]
fn damaged_png_image_data_stays_an_error() {
    // A bad filter byte on row 20, cut off well past it: damage, not truncation.
    let mut rows = png_rows(64, 0, 8, 3);
    let good = png_file(64, 0, 8, &[], &zlib(&rows.concat()));
    rows[20][0] = 9;
    let bad = png_file(64, 0, 8, &[], &zlib(&rows.concat()));
    let (at, len) = idat(&bad);
    assert_eq!(decode(&good[..at + len * 3 / 4]).unwrap().warnings, [PNG_TRUNCATED], "the same cut of good data decodes");
    assert!(decode(&bad[..at + len * 3 / 4]).is_err(), "a bad filter byte");

    // One whole row, then a filter byte and eight samples of the next, cut off inside a stored
    // block: a bad filter byte in the unfinished row is damage too.
    let rows = png_rows(64, 0, 8, 4);
    for (filter, cut_ok) in [(0, true), (9, false)] {
        let raw = [&rows[0][..], &[filter], &rows[1][1..9]].concat();
        let block = [&[0x78, 0x01, 0x00][..], &130u16.to_le_bytes(), &(!130u16).to_le_bytes(), &raw].concat();
        let png = png_file(64, 0, 8, &[], &[&block[..], &[0; 64]].concat());
        let (at, _) = idat(&png);
        let got = decode(&png[..at + block.len()]);
        assert_eq!(got.as_ref().ok().map(|img| img.warnings.clone()), cut_ok.then(|| vec![PNG_TRUNCATED]), "filter {filter} in the cut row");
    }

    // png holds back inflated output (here it stops at row 504 on some cuts), so it can stop rows
    // short of what a cut file holds: a bad filter byte in a row past the last one png delivered is
    // damage too.
    let mut rows: Vec<Vec<u8>> = (0..600).map(|_| [&[0][..], &[1; 64]].concat()).collect();
    rows[510][0] = 9;
    let bad_at = 510 * 65;
    for level in [1, 6, 9] {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(level));
        z.write_all(&rows.concat()).unwrap();
        let ihdr = [&64u32.to_be_bytes()[..], &600u32.to_be_bytes(), &[8, 0, 0, 0, 0]].concat();
        let idat_chunk = png_chunk(b"IDAT", &z.finish().unwrap());
        let bad = [&b"\x89PNG\r\n\x1a\n"[..], &png_chunk(b"IHDR", &ihdr), &idat_chunk, &png_chunk(b"IEND", &[])].concat();
        let (at, len) = idat(&bad);
        let mut errors = 0;
        for n in 1..len {
            let mut inflate = flate2::Decompress::new(true);
            let _ = inflate.decompress(&bad[at..at + n], &mut vec![0; 1 << 20], flate2::FlushDecompress::None);
            let holds_bad_row = inflate.total_out() > bad_at;
            match decode(&bad[..at + n]) {
                Ok(_) => assert!(!holds_bad_row, "level {level}, cut at {n}: the bad filter byte passed as truncation"),
                Err(_) => errors += 1,
            }
        }
        assert!(errors > 0 && errors < len - 1, "level {level}: {errors} of {} cuts fail", len - 1);
    }

    // Ten rows in a stored block, then a block of the reserved type, cut off after it.
    let rows = png_rows(64, 0, 8, 5);
    let raw = rows[..10].concat();
    let len16 = raw.len() as u16;
    let stored = [&[0x78, 0x01, 0x00][..], &len16.to_le_bytes(), &(!len16).to_le_bytes(), &raw].concat();
    let ok = png_file(64, 0, 8, &[], &[&stored[..], &[0; 64]].concat());
    let (at, _) = idat(&ok);
    assert_eq!(decode(&ok[..at + stored.len()]).unwrap().warnings, [PNG_TRUNCATED], "ten rows then the end of the file");
    let reserved = png_file(64, 0, 8, &[], &[&stored[..], &[0x07], &[0; 64]].concat());
    assert!(decode(&reserved[..at + stored.len() + 32]).is_err(), "a corrupt deflate stream");

    // Every row, then a block of the reserved type as the last byte the file holds: png holds that
    // byte back, but it is damage; the same file cut just before it is a clean cut after the rows.
    let raw = png_rows(64, 0, 8, 6).concat();
    let len16 = raw.len() as u16;
    let stored = [&[0x78, 0x01, 0x00][..], &len16.to_le_bytes(), &(!len16).to_le_bytes(), &raw].concat();
    let reserved = png_file(64, 0, 8, &[], &[&stored[..], &[0x07], &[0; 64]].concat());
    let (at, _) = idat(&reserved);
    assert_eq!(decode(&reserved[..at + stored.len()]).unwrap().warnings, [PNG_TRUNCATED], "cut right after the last row");
    assert!(decode(&reserved[..at + stored.len() + 1]).is_err(), "a corrupt deflate block after the last row");

    // Every row decodes, but the image data's CRC is wrong.
    let mut crc = png_file(64, 0, 8, &[], &zlib(&png_rows(64, 0, 8, 9).concat()));
    let (at, len) = idat(&crc);
    crc[at + len] ^= 1;
    assert!(decode(&crc).is_err(), "a bad IDAT CRC");
}

/// A very compressible image cut early holds far fewer IDAT bytes than the 1032:1 bound allows for the
/// whole image, yet still holds whole rows: the bound counts the chunk the file was cut in at its declared length.
#[test]
fn a_very_compressible_png_cut_early_keeps_its_rows() {
    let (w, h) = (1000u32, 800u32);
    let raw = [vec![0u8], vec![9u8; w as usize * 3]].concat().repeat(h as usize);
    let ihdr = [&w.to_be_bytes()[..], &h.to_be_bytes(), &[8, 2, 0, 0, 0]].concat();
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::Write::write_all(&mut z, &raw).unwrap();
    let whole = [&b"\x89PNG\r\n\x1a\n"[..], &png_chunk(b"IHDR", &ihdr), &png_chunk(b"IDAT", &z.finish().unwrap()), &png_chunk(b"IEND", &[])].concat();
    let (at, len) = idat(&whole);
    let cut = &whole[..at + len / 10];
    assert!(len / 10 < w as usize * h as usize * 3 / 1032, "the cut data alone is below the inflate bound");
    let img = decode(cut).unwrap();
    assert_eq!((img.dimensions(), img.warnings.as_slice()), ((w, h), &[PNG_TRUNCATED][..]));
    assert_eq!(&img.data()[..3], &[9, 9, 9]);
    assert!(img.data().ends_with(&[0, 0, 0]));
}

/// The chunk header of a cut file declares the whole image data, which lifts the inflate bound; the few rows the
/// held bytes decode to must still be in proportion to the image they are asked to fill.
#[test]
fn a_tiny_png_cut_early_does_not_fill_a_huge_image() {
    let side = 8192u32;
    let raw = vec![0u8; (side as usize + 1) * side as usize];
    let whole = png_file(side, 0, 8, &[], &zlib(&raw));
    let (at, _) = idat(&whole);
    assert!(decode(&whole[..at + 200]).is_err(), "a few hundred bytes must not make an 8192-row image");
}

#[test]
fn a_png_cut_off_before_its_first_row_stays_an_error() {
    let whole = png_file(64, 2, 8, &[], &zlib(&png_rows(64, 2, 8, 1).concat()));
    let (at, _) = idat(&whole);
    assert!(decode(&whole[..at]).is_err(), "cut right after the IDAT tag");
    assert!(decode(&whole[..at + 8]).is_err(), "less than one row of data");
}

#[test]
fn every_prefix_of_a_png_decodes_or_errors() {
    for (color, depth, extra) in [(0, 1, vec![]), (2, 16, vec![]), (6, 8, vec![]), (3, 8, vec![plte(), png_chunk(b"tRNS", &[0])])] {
        let whole = png_file(8, color, depth, &extra, &zlib(&png_rows(8, color, depth, 11).concat()));
        let full = decode(&whole).unwrap();
        for n in 0..whole.len() {
            if let Ok(img) = decode_as(Format::Png, &whole[..n]) {
                assert_eq!(img.dimensions(), full.dimensions(), "colour {color}, {n} bytes");
                assert!(img.warnings == [PNG_TRUNCATED] || img.data() == full.data(), "colour {color}, {n} bytes: silently different pixels");
            }
        }
    }
}

#[test]
fn a_cut_off_png_decoded_in_steps_fills_its_missing_rows_a_step_at_a_time() {
    let whole = png_file(64, 0, 8, &[], &zlib(&png_rows(64, 0, 8, 13).concat()));
    let (at, len) = idat(&whole);
    let cut = &whole[..at + len / 2];
    let once = decode(cut).unwrap();
    let mut rows = PngDecodeRows::new(cut, &Limits::default()).unwrap();
    let mut steps = 0;
    let stepped = loop {
        steps += 1;
        if let Some(img) = rows.step(&mut || false).unwrap() {
            break img;
        }
        assert!(steps < 1000, "the decoder never finished");
    };
    // A caller that yields after every row gets every row in its own step, the filled ones too.
    assert!(steps >= 64, "{steps} steps for 64 rows");
    assert_eq!((stepped.data(), stepped.warnings.as_slice()), (once.data(), &[PNG_TRUNCATED][..]));
}

#[test]
fn checking_a_large_cut_off_png_never_blocks_a_step() {
    // The check of the data png didn't deliver inflates the image data again from its start: a
    // caller that yields after every step gets it spread over steps, never a MiB of it in one.
    let side = 2048;
    let whole = png_file(side, 0, 8, &[], &zlib(&png_rows(side, 0, 8, 17).concat()));
    let (at, len) = idat(&whole);
    let cut = &whole[..at + len * 9 / 10];
    let mut inflate = flate2::Decompress::new(true);
    let _ = inflate.decompress(&cut[at..], &mut vec![0; 8 << 20], flate2::FlushDecompress::None);
    let mut rows = PngDecodeRows::new(cut, &Limits::default()).unwrap();
    let mut steps = 0u64;
    let img = loop {
        steps += 1;
        if let Some(img) = rows.step(&mut || false).unwrap() {
            break img;
        }
    };
    assert_eq!(img.warnings, [PNG_TRUNCATED]);
    let checked = inflate.total_out();
    assert!(steps - u64::from(side) >= checked / (1 << 20), "{steps} steps for {side} rows and {checked} bytes to check");
}
