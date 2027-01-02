use super::*;

#[test]
fn supplied_shapes_select_dots_across_rows_and_corners() -> Result<(), CodecError> {
    let mut file = [0; 2029];
    file[3] = 0x8b;
    file[5 + 39] = 4;
    file[5 + 40] = 7;
    file[1004] = 255;
    file[1005..1029].fill(0xff);
    file[1029 + 39] = 0xe3;
    file[1029 + 40] = 5;
    file[2028] = 12;
    let screen = read(&file)?;
    let mut font = [0; 2048];
    font[4 * 8 + 7] = 1;
    font[7 * 8] = 128;
    font[2047] = 1;
    let pixels = screen.indices(&font, Limits::default())?;
    assert_eq!(&pixels[2558..2562], &[11, 3, 5, 11]);
    assert_eq!(&pixels[63998..], &[11, 12]);
    font[2047] = 2;
    let changed = screen.indices(&font, Limits::default())?;
    assert_eq!(&changed[..63998], &pixels[..63998]);
    assert_eq!(&changed[63998..], &[12, 11]);
    Ok(())
}

#[test]
fn preserve_the_grid_without_a_matching_font() -> Result<(), CodecError> {
    let mut src = [0; 2030];
    src[5] = 129;
    src[1029] = 0xfc;
    assert!(read(&src).is_err());
    assert!(read(&src[..2028]).is_err());
    let screen = read(&src[..2029])?;
    for length in [0, 2047, 2049] {
        assert!(screen.indices(&vec![0; length], Limits::default()).is_err());
    }
    assert_eq!((screen.codes()[0], screen.inks()[0]), (129, 0xfc));
    for limits in [Limits::new(319, 200, 64000, 64000), Limits::new(320, 200, 63999, 64000), Limits::new(320, 200, 64000, 63999)] {
        assert!(matches!(screen.indices(&[0; 2048], limits), Err(CodecError::LimitExceeded(_))));
    }
    Ok(())
}
