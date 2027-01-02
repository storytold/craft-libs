//! Shared feature rows and per-feature checks for the adapter tests.
#![allow(dead_code, clippy::indexing_slicing, clippy::panic)]
use craft_steps::{Direction, Row, Swing, euclid, swing_offset};

/// Global steps every adapter test bakes: 4 bars of sixteenths.
pub const STEPS: u64 = 64;

/// Swing as both apps have it: up to a third of a step.
pub fn third(amount: f32, step: u32) -> Swing {
    Swing { amount, max_delay: step / 3 }
}

/// (name, row, swing amount): one row per feature.
pub fn feature_rows() -> Vec<(&'static str, Row, f32)> {
    let mut v = Vec::new();
    let mut p = Row::new(1, 16, Direction::Forward);
    for s in &mut p.steps {
        s.on = true;
        s.chance = 50;
    }
    v.push(("probability", p, 0.0));
    let mut r = Row::new(2, 8, Direction::Forward);
    for (i, s) in r.steps.iter_mut().enumerate() {
        s.on = i % 2 == 0;
        s.ratchet = 4;
    }
    v.push(("ratchet", r, 0.0));
    let mut e = Row::new(3, 16, Direction::Forward);
    e.apply_euclid(5, 16, 2);
    v.push(("euclid", e, 0.0));
    let mut l = Row::new(4, 5, Direction::PingPong);
    l.apply_euclid(3, 5, 0);
    v.push(("length+direction", l, 0.0));
    let mut s = Row::new(5, 16, Direction::Reverse);
    for c in &mut s.steps {
        c.on = true;
        c.ratchet = 2;
    }
    v.push(("swing", s, 0.6));
    v
}

/// Check that the host notes of one feature row show that feature.
/// `notes` are (start after the pattern start, length) in the host's ticks.
pub fn check(name: &str, notes: &[(u64, u64)], step: u32, swing: Swing) {
    let st = u64::from(step);
    let steps_hit = |g: u64| notes.iter().filter(|(t, _)| t / st == g).count();
    match name {
        "probability" => {
            assert!((19..=45).contains(&notes.len()), "{name}: {} of 64", notes.len());
            assert!(notes.iter().all(|(t, l)| t % st == 0 && *l == st), "{name}");
        }
        "ratchet" => {
            assert_eq!(notes.len(), 32 * 4, "{name}");
            assert!(notes.iter().all(|(_, l)| *l == st / 4), "{name}");
            assert!((0..STEPS).all(|g| steps_hit(g) == if g % 2 == 0 { 4 } else { 0 }), "{name}");
        }
        "euclid" => {
            let p = euclid(5, 16, 2);
            assert_eq!(notes.len(), 20, "{name}");
            assert!((0..STEPS).all(|g| (steps_hit(g) == 1) == p[(g % 16) as usize]), "{name}");
        }
        "length+direction" => {
            // PingPong over 5 steps repeats every 8 global steps.
            let window = |w: u64| (0..8).map(|g| steps_hit(w * 8 + g)).collect::<Vec<_>>();
            // E(3,5) = x.x.x on 0,2,4; the walk 0 1 2 3 4 3 2 1 sounds on every second step.
            assert_eq!(window(0), [1, 0, 1, 0, 1, 0, 1, 0], "{name}");
            assert!((1..STEPS / 8).all(|w| window(w) == window(0)), "{name}");
        }
        "swing" => {
            assert_eq!(notes.len(), 64 * 2, "{name}");
            for g in 0..STEPS {
                let first = notes.iter().map(|(t, _)| *t).find(|t| t / st == g);
                let d = u64::from(swing_offset(g, swing, step));
                assert_eq!(first, Some(g * st + d), "{name} step {g}");
                assert_eq!(d > 0, g % 2 == 1, "{name} step {g}");
            }
        }
        _ => panic!("unknown feature {name}"),
    }
}
