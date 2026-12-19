//! Recover a DCTV picture from an Amiga ILBM. The Amiga sent a pattern of palette
//! colours to a video adapter. Each pair of screen positions carries one signal
//! sample. A normal palette rendering shows the pattern instead of the picture.
//!
//! Paul Greaves describes alternating colour differences and the line delay in
//! <https://retrocomputing.stackexchange.com/questions/2201/how-did-the-amiga-dctv-work>.
//! Thanks to Joey McDonald for the control-line and reduced-plane descriptions in
//! [The DCTV Post 1.1](https://aminet.net/package/docs/misc/DCTVpost). Its Figures 4
//! and 5 establish the sync pattern and palette wiring. See the verification notes
//! for the generated signals used to calibrate the digital RGB approximation.

use super::{Header, bad, be32, chunks, parse_header, planar_index, read_rows, unsupported};
use crate::error::CodecError;
use crate::image::{ChannelLayout, Image, SampleType};
use crate::options::{Limits, alloc_zeroed};

// First 256 blue low bits of the Amiga's four-bit-per-channel video output.
// Check the signal after palette lookup, since a remapped screen changes the indices.
pub(super) const SYNC: [u8; 32] = [
    0x00, 0x49, 0x87, 0x28, 0xde, 0x11, 0x0b, 0xef, 0xd2, 0x0c, 0x8e, 0x8b, 0x35, 0x5b, 0x75, 0xec, 0xb8, 0x29, 0x6b, 0x03, 0xf9, 0x2b, 0xb4, 0x34,
    0xee, 0x67, 0x1e, 0x7c, 0x4f, 0x53, 0x63, 0x15,
];

/// Does the first scanline of this ILBM carry a DCTV video signature?
///
/// Use this to protect an imported original. The regular IFF writer produces an
/// ordinary RGB bitmap. This probe reads at most one scanline of image data
/// and does not establish that the entire picture can be decoded.
pub fn is_iff_dctv(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"FORM") || bytes.get(8..12) != Some(b"ILBM") {
        return false;
    }
    let Ok(h) = parse_header(bytes, false) else { return false };
    if !candidate(&h) {
        return false;
    }
    let Some(body) = chunks(bytes).find(|c| &c.id == b"BODY") else { return false };
    let cmap = chunks(bytes).find(|c| &c.id == b"CMAP").map(|c| c.data);
    let row = h.width.div_ceil(16) as usize * 2;
    let Ok(mut line) = alloc_zeroed(row * usize::from(h.planes)) else { return false };
    read_rows(body.data, h.compression, row, &mut line).is_ok() && Signal::recognize(&h, cmap, &line).is_some()
}

fn candidate(h: &Header) -> bool {
    !h.chunky && h.width >= (SYNC.len() * 8) as u32 && (2..=4).contains(&h.planes)
}

pub(super) struct Signal<'a> {
    bitmap: &'a [u8],
    row: usize,
    planes: usize,
    pens: [u8; 16],
    colours: usize,
}

impl<'a> Signal<'a> {
    pub(super) fn recognize(h: &Header, cmap: Option<&[u8]>, bitmap: &'a [u8]) -> Option<Self> {
        if !candidate(h) {
            return None;
        }
        let planes = usize::from(h.planes);
        let palette = cmap?.as_chunks::<3>().0;
        let mut pens = [0; 16];
        for (pen, rgb) in pens.iter_mut().zip(palette) {
            // Blue low, red high, blue high and green high feed the adapter.
            *pen = ((rgb[2] & 0x10) >> 1) | ((rgb[0] & 0x80) >> 5) | ((rgb[2] & 0x80) >> 6) | (rgb[1] >> 7);
        }
        let row = h.width.div_ceil(16) as usize * 2;
        let signal = Self { bitmap, row, planes, pens, colours: palette.len() };
        signal.control(0).then_some(signal)
    }

    fn index(&self, y: usize, x: usize) -> usize {
        planar_index(self.bitmap, y * self.planes * self.row, self.row, self.planes, x)
    }

    fn pen(&self, y: usize, x: usize) -> u8 {
        self.pens[self.index(y, x)]
    }

    fn control(&self, y: usize) -> bool {
        // Only stored palette colours can establish sync. A missing entry
        // renders as black in ordinary ILBM, but cannot supply a sync bit.
        (0..SYNC.len() * 8).all(|x| {
            let i = self.index(y, x);
            i < self.colours && (self.pens[i] & 8 != 0) == super::bit_at(&SYNC, 0, x)
        })
    }

