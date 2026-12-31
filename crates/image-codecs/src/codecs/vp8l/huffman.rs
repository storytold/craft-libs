//! Prefix codes (RFC 9649 §3.7.2): length-limited Huffman code lengths from symbol counts, the
//! canonical codes they give, and the code's description in the bitstream (the "simple" form
//! for one or two small symbols, else the code lengths run-length coded with the code-length code).

use super::bits::BitWriter;

/// The longest code a prefix code may use.
const MAX_LENGTH: u8 = 15;
/// The longest code the code-length code may use (its lengths are written in 3 bits).
const MAX_CODE_LENGTH_LENGTH: u8 = 7;
/// The order the code-length code's own lengths are written in.
const CODE_LENGTH_ORDER: [usize; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// A prefix code ready to write symbols with: per symbol the bit-reversed code in the low 16
/// bits and its length above. A code of one symbol writes no bits at all, as the decoder reads
/// none.
pub(super) struct Code(Vec<u32>);

impl Code {
    /// The code of `symbol` and its length in bits.
    #[inline(always)]
    pub(super) fn get(&self, symbol: usize) -> (u32, u32) {
        let e = self.0[symbol];
        (e & 0xffff, e >> 16)
    }

    #[inline]
    pub(super) fn put(&self, bw: &mut BitWriter, symbol: usize) {
        let (code, len) = self.get(symbol);
        bw.put(code, len);
    }
}

/// Code lengths for `counts`, none longer than `max_len`: Huffman's, with the smallest counts
/// raised step by step until the deepest code fits. Unused symbols get 0; a lone used symbol 1.
pub(super) fn lengths(counts: &[u32], max_len: u8) -> Vec<u8> {
    let mut lens = vec![0u8; counts.len()];
    let used: Vec<usize> = (0..counts.len()).filter(|&s| counts[s] > 0).collect();
    match used.as_slice() {
        [] => return lens,
        [only] => {
            lens[*only] = 1;
            return lens;
        }
        _ => {}
    }
    let mut floor = 1u32;
    loop {
        huffman_depths(counts, &used, floor, &mut lens);
        if lens.iter().all(|&l| l <= max_len) {
            return lens;
        }
        floor = floor.saturating_mul(2);
    }
}

/// Huffman code lengths for the `used` symbols, each count raised to at least `floor`, by the
/// two-queue method (leaves sorted by weight, merged nodes come out in weight order).
fn huffman_depths(counts: &[u32], used: &[usize], floor: u32, lens: &mut [u8]) {
    let mut leaves: Vec<(u64, usize)> = used.iter().map(|&s| (u64::from(counts[s].max(floor)), s)).collect();
    leaves.sort_unstable();
    let n = leaves.len();
    // Nodes 0..n are the leaves in sorted order, n.. the merged ones in creation order.
    let mut weight: Vec<u64> = leaves.iter().map(|l| l.0).collect();
    let mut parent = vec![0usize; 2 * n - 1];
    let (mut next_leaf, mut next_merged) = (0usize, n);
    for _ in 0..n - 1 {
        let mut pick = || {
            let take_leaf = next_leaf < n && (next_merged >= weight.len() || weight[next_leaf] <= weight[next_merged]);
            if take_leaf {
                next_leaf += 1;
                next_leaf - 1
            } else {
                next_merged += 1;
                next_merged - 1
            }
        };
        let (a, b) = (pick(), pick());
        let id = weight.len();
        weight.push(weight[a] + weight[b]);
        parent[a] = id;
        parent[b] = id;
    }
    // A parent is always created after its children, so walking down from the root works.
    let mut depth = vec![0u8; 2 * n - 1];
    for i in (0..2 * n - 2).rev() {
        depth[i] = depth[parent[i]].saturating_add(1);
    }
    for (i, &(_, s)) in leaves.iter().enumerate() {
        lens[s] = depth[i];
    }
}

/// Canonical codes for `lens` (shorter codes first, then by symbol), bit-reversed for writing
/// least significant bit first.
fn canonical(lens: &[u8]) -> Vec<u16> {
    let mut count = [0u16; MAX_LENGTH as usize + 1];
    for &l in lens.iter().filter(|&&l| l > 0) {
        count[usize::from(l)] += 1;
    }
    let mut next = [0u16; MAX_LENGTH as usize + 1];
    let mut code = 0u16;
    for len in 1..=usize::from(MAX_LENGTH) {
        code = (code + count[len - 1]) << 1;
        next[len] = code;
    }
    lens.iter()
        .map(|&l| {
            if l == 0 {
                return 0;
            }
            let c = next[usize::from(l)];
            next[usize::from(l)] += 1;
            c.reverse_bits() >> (16 - u32::from(l))
        })
        .collect()
}

/// Builds the prefix code for `counts`, writes its description and returns it.
pub(super) fn write_code(bw: &mut BitWriter, counts: &[u32]) -> Code {
    let lens = lengths(counts, MAX_LENGTH);
    let used: Vec<usize> = (0..lens.len()).filter(|&s| lens[s] > 0).take(3).collect();
    match used.as_slice() {
        [] => write_simple(bw, 0, None),
        [s] if *s < 256 => write_simple(bw, *s, None),
        [a, b] if *b < 256 => write_simple(bw, *a, Some(*b)),
        _ => write_lengths(bw, &lens),
    }
    // One symbol: the decoder knows it without reading a bit.
    let single = used.len() == 1;
    Code(canonical(&lens).iter().zip(&lens).map(|(&c, &l)| if single { 0 } else { u32::from(c) | (u32::from(l) << 16) }).collect())
}

/// The simple form: one or two symbols below 256, the smaller first (it gets code 0).
fn write_simple(bw: &mut BitWriter, first: usize, second: Option<usize>) {
    bw.put(1, 1);
    bw.put(u32::from(second.is_some()), 1);
    if first < 2 {
        bw.put(0, 1);
        bw.put(first as u32, 1);
    } else {
        bw.put(1, 1);
        bw.put(first as u32, 8);
    }
    if let Some(s) = second {
        bw.put(s as u32, 8);
    }
}

/// The normal form: the lengths as code-length symbols (0..=15 a length, 16 repeats the last
/// non-zero length 3..=6 times, 17 and 18 write 3..=10 and 11..=138 zeros), themselves coded with
/// a code-length code whose lengths come first.
fn write_lengths(bw: &mut BitWriter, lens: &[u8]) {
    let tokens = run_length(lens);
    let mut hist = [0u32; 19];
    for &(sym, _) in &tokens {
        hist[usize::from(sym)] += 1;
    }
    let cl_lens = lengths(&hist, MAX_CODE_LENGTH_LENGTH);
    let written = CODE_LENGTH_ORDER.iter().rposition(|&s| cl_lens[s] > 0).map_or(0, |p| p + 1).max(4);
    bw.put(0, 1);
    bw.put(written as u32 - 4, 4);
    for &s in &CODE_LENGTH_ORDER[..written] {
        bw.put(u32::from(cl_lens[s]), 3);
    }
    // No explicit symbol count: the lengths cover the whole alphabet.
    bw.put(0, 1);
    let single = cl_lens.iter().filter(|&&l| l > 0).count() == 1;
    let codes = canonical(&cl_lens);
    for (sym, extra) in tokens {
        let s = usize::from(sym);
        if !single {
            bw.put(u32::from(codes[s]), u32::from(cl_lens[s]));
        }
        match sym {
            16 => bw.put(u32::from(extra), 2),
            17 => bw.put(u32::from(extra), 3),
            18 => bw.put(u32::from(extra), 7),
            _ => {}
        }
    }
}

/// `lens` as (code-length symbol, extra-bits value) pairs.
fn run_length(lens: &[u8]) -> Vec<(u8, u8)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lens.len() {
        let v = lens[i];
        let run = lens[i..].iter().take_while(|&&l| l == v).count();
        i += run;
        if v == 0 {
            zero_run(&mut out, run);
        } else {
            value_run(&mut out, v, run);
        }
    }
    out
}

