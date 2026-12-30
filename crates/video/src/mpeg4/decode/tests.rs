//! Unit tests for the clean-room MPEG-4 Part 2 decoder.

use crate::mpeg4::common::dct::idct;
use craft_media::bitstream::{BitReader, BitWriter};

use super::headers::{GmcConfig, VolConfig};
use super::headers::{
    VopType, intra_dc_threshold_qp, is_packed_userdata, parse_visual_object, parse_vol, parse_vop_header, read_gmc_trajectory, scan_start_codes,
    try_parse_short_video_header,
};
use super::picture::{dc_scaler, dequant_intra, read_b_macroblock_mode};
use super::{DecodeError, Decoder, Picture, SequenceInfo};
use crate::mpeg4::common::mc::{MbMeta, Plane, chroma_mv_1mv, chroma_mv_4mv, mv_predictor, predict_qpel};
use crate::mpeg4::common::tables::{
    ALT_HORIZONTAL_SCAN, ALT_VERTICAL_SCAN, CBPY, DC_SIZE_CHROMA, DC_SIZE_LUMA, ESCAPE, MCBPC_INTER, MCBPC_INTRA, MVD, ZIGZAG,
};
use crate::mpeg4::common::vlc::{
    BMbType, inter_tcoef, intra_tcoef, read_b_mb_type, read_cbpy, read_dc_diff, read_mcbpc_inter, read_mcbpc_intra, read_mv_component,
};

#[test]
fn scan_tables_are_permutations_and_transpose() {
    for (name, table) in [("zigzag", &ZIGZAG), ("alt_horizontal", &ALT_HORIZONTAL_SCAN), ("alt_vertical", &ALT_VERTICAL_SCAN)] {
        let mut seen = [false; 64];
        for &pos in table {
            assert!(pos < 64, "{name}: out of range index {pos}");
            seen[pos] = true;
        }
        assert!(seen.iter().all(|&s| s), "{name}: not a complete permutation of 0..64");
    }
    for i in 0..64 {
        let h = ALT_HORIZONTAL_SCAN[i];
        let v = ALT_VERTICAL_SCAN[i];
        let (hx, hy) = (h % 8, h / 8);
        let (vx, vy) = (v % 8, v / 8);
        assert_eq!((vx, vy), (hy, hx), "alt_vertical is the transpose of alt_horizontal at index {i}");
    }
}

#[test]
fn mcbpc_and_cbpy_vlc_roundtrip_with_stuffing() {
    for (idx, &(code, len)) in MCBPC_INTRA.iter().enumerate() {
        let mut w = BitWriter::new();
        w.write_bits(1, 9); // stuffing code 0000 0000 1
        w.write_bits(u32::from(code), u32::from(len));
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes);
        let (mb_type, cbpc) = read_mcbpc_intra(&mut r).expect("decode intra mcbpc");
        assert_eq!((mb_type, cbpc), (3 + (idx as u8 / 4), idx as u8 % 4));
    }

    for (idx, &(code, len)) in MCBPC_INTER.iter().enumerate() {
        let mut w = BitWriter::new();
        w.write_bits(1, 9);
        w.write_bits(u32::from(code), u32::from(len));
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes);
        assert_eq!(read_mcbpc_inter(&mut r).expect("stuffing"), None, "stuffing hands control back to the macroblock header");
        let (mb_type, cbpc) = read_mcbpc_inter(&mut r).expect("decode inter mcbpc").expect("not a stuffing code");
        assert_eq!((mb_type, cbpc), (idx as u8 / 4, idx as u8 % 4));
    }

    for (pat, &(code, len)) in CBPY.iter().enumerate() {
        let mut w = BitWriter::new();
        w.write_bits(u32::from(code), u32::from(len));
        let bytes = w.finish();
        let mut r_intra = BitReader::new(&bytes);
        assert_eq!(read_cbpy(&mut r_intra, true).expect("intra cbpy"), pat as u8);
        let mut r_inter = BitReader::new(&bytes);
        assert_eq!(read_cbpy(&mut r_inter, false).expect("inter cbpy"), (pat as u8) ^ 0xF);
    }
}

