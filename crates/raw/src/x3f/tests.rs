use super::*;

fn put(b: &mut [u8], at: usize, value: u32) {
    b[at..at + 4].copy_from_slice(&value.to_le_bytes())
}

fn container(section: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 104];
    b[..4].copy_from_slice(b"FOVb");
    b[6] = if section[12] > 30 { 4 } else { 2 };
    let header = if b[6] == 4 { 40 } else { 28 };
    b[header..header + 8].copy_from_slice(&section[16..24]);
    b.extend_from_slice(section);
    let offset = b.len();
    b.extend_from_slice(b"SECd\0\0\x02\0");
    for n in [1, 104, section.len() as u32] {
        b.extend_from_slice(&n.to_le_bytes())
    }
    b.extend_from_slice(b"IMA2");
    b.extend_from_slice(&(offset as u32).to_le_bytes());
    b
}

fn planar(kind: u32) -> Vec<u8> {
    let split = kind != 30;
    let sizes = if split { 84 } else { 64 };
    let mut s = vec![0; sizes + 12 + 48];
    s[..4].copy_from_slice(b"SECi");
    put(&mut s, 4, 2 << 16);
    put(&mut s, 8, 1);
    put(&mut s, 12, kind);
    put(&mut s, 16, 4);
    put(&mut s, 20, 2);
    let base = if split { 40 } else { 28 };
    if split {
        s[28..40].copy_from_slice(&[2, 0, 1, 0, 2, 0, 1, 0, 6, 0, 2, 0]);
    }
    s[base..base + 6].copy_from_slice(&[10, 0, 20, 0, 30, 0]);
    // category 0 = 0, category 1 = 1
    s[base + 8..base + 12].copy_from_slice(&[1, 0, 1, 128]);
    for i in 0..3 {
        put(&mut s, sizes + 4 * i, if split && i == 2 { 2 } else { 1 });
    }
    if split {
        // +1, -1. Each sample covers two columns and two rows.
        s[sizes + 12] = 0b11100000;
        // +1 in the extra columns. The second row must still start at 30.
        s[sizes + 12 + 32] = 0b00001100;
    }
    container(&s)
}

#[test]
fn native_planes_and_interleaved_output() {
    for kind in [35, 37, 39] {
        let b = planar(kind);
        let frame = decode_native(&b, &Limits::default()).unwrap();
        assert_eq!(frame.planes.each_ref().map(|p| p.width), [2, 2, 6]);
        assert_eq!(frame.planes[2].samples[4], 31);
        let image = crate::decode(&b).unwrap();
        assert_eq!(image.cpp, 3);
        assert!(image.cfa.is_none());
        assert_eq!(image.data, RawData::U16([11, 20, 30, 11, 20, 30, 9, 20, 30, 9, 20, 30].repeat(2)));
        assert_eq!(crate::probe_info(&b).unwrap(), image.into_info());
    }
    let image = crate::decode(&planar(30)).unwrap();
    assert_eq!(image.data, RawData::U16([10, 20, 30].repeat(8)));
}

#[test]
fn predictor_uses_two_independent_row_and_column_phases() {
    let h = entropy::table(&[1, 0, 1, 128]).unwrap();
    // +1, -1, 0, +1 / 0, 0, 0, 0 / 0, 0, -1, 0.
    let samples = entropy::predict(&[0b11100110, 0b00000100], &h, 10, 4, 3).unwrap();
    assert_eq!(samples, [11, 9, 11, 10, 10, 10, 10, 10, 11, 9, 10, 9]);
    assert!(entropy::predict(&[0xff], &h, 10, 4, 3).is_err());
    assert!(entropy::predict(&[0x80], &h, 0, 1, 1).is_err());
    assert!(entropy::table(&[1, 0, 2, 0]).is_err());
    assert!(entropy::table(&[9, 0]).is_err());
}

#[test]
fn signed_huffman_deltas_reset_at_word_aligned_row_boundaries() {
    let mut s = vec![0; 6172 + 16];
    s[..4].copy_from_slice(b"SECi");
    put(&mut s, 4, 2 << 16);
    put(&mut s, 8, 3);
    put(&mut s, 12, 6);
    put(&mut s, 16, 2);
    put(&mut s, 20, 2);
    s[28..32].copy_from_slice(&[255, 255, 2, 0]);
    put(&mut s, 2076, 1 << 27);
    put(&mut s, 2080, (1 << 27) | 1);
    s[6172] = 0b01010100;
    put(&mut s, 6184, 4);
    let im = crate::decode(&container(&s)).unwrap();
    assert_eq!(im.black.values, [32768.]);
    assert_eq!(im.data, RawData::U16(vec![32767, 32770, 32767, 32769, 32769, 32769, 32767, 32767, 32767, 32766, 32766, 32766]));
    put(&mut s, 6184, 5);
    assert!(crate::decode(&container(&s)).is_err());
    put(&mut s, 6184, 4);
    put(&mut s, 2080, 2 << 27);
    assert!(crate::decode(&container(&s)).is_err());
}

