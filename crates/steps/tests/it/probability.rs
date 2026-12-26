#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use craft_steps::{Direction, Hit, Row, unit};

fn row_with(chance: u8) -> Row {
    let mut row = Row::new(1, 16, Direction::Forward);
    row.steps[0].on = true;
    row.steps[0].chance = chance;
    row
}

fn count(row: &Row, seed: u64, pass: u64) -> usize {
    row.hits(0, pass, seed, 24, &mut [Hit::default(); 4])
}

/// A1: chance 100 always sounds, chance 0 never; off steps never sound.
#[test]
fn a1_chance_extremes() {
    let always = row_with(100);
    let never = row_with(0);
    let mut off = row_with(100);
    off.steps[0].on = false;
    for pass in 0..2000 {
        assert_eq!(count(&always, 7, pass), 1);
        assert_eq!(count(&never, 7, pass), 0);
        assert_eq!(count(&off, 7, pass), 0);
    }
}

/// A2: same inputs, same answer in any order; another pass changes something.
#[test]
fn a2_stateless_and_pass_sensitive() {
    let row = row_with(50);
    let forward: Vec<usize> = (0..200).map(|p| count(&row, 9, p)).collect();
    let backward: Vec<usize> = (0..200).rev().map(|p| count(&row, 9, p)).collect();
    let mut rev = backward;
    rev.reverse();
    assert_eq!(forward, rev);
    assert!(forward.contains(&0) && forward.contains(&1));
    assert_ne!(unit(9, 1, 0, 0), unit(9, 1, 0, 1));
    assert_ne!(unit(9, 1, 0, 0), unit(10, 1, 0, 0));
    assert_ne!(unit(9, 1, 0, 0), unit(9, 2, 0, 0));
    assert_ne!(unit(9, 1, 0, 0), unit(9, 1, 1, 0));
    assert_eq!(unit(9, 1, 3, 4), unit(9, 1, 3, 4));
}

/// A3: 10 000 passes land within 2 percentage points of the chance.
#[test]
fn a3_rate_within_two_percent() {
    for chance in [10u8, 25, 50, 75, 90] {
        let row = row_with(chance);
        let n = 10_000u64;
        let hit: u64 = (0..n).map(|p| count(&row, 12345, p) as u64).sum();
        let rate = hit as f64 / n as f64;
        assert!((rate - f64::from(chance) / 100.0).abs() <= 0.02, "chance {chance}: {rate}");
    }
}

/// PingPong: an inner cell's two visits in one period draw their chance apart.
#[test]
fn pingpong_visits_draw_apart() {
    let mut row = Row::new(1, 3, Direction::PingPong);
    row.steps[1].on = true;
    row.steps[1].chance = 50;
    let hits = |g: u64| row.step_hits(g, 5, 24, craft_steps::Swing::default(), &mut [Hit::default(); 4]);
    // Period 4: cell 1 at global steps 1 (up) and 3 (back).
    let apart = (0..200u64).filter(|p| hits(4 * p + 1) != hits(4 * p + 3)).count();
    assert!(apart > 50, "visits agree too often: {apart} of 200 apart");
}

/// unit stays in [0, 1).
#[test]
fn unit_in_range() {
    for i in 0..10_000 {
        let u = unit(i, 3, i * 7, i / 3);
        assert!((0.0..1.0).contains(&u));
    }
}

/// The next seed does not give a row the draws of the row below it.
#[test]
fn next_seed_is_not_the_neighbour_row() {
    for seed in 0..100 {
        for row in 0..15 {
            assert!((0..16).all(|step| unit(seed + 1, row, step, 0) != unit(seed, row + 1, step, 0)), "seed {seed}, row {row}");
            let order = |seed, id| {
                let row = Row::new(id, 16, Direction::Shuffle);
                (0..16).map(|g| row.position(g, seed).0).collect::<Vec<_>>()
            };
            assert_ne!(order(seed + 1, row), order(seed, row + 1), "seed {seed}, row {row}");
        }
    }
}

/// Saved songs keep their notes: these values were worked out apart from this crate and must not change.
#[test]
fn a_saved_seed_keeps_its_notes() {
    let mut row = Row::new(1, 16, Direction::Forward);
    for s in &mut row.steps {
        s.on = true;
        s.chance = 50;
    }
    let sounding: Vec<usize> = (0..16).filter(|&i| row.hits(i, 0, 7, 24, &mut [Hit::default(); 4]) == 1).collect();
    assert_eq!(sounding, [3, 4, 7, 8, 9, 11, 12, 14, 15]);
    let order = |dir| {
        let row = Row::new(1, 8, dir);
        (0..16).map(|g| row.position(g, 7).0).collect::<Vec<_>>()
    };
    assert_eq!(order(Direction::Random), [0, 5, 1, 4, 7, 5, 5, 0, 7, 1, 6, 6, 6, 2, 5, 2]);
    assert_eq!(order(Direction::Shuffle), [5, 3, 1, 4, 6, 7, 2, 0, 0, 6, 3, 4, 1, 5, 7, 2]);
}
