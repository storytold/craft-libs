use super::*;

fn screen(address: u16, n: usize) -> Vec<u8> {
    let mut file = address.to_le_bytes().to_vec();
    file.resize(n + 2, 0);
    file
}

type Reader = fn(&[u8], Limits) -> Result<Bitmap, CodecError>;

fn read(reader: Reader, file: &[u8]) -> Result<Bitmap, CodecError> {
    let image = reader(file, Limits::default())?;
    let bytes = image.width * image.height;
    assert_eq!(image.indices.len(), bytes as usize);
    assert!(image.indices.iter().all(|&i| i < 16));
    let tight = Limits::new(image.width, image.height, bytes.into(), u64::from(bytes - 1));
    assert!(matches!(reader(file, tight), Err(CodecError::LimitExceeded(_))));
    assert!(reader(file, Limits::new(image.width - 1, image.height, bytes.into(), u64::MAX)).is_err());
    assert!(reader(&file[..file.len() - 1], Limits::default()).is_err());
    let mut longer = file.to_vec();
    longer.extend([0; 16]);
    assert!(reader(&longer, Limits::default()).is_err());
    longer.truncate(file.len());
    longer[1] ^= 0x80;
    assert!(reader(&longer, Limits::default()).is_err());
    #[cfg(not(target_arch = "wasm32"))]
    craft_media_testkit::hostile::hammer("C64 screen", file, 16, move |input| {
        let _ = reader(input, Limits::default());
    });
    Ok(image)
}

#[test]
fn koala_uses_all_four_selectors_and_retains_hidden_bits() -> Result<(), CodecError> {
    let mut file = screen(0x6000, 10001);
    file[2] = 0x1b;
    file[8002] = 0x36;
    file[9002] = 0xf9;
    file[10002] = 0xa2;
    let image = read(koala, &file)?;
    assert_eq!(&image.indices[..4], &[2, 3, 6, 9]);
    assert_eq!(image.background, Some(2));
    assert_eq!(image.payload, file[2..]);
    Ok(())
}

// Build long repeated regions without using a production encoder.
fn repeat(file: &mut Vec<u8>, n: usize, value: u8) {
    for start in (0..n).step_by(255) {
        let count = (n - start).min(255) as u8;
        file.extend([0xfe, value, count]);
    }
}

fn broken_runs(reader: Reader, valid: &[u8]) {
    for suffix in [&[0xfe][..], &[0xfe, 8], &[0xfe, 1, 0], &[0xfe, 1, 255]] {
        let mut file = valid.to_vec();
        file.extend(suffix);
        assert!(reader(&file, Limits::default()).is_err());
    }
}

#[test]
fn packed_koala_escapes_marker_and_refuses_excess() -> Result<(), CodecError> {
    let mut file = vec![0, 0x60, 0xfe, 0xfe, 1, 0x1b];
    repeat(&mut file, 7998, 0);
    repeat(&mut file, 1000, 0x12);
    repeat(&mut file, 1000, 4);
    file.push(3);
    let image = read(packed_koala, &file)?;
    assert_eq!(&image.indices[..4], &[4, 4, 4, 2]);
    assert_eq!(&image.indices[160..164], &[3, 1, 2, 4]);
    broken_runs(packed_koala, &file);
    Ok(())
}

#[test]
fn doodle_skips_inactive_cells_and_accepts_both_page_sizes() -> Result<(), CodecError> {
    let mut file = screen(0x5c00, 9024);
    file[2 + 999] = 0x5c;
    file[9025] = 1;
    let short = read(doodle, &file)?;
    assert_eq!(&short.indices[63998..], &[12, 5]);
    file.extend([0xff; 192]);
    let full = read(doodle, &file)?;
    assert_eq!(short.indices, full.indices);
    assert!(full.payload.ends_with(&[0xff; 192]));
    Ok(())
}

#[test]
fn packed_doodle_runs_can_cross_plane_boundaries() -> Result<(), CodecError> {
    let mut file = vec![0, 0x5c, 0x7b];
    repeat(&mut file, 9023, 0x80);
    let image = read(packed_doodle, &file)?;
    assert_eq!(&image.indices[..2], &[7, 11]);
    assert_eq!(&image.indices[8..10], &[8, 0]);
    repeat(&mut file, 192, 0xfe);
    assert_eq!(read(packed_doodle, &file)?.indices, image.indices);
    broken_runs(packed_doodle, &file);
    Ok(())
}

