//! Original generated HAM-E screens. Assemble plane words independently of the decoder.
use super::*;

fn control(mode: u8, bias: u8) -> Vec<u8> {
    let mut line = vec![0xa2, 0xf5, 0x84, 0xdc, 0x6d, 0xb0, 0x7f, mode];
    for i in 0..64 {
        line.extend_from_slice(&[bias + i, 99 - i, i * 3]);
    }
    line
}

fn screen(rows: &[Vec<u8>], interlace: bool, compressed: bool) -> Vec<u8> {
    bitmap(rows, interlace, compressed, 402, 0)
}

fn bitmap(rows: &[Vec<u8>], interlace: bool, compressed: bool, width: u16, masking: u8) -> Vec<u8> {
    // Reverse the order of all 16 pens. Widths such as 402 exercise padding.
    let palette: [[u8; 3]; 16] = std::array::from_fn(|i| {
        let v = 15 - i as u8;
        [(v >> 3) * 224, ((v >> 2) & 1) * 224, ((v >> 1) & 1) * 224 + (v & 1) * 16]
    });
    let mut body = Vec::new();
    for row in rows {
        for p in 0..4 + u8::from(masking == 1) {
            let mut plane = vec![0u8; usize::from(width).div_ceil(16) * 2];
            for x in 0..usize::from(width) {
                let pair = row.get(x / 2).copied().unwrap_or(1);
                let pen = if x % 2 == 0 { pair >> 4 } else { pair & 15 };
                let bit = if p == 4 { u8::from(x != 0) } else { (!pen >> p) & 1 };
                plane[x / 8] |= bit << (7 - x % 8);
            }
            if compressed { pack_byte_run1(&plane, &mut body) } else { body.extend_from_slice(&plane) }
        }
    }
    let mut b = ilbm(width, rows.len() as u16, 4, &palette, compressed.into(), &body);
    b[29] = masking;
    b[33] = 5; // First pen of the trigger, transparent for masking 2.
    let mode = if interlace { 0x8004u32 } else { 0x8000 };
    push_chunk(&mut b, b"CAMG", &mode.to_be_bytes()).unwrap();
    let len = b.len() as u32 - 8;
    b[4..8].copy_from_slice(&len.to_be_bytes());
    b
}

#[test]
fn register_indices_include_held_mode_commands_and_alternate_field_palettes() {
    let mut rows: Vec<_> = (0..8).map(|i| control(0x14, i * 20)).collect();
    rows.extend([vec![60, 127, 128, 255], vec![60, 127, 128, 255]]);
    let b = screen(&rows, true, true);
    assert!(crate::is_iff_hame(&b));
    let img = crate::decode(&b).unwrap();
    assert_eq!(img.dimensions(), (201, 2));
    assert_eq!(&img.data()[..12], &[60, 39, 180, 103, 36, 189, 80, 99, 0, 183, 36, 189]);
    assert_eq!(&img.data()[201 * 3..201 * 3 + 12], &[80, 39, 180, 123, 36, 189, 100, 99, 0, 203, 36, 189]);
}

#[test]
fn bank_switch_holds_rgb_and_each_row_starts_with_black_and_bank_zero() {
    let rows = [control(0x18, 0), control(0x18, 64), vec![1, 61, 2, 127, 128, 194], vec![65, 1, 0]];
    let b = screen(&rows, false, false);
    assert!(crate::is_iff_hame(&b));
    let img = crate::decode(&b).unwrap();
    assert_eq!(&img.data()[..18], &[1, 98, 3, 1, 98, 3, 66, 97, 6, 66, 97, 252, 0, 97, 252, 0, 8, 252]);
    assert_eq!(&img.data()[201 * 3..201 * 3 + 9], &[0, 0, 4, 1, 98, 3, 0, 99, 0]);
}

#[test]
fn ordinary_four_plane_screens_keep_their_palette_and_size() {
    let mut near = control(0x14, 0);
    near[5] ^= 1;
    let b = screen(&[near, vec![1]], false, true);
    assert!(!crate::is_iff_hame(&b));
    let img = crate::decode(&b).unwrap();
    assert_eq!(img.dimensions(), (402, 2));
    assert_eq!(&img.data()[..6], &[224, 0, 224, 0, 0, 224]);
}

#[test]
fn a_marker_alone_cannot_displace_an_ordinary_bitmap() {
    let rows = [control(0x14, 0), vec![1]];
    for compressed in [false, true] {
        for (width, masking) in [(398, 0), (401, 0), (402, 1), (402, 2)] {
            let b = bitmap(&rows, false, compressed, width, masking);
            let image = crate::decode(&b).unwrap();
            assert!(!crate::is_iff_hame(&b));
            assert_eq!(image.dimensions(), (u32::from(width), 2));
            if masking == 0 {
                assert_eq!(&image.data()[..6], &[224, 0, 224, 0, 0, 224]);
            } else {
                assert_eq!(&image.data()[..8], &[224, 0, 224, 0, 0, 0, 224, 255]);
            }
        }
        let exact = bitmap(&rows, false, compressed, 400, 0);
        assert!(crate::is_iff_hame(&exact));
        assert_eq!(crate::decode(&exact).unwrap().dimensions(), (200, 1));
    }
}