#[test]
fn bounds_apply_to_headers_and_pixels() {
    let b = planar(35);
    for end in 0..b.len() {
        assert!(crate::decode(&b[..end]).is_err());
    }
    let limits = Limits { max_samples: 23, ..Default::default() };
    assert!(matches!(crate::probe_info_with(&b, &limits), Err(RawError::Limit(_))));
    assert!(crate::decode_with(&b, &limits).is_err());
    for offset in [b.len() - 4, b.len() - 16, b.len() - 12, b.len() - 20, 104 + 16, 104 + 28, 104 + 36, 104 + 84, 52] {
        let mut broken = b.clone();
        put(&mut broken, offset, u32::MAX);
        assert!(crate::probe_info(&broken).is_err());
        assert!(crate::decode(&broken).is_err());
    }
}

#[test]
fn header_edges_are_exclusive_and_relative_to_active_area() {
    let mut b = planar(35);
    put(&mut b, 52, 4);
    for (j, v) in [1, 0, 3, 2].into_iter().enumerate() {
        let i = 56 + j * 12;
        put(&mut b, i, (3 << 16) + 31 + j as u32);
        put(&mut b, i + 4, 1);
        put(&mut b, i + 8, v);
    }
    assert_eq!(crate::probe_info(&b).unwrap().crop, Rect::new(1, 0, 2, 2));
    put(&mut b, 88, 5);
    let active = Rect::new(10, 20, 6, 2);
    let default = Rect::new(0, 0, 4, 2);
    assert_eq!(framing(&b, active, default).unwrap(), Rect::new(1, 0, 4, 2));
    assert_eq!(framing(&planar(35), active, default).unwrap(), default);
    assert!(crate::probe_info(&b).is_err());
}

#[test]
fn calibration_streams_reject_oversized_and_missing_data() {
    let mut s = vec![0; 60];
    for version in [4, 5] {
        put(&mut s, 8, version);
        put(&mut s, 12, u32::MAX);
        assert!(matches!(calibration::read(&s, ""), Err(RawError::Limit(_))));
        put(&mut s, 12, 128);
        put(&mut s, 56, 128);
        s[28] = 1;
        assert!(calibration::read(&s, "").is_err());
    }
}

// Give each category its own four-bit code, independent of camera tables.
fn calibration_fixture(version: u32) -> Vec<u8> {
    let mut data = Vec::new();
    for (name, v) in [("AutoWBGain", [2f32, 1., 1.5]), ("DigitalISOGain", [4., 4., 2.])] {
        data.extend(matrix(name, 3, &v.map(f32::to_bits)));
    }
    encode_calibration(version, data)
}

fn encode_calibration(version: u32, data: Vec<u8>) -> Vec<u8> {
    let mut s = vec![0; 60];
    put(&mut s, 8, version);
    put(&mut s, 12, data.len() as u32);
    for i in 0..=12 {
        s[28 + i * 2] = 4;
        s[29 + i * 2] = (i as u8) << 4;
    }
    let (values, step) = if version == 4 {
        put(&mut s, 20, (data.len() / 3 * 2) as u32);
        put(&mut s, 24, 1);
        (
            data.as_chunks::<3>()
                .0
                .iter()
                .flat_map(|&[a, b, c]| [(i32::from(a) << 4) | i32::from(b >> 4), (i32::from(b & 15) << 8) | i32::from(c)])
                .collect::<Vec<_>>(),
            2,
        )
    } else {
        (data.into_iter().map(i32::from).collect(), 1)
    };
    let mut pos = 0usize;
    for (i, &v) in values.iter().enumerate() {
        let delta = v - if i < step { 0 } else { values[i - step] };
        let len = delta.unsigned_abs().checked_ilog2().map_or(0, |n| n + 1);
        let payload = if delta < 0 { (1 << len) - 1 + delta } else { delta };
        let code = (len << len) | payload as u32;
        for j in (0..4 + len).rev() {
            if pos.is_multiple_of(8) {
                s.push(0)
            }
            s[60 + pos / 8] |= (((code >> j) & 1) as u8) << (7 - pos % 8);
            pos += 1;
        }
    }
    let len = s.len() as u32 - 60;
    put(&mut s, 56, len);
    s
}

#[test]
fn packed_words_and_byte_delta_calibration_agree() {
    for v in [4, 5] {
        let mut s = calibration_fixture(v);
        assert_eq!(calibration::read(&s, "Auto").unwrap().gains, Some([2., 1., 0.75]));
        assert_eq!(calibration::read(&s, "Shade").unwrap().gains, None);
        s.pop();
        assert!(calibration::read(&s, "Auto").is_err());
    }
}

