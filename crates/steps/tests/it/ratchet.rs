#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use craft_steps::{Direction, Hit, Row};

fn hits_for(ratchet: u8, step_ticks: u32) -> Vec<Hit> {
    let mut row = Row::new(0, 8, Direction::Forward);
    row.steps[0].on = true;
    row.steps[0].ratchet = ratchet;
    row.steps[0].velocity = 77;
    let mut out = [Hit::default(); 4];
    let n = row.hits(0, 0, 1, step_ticks, &mut out);
    out[..n].to_vec()
}

/// A4: n hits, rising offsets, inside the step, lengths add up to the step.
#[test]
fn a4_ratchet_shape() {
    for step_ticks in [24, 240, 23, 25, 7, 5, 4, 3, 1] {
        for ratchet in 1..=4u8 {
            let hits = hits_for(ratchet, step_ticks);
            let n = u32::from(ratchet).min(step_ticks) as usize;
            assert_eq!(hits.len(), n, "ticks {step_ticks} ratchet {ratchet}");
            for w in hits.windows(2) {
                assert!(w[0].offset < w[1].offset);
                assert_eq!(w[0].offset + w[0].len, w[1].offset);
            }
            let last = hits.last().unwrap();
            assert_eq!(last.offset + last.len, step_ticks);
            assert_eq!(hits[0].offset, 0);
            assert!(hits.iter().all(|h| h.len >= 1 && h.velocity == 77));
            assert_eq!(hits.iter().map(|h| h.len).sum::<u32>(), step_ticks);
        }
    }
}

/// Spec fixes the offsets: floor(k * step / n).
#[test]
fn ratchet_offsets_are_floor() {
    let hits = hits_for(3, 25);
    let offsets: Vec<u32> = hits.iter().map(|h| h.offset).collect();
    assert_eq!(offsets, vec![0, 8, 16]);
    let hits = hits_for(4, 24);
    assert!(hits.iter().all(|h| h.len == 6));
    // A remainder above 1 tells floor(k * t / n) from k * floor(t / n).
    let offsets: Vec<u32> = hits_for(4, 7).iter().map(|h| h.offset).collect();
    assert_eq!(offsets, vec![0, 1, 3, 5]);
}

/// A step shorter than n gives step_ticks hits of length 1.
#[test]
fn short_step_caps_hits() {
    let hits = hits_for(4, 2);
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().all(|h| h.len == 1));
    assert!(hits_for(4, 0).is_empty());
}

/// Out-of-range ratchet and velocity are clamped, never a panic.
#[test]
fn clamps_ratchet_and_velocity() {
    assert_eq!(hits_for(0, 24).len(), 1);
    assert_eq!(hits_for(200, 24).len(), 4);
    let mut row = Row::new(0, 8, Direction::Forward);
    row.steps[0].on = true;
    row.steps[0].velocity = 0;
    let mut out = [Hit::default(); 4];
    assert_eq!(row.hits(0, 0, 0, 24, &mut out), 1);
    assert_eq!(out[0].velocity, 1);
    assert_eq!(row.hits(99, 0, 0, 24, &mut out), 0);
}

/// The decision covers the whole step: all hits or none.
#[test]
fn chance_covers_whole_step() {
    let mut row = Row::new(2, 8, Direction::Forward);
    row.steps[0].on = true;
    row.steps[0].ratchet = 4;
    row.steps[0].chance = 50;
    let mut seen = [false; 2];
    for pass in 0..200 {
        let n = row.hits(0, pass, 5, 24, &mut [Hit::default(); 4]);
        assert!(n == 0 || n == 4);
        seen[usize::from(n == 4)] = true;
    }
    assert!(seen[0] && seen[1]);
}