#[test]
fn only_documented_high_resolution_viewports_select_recovery() {
    for compressed in [false, true] {
        let mut b = screen(&[control(0x14, 0), vec![1]], false, compressed);
        let mode = b.windows(4).position(|id| id == b"CAMG").unwrap() + 8;
        for flags in [0u32, 4, 0x8020, 0x8024, 0x8400, 0x0002_9020, 0x0003_9000] {
            b[mode..mode + 4].copy_from_slice(&flags.to_be_bytes());
            let image = crate::decode(&b).unwrap();
            assert!(!crate::is_iff_hame(&b));
            assert_eq!(image.dimensions(), (402, 2));
            assert_eq!(&image.data()[..6], &[224, 0, 224, 0, 0, 224]);
        }
        for flags in [0x8000u32, 0x0001_9000, 0x0002_9000] {
            b[mode..mode + 4].copy_from_slice(&flags.to_be_bytes());
            assert!(crate::is_iff_hame(&b));
            assert_eq!(crate::decode(&b).unwrap().dimensions(), (201, 1));
        }
    }
}

#[test]
fn the_stored_bitmap_is_available_even_with_a_complete_trigger() {
    for compressed in [false, true] {
        let rows = [control(0x14, 0), vec![1]];
        for n in 1..=2 {
            let b = screen(&rows[..n], false, compressed);
            assert!(crate::is_iff_hame(&b));
            if n == 1 {
                assert!(crate::decode(&b).is_err()); // No picture below the control line.
            } else {
                assert_eq!(crate::decode(&b).unwrap().dimensions(), (201, 1));
            }
            let mut opts = crate::DecodeOptions::default();
            let image = crate::decode_iff_bitmap(&b, &opts).unwrap();
            assert_eq!(image.dimensions(), (402, n as u32));
            assert_eq!(&image.data()[..6], &[224, 0, 224, 0, 0, 224]);
            opts.limits.max_alloc = 401 * 3;
            assert!(matches!(crate::decode_iff_bitmap(&b, &opts), Err(CodecError::LimitExceeded(_))));
            assert!(crate::decode_iff_bitmap(&b[..60], &crate::DecodeOptions::default()).is_err());
        }
    }
}

#[test]
fn paired_palettes_can_colour_an_odd_number_of_picture_lines() {
    let b = screen(&[control(0x14, 0), control(0x14, 20), vec![1], vec![1], vec![1]], true, false);
    let image = crate::decode(&b).unwrap();
    assert_eq!(image.dimensions(), (201, 3));
    let rows = image.data().as_chunks::<{ 201 * 3 }>().0;
    assert_ne!(rows[0], rows[1]);
    assert_eq!(rows[0], rows[2]);
}

#[test]
fn incomplete_banks_and_mid_picture_triggers_do_not_invent_pixels() {
    let reg = control(0x14, 0);
    let ham = control(0x18, 0);
    for (rows, lace) in [
        (vec![reg.clone()], false),
        (vec![reg.clone(), vec![1], vec![2]], true),
        (vec![reg.clone(), vec![64]], false),
        (vec![ham.clone(), vec![61, 1]], false),
        (vec![reg.clone(), ham, vec![1]], false),
        (vec![reg.clone(), vec![1], reg.clone()], false),
    ] {
        let b = screen(&rows, lace, false);
        assert!(crate::is_iff_hame(&b));
        assert!(crate::decode(&b).is_err());
    }
}

#[test]
fn truncated_and_oversized_carriers_fail_before_reconstruction() {
    let b = screen(&[control(0x14, 0), vec![1]], false, true);
    for end in 0..b.len() - 12 {
        let _ = crate::is_iff_hame(&b[..end]);
    }
    let mut truncated = b.clone();
    let body = truncated.windows(4).position(|w| w == b"BODY").unwrap();
    truncated.truncate(body + 10);
    assert!(!crate::is_iff_hame(&truncated));
    assert!(crate::decode(&truncated).is_err());
    let mut outside = b.clone();
    outside[4..8].copy_from_slice(&(body as u32 + 2).to_be_bytes());
    assert!(crate::decode(&outside).is_err());
    let limits = Limits { max_alloc: 201 * 3 - 1, ..Limits::default() };
    assert!(matches!(decode(&b, &limits), Err(CodecError::LimitExceeded(_))));
}

#[test]
fn hame_checks_the_stored_planes_and_the_recovered_pixels_separately() {
    for compressed in [false, true] {
        let b = screen(&[control(0x14, 0), vec![1]], false, compressed);
        let limits = Limits::new(201, 1, 201, 603);
        let opts = crate::DecodeOptions { limits, ..Default::default() };
        assert_eq!(crate::decode_with(&b, &opts).unwrap().dimensions(), (201, 1));
        let bytes_only = Limits { max_alloc: 603, ..Limits::default() };
        assert_eq!(decode(&b, &bytes_only).unwrap().dimensions(), (201, 1));
        assert!(matches!(crate::decode_iff_bitmap(&b, &opts), Err(CodecError::LimitExceeded(_))));
        for small in [Limits { max_width: 200, ..limits }, Limits { max_pixels: 200, ..limits }, Limits { max_alloc: 602, ..limits }] {
            assert!(matches!(decode(&b, &small), Err(CodecError::LimitExceeded(_))));
        }
        let ordinary = screen(&[vec![1], vec![1]], false, compressed);
        assert!(matches!(decode(&ordinary, &limits), Err(CodecError::LimitExceeded(_))));
        let taller = screen(&[control(0x14, 0), vec![1], vec![1]], false, compressed);
        let one_line = Limits { max_height: 1, ..Limits::default() };
        assert!(matches!(decode(&taller, &one_line), Err(CodecError::LimitExceeded(_))));

        // Four palette rows plus one picture row need 5 * 4 * 52 stored bytes.
        let mut rows = vec![control(0x14, 0); 4];
        rows.push(vec![1]);
        let b = screen(&rows, false, compressed);
        assert!(matches!(decode(&b, &Limits { max_alloc: 1039, ..limits }), Err(CodecError::LimitExceeded(_))));
        assert_eq!(decode(&b, &Limits { max_alloc: 1040, ..limits }).unwrap().dimensions(), (201, 1));
    }
}
