use super::*;

type Reader = fn(&[u8], Limits) -> Result<Picture, CodecError>;

fn file(address: u16, len: usize) -> Vec<u8> {
    let mut data = address.to_le_bytes().to_vec();
    data.resize(len, 0);
    data
}

fn check(reader: Reader, src: &[u8]) -> Result<Picture, CodecError> {
    let p = reader(src, Limits::default())?;
    assert_eq!(p.indices.len(), (p.width * p.height) as usize);
    for field in std::iter::once(&p.indices).chain(p.second.iter()) {
        assert_eq!(field.len(), p.indices.len());
        assert!(field.iter().all(|&i| i < 16));
    }
    let bytes = u64::from(p.width * p.height);
    assert!(reader(src, Limits::new(p.width, p.height, bytes, bytes - 1)).is_err());
    assert!(reader(src, Limits::new(p.width - 1, p.height, bytes, u64::MAX)).is_err());
    for len in [0, 1, 2, src.len() / 2, src.len() - 2] {
        assert!(reader(&src[..len], Limits::default()).is_err());
    }
    let mut copy = src.to_vec();
    copy[1] ^= 128;
    assert!(reader(&copy, Limits::default()).is_err());
    copy[1] ^= 128;
    copy.extend([0; 12]);
    assert!(reader(&copy, Limits::default()).is_err());
    #[cfg(not(target_arch = "wasm32"))]
    craft_media_testkit::hostile::hammer("C64 field", src, 16, move |input| {
        let _ = reader(input, Limits::default());
    });
    Ok(p)
}

#[test]
fn changing_background_and_screen() -> Result<(), CodecError> {
    for len in [17474, 17666] {
        let mut f = file(0x3b00, len);
        f[3] = 7;
        f[261] = 4;
        f[2309] = 0x12;
        f[9499] = 27;
        assert_eq!(&check(fli_graph, &f)?.indices[148..152], &[7, 1, 2, 4]);
        f[..4].copy_from_slice(&(len as u32).to_le_bytes());
        f[4..6].copy_from_slice(&[0x11, 0xaf]);
        assert!(fli_graph(&f, Limits::default()).is_err());
    }
    Ok(())
}

#[test]
fn hires_last_row() -> Result<(), CodecError> {
    for len in [16385, 16386] {
        let mut f = file(0x4000, len);
        f[8169] = 0x36;
        f[16193] = 1;
        assert_eq!(&check(afli, &f)?.indices[59198..], &[6, 3]);
    }
    Ok(())
}

#[test]
fn wrapped_second_bank() -> Result<(), CodecError> {
    let mut f = file(0x3bff, 33795);
    f[2] = b'b';
    f[3] = 7;
    f[1006] = 6;
    f[25603] = 255;
    f[33627] = 255;
    let p = check(big_fli, &f)?;
    assert_eq!(p.indices[200 * 148], 6);
    assert_eq!(p.indices[200 * 148 + 21 * 4], 7);
    f[2] = 0;
    assert!(big_fli(&f, Limits::default()).is_err());
    Ok(())
}

#[test]
fn designer_background() -> Result<(), CodecError> {
    for len in [17218, 17409] {
        let mut f = file(0x3c00, len);
        f[5] = 5;
        f[1029] = 0x12;
        f[9242] = 27;
        assert_eq!(&check(fli_designer, &f)?.indices[..4], &[0, 1, 2, 5]);
    }
    Ok(())
}

#[test]
fn two_color_tables_one_bitmap() -> Result<(), CodecError> {
    let mut f = file(0x3aff, 26115);
    f[2] = b'f';
    f[3] = 6;
    f[25859] = 7;
    f[262] = 5;
    f[1286] = 0x12;
    f[17670] = 0x34;
    f[9499] = 27;
    let p = check(flash_fli, &f)?;
    assert_eq!(&p.indices[..4], &[6, 1, 2, 5]);
    assert_eq!(&p.second.ok_or_else(invalid)?[..4], &[7, 3, 4, 5]);
    f[2] = 0;
    assert!(flash_fli(&f, Limits::default()).is_err());
    Ok(())
}

