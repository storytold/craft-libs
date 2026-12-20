use super::*;

#[test]
fn nonaligned_window_preserves_edge_rows() -> Result<(), CodecError> {
    // Five dots starting at x=3 span exactly two cells. Two rows at
    // y=7 and y=8 are in different cells.
    let mut f = vec![0, 3, 7, 5, 2];
    for ink in 1..=4 {
        f.extend([0x56, ink, 0xff, 0, 0, 0, 0, 0, 0, 0x1b]);
    }
    let p = art_studio_window(&f, 7, Limits::default())?;
    assert_eq!(p.window, Some([3, 7, 5, 2]));
    assert_eq!((p.width, p.height), (8, 16));
    assert_eq!(&p.indices[56..72], &[7, 5, 6, 1, 7, 5, 6, 2, 3, 3, 3, 3, 4, 4, 4, 4]);
    assert_eq!(p.data, f);
    assert!(art_studio_window(&f, 16, Limits::default()).is_err());
    assert!(art_studio_window(&f, 0, Limits::new(5, 2, 10, 64)).is_err());
    f[1] = 159;
    assert!(art_studio_window(&f, 0, Limits::default()).is_err());
    f[1] = 3;
    f.pop();
    assert!(art_studio_window(&f, 0, Limits::default()).is_err());
    Ok(())
}

#[test]
fn shared_fourth_color_reaches_last_scanline() -> Result<(), CodecError> {
    let mut f = vec![0; 9332];
    f[..2].copy_from_slice(&[0x8e, 0x3f]);
    f[116] = 0x1b;
    f[8115] = 0x1b;
    f[8116] = 0xf2;
    f[8119] = 0xa4;
    f[8120] = 9;
    f[8308] = 0x13;
    f[9307] = 0x65;
    let p = paint_magic(&f, Limits::default())?;
    assert_eq!(&p.indices[..4], &[2, 1, 3, 4]);
    assert_eq!(&p.indices[31996..], &[2, 6, 5, 4]);
    assert_eq!(p.data, f);
    assert!(paint_magic(&f, Limits::new(160, 200, 32000, 31999)).is_err());
    assert!(paint_magic(&f[..9331], Limits::default()).is_err());
    f[0] = 0;
    assert!(paint_magic(&f, Limits::default()).is_err());
    Ok(())
}

fn packed(n: usize) -> Vec<u8> {
    let mut f = vec![0, 0x40];
    for _ in 0..n / 255 {
        f.extend([0xc2, 255, 0xc2]);
    }
    if !n.is_multiple_of(255) {
        f.extend([0xc2, (n % 255) as u8, 0xc2]);
    }
    f.extend([0xc2, 0]);
    f
}

#[test]
fn rotation_table_is_optional_but_must_be_whole() -> Result<(), CodecError> {
    let f = packed(10001);
    let p = amica(&f, Limits::default())?;
    let mut with_table = f[..f.len() - 2].to_vec();
    with_table.extend([0xc2, 255, 7, 6, 0xc2, 0]);
    let q = amica(&with_table, Limits::default())?;
    assert_eq!(p.indices, q.indices);
    assert_eq!(p.data, &q.data[..10003]);
    assert_eq!(&q.data[10257..], &[7, 6]);
    assert_eq!(&p.indices[..4], &[2, 2, 2, 2]);
    for n in [10000, 10002, 10256, 10258] {
        assert!(amica(&packed(n), Limits::default()).is_err());
    }
    for n in 1..=4 {
        assert!(amica(&f[..f.len() - n], Limits::default()).is_err());
    }
    with_table.push(1);
    assert!(amica(&with_table, Limits::default()).is_err());
    assert!(amica(&f, Limits::new(160, 200, 31999, 32000)).is_err());
    Ok(())
}

#[test]
fn independent_inks_in_adjacent_cells() -> Result<(), CodecError> {
    let mut f = vec![0; 10003];
    f[1] = 0x40;
    f[2] = 0x1b;
    f[10] = 0x1b;
    f[8002] = 0x23;
    f[8003] = 0x45;
    f[9002] = 6;
    f[9003] = 7;
    f[10002] = 1;
    f.extend([0xc2, 0]);
    let p = amica(&f, Limits::default())?;
    assert_eq!(&p.indices[..8], &[1, 2, 3, 6, 1, 4, 5, 7]);
    Ok(())
}
