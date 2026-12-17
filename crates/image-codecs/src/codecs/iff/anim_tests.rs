use crate::{CodecError, DecodeOptions, decode_iff_anim5};

const FIXED: &[u8] = include_bytes!("../../../tests/fixtures/iff-anim5/fixed.anim");
const PALETTE: &[u8] = include_bytes!("../../../tests/fixtures/iff-anim5/palette.anim");

#[test]
fn alternating_bitplanes_follow_their_own_history_but_palette_and_time_advance_in_display_order() {
    let indices = include_bytes!("../../../tests/fixtures/iff-anim5/frames.idx");
    let initial = [[0, 0, 0], [255, 0, 0], [0, 255, 0], [255, 255, 0]];
    let changed = [[0, 0, 0], [0, 255, 255], [0, 0, 255], [255, 0, 255]];
    let fixed_rgb = include_bytes!("../../../tests/fixtures/iff-anim5/fixed.rgb");
    let palette_rgb = include_bytes!("../../../tests/fixtures/iff-anim5/palette.rgb");
    for (input, expected_rgb, later) in [(FIXED, fixed_rgb, initial), (PALETTE, palette_rgb, changed)] {
        let anim = decode_iff_anim5(input, &DecodeOptions::default()).unwrap();
        assert_eq!(anim.initial_operation, Some(0));
        assert_eq!((anim.width, anim.height, anim.planes), (16, 6, 2));
        assert_eq!(anim.frames.len(), 4);
        for (i, frame) in anim.frames.iter().enumerate() {
            assert_eq!((frame.relative_ticks, frame.display_tick, frame.interleave), [(0, 0, 0), (3, 3, 0), (6, 9, 0), (5, 14, 0)][i]);
            assert_eq!(frame.palette, if i == 0 { initial } else { later });
            assert_eq!(frame.indices, &indices[i * 96..(i + 1) * 96]);
            let rgb: Vec<_> = frame.indices.iter().flat_map(|&index| frame.palette[usize::from(index)]).collect();
            assert_eq!(rgb, &expected_rgb[i * 288..(i + 1) * 288]);
        }
    }
}

// Find chunk payload positions in the known input so mutations touch only one field.
fn payload(tag: &[u8; 4], nth: usize) -> usize {
    FIXED.windows(4).enumerate().filter(|(_, bytes)| *bytes == tag).nth(nth).unwrap().0 + 8
}

#[test]
fn frame_holds_include_first_and_last_without_changing_the_anhd_arrivals() {
    let mut data = FIXED.to_vec();
    // A distinct first interval, a zero in the middle and a total beyond u32.
    let intervals = [7_u32, 3, 0, u32::MAX];
    for (i, ticks) in intervals.into_iter().enumerate() {
        let start = payload(b"ANHD", i) + 14;
        data[start..start + 4].copy_from_slice(&ticks.to_be_bytes());
    }
    let anim = decode_iff_anim5(&data, &DecodeOptions::default()).unwrap();
    let long = u64::from(u32::MAX);
    let expected = [0..7, 7..10, 10..11, 11..11 + long];
    assert_eq!(anim.frame_holds().len(), intervals.len());
    for (i, (range, frame)) in anim.frame_holds().enumerate() {
        assert_eq!(range, expected[i]);
        assert_eq!(frame.relative_ticks, intervals[i]);
        assert_eq!(frame.display_tick, [0, 3, 3, 3 + long][i]);
        assert_eq!(frame, &anim.frames[i]);
    }
}

