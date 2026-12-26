//! Explicit MSB-first prefix codes. TRUE codes specify a T.81 difference
//! category. In format 6 the symbol indexes a signed difference directly.
use super::{Plane, bad, short, word};
use crate::{
    Result,
    huffman::{self, Bits, Huffman},
};

pub(super) fn table(bytes: &[u8]) -> Result<Huffman> {
    let mut codes = Vec::new();
    let mut used = [false; 256];
    for pair in bytes.as_chunks::<2>().0 {
        let (n, code) = (pair[0], pair[1] as usize);
        if n == 0 {
            break;
        }
        if n > 8 || codes.len() >= 16 {
            return Err(bad());
        }
        let span = 256 >> n;
        if code % span != 0 || used[code..code + span].contains(&true) {
            return Err(bad());
        }
        used[code..code + span].fill(true);
        codes.push(((code as u16) << 4, n));
    }
    if codes.is_empty() {
        return Err(bad());
    }
    Huffman::new(&codes)
}

// The first two samples in each row predict from two rows up.
// The rest predict from two columns back, independently on each plane.
pub(super) fn predict(src: &[u8], huff: &Huffman, seed: u16, w: usize, h: usize) -> Result<Vec<u16>> {
    let mut bits = Bits::new(src);
    let mut prev = [[seed; 2]; 2];
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let mut pair = prev[y % 2];
        for x in 0..w {
            let d = huffman::diff(&mut bits, huff).ok_or_else(bad)?;
            let value = u16::try_from(i32::from(pair[x % 2]) + d).map_err(|_| bad())?;
            if x < 2 {
                prev[y % 2][x] = value
            }
            pair[x % 2] = value;
            out.push(value);
        }
        if bits.overrun() {
            return Err(bad());
        }
    }
    if bits.consumed_bits().div_ceil(8) != src.len() {
        return Err(bad());
    }
    Ok(out)
}

pub(super) fn byte_deltas(src: &[u8], huff: &Huffman, n: usize) -> Result<Vec<u8>> {
    let mut bits = Bits::new(src);
    let mut last = 0u8;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        last = last.wrapping_add(huffman::diff(&mut bits, huff).ok_or_else(bad)? as u8);
        out.push(last);
    }
    // CAMF 5 declares the decoded byte count separately. Its coded
    // envelope includes a trailer beyond the final delta.
    if bits.overrun() {
        return Err(bad());
    }
    Ok(out)
}

pub(super) fn planar(s: &[u8], planes: &mut [Plane; 3], split: bool, full: bool) -> Result<()> {
    let (table_start, sizes) = if split { (48, 84) } else { (36, 64) };
    let mut start = sizes + 12;
    let code = table(s.get(table_start..sizes).ok_or_else(bad)?)?;
    for (i, p) in planes.iter_mut().enumerate() {
        let n = word(s, sizes + 4 * i)?;
        let src = s.get(start..start.checked_add(n).ok_or_else(bad)?).ok_or_else(bad)?;
        if n > usize::MAX / 16 || n * 8 < p.width * p.height {
            return Err(bad());
        }
        if full {
            p.samples = predict(src, &code, short(s, table_start - 8 + i * 2)?, p.width, p.height)?
        }
        start += n.next_multiple_of(16);
    }
    if start != s.len() {
        return Err(bad());
    }
    Ok(())
}

#[derive(Default)]
struct Node {
    children: [Option<usize>; 2],
    delta: Option<i16>,
}

fn tree(s: &[u8]) -> Result<Vec<Node>> {
    let mut nodes = vec![Node::default()];
    for i in 0..1024 {
        let entry = word(s, 2076 + i * 4)?;
        if entry == 0 {
            continue;
        }
        let len = entry >> 27;
        let path = entry & 0x7ffffff;
        if !(1..=27).contains(&len) || path >= 1 << len {
            return Err(bad());
        }
        let mut index = 0;
        for shift in (0..len).rev() {
            if nodes[index].delta.is_some() {
                return Err(bad());
            }
            let bit = (path >> shift) & 1;
            let next = nodes.len();
            index = *nodes[index].children[bit].get_or_insert(next);
            if index == next {
                nodes.push(Node::default());
            }
        }
        if nodes[index].children != [None; 2] || nodes[index].delta.replace(short(s, 28 + 2 * i)? as i16).is_some() {
            return Err(bad());
        }
    }
    if nodes.len() == 1 {
        return Err(bad());
    }
    Ok(nodes)
}

// The predictor is signed, including negative read noise. Preserve the
// entire i16 range in RawData::U16 by moving zero to 32768.
pub(super) fn rows(s: &[u8], planes: &mut [Plane; 3], full: bool) -> Result<()> {
    let (w, h) = (planes[0].width, planes[0].height);
    let end = s.len().checked_sub(4 * h).ok_or_else(bad)?;
    let data = s.get(6172..end).ok_or_else(bad)?;
    if data.len() > usize::MAX / 16 || data.len() * 8 < w * h * 3 || word(s, end)? != 0 {
        return Err(bad());
    }
    let nodes = tree(s)?;
    let mut start = 0;
    for y in 0..h {
        let next = if y + 1 == h { data.len() } else { word(s, end + 4 * (y + 1))? };
        let row = data.get(start..next).ok_or_else(bad)?;
        if row.len() * 8 < w * 3 || !row.len().is_multiple_of(4) {
            return Err(bad());
        }
        start = next;
        if !full {
            continue;
        }
        let mut bits = Bits::new(row);
        let mut values = [32768u16; 3];
        for _ in 0..w {
            for (v, plane) in values.iter_mut().zip(planes.iter_mut()) {
                let mut node = &nodes[0];
                while node.delta.is_none() {
                    node = &nodes[node.children[bits.get(1) as usize].ok_or_else(bad)?];
                }
                *v = v.checked_add_signed(node.delta.ok_or_else(bad)?).ok_or_else(bad)?;
                plane.samples.push(*v);
            }
            if bits.overrun() {
                return Err(bad());
            }
        }
        if bits.consumed_bits().div_ceil(32) != row.len() / 4 {
            return Err(bad());
        }
    }
    Ok(())
}
