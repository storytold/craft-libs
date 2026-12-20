use super::*;

fn check(src: &[u8], read: impl Fn(&[u8], Limits) -> Result<Picture, CodecError>) -> Result<Picture, CodecError> {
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
    Ok(p)
}

#[test]
fn non_aligned_rows() -> Result<(), CodecError> {
    let p = check(b"BM\xcb\x02\0\x09\0\x01\0\x80", vdc_bitmap)?;
    assert_eq!(&p.indices[7..], &[1, 0]);
    Ok(())
}

#[test]
fn alternating_color_rows() -> Result<(), CodecError> {
    let mut s = b"\0\0BRUS\x04\0\0\0\x01\x02\x01\x08\0\0\x03\0\x88\xffCOLR\x02\x01\x02".to_vec();
    let p = check(&s, basic_8)?;
    assert_eq!((p.indices[0], p.indices[8], p.indices[16]), (1, 2, 1));
    s[18] = 137;
    assert!(basic_8(&s, Limits::default()).is_err());
    Ok(())
}

#[test]
fn monochrome_brush_requires_complete_runs_and_color_sections() -> Result<(), CodecError> {
    let mut s = b"\0\0BRUS\x04\0\0\0\x01\x02\x01\x08\0\0\x03\0\x88\x80".to_vec();
    assert_eq!(&basic_8(&s, Limits::default())?.indices[..2], &[0, 15]);
    s.extend(b"COLR\x82");
    assert!(basic_8(&s, Limits::default()).is_err());
    s.push(0x92);
    assert_eq!(&basic_8(&s, Limits::default())?.indices[..2], &[2, 9]);
    #[cfg(not(target_arch = "wasm32"))]
    craft_media_testkit::hostile::hammer("BRUS", &s, 32, |src| {
        let _ = basic_8(src, Limits::default());
    });
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn damaged_vbm_headers_stay_bounded() {
    craft_media_testkit::hostile::hammer("VBM", b"BM\xcb\x02\0\x09\0\x01\0\x80", 32, |src| {
        let _ = vdc_bitmap(src, Limits::default());
    });
}
