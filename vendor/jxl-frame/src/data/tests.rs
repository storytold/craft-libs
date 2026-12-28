// Craft patch (tracked splines and patches)
use std::mem::size_of;

use jxl_bitstream::Bitstream;
use jxl_grid::{AllocHandle, AllocTracker};
use jxl_image::ImageHeader;
use jxl_oxide_common::Bundle;

use super::*;
use crate::{Error, FrameHeader};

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

/// An entropy code in which every integer is `symbol` and takes no bits, except the integers of
/// the context `wide`, which are `u32::MAX`.
fn constant_code(contexts: usize, symbol: u64, wide: Option<usize>) -> Fields {
    let clusters = 1 + usize::from(wide.is_some());
    // No LZ77, a plain list of the cluster of each context
    let mut fields = vec![(0, 1), (1, 1), (clusters as u64 - 1, 2)];
    if let Some(wide) = wide {
        fields.extend((0..contexts).map(|context| (u64::from(context == wide), 1)));
    }
    // Prefix code, integers below 32768 without extra bits, or a token for the count of extra bits
    fields.push((1, 1));
    fields.extend(&[(15, 4), (0, 4)][..clusters]);
    // Alphabets of 512 symbols, each with one symbol in use
    fields.extend([(1, 1), (8, 4), (255, 8)].repeat(clusters));
    for symbol in &[symbol, 32][..clusters] {
        fields.extend([(1, 2), (0, 2), (*symbol, 9)]);
    }
    if wide.is_some() {
        fields.push((u64::MAX, 31));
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
    let bytes = pack(&constant_code(10, 3, wide));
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
    for (length, capacity) in [1, 2, 2, 4].into_iter().enumerate() {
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