#[test]
fn a_method_five_label_on_the_full_bitmap_and_a_shorter_dpan_count_keep_all_frames() {
    use super::push_chunk;

    let mut data = FIXED.to_vec();
    data[payload(b"ANHD", 0)] = 5;
    let mut metadata = Vec::new();
    push_chunk(&mut metadata, b"DPPS", &[0; 12]).unwrap();
    push_chunk(&mut metadata, b"CAMG", &0x0002_8000_u32.to_be_bytes()).unwrap();
    push_chunk(&mut metadata, b"DPAN", &[0, 4, 0, 2, 9, 8, 7, 6]).unwrap();
    let at = payload(b"BODY", 0) - 8;
    let crng = at + metadata.len() + 8;
    push_chunk(&mut metadata, b"CRNG", &[0, 0, 0, 32, 0, 2, 1, 3]).unwrap();
    let drng = at + metadata.len() + 8;
    // One register followed by an extension. The active bit is clear.
    push_chunk(&mut metadata, b"DRNG", &[1, 3, 0, 32, 0, 0, 0, 1, 1, 2, 0, 0]).unwrap();
    for offset in [4, 16] {
        let len = super::be32(&data, offset).unwrap() + u32::try_from(metadata.len()).unwrap();
        data[offset..offset + 4].copy_from_slice(&len.to_be_bytes());
    }
    data.splice(at..at, metadata);
    let opts = DecodeOptions::default();
    let anim = decode_iff_anim5(&data, &opts).unwrap();
    assert_eq!(anim.initial_operation, Some(5));
    assert_eq!(anim.viewport_mode, Some(0x0002_8000));
    let dpan = anim.dpan.unwrap();
    assert_eq!((dpan.version, dpan.declared_frames, dpan.flags), (4, 2, 0x0908_0706));
    assert_eq!(anim.frames, decode_iff_anim5(FIXED, &opts).unwrap().frames);
    for (offset, value) in [(crng + 5, 1), (drng + 5, 1), (drng + 6, 1), (payload(b"ANHD", 0), 7)] {
        let mut unsupported = data.clone();
        unsupported[offset] = value;
        assert!(decode_iff_anim5(&unsupported, &opts).is_err());
    }
}

#[test]
fn end_offsets_bound_the_last_plane_and_allow_only_one_internal_zero_pad() {
    let opts = DecodeOptions::default();
    let mut data = FIXED.to_vec();
    let first = payload(b"DLTA", 0);
    let last = payload(b"DLTA", 2);
    // Two planes. The following word points just beyond the last stream.
    data[first + 11] = data[first - 1];
    data[last + 11] = data[last - 1];
    // Count the existing odd-length chunk's external pad inside DLTA instead.
    data[last - 1] += 1;
    assert_eq!(decode_iff_anim5(&data, &opts).unwrap(), decode_iff_anim5(FIXED, &opts).unwrap());
    for (offset, value) in [
        (first + 11, 68), // before the last operation
        (first + 11, 71), // outside the chunk
        (first + 15, 70), // second end offset
        (last + 11, 74),  // padding counted as plane data
        (last + 73, 1),   // nonzero padding
        (last + 7, 73),   // stream starts at its own end
    ] {
        let mut damaged = data.clone();
        damaged[offset] = value;
        assert!(decode_iff_anim5(&damaged, &opts).is_err(), "mutation at {offset}");
    }
}

#[test]
fn interleave_one_preserves_the_previous_frames_left_mark_while_adding_the_right_mark() {
    let mut data = FIXED.to_vec();
    for i in 1..4 {
        data[payload(b"ANHD", i) + 18] = 1;
    }
    let anim = decode_iff_anim5(&data, &DecodeOptions::default()).unwrap();
    let third = &anim.frames[2];
    assert_eq!(third.interleave, 1);
    assert_eq!(&third.indices[16..32], &[0, 0, 1, 1, 1, 1, 0, 0, 0, 0, 0, 2, 2, 0, 0, 0]);
}

