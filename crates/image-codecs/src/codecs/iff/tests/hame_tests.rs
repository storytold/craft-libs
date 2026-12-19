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
    // 402 screen positions also exercise padding. Reverse the order of all 16 pens.
    let palette: [[u8; 3]; 16] = std::array::from_fn(|i| {
        let v = 15 - i as u8;
        [(v >> 3) * 224, ((v >> 2) & 1) * 224, ((v >> 1) & 1) * 224 + (v & 1) * 16]
    });
    let mut body = Vec::new();
    for row in rows {
        for p in 0..4 {
            let mut plane = [0u8; 52];
            for x in 0..402 {
                let pair = row.get(x / 2).copied().unwrap_or(1);
                let pen = if x % 2 == 0 { pair >> 4 } else { pair & 15 };
                plane[x / 8] |= ((!pen >> p) & 1) << (7 - x % 8);
            }
            if compressed { pack_byte_run1(&plane, &mut body) } else { body.extend_from_slice(&plane) }
        }
    }
    let mut b = ilbm(402, rows.len() as u16, 4, &palette, compressed.into(), &body);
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
    let limits = Limits { max_alloc: 201 * 3, ..Limits::default() };
    assert!(matches!(decode(&b, &limits), Err(CodecError::LimitExceeded(_))));
}