#[test]
fn dc_differential_and_mvd_roundtrip() {
    for luma in [true, false] {
        let table = if luma { &DC_SIZE_LUMA } else { &DC_SIZE_CHROMA };
        for diff in [-2047i32, -512, -255, -7, -1, 0, 1, 7, 255, 512, 2047] {
            let mut w = BitWriter::new();
            let size = 32 - diff.unsigned_abs().leading_zeros();
            let (code, len) = table[size as usize];
            w.write_bits(u32::from(code), u32::from(len));
            if size > 0 {
                let bits = if diff > 0 { diff } else { diff + (1 << size) - 1 };
                w.write_bits(bits as u32, size);
                if size > 8 {
                    w.write_bit(true);
                }
            }
            let bytes = w.finish();
            let mut r = BitReader::new(&bytes);
            assert_eq!(read_dc_diff(&mut r, luma).expect("read dc diff"), diff);
        }
    }

    // MVD with fcode = 2: range [-64, 63]
    let mut w = BitWriter::new();
    // code = 3, sign = 0 (positive), residual = 1 (1 bit for fcode 2) -> mag = ((3-1)<<1) + 1 + 1 = 6
    let (code, len) = MVD[3];
    w.write_bits(u32::from(code), u32::from(len));
    w.write_bit(false);
    w.write_bits(1, 1);
    let bytes = w.finish();
    let mut r = BitReader::new(&bytes);
    assert_eq!(read_mv_component(&mut r, 10, 2).expect("read mv"), 16);
}

#[test]
fn b_mb_type_and_tcoef_escape_modes_decode() {
    let mut w = BitWriter::new();
    w.write_bit(true); // Direct
    w.write_bits(0b01, 2); // Interpolate
    w.write_bits(0b001, 3); // Backward
    w.write_bits(0b0001, 4); // Forward
    let bytes = w.finish();
    let mut r = BitReader::new(&bytes);
    assert_eq!(read_b_mb_type(&mut r).expect("direct"), BMbType::Direct);
    assert_eq!(read_b_mb_type(&mut r).expect("interp"), BMbType::Interpolate);
    assert_eq!(read_b_mb_type(&mut r).expect("bwd"), BMbType::Backward);
    assert_eq!(read_b_mb_type(&mut r).expect("fwd"), BMbType::Forward);

    // Escape mode 3: `0000 011` + `11` + last(1) + run(6 = 5) + marker(1) + level(12 = -300) + marker(1)
    let mut w = BitWriter::new();
    w.write_bits(u32::from(ESCAPE.0), u32::from(ESCAPE.1));
    w.write_bits(0b11, 2);
    w.write_bit(true);
    w.write_bits(5, 6);
    w.write_bit(true);
    w.write_bits((-300i32 as u32) & 0xFFF, 12);
    w.write_bit(true);
    let bytes = w.finish();
    let mut r = BitReader::new(&bytes);
    assert_eq!(intra_tcoef().read_event(&mut r, false).expect("escape 3"), (true, 5, -300));
    let mut r2 = BitReader::new(&bytes);
    assert_eq!(inter_tcoef().read_event(&mut r2, false).expect("inter escape 3"), (true, 5, -300));
}

#[test]
fn chroma_4mv_and_spatial_predictor_respect_slices() {
    // 4 luma vectors summing to 16 in x (+2 half-pel) and -15 in y (-2 half-pel per Table 7-6)
    let mvs = [(4, -4), (4, -4), (4, -4), (4, -3)];
    assert_eq!(chroma_mv_4mv(&mvs, false), (2, -2));
    assert_eq!(chroma_mv_1mv((4, -2), true), (1, -1));

    let mut mbs = vec![MbMeta::default(); 4];
    mbs[0] = MbMeta { not_coded: false, intra: false, is_4mv: false, mvs: [(6, -4); 4], slice_id: 0 };
    mbs[1] = MbMeta { not_coded: false, intra: false, is_4mv: false, mvs: [(10, 2); 4], slice_id: 1 };
    // Macroblock 1 is in slice_id 1, so left neighbour (mb 0 in slice_id 0) is excluded -> (0, 0).
    assert_eq!(mv_predictor(&mbs, (2, 2), (1, 0), 0, 1), (0, 0));
    // If in slice_id 0, only left neighbour (mb 0) is inside VOP -> predictor is single valid neighbour (6, -4).
    assert_eq!(mv_predictor(&mbs, (2, 2), (1, 0), 0, 0), (6, -4));
}

