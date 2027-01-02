//! Black Belt Systems HAM-E still pictures. See HAME.md for the screen
//! layout, channel-order discrepancy and generated conformance checks.

use super::{Header, bad, be32, chunks, parse_header, planar_index, read_rows, unsupported};
use crate::error::CodecError;
use crate::image::{ChannelLayout, Image, SampleType};
use crate::options::Limits;

const REG: u8 = 0x14;
const HAM: u8 = 0x18;
const PREFIX: [u8; 7] = [0xa2, 0xf5, 0x84, 0xdc, 0x6d, 0xb0, 0x7f];

/// Whether an eligible ILBM begins with a HAM-E palette line. Use this after successful
/// decoding to protect the source from an ordinary IFF save. Reads only the
/// first four plane rows and does not validate the rest of the picture.
pub fn is_iff_hame(bytes: &[u8]) -> bool {
    if bytes.get(..4) != Some(b"FORM") || bytes.get(8..12) != Some(b"ILBM") {
        return false;
    }
    let Ok(h) = parse_header(bytes, false) else { return false };
    if !candidate(&h) {
        return false;
    }
    let Some(body) = chunks(bytes).find(|c| &c.id == b"BODY") else { return false };
    let cmap = chunks(bytes).find(|c| &c.id == b"CMAP").map(|c| c.data);
    let stride = (h.width as usize).div_ceil(16) * 2;
    let mut first = vec![0; 4 * stride]; // BMHD width is u16, at most 32 KiB.
    read_rows(body.data, h.compression, stride, &mut first).is_ok() && Screen::recognize(bytes, &h, cmap, &first).is_some()
}

fn candidate(h: &Header) -> bool {
    // A control line needs 16 trigger positions followed by 64 RGB triples.
    // A marker in an ordinary bitmap must not take away its colour or mask.
    !h.chunky && h.planes == 4 && h.masking == 0 && h.width >= 400 && h.width.is_multiple_of(2)
}

// At most four palette lines per field and two fields. Check the smallest
// possible image before probing the first row. decode checks the exact size.
pub(super) fn recovery_may_fit(bytes: &[u8], h: &Header, limits: &Limits) -> bool {
    candidate(h) && limits.check(h.width / 2, h.height.saturating_sub(8).max(1), ChannelLayout::Rgb, SampleType::U8).is_ok() && is_iff_hame(bytes)
}

// The normal HIRES and HIRESLACE keys from graphics/modeid.h, with the
// default, NTSC or PAL monitor. SUPER and dual playfield also set bit 15.
fn supported_viewport(mode: u32) -> bool {
    matches!(mode, 0x8000 | 0x8004 | 0x0001_9000 | 0x0001_9004 | 0x0002_9000 | 0x0002_9004)
}

pub(super) struct Screen {
    signals: [u8; 16],
    stride: usize,
}

impl Screen {
    pub(super) fn recognize(bytes: &[u8], h: &Header, cmap: Option<&[u8]>, stored: &[u8]) -> Option<Self> {
        if !candidate(h) {
            return None;
        }
        // The adapter sees the four digital video lines, not the palette index.
        // Require all 16 possible values even for a screen with reordered pens.
        let mut signals = [0; 16];
        let mut seen = 0u16;
        for (dst, rgb) in signals.iter_mut().zip(cmap?.get(..48)?.as_chunks::<3>().0) {
            *dst = ((rgb[0] >> 4) & 8) | ((rgb[1] >> 5) & 4) | ((rgb[2] >> 6) & 2) | ((rgb[2] >> 4) & 1);
            seen |= 1 << *dst;
        }
        let screen = Self { signals, stride: (h.width as usize).div_ceil(16) * 2 };
        if seen != u16::MAX || screen.marker(stored).is_none() {
            return None;
        }
        // An absent CAMG can still describe a single palette line.
        if let Some(camg) = chunks(bytes).find(|c| &c.id == b"CAMG")
            && !supported_viewport(be32(camg.data, 0)?)
        {
            return None;
        }
        Some(screen)
    }

