// Craft patch (tracked splines and patches)
use std::mem::size_of;

use jxl_bitstream::Bitstream;
use jxl_grid::{AllocHandle, AllocTracker};
use jxl_image::ImageHeader;
use jxl_oxide_common::Bundle;

use super::*;
use crate::{Error, Frame, FrameContext, FrameHeader};

type Fields = Vec<(u64, usize)>;

/// Packs `(value, bit count)` fields, least significant bit first.
fn pack(fields: &[(u64, usize)]) -> Vec<u8> {
    let bits: Vec<u8> = fields
        .iter()
        .flat_map(|&(value, count)| (0..count).map(move |bit| (value >> bit & 1) as u8))
        .collect();
    let mut bytes: Vec<u8> = bits
        .chunks(8)
        .map(|chunk| chunk.iter().rev().fold(0, |byte, bit| byte << 1 | bit))
        .collect();
    bytes.extend([0; 16]);
    bytes
}

/// Encodes a constant symbol with an optional hybrid integer token for one context.
fn constant_code(contexts: usize, symbol: u64, hybrid: Option<(usize, u64)>) -> Fields {
    let clusters = 1 + usize::from(hybrid.is_some());
    // Disable LZ77 and use a plain list of cluster indices.
    let mut fields = vec![(0, 1)];
    if contexts > 1 {
        fields.extend([(1, 1), (clusters as u64 - 1, 2)]);
    }
    if let Some((hybrid_context, _)) = hybrid {
        fields.extend((0..contexts).map(|context| (u64::from(context == hybrid_context), 1)));
    }
    // Use a prefix code with split exponents of 15 and, for the optional cluster, 0.
    fields.push((1, 1));
    fields.extend(&[(15, 4), (0, 4)][..clusters]);
    // Use alphabets of 512 symbols, each with one symbol in use.
    fields.extend([(1, 1), (8, 4), (255, 8)].repeat(clusters));
    fields.extend([(1, 2), (0, 2), (symbol, 9)]);
    if let Some((_, token)) = hybrid {
        fields.extend([(1, 2), (0, 2), (token, 9)]);
    }
    fields
}

/// The headers of a 256×256 image, and of a frame of the given size.
fn headers(width: u32, height: u32) -> (ImageHeader, FrameHeader) {
    // Signature, size as 32 times 8 with a square ratio, default metadata
    let bytes = pack(&[(0x0aff, 16), (1, 1), (31, 5), (1, 3), (1, 1), (1, 1)]);
    let image_header = ImageHeader::parse(&mut Bitstream::new(&bytes), ()).unwrap();
    let bytes = pack(&[(1, 1)]);
    let mut header = FrameHeader::parse(&mut Bitstream::new(&bytes), &image_header).unwrap();
    header.width = width;
    header.height = height;
    (image_header, header)
}

fn parse_splines(symbol: u64, size: u32, tracker: Option<&AllocTracker>) -> crate::Result<Splines> {
    let (_, header) = headers(size, size);
    let bytes = pack(&constant_code(6, symbol, None));
    Splines::parse(&mut Bitstream::new(&bytes), (&header, tracker))
}

fn parse_patches(wide: Option<usize>, tracker: Option<&AllocTracker>) -> crate::Result<Patches> {
    let (image_header, header) = headers(256, 256);
    let mut fields = constant_code(10, 3, wide.map(|context| (context, 32)));
    if wide.is_some() {
        fields.push((u64::from(u32::MAX), 31));
    }
    let bytes = pack(&fields);
    Patches::parse(
        &mut Bitstream::new(&bytes),
        (&image_header, &header, tracker),
    )
}