#[test]
fn qpel_prediction_preserves_flat_plane() {
    let plane = Plane::new(32, 32, 77);
    let mut out = [0u8; 256];
    for qx in 0..4 {
        for qy in 0..4 {
            predict_qpel(&plane, 4, 4, (qx, qy), 16, false, &mut out);
            assert!(out.iter().all(|&v| v == 77), "flat plane at qpel ({qx}, {qy})");
        }
    }
}

#[test]
fn short_video_header_and_packed_userdata_parse() {
    assert!(is_packed_userdata(b"DivX503b1393p\0"));
    assert!(!is_packed_userdata(b"DivX503b1393n\0"));
    assert_eq!(intra_dc_threshold_qp(0), 99);
    assert_eq!(intra_dc_threshold_qp(1), 13);
    assert_eq!(intra_dc_threshold_qp(7), 1);

    // Build an H.263 short video header for sub-QCIF (128x96, format 1), I-picture, quant 5.
    let mut w = BitWriter::new();
    w.write_bits(0x20, 22); // short_video_start_marker
    w.write_bits(7, 8); // temporal_reference
    w.write_bit(true); // marker
    w.write_bit(false); // zero
    w.write_bit(false); // split_screen
    w.write_bit(false); // doc_camera
    w.write_bit(false); // freeze_release
    w.write_bits(1, 3); // source_format = 1 (128x96)
    w.write_bit(false); // I-picture
    w.write_bits(0, 4); // reserved zeros
    w.write_bits(5, 5); // quant = 5
    w.write_bit(false); // cpm = 0
    w.write_bit(false); // pei = 0
    w.write_bits(0, 16); // padding
    let bytes = w.finish();
    let mut r = BitReader::new(&bytes);
    let (vol, vop) = try_parse_short_video_header(&mut r).expect("parse").expect("short header");
    assert_eq!((vol.width, vol.height), (128, 96));
    assert_eq!(vop.coding_type, VopType::I);
    assert_eq!(vop.quant, 5);
}

#[test]
fn hostile_and_malformed_inputs_return_errors_never_panic() {
    let mut dec = Decoder::new();
    assert!(dec.decode(&[], 0).expect("empty packet is ok").is_empty());
    assert!(dec.decode(&[0xde, 0xad, 0xbe, 0xef], 0).is_err());
    // VOP before VOL
    assert!(dec.decode(&[0, 0, 1, 0xB6, 0, 0], 0).is_err());
    // Configuration holding a VOP start code must be rejected
    assert!(dec.configure(&[0, 0, 1, 0xB6, 0]).is_err());

    let _ =
        (dc_scaler(8, true), idct(&mut [0; 64]), scan_start_codes(&[0, 0, 1, 0xB0, 3]), parse_visual_object(&[0]), parse_vol(&[0]), parse_vop_header);
    let _ = DecodeError::Invalid("test".into());
}

fn plain_vol(interlaced: bool) -> VolConfig {
    VolConfig {
        width: 64,
        height: 48,
        sar: (1, 1),
        time_increment_resolution: 30,
        fixed_time_increment: None,
        low_delay: true,
        interlaced,
        quant_type: true,
        intra_quant_mat: [255; 64],
        nonintra_quant_mat: [255; 64],
        quarter_sample: false,
        resync_marker_disable: false,
        gmc: None::<GmcConfig>,
        short_header: false,
    }
}

#[test]
fn matrix_dequantisation_of_extreme_levels_saturates() {
    let vol = plain_vol(false);
    let mut levels = [0i32; 64];
    levels[1..].fill(i32::MAX / 4);
    let mut deq = [0i32; 64];
    dequant_intra(&levels, 31, 8, &vol, &mut deq);
    assert!(deq[1..].iter().all(|&c| c == 2047));
}

#[test]
fn intra_dc_threshold_precedes_the_interlace_flags() {
    let vol = plain_vol(true);
    let mut w = BitWriter::new();
    w.write_bits(0, 2); // I-VOP
    w.write_bit(false); // modulo_time_base end
    w.write_bit(true); // marker
    w.write_bits(3, 5); // vop_time_increment
    w.write_bit(true); // marker
    w.write_bit(true); // vop_coded
    w.write_bits(0, 3); // intra_dc_vlc_thr: DC VLC for the whole VOP
    w.write_bit(true); // top_field_first
    w.write_bit(false); // alternate_vertical_scan
    w.write_bits(5, 5); // vop_quant
    w.write_bits(0, 16);
    let bytes = w.finish();
    let mut r = BitReader::new(&bytes);
    let vop = parse_vop_header(&mut r, &vol).expect("header");
    assert_eq!(vop.intra_dc_vlc_thr_qp, intra_dc_threshold_qp(0));
    assert!(vop.top_field_first);
    assert!(!vop.alternate_vertical_scan);
    assert_eq!(vop.quant, 5);
}

