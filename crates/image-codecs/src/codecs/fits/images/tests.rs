use super::super::tests::header;
use super::*;

fn append(bytes: &mut Vec<u8>, cards: &[&str], pixels: &[u8]) {
    bytes.extend(header(cards));
    bytes.extend(pixels);
    bytes.resize(bytes.len().div_ceil(BLOCK) * BLOCK, 0);
}

fn extension(bytes: &mut Vec<u8>, name: &str, version: i64, pixels: &[u8]) {
    append(
        bytes,
        &[
            "XTENSION= 'IMAGE   '",
            "BITPIX  = 8",
            "NAXIS   = 2",
            &format!("NAXIS1  = {}", pixels.len()),
            "NAXIS2  = 1",
            "PCOUNT  = 0",
            "GCOUNT  = 1",
            &format!("EXTNAME = '{name}'"),
            &format!("EXTVER  = {version}"),
        ],
        pixels,
    );
}

#[test]
fn keeps_leading_spaces_in_names_and_units_when_matching_companions() {
    let mut b = Vec::new();
    append(
        &mut b,
        &["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 2", "NAXIS1  = 1", "NAXIS2  = 1", "EXTEND  = T", "EXTNAME = 'SCI   '", "BUNIT   = ' DN/s  '"],
        &[1],
    );
    extension(&mut b, " DQ", 1, &[2]);
    let file = fits_images(&b, &Limits::default()).unwrap();
    assert!(file.companion(1, "DQ").is_none());
    assert_eq!(file.named("SCI", 1).unwrap().unit.as_deref(), Some(" DN/s"));
    extension(&mut b, "DQ", 1, &[3]);
    let file = fits_images(&b, &Limits::default()).unwrap();
    assert_eq!(file.named(" DQ", 1).unwrap().hdu, 1);
    assert_eq!(file.companion(1, "DQ").unwrap().hdu, 2);
}

#[test]
fn rejects_a_false_companion_name_after_an_early_quote() {
    let mut b = header(&["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 0", "EXTEND  = T"]);
    extension(&mut b, "SCI", 1, &[1]);
    for (name, valid) in [("DQ'FLAG", false), ("DQ' / flag", true), ("DQ'/flag", true)] {
        let mut file = b.clone();
        extension(&mut file, name, 1, &[2]);
        let result = fits_images(&file, &Limits::default());
        if valid {
            assert_eq!(result.unwrap().companion(1, "DQ").unwrap().hdu, 2);
        } else {
            assert!(result.is_err());
        }
    }
}

#[test]
fn refuses_unterminated_extension_names() {
    let mut b = header(&["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 0", "EXTEND  = T"]);
    extension(&mut b, "SCI", 1, &[1]);
    append(
        &mut b,
        &["XTENSION= 'IMAGE'", "BITPIX  = 8", "NAXIS   = 2", "NAXIS1  = 1", "NAXIS2  = 1", "PCOUNT  = 0", "GCOUNT  = 1", "EXTNAME = 'DQ"],
        &[2],
    );
    assert!(fits_images(&b, &Limits::default()).is_err());
    for (tail, valid) in [("CONTINUE  'Brien'", true), ("CONTINUE  'Brien", false), ("CONTINUE  'Brien'suffix", false)] {
        let mut continued = Vec::new();
        append(&mut continued, &["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 2", "NAXIS1  = 1", "NAXIS2  = 1", "EXTNAME = 'O''&'", tail], &[3]);
        let result = fits_images(&continued, &Limits::default());
        if valid {
            assert!(result.unwrap().named("O'Brien", 1).is_some());
        } else {
            assert!(result.is_err());
        }
    }
}

