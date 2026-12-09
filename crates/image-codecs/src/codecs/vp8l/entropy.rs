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
use crate::options::alloc_zeroed;

/// Color cache sizes (in bits; 0 is none) tried for the main image.
pub(super) const CACHE_CANDIDATES: [u32; 3] = [0, 6, 10];
/// The share of the estimated size a color cache must save to be used.
const CACHE_MIN_GAIN: f64 = 0.02;
/// The cache sizes are compared on every [`SAMPLE_EVERY`]th block of this many pixels.
const SAMPLE_BLOCK: usize = 1 << 16;
const SAMPLE_EVERY: usize = 16;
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
struct Cache {
    slots: Vec<u32>,
    shift: u32,
}

impl Cache {
    fn new(bits: u32) -> Result<Self, CodecError> {
        let slots = alloc_zeroed(if bits > 0 { 1 << bits } else { 0 })?;
        Ok(Self { slots, shift: 32 - bits })
    }

    #[inline]
    fn slot(&self, p: u32) -> usize {
        (p.wrapping_mul(CACHE_MUL) >> self.shift) as usize
    }

    /// The token for a pixel not covered by a backward reference: its cache index when the cache
    /// holds it, else a literal (which the cache then keeps).
    #[inline(always)]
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
    fn lasts(&self, px: &[u32]) -> Result<Vec<Option<u32>>, CodecError> {
        // From the end back, stopping once every slot has its last pixel.
        let mut last = alloc_zeroed::<Option<u32>>(self.slots.len())?;
        let mut open = last.len();
        for &p in px.iter().rev() {
            let k = self.slot(p);
            if last[k].is_none() {
                last[k] = Some(p);
                open -= 1;
                if open == 0 {
                    break;
                }
            }
        }
        Ok(last)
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
fn cache_starts(px: &[u32], pieces: &[Piece<'_>], bits: u32) -> Result<Vec<Cache>, CodecError> {
    if bits == 0 {
        return (0..pieces.len()).map(|_| Cache::new(0)).collect();
    }
    let mut cur = Cache::new(bits)?;
    let lasts = par_map(pieces.len(), |k| cur.lasts(&px[pieces[k].range.clone()]));
    let mut starts = Vec::with_capacity(pieces.len());
    for last in lasts {
        let mut start = Cache::new(bits)?;
        start.slots.copy_from_slice(&cur.slots);
        starts.push(start);
        for (slot, p) in cur.slots.iter_mut().zip(last?) {
            if let Some(p) = p {
                *slot = p;
            }
        }
    }
    Ok(starts)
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

/// One piece written with `codes`, as [`tokens`] would walk it, with `hits` saying which pixels
/// the color cache of `cache_bits` holds (one bit each from the start of the piece). One loop
/// with the writer local, so its state stays in registers.
fn write_piece(px: &[u32], piece: &Piece<'_>, hits: &[u64], cache_bits: u32, codes: &Codes, reserve: u64) -> Result<BitWriter, CodecError> {
    let mut bw = BitWriter::new();
    bw.reserve_bits(reserve)?;
    let shift = 32 - cache_bits;
    let start = piece.range.start;
    let literals = |bw: &mut BitWriter, from: usize, to: usize| {
        for (j, &p) in px[from..to].iter().enumerate() {
            let at = from + j - start;
            let hit = hits.get(at / 64).is_some_and(|w| (w >> (at % 64)) & 1 == 1);
            let t = if hit { Token::Cache((p.wrapping_mul(CACHE_MUL) >> shift) as usize) } else { Token::Literal(p) };
            codes.put(bw, t);
        }
    };
    let mut i = start;
    for r in piece.refs {
        let pos = r.pos as usize;
        literals(&mut bw, i, pos);
        codes.put(&mut bw, Token::Copy { len: r.len, code: r.code });
        i = pos + r.len as usize;
    }
    literals(&mut bw, i, piece.range.end);
    bw.check_allocation()?;
    Ok(bw)
}

/// Symbol counts of the five codes: green (with length and cache symbols), red, blue, alpha,
/// distance.
struct Histograms([Vec<u32>; 5]);

impl Histograms {
    fn new(cache_bits: u32) -> Result<Self, CodecError> {
        let green = LITERALS + LENGTH_CODES + if cache_bits > 0 { 1 << cache_bits } else { 0 };
        Ok(Self([alloc_zeroed(green)?, alloc_zeroed(256)?, alloc_zeroed(256)?, alloc_zeroed(256)?, alloc_zeroed(DISTANCE_CODES)?]))
    }

    /// The counts of the whole image, and per piece which of its pixels are cache hits (one bit
    /// each, from the piece's start), so writing needs no cache of its own.
    fn of(px: &[u32], pieces: &[Piece<'_>], starts: Vec<Cache>, cache_bits: u32) -> Result<(Self, Vec<Vec<u64>>), CodecError> {
        let parts = par_map_owned(starts, |k, cache| Self::count_piece(px, &pieces[k], cache, cache_bits));
        let mut total = Self::new(cache_bits)?;
        let mut hits = Vec::with_capacity(parts.len());
        for part in parts {
            let (part, piece_hits) = part?;
            for (t, p) in total.0.iter_mut().zip(part.0) {
                t.iter_mut().zip(p).for_each(|(t, p)| *t += p);
            }
            hits.push(piece_hits);
        }
        Ok((total, hits))
    }

    /// The counts of one piece starting from `cache`, and its cache hits (see [`Self::of`]). One
    /// loop with the counts and the cache local.
    fn count_piece(px: &[u32], piece: &Piece<'_>, mut cache: Cache, cache_bits: u32) -> Result<(Self, Vec<u64>), CodecError> {
        let mut h = Self::new(cache_bits)?;
        let start = piece.range.start;
        let mut hits = alloc_zeroed::<u64>(if cache_bits > 0 { piece.range.len().div_ceil(64) } else { 0 })?;
        let literals = |h: &mut Self, cache: &mut Cache, hits: &mut [u64], from: usize, to: usize| {
            for (j, &p) in px[from..to].iter().enumerate() {
                let t = cache.literal(p);
                if let Token::Cache(_) = t {
                    let at = from + j - start;
                    hits[at / 64] |= 1 << (at % 64);
                }
                h.add(t);
            }
        };
        let mut i = start;
        for r in piece.refs {
            let pos = r.pos as usize;
            literals(&mut h, &mut cache, &mut hits, i, pos);
            h.add(Token::Copy { len: r.len, code: r.code });
            i = pos + r.len as usize;
            cache.insert_all(&px[pos..i]);
        }
        literals(&mut h, &mut cache, &mut hits, i, piece.range.end);
        Ok((h, hits))
    }

    /// Counts for every [`SAMPLE_EVERY`]th block of [`SAMPLE_BLOCK`] pixels, each coded on its
    /// own from an empty cache: enough to compare cache sizes at a fraction of the cost.
    fn sampled(px: &[u32], pieces: &[Piece<'_>], cache_bits: u32) -> Result<Self, CodecError> {
        let mut h = Self::new(cache_bits)?;
        // Blocks by position in the image, each cut where it crosses into the next piece.
        for block in (0..px.len()).step_by(SAMPLE_BLOCK * SAMPLE_EVERY) {
            let block_end = (block + SAMPLE_BLOCK).min(px.len());
            for piece in pieces[block / PIECE..].iter().take_while(|p| p.range.start < block_end) {
                let (start, end) = (block.max(piece.range.start), block_end.min(piece.range.end));
                let first = piece.refs.partition_point(|r| (r.pos as usize) < start);
                let inside = piece.refs[first..].partition_point(|r| r.pos as usize + r.len as usize <= end);
                tokens(px, start..end, &piece.refs[first..first + inside], Cache::new(cache_bits)?, |t| h.add(t));
            }
        }
        Ok(h)
    }

    #[inline(always)]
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
    #[inline(always)]
    fn put(&self, bw: &mut BitWriter, t: Token) {
        let [green, red, blue, alpha, dist] = &self.0;
        match t {
            Token::Literal(p) => {
                // Two codes of at most 15 bits per write.
                let (g, gl) = green.get(((p >> 8) & 0xff) as usize);
                let (r, rl) = red.get(((p >> 16) & 0xff) as usize);
                bw.put(g | (r << gl), gl + rl);
                let (b, bl) = blue.get((p & 0xff) as usize);
                let (a, al) = alpha.get((p >> 24) as usize);
                bw.put(b | (a << bl), bl + al);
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

/// The cache size with the smallest estimated cost, or none unless a cache saves at least
/// [`CACHE_MIN_GAIN`] of the cost without one: a cache costs a lookup per pixel and a pass over
/// the image to count, and on photographs it saves little.
fn choose_cache(costs: &[(u32, f64)]) -> u32 {
    let none = costs.iter().find(|c| c.0 == 0).map_or(f64::INFINITY, |c| c.1);
    let best = costs.iter().min_by(|a, b| a.1.total_cmp(&b.1)).copied().unwrap_or((0, none));
    if best.1 <= none * (1.0 - CACHE_MIN_GAIN) { best.0 } else { 0 }
}

/// Writes `px` (`w` pixels wide) as an entropy-coded image: the color cache bits, for the main
/// image the (absent) meta prefix codes flag, the five prefix codes and the pixels. Sub-images
/// (`main` false) use no color cache.
pub(super) fn write_image(bw: &mut BitWriter, px: &[u32], w: usize, main: bool, cache: Option<u32>) -> Result<(), CodecError> {
    let refs = backref::find(px, w)?;
    let pieces = pieces(px.len(), &refs);
    let candidates: &[u32] = match (main, &cache) {
        (_, Some(bits)) => std::slice::from_ref(bits),
        (false, None) => &[0],
        (true, None) => &CACHE_CANDIDATES,
    };
    let cache_bits = match candidates {
        [only] => *only,
        _ => {
            let costs = par_map(candidates.len(), |i| {
                let bits = candidates[i];
                Ok((bits, Histograms::sampled(px, &pieces, bits)?.cost()))
            });
            choose_cache(&costs.into_iter().collect::<Result<Vec<_>, CodecError>>()?)
        }
    };
    let starts = cache_starts(px, &pieces, cache_bits)?;
    // Without a cache this walks only the pixels no reference copies.
    let (hist, hits) = Histograms::of(px, &pieces, starts, cache_bits)?;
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
    let parts = par_map_owned(hits, |k, hits| {
        let piece = &pieces[k];
        let reserve = (bits_per_pixel * piece.range.len() as f64) as u64 + 32 * piece.refs.len() as u64 + 64;
        write_piece(px, piece, &hits, cache_bits, &codes, reserve)
    });
    for part in parts {
        bw.append(part?)?;
    }
    Ok(())
}