#[test]
fn partial_byte_and_two_plane_streams_survive_a_compressed_first_frame_without_anhd() {
    use super::push_chunk;

    // A nine-pixel row. ByteRun1 repeats 0xff on plane zero, then 0x00 on plane one.
    let mut first = b"ILBM".to_vec();
    let header = [0, 9, 0, 1, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 1, 1, 0, 9, 0, 1];
    push_chunk(&mut first, b"BMHD", &header).unwrap();
    push_chunk(&mut first, b"CAMG", &[0; 4]).unwrap();
    push_chunk(&mut first, b"CMAP", &FIXED[payload(b"CMAP", 0)..][..12]).unwrap();
    push_chunk(&mut first, b"BODY", &[255, 255, 255, 0]).unwrap();
    let mut second = b"ILBM".to_vec();
    let mut anhd = [0; 40];
    anhd[0] = 5;
    anhd[18] = 2;
    push_chunk(&mut second, b"ANHD", &anhd).unwrap();
    let mut delta = vec![0; 64];
    delta[3] = 68;
    delta[7] = 64;
    // Plane one comes first. Set the rightmost pixel, then clear plane zero on the left.
    delta.extend_from_slice(&[0, 1, 0x81, 255, 1, 0x81, 0, 0]);
    push_chunk(&mut second, b"DLTA", &delta).unwrap();
    let mut inner = b"ANIM".to_vec();
    push_chunk(&mut inner, b"FORM", &first).unwrap();
    push_chunk(&mut inner, b"FORM", &second).unwrap();
    let mut bytes = Vec::new();
    push_chunk(&mut bytes, b"FORM", &inner).unwrap();
    let opts = DecodeOptions::default();
    let decoded = decode_iff_anim5(&bytes, &opts).unwrap();
    assert_eq!(decoded.initial_operation, None);
    assert_eq!(decoded.frame_holds().map(|(range, _)| range).collect::<Vec<_>>(), [0..1, 1..2]);
    assert_eq!(decoded.frames[0].indices, [1; 9]);
    assert_eq!(decoded.frames[1].indices, [0, 0, 0, 0, 0, 0, 0, 0, 3]);
    let camg = bytes.windows(4).position(|tag| tag == b"CAMG").unwrap() + 8;
    bytes[camg + 2] = 4;
    assert!(matches!(decode_iff_anim5(&bytes, &opts), Err(CodecError::Unsupported { .. })));
}

#[test]
fn a_damaged_delta_cannot_write_outside_the_plane_or_read_into_another_chunk() {
    let delta = payload(b"DLTA", 0);
    let last = payload(b"DLTA", 2);
    for (at, byte) in [
        (delta + 3, 63),                 // offset points inside table
        (delta + 3, 70),                 // offset past final data byte
        (delta + 65, 7),                 // skip past height
        (delta + 67, 6),                 // six repeats after one skipped row
        (last + 71, 0x82),               // only one literal remains before IFF padding
        (last - 1, 63),                  // incomplete offset table
        (payload(b"ANHD", 3) - 1, 39),   // short header, same padded length
        (payload(b"FORM", 2) - 4, 0xff), // oversized nested section
    ] {
        let mut data = FIXED.to_vec();
        data[at] = byte;
        assert!(decode_iff_anim5(&data, &DecodeOptions::default()).is_err(), "mutation at {at}");
    }
    assert!(decode_iff_anim5(&FIXED[..FIXED.len() - 2], &DecodeOptions::default()).is_err());
}

#[test]
fn an_unsupported_late_operation_or_flag_cannot_return_a_partial_animation() {
    let header = payload(b"ANHD", 3);
    for (offset, value) in [(0, 7), (23, 2)] {
        let mut data = FIXED.to_vec();
        data[header + offset] = value;
        assert!(matches!(decode_iff_anim5(&data, &DecodeOptions::default()), Err(CodecError::Unsupported { .. })));
    }
}

#[test]
fn all_retained_frames_share_the_allocation_limit() {
    let mut opts = DecodeOptions::default();
    opts.limits.max_alloc = 4096;
    decode_iff_anim5(FIXED, &opts).unwrap();
    let last_record = &FIXED[payload(b"FORM", 4) - 8..];
    let mut longer = FIXED.to_vec();
    for _ in 0..48 {
        longer.extend_from_slice(last_record);
    }
    let size = u32::try_from(longer.len() - 8).unwrap();
    longer[4..8].copy_from_slice(&size.to_be_bytes());
    assert_eq!(decode_iff_anim5(&longer, &DecodeOptions::default()).unwrap().frames.len(), 52);
    assert!(matches!(decode_iff_anim5(&longer, &opts), Err(CodecError::LimitExceeded(_))));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn corrupted_anim5_inputs_never_panic() {
    craft_media_testkit::hostile::hammer("ANIM-5", PALETTE, 128, |bytes| {
        let mut opts = DecodeOptions::default();
        opts.limits.max_alloc = 1 << 20;
        let _ = decode_iff_anim5(bytes, &opts);
    });
}
