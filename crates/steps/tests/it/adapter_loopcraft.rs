//! A9: rebuilt LoopCraft note type (STEP = 24 ticks, PPQ = 96, velocity f32 0..=1).
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use craft_steps::{Direction, Row, Swing, bake, swing_offset};

const STEP: u32 = 24;
const PPQ: u32 = 96;

struct LoopNote {
    start: u32,
    len: u32,
    key: u8,
    vel: f32,
}

#[test]
fn a9_loopcraft_bake_per_feature() {
    assert_eq!(PPQ / 4, STEP);
    for (name, row, amount) in crate::common::feature_rows() {
        let swing = crate::common::third(amount, STEP);
        let baked: Vec<_> = bake(&row, crate::common::STEPS, STEP, 42, swing).collect();
        let notes: Vec<LoopNote> =
            baked.iter().map(|(t, h)| LoopNote { start: *t as u32, len: h.len, key: 36, vel: f32::from(h.velocity) / 127.0 }).collect();
        // pattern start is tick 0: nothing past the pattern end, rising starts
        let end = crate::common::STEPS as u32 * STEP;
        assert!(notes.iter().all(|n| n.start + n.len <= end), "{name}");
        assert!(notes.windows(2).all(|w| w[0].start < w[1].start), "{name}");
        for (n, (_, h)) in notes.iter().zip(&baked) {
            assert!(n.len >= 1 && n.key == 36, "{name}");
            assert!(n.vel > 0.0 && n.vel <= 1.0, "{name}");
            assert_eq!((n.vel * 127.0).round() as u8, h.velocity, "{name}");
        }
        let plain: Vec<(u64, u64)> = notes.iter().map(|n| (u64::from(n.start), u64::from(n.len))).collect();
        crate::common::check(name, &plain, STEP, swing);
    }
}

/// Full swing is LoopCraft's `swing * STEP / 3`.
#[test]
fn full_swing_is_a_third_of_a_step() {
    assert_eq!(swing_offset(1, crate::common::third(1.0, STEP), STEP), 8);
}

/// LoopCraft delays by a fraction of a tick: steps of 24,000 ticks keep its timing for every whole percent.
#[test]
fn finer_ticks_keep_loopcraft_swing() {
    for percent in 0..=100u32 {
        let swing = Swing { amount: percent as f32 / 100.0, max_delay: 8_000 };
        assert_eq!(swing_offset(1, swing, 24_000), percent * 80, "{percent} %");
    }
}

/// A LoopCraft pattern of 64 bars fits in one row.
#[test]
fn a_row_holds_a_64_bar_pattern() {
    let steps = 64 * 16;
    let mut row = Row::new(0, steps, Direction::Forward);
    row.steps[steps - 1].on = true;
    let starts: Vec<u64> = bake(&row, 2 * steps as u64, STEP, 0, Swing::default()).map(|(t, _)| t).collect();
    assert_eq!(starts, [1023 * 24, 2047 * 24]);
}
