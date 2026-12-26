use super::*;

// Original synthetic DiskObject. Presence flags deliberately aren't file offsets.
// Two rows per plane, 17 pixels wide with nonzero padding.
fn tool() -> Vec<u8> {
    let mut data = vec![0; 78];
    data[..4].copy_from_slice(&[0xe3, 0x10, 0, 1]);
    data[13] = 17;
    data[15] = 3;
    data[17] = 5;
    data[22] = 0x80;
    data[48] = 3;
    data.extend([0xff, 0xfe, 0, 3, 0, 17, 0, 2, 0, 2, 0, 0, 0, 1, 3, 0, 0, 0, 0, 0]);
    data.extend([0x80, 1, 0x7f, 0xff, 0, 0, 0xff, 0xff]);
    data.extend([0x40, 1, 0xff, 0xff, 0x80, 0, 0x7f, 0xff]);
    data
}

fn disk() -> Vec<u8> {
    let mut data = tool();
    data[17] = 6;
    data[29] = 1;
    data[47] = 1;
    data[48] = 1;
    data[53] = 1;
    data[69] = 1;
    data.splice(78..78, [0; 56]);
    // An alternate with independent extents and one plane.
    data.extend([0, 0, 0, 0, 0, 3, 0, 1, 0, 1, 0, 0, 0, 1, 2, 1, 0, 0, 0, 0, 0xa0, 0]);
    data.extend([0, 0, 0, 2, b'X', 0]);
    data.extend([0; 6]);
    data
}

#[test]
fn separates_planes_rows_and_padding() -> Result<(), CodecError> {
    let icon = decode(&tool(), Limits::default())?;
    assert!(icon.selected.is_none());
    let n = icon.normal;
    assert_eq!((n.width, n.height, n.left, n.top), (17, 2, -2, 3));
    let mut expected = [0; 34];
    expected[..2].copy_from_slice(&[1, 2]);
    expected[15..18].copy_from_slice(&[3, 2, 2]);
    expected[33] = 1;
    assert_eq!(n.indices, expected);
    Ok(())
}

#[test]
fn reads_both_states_inside_one_budget() -> Result<(), CodecError> {
    let data = disk();
    let icon = decode(&data, Limits::new(17, 2, 37, 37))?;
    assert_eq!(icon.normal.indices, decode(&tool(), Limits::default())?.normal.indices);
    let alt = icon.selected.ok_or_else(|| invalid("lost alternate"))?;
    assert_eq!((alt.width, alt.height, alt.depth, alt.plane_pick, alt.plane_on_off), (3, 1, 1, 2, 1));
    assert_eq!(alt.indices, [1, 0, 1]);
    for limits in [Limits::new(17, 2, 36, 37), Limits::new(17, 2, 37, 36), Limits::new(16, 2, 37, 37)] {
        assert!(matches!(decode(&data, limits), Err(CodecError::LimitExceeded(_))));
    }
    Ok(())
}

#[test]
fn refuses_partial_or_inconsistent_images() {
    let data = disk();
    for end in 0..data.len() {
        assert!(decode(&data[..end], Limits::default()).is_err(), "prefix {end}");
    }
    for (offset, value) in [(0, 0), (3, 2), (17, 6), (22, 0), (82, 0x80), (85, 0), (87, 9), (91, 0), (97, 1)] {
        let mut bytes = tool();
        bytes[offset] = value;
        assert!(decode(&bytes, Limits::default()).is_err(), "offset {offset}");
    }
}

#[test]
fn checks_tool_types_in_context_and_rejects_extensions() {
    let mut data = tool();
    data[57] = 1;
    data.extend([0, 0, 0, 8, 0, 0, 0, 6]);
    data.extend(b"XIM1=\0");
    assert!(decode(&data, Limits::default()).is_ok());
    let start = data.len() - 6;
    data[start..].copy_from_slice(b"IM1=X\0");
    assert!(decode(&data, Limits::default()).is_err());
    data[start - 4..start].fill(0xff);
    assert!(decode(&data, Limits::default()).is_err());
    let mut extended = tool();
    extended.extend(b"FORM\0\0\0\x04ICON");
    assert!(decode(&extended, Limits::default()).is_err());
}
