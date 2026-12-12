//! Original procedural CRNG playback inputs, MIT OR Apache-2.0; see ATTRIBUTION.md.
//! Expected permutations follow EA ILBM CRNG (October 1988), not another decoder.
use std::time::Duration;

use craft_image_codecs::{CodecError, IffPaletteCycle};

fn range(rate: i16, flags: u16, low: u8, high: u8) -> [u8; 8] {
    let mut raw = [0; 8];
    raw[2..4].copy_from_slice(&rate.to_be_bytes());
    raw[4..6].copy_from_slice(&flags.to_be_bytes());
    raw[6..].copy_from_slice(&[low, high]);
    raw
}

fn palette() -> [[u8; 3]; 5] {
    [[1, 2, 3], [17, 31, 47], [59, 71, 89], [101, 113, 127], [149, 163, 181]]
}

#[test]
fn iff_cycle_direction_exact_boundaries_and_full_period_preserve_other_entries() {
    let p = palette();
    let forward = [p[0], p[3], p[1], p[2], p[4]];
    let reverse = [p[0], p[2], p[3], p[1], p[4]];
    for (flags, after_step, after_two) in [(1, forward, reverse), (3, reverse, forward)] {
        let cycle = IffPaletteCycle::new(&p, &[range(16384, flags, 1, 3)]).unwrap();
        assert!(cycle.has_cycles());
        assert_eq!(cycle.palette_at(Duration::ZERO).unwrap(), p);
        assert_eq!(cycle.palette_at(Duration::from_nanos(16_666_666)).unwrap(), p);
        assert_eq!(cycle.palette_at(Duration::from_nanos(16_666_667)).unwrap(), after_step);
        assert_eq!(cycle.palette_at(Duration::from_nanos(49_999_999)).unwrap(), after_two);
        assert_eq!(cycle.palette_at(Duration::from_millis(50)).unwrap(), p, "three steps complete a cycle");
        assert_eq!(cycle.initial_palette(), p, "queries do not overwrite the source palette");
    }
}

#[test]
fn iff_cycle_disjoint_ranges_seek_without_frame_partition_or_query_order_dependence() {
    let p = palette();
    let records = [range(8192, 1, 0, 1), range(16384, 3, 2, 4)];
    let cycle = IffPaletteCycle::new(&p, &records).unwrap();
    let reordered = IffPaletteCycle::new(&p, &[records[1], records[0]]).unwrap();
    let at_fifty = [p[1], p[0], p[2], p[3], p[4]]; // 1 normal and 3 reverse steps.
    assert_eq!(cycle.palette_at(Duration::from_millis(50)).unwrap(), at_fifty);
    assert_eq!(cycle.palette_at(Duration::from_millis(67)).unwrap(), [p[0], p[1], p[3], p[4], p[2]], "two normal and four reverse steps");
    let checkpoints = [Duration::from_millis(67), Duration::ZERO, Duration::from_millis(50), Duration::from_secs(1234)];
    for time in checkpoints {
        assert_eq!(cycle.palette_at(time).unwrap(), reordered.palette_at(time).unwrap());
    }
    assert_eq!(cycle.palette_at(Duration::from_millis(50)).unwrap(), at_fifty, "a later query cannot advance earlier phases");
}

#[test]
fn iff_cycle_huge_elapsed_time_uses_modular_phase_without_simulating_ticks() {
    let p = palette();
    for rate in [8192, i16::MAX] {
        let cycle = IffPaletteCycle::new(&p[..4], &[range(rate, 1, 0, 3)]).unwrap();
        // 2^64 seconds gives an integer multiple of four steps for either rate.
        // Duration::MAX is one nanosecond earlier, hence one step short: phase 3.
        assert_eq!(cycle.palette_at(Duration::MAX).unwrap(), [p[1], p[2], p[3], p[0]]);
        assert_eq!(cycle.palette_at(Duration::ZERO).unwrap(), p[..4]);
    }
}

#[test]
fn iff_cycle_fractional_rates_are_not_rounded_to_nominal_frames_or_seconds() {
    let p = palette();
    for (rate, boundary) in [(2730, 100_024_421), (273, 1_000_244_201)] {
        let cycle = IffPaletteCycle::new(&p, &[range(rate, 1, 0, 4)]).unwrap();
        assert_eq!(cycle.palette_at(Duration::from_nanos(boundary - 1)).unwrap(), p);
        assert_eq!(cycle.palette_at(Duration::from_nanos(boundary)).unwrap(), [p[4], p[0], p[1], p[2], p[3]]);
    }
}

