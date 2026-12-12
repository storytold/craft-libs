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
        let mut b = vec![0; 84];
        b[..4].copy_from_slice(b"CMbM");
        put(&mut b, 8, 84);
        put(&mut b, 12, 20);
        put(&mut b, 16, 44);
        b[20..20 + name.len()].copy_from_slice(name.as_bytes());
        put(&mut b, 44, 3);
        put(&mut b, 48, 1);
        put(&mut b, 52, 72);
        put(&mut b, 56, 3);
        for (j, value) in v.into_iter().enumerate() {
            put(&mut b, 72 + 4 * j, value.to_bits())
        }
        data.extend(b);
    }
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
