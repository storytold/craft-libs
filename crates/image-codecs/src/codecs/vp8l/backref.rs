//! LZ77 backward references (RFC 9649 §5.2.2): runs of pixels that repeat earlier ones become
//! (length, distance) pairs. Distances to the 120 nearest 2-D neighbours have short codes.
//!
//! Matches are found greedily: the left and upper neighbours are tried first (they have the
//! shortest distance codes and catch flat areas and vertical repeats), then a hash chain over
//! runs of four pixels. The image is cut into fixed pieces of [`PIECE`] pixels searched in
//! parallel, each with its own hash table, so the output does not depend on the number of threads.

use super::par_map;

/// The shortest match worth a length and a distance code.
const MIN_MATCH: usize = 4;
/// The longest copy one length code can express.
const MAX_LEN: usize = 4096;
/// Hash-chain matches lie less than this far back (the upper neighbour, at most 16384 back, has
/// a short code of its own). Small enough that the recent pixels stay in cache, and far below
/// the 2^16 that keeps a whole backward reference (green, length extra bits, distance and its
/// extra bits) within the 56 bits a decoder may hold at once.
const WINDOW: usize = 1 << 14;
const HASH_BITS: u32 = 14;
/// Hash-chain candidates tried per position.
const MAX_CHAIN: usize = 4;
/// A match this long ends the search: a longer one would save little.
const GOOD_ENOUGH: usize = 64;
/// Every position of a match up to this long goes into the hash table; of a longer one only
/// the last [`INSERT_TAIL`], as the inside of a long run would only fill the chains.
const INSERT_ALL_MAX: usize = 64;
const INSERT_TAIL: usize = 16;
/// The pixels one parallel search covers.
pub(super) const PIECE: usize = 1 << 20;
const NONE: u32 = u32::MAX;

/// A copy of `len` pixels to position `pos`, from `code` (the distance as written: 1..=120 a
/// neighbour from the table, larger values the linear distance plus 120).
pub(super) struct BackRef {
    pub pos: u32,
    pub len: u32,
    pub code: u32,
}

/// The (dx, dy) neighbours of distance codes 1..=120: the distance is `dx + dy * width`.
#[rustfmt::skip]
const NEIGHBOURS: [(i8, i8); 120] = [
    (0, 1), (1, 0), (1, 1), (-1, 1), (0, 2), (2, 0), (1, 2), (-1, 2),
    (2, 1), (-2, 1), (2, 2), (-2, 2), (0, 3), (3, 0), (1, 3), (-1, 3),
    (3, 1), (-3, 1), (2, 3), (-2, 3), (3, 2), (-3, 2), (0, 4), (4, 0),
    (1, 4), (-1, 4), (4, 1), (-4, 1), (3, 3), (-3, 3), (2, 4), (-2, 4),
    (4, 2), (-4, 2), (0, 5), (3, 4), (-3, 4), (4, 3), (-4, 3), (5, 0),
    (1, 5), (-1, 5), (5, 1), (-5, 1), (2, 5), (-2, 5), (5, 2), (-5, 2),
    (4, 4), (-4, 4), (3, 5), (-3, 5), (5, 3), (-5, 3), (0, 6), (6, 0),
    (1, 6), (-1, 6), (6, 1), (-6, 1), (2, 6), (-2, 6), (6, 2), (-6, 2),
    (4, 5), (-4, 5), (5, 4), (-5, 4), (3, 6), (-3, 6), (6, 3), (-6, 3),
    (0, 7), (7, 0), (1, 7), (-1, 7), (5, 5), (-5, 5), (7, 1), (-7, 1),
    (4, 6), (-4, 6), (6, 4), (-6, 4), (2, 7), (-2, 7), (7, 2), (-7, 2),
    (3, 7), (-3, 7), (7, 3), (-7, 3), (5, 6), (-5, 6), (6, 5), (-6, 5),
    (8, 0), (4, 7), (-4, 7), (7, 4), (-7, 4), (8, 1), (8, 2), (6, 6),
    (-6, 6), (8, 3), (5, 7), (-5, 7), (7, 5), (-7, 5), (8, 4), (6, 7),
    (-6, 7), (7, 6), (-7, 6), (8, 5), (7, 7), (-7, 7), (8, 6), (8, 7),
];

/// The smallest neighbour code per distance at this width (0: none), indexed by distance. A
/// code whose offset lands at or before the current pixel means distance 1 to the decoder.
fn neighbour_codes(w: usize) -> Vec<u8> {
    let dist = |(dx, dy): (i8, i8)| (i64::from(dx) + i64::from(dy) * w as i64).max(1) as usize;
    let max = NEIGHBOURS.iter().map(|&n| dist(n)).max().unwrap_or(1);
    let mut codes = vec![0u8; max + 1];
    for (i, &n) in NEIGHBOURS.iter().enumerate() {
        let d = dist(n);
        if codes[d] == 0 {
            codes[d] = i as u8 + 1;
        }
    }
    codes
}

