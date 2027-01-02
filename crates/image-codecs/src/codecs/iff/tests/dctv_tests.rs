//! Original signal fixtures. A flat sample of 128 gives neutral grey. A
//! single pulse in a known phase lets us check the delay without an image file.
use super::{ilbm, pack_byte_run1};
use crate::{CodecError, Limits, decode, is_iff_dctv};

const WIDTH: usize = 256;

fn picture(depth: u8, fields: usize, compressed: bool, swap: u8) -> Vec<u8> {
    let mut palette = vec![[0; 3]; 1 << depth];
    for code in 0..1u8 << depth {
        let pen = code << (4 - depth);
        palette[usize::from(code ^ swap)] = [(pen & 4) << 5, (pen & 1) << 7, ((pen & 2) << 6) | ((pen & 8) << 1)];
    }
    let mut body = Vec::new();
    for y in 0..(4 * fields) {
        let mut row = [0u8; WIDTH];
        if y < fields {
            for (x, p) in row.iter_mut().enumerate() {
                if super::bit_at(&super::dctv::SYNC, 0, x) {
                    *p = 8;
                }
            }
        } else {
            let shift = (y / fields - 1) % 2;
            for pair in row[shift..].as_chunks_mut::<2>().0 {
                pair[0] = 8;
            }
            // An isolated red-difference pulse in the first field only.
            if y == fields {
                row[48..50].copy_from_slice(&[10, 8]);
            }
            // The following blue line has its own, spatially separate pulse.
            if y == 2 * fields {
                row[81..83].copy_from_slice(&[10, 8]);
            }
        }
        for plane in 0..depth {
            let mut bits = [0; WIDTH / 8];
            for (x, pen) in row.iter().enumerate() {
                let index = (pen >> (4 - depth)) ^ swap;
                bits[x / 8] |= ((index >> plane) & 1) << (7 - x % 8);
            }
            if compressed {
                pack_byte_run1(&bits, &mut body);
            } else {
                body.extend_from_slice(&bits);
            }
        }
    }
    ilbm(WIDTH as u16, (4 * fields) as u16, depth, &palette, u8::from(compressed), &body)
}

#[test]
fn a_pulse_colours_the_current_and_next_line_of_its_field_only() {
    let b = picture(4, 2, false, 0);
    assert!(is_iff_dctv(&b));
    let img = decode(&b).unwrap();
    assert_eq!(img.dimensions(), (256, 6));
    let pixel = |x: usize, y: usize| &img.data()[(y * WIDTH + x) * 3..(y * WIDTH + x + 1) * 3];
    // At sample 25 the mean of 200 and 128 is 164, making Y = 160.
    // Two differences of -72 give -36 red, with no prior blue line.
    assert_eq!(pixel(50, 0), [160 - 65, 160 + 33, 160]);
    assert_eq!(pixel(50, 1), [102; 3]);
    assert_eq!(pixel(51, 2), [102 - 65, 102 + 33, 102]);
    assert_eq!(pixel(52, 2), pixel(51, 2));
    assert_eq!(pixel(51, 4), [102; 3]);
    assert_eq!(pixel(83, 2), [160, 160 - 22, 255]);
    assert_eq!(pixel(82, 4), [102, 102 - 22, 102 + 116]);
    assert_eq!(pixel(0, 2), [0; 3]);
    assert_eq!(pixel(255, 2), [0, 0, 103]);
}

#[test]
fn compressed_remapped_pens_and_noninterlaced_rows() {
    for depth in 2..=4 {
        let b = picture(depth, 1, true, 1);
        assert!(is_iff_dctv(&b));
        let image = decode(&b).unwrap();
        assert_eq!(image.dimensions(), (256, 6));
        assert_eq!(image.data(), decode(&picture(depth, 1, false, 0)).unwrap().data());
        for rows in image.data().as_chunks::<{ WIDTH * 6 }>().0 {
            assert_eq!(&rows[..WIDTH * 3], &rows[WIDTH * 3..]);
        }
        assert_eq!(&image.data()[24..27], &[102; 3]);
    }
}

#[test]
fn a_near_match_remains_an_ordinary_palette_image() {
    let mut b = picture(4, 1, false, 0);
    let offset = b.windows(4).position(|s| s == b"BODY").unwrap() + 8;
    b[offset + 4 * WIDTH / 8 - 1] ^= 1;
    assert!(!is_iff_dctv(&b));
    let image = decode(&b).unwrap();
    assert_eq!(image.dimensions(), (256, 4));
    assert_eq!(&image.data()[WIDTH * 3..WIDTH * 3 + 3], &[0, 0, 16]);
}

