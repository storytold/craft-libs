use super::*;

fn input(address: u16, n: usize) -> Vec<u8> {
    let mut src = address.to_le_bytes().to_vec();
    src.resize(n + 2, 0);
    src
}
fn check(src: &[u8], read: impl Fn(&[u8], Limits) -> Result<Picture, CodecError> + Send + Sync + 'static) -> Result<Picture, CodecError> {
    let p = read(src, Limits::default())?;
    let n = p.width * p.height;
    assert_eq!(p.indices.len(), n as usize);
    assert!(read(src, Limits::new(p.width - 1, p.height, n.into(), u64::MAX)).is_err());
    assert!(read(src, Limits::new(p.width, p.height, n.into(), u64::from(n - 1))).is_err());
    for k in [0, 1, src.len() / 2, src.len() - 1] {
        assert!(read(&src[..k], Limits::default()).is_err());
    }
    let mut longer = src.to_vec();
    longer.extend([0; 17]);
    assert!(read(&longer, Limits::default()).is_err());
    #[cfg(not(target_arch = "wasm32"))]
    craft_media_testkit::hostile::hammer("Commodore cells", src, 16, move |data| {
        let _ = read(data, Limits::default());
    });
    Ok(p)
}

#[test]
fn full_run_and_marker() -> Result<(), CodecError> {
    let mut s = b"GOD0".to_vec();
    for _ in 0..125 {
        s.extend([173, 0, 0x1f]);
    }
    s.push(173);
    assert_eq!(&check(&s, godot_picture)?.indices[..2], &[6, 1]);
    s[5] = 1;
    assert!(godot_picture(&s, Limits::default()).is_err());
    Ok(())
}

#[test]
fn one_tile() -> Result<(), CodecError> {
    let s = b"GOD1\x01\x02\x01\x01\xad\x20\x12\xad";
    let p = check(s, godot_clip)?;
    assert_eq!(p.origin, Some((2, 1)));
    assert_eq!((p.width, p.height, p.indices[1]), (8, 8, 9));
    Ok(())
}

#[test]
fn page_sizes() -> Result<(), CodecError> {
    for (tag, len) in [(b'B', 8000_u16), (b'G', 32000)] {
        let [lo, hi] = len.to_le_bytes();
        let p = check(&[tag, 155, lo, hi, 128], printfox)?;
        assert_eq!(&p.indices[..2], &[0, 1]);
    }
    Ok(())
}

#[test]
fn page_contour() -> Result<(), CodecError> {
    let mut s = b"P\x02\x01K\x01\0\x9b\x10\x01".to_vec();
    let p = check(&s, pagefox)?;
    assert_eq!((p.width, p.height, p.indices[7]), (8, 16, 0));
    s[5] = 1;
    assert!(pagefox(&s, Limits::default()).is_err());
    Ok(())
}

#[test]
fn character_pair() -> Result<(), CodecError> {
    let mut font = [0; 2048];
    font[8] = 128;
    let mut s = input(0x3000, 2024);
    s[2] = 1;
    s[1026] = 7;
    let p = check(&s, move |b, l| petscii_editor(b, &font, l))?;
    assert_eq!(&p.indices[..2], &[7, 0]);
    let mut col = input(0x3400, 1000);
    col[2] = 7;
    assert_eq!(petscii_pair(&s[..1002], &col, 0, &font, Limits::default())?.indices, p.indices);
    assert!(petscii_pair(&s[..1002], &col[..999], 0, &font, Limits::default()).is_err());
    Ok(())
}

#[test]
fn tile_map_references() -> Result<(), CodecError> {
    let mut s = b"CTM\x05\0\0\0\0\x02\x01\0\0\0\0\x01\x01\x01\0\x01\0".to_vec();
    s.resize(33, 0);
    s[20] = 128;
    s[28] = 7;
    assert_eq!(check(&s, charpad)?.indices[0], 7);
    for i in [29, 31] {
        s[i] = 1;
        assert!(charpad(&s, Limits::default()).is_err());
        s[i] = 0;
    }
    Ok(())
}

#[test]
fn sheet_modes() -> Result<(), CodecError> {
    let mut s = b"SPD\x01\x01\0\0\x02\x04".to_vec();
    s.resize(141, 0);
    s[9] = 27;
    s[72] = 131;
    s[73] = 128;
    s[136] = 5;
    let p = check(&s, spritepad)?;
    assert_eq!(&p.indices[..8], &[0, 0, 2, 2, 3, 3, 4, 4]);
    assert_eq!(p.indices[26], 5);
    Ok(())
}