/// The backward references of `px` (`w` pixels wide), in position order, one list per piece of
/// [`PIECE`] pixels; none crosses into the next piece.
pub(super) fn find(px: &[u32], w: usize) -> Vec<Vec<BackRef>> {
    let codes = neighbour_codes(w);
    par_map(px.len().div_ceil(PIECE), |k| Matcher::new(px, w, &codes).run(k * PIECE, ((k + 1) * PIECE).min(px.len())))
}

struct Matcher<'a> {
    px: &'a [u32],
    w: usize,
    codes: &'a [u8],
    head: Vec<u32>,
    chain: Vec<u32>,
}

impl<'a> Matcher<'a> {
    fn new(px: &'a [u32], w: usize, codes: &'a [u8]) -> Self {
        Self { px, w, codes, head: vec![NONE; 1 << HASH_BITS], chain: vec![NONE; WINDOW] }
    }

    /// Matches for positions `start..end`; none reaches past `end`.
    fn run(mut self, start: usize, end: usize) -> Vec<BackRef> {
        let mut refs = Vec::new();
        let mut i = start;
        while i + MIN_MATCH <= end {
            let h = self.hash(i);
            let (len, dist) = self.best(i, h, (end - i).min(MAX_LEN));
            self.insert_at(i, h);
            if len < MIN_MATCH {
                i += 1;
                continue;
            }
            refs.push(BackRef { pos: i as u32, len: len as u32, code: self.code(dist) });
            let skip = if len <= INSERT_ALL_MAX { 1 } else { len - INSERT_TAIL };
            for p in i + skip..i + len {
                self.insert(p);
            }
            i += len;
        }
        refs
    }

    fn code(&self, dist: usize) -> u32 {
        match self.codes.get(dist) {
            Some(&c) if c > 0 => u32::from(c),
            _ => dist as u32 + 120,
        }
    }

    /// The hash of the [`MIN_MATCH`] pixels from `i`, so a chain holds only likely matches.
    fn hash(&self, i: usize) -> usize {
        let p = &self.px[i..i + MIN_MATCH];
        let a = u64::from(p[0]) | (u64::from(p[1]) << 32);
        let b = u64::from(p[2]) | (u64::from(p[3]) << 32);
        let h = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xC2B2_AE3D_27D4_EB4F).rotate_left(29);
        (h.wrapping_mul(0x1656_67B1_9E37_79F9) >> (64 - HASH_BITS)) as usize
    }

    fn insert(&mut self, i: usize) {
        if i + MIN_MATCH <= self.px.len() {
            self.insert_at(i, self.hash(i));
        }
    }

    fn insert_at(&mut self, i: usize, h: usize) {
        self.chain[i % WINDOW] = self.head[h];
        self.head[h] = i as u32;
    }

    /// How many pixels from `i` repeat those from `from`, up to `max`.
    fn len(&self, from: usize, i: usize, max: usize) -> usize {
        self.px[from..from + max].iter().zip(&self.px[i..i + max]).take_while(|(a, b)| a == b).count()
    }

    /// The longest match at `i` (length, distance), `h` its hash; the nearer one on a tie. The
    /// chain is not searched once a match is [`GOOD_ENOUGH`].
    fn best(&self, i: usize, h: usize, max: usize) -> (usize, usize) {
        let mut best = (0, 0);
        for d in [1, self.w] {
            if d <= i && best.0 < max && self.px[i - d] == self.px[i] {
                let l = self.len(i - d, i, max);
                if l > best.0 {
                    best = (l, d);
                }
            }
        }
        let mut cand = self.head[h];
        for _ in 0..MAX_CHAIN {
            if best.0 >= max.min(GOOD_ENOUGH) || cand == NONE || i - cand as usize >= WINDOW {
                break;
            }
            let c = cand as usize;
            // Only a candidate that also matches one pixel further can be longer.
            if self.px[c + best.0] == self.px[i + best.0] {
                let l = self.len(c, i, max);
                if l > best.0 {
                    best = (l, i - c);
                }
            }
            cand = self.chain[c % WINDOW];
        }
        best
    }
}

/// The prefix code of `v` ≥ 1 (lengths and distance codes): symbol, extra bit count, extra bits.
pub(super) fn prefix(v: u32) -> (usize, u32, u32) {
    let d = v - 1;
    if d < 4 {
        return (d as usize, 0, 0);
    }
    let top = 31 - d.leading_zeros();
    let extra = top - 1;
    let second = (d >> extra) & 1;
    ((2 * top + second) as usize, extra, d & ((1 << extra) - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The longest backward reference (a 15-bit length symbol, its extra bits, a 15-bit distance
    /// symbol and its extra bits) must fit the 56 bits the decoder holds while reading one.
    #[test]
    fn longest_backward_reference_fits_the_decoder() {
        let length_extra = prefix(MAX_LEN as u32).1;
        let distance_extra = prefix(WINDOW as u32 - 1 + 120).1;
        assert!(15 + length_extra + 15 + distance_extra <= 56);
    }
}