#[test]
fn sprite_priority_and_packed_fields() -> Result<(), CodecError> {
    let mut f = file(0x8000, 16194);
    f[2] = 128;
    f[4082] = 3;
    f[4101] = 0x12;
    f[8218] = 128;
    assert_eq!(&check(ufli, &f)?.indices[..3], &[1, 3, 2]);
    let mut g = file(0x4000, 2);
    g.push(255);
    for _ in 0..127 {
        g.extend([17, 0, 255]);
    }
    g.extend([34, 64, 255]);
    let p = check(uifli, &g)?;
    assert_eq!(p.indices[0], 1);
    assert_eq!(p.second.ok_or_else(invalid)?[0], 1);
    g[4] = 1;
    assert!(uifli(&g, Limits::default()).is_err());
    Ok(())
}

#[test]
fn fun_fields() -> Result<(), CodecError> {
    let mut s = file(0x3ff0, 33694);
    s[2..16].copy_from_slice(b"FUNPAINT (MT) ");
    s[21] = 0x12;
    s[8234] = 27;
    let p = check(fun_painter, &s)?;
    assert_eq!(p.indices[2], 1);
    assert_eq!(p.second.ok_or_else(invalid)?[2], 0);
    s[16] = 128;
    assert!(fun_painter(&s, Limits::default()).is_err());
    Ok(())
}

#[test]
fn split_background() -> Result<(), CodecError> {
    let mut s = file(0x4000, 33603);
    s[16385] = 1;
    s[18410] = 2;
    let p = check(gunpaint, &s)?;
    assert_eq!((p.indices[176 * 296], p.indices[177 * 296]), (1, 2));
    Ok(())
}

#[test]
fn packed_background() -> Result<(), CodecError> {
    let mut s = b"\0XDRAZPAINT 2.0\xfe".to_vec();
    for _ in 0..39 {
        s.extend([254, 255, 0]);
    }
    s.extend([254, 103, 0, 6]);
    assert_eq!(check(drazpaint, &s)?.indices[0], 6);
    s[17] = 1;
    assert!(drazpaint(&s, Limits::default()).is_err());
    Ok(())
}

#[test]
fn alternate_bitmap() -> Result<(), CodecError> {
    let mut s = b"\0XDRAZLACE! 1.0\xfe".to_vec();
    s.resize(18256, 0);
    s[16] = 9;
    s[10256] = 255;
    let p = check(drazlace, &s)?;
    assert_eq!(p.indices[0], 0);
    assert_eq!(p.second.ok_or_else(invalid)?[0], 9);
    Ok(())
}

#[test]
fn shared_field_background() -> Result<(), CodecError> {
    let mut s = file(0x3c00, 33602);
    s[17281] = 9;
    let p = check(pixel_perfect, &s)?;
    assert_eq!((p.indices[0], p.second.ok_or_else(invalid)?[0]), (9, 9));
    Ok(())
}

#[test]
fn equal_length_ufli_can_be_selected_as_packed() -> Result<(), CodecError> {
    let mut s = file(0x8000, 2);
    s.extend([255, 255, 4, 0]);
    s.resize(16194, 0);
    let raw = ufli(&s, Limits::default())?;
    let packed = packed_ufli(&s, Limits::default())?;
    assert_ne!(raw.payload, packed.payload);
    assert!(packed.payload.iter().all(|&b| b == 0));
    s[4] = 5;
    assert!(packed_ufli(&s, Limits::default()).is_err());
    Ok(())
}

#[test]
fn alternating_fields_share_one_pixel_budget() {
    let mut s = file(0x3aff, 26115);
    s[2] = b'f';
    let limit = Limits::new(148, 200, 29600, 59199);
    assert!(matches!(flash_fli(&s, limit), Err(CodecError::LimitExceeded(_))));
}