#[test]
fn gmc_duv_components_each_consume_their_marker_bit() {
    let mut vol = plain_vol(false);
    vol.gmc = Some(GmcConfig { warping_points: 1, warping_accuracy: 0 });
    let mut w = BitWriter::new();
    w.write_bits(3, 2); // S(GMC)-VOP
    w.write_bit(false); // modulo_time_base
    w.write_bit(true); // marker
    w.write_bits(1, 5); // vop_time_increment
    w.write_bit(true); // marker
    w.write_bit(true); // vop_coded
    w.write_bit(false); // rounding
    w.write_bits(0, 3); // intra_dc_vlc_thr
    // dx = +2 (size 2: prefix 011, value 10, marker 1)
    w.write_bits(0b011, 3);
    w.write_bits(0b10, 2);
    w.write_bit(true);
    // dy = -1 (size 1: prefix 010, value 0, marker 1)
    w.write_bits(0b010, 3);
    w.write_bits(0b0, 1);
    w.write_bit(true);
    w.write_bits(5, 5); // vop_quant = 5
    w.write_bits(1, 3); // fcode_forward = 1
    w.write_bits(0, 16);
    let bytes = w.finish();
    let mut r = BitReader::new(&bytes);
    let vop = parse_vop_header(&mut r, &vol).expect("parse S-VOP header");
    assert_eq!(vop.gmc_mv, (2, -1));
    assert_eq!(vop.quant, 5);
}

fn gmc_vol_bytes(warping_points: u8) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_bit(false); // random_accessible_vol
    w.write_bits(1, 8); // video_object_type_indication
    w.write_bit(true);
    w.write_bits(2, 4); // is_visual_object_type 2 bits of sprite_enable
    w.write_bits(0, 3); // video_object_layer_priority
    w.write_bits(1, 4); // square pixels
    w.write_bit(false); // vol_control_parameters
    w.write_bits(0, 2); // rectangular video
    w.write_bit(true);
    w.write_bits(30, 16); // vop_time_increment_resolution
    w.write_bit(true);
    w.write_bit(false); // fixed_vop_rate
    w.write_bit(true);
    w.write_bits(64, 13);
    w.write_bit(true);
    w.write_bits(48, 13);
    w.write_bit(true);
    w.write_bit(false); // progressive
    w.write_bit(true); // obmc_disable
    w.write_bits(2, 2); // sprite_enable = GMC
    w.write_bits(u32::from(warping_points), 6);
    w.write_bits(0, 2); // 1/2-pel warping accuracy
    w.write_bit(false); // brightness_change
    w.write_bit(false); // quant_precision absent
    w.write_bit(false); // H.263 quantisation
    w.write_bit(false); // quarter_sample
    w.write_bit(true); // complexity_estimation_disable
    w.write_bit(true); // resync_marker_disable
    w.write_bit(false); // data_partitioned
    w.write_bit(false); // NEWPRED
    w.write_bit(false); // reduced_resolution
    w.write_bit(false); // scalability
    w.finish()
}

#[test]
fn gmc_vol_field_is_literal_sprite_warping_points_count() {
    for points in 0..=3 {
        let vol = parse_vol(&gmc_vol_bytes(points)).expect("parse GMC VOL");
        assert_eq!(vol.gmc.expect("GMC config").warping_points, points);
        assert!(!vol.quarter_sample, "later fields remain aligned");
    }
    let err = parse_vol(&gmc_vol_bytes(4)).expect_err("four-point GMC is invalid");
    assert!(err.to_string().contains("warping points"), "{err}");
}

