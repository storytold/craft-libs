#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use craft_steps::{Direction, Hit, Row, Swing, unit};

fn seq(row: &Row, n: u64) -> Vec<usize> {
    (0..n).map(|g| row.position(g, 3).0).collect()
}

/// A6: a row of length L repeats after L steps; the pass counts the repeats.
#[test]
fn a6_length_repeats() {
    for len in (1..=33usize).chain([1024]) {
        for dir in [Direction::Forward, Direction::Reverse] {
            let row = Row::new(0, len, dir);
            let s = seq(&row, 3 * len as u64);
            assert_eq!(s[..len], s[len..2 * len]);
            assert_eq!(row.position(2 * len as u64, 0).1, 2);
            assert!(s.iter().all(|&i| i < len));
        }
    }
}

/// A6: rows of 3 and 4 line up again after 12 global steps, and not before.
#[test]
fn a6_three_and_four_meet_at_twelve() {
    let a = Row::new(0, 3, Direction::Forward);
    let b = Row::new(0, 4, Direction::Forward);
    let both_zero: Vec<u64> = (1..=12).filter(|&g| a.position(g, 0).0 == 0 && b.position(g, 0).0 == 0).collect();
    assert_eq!(both_zero, vec![12]);
    assert_eq!((a.position(12, 0).0, b.position(12, 0).0), (0, 0));
}

/// A7: Reverse mirrors Forward.
#[test]
fn a7_reverse_is_mirror() {
    for len in (1..=33usize).chain([1024]) {
        let f = Row::new(0, len, Direction::Forward);
        let r = Row::new(0, len, Direction::Reverse);
        for g in 0..100 {
            assert_eq!(f.position(g, 0).0 + r.position(g, 0).0, len - 1);
            assert_eq!(f.position(g, 0).1, r.position(g, 0).1);
        }
    }
}

/// A7: PingPong visits every cell, plays the ends once, period 2L-2.
#[test]
fn a7_pingpong_no_double_ends() {
    for len in (3..=33usize).chain([1024]) {
        let row = Row::new(0, len, Direction::PingPong);
        let period = 2 * len - 2;
        let s = seq(&row, 3 * period as u64);
        assert_eq!(s[..period], s[period..2 * period]);
        assert!(s.windows(2).all(|w| w[0] != w[1]), "repeat at len {len}");
        let up: Vec<usize> = (0..len).collect();
        assert_eq!(s[..len], up[..]);
        assert_eq!(s[len], len - 2);
        assert_eq!(s[period - 1], 1);
        assert_eq!(s[period], 0);
        // Way up and way back are passes of their own.
        assert_eq!(row.position(len as u64 - 1, 0).1, 0);
        assert_eq!(row.position(len as u64, 0).1, 1);
        assert_eq!(row.position(period as u64, 0).1, 2);
    }
}

/// Random: reproducible, in range, depends on the seed, uses the whole row.
#[test]
fn random_direction_is_reproducible() {
    let row = Row::new(4, 8, Direction::Random);
    let a: Vec<usize> = (0..500).map(|g| row.position(g, 11).0).collect();
    let b: Vec<usize> = (0..500).rev().map(|g| row.position(g, 11).0).rev().collect();
    assert_eq!(a, b);
    assert!(a.iter().all(|&i| i < 8));
    let c: Vec<usize> = (0..500).map(|g| row.position(g, 12).0).collect();
    assert_ne!(a, c);
    for want in 0..8 {
        assert!(a.contains(&want));
    }
    assert_eq!(a[5], (unit(11, 4, 5, u64::MAX) * 8.0) as usize);
}

/// Random: the chance of a step does not hang on which step the draw picked.
/// Index and chance once came from the same value, so step 0 at global step 0
/// sounded every time at chance 50 and step 15 never.
#[test]
fn random_direction_keeps_the_chance_per_step() {
    let mut row = Row::new(4, 16, Direction::Random);
    for s in &mut row.steps {
        s.on = true;
        s.chance = 50;
    }
    for g in [0u64, 7, 8, 15] {
        let (mut picked, mut sounded) = (0u32, 0u32);
        for seed in 0..20_000 {
            let (idx, pass) = row.position(g, seed);
            if idx as u64 == g {
                picked += 1;
                sounded += row.hits(idx, pass, seed, 24, &mut [Hit::default(); 4]).min(1) as u32;
            }
        }
        let rate = f64::from(sounded) / f64::from(picked);
        assert!((0.4..0.6).contains(&rate), "g {g}: {rate} of {picked}");
    }
}