#[test]
fn game_sprite_colors() -> Result<(), CodecError> {
    let mut s = input(0x42, 8128);
    s[2] = 27;
    s[65] = 25;
    assert_eq!(&check(&s, seuck_sprites)?.indices[..8], &[11, 11, 0, 0, 9, 9, 1, 1]);
    Ok(())
}

#[test]
fn packed_inks() -> Result<(), CodecError> {
    let mut s = input(0x10f1, 4095);
    s[16] = 8;
    s[17] = 128;
    s[209] = 128;
    s[3857] = 0x12;
    let p = check(&s, minipaint)?;
    assert_eq!((p.indices[0], p.indices[8]), (2, 1));
    Ok(())
}

#[test]
fn column_order() -> Result<(), CodecError> {
    let mut s = input(0x1100, 4081);
    s[194] = 128;
    s[3843] = 7;
    assert_eq!(check(&s, best_paint)?.indices[8], 7);
    Ok(())
}

#[test]
fn two_vic_files() -> Result<(), CodecError> {
    let mut s = input(0x0d00, 3888);
    s[3876] = 150;
    s[3877] = 23;
    s[3879] = 140;
    s[3889] = 8;
    s[2] = 128;
    let mut c = input(0x9400, 242);
    c[2] = 7;
    let colors = c.clone();
    assert_eq!(check(&s, move |b, l| vic_picasso(b, &colors, l))?.indices[0], 7);
    assert!(vic_picasso(&s, &c[..243], Limits::default()).is_err());
    Ok(())
}

#[test]
fn separate_hue_and_brightness() -> Result<(), CodecError> {
    let mut s = input(0x7800, 10048);
    s[2] = 0x12;
    s[1026] = 0x34;
    s[2050] = 128;
    assert_eq!(&check(&s, botticelli)?.indices[..2], &[0x23, 0x14]);
    s[1020..1024].copy_from_slice(b"MULT");
    assert!(botticelli(&s, Limits::default()).is_err());
    Ok(())
}

#[test]
fn global_colors() -> Result<(), CodecError> {
    let mut s = input(0x7800, 10048);
    s[1020..1024].copy_from_slice(b"MULT");
    s[1024] = 0x21;
    s[1025] = 0x43;
    s[2050] = 27;
    let p = check(&s, multi_botticelli)?;
    assert_eq!((p.indices[0], p.indices[6]), (0x34, 0x12));
    s[1020] = 0;
    assert!(multi_botticelli(&s, Limits::default()).is_err());
    Ok(())
}

#[test]
fn clip_must_fit_at_its_stored_position() {
    let mut s = b"GOD1\x18\x27\x01\x01\xad\x20\x12\xad".to_vec();
    assert!(godot_clip(&s, Limits::default()).is_ok());
    for i in [4, 5] {
        s[i] += 1;
        assert!(godot_clip(&s, Limits::default()).is_err());
        s[i] -= 1;
    }
}

#[test]
fn font_controls_the_shape_and_must_be_complete() -> Result<(), CodecError> {
    let s = input(0x3000, 1000);
    let mut c = input(0x3400, 1000);
    c[2] = 1;
    let font = [255; 2048];
    let p = petscii_pair(&s, &c, 3, &font, Limits::default())?;
    assert_eq!((p.indices[0], p.indices[8]), (1, 0));
    assert!(petscii_pair(&s, &c, 3, &font[..2047], Limits::default()).is_err());
    assert!(petscii_pair(&c, &s, 3, &font, Limits::default()).is_err());
    Ok(())
}

#[test]
fn oversized_tile_map_fails_before_rendering() {
    let mut s = b"CTM\x05\0\0\0\0\x02\x05\0\0\0\0\x10\x10\x02\0\x02\0".to_vec();
    s.resize(29 + 2 * 16 * 16 + 2 * 2 * 2, 0);
    let limit = Limits::new(256, 256, 65535, 65536);
    assert!(matches!(charpad(&s, limit), Err(CodecError::LimitExceeded(_))));
}

#[test]
fn sprite_rows_skip_gutters_and_end_on_the_last_shape() -> Result<(), CodecError> {
    let mut s = vec![0; 3 + 17 * 64];
    let last = 3 + 16 * 64;
    s[last] = 0x80;
    s[last + 63] = 7;
    let p = spritepad(&s, Limits::default())?;
    let w = p.width as usize;
    assert_eq!(&p.indices[w * 23..w * 23 + 2], &[7, 0]);
    assert!(p.indices[w * 23 + 1..].iter().all(|&v| v == 0));
    Ok(())
}