#[test]
fn iff_cycle_noop_defaults_and_reserved_words_do_not_suppress_valid_ranges() {
    let p = palette();
    let noops = [range(-1, 0, 8, 2), range(0, 1, 0, 4), range(36, 1, 0, 4), range(2730, 1, 0, 0)];
    let idle = IffPaletteCycle::new(&p, &noops).unwrap();
    assert!(!idle.has_cycles());
    assert_eq!(idle.palette_at(Duration::MAX).unwrap(), p);
    let mut active = range(16384, 1, 0, 4);
    active[..2].copy_from_slice(&0x0906u16.to_be_bytes());
    let mut records = noops.to_vec();
    records.push(active);
    let cycle = IffPaletteCycle::new(&p, &records).unwrap();
    assert!(cycle.has_cycles());
    assert_eq!(cycle.palette_at(Duration::from_nanos(16_666_667)).unwrap(), [p[4], p[0], p[1], p[2], p[3]]);
}

#[test]
fn iff_cycle_refuses_ambiguous_moving_records_without_changing_inputs() {
    let p = palette();
    for records in [
        vec![range(-1, 1, 0, 1)],
        vec![range(16384, 0x8001, 0, 1)],
        vec![range(16384, 1, 3, 1)],
        vec![range(16384, 1, 3, 7)],
        vec![range(8192, 1, 0, 2), range(16384, 3, 2, 4)],
        vec![range(8192, 1, 0, 2), range(8192, 1, 0, 2)],
    ] {
        let before = records.clone();
        assert!(matches!(IffPaletteCycle::new(&p, &records), Err(CodecError::Unsupported { .. })));
        assert_eq!(records, before);
    }
    assert!(matches!(IffPaletteCycle::new(&[], &[]), Err(CodecError::InvalidImage(_))));
    assert!(matches!(IffPaletteCycle::new(&[[0; 3]; 257], &[]), Err(CodecError::InvalidImage(_))));
}
fn drng_stream(raw: &[u8]) -> Vec<u8> {
    [&[0; 4][..], &(raw.len() as u32).to_be_bytes(), raw].concat()
}

#[test]
fn drng_sparse_mixed_cells_match_each_phase_and_keep_other_registers() {
    let p = [[7, 8, 9], [255, 0, 0], [255, 0, 255]];
    let raw = [5, 10, 0x40, 0, 0, 1, 1, 2, 9, 0, 0, 255, 5, 1, 10, 2];
    let cycle = IffPaletteCycle::with_enhanced(&p, &[], &drng_stream(&raw)).unwrap();
    let colors = [[255, 0, 0], [191, 0, 63], [127, 0, 127], [63, 0, 191], [0, 0, 255], [255, 0, 255]];
    for step in [6usize, 0, 5, 2, 1, 3, 4] {
        let elapsed = Duration::from_nanos((step as u64 * 1_000_000_000).div_ceil(60));
        assert_eq!(cycle.palette_at(elapsed).unwrap(), [p[0], colors[(6 - step) % 6], colors[(11 - step) % 6]]);
    }
}

#[test]
fn drng_unsupported_motion_and_corrupt_framing_cannot_produce_a_partial_plan() {
    let p = palette();
    let raw = [0, 1, 0x40, 0, 0, 1, 0, 2, 0, 1, 1, 3];
    assert!(IffPaletteCycle::with_enhanced(&p, &[range(16384, 1, 0, 1)], &drng_stream(&raw)).is_err());
    for (byte, value) in [(0, 2), (5, 9), (7, 3), (8, 2), (10, 0), (11, 9)] {
        let mut bad = raw;
        bad[byte] = value;
        assert!(IffPaletteCycle::with_enhanced(&p, &[], &drng_stream(&bad)).is_err());
    }
    let good = drng_stream(&raw);
    for len in 1..good.len() {
        assert!(IffPaletteCycle::with_enhanced(&p, &[], &good[..len]).is_err());
    }
    let inactive = [0, 2, 0, 36, 0, 8, 0, 1, 0, 0, 0xaa, 0xbb];
    let plan = IffPaletteCycle::with_enhanced(&p, &[], &drng_stream(&inactive)).unwrap();
    assert!(!plan.has_cycles());
    assert_eq!(plan.palette_at(Duration::MAX).unwrap(), p);
}

#[test]
fn drng_wraps_interpolation_and_repeated_register_uses_highest_cell() {
    let p = [[9, 8, 7], [255, 0, 0], [255, 0, 255]];
    let outside = [0, 5, 0x40, 0, 0, 1, 1, 2, 4, 0, 0, 255, 1, 1, 3, 2];
    let cycle = IffPaletteCycle::with_enhanced(&p, &[], &drng_stream(&outside)).unwrap();
    assert_eq!(cycle.palette_at(Duration::from_millis(17)).unwrap(), [p[0], [170, 0, 85], [255, 0, 127]]);
    let repeated = [0, 5, 0x40, 0, 0, 1, 3, 3, 1, 255, 128, 0, 2, 0, 0, 255, 4, 0, 255, 0, 5, 1, 3, 2, 0, 1];
    let cycle = IffPaletteCycle::with_enhanced(&p, &[], &drng_stream(&repeated)).unwrap();
    assert_eq!(cycle.palette_at(Duration::from_millis(17)).unwrap(), [p[0], [0, 255, 0], [0, 0, 255]]);
}