#[test]
fn list_growth_is_tracked_and_capped_at_the_declared_count() {
    let tracker = AllocTracker::with_limit(8);
    let mut handle = None;
    let mut list = Vec::<u8>::new();
    for (length, capacity) in [1, 2, 4, 4].into_iter().enumerate() {
        reserve_tracked(&mut list, 5, Some(&tracker), &mut handle).unwrap();
        assert_eq!(list.capacity(), capacity);
        assert!(tracker.alloc::<u8>(8 - capacity).is_ok());
        assert!(tracker.alloc::<u8>(9 - capacity).is_err());
        list.push(length as u8);
    }

    assert!(matches!(
        reserve_tracked(&mut list, 5, Some(&tracker), &mut handle),
        Err(Error::Buffer(_))
    ));
    assert_eq!(list.capacity(), 4);
    tracker.expand_limit(1);
    reserve_tracked(&mut list, 5, Some(&tracker), &mut handle).unwrap();
    assert_eq!(list.capacity(), 5);
    assert!(tracker.alloc::<u8>(4).is_ok());
    assert!(tracker.alloc::<u8>(5).is_err());
    list.push(4);
    assert!(reserve_tracked(&mut list, 5, Some(&tracker), &mut handle).is_err());
    drop(list);
    drop(handle);
    assert!(tracker.alloc::<u8>(9).is_ok());
}

#[test]
fn splines_count_against_the_limit() {
    // There are 101 splines of 101 points each and 102 records in a list with capacity 128.
    let kept = 101 * size_of::<QuantSpline>()
        + 128 * size_of::<AllocHandle>()
        + 101 * 101 * size_of::<(i64, i64)>();
    // The start points and the last spline's old point capacity are still live at the peak.
    let needed = kept + (101 + 64) * size_of::<(i64, i64)>();

    let tracker = AllocTracker::with_limit(needed - 1);
    assert!(matches!(
        parse_splines(100, 256, Some(&tracker)),
        Err(Error::Buffer(_))
    ));

    let tracker = AllocTracker::with_limit(needed);
    let splines = parse_splines(100, 256, Some(&tracker)).unwrap();
    assert_eq!(splines.quant_splines.len(), 101);
    assert!(tracker.alloc::<u8>(needed - kept + 1).is_err());
    assert!(tracker.alloc::<u8>(needed - kept).is_ok());
    drop(splines);
    assert!(tracker.alloc::<u8>(needed).is_ok());
}

#[test]
fn frame_with_more_than_32_bits_of_pixels_keeps_its_splines() {
    assert!(parse_splines(100, 1 << 16, None).is_ok());
}

#[test]
fn control_points_out_of_range_are_an_error() {
    // The distance between the points grows by 250 pixels at each of 500 points.
    let error = parse_splines(500, 4096, None).unwrap_err();
    assert!(error.to_string().contains("out of range"), "{error}");
}

#[test]
fn spline_start_point_must_be_inside_the_coordinate_limit() {
    let (_, header) = headers(8, 8);
    let limit = 1u64 << 23;
    let parse = |token, extra_bits, num_extra_bits| {
        let mut fields = constant_code(6, 0, Some((1, token)));
        fields.extend([(extra_bits, num_extra_bits), (0, num_extra_bits)]);
        let bytes = pack(&fields);
        Splines::parse(&mut Bitstream::new(&bytes), &header)
    };
    let splines = parse(23, (limit >> 1) - 1, 22).unwrap();
    assert_eq!(splines.quant_splines[0].quant_points[0].0, limit as i64 - 1);
    let error = parse(24, 0, 23).unwrap_err();
    assert!(error.to_string().contains("out of range"), "{error}");
}

#[test]
fn spline_area_counts_splines_without_color() {
    let area = |quant_spline, quant_adjust| {
        let splines = Splines {
            quant_splines: vec![quant_spline],
            quant_adjust,
            _alloc_handles: AllocHandles::default(),
        };
        splines.estimate_area(None)
    };

    let colorless = QuantSpline {
        manhattan_distance: 1000,
        ..Default::default()
    };
    assert_eq!(area(colorless.clone(), 0), 32 * 1000);

    let largest = QuantSpline {
        xyb_dct: [[i32::MIN; 32]; 3],
        sigma_dct: [i32::MIN; 32],
        ..colorless
    };
    assert_eq!(area(largest, i32::MIN), u64::MAX);
}