#[test]
fn art_studio_keeps_settings_out_of_the_bitmap() -> Result<(), CodecError> {
    let mut file = screen(0x2000, 9007);
    file[2 + 8] = 0x80;
    file[8003] = 0xc5;
    file[9002..].fill(0xf0);
    let image = read(art_studio, &file)?;
    assert_eq!(&image.indices[8..10], &[12, 5]);
    for n in [9002, 9003] {
        assert_eq!(art_studio(&file[..n], Limits::default())?.indices, image.indices);
    }
    Ok(())
}

#[test]
fn advanced_art_studio_reads_across_the_settings_gap() -> Result<(), CodecError> {
    let mut file = screen(0x2000, 10016);
    file[2 + 320] = 0x1b;
    file[8002 + 40] = 0x59;
    file[9002..9018].fill(0xf3);
    file[9003] = 0xe4;
    file[9018 + 40] = 0x7a;
    let image = read(advanced_art_studio, &file)?;
    assert_eq!(&image.indices[1280..1284], &[4, 5, 9, 10]);
    assert_eq!(image.payload, file[2..]);
    Ok(())
}

#[test]
fn blazing_paddles_uses_padded_planes_and_embedded_background() -> Result<(), CodecError> {
    let mut file = screen(0xa000, 10240);
    file[2] = 0x1b;
    file[8065..8068].copy_from_slice(&[1, 2, 3]);
    file[8194] = 0x75;
    file[9218] = 0x89;
    assert_eq!(&read(blazing_paddles, &file)?.indices[..4], &[2, 7, 5, 9]);
    Ok(())
}

#[test]
fn padded_screen() -> Result<(), CodecError> {
    let mut f = screen(0x2000, 9216);
    f[2] = 128;
    f[8194] = 0x37;
    assert_eq!(&read(hi_eddi, &f)?.indices[..2], &[3, 7]);
    Ok(())
}

#[test]
fn last_dot_before_padding() -> Result<(), CodecError> {
    for size in [8002, 8194] {
        let mut f = screen(0x2000, size - 2);
        f[8001] = 1;
        assert_eq!(&read(hires_bitmap, &f)?.indices[63998..], &[0, 1]);
    }
    Ok(())
}

#[test]
fn two_interpaint_layouts() -> Result<(), CodecError> {
    let mut f = screen(0x4000, 9000);
    f[2] = 27;
    f[8002] = 0x12;
    assert_eq!(&read(interpaint, &f)?.indices[..4], &[2, 2, 2, 1]);
    f.resize(10003, 4);
    f[10002] = 3;
    assert_eq!(&read(interpaint, &f)?.indices[..4], &[3, 1, 2, 4]);
    Ok(())
}

#[test]
fn two_screen_layouts() -> Result<(), CodecError> {
    let mut s = screen(0x4000, 9192);
    s[8194] = 9;
    assert_eq!(read(image_system, &s)?.indices[0], 9);
    let mut m = screen(0x3c00, 10216);
    m[9217] = 3;
    assert_eq!(read(image_system, &m)?.indices[0], 3);
    Ok(())
}

#[test]
fn picasso_shared_color() -> Result<(), CodecError> {
    let mut s = screen(0x1800, 10048);
    s[2049] = 12;
    assert_eq!(read(picasso_64, &s)?.indices[0], 12);
    Ok(())
}

#[test]
fn paint_modes() -> Result<(), CodecError> {
    for size in [8000, 9024, 9216, 10001, 10004] {
        let mut s = screen(0x6000, size);
        s[2] = 128;
        let p = read(run_paint, &s)?;
        assert_eq!(p.indices[0], u8::from(size == 8000));
    }
    Ok(())
}

#[test]
fn run_paint_and_koala_share_the_same_wide_dots() -> Result<(), CodecError> {
    let mut file = screen(0x6000, 10001);
    file[2] = 0x1b;
    file[8002] = 0x2a;
    file[9002] = 7;
    file[10002] = 9;
    let p = koala(&file, Limits::default())?;
    file.extend([1, 2, 3]);
    let r = run_paint(&file, Limits::default())?;
    assert_eq!((r.width, r.pixel_width), (160, 2));
    assert_eq!(r.indices, p.indices);
    assert!(koala(&file, Limits::default()).is_err());
    Ok(())
}
