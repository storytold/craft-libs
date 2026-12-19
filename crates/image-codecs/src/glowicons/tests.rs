use super::*;

fn rgba(image: &Picture) -> Vec<u8> {
    let mut data = Vec::new();
    for &i in &image.indices {
        let offset = usize::from(i) * 3;
        data.extend(&image.palette_rgb[offset..offset + 3]);
        data.push(if Some(i) == image.transparent_index { 0 } else { 255 });
    }
    data
}

#[test]
fn writes_a_project_with_word_aligned_fallbacks_and_exact_independent_states() -> Result<(), CodecError> {
    let a = [200, 5, 1, 255, 200, 5, 1, 0, 4, 1, 250, 255].repeat(17);
    let b = [9, 44, 16, 255].repeat(51);
    let bytes = encode_project(17, 3, &a, Some(&b))?;
    assert_eq!(bytes[48], 4);
    assert_eq!(&bytes[50..58], &[0; 8]);
    assert_eq!(&bytes[58..66], &[128, 0, 0, 0, 128, 0, 0, 0]);
    assert_eq!(&bytes[166..170], b"FORM");
    assert_eq!(&bytes[98..100], &[0xb6, 0xdb]);
    let icon = decode(&bytes, Limits::default())?;
    assert_eq!(rgba(&icon.normal), a);
    assert_eq!(rgba(&icon.selected.ok_or_else(|| invalid("missing selected"))?), b);
    let single = encode_project(17, 3, &a, None)?;
    assert!(decode(&single, Limits::default())?.selected.is_none());
    Ok(())
}

#[test]
fn rejects_unrepresentable_rgba_in_either_state() {
    let opaque = [1, 2, 3, 255];
    assert!(encode_project(1, 1, &opaque, Some(&[1, 2, 3, 127])).is_err());
    assert!(encode_project(1, 1, &opaque, Some(&[])).is_err());
    assert!(encode_project(2, 1, &[1, 2, 3, 0, 1, 2, 4, 0], None).is_err());
    assert!(encode_project(257, 1, &opaque, None).is_err());
    assert!(encode_project(0, 1, &[], None).is_err());
    let mut many: Vec<u8> = (0..=255).flat_map(|i| [i, 0, 0, 255]).collect();
    assert!(encode_project(256, 1, &many, None).is_ok());
    many.extend([0, 1, 0, 255].repeat(256));
    assert!(encode_project(256, 2, &many, None).is_err());
}

const FACE: &[u8] = &[2, 1, 1, 0x21, 0, 8];
// Width 3, height 2. Color 1 is transparent. Raw pixels occupy whole bytes.
const NORMAL: &[u8] = &[1, 2, 3, 0, 0, 2, 0, 5, 0, 8, 1, 0, 1, 0, 2, 2, 0, 0, 0, 120, 10, 30, 50, 20, 255];
// No-op, literal 0,1,2, then repeat 2 three times. The repeat control
// starts six bits into its byte. No palette bytes follow this stream.
const SELECTED: &[u8] = &[0, 2, 1, 1, 0, 2, 0, 3, 0, 0, 0x80, 0x02, 0x1b, 0xfa];

fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    out.extend(name);
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}

fn wrapper() -> Vec<u8> {
    let mut data = vec![0; 78];
    data[..4].copy_from_slice(&[0xe3, 0x10, 0, 1]);
    data[13] = 1;
    data[15] = 2;
    data[17] = 5;
    data[25] = 1;
    data[48] = 3;
    data.extend([0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0x80, 0]);
    data
}

fn file(items: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut data = wrapper();
    let mut body = b"ICON".to_vec();
    for &(name, bytes) in items {
        chunk(&mut body, name, bytes);
    }
    chunk(&mut data, b"FORM", &body);
    data
}

#[test]
fn resolves_shared_palette_with_independent_transparency() -> Result<(), CodecError> {
    let bytes = file(&[(b"IMAG", NORMAL), (b"JUNK", b"odd"), (b"FACE", FACE), (b"IMAG", SELECTED)]);
    let icon = decode(&bytes, Limits::new(3, 2, 12, 30))?;
    assert_eq!((icon.width, icon.height, icon.aspect), (3, 2, 0x21));
    assert!(icon.frameless);
    assert_eq!(icon.normal.indices, [1, 0, 1, 0, 2, 2]);
    assert_eq!(icon.normal.transparent_index, Some(1));
    let alt = icon.selected.ok_or_else(|| invalid("missing selected"))?;
    assert!(alt.inherited_palette);
    assert_eq!(alt.indices, [0, 1, 2, 2, 2, 2]);
    assert_eq!(alt.transparent_index, Some(0));
    assert_eq!(alt.palette_rgb, icon.normal.palette_rgb);
    for limits in [Limits::new(3, 2, 11, 30), Limits::new(3, 2, 12, 29), Limits::new(2, 2, 12, 30)] {
        assert!(matches!(decode(&bytes, limits), Err(CodecError::LimitExceeded(_))));
    }
    Ok(())
}