fn matrix(name: &str, kind: u32, values: &[u32]) -> Vec<u8> {
    let mut b = vec![0; 72 + 4 * values.len()];
    b[..4].copy_from_slice(b"CMbM");
    let len = b.len() as u32;
    put(&mut b, 8, len);
    put(&mut b, 12, 20);
    put(&mut b, 16, 44);
    b[20..20 + name.len()].copy_from_slice(name.as_bytes());
    put(&mut b, 44, kind);
    put(&mut b, 48, 1);
    put(&mut b, 52, 72);
    put(&mut b, 56, values.len() as u32);
    for (i, &v) in values.iter().enumerate() {
        put(&mut b, 72 + i * 4, v);
    }
    b
}

fn with_calibration(mut b: Vec<u8>, data: Vec<u8>) -> Vec<u8> {
    let mut s = encode_calibration(5, data);
    s[..4].copy_from_slice(b"SECc");
    put(&mut s, 4, 2 << 16);
    let start = b.len() - 28;
    let mut dir = b.split_off(start);
    put(&mut dir, 8, 2);
    dir.truncate(24);
    dir.extend((start as u32).to_le_bytes());
    dir.extend((s.len() as u32).to_le_bytes());
    dir.extend(b"CAMF");
    b.extend(s);
    dir.extend((b.len() as u32).to_le_bytes());
    b.extend(dir);
    b
}

#[test]
fn calibration_rejects_invalid_matrix_extents_and_aliases() {
    for (offset, v) in [(56, 0), (56, u32::MAX), (52, 44), (52, 64), (48, 0), (48, 5)] {
        let mut b = matrix("ImageDepth", 6, &[12]);
        put(&mut b, offset, v);
        assert!(calibration::read(&encode_calibration(5, b), "").is_err(), "{offset} {v}");
    }
}

#[test]
fn calibration_counts_non_matrix_records_too() {
    let mut record = vec![0; 20];
    record[..4].copy_from_slice(b"CMbT");
    put(&mut record, 8, 20);
    assert!(calibration::read(&encode_calibration(5, record.repeat(8193)), "").is_err());
}

#[test]
fn header_checks_shield_before_decoding_planes() {
    let b = with_calibration(planar(30), matrix("DarkShieldTop", 1, &[0, 0, 4, 1]));
    assert!(crate::decode(&b).is_err());
    assert!(crate::probe_info(&b).is_err());
}

#[test]
fn unknown_structural_versions_are_not_decoded_as_version_two() {
    let b = with_calibration(planar(30), matrix("ImageDepth", 6, &[12]));
    assert!(crate::decode(&b).is_ok());
    let d = b.len() - 40;
    for i in [d + 4, 104 + 4, word(&b, d + 24).unwrap() + 4] {
        let mut v = b.clone();
        put(&mut v, i, 99 << 16);
        assert!(crate::probe_info(&v).is_err(), "{i}");
        assert!(crate::decode(&v).is_err());
    }
}

#[test]
fn signed_metadata_uses_the_same_pedestal_as_the_samples() {
    let mut s = vec![0; 6172 + 8];
    s[..4].copy_from_slice(b"SECi");
    for (offset, v) in [(4, 2 << 16), (8, 3), (12, 6), (16, 2), (20, 1), (2076, 1 << 27)] {
        put(&mut s, offset, v);
    }
    let mut cal = matrix("RawOffset", 6, &[4]);
    let mut sat = matrix("RawSaturationLevel", 0, &[3000 | (3100 << 16), 3200]);
    put(&mut sat, 56, 3);
    cal.extend(sat);
    let b = with_calibration(container(&s), cal);
    let image = crate::decode(&b).unwrap();
    assert_eq!(image.black.values, [32772.]);
    assert_eq!(image.white, [35768., 35868., 35968.]);
    assert_eq!(image.data, RawData::U16(vec![32768; 6]));
}

#[test]
fn wb_selector_ignores_storage_padding() {
    let mut cal = matrix("WhiteBalance", 5, &[0xffff_ff01]);
    cal.extend(matrix("AutoWBGain", 3, &[2f32, 1., 1.5].map(f32::to_bits)));
    assert_eq!(calibration::read(&encode_calibration(5, cal), "").unwrap().gains, Some([2., 1., 1.5]));
}