#[test]
fn matches_detector_across_a_table_with_heap_and_rejects_ambiguous_names() {
    let mut b = header(&["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 0", "EXTEND  = T"]);
    extension(&mut b, "SCI", 1, &[1]);
    append(
        &mut b,
        &[
            "XTENSION= 'BINTABLE'",
            "BITPIX  = 8",
            "NAXIS   = 2",
            "NAXIS1  = 1",
            "NAXIS2  = 1",
            "PCOUNT  = 2880",
            "GCOUNT  = 1",
            "TFIELDS = 1",
            "TFORM1  = '1B'",
        ],
        &[0; BLOCK + 1],
    );
    extension(&mut b, "DQ", 4, &[7]);
    extension(&mut b, "SCI", 4, &[3]);
    extension(&mut b, "ERR", 4, &[1, 2]);
    let file = fits_images(&b, &Limits::default()).unwrap();
    // Primary, SCI 1, binary table, DQ 4, then SCI 4.
    assert_eq!(file.named("sci", 4).unwrap().hdu, 4);
    assert_eq!(file.companion(4, "DQ").unwrap().plane(&[]).unwrap().stored(), &[7]);
    assert!(file.companion(1, "DQ").is_none());
    assert!(file.companion(4, "ERR").is_none());
    extension(&mut b, "DQ", 4, &[9]);
    let file = fits_images(&b, &Limits::default()).unwrap();
    assert!(file.companion(4, "DQ").is_none());
    assert_eq!(file.images().last().unwrap().plane(&[]).unwrap().stored(), &[9]);
}

#[test]
fn selects_higher_axes_in_storage_order_and_preserves_blanks() {
    let mut b = Vec::new();
    append(
        &mut b,
        &[
            "SIMPLE  = T",
            "BITPIX  = 8",
            "NAXIS   = 4",
            "NAXIS1  = 2",
            "NAXIS2  = 1",
            "NAXIS3  = 3",
            "NAXIS4  = 2",
            "BSCALE  = 2.5D0",
            "BZERO   = -4",
            "BLANK   = 9",
            "EXTEND  = T",
        ],
        &(0..12).collect::<Vec<_>>(),
    );
    extension(&mut b, "SCI", 1, &[1]);
    let file = fits_images(&b, &Limits::default()).unwrap();
    let cube = &file.images()[0];
    let plane = cube.plane(&[1, 1]).unwrap();
    assert_eq!(plane.stored(), &[8, 9]);
    assert_eq!(plane.physical().collect::<Vec<_>>(), [Some(16.), None]);
    assert!(cube.plane(&[3, 0]).is_none());
    assert!(cube.plane(&[1]).is_none());
    assert!(cube.plane(&[1, 0, 0]).is_none());
    assert_eq!(file.named("SCI", 1).unwrap().plane(&[]).unwrap().physical().next(), Some(Some(1.)));
}

#[test]
fn unsigned_flags_nonfinite_values_and_exact_wide_words() {
    for (bits, extra, pixels, expected) in [
        (32, "BZERO   = 2147483648", i32::MAX.to_be_bytes().to_vec(), Some(u32::MAX as f64)),
        (-32, "COMMENT invalid", f32::NAN.to_be_bytes().to_vec(), None),
        (-64, "COMMENT negative", (-1.25f64).to_be_bytes().to_vec(), Some(-1.25)),
        (64, "COMMENT large", i64::MAX.to_be_bytes().to_vec(), Some(i64::MAX as f64)),
        (16, "BLANK   = -1", (-1i16).to_be_bytes().to_vec(), None),
    ] {
        let mut b = Vec::new();
        append(&mut b, &["SIMPLE  = T", &format!("BITPIX  = {bits}"), "NAXIS   = 2", "NAXIS1  = 1", "NAXIS2  = 1", extra], &pixels);
        let file = fits_images(&b, &Limits::default()).unwrap();
        let p = file.images()[0].plane(&[]).unwrap();
        assert_eq!(p.stored(), pixels);
        assert_eq!(p.physical().next(), Some(expected));
    }
}