fn zero_run(out: &mut Vec<(u8, u8)>, mut run: usize) {
    while run >= 11 {
        let r = run.min(138);
        out.push((18, (r - 11) as u8));
        run -= r;
    }
    if run >= 3 {
        out.push((17, (run - 3) as u8));
    } else {
        out.extend(std::iter::repeat_n((0, 0), run));
    }
}

fn value_run(out: &mut Vec<(u8, u8)>, v: u8, mut run: usize) {
    out.push((v, 0));
    run -= 1;
    while run >= 3 {
        let r = run.min(6);
        out.push((16, (r - 3) as u8));
        run -= r;
    }
    out.extend(std::iter::repeat_n((v, 0), run));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fibonacci counts make plain Huffman codes as deep as the alphabet is long; the limited
    /// lengths must stay within the limit and still form a complete code (Kraft sum exactly 1),
    /// which the decoder requires of every code with two or more symbols.
    #[test]
    fn skewed_counts_give_complete_codes_within_the_limit() {
        let mut fib = vec![1u32, 1];
        while fib.len() < 40 {
            let n = fib[fib.len() - 1] + fib[fib.len() - 2];
            fib.push(n);
        }
        for (counts, limit) in [(fib.clone(), MAX_LENGTH), (fib[..19].to_vec(), MAX_CODE_LENGTH_LENGTH)] {
            let lens = lengths(&counts, limit);
            assert!(lens.iter().all(|&l| (1..=limit).contains(&l)), "{lens:?}");
            let kraft: u64 = lens.iter().map(|&l| 1u64 << (u32::from(limit) - u32::from(l))).sum();
            assert_eq!(kraft, 1u64 << limit, "{lens:?}");
        }
    }
}
