#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! Pure step-rhythm logic: probability, ratchets, euclidean fill, row length
//! and direction, swing and bake. No UI, no audio, no I/O, std only.

/// Most hits one step can give.
pub const MAX_RATCHET: u8 = 4;

const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// `pass` slot of the Random direction's index draw, `unit(seed, row, g, MAX)`.
/// Its chance draw is `unit(seed, row, idx, g)`: the two match only if
/// `idx == g == MAX`, and `idx` is below the row's length, so they never share a value.
const INDEX_DRAW: u64 = u64::MAX;

/// Keeps the draws that order a Shuffle pass apart from the chance draws of the same pass.
const SHUFFLE_SEED: u64 = 0x5348_5546_464C_4531;

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Stateless random value in `[0, 1)` from four inputs (SplitMix64 finaliser).
///
/// The same inputs always give the same value, in any call order.
pub fn unit(seed: u64, row: u32, step: u64, pass: u64) -> f64 {
    // Mixed on its own first: seed + 1 on one row would otherwise equal seed on the next row.
    let mut x = mix(seed.wrapping_add(GAMMA));
    for v in [u64::from(row), step, pass] {
        x = mix(x.wrapping_add(GAMMA).wrapping_add(v));
    }
    x = mix(x.wrapping_add(GAMMA));
    // Top 53 bits scaled by 2^-53 give an exact value below 1.
    (x >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
}

/// One cell of a row. Start from `Step::default()` and set the fields: more may come.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// Whether the step can sound.
    pub on: bool,
    /// Velocity, clamped to 1..=127 when used.
    pub velocity: u8,
    /// Chance in percent, 0..=100.
    pub chance: u8,
    /// Hits per sounding step, clamped to 1..=4 when used.
    pub ratchet: u8,
}

impl Default for Step {
    fn default() -> Self {
        Self { on: false, velocity: 100, chance: 100, ratchet: 1 }
    }
}

/// Play order of a row.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// 0, 1, ..., L-1.
    #[default]
    Forward,
    /// L-1, ..., 0.
    Reverse,
    /// 0, ..., L-1, L-2, ..., 1 with the ends played once.
    PingPong,
    /// A reproducible random step per global step.
    Random,
    /// Every step once per pass, in a reproducible order that is new each pass.
    Shuffle,
}

/// One sounding hit inside a step, in ticks relative to the step start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hit {
    /// Start after the step start (after swing, when swung).
    pub offset: u32,
    /// Length in ticks, never zero.
    pub len: u32,
    /// Velocity 1..=127.
    pub velocity: u8,
}

/// Swing as the app defines it: how far, and what 100 % means there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Swing {
    /// How much of `max_delay` is used, clamped to 0.0..=1.0.
    pub amount: f32,
    /// Ticks an odd global step starts late at amount 1.
    pub max_delay: u32,
}

/// A row of steps with a length and a direction.
///
/// There is no upper limit: a row allocates one cell per step, so the app bounds a length it reads from a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Row number, mixed into every random decision.
    pub id: u32,
    /// The cells. Cells at index >= `length()` are ignored.
    pub steps: Vec<Step>,
    /// Play order.
    pub direction: Direction,
    length: usize,
}

impl Row {
    /// New empty row; `length` is at least 1.
    pub fn new(id: u32, length: usize, direction: Direction) -> Self {
        let mut row = Self { id, steps: Vec::new(), direction, length: 0 };
        row.set_length(length);
        row
    }

    /// Steps the row runs through.
    pub fn length(&self) -> usize {
        self.length
    }

    /// Set the length, at least 1. A shorter row keeps the cells past its end for when it grows again.
    pub fn set_length(&mut self, length: usize) {
        self.length = length.max(1);
        if self.steps.len() < self.length {
            self.steps.resize(self.length, Step::default());
        }
    }

    /// Set `on` of cells `0..steps` from [`euclid`]; their other fields and all later cells stay.
    ///
    /// The row does not grow: `steps` is cut to the cells it has, which include those kept past a
    /// shortened end. Zero steps change nothing.
    pub fn apply_euclid(&mut self, pulses: usize, steps: usize, rotate: usize) {
        let steps = steps.min(self.steps.len());
        if steps == 0 {
            return;
        }
        let pattern = euclid(pulses, steps, rotate);
        for (cell, on) in self.steps.iter_mut().zip(pattern) {
            cell.on = on;
        }
    }

    /// Step index and pass for a global step. `seed` matters for Random and Shuffle.
    /// In Random every global step is a pass of its own.
    pub fn position(&self, global_step: u64, seed: u64) -> (usize, u64) {
        let len = self.length as u64;
        match self.direction {
            Direction::Forward => ((global_step % len) as usize, global_step / len),
            Direction::Reverse => ((len - 1 - global_step % len) as usize, global_step / len),
            Direction::PingPong if len == 1 => (0, global_step),
            Direction::PingPong => {
                let period = 2 * len - 2;
                let r = global_step % period;
                // The way back is a pass of its own: inner cells come twice per period, and
                // with one pass both visits would always draw the same chance.
                let (idx, back) = if r < len { (r, 0) } else { (period - r, 1) };
                (idx as usize, 2 * (global_step / period) + back)
            }
            Direction::Random => {
                let idx = (unit(seed, self.id, global_step, INDEX_DRAW) * len as f64) as u64;
                (idx.min(len - 1) as usize, global_step)
            }
            Direction::Shuffle => {
                let pass = global_step / len;
                (self.shuffled(global_step % len, pass, seed) as usize, pass)
            }
        }
    }

