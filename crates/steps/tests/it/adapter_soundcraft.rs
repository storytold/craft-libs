//! A9: rebuilt SoundCraft note type (960 ticks per quarter, step = quarter / 4 = 240).
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use craft_steps::{bake, swing_offset};

const TICKS_PER_QUARTER: i64 = 960;
const STEP: u32 = (TICKS_PER_QUARTER / 4) as u32;

struct ClipNote {
    pitch: u8,
    velocity: u8,
    start: i64,
    length: i64,
}

#[test]
fn a9_soundcraft_bake_per_feature() {
    let clip_start = 8 * TICKS_PER_QUARTER; // clip does not start at tick 0
    let clip_len = 4 * 4 * TICKS_PER_QUARTER; // 4 bars
    for (name, row, amount) in crate::common::feature_rows() {
        let swing = crate::common::third(amount, STEP);
        let notes: Vec<ClipNote> = bake(&row, crate::common::STEPS, STEP, 42, swing)
            .map(|(t, h)| ClipNote { pitch: 60, velocity: h.velocity, start: clip_start + t as i64, length: i64::from(h.len) })
            .collect();
        assert!(notes.iter().all(|n| n.start >= clip_start), "{name}");
        assert!(notes.iter().all(|n| n.start + n.length <= clip_start + clip_len), "{name}");
        assert!(notes.windows(2).all(|w| w[0].start < w[1].start), "{name}");
        assert!(notes.iter().all(|n| n.length >= 1 && n.pitch == 60 && n.velocity >= 1), "{name}");
        let plain: Vec<(u64, u64)> = notes.iter().map(|n| ((n.start - clip_start) as u64, n.length as u64)).collect();
        crate::common::check(name, &plain, STEP, swing);
    }
}

/// The delay is `midi.step_swing`'s `(percent * 80 + 50) / 100` at every percent.
#[test]
fn swing_matches_step_swing() {
    for percent in 0..=100u32 {
        let swing = crate::common::third(percent as f32 / 100.0, STEP);
        assert_eq!(swing_offset(1, swing, STEP), (percent * 80 + 50) / 100);
    }
}