fn preview_section(tag: u16, name: &str, app0: bool) -> Vec<u8> {
    use craft_tiff::{IfdBuilder, TiffWriter, Value};
    let mut ifd = IfdBuilder::new();
    ifd.set(tag, Value::Ascii(name.into()));
    let tiff = TiffWriter::default().write(&[ifd]).unwrap();
    let mut s = vec![0; 28];
    s[..4].copy_from_slice(b"SECi");
    put(&mut s, 8, 2);
    put(&mut s, 12, 18);
    s.extend([255, 216]);
    if app0 {
        s.extend([255, 224, 0, 4, 0, 0]);
    }
    s.extend([255, 225]);
    s.extend(((tiff.len() + 8) as u16).to_be_bytes());
    s.extend(b"Exif\0\0");
    s.extend(tiff);
    s.extend([255, 217]);
    s
}

#[test]
fn exif_can_follow_app0() {
    let s = preview_section(272, "Example", true);
    assert_eq!(camera(&s[28..]).unwrap().model.as_deref(), Some("Example"));
    for n in 28..s.len() - 2 {
        assert!(camera(&s[28..n]).is_none());
    }
}

#[test]
fn preview_fields_can_come_from_different_sections() {
    let mut b = planar(35);
    let mut dir = b.split_off(b.len() - 28);
    dir.truncate(24);
    put(&mut dir, 8, 4);
    for section in [
        preview_section(271, "Maker", false),
        preview_section(272, "Example", false),
        preview_section(craft_tiff::tags::UNIQUE_CAMERA_MODEL, "Unique", false),
    ] {
        dir.extend((b.len() as u32).to_le_bytes());
        dir.extend((section.len() as u32).to_le_bytes());
        dir.extend(b"IMA2");
        b.extend(section);
    }
    dir.extend((b.len() as u32).to_le_bytes());
    b.extend(dir);
    let camera = crate::probe_info(&b).unwrap().camera;
    assert_eq!(camera.make.as_deref(), Some("Maker"));
    assert_eq!(camera.model.as_deref(), Some("Example"));
    assert_eq!(camera.unique_model.as_deref(), Some("Unique"));
}

#[test]
fn blank_properties_do_not_mask_exif() {
    let prop = |value: &str| {
        let mut b = vec![0; 32];
        b[..4].copy_from_slice(b"SECp");
        put(&mut b, 8, 1);
        put(&mut b, 28, 9);
        b.extend(format!("CAMMODEL\0{value}\0").encode_utf16().flat_map(u16::to_le_bytes));
        b
    };
    assert!(properties(&prop("  ")).is_none());
    assert_eq!(properties(&prop("  Model ")).unwrap().model.as_deref(), Some("Model"));
}

#[test]
fn fill_before_exif_is_allowed() {
    let mut s = preview_section(272, "Example", false);
    s.insert(30, 255);
    assert_eq!(camera(&s[28..]).unwrap().model.as_deref(), Some("Example"));
}

fn with_previews(sections: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    let mut b = planar(35);
    let mut dir = b.split_off(b.len() - 28);
    dir.truncate(24);
    let mut count = 1;
    for section in sections {
        dir.extend((b.len() as u32).to_le_bytes());
        dir.extend((section.len() as u32).to_le_bytes());
        dir.extend(b"IMA2");
        b.extend(section);
        count += 1;
    }
    put(&mut dir, 8, count);
    dir.extend((b.len() as u32).to_le_bytes());
    b.extend(dir);
    b
}

#[test]
fn largest_preview_supplies_identity_in_any_order() {
    let sized = |name: &str, w: u32, h: u32| {
        let mut s = preview_section(272, name, false);
        put(&mut s, 16, w);
        put(&mut s, 20, h);
        s
    };
    let model = |sections: Vec<Vec<u8>>| crate::probe_info(&with_previews(sections)).unwrap().camera.model;
    let (small, large) = (sized("Small", 160, 120), sized("Large", 1600, 1200));
    assert_eq!(model(vec![small.clone(), large.clone()]).as_deref(), Some("Large"));
    assert_eq!(model(vec![large, small]).as_deref(), Some("Large"));
    let (a, b) = (sized("Alpha", 640, 480), sized("Bravo", 640, 480));
    assert_eq!(model(vec![a.clone(), b.clone()]), model(vec![b, a]));
}

#[test]
fn geometry_is_checked_before_the_planes_are_decoded() {
    let mut b = planar(30);
    // Every bit set needs two bits per sample and overruns the first stream.
    b[104 + 76] = 0xff;
    assert!(crate::probe_info(&b).is_ok());
    assert!(crate::decode(&b).is_err());
    let b = with_calibration(b, matrix("DarkShieldTop", 1, &[0, 0, 4, 1]));
    for result in [crate::decode(&b).map(drop), decode_native(&b, &Limits::default()).map(drop)] {
        assert!(matches!(result, Err(RawError::Corrupt(ref m)) if m.starts_with("X3F active area")), "{result:?}");
    }
}
