use craft_image_codecs::esm::{Pixels, decode};
use craft_image_codecs::{CodecError, Limits};

fn picture(width: u16, height: u16, depth: u16, components: u16, raster: &[u8]) -> Vec<u8> {
    let mut b = b"TMS\0".to_vec();
    for word in [812, width, height, depth, components, 8, 8, 8, 0, 4, 72, 96, height, 1, height, 0] {
        b.extend(word.to_be_bytes());
    }
    b.resize(812, 0);
    b.extend_from_slice(raster);
    b
}

#[test]
fn monochrome_restarts_each_row_and_discards_only_padding() {
    let mut b = picture(9, 2, 1, 1, &[0x80, 0x7f, 0x01, 0x80]);
    for first in [1u8, 0] {
        b[31] = first;
        b[33] = first + 1;
        let p = decode(&b, Limits::default()).unwrap();
        assert_eq!((p.width, p.height), (9, 2));
        let Pixels::Monochrome(bits) = p.pixels else { panic!("expected monochrome") };
        assert_eq!(bits, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1]);
    }
}

#[test]
fn indexed_pixels_retain_unused_colors_and_all_three_tables() {
    let mut b = picture(2, 1, 8, 3, &[255, 5]);
    b[36 + 255] = 3;
    b[292 + 255] = 7;
    b[548 + 255] = 11;
    b[548 + 42] = 227;
    for components in [3, 1, 2] {
        b[13] = components;
        if components == 2 {
            b[14..20].fill(0);
        }
        let p = decode(&b, Limits::default()).unwrap();
        assert_eq!(p.header, &b[..812]);
        let Pixels::Indexed { indices, red, green, blue } = p.pixels else { panic!("expected indexed pixels") };
        assert_eq!(indices, [255, 5]);
        let i = usize::from(indices[0]);
        assert_eq!([red[i], green[i], blue[i]], [3, 7, 11]);
        assert_eq!(blue[42], 227);
    }
}

#[test]
fn limits_cover_expanded_bits_and_complete_rgb_triples() {
    for (b, size) in [(picture(2, 1, 1, 1, &[0x80]), 2), (picture(2, 1, 8, 3, &[3, 4]), 2), (picture(2, 1, 24, 3, &[3, 4, 5, 7, 8, 9]), 6)] {
        let limits = Limits { max_alloc: size, ..Limits::default() };
        let p = decode(&b, limits).unwrap();
        if size == 6 {
            assert!(matches!(p.pixels, Pixels::Rgb([3, 4, 5, 7, 8, 9])));
        }
        for smaller in [Limits { max_alloc: size - 1, ..limits }, Limits { max_pixels: 1, ..limits }] {
            assert!(matches!(decode(&b, smaller), Err(CodecError::LimitExceeded(_))));
        }
    }
}

#[test]
fn partial_lines_masks_and_inconsistent_channels_are_rejected() {
    for (depth, components) in [(1, 1), (8, 1), (8, 3), (24, 3)] {
        let mut b = picture(1, 1, depth, components, if depth == 24 { &[1, 2, 3] } else { &[1] });
        b[14..20].fill(0);
        assert!(decode(&b, Limits::default()).is_ok());
        for pos in [0, 5, 7, 9, 11, 13, 15, 17, 19, 21, 23, 29, 31, 33, 35] {
            let mut bad = b.clone();
            bad[pos] ^= if pos == 13 { 0x80 } else { 1 };
            assert!(decode(&bad, Limits::default()).is_err(), "word at byte {pos}");
        }
        assert!(decode(&b[..b.len() - 1], Limits::default()).is_err());
        b.push(0);
        assert!(decode(&b, Limits::default()).is_err());
    }
}

#[test]
fn damaged_esm_never_panics() {
    let b = picture(3, 2, 8, 3, &[0, 1, 2, 3, 4, 5]);
    craft_media_testkit::hostile::hammer("Enhanced Simplex", &b, 10_000, |data| {
        let _ = decode(data, Limits::default());
    });
}
