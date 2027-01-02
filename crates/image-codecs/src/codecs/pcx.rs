//! ZSoft PCX (Paintbrush) reader: strictly bounded scanline RLE, 16/256-colour
//! palettes, 8-bit RGB and four-plane RGBA. Read-only: modern saves should use PNG.

use crate::SampleType;
use crate::error::CodecError;
use crate::format::Format;
use crate::image::{ChannelLayout, Image};
use crate::options::Limits;

const HEADER: usize = 128;

fn bad(reason: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(Format::Pcx, reason)
}
fn le16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

/// PCX lacks a strong magic number. Require plausible complete header fields before
/// identifying it, rather than classifying every file starting with 0x0a as PCX.
pub(crate) fn looks_like_pcx(b: &[u8]) -> bool {
    if b.len() < HEADER || b[0] != 0x0a || !matches!(b[1], 0 | 2..=5) || b[2] != 1 {
        return false;
    }
    let bits = b[3];
    let planes = b[65];
    let stride = u32::from(le16(b, 66));
    let (x0, y0, x1, y1) = (le16(b, 4), le16(b, 6), le16(b, 8), le16(b, 10));
    if x1 < x0 || y1 < y0 || !matches!(bits, 1 | 2 | 4 | 8) || !(1..=4).contains(&planes) {
        return false;
    }
    let width = u32::from(x1 - x0) + 1;
    let min_stride = (width * u32::from(bits)).div_ceil(8);
    stride >= min_stride && stride > 0 && (bits != 8 || matches!(planes, 1 | 3 | 4)) && (bits == 8 || u32::from(bits) * u32::from(planes) <= 4)
}

/// The dimensions declared by a plausible PCX header, without decoding its pixels.
pub(crate) fn dimensions(b: &[u8]) -> Option<(u32, u32)> {
    looks_like_pcx(b).then(|| (u32::from(le16(b, 8) - le16(b, 4)) + 1, u32::from(le16(b, 10) - le16(b, 6)) + 1))
}

/// Read one compressed scanline, including all planes. RLE packets never cross a scanline.
fn read_row(b: &[u8], pos: &mut usize, out: &mut [u8]) -> Result<(), CodecError> {
    let mut n = 0;
    while n < out.len() {
        let code = *b.get(*pos).ok_or_else(|| bad("truncated pixel RLE"))?;
        *pos += 1;
        let (count, value) = if code >= 0xc0 {
            let count = usize::from(code & 0x3f);
            let value = *b.get(*pos).ok_or_else(|| bad("truncated RLE packet"))?;
            *pos += 1;
            (count, value)
        } else {
            (1, code)
        };
        if count == 0 || count > out.len() - n {
            return Err(bad("RLE packet crosses a scanline or has zero length"));
        }
        out[n..n + count].fill(value);
        n += count;
    }
    Ok(())
}

// Paintbrush 2.5 used fixed EGA colours. Version 2.8 could omit the
// palette, so these are display defaults, not recovered RGB values.
// See the ZSoft PCX manual (1988), File Header Format, and
// https://www.fileformat.info/format/pcx/egff.htm (Version and Palette).
fn default_palette(depth: usize) -> [[u8; 3]; 16] {
    // Use the first four EGA colours when the CGA settings are unknown.
    let mut palette = std::array::from_fn(|i| {
        let bright = if i & 8 != 0 { 85 } else { 0 };
        [4, 2, 1].map(|bit| bright + if i & bit != 0 { 170 } else { 0 })
    });
    palette[6][1] = 85; // EGA brown
    if depth == 1 {
        palette[1] = [255; 3];
    }
    palette
}