#[test]
fn patches_count_against_the_limit() {
    // Three references have four targets each with one blend mode per target.
    let kept = 3 * size_of::<PatchRef>()
        + 16 * size_of::<AllocHandle>()
        + 12 * (size_of::<PatchTarget>() + size_of::<BlendingModeInformation>());
    // The two old reference slots are still live at the peak.
    let needed = kept + 2 * size_of::<PatchRef>();

    let tracker = AllocTracker::with_limit(needed - 1);
    assert!(matches!(
        parse_patches(None, Some(&tracker)),
        Err(Error::Buffer(_))
    ));

    let tracker = AllocTracker::with_limit(needed);
    let patches = parse_patches(None, Some(&tracker)).unwrap();
    assert_eq!(patches.patches.len(), 3);
    assert!(
        patches
            .patches
            .iter()
            .all(|patch| patch.patch_targets.len() == 4)
    );
    assert!(tracker.alloc::<u8>(needed - kept + 1).is_err());
    assert!(tracker.alloc::<u8>(needed - kept).is_ok());
    drop(patches);
    assert!(tracker.alloc::<u8>(needed).is_ok());
}

#[test]
fn patch_count_does_not_wrap() {
    // Context 7 is the number of patches of one reference.
    let error = parse_patches(Some(7), None).unwrap_err();
    assert!(error.to_string().contains("too many patches"), "{error}");
}

#[test]
fn patch_dimensions_do_not_wrap() {
    let (image, frame) = headers(8, 6);
    // Context 2 encodes both dimensions. The token supplies 31 extra bits for each.
    for (width, height) in [(0x7fff_ffff, 0), (0, 0x7fff_ffff)] {
        let mut fields = constant_code(10, 3, Some((2, 32)));
        fields.extend([(width, 31), (height, 31)]);
        let bytes = pack(&fields);
        let error = Patches::parse(&mut Bitstream::new(&bytes), (&image, &frame)).unwrap_err();
        assert!(
            error.to_string().contains("patch dimension overflow"),
            "{error}"
        );
    }
}

#[test]
fn aggregate_patch_count_is_limited() {
    // A 48-pixel frame allows three references with a total of twelve targets.
    let (image, frame) = headers(8, 6);
    let bytes = pack(&constant_code(10, 3, None));
    let patches = Patches::parse(&mut Bitstream::new(&bytes), (&image, &frame)).unwrap();
    assert_eq!(
        patches
            .patches
            .iter()
            .map(|patch| patch.patch_targets.len())
            .sum::<usize>(),
        12
    );

    // Token 3 and two zero bits give a count of five targets per reference.
    let mut fields = constant_code(10, 3, Some((7, 3)));
    fields.extend([(0, 2); 3]);
    let bytes = pack(&fields);
    let error = Patches::parse(&mut Bitstream::new(&bytes), (&image, &frame)).unwrap_err();
    assert!(error.to_string().contains("too many patches"), "{error}");
}

// Craft patch (single-entry TOC memory errors).
fn lf_global_fields(spline_symbol: u64) -> Fields {
    let mut group = constant_code(6, spline_symbol, None);
    // Use default LF dequantization, HF block context and LF correlation, with a small quantizer.
    group.extend([(1, 1), (0, 15), (1, 1), (1, 1)]);
    group.push((0, 1)); // Omit the global MA tree.
    group
}

/// Encodes a modular image with a local MA tree and all samples zero.
fn zero_modular_fields(use_global_tree: bool) -> Fields {
    // Use default weights and no transforms.
    let mut fields = vec![(u64::from(use_global_tree), 1), (1, 1), (0, 2)];
    if !use_global_tree {
        fields.extend(constant_code(6, 0, None));
        fields.extend(constant_code(1, 0, None));
    }
    fields
}

