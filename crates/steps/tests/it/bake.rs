#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use craft_steps::{Direction, Hit, Row, Swing, bake};

fn busy_row(dir: Direction) -> Row {
    let mut row = Row::new(5, 7, dir);
    row.apply_euclid(4, 7, 1);
    for (i, s) in row.steps.iter_mut().enumerate() {
        s.ratchet = (i % 4) as u8 + 1;
        s.chance = if i % 3 == 0 { 60 } else { 100 };
    }
    row
}

/// Bake is deterministic, rising, inside 0..total and never zero-length.
#[test]
fn bake_is_deterministic_and_bounded() {
    for dir in [Direction::Forward, Direction::Reverse, Direction::PingPong, Direction::Random, Direction::Shuffle] {
        let row = busy_row(dir);
        let (total, st) = (200u64, 24u32);
        for amount in [0.0f32, 0.3, 1.0] {
            let swing = Swing { amount, max_delay: 12 };
            let a: Vec<_> = bake(&row, total, st, 99, swing).collect();
            let b: Vec<_> = bake(&row, total, st, 99, swing).collect();
            assert_eq!(a, b);
            assert!(!a.is_empty());
            assert!(a.windows(2).all(|w| w[0].0 < w[1].0), "{dir:?} {amount}");
            assert!(a.iter().all(|(t, h)| h.len >= 1 && t + u64::from(h.len) <= total * u64::from(st)));
            assert!(a.iter().all(|(t, _)| *t < total * u64::from(st)));
        }
    }
}

/// Bake equals stepping through `position` and `hits` by hand (no swing).
#[test]
fn bake_matches_manual_stepping() {
    let row = busy_row(Direction::PingPong);
    let mut manual = Vec::new();
    for g in 0..100u64 {
        let (idx, pass) = row.position(g, 4);
        let mut out = [Hit::default(); 4];
        let n = row.hits(idx, pass, 4, 24, &mut out);
        manual.extend(out[..n].iter().map(|h| (g * 24 + u64::from(h.offset), *h)));
    }
    assert_eq!(manual, bake(&row, 100, 24, 4, Swing::default()).collect::<Vec<_>>());
}

/// Empty or zero-length input gives nothing.
#[test]
fn bake_edge_cases() {
    let row = busy_row(Direction::Forward);
    assert_eq!(bake(&row, 0, 24, 1, Swing::default()).count(), 0);
    let swing = Swing { amount: 0.5, max_delay: 12 };
    assert_eq!(bake(&row, 50, 0, 1, swing).count(), 0);
}

/// A10: `hits` fills a caller buffer of fixed size (signature check; no allocation possible
/// since only a `&mut [Hit; 4]` and `Copy` values are involved).
#[test]
fn a10_hits_signature_is_fixed_buffer() {
    let f: fn(&Row, usize, u64, u64, u32, &mut [Hit; 4]) -> usize = Row::hits;
    let mut row = Row::new(0, 8, Direction::Forward);
    row.steps[0].on = true;
    let mut out = [Hit::default(); 4];
    assert_eq!(f(&row, 0, 0, 0, 24, &mut out), 1);
    assert_eq!(out[0], Hit { offset: 0, len: 24, velocity: 100 });
}

/// A10 for the swung real-time call (§5.3): same fixed buffer.
#[test]
fn a10_step_hits_signature_is_fixed_buffer() {
    let f: fn(&Row, u64, u64, u32, Swing, &mut [Hit; 4]) -> usize = Row::step_hits;
    let mut row = Row::new(0, 8, Direction::Forward);
    row.steps[1].on = true;
    let mut out = [Hit::default(); 4];
    let swing = Swing { amount: 1.0, max_delay: 12 };
    assert_eq!(f(&row, 1, 0, 24, swing, &mut out), 1);
    assert_eq!((out[0].offset, out[0].len), (12, 12));
}