/// Random: each global step is its own draw, also for the chance.
#[test]
fn random_direction_counts_every_step_as_a_pass() {
    let row = Row::new(4, 8, Direction::Random);
    for g in 0..50 {
        assert_eq!(row.position(g, 3).1, g);
    }
}

/// Length is at least 1; steps beyond the length never sound, and come back with it.
#[test]
fn length_clamped_and_tail_ignored() {
    assert_eq!(Row::new(0, 0, Direction::Forward).length(), 1);
    assert_eq!(Row::new(0, 99, Direction::Forward).length(), 99);
    let mut row = Row::new(0, 11, Direction::Forward);
    row.steps[10].on = true;
    row.set_length(4);
    let mut out = [Default::default(); 4];
    assert_eq!(row.hits(10, 0, 0, 24, &mut out), 0);
    row.set_length(11);
    assert_eq!(row.hits(10, 0, 0, 24, &mut out), 1);
}

/// PingPong over one or two steps has no inner cells to come back through.
#[test]
fn pingpong_over_one_and_two_steps() {
    assert_eq!(seq(&Row::new(0, 1, Direction::PingPong), 3), [0, 0, 0]);
    assert_eq!(seq(&Row::new(0, 2, Direction::PingPong), 4), [0, 1, 0, 1]);
}

/// A one-cell row runs to the last global step; ping-pong once doubled the step for its pass and overflowed.
#[test]
fn one_step_rows_reach_the_last_global_step() {
    for dir in [Direction::Forward, Direction::Reverse, Direction::PingPong, Direction::Random, Direction::Shuffle] {
        let mut row = Row::new(0, 1, dir);
        row.steps[0].on = true;
        for g in [1 << 63, u64::MAX] {
            assert_eq!(row.position(g, 3), (0, g), "{dir:?}");
            assert_eq!(row.step_hits(g, 3, 24, Swing::default(), &mut [Hit::default(); 4]), 1, "{dir:?}");
        }
    }
}

/// Shuffle: every pass has each step once, so a host can read the row back from the first pass.
#[test]
fn shuffle_plays_each_step_once_per_pass() {
    for len in (1..=33usize).chain([200]) {
        let row = Row::new(4, len, Direction::Shuffle);
        let s = seq(&row, 5 * len as u64);
        for (pass, order) in s.chunks(len).enumerate() {
            let mut sorted = order.to_vec();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..len).collect::<Vec<_>>(), "{len} pass {pass}");
        }
        assert_eq!(row.position(3 * len as u64, 3).1, 3);
    }
}

/// Shuffle: new order per pass, seed and row, and every step is as likely at every place.
#[test]
fn shuffle_orders_are_fair_and_reproducible() {
    let row = Row::new(4, 8, Direction::Shuffle);
    let s = seq(&row, 16);
    assert_eq!(s, seq(&row, 16));
    assert_ne!(s[..8], s[8..]);
    assert_ne!(s, seq(&Row::new(5, 8, Direction::Shuffle), 16));
    assert_ne!(s, (0..16).map(|g| row.position(g, 4).0).collect::<Vec<_>>());
    let four = Row::new(4, 4, Direction::Shuffle);
    let mut count = [[0u32; 4]; 4];
    for g in 0..40_000u64 {
        count[(g % 4) as usize][four.position(g, 9).0] += 1;
    }
    assert!(count.iter().flatten().all(|c| (2300..2700).contains(c)), "{count:?}");
}

/// Shuffle: the chance of a step does not hang on where the pass put it.
#[test]
fn shuffle_keeps_the_chance_per_step() {
    let mut row = Row::new(4, 4, Direction::Shuffle);
    for s in &mut row.steps {
        s.on = true;
        s.chance = 50;
    }
    let mut out = [Hit::default(); 4];
    let mut sounded = [0u32; 4];
    for g in 0..40_000u64 {
        let n = row.step_hits(g, 9, 24, Swing::default(), &mut out);
        sounded[(g % 4) as usize] += n as u32;
    }
    assert!(sounded.iter().all(|c| (4700..5300).contains(c)), "{sounded:?}");
}
