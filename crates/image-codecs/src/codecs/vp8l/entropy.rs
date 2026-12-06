//! The entropy-coded image (RFC 9649 §5): every pixel is a literal (green, red, blue, alpha
//! codes), a color-cache index, or a backward reference, with one group of five prefix codes for
//! the whole image (no meta prefix codes). The color cache size is chosen by estimating the coded
//! size for each of [`CACHE_CANDIDATES`].
//!
//! Counting and writing run per piece of the match search in parallel. The decoder's color cache
//! holds, in each slot, the last pixel decoded that hashes to it (a cache hit or a copy of the
//! pixel before puts back what is already there), so its state where a piece starts follows
//! from the pixels alone, and each piece starts from that exact state.

use super::backref::{self, BackRef, PIECE, prefix};
use super::bits::BitWriter;
use super::huffman::{self, Code};
use super::{par_map, par_map_owned};
use crate::error::CodecError;

/// Color cache sizes (in bits; 0 is none) tried for the main image.
pub(super) const CACHE_CANDIDATES: [u32; 3] = [0, 6, 10];
/// The cache sizes are compared on every [`SAMPLE_EVERY`]th block of this many pixels.
const SAMPLE_BLOCK: usize = 1 << 16;
const SAMPLE_EVERY: usize = 8;
const LITERALS: usize = 256;
const LENGTH_CODES: usize = 24;
const DISTANCE_CODES: usize = 40;
/// The color cache's hash multiplier (RFC 9649 §5.2.3).
const CACHE_MUL: u32 = 0x1e35_a7bd;

enum Token {
    Literal(u32),
    Cache(usize),
    Copy { len: u32, code: u32 },
}

/// The color cache as the decoder keeps it: every decoded pixel goes into the slot its hash names.
#[derive(Clone)]
struct Cache {
    slots: Vec<u32>,
    shift: u32,
}

impl Cache {
    fn new(bits: u32) -> Self {
        Self { slots: if bits > 0 { vec![0; 1 << bits] } else { Vec::new() }, shift: 32 - bits }
    }

    #[inline]
    fn slot(&self, p: u32) -> usize {
        (p.wrapping_mul(CACHE_MUL) >> self.shift) as usize
    }

    /// The token for a pixel not covered by a backward reference: its cache index when the cache
    /// holds it, else a literal (which the cache then keeps).
    #[inline]
    fn literal(&mut self, p: u32) -> Token {
        if self.slots.is_empty() {
            return Token::Literal(p);
        }
        let k = self.slot(p);
        if self.slots[k] == p {
            return Token::Cache(k);
        }
        self.slots[k] = p;
        Token::Literal(p)
    }

    fn insert_all(&mut self, px: &[u32]) {
        if !self.slots.is_empty() {
            for &p in px {
                let k = self.slot(p);
                self.slots[k] = p;
            }
        }
    }

    /// The last pixel of `px` per slot, `None` for slots none of them hash to.
    fn lasts(&self, px: &[u32]) -> Vec<Option<u32>> {
        let mut last = vec![None; self.slots.len()];
        for &p in px {
            last[self.slot(p)] = Some(p);
        }
        last
    }
}

/// A piece of the image as the match search cut it, with its backward references.
struct Piece<'a> {
    range: std::ops::Range<usize>,
    refs: &'a [BackRef],
}

fn pieces<'a>(len: usize, refs: &'a [Vec<BackRef>]) -> Vec<Piece<'a>> {
    refs.iter().enumerate().map(|(k, r)| Piece { range: k * PIECE..((k + 1) * PIECE).min(len), refs: r }).collect()
}