// A two-plane screen alternating indices 0 and 2 according to the raw sync bits.
fn raw_sync_body() -> [u8; 4 * WIDTH / 8] {
    let mut body = [0; 4 * WIDTH / 8];
    body[WIDTH / 8..2 * WIDTH / 8].copy_from_slice(&super::dctv::SYNC);
    body
}

#[test]
fn raw_sync_without_a_palette_keeps_the_grey_ramp() {
    let mut b = ilbm(WIDTH as u16, 2, 2, &[], 0, &raw_sync_body());
    // Omit CMAP altogether by labelling the empty chunk as padding.
    let pos = b.windows(4).position(|s| s == b"CMAP").unwrap();
    b[pos..pos + 4].copy_from_slice(b"JUNK");
    assert!(!is_iff_dctv(&b));
    let image = decode(&b).unwrap();
    assert_eq!(image.dimensions(), (256, 2));
    for (x, pixel) in image.data().as_chunks::<3>().0.iter().enumerate() {
        let high = x < WIDTH && super::bit_at(&super::dctv::SYNC, 0, x);
        assert_eq!(*pixel, [if high { 170 } else { 0 }; 3]);
    }
}

#[test]
fn a_short_palette_must_define_the_entire_control_line() {
    let body = raw_sync_body();
    let palette = [[40, 0, 0], [0; 3], [0, 0, 0x10]];
    let ordinary = ilbm(WIDTH as u16, 2, 2, &palette[..1], 0, &body);
    let image = decode(&ordinary).unwrap();
    assert!(!is_iff_dctv(&ordinary));
    for (x, pixel) in image.data().as_chunks::<3>().0[..WIDTH].iter().enumerate() {
        assert_eq!(*pixel, if super::bit_at(&super::dctv::SYNC, 0, x) { [0; 3] } else { palette[0] });
    }

    // The control line now has both its colours, but the picture still lacks pen 3.
    let signed = ilbm(WIDTH as u16, 2, 2, &palette, 0, &body);
    assert!(is_iff_dctv(&signed));
    assert!(matches!(decode(&signed), Err(CodecError::Malformed { .. })));
}

#[test]
fn a_missing_colour_cannot_supply_the_zero_bits_of_sync() {
    let mut body = raw_sync_body();
    // Swap indices 0 and 2. Treating the missing entry as black would fake a match.
    for byte in &mut body[WIDTH / 8..2 * WIDTH / 8] {
        *byte = !*byte;
    }
    let b = ilbm(WIDTH as u16, 2, 2, &[[0, 0, 0x10]], 0, &body);
    assert!(!is_iff_dctv(&b));
    assert!(decode(&b).is_ok());
}

#[test]
fn expanded_picture_obeys_limits_and_incomplete_input_fails() {
    let mut b = picture(3, 1, true, 0);
    for limits in [Limits::new(256, 5, 2000, 8192), Limits::new(256, 6, 1535, 8192), Limits::new(256, 6, 1536, 4607)] {
        assert!(matches!(super::decode(&b, &limits), Err(CodecError::LimitExceeded(_))));
    }
    for cut in 0..b.len() {
        if cut + 1 < b.len() {
            assert!(!is_iff_dctv(&b[..cut]));
        }
        assert!(decode(&b[..cut]).is_err());
    }
    b[29] = 2;
    assert!(matches!(decode(&b), Err(CodecError::Unsupported { .. })));
    b[29] = 0;
    b[23] = 1; // only the control line
    assert!(matches!(decode(&b), Err(CodecError::Malformed { .. })));
}

#[test]
fn signed_bitmap_must_fit_the_form_and_agree_with_its_viewport() {
    let mut b = picture(4, 2, false, 0);
    let short = (b.len() - 10) as u32;
    b[4..8].copy_from_slice(&short.to_be_bytes());
    assert!(matches!(decode(&b), Err(CodecError::Malformed { .. })));
    b.extend_from_slice(b"CAMG\0\0\0\x04\0\0\x80\0");
    let size = (b.len() - 8) as u32;
    b[4..8].copy_from_slice(&size.to_be_bytes());
    assert!(matches!(decode(&b), Err(CodecError::Malformed { .. })));
    *b.last_mut().unwrap() = 4;
    assert!(decode(&b).is_ok());
}
