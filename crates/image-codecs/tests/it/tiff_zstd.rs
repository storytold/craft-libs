//! TIFF files compressed with Zstandard.

use crate::common::tiffgen::*;
use craft_image_codecs::{ChannelLayout, DecodeWarning, SampleType, decode};
use ruzstd::encoding::{CompressionLevel, compress_to_vec};

const W: usize = 37;
const H: usize = 29;

/// 16-bit RGB pixels, no two rows alike.
fn pixels() -> Vec<u16> {
    (0..W * H * 3).map(|i| (i * i * 31 + i * 977) as u16).collect()
}

/// Each row of a strip or tile as the differences between neighbours, `spp` samples apart
/// (Predictor 2), in the file's byte order and compressed.
fn pack(chunk: &[u8], row: usize, spp: usize, little: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for row in chunk.chunks(row * 2) {
        let px: Vec<u16> = row.as_chunks::<2>().0.iter().map(|&b| u16::from_ne_bytes(b)).collect();
        let left = |i: usize| if i < spp { 0 } else { px[i - spp] };
        out.extend(u16s(&(0..px.len()).map(|i| px[i].wrapping_sub(left(i))).collect::<Vec<_>>(), little));
    }
    compress_to_vec(&out[..], CompressionLevel::Fastest)
}

/// The compressed picture: `(tiled, planar, rows)`.
fn file((tiled, planar, rows): (bool, bool, usize), little: bool, big: bool) -> Built {
    let px: Vec<u8> = pixels().iter().flat_map(|v| v.to_ne_bytes()).collect();
    let chunks = match (tiled, planar) {
        (true, _) => tile_split(&px, W, H, 3, 2, 16, 16, planar),
        (false, true) => planar_strips(&px, W, H, 3, 2, rows),
        (false, false) => px.chunks(W * 6 * rows).map(<[u8]>::to_vec).collect(),
    };
    let spp = if planar { 1 } else { 3 };
    let row = if tiled { 16 } else { W } * spp;
    let chunks = chunks.iter().map(|c| pack(c, row, spp, little)).collect();
    let mut dir = Dir { entries: base(W as u32, H as u32, 16, 3, 2), chunks, tiled };
    dir.entries.retain(|e| e.0 != 259);
    dir = dir.tag(259, SHORT, &[50000]).tag(317, SHORT, &[2]).tag(284, SHORT, &[if planar { 2 } else { 1 }]);
    dir = if tiled { dir.tag(322, LONG, &[16]).tag(323, LONG, &[16]) } else { dir.tag(278, LONG, &[rows as u64]) };
    build(little, big, &[dir], &[0])
}

#[test]
fn a_zstandard_file_opens_with_its_pixels() {
    for storage in [(false, false, 8), (false, false, H), (false, true, 8), (true, false, 0), (true, true, 0)] {
        for (little, big) in [(true, false), (false, false), (true, true), (false, true)] {
            let case = format!("{storage:?} little {little} big {big}");
            let image = decode(&file(storage, little, big).bytes).unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!((image.layout(), image.sample_type()), (ChannelLayout::Rgb, SampleType::U16), "{case}");
            let samples: Vec<u16> = image.data().as_chunks::<2>().0.iter().map(|&b| u16::from_ne_bytes(b)).collect();
            assert!(samples == pixels(), "{case}");
        }
    }
}

#[test]
fn a_damaged_zstandard_file_keeps_what_it_has() {
    let whole = file((false, false, 8), true, false);
    // The offset of the last strip is past the end: the rest of the picture is there.
    let mut cut = file((false, false, 8), true, false);
    let past = cut.bytes.len() as u64;
    patch_value(&mut cut, true, false, 0, 273, 3, past);
    let image = decode(&cut.bytes).unwrap();
    assert!(image.warnings.contains(&DecodeWarning::Truncated { format: craft_image_codecs::Format::Tiff }));
    let kept = W * 6 * 24;
    assert_eq!(image.data()[..kept], decode(&whole.bytes).unwrap().data()[..kept]);

    // The same for a last strip that starts inside the file and is cut off, in its first bytes or later.
    for len in [3, 12, 60] {
        let mut cut = file((false, false, 8), true, false);
        patch_value(&mut cut, true, false, 0, 279, 3, len);
        let image = decode(&cut.bytes).unwrap_or_else(|e| panic!("{len} bytes: {e}"));
        assert!(image.warnings.contains(&DecodeWarning::Truncated { format: craft_image_codecs::Format::Tiff }), "{len} bytes");
        assert_eq!(image.data()[..kept], decode(&whole.bytes).unwrap().data()[..kept], "{len} bytes");
    }

    // Any broken byte is an error or other pixels.
    for at in whole.chunk_at[0].iter().flat_map(|&at| at..at + 24) {
        for flip in [0x01, 0x80, 0xff] {
            let mut bytes = whole.bytes.clone();
            bytes[at as usize] ^= flip;
            let _ = decode(&bytes);
        }
    }
    // A strip that unpacks to far more than the picture has is refused.
    let bomb = compress_to_vec(&vec![0u8; 64 << 20][..], CompressionLevel::Fastest);
    // So is one that does it in the only block of its frame: 128 KiB of zeros.
    let one_block = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x38, 0x03, 0x00, 0x10, 0x00];
    for strip in [bomb, one_block] {
        let mut dir = strips(8, 8, 8, 1, 1, 8, &[0; 64]);
        dir.entries.retain(|e| e.0 != 259);
        dir.chunks = vec![strip];
        assert!(decode(&build(true, false, &[dir.tag(259, SHORT, &[50000])], &[0]).bytes).is_err());
    }
}