pub(crate) fn decode(b: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    if !looks_like_pcx(b) {
        return Err(bad("invalid PCX header or unsupported pixel layout"));
    }
    let (w, h) = dimensions(b).ok_or_else(|| bad("invalid PCX header or unsupported pixel layout"))?;
    let layout = if b[3] == 8 && b[65] == 4 { ChannelLayout::Rgba } else { ChannelLayout::Rgb };
    limits.check(w, h, layout, SampleType::U8)?;
    let (bits, planes, stride) = (usize::from(b[3]), usize::from(b[65]), usize::from(le16(b, 66)));
    let row_len = stride.checked_mul(planes).ok_or_else(|| bad("row size overflow"))?;
    let total = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(layout.channels())).ok_or_else(|| bad("pixel size overflow"))?;
    // The last 769 bytes may contain a VGA palette for 8-bit indexed images.
    let mut vga = bits == 8 && planes == 1 && b.len() >= HEADER + 769 && b[b.len() - 769] == 0x0c;
    if bits == 8 && planes == 1 && !vga && le16(b, 68) != 2 {
        return Err(bad("8-bit indexed PCX has no 256-colour palette"));
    }
    let mut image_end = if vga { b.len() - 769 } else { b.len() };
    let ambiguous_palette = vga && le16(b, 68) == 2;
    // A 63-byte RLE packet takes 2 bytes; a trailing remainder of 1 byte below 0xC0
    // can be encoded as a 1-byte literal, while any larger remainder takes at least 2 bytes.
    // Because RLE packets may span planes within a scanline (`row_len`), compute the
    // minimum encoded bytes across the full scanline (`row_len`) and multiply by `h`.
    // Reject inputs that cannot possibly contain all scanlines before allocating
    // the decoded image buffer.
    let min_packets = (row_len / 63)
        .checked_mul(2)
        .and_then(|n| {
            n.checked_add(match row_len % 63 {
                0 => 0,
                1 => 1,
                _ => 2,
            })
        })
        .ok_or_else(|| bad("compressed row size overflow"))?;
    let min_encoded = min_packets.checked_mul(h as usize).ok_or_else(|| bad("compressed image size overflow"))?;
    let encoded_end = if ambiguous_palette { b.len() } else { image_end };
    let encoded_len = encoded_end.saturating_sub(HEADER);
    if encoded_len < min_encoded {
        return Err(bad("PCX pixel data is too short for the declared image"));
    }
    let mut row = vec![0u8; row_len];
    if ambiguous_palette {
        // Palette-free grayscale images can contain 0x0c at the expected
        // VGA marker position. Validate the scanline boundary before
        // allocating the image, using the existing bounded RLE reader.
        let mut raster_end = HEADER;
        for _ in 0..h {
            read_row(b, &mut raster_end, &mut row)?;
        }
        if raster_end > image_end {
            // Keep a genuine palette when the raster ends before it.
            // Otherwise accept only an exact palette-free raster.
            if raster_end != b.len() {
                return Err(bad("ambiguous grayscale PCX palette boundary"));
            }
            vga = false;
            image_end = b.len();
        }
    }
    // Version codes 0 and 3 have no custom header palette. Two black
    // entries in an explicit palette are still valid colours.
    let fallback = (bits < 8 && matches!(b[1], 0 | 3)).then(|| default_palette(bits * planes));
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(total).map_err(|_| bad("PCX pixel buffer is too large"))?;
    pixels.resize(total, 0);
    let mut p = HEADER;
    let width = w as usize;
    for y in 0..h as usize {
        read_row(&b[..image_end], &mut p, &mut row)?;
        for x in 0..width {
            let rgba = if bits == 8 && planes == 4 {
                [row[x], row[stride + x], row[2 * stride + x], row[3 * stride + x]]
            } else if bits == 8 && planes == 3 {
                [row[x], row[stride + x], row[2 * stride + x], 255]
            } else {
                let index = if bits == 8 {
                    usize::from(row[x])
                } else {
                    let bit = x * bits;
                    let shift = 8 - bits - (bit % 8);
                    let mask = (1usize << bits) - 1;
                    (0..planes).fold(0usize, |v, plane| {
                        let sample = (usize::from(row[plane * stride + bit / 8]) >> shift) & mask;
                        v | sample << (plane * bits)
                    })
                };
                if vga {
                    let o = image_end + 1 + index * 3;
                    [b[o], b[o + 1], b[o + 2], 255]
                } else if bits == 8 {
                    let g = index as u8;
                    [g, g, g, 255] // palette-info 2: gray scale
                } else if let Some(palette) = &fallback {
                    let [r, g, b] = palette[index];
                    [r, g, b, 255]
                } else {
                    let o = 16 + index * 3;
                    [b[o], b[o + 1], b[o + 2], 255]
                }
            };
            let start = (y * width + x) * layout.channels();
            pixels[start..start + layout.channels()].copy_from_slice(&rgba[..layout.channels()]);
        }
    }
    let mut image = Image::from_u8(w, h, layout, pixels)?;
    let (xdpi, ydpi) = (le16(b, 12), le16(b, 14));
    if xdpi > 0 && ydpi > 0 {
        image.meta.dpi = Some((f32::from(xdpi), f32::from(ydpi)));
    }
    Ok(image)
}
