//! Run-length coding of presentation graphics objects: 8-bit palette indices, line by line.
//!
//! A byte other than zero is one pixel of that index. A zero byte starts a run: `00 0LLLLLL`
//! (1 to 63 pixels of index 0), `00 01LLLLLL LLLLLLLL` (64 to 16 383 of index 0), `00 10LLLLLL CC`
//! (3 to 63 of index C), `00 11LLLLLL LLLLLLLL CC` (64 to 16 383 of index C); `00 00` ends a line.

use super::{Error, Result};

const MAX_RUN: usize = 16_383;

/// Codes a `width × height` picture of palette indices, each run in its shortest form and each
/// line ended by `00 00`.
pub fn rle_encode(width: u16, height: u16, pixels: &[u8]) -> Result<Vec<u8>> {
    let w = usize::from(width);
    if pixels.len() != w * usize::from(height) {
        return Err(Error::Invalid("pixel count"));
    }
    let mut out = Vec::new();
    if w == 0 {
        for _ in 0..height {
            out.extend_from_slice(&[0, 0]);
        }
        return Ok(out);
    }
    for line in pixels.chunks_exact(w) {
        let mut i = 0;
        while let Some(&value) = line.get(i) {
            let run = line[i..].iter().take_while(|&&p| p == value).count();
            push_run(&mut out, value, run);
            i += run;
        }
        out.extend_from_slice(&[0, 0]);
    }
    Ok(out)
}

fn push_run(out: &mut Vec<u8>, value: u8, mut left: usize) {
    while left > 0 {
        let n = left.min(MAX_RUN);
        match (value, n) {
            (0, 1..=63) => out.extend_from_slice(&[0, n as u8]),
            (0, _) => out.extend_from_slice(&[0, 0x40 | (n >> 8) as u8, n as u8]),
            (_, 1..=2) => out.extend(std::iter::repeat_n(value, n)),
            (_, 3..=63) => out.extend_from_slice(&[0, 0x80 | n as u8, value]),
            _ => out.extend_from_slice(&[0, 0xC0 | (n >> 8) as u8, n as u8, value]),
        }
        left -= n;
    }
}

/// Decodes a `width × height` picture. A line that runs past `width`, ends short or is missing
/// is an error; bytes after the last line are ignored.
pub fn rle_decode(width: u16, height: u16, data: &[u8]) -> Result<Vec<u8>> {
    let w = usize::from(width);
    let total = w * usize::from(height);
    if total > crate::bitmap::MAX_BITMAP_PIXELS {
        return Err(Error::TooLarge("object"));
    }
    let mut out = Vec::with_capacity(total);
    let mut bytes = data.iter().copied();
    let mut next = || bytes.next().ok_or(Error::Truncated("object data"));
    for _ in 0..height {
        let line_start = out.len();
        loop {
            let first = next()?;
            let (value, run) = if first != 0 {
                (first, 1)
            } else {
                let second = next()?;
                let short = usize::from(second & 0x3F);
                match second >> 6 {
                    0 if short == 0 => break,
                    0 => (0, short),
                    1 => (0, (short << 8) | usize::from(next()?)),
                    2 => (next()?, short),
                    _ => {
                        let run = (short << 8) | usize::from(next()?);
                        (next()?, run)
                    }
                }
            };
            if out.len() - line_start + run > w {
                return Err(Error::Invalid("run past the end of its line"));
            }
            out.resize(out.len() + run, value);
        }
        if out.len() - line_start != w {
            return Err(Error::Invalid("line shorter than the object"));
        }
    }
    Ok(out)
}