#[test]
fn gmc_trajectory_handles_zero_one_and_unsupported_counts() {
    let mut vol = plain_vol(false);
    vol.gmc = Some(GmcConfig { warping_points: 0, warping_accuracy: 0 });
    let mut zero_pairs = BitWriter::new();
    zero_pairs.write_bits(0b10100, 5);
    let zero_pairs = zero_pairs.finish();
    let mut r = BitReader::new(&zero_pairs);
    assert_eq!(read_gmc_trajectory(&mut r, &vol).expect("zero duv pairs"), (0, 0));
    assert_eq!(r.read_bits(5).expect("aligned sentinel"), 0b10100);

    vol.gmc = Some(GmcConfig { warping_points: 1, warping_accuracy: 0 });
    let mut one_pair = BitWriter::new();
    one_pair.write_bits(0, 2); // dx = 0
    one_pair.write_bits(0, 2); // dy = 0
    one_pair.write_bits(0b10100, 5);
    let one_pair = one_pair.finish();
    let mut r = BitReader::new(&one_pair);
    assert_eq!(read_gmc_trajectory(&mut r, &vol).expect("one duv pair"), (0, 0));
    assert_eq!(r.read_bits(5).expect("aligned sentinel"), 0b10100);

    for points in [2u8, 3u8] {
        vol.gmc = Some(GmcConfig { warping_points: points, warping_accuracy: 0 });
        let mut r = BitReader::new(&one_pair);
        let err = read_gmc_trajectory(&mut r, &vol).expect_err("multi-point GMC is unsupported");
        assert!(err.to_string().contains(&format!("{points} warping points")), "{err}");
    }
}

#[test]
fn malformed_and_truncated_gmc_trajectories_are_errors() {
    let mut vol = plain_vol(false);
    vol.gmc = Some(GmcConfig { warping_points: 1, warping_accuracy: 0 });

    // A two-bit component followed by a false marker is invalid.
    let mut malformed = BitWriter::new();
    malformed.write_bits(0b011, 3);
    malformed.write_bits(0b10, 2);
    malformed.write_bit(false);
    let bytes = malformed.finish();
    assert!(read_gmc_trajectory(&mut BitReader::new(&bytes), &vol).is_err());

    // End after the second component's size/value, omitting its marker.
    let mut truncated = BitWriter::new();
    truncated.write_bits(0, 2); // dx = 0
    truncated.write_bits(0b011, 3);
    truncated.write_bits(0b10, 2);
    let truncated = truncated.finish();
    assert!(read_gmc_trajectory(&mut BitReader::new(&truncated), &vol).is_err());

    let vol_bytes = gmc_vol_bytes(1);
    for len in 0..vol_bytes.len() {
        assert!(parse_vol(&vol_bytes[..len]).is_err(), "truncated GMC VOL at {len} bytes");
    }
}

#[test]
fn b_macroblock_mode_reads_mb_type_before_cbpb() {
    let mut w = BitWriter::new();
    w.write_bit(false); // modb_1
    w.write_bit(false); // modb_2: cbpb is present
    w.write_bits(0b01, 2); // mb_type: interpolate
    w.write_bits(0b101001, 6); // cbpb
    w.write_bits(0b101, 3); // alignment sentinel
    let bytes = w.finish();
    let mut r = BitReader::new(&bytes);
    assert_eq!(read_b_macroblock_mode(&mut r).expect("coded B macroblock"), (BMbType::Interpolate, 0b101001, false));
    assert_eq!(r.read_bits(3).expect("sentinel"), 0b101);

    let mut w = BitWriter::new();
    w.write_bit(false); // modb_1
    w.write_bit(true); // modb_2: no cbpb
    w.write_bit(true); // direct mb_type
    w.write_bits(0b110, 3);
    let bytes = w.finish();
    let mut r = BitReader::new(&bytes);
    assert_eq!(read_b_macroblock_mode(&mut r).expect("explicit direct B macroblock"), (BMbType::Direct, 0, false));
    assert_eq!(r.read_bits(3).expect("sentinel"), 0b110);
}

#[test]
fn b_macroblock_mode_rejects_truncated_fields() {
    assert!(read_b_macroblock_mode(&mut BitReader::new(&[])).is_err());
    assert!(read_b_macroblock_mode(&mut BitReader::new(&[0])).is_err());
    assert!(read_b_macroblock_mode(&mut BitReader::new(&[0b0100_0000])).is_err());
}