#[test]
fn uses_local_stream_sizes_and_separate_palette() -> Result<(), CodecError> {
    let mut other = SELECTED.to_vec();
    other[2] = 2;
    other[4] = 1;
    other[9] = 8;
    other.extend([0xfe, 9, 5, 20, 21, 22, 23, 24, 25]);
    let icon = decode(&file(&[(b"FACE", FACE), (b"IMAG", NORMAL), (b"IMAG", &other)]), Limits::default())?;
    let alt = icon.selected.ok_or_else(|| invalid("missing selected"))?;
    assert_eq!(alt.palette_rgb, [9, 9, 9, 20, 21, 22, 23, 24, 25]);
    assert!(!alt.inherited_palette);
    assert_eq!(alt.transparent_index, None);
    let one = decode(&file(&[(b"FACE", FACE), (b"IMAG", NORMAL)]), Limits::default())?;
    assert!(one.selected.is_none());
    Ok(())
}

#[test]
fn never_uses_a_form_embedded_in_a_string_or_an_argb_fallback() {
    let full = file(&[(b"FACE", FACE), (b"IMAG", NORMAL)]);
    let mut fake = wrapper();
    let form = &full[fake.len()..];
    fake[57] = 1;
    fake.extend(8u32.to_be_bytes());
    fake.extend((form.len() as u32 + 1).to_be_bytes());
    fake.extend(form);
    fake.push(0);
    assert!(decode(&fake, Limits::default()).is_err());
    for bad in [
        file(&[(b"FACE", FACE), (b"IMAG", NORMAL), (b"ARGB", b"unsupported")]),
        file(&[(b"FACE", FACE), (b"IMAG", SELECTED)]),
        file(&[(b"FACE", FACE), (b"IMAG", NORMAL), (b"FACE", FACE)]),
        file(&[(b"FACE", FACE), (b"IMAG", NORMAL), (b"IMAG", SELECTED), (b"IMAG", SELECTED)]),
        file(&[(b"IMAG", NORMAL)]),
        file(&[(b"FACE", FACE)]),
        [full.as_slice(), b"trailer"].concat(),
    ] {
        assert!(decode(&bad, Limits::default()).is_err());
    }
}

#[test]
fn rejects_truncation_invalid_codes_and_overlong_packets() {
    let valid = file(&[(b"FACE", FACE), (b"IMAG", NORMAL), (b"IMAG", SELECTED)]);
    for end in 0..valid.len() {
        assert!(decode(&valid[..end], Limits::default()).is_err(), "prefix {end}");
    }
    for (offset, value) in [(0, 3), (2, 7), (3, 2), (4, 3), (5, 0), (5, 9), (7, 3), (9, 9), (10, 3)] {
        let mut bad = NORMAL.to_vec();
        bad[offset] = value;
        assert!(decode(&file(&[(b"FACE", FACE), (b"IMAG", &bad)]), Limits::default()).is_err());
    }
    for bad in [&[0xfa, 0][..], &[0x80], &[5, 0], &[0xfb, 0, 0]] {
        let mut data = SELECTED[..10].to_vec();
        data[7] = bad.len() as u8 - 1;
        data.extend(bad);
        assert!(decode(&file(&[(b"FACE", FACE), (b"IMAG", NORMAL), (b"IMAG", &data)]), Limits::default()).is_err());
    }
}

#[test]
fn ignored_fallback_links_in_both_states_leave_the_color_images_intact() -> Result<(), CodecError> {
    let normal = [1, 2, 3, 255];
    let selected = [6, 7, 8, 255];
    let mut file = encode_project(1, 1, &normal, Some(&selected))?;
    // Each 1x1 fallback has a 20-byte header and two word-aligned planes.
    for start in [78, 102] {
        file[start + 16..start + 20].fill(0xff);
    }
    let icon = decode(&file, Limits::default())?;
    assert_eq!(rgba(&icon.normal), normal);
    assert_eq!(rgba(&icon.selected.ok_or_else(|| invalid("missing selected"))?), selected);
    Ok(())
}

#[test]
fn an_empty_fallback_has_no_plane_bytes_before_the_enhanced_icon() -> Result<(), CodecError> {
    let mut data = file(&[(b"FACE", FACE), (b"IMAG", NORMAL)]);
    data[87] = 0;
    data[92] = 0;
    data.drain(98..100);
    assert_eq!(decode(&data, Limits::default())?.normal.indices, [1, 0, 1, 0, 2, 2]);
    for depth in [9, 255] {
        data[87] = depth;
        assert!(decode(&data, Limits::default()).is_err());
    }
    Ok(())
}