    /// The step at place `at` of a shuffled pass. Follows that one place back through the swaps of a
    /// Fisher-Yates shuffle, so it needs no buffer; the swaps below `at` cannot touch it.
    // shortcut: time grows with the length per step, buffer the order in `bake` if rows get far past 1000 steps.
    fn shuffled(&self, at: u64, pass: u64, seed: u64) -> u64 {
        let mut place = at;
        for i in at.max(1)..self.length as u64 {
            let draw = unit(seed ^ SHUFFLE_SEED, self.id, i, pass);
            let j = ((draw * (i + 1) as f64) as u64).min(i);
            if place == i {
                place = j;
            } else if place == j {
                place = i;
            }
        }
        place
    }

    /// Fill `out` with the hits of one step and return how many. No allocation.
    ///
    /// Gives 0 for off steps, steps beyond the length and steps the chance
    /// rejects in this pass.
    pub fn hits(&self, step_index: usize, pass: u64, seed: u64, step_ticks: u32, out: &mut [Hit; 4]) -> usize {
        self.hits_from(step_index, pass, seed, 0, step_ticks, out)
    }

    /// Hits of one global step with direction, chance, ratchets and swing
    /// applied, as [`bake`] places them. No allocation.
    ///
    /// A swung step's hits share the rest of the step after the swing delay.
    ///
    /// Swing counts from the row's own start. For a clip that starts on an odd sixteenth, take
    /// [`Row::position`] for the clip's step, [`swing_offset`] for the song's step and
    /// [`Row::hits`] with the rest of the step, then add the delay to each offset.
    pub fn step_hits(&self, global_step: u64, seed: u64, step_ticks: u32, swing: Swing, out: &mut [Hit; 4]) -> usize {
        let (idx, pass) = self.position(global_step, seed);
        let delay = swing_offset(global_step, swing, step_ticks);
        self.hits_from(idx, pass, seed, delay, step_ticks, out)
    }

    /// Ratchet hits spread over `delay..step_ticks` (`delay < step_ticks`).
    fn hits_from(&self, step_index: usize, pass: u64, seed: u64, delay: u32, step_ticks: u32, out: &mut [Hit; 4]) -> usize {
        if step_index >= self.length() {
            return 0;
        }
        let Some(step) = self.steps.get(step_index) else {
            return 0;
        };
        if !step.on || !sounds(seed, self.id, step_index as u64, pass, step.chance) {
            return 0;
        }
        let room = step_ticks.saturating_sub(delay);
        let n = u32::from(step.ratchet.clamp(1, MAX_RATCHET)).min(room);
        let velocity = step.velocity.clamp(1, 127);
        // Below delay + room = step_ticks, so the sum never overflows.
        let start = |k: u32| delay + (u64::from(k) * u64::from(room) / u64::from(n.max(1))) as u32;
        for k in 0..n {
            let end = if k + 1 < n { start(k + 1) } else { step_ticks };
            if let Some(slot) = out.get_mut(k as usize) {
                *slot = Hit { offset: start(k), len: end - start(k), velocity };
            }
        }
        n as usize
    }
}

fn sounds(seed: u64, row: u32, step: u64, pass: u64, chance: u8) -> bool {
    match chance {
        0 => false,
        100.. => true,
        c => unit(seed, row, step, pass) < f64::from(c) / 100.0,
    }
}

/// Euclidean pattern by Bjorklund's algorithm: `pulses` of `steps` cells on,
/// spread as evenly as possible, then rotated right by `rotate` (wrapping
/// round). `steps` is at least 1 and `pulses` at most `steps`.
pub fn euclid(pulses: usize, steps: usize, rotate: usize) -> Vec<bool> {
    let n = steps.max(1);
    let k = pulses.min(n);
    // Every head group is alike and every remainder group is alike, so two
    // patterns with their counts hold the whole state.
    let (mut head, mut heads) = (vec![true], k);
    let (mut rest, mut rests) = (vec![false], n - k);
    // Pair at least once when there is a remainder: E(3,4) is x.xx, not xxx.
    let mut first = rests > 0;
    while heads > 0 && (first || rests > 1) {
        first = false;
        let joined_count = heads.min(rests);
        let joined = [head.as_slice(), rest.as_slice()].concat();
        if heads > rests {
            (rest, rests) = (head, heads - joined_count);
        } else {
            rests -= joined_count;
        }
        (head, heads) = (joined, joined_count);
    }
    let mut out = head.repeat(heads);
    out.extend(rest.repeat(rests));
    out.rotate_right(rotate % n);
    out
}

/// Ticks a step is delayed by swing: only odd global steps move.
///
/// The result is always below `step_ticks`, whatever the app's `max_delay`.
pub fn swing_offset(global_step: u64, swing: Swing, step_ticks: u32) -> u32 {
    if global_step.is_multiple_of(2) || swing.amount.is_nan() || swing.amount <= 0.0 {
        return 0;
    }
    let d = (f64::from(swing.amount.min(1.0)) * f64::from(swing.max_delay)).round() as u32;
    d.min(step_ticks.saturating_sub(1))
}

/// Hits of global steps `0..total_steps` as `(absolute_tick, hit)` in rising
/// tick order, with direction, length, chance, ratchets and swing applied.
/// Each step's hits are [`Row::step_hits`].
pub fn bake(row: &Row, total_steps: u64, step_ticks: u32, seed: u64, swing: Swing) -> impl Iterator<Item = (u64, Hit)> + '_ {
    (0..total_steps).flat_map(move |g| {
        let mut buf = [Hit::default(); 4];
        let n = row.step_hits(g, seed, step_ticks, swing, &mut buf);
        // shortcut: saturates past u64 ticks (about 7e16 steps of 240), far beyond any song.
        let base = g.saturating_mul(u64::from(step_ticks));
        buf.into_iter().take(n).map(move |h| (base.saturating_add(u64::from(h.offset)), h))
    })
}

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