#[test]
fn reset_discards_pictures_held_for_delivery() {
    let info = std::sync::Arc::new(SequenceInfo {
        width: 2,
        height: 2,
        profile_and_level: None,
        sar: (1, 1),
        color: None,
        low_delay: false,
        interlaced: false,
        quarter_sample: false,
        time_increment_resolution: 30,
        fixed_time_increment: None,
    });
    let picture = Picture {
        width: 2,
        height: 2,
        y: vec![1, 2, 3, 4],
        u: vec![1],
        v: vec![1],
        pts: 7,
        vop_type: VopType::P,
        interlaced: false,
        top_field_first: false,
        info,
    };
    let mut dec = Decoder::new();
    dec.held.push(picture);
    dec.reset();
    assert!(dec.held.is_empty());
    assert!(dec.flush().is_empty());
}

fn minimal_vol_packet(width: u32, height: u32, aspect_ratio_info: u8, low_delay: bool) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_bit(false); // random_accessible_vol
    w.write_bits(1, 8); // video_object_type_indication (Simple)
    w.write_bit(false); // is_object_layer_identifier
    w.write_bits(u32::from(aspect_ratio_info), 4);
    w.write_bit(true); // vol_control_parameters
    w.write_bits(1, 2); // chroma_format = 4:2:0
    w.write_bit(low_delay);
    w.write_bit(false); // vbv_parameters
    w.write_bits(0, 2); // rectangular video
    w.write_bit(true); // marker
    w.write_bits(30, 16); // vop_time_increment_resolution (5 bits)
    w.write_bit(true); // marker
    w.write_bit(false); // fixed_vop_rate
    w.write_bit(true); // marker
    w.write_bits(width, 13);
    w.write_bit(true); // marker
    w.write_bits(height, 13);
    w.write_bit(true); // marker
    w.write_bit(false); // interlaced
    w.write_bit(true); // obmc_disable
    w.write_bit(false); // sprite_enable (1 bit for verid=1)
    w.write_bit(false); // not_8_bit
    w.write_bit(false); // quant_type = H.263
    w.write_bit(true); // complexity_estimation_disable
    w.write_bit(true); // resync_marker_disable
    w.write_bit(false); // data_partitioned
    w.write_bit(false); // scalability
    let mut out = vec![0, 0, 1, 0x20];
    out.extend_from_slice(&w.finish());
    out
}

fn minimal_16x16_i_vop(time_increment: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_bits(0, 2); // I-VOP
    w.write_bit(false); // modulo_time_base
    w.write_bit(true); // marker
    w.write_bits(time_increment, 5);
    w.write_bit(true); // marker
    w.write_bit(true); // vop_coded
    w.write_bits(0, 3); // intra_dc_vlc_thr
    w.write_bits(4, 5); // vop_quant
    // Single 16x16 intra MB: MCBPC intra with cbpc=0 ("1"), ac_pred_flag=0, CBPY all zero ("0011"),
    // and DC diff = 0 for 4 luma blocks ("011") + 2 chroma blocks ("00").
    w.write_bit(true); // MCBPC intra, cbpc=0
    w.write_bit(false); // ac_pred_flag
    w.write_bits(0b0011, 4); // CBPY = 0
    for _ in 0..4 {
        w.write_bits(0b011, 3); // luma DC size 0
    }
    for _ in 0..2 {
        w.write_bits(0b11, 2); // chroma DC size 0
    }
    let mut out = vec![0, 0, 1, 0xB6];
    out.extend_from_slice(&w.finish());
    out
}

fn minimal_16x16_skipped_p_vop(time_increment: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_bits(1, 2); // P-VOP
    w.write_bit(false); // modulo_time_base
    w.write_bit(true); // marker
    w.write_bits(time_increment, 5);
    w.write_bit(true); // marker
    w.write_bit(true); // vop_coded
    w.write_bit(false); // rounding
    w.write_bits(0, 3); // intra_dc_vlc_thr
    w.write_bits(4, 5); // vop_quant
    w.write_bits(1, 3); // fcode_forward
    w.write_bit(true); // not_coded = 1 (single skipped MB)
    let mut out = vec![0, 0, 1, 0xB6];
    out.extend_from_slice(&w.finish());
    out
}

fn minimal_16x16_skipped_b_vop(time_increment: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_bits(2, 2); // B-VOP
    w.write_bit(false); // modulo_time_base
    w.write_bit(true); // marker
    w.write_bits(time_increment, 5);
    w.write_bit(true); // marker
    w.write_bit(true); // vop_coded
    w.write_bits(0, 3); // intra_dc_vlc_thr
    w.write_bits(4, 5); // vop_quant
    w.write_bits(1, 3); // fcode_forward
    w.write_bits(1, 3); // fcode_backward
    w.write_bit(true); // modb_1 = 1 (skipped direct MB)
    let mut out = vec![0, 0, 1, 0xB6];
    out.extend_from_slice(&w.finish());
    out
}