/// Packs an 8×8 VarDCT frame with splines and a single TOC entry.
fn single_entry_frame(fields: &[(u64, usize)], free_bytes: usize) -> (Frame, AllocTracker) {
    let image_bytes = pack(&[(0x0aff, 16), (1, 1), (0, 5), (1, 3), (1, 1), (1, 1)]);
    let image_header = ImageHeader::parse(&mut Bitstream::new(&image_bytes), ()).unwrap();
    let group = pack(fields);
    let tracker = AllocTracker::with_limit(group.len() + free_bytes);

    let frame_bytes = pack(&[
        // Write an explicit header for a regular VarDCT frame and set the spline flag.
        (0, 4),
        (1, 2),
        (15, 4),
        // Set upsampling, quantization, pass count, crop, blending and last-frame status.
        (0, 2),
        (3, 3),
        (2, 3),
        (0, 2),
        (0, 1),
        (0, 2),
        (1, 1),
        // Use default restoration and omit the name, extensions and TOC permutation.
        (0, 2),
        (1, 1),
        (0, 2),
        (0, 1),
        // Pad to a byte boundary and write the size of the only TOC entry.
        (0, 2),
        (0, 2),
        (group.len() as u64, 10),
    ]);
    let mut frame = Frame::parse(
        &mut Bitstream::new(&frame_bytes),
        FrameContext {
            image_header: std::sync::Arc::new(image_header),
            tracker: Some(&tracker),
            pool: jxl_threadpool::JxlThreadPool::none(),
        },
    )
    .unwrap();
    assert!(frame.toc().is_single_entry());
    assert!(frame.feed_bytes(&group).unwrap().is_empty());
    assert!(frame.is_loading_done());
    (frame, tracker)
}

#[test]
fn single_entry_lf_global_retries_after_tracker_refusal() {
    let (frame, tracker) = single_entry_frame(&lf_global_fields(0), 0);
    for _ in 0..2 {
        assert!(matches!(
            frame.try_parse_lf_global::<i32>(),
            Some(Err(Error::Buffer(_)))
        ));
    }
    tracker.expand_limit(4096);
    assert!(frame.try_parse_lf_global::<i32>().unwrap().is_ok());

    let (malformed, _) = single_entry_frame(&lf_global_fields(16), 4096);
    assert!(matches!(
        malformed.try_parse_lf_global::<i32>(),
        Some(Err(Error::Bitstream(_)))
    ));
    assert!(matches!(
        malformed.try_parse_lf_global::<i32>(),
        Some(Err(Error::HadError))
    ));
}

#[test]
fn single_entry_lf_group_retries_after_tracker_refusal() {
    let frame_fields = |use_global_tree| {
        let mut fields = lf_global_fields(0);
        fields.push((0, 2)); // Use the default LF coefficient precision.
        fields.extend(zero_modular_fields(use_global_tree));
        fields
    };
    let (frame, tracker) = single_entry_frame(&frame_fields(false), 4096);
    let mut lf_global = frame.try_parse_lf_global::<i32>().unwrap().unwrap();
    let vardct = lf_global.vardct.take();
    drop(lf_global);
    let _held = tracker.alloc::<u8>(4096).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            frame.try_parse_lf_group::<i32>(vardct.as_ref(), None, None, 0),
            Some(Err(Error::VarDct(jxl_vardct::Error::Modular(
                jxl_modular::Error::Buffer(_)
            ))))
        ));
    }
    let (malformed, _) = single_entry_frame(&frame_fields(true), 4096);
    let lf_global = malformed.try_parse_lf_global::<i32>().unwrap().unwrap();
    let parse = || malformed.try_parse_lf_group::<i32>(lf_global.vardct.as_ref(), None, None, 0);
    assert!(matches!(parse(), Some(Err(Error::VarDct(_)))));
    assert!(matches!(parse(), Some(Err(Error::HadError))));
}