#[test]
fn packed_fun_matches_raw_and_records_the_leading_dot() -> Result<(), CodecError> {
    let mut src = file(0x3ff0, 18);
    src[2..16].copy_from_slice(b"FUNPAINT (MT) ");
    src[16] = 1;
    src[17] = 254;
    for _ in 0..132 {
        src.extend([254, 255, 0x12]);
    }
    src.extend([254, 16, 0x12, 254, 0]);
    let packed = fun_painter(&src, Limits::default())?;
    assert_eq!(packed.leading.as_deref(), Some([0; 200].as_slice()));
    src.pop();
    assert!(fun_painter(&src, Limits::default()).is_err());
    src.truncate(18);
    src[16] = 0;
    src.resize(33694, 0x12);
    let plain = fun_painter(&src, Limits::default())?;
    assert_eq!(plain.indices, packed.indices);
    assert_eq!(plain.second, packed.second);
    Ok(())
}

#[test]
fn six_sprite_inks() -> Result<(), CodecError> {
    let mut f = file(0x8000, 16194);
    f[4082] = 3;
    for i in 0..6 {
        f[2 + 64 * i] = 128;
        f[4084 + i] = 5 + i as u8;
    }
    for flag in [0, 1, 2] {
        f[4081] = flag;
        let raw = ufli(&f, Limits::default())?;
        let mut stream = vec![0, 128, 255];
        stream.extend_from_slice(&f[2..]);
        let packed = packed_ufli(&stream, Limits::default())?;
        assert_eq!(raw.indices, packed.indices);
        for i in 0..6 {
            let color = if flag == 1 { 5 + i as u8 } else { 3 };
            assert_eq!(&raw.indices[i * 48..i * 48 + 2], &[color, color]);
        }
    }
    Ok(())
}

#[test]
fn complete_gunpaint_without_trailing_byte() -> Result<(), CodecError> {
    let mut f = file(0x4000, 33602);
    f[33601] = 0xff;
    f[2 + 16384 + 999] = 6;
    let p = gunpaint(&f, Limits::default())?;
    let second = p.second.ok_or_else(invalid)?;
    assert_eq!(second.last(), Some(&6));
    f.push(1);
    assert_eq!(gunpaint(&f, Limits::default())?.second.as_ref(), Some(&second));
    f.truncate(33601);
    assert!(gunpaint(&f, Limits::default()).is_err());
    Ok(())
}

#[test]
fn zero_runs_use_the_picture_format() -> Result<(), CodecError> {
    let mut ultra = vec![0, 128, 254, 254, 0, 7];
    ultra.resize(6 + 16192 - 256, 3);
    let picture = packed_ufli(&ultra, Limits::default())?;
    assert_eq!(&picture.payload[255..257], &[7, 3]);

    let cases = [
        (fun_painter as Reader, b"\xf0?FUNPAINT (MT) \x01\xfe".as_slice(), 33676, &[254, 0][..]),
        (drazpaint, b"\0XDRAZPAINT 1.4\xfe", 10049, &[]),
        (drazlace, b"\0XDRAZLACE! 1.0\xfe", 18240, &[]),
    ];
    for (read, header, size, end) in cases {
        let mut input = header.to_vec();
        input.extend([7, 254, 0, 254]);
        input.resize(input.len() + size - 1, 3);
        input.extend(end);
        let p = read(&input, Limits::default())?;
        assert_eq!(&p.payload[..2], &[7, 3]);
        // A missing block cannot be filled by interpreting zero as 256.
        input.truncate(input.len() - end.len() - 256);
        input.extend(end);
        assert!(read(&input, Limits::default()).is_err());
    }
    Ok(())
}

#[test]
fn empty_runs_still_require_a_value_and_fit_the_input_budget() {
    let mut input = b"\0XDRAZPAINT 2.0\xfe".to_vec();
    for _ in 0..10049 {
        input.extend([254, 1, 7]);
    }
    assert!(drazpaint(&input, Limits::default()).is_ok());
    input.extend([254, 0, 5]);
    assert!(drazpaint(&input, Limits::default()).is_err());
    input.truncate(16);
    input.resize(16 + 10049, 7);
    input.extend([254, 0]);
    assert!(drazpaint(&input, Limits::default()).is_err());
}
