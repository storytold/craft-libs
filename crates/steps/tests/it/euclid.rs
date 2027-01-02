#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use craft_steps::{Direction, Row, euclid};

fn pulse_positions(p: &[bool], n: usize) -> Vec<usize> {
    (0..n).filter(|&i| p[i]).collect()
}

/// Gaps between consecutive pulses, wrapping round.
fn gaps(p: &[bool], n: usize) -> Vec<usize> {
    let pos = pulse_positions(p, n);
    (0..pos.len()).map(|i| (pos[(i + 1) % pos.len()] + n - pos[i] - 1) % n + 1).collect()
}

/// A5: exactly k pulses, gaps differ by at most 1, first cell on.
#[test]
fn a5_count_and_even_spread() {
    for n in 1..=100 {
        for k in 0..=n {
            let p = euclid(k, n, 0);
            assert_eq!(pulse_positions(&p, n).len(), k, "E({k},{n})");
            assert_eq!(p.len(), n);
            if k > 0 {
                assert!(p[0]);
                let g = gaps(&p, n);
                let (lo, hi) = (g.iter().min().unwrap(), g.iter().max().unwrap());
                assert!(hi - lo <= 1, "E({k},{n}) gaps {g:?}");
                assert_eq!(g.iter().sum::<usize>(), n);
            }
        }
    }
}

/// A5: rotate only shifts right with wrap-round.
#[test]
fn a5_rotate_only_shifts() {
    for n in [3usize, 8, 13, 32] {
        for k in [0usize, 1, 3, n / 2, n] {
            let base = euclid(k, n, 0);
            for r in 0..n {
                let rot = euclid(k, n, r);
                for i in 0..n {
                    assert_eq!(rot[(i + r) % n], base[i]);
                }
            }
        }
    }
}

/// The spec fixes these: Bjorklund's output as Toussaint (2005) lists it.
#[test]
fn matches_the_published_patterns() {
    for (k, n, want) in [
        (2, 5, "x.x.."),
        (3, 7, "x.x.x.."),
        (3, 8, "x..x..x."),
        (4, 9, "x.x.x.x.."),
        (5, 8, "x.xx.xx."),
        (5, 12, "x..x.x..x.x."),
        (7, 16, "x..x.x.x..x.x.x."),
        (2, 3, "x.x"),
        (3, 4, "x.xx"),
        (5, 6, "x.xxxx"),
        (7, 8, "x.xxxxxx"),
    ] {
        let p = euclid(k, n, 0);
        let got: String = p[..n].iter().map(|&on| if on { 'x' } else { '.' }).collect();
        assert_eq!(got, want, "E({k},{n})");
    }
}

/// Out-of-range inputs are clamped, rotate wraps round, never a panic.
#[test]
fn clamps_inputs() {
    assert_eq!(euclid(5, 0, 0), euclid(1, 1, 0));
    assert_eq!(euclid(99, 8, 0), euclid(8, 8, 0));
    assert_eq!(euclid(3, 8, 99), euclid(3, 8, 3));
    assert_eq!(euclid(3, 8, 8), euclid(3, 8, 0));
}

/// Zero steps change nothing; more steps than the row has cells are cut to that number.
#[test]
fn apply_bounds_the_steps_to_the_row() {
    let mut row = Row::new(0, 8, Direction::Forward);
    row.steps[3].on = true;
    let before = row.clone();
    row.apply_euclid(5, 0, 1);
    assert_eq!(row, before);
    // Would never finish if the pattern were built at this length.
    row.apply_euclid(3, usize::MAX, 0);
    assert!(row.steps.iter().map(|s| s.on).eq(euclid(3, 8, 0)));
    // Cells kept past a shortened end are cells too, but only up to `steps`.
    row.set_length(4);
    row.apply_euclid(6, 6, 0);
    assert_eq!(row.length(), 4);
    assert!(row.steps.iter().map(|s| s.on).eq([true, true, true, true, true, true, true, false]));
}

/// Applying to a row sets only `on` of the first `steps` cells.
#[test]
fn apply_leaves_other_fields() {
    let mut row = Row::new(0, 16, Direction::Forward);
    for s in &mut row.steps {
        s.velocity = 55;
        s.chance = 40;
        s.ratchet = 3;
        s.on = true;
    }
    row.apply_euclid(3, 8, 0);
    let p = euclid(3, 8, 0);
    for (i, s) in row.steps.iter().enumerate() {
        assert_eq!((s.velocity, s.chance, s.ratchet), (55, 40, 3));
        assert_eq!(s.on, if i < 8 { p[i] } else { true });
    }
}