fn minimal_uncoded_nvop(time_increment: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_bits(1, 2); // P-VOP (uncoded N-VOP placeholder)
    w.write_bit(false); // modulo_time_base
    w.write_bit(true); // marker
    w.write_bits(time_increment, 5);
    w.write_bit(true); // marker
    w.write_bit(false); // vop_coded = 0
    let mut out = vec![0, 0, 1, 0xB6];
    out.extend_from_slice(&w.finish());
    out
}

fn minimal_visual_object_with_color(primaries: u8, transfer: u8, matrix: u8) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_bit(false); // is_visual_object_identifier
    w.write_bits(1, 4); // visual_object_type = video ID
    w.write_bit(true); // video_signal_type
    w.write_bits(5, 3); // video_format = unspecified
    w.write_bit(false); // video_range = limited
    w.write_bit(true); // colour_description
    w.write_bits(u32::from(primaries), 8);
    w.write_bits(u32::from(transfer), 8);
    w.write_bits(u32::from(matrix), 8);
    let mut out = vec![0, 0, 1, 0xB5];
    out.extend_from_slice(&w.finish());
    out
}

#[test]
fn delayed_anchor_keeps_its_original_sar_and_colour_metadata() {
    let mut dec = Decoder::new();
    let mut first_pkt = minimal_vol_packet(16, 16, 1, false); // SAR 1:1, no colour tags
    first_pkt.extend_from_slice(&minimal_16x16_i_vop(0));
    assert!(dec.decode(&first_pkt, 0).expect("decode I-VOP").is_empty(), "non-low-delay anchor is held");

    // Same-size VOL changes SAR to 16:11 (code 3) and VisualObject adds BT.709 colour tags
    // before the next anchor releases the held I-VOP.
    let mut second_pkt = minimal_visual_object_with_color(1, 1, 1);
    second_pkt.extend_from_slice(&minimal_vol_packet(16, 16, 3, false));
    second_pkt.extend_from_slice(&minimal_16x16_skipped_p_vop(2));
    let out = dec.decode(&second_pkt, 2).expect("decode P-VOP");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].pts, 0);
    assert_eq!(out[0].info.sar, (1, 1));
    assert_eq!(out[0].info.color, None);

    let flushed = dec.flush();
    assert_eq!(flushed.len(), 1);
    assert_eq!(flushed[0].pts, 2);
    assert_eq!(flushed[0].info.sar, (10, 11));
    assert_eq!(flushed[0].info.color, Some(super::ColorDescription { full_range: false, primaries: 1, transfer: 1, matrix: 1 }));
}

#[test]
fn packed_nvop_placeholder_publishes_held_anchor_with_placeholder_pts() {
    let mut dec = Decoder::new();
    let mut init = minimal_vol_packet(16, 16, 1, false);
    init.extend_from_slice(&minimal_16x16_i_vop(0));
    assert!(dec.decode(&init, 0).expect("decode I-VOP").is_empty());

    // Packed [P, B] packet at pts=10 releases I-VOP (pts=0) and B-VOP (pts=10), holding P-VOP.
    let mut packed = minimal_16x16_skipped_p_vop(2);
    packed.extend_from_slice(&minimal_16x16_skipped_b_vop(1));
    let out = dec.decode(&packed, 10).expect("decode packed [P, B]");
    assert_eq!(out.len(), 2);
    assert_eq!((out[0].vop_type, out[0].pts), (VopType::I, 0));
    assert_eq!((out[1].vop_type, out[1].pts), (VopType::B, 10));

    // Uncoded N-VOP placeholder at pts=20 releases the held P-VOP with the placeholder's pts.
    let placeholder = minimal_uncoded_nvop(2);
    let released = dec.decode(&placeholder, 20).expect("decode N-VOP placeholder");
    assert_eq!(released.len(), 1);
    assert_eq!((released[0].vop_type, released[0].pts), (VopType::P, 20));
    assert_ne!(released[0].pts, out[1].pts);

    // A packet with two B-VOPs has a second placeholder, which shows nothing new.
    assert!(dec.decode(&placeholder, 30).expect("decode second placeholder").is_empty());
}