    pub(super) fn decode(&self, bytes: &[u8], h: &Header, limits: &Limits) -> Result<Image, CodecError> {
        if h.masking != 0 || !h.width.is_multiple_of(2) {
            return Err(unsupported("DCTV requires unmasked pairs of screen positions"));
        }
        if self.colours < 1 << self.planes {
            return Err(bad("incomplete DCTV palette"));
        }
        let fields = if h.height > 1 && self.control(1) { 2 } else { 1 };
        // Do not accept a chunk running past the declared FORM or silently
        // apply a single palette to a screen that changes it on different lines.
        let size = be32(bytes, 4).ok_or_else(|| bad("missing DCTV FORM size"))? as usize;
        let form = size.checked_add(8).and_then(|end| bytes.get(..end)).ok_or_else(|| bad("truncated DCTV FORM"))?;
        let mut consumed = 12;
        for chunk in chunks(form) {
            consumed += 8 + chunk.data.len() + chunk.data.len() % 2;
            match &chunk.id {
                b"CAMG" => {
                    let mode = be32(chunk.data, 0).ok_or_else(|| bad("short CAMG chunk"))?;
                    if (mode & 4 != 0) != (fields == 2) {
                        return Err(bad("DCTV field count disagrees with CAMG"));
                    }
                }
                b"CTBL" | b"PCHG" | b"SHAM" => return Err(unsupported("DCTV with a changing scanline palette")),
                _ => {}
            }
        }
        if consumed != form.len() {
            return Err(bad("incomplete DCTV chunk"));
        }
        if (h.height as usize) < 2 * fields {
            return Err(bad("missing DCTV picture lines"));
        }
        // Each interlaced field has its own control line and delay. Repeat
        // single-field lines vertically to keep the same display proportions.
        let height = (h.height - fields as u32) * (3 - fields as u32);
        limits.check(h.width, height, ChannelLayout::Rgb, SampleType::U8)?;
        let width = h.width as usize;
        let stride = width * 3;
        let mut out = alloc_zeroed(stride * height as usize)?;
        let mut delay = alloc_zeroed::<i32>(width / 2)?;
        for field in 0..fields {
            delay.fill(0);
            for (line, y) in (fields + field..h.height as usize).step_by(fields).enumerate() {
                let start = (line * 2 + field) * stride;
                let blue = line % 2 == 1;
                let shift = usize::from(blue);
                let mut previous = 0;
                let mut last_difference = 0;
                for (i, held) in delay.iter_mut().enumerate() {
                    let x = i * 2 + shift;
                    // The blue line starts one position later. Black borders
                    // complete the absent sample without reading row padding.
                    let sample = if x + 1 < width { interleave(self.pen(y, x), self.pen(y, x + 1)) } else { 0 };
                    let luma = (sample + previous) / 2;
                    let difference = if i % 2 == 0 { previous - sample } else { sample - previous };
                    let chroma = (difference + last_difference) / 4;
                    let (red_diff, blue_diff) = if blue { (*held, -chroma) } else { (chroma, -*held) };
                    *held = chroma;
                    previous = sample;
                    last_difference = difference;
                    let pixel = rgb(luma, red_diff, blue_diff);
                    let at = start + x * 3;
                    out[at..at + 3].copy_from_slice(&pixel);
                    if x + 1 < width {
                        out[at + 3..at + 6].copy_from_slice(&pixel);
                    }
                }
                if fields == 1 {
                    out.copy_within(start..start + stride, start + stride);
                }
            }
        }
        Image::from_u8(h.width, height, ChannelLayout::Rgb, out)
    }
}

fn interleave(a: u8, b: u8) -> i32 {
    let mut sample = 0;
    for bit in 0..4 {
        sample |= i32::from(((a >> bit) & 1) * 2 + ((b >> bit) & 1)) << (bit * 2);
    }
    sample
}

// Calibrated against generated ramps and colour bars with RECOIL 7.0.0.
// Clamp the pedestal-adjusted luma first. Round the combined green correction
// toward zero only once, so small opposite differences cancel.
fn rgb(luma: i32, red: i32, blue: i32) -> [u8; 3] {
    let y = ((luma - 64) * 8 / 5).clamp(0, 255);
    let channel = |delta: i32| (y + delta).clamp(0, 255) as u8;
    [channel(20 * red / 11), channel(-(593 * red + 404 * blue) / 640), channel(178 * blue / 55)]
}
