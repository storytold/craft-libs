#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use craft_steps::{Direction, Hit, Row, Swing, bake, swing_offset};

fn half(amount: f32, step_ticks: u32) -> Swing {
    Swing { amount, max_delay: step_ticks / 2 }
}

fn full_row(ratchet: u8) -> Row {
    let mut row = Row::new(0, 8, Direction::Forward);
    for s in &mut row.steps {
        s.on = true;
        s.ratchet = ratchet;
    }
    row
}

/// A8: swing 0 changes nothing, in offsets and in baked output.
#[test]
fn a8_zero_swing_is_identity() {
    for g in 0..16 {
        assert_eq!(swing_offset(g, half(0.0, 24), 24), 0);
    }
    let row = full_row(3);
    let plain: Vec<_> = bake(&row, 32, 24, 1, Swing::default()).collect();
    assert_eq!(plain.len(), 32 * 3);
    assert!(plain.iter().enumerate().all(|(i, (t, h))| {
        let g = (i / 3) as u64;
        *t == g * 24 + u64::from(h.offset)
    }));
}

/// A8: only odd global steps move, by less than one step.
#[test]
fn a8_only_odd_steps_and_below_one_step() {
    for step_ticks in [1u32, 2, 3, 24, 25, 240] {
        for amount in [0.0f32, 0.1, 0.5, 0.99, 1.0, 5.0, -1.0, f32::NAN] {
            for g in 0..8u64 {
                // More than a step: an app's mistake must not push a note into the next step.
                let swing = Swing { amount, max_delay: step_ticks * 2 };
                let d = swing_offset(g, swing, step_ticks);
                if g.is_multiple_of(2) {
                    assert_eq!(d, 0);
                }
                assert!(d < step_ticks.max(1));
            }
        }
    }
}

/// Amount 1 delays by the app's maximum; the delay grows with the amount.
#[test]
fn amount_scales_with_swing() {
    assert_eq!(swing_offset(1, half(1.0, 24), 24), 12);
    assert_eq!(swing_offset(1, half(0.5, 24), 24), 6);
    let mut last = 0;
    for i in 0..=20 {
        let d = swing_offset(1, half(i as f32 / 20.0, 240), 240);
        assert!(d >= last);
        last = d;
    }
}

/// Swung ratchets keep their count, share the rest of the step evenly and end at the step end.
#[test]
fn swung_ratchets_share_the_rest_of_the_step() {
    for (step_ticks, swing) in [(24u32, 0.25f32), (24, 0.6), (25, 1.0), (240, 0.7)] {
        let row = full_row(4);
        let hits: Vec<_> = bake(&row, 8, step_ticks, 1, half(swing, step_ticks)).collect();
        let st = u64::from(step_ticks);
        for g in 0..8u64 {
            let in_step: Vec<_> = hits.iter().filter(|(t, _)| t / st == g).collect();
            assert_eq!(in_step.len(), 4, "{step_ticks} {swing} g {g}");
            let d = u64::from(swing_offset(g, half(swing, step_ticks), step_ticks));
            assert_eq!(in_step[0].0, g * st + d);
            let gaps: Vec<u64> = in_step.windows(2).map(|w| w[1].0 - w[0].0).collect();
            let (lo, hi) = (gaps.iter().min().unwrap(), gaps.iter().max().unwrap());
            assert!(hi - lo <= 1, "{gaps:?}");
            let (t, h) = in_step[3];
            assert_eq!(t + u64::from(h.len), (g + 1) * st);
        }
    }
}

/// The spec fixes the offsets: hit k at d + floor(k * (step - d) / n).
#[test]
fn full_swing_squeezes_all_hits_into_the_rest() {
    let row = full_row(4);
    let hits: Vec<_> = bake(&row, 2, 24, 1, half(1.0, 24)).collect();
    let starts: Vec<u64> = hits.iter().map(|(t, _)| *t).collect();
    assert_eq!(starts, [0, 6, 12, 18, 36, 39, 42, 45]);
    // swing 0.5: d = 6, 18 ticks left, floor(k * 18 / 4) = 0, 4, 9, 13
    let half: Vec<u64> = bake(&row, 2, 24, 1, half(0.5, 24)).map(|(t, _)| t).filter(|t| *t >= 24).collect();
    assert_eq!(half, [30, 34, 39, 43]);
    assert!(hits.iter().all(|(t, h)| t + u64::from(h.len) <= 48 && h.len >= 1));
}

/// Less room than hits after the swing: one tick each, as for a short step.
#[test]
fn a_tight_swung_step_gives_one_tick_hits() {
    let row = full_row(4);
    // step 5 ticks, delay 3: 2 ticks left for 4 hits
    let swing = Swing { amount: 1.0, max_delay: 3 };
    let odd: Vec<_> = bake(&row, 2, 5, 1, swing).filter(|(t, _)| *t >= 5).collect();
    assert_eq!(odd.iter().map(|(t, h)| (*t, h.len)).collect::<Vec<_>>(), [(8, 1), (9, 1)]);
}

/// Real time and bake agree: `step_hits` gives what bake puts in that step.
#[test]
fn step_hits_match_bake() {
    for (row, amount) in [(full_row(4), 1.0f32), (full_row(3), 0.4), (full_row(1), 0.9)] {
        let swing = half(amount, 24);
        let baked: Vec<_> = bake(&row, 16, 24, 7, swing).collect();
        let mut live = Vec::new();
        for g in 0..16u64 {
            let mut out = [Hit::default(); 4];
            let n = row.step_hits(g, 7, 24, swing, &mut out);
            live.extend(out[..n].iter().map(|h| (g * 24 + u64::from(h.offset), *h)));
        }
        assert_eq!(live, baked);
    }
}