#[test]
fn refuses_damaged_suffix_ambiguous_layout_and_oversized_planes() {
    let mut b = header(&["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 0", "EXTEND  = T"]);
    extension(&mut b, "SCI", 1, &[1, 2]);
    assert!(fits_images(&b, &Limits::new(2, 1, 2, 1)).is_err());
    for extra in [
        "BITPIX  = 16",
        "NAXIS1  = 2",
        "ZIMAGE  = T",
        "BSCALE  = bad",
        "EXTVER  = '1'",
        "BLANK   = 256",
        "GROUPS  = T",
        "EXTNAME = 7",
        "ZIMAGE  = 'T'",
        "EXTVER  = 1.00000000000000001",
    ] {
        let mut bad = b.clone();
        append(
            &mut bad,
            &["XTENSION= 'IMAGE'", "BITPIX  = 8", "NAXIS   = 2", "NAXIS1  = 1", "NAXIS2  = 1", "PCOUNT  = 0", "GCOUNT  = 1", extra],
            &[2],
        );
        assert!(fits_images(&bad, &Limits::default()).is_err(), "{extra}");
    }
    extension(&mut b, "ERR", 1, &[3, 4]);
    for end in [b.len() - 1, b.len() - BLOCK, b.len() - BLOCK - 1] {
        assert!(fits_images(&b[..end], &Limits::default()).is_err());
    }
}

#[test]
fn skips_empty_axes_but_never_wraps_a_large_array_into_the_next_header() {
    for (length, valid) in [("0", true), ("9223372036854775807", false)] {
        let mut b =
            header(&["SIMPLE  = T", "BITPIX  = 64", "NAXIS   = 3", "NAXIS1  = 2", "NAXIS2  = 2", &format!("NAXIS3  = {length}"), "EXTEND  = T"]);
        extension(&mut b, "SCI", 1, &[5]);
        let result = fits_images(&b, &Limits::default());
        if valid {
            assert_eq!(result.unwrap().images()[0].hdu, 1);
        } else {
            assert!(result.is_err());
        }
    }
}

#[test]
fn treats_an_undefined_extension_name_as_absent() {
    let mut b = header(&["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 0", "EXTEND  = T"]);
    append(
        &mut b,
        &[
            "XTENSION= 'IMAGE   '",
            "BITPIX  = 8",
            "NAXIS   = 2",
            "NAXIS1  = 1",
            "NAXIS2  = 1",
            "PCOUNT  = 0",
            "GCOUNT  = 1",
            "EXTNAME = / not assigned",
        ],
        &[3],
    );
    extension(&mut b, "SCI", 1, &[4]);
    let file = fits_images(&b, &Limits::default()).unwrap();
    assert!(file.images()[0].name.is_none());
    assert!(file.named("", 1).is_none());
    assert_eq!(file.named("SCI", 1).unwrap().hdu, 2);
}

#[test]
fn a_late_zero_axis_makes_an_image_empty_before_any_product() {
    let mut b = header(&[
        "SIMPLE  = T",
        "BITPIX  = 8",
        "NAXIS   = 4",
        "NAXIS1  = 2",
        "NAXIS2  = 2",
        "NAXIS3  = 9223372036854775807",
        "NAXIS4  = 0",
        "EXTEND  = T",
    ]);
    extension(&mut b, "SCI", 1, &[8]);
    let file = fits_images(&b, &Limits::default()).unwrap();
    assert_eq!(file.named("SCI", 1).unwrap().plane(&[]).unwrap().stored(), &[8]);
}

#[test]
fn does_not_match_lossy_extension_names_as_literal_question_marks() {
    for name in ["D?", "D&"] {
        let mut b = header(&["SIMPLE  = T", "BITPIX  = 8", "NAXIS   = 0", "EXTEND  = T"]);
        let cards = [
            "XTENSION= 'IMAGE   '",
            "BITPIX  = 8",
            "NAXIS   = 2",
            "NAXIS1  = 1",
            "NAXIS2  = 1",
            "PCOUNT  = 0",
            "GCOUNT  = 1",
            "EXTNAME = 'D&'",
            "CONTINUE  '?'",
        ];
        if name == "D?" {
            extension(&mut b, name, 1, &[7]);
        } else {
            append(&mut b, &cards, &[7]);
        }
        let file = fits_images(&b, &Limits::default()).unwrap();
        assert_eq!(file.named("D?", 1).unwrap().hdu, 1);
        let pos = b.iter().position(|&v| v == b'?').unwrap();
        b[pos] = 0xff;
        assert!(fits_images(&b, &Limits::default()).is_err());
    }
}