    fn byte(&self, row: &[u8], x: usize) -> u8 {
        let signal = |i| self.signals[planar_index(row, 0, self.stride, 4, i)];
        (signal(2 * x) << 4) | signal(2 * x + 1)
    }

    fn marker(&self, row: &[u8]) -> Option<u8> {
        if !PREFIX.iter().enumerate().all(|(x, &v)| self.byte(row, x) == v) {
            return None;
        }
        let mode = self.byte(row, 7);
        matches!(mode, REG | HAM).then_some(mode)
    }

    pub(super) fn decode(&self, bytes: &[u8], h: &Header, stored: &[u8], limits: &Limits) -> Result<Image, CodecError> {
        let end = be32(bytes, 4).and_then(|n| (n as usize).checked_add(8)).ok_or_else(|| bad("invalid HAM-E FORM size"))?;
        let form = bytes.get(..end).ok_or_else(|| bad("truncated HAM-E FORM"))?;
        let mut viewport = None;
        let mut body = false;
        for chunk in chunks(form) {
            match &chunk.id {
                b"BODY" if body => return Err(bad("multiple HAM-E bodies")),
                b"BODY" => body = true,
                b"CAMG" => {
                    let mode = be32(chunk.data, 0).ok_or_else(|| bad("short HAM-E viewport"))?;
                    if viewport.replace(mode).is_some() || !supported_viewport(mode) {
                        return Err(unsupported("HAM-E needs a single high-resolution viewport"));
                    }
                }
                b"PCHG" | b"CTBL" | b"SHAM" | b"DYCP" => return Err(unsupported("HAM-E with scanline palette changes")),
                _ => {}
            }
        }
        if !body {
            return Err(bad("HAM-E body outside FORM"));
        }
        let fields = if viewport.is_some_and(|v| v & 4 != 0) { 2 } else { 1 };
        let mode = self.marker(stored).ok_or_else(|| bad("missing HAM-E marker"))?;
        let mut tables = [[[0u8; 3]; 256]; 2];
        let mut rows = stored.chunks_exact(4 * self.stride).peekable();
        let mut headers: usize = 0;
        while let Some(next_mode) = rows.peek().and_then(|row| self.marker(row)) {
            if next_mode != mode || headers >= 4 * fields {
                return Err(unsupported("mixed modes or too many HAM-E palette lines"));
            }
            let row = rows.next().ok_or_else(|| bad("missing HAM-E palette line"))?;
            let base = headers / fields * 64;
            let table = &mut tables[headers % fields];
            for (i, channel) in table[base..base + 64].iter_mut().flatten().enumerate() {
                *channel = self.byte(row, 8 + i);
            }
            headers += 1;
        }
        if viewport.is_none() && headers > 1 {
            return Err(unsupported("ambiguous HAM-E field order without CAMG"));
        }
        if !headers.is_multiple_of(fields) || rows.len() < fields {
            return Err(bad("incomplete HAM-E palette or picture"));
        }
        let colors = headers / fields * 64;
        let width = h.width / 2;
        let height = rows.len() as u32;
        limits.check(width, height, ChannelLayout::Rgb, SampleType::U8)?;
        let mut out = crate::options::alloc_zeroed::<u8>(width as usize * height as usize * 3)?;
        for (y, (row, line)) in rows.zip(out.chunks_exact_mut(width as usize * 3)).enumerate() {
            if self.marker(row).is_some() {
                return Err(unsupported("HAM-E mode change inside a picture"));
            }
            let palette = &tables[y % fields][..colors];
            let mut held = [0; 3];
            let mut bank = 0;
            for (x, pixel) in line.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let v = self.byte(row, x);
                match v {
                    60..=63 if mode == HAM => bank = usize::from(v - 60) * 64,
                    64..=127 if mode == HAM => held[2] = v << 2,
                    128..=191 if mode == HAM => held[0] = v << 2,
                    192.. if mode == HAM => held[1] = v << 2,
                    _ => held = *palette.get(bank + usize::from(v)).ok_or_else(|| bad("HAM-E pixel uses a missing palette bank"))?,
                }
                *pixel = held;
            }
        }
        Image::from_u8(width, height, ChannelLayout::Rgb, out)
    }
}