/// The decoder's color cache where each piece starts.
fn cache_starts(px: &[u32], pieces: &[Piece<'_>], bits: u32) -> Vec<Cache> {
    let empty = Cache::new(bits);
    if bits == 0 {
        return vec![empty; pieces.len()];
    }
    let lasts = par_map(pieces.len(), |k| empty.lasts(&px[pieces[k].range.clone()]));
    let mut cur = empty;
    let mut starts = Vec::with_capacity(pieces.len());
    for last in lasts {
        starts.push(cur.clone());
        for (slot, p) in cur.slots.iter_mut().zip(last) {
            if let Some(p) = p {
                *slot = p;
            }
        }
    }
    starts
}

/// Calls `f` with every token of the pixels in `range` in order, given the backward references
/// inside it, from the color cache `cache`.
fn tokens(px: &[u32], range: std::ops::Range<usize>, refs: &[BackRef], mut cache: Cache, mut f: impl FnMut(Token)) {
    let px = &px[..range.end];
    let mut i = range.start;
    for r in refs {
        let pos = r.pos as usize;
        for &p in &px[i..pos] {
            f(cache.literal(p));
        }
        f(Token::Copy { len: r.len, code: r.code });
        i = pos + r.len as usize;
        cache.insert_all(&px[pos..i]);
    }
    for &p in &px[i..] {
        f(cache.literal(p));
    }
}

/// Symbol counts of the five codes: green (with length and cache symbols), red, blue, alpha,
/// distance.
struct Histograms([Vec<u32>; 5]);

impl Histograms {
    fn new(cache_bits: u32) -> Self {
        let green = LITERALS + LENGTH_CODES + if cache_bits > 0 { 1 << cache_bits } else { 0 };
        Self([vec![0u32; green], vec![0; 256], vec![0; 256], vec![0; 256], vec![0; DISTANCE_CODES]])
    }

    fn of(px: &[u32], pieces: &[Piece<'_>], starts: Vec<Cache>, cache_bits: u32) -> Self {
        let parts = par_map_owned(starts, |k, cache| {
            let mut h = Self::new(cache_bits);
            tokens(px, pieces[k].range.clone(), pieces[k].refs, cache, |t| h.add(t));
            h
        });
        let mut total = Self::new(cache_bits);
        for part in parts {
            for (t, p) in total.0.iter_mut().zip(part.0) {
                t.iter_mut().zip(p).for_each(|(t, p)| *t += p);
            }
        }
        total
    }

    /// Counts for every [`SAMPLE_EVERY`]th block of [`SAMPLE_BLOCK`] pixels, each coded on its
    /// own from an empty cache: enough to compare cache sizes at a fraction of the cost.
    fn sampled(px: &[u32], pieces: &[Piece<'_>], cache_bits: u32) -> Self {
        let mut h = Self::new(cache_bits);
        for piece in pieces {
            for start in piece.range.clone().step_by(SAMPLE_BLOCK * SAMPLE_EVERY) {
                let end = (start + SAMPLE_BLOCK).min(piece.range.end);
                let first = piece.refs.partition_point(|r| (r.pos as usize) < start);
                let inside = piece.refs[first..].partition_point(|r| r.pos as usize + r.len as usize <= end);
                tokens(px, start..end, &piece.refs[first..first + inside], Cache::new(cache_bits), |t| h.add(t));
            }
        }
        h
    }

    #[inline]
    fn add(&mut self, t: Token) {
        let h = &mut self.0;
        match t {
            Token::Literal(p) => {
                h[0][((p >> 8) & 0xff) as usize] += 1;
                h[1][((p >> 16) & 0xff) as usize] += 1;
                h[2][(p & 0xff) as usize] += 1;
                h[3][(p >> 24) as usize] += 1;
            }
            Token::Cache(k) => h[0][LITERALS + LENGTH_CODES + k] += 1,
            Token::Copy { len, code } => {
                h[0][LITERALS + prefix(len).0] += 1;
                h[4][prefix(code).0] += 1;
            }
        }
    }

    /// The bits the symbols would take with ideal codes (extra bits left out: they are the same
    /// for every cache size).
    fn cost(&self) -> f64 {
        self.0.iter().map(|h| entropy(h)).sum()
    }
}

fn entropy(counts: &[u32]) -> f64 {
    let total: f64 = counts.iter().map(|&c| f64::from(c)).sum();
    counts.iter().filter(|&&c| c > 0).map(|&c| f64::from(c) * (total / f64::from(c)).log2()).sum()
}

/// The five prefix codes of an image.
struct Codes([Code; 5]);

impl Codes {
    fn put(&self, bw: &mut BitWriter, t: Token) {
        let [green, red, blue, alpha, dist] = &self.0;
        match t {
            Token::Literal(p) => {
                green.put(bw, ((p >> 8) & 0xff) as usize);
                red.put(bw, ((p >> 16) & 0xff) as usize);
                blue.put(bw, (p & 0xff) as usize);
                alpha.put(bw, (p >> 24) as usize);
            }
            Token::Cache(k) => green.put(bw, LITERALS + LENGTH_CODES + k),
            Token::Copy { len, code } => {
                let (sym, extra, bits) = prefix(len);
                green.put(bw, LITERALS + sym);
                bw.put(bits, extra);
                let (sym, extra, bits) = prefix(code);
                dist.put(bw, sym);
                bw.put(bits, extra);
            }
        }
    }
}

/// Writes `px` (`w` pixels wide) as an entropy-coded image: the color cache bits, for the main
/// image the (absent) meta prefix codes flag, the five prefix codes and the pixels. Sub-images
/// (`main` false) use no color cache.
pub(super) fn write_image(bw: &mut BitWriter, px: &[u32], w: usize, main: bool, cache: Option<u32>) -> Result<(), CodecError> {
    let refs = backref::find(px, w);
    let pieces = pieces(px.len(), &refs);
    let candidates: &[u32] = match (main, &cache) {
        (_, Some(bits)) => std::slice::from_ref(bits),
        (false, None) => &[0],
        (true, None) => &CACHE_CANDIDATES,
    };
    let cache_bits = match candidates {
        [only] => *only,
        _ => par_map(candidates.len(), |i| (candidates[i], Histograms::sampled(px, &pieces, candidates[i]).cost()))
            .into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(0, |c| c.0),
    };
    let starts = cache_starts(px, &pieces, cache_bits);
    let hist = Histograms::of(px, &pieces, starts.clone(), cache_bits);
    if cache_bits > 0 {
        bw.put(1, 1);
        bw.put(cache_bits, 4);
    } else {
        bw.put(0, 1);
    }
    if main {
        bw.put(0, 1);
    }
    let codes = Codes(hist.0.each_ref().map(|h| huffman::write_code(bw, h)));
    // The estimate leaves out extra bits; 32 per reference covers a length's and a distance's.
    let bits_per_pixel = hist.cost() / px.len() as f64;
    let parts = par_map_owned(starts, |k, cache| {
        let piece = &pieces[k];
        let mut part = BitWriter::new();
        part.reserve_bits((bits_per_pixel * piece.range.len() as f64) as u64 + 32 * piece.refs.len() as u64 + 64)?;
        tokens(px, piece.range.clone(), piece.refs, cache, |t| codes.put(&mut part, t));
        Ok::<_, CodecError>(part)
    });
    for part in parts {
        bw.append(part?)?;
    }
    Ok(())
}