// Craft patch (memory errors of partial groups).
#[test]
fn partial_lf_group_past_the_limit_is_an_error() {
    // A 512×512 image, so its frame has a TOC entry for each of its seven groups.
    let size = [(0, 1), (0, 2), (511, 9), (1, 3)];
    let image_bytes = pack(&[&[(0x0aff, 16)], &size[..], &[(1, 1), (1, 1)]].concat());
    let image_header = ImageHeader::parse(&mut Bitstream::new(&image_bytes), ()).unwrap();
    let image_header = std::sync::Arc::new(image_header);
    let parse_partial = |use_global_tree, free_bytes| {
        let mut fields = vec![(0, 2)]; // Use the default LF coefficient precision.
        fields.extend(zero_modular_fields(use_global_tree));
        let group = pack(&fields);
        // The LF group is one byte longer than its data. The other groups are empty.
        let mut frame_fields = vec![(1, 1), (0, 7)];
        for entry in 0..7 {
            let size = if entry == 1 { group.len() + 1 } else { 0 };
            frame_fields.extend([(0, 2), (size as u64, 10)]);
        }
        let mut frame = Frame::parse(
            &mut Bitstream::new(&pack(&frame_fields)),
            FrameContext {
                image_header: image_header.clone(),
                tracker: Some(&AllocTracker::with_limit(group.len() + 1 + free_bytes)),
                pool: jxl_threadpool::JxlThreadPool::none(),
            },
        )
        .unwrap();
        assert_eq!(frame.toc().iter_bitstream_order().count(), 7);
        assert!(frame.feed_bytes(&group).unwrap().is_empty());
        frame.try_parse_lf_group::<i32>(None, None, None, 0)
    };
    assert!(matches!(
        parse_partial(false, 0),
        Some(Err(Error::VarDct(jxl_vardct::Error::Modular(
            jxl_modular::Error::Buffer(_)
        ))))
    ));
    // The missing global tree is an error that the rest of the data may explain.
    assert!(parse_partial(true, 1 << 20).is_none());
}

#[test]
fn single_entry_hf_global_retries_after_tracker_refusal() {
    let prepare = |use_global_tree| {
        let mut fields = lf_global_fields(0);
        fields.push((0, 2)); // Use the default LF coefficient precision.
        fields.extend(zero_modular_fields(false)); // Encode the LF coefficients.
        fields.extend(zero_modular_fields(false)); // Encode HF metadata for one 8×8 block.
        // The first dequantization matrix is raw, with a denominator of one.
        fields.extend([(0, 1), (7, 3), (0x3c00, 16)]);
        fields.extend(zero_modular_fields(use_global_tree));

        let (frame, tracker) = single_entry_frame(&fields, 4096);
        let mut lf_global = frame.try_parse_lf_global::<i32>().unwrap().unwrap();
        frame
            .try_parse_lf_group::<i32>(lf_global.vardct.as_ref(), None, None, 0)
            .unwrap()
            .unwrap();
        // HF global uses the LF dequantization state and does not need the spline buffers.
        drop(lf_global.splines.take());
        (frame, tracker, lf_global)
    };
    let (frame, tracker, lf_global) = prepare(false);
    let _held = tracker.alloc::<u8>(4096).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            frame.try_parse_hf_global(Some(&lf_global)),
            Some(Err(Error::VarDct(jxl_vardct::Error::Modular(
                jxl_modular::Error::Buffer(_)
            ))))
        ));
    }

    let (malformed, _, lf_global) = prepare(true);
    let parse = || malformed.try_parse_hf_global(Some(&lf_global));
    assert!(matches!(parse(), Some(Err(Error::VarDct(_)))));
    assert!(matches!(parse(), Some(Err(Error::HadError))));
}
