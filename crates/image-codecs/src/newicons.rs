//! Enhanced images in Amiga NewIcons .info files. See the public
//! [NewIcon extension description](https://en.wikibooks.org/wiki/Aros/Developer/Docs/Libraries/Icon#NewIcon_extension),
//! [authoring limits](https://www.amiganet.org/newicons/faq/) and
//! [DiskObject block order](https://fileformats.org/image/icon/info/data/).
//! Classic fallback planes are skipped by length. Never use a fallback as the enhanced image.

use crate::{CodecError, Limits};

/// The stored enhanced artwork. A second image is independent of classic selection flags.
#[derive(Debug)]
#[non_exhaustive]
pub struct Icon {
    pub normal: Bitmap,
    pub selected: Option<Bitmap>,
}

/// A single state before any screen palette mapping. Index zero retains its RGB even when transparent.
#[derive(Debug)]
#[non_exhaustive]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub transparent_zero: bool,
    /// Consecutive red, green and blue bytes, in file order.
    pub palette_rgb: Vec<u8>,
    /// Row-major, one byte per pixel.
    pub indices: Vec<u8>,
}

fn invalid(reason: &str) -> CodecError {
    CodecError::InvalidImage(format!("NewIcons: {reason}"))
}

fn take<'a>(data: &mut &'a [u8], size: usize) -> Result<&'a [u8], CodecError> {
    let (block, rest) = data.split_at_checked(size).ok_or_else(|| invalid("truncated block"))?;
    *data = rest;
    Ok(block)
}

fn length(data: &mut &[u8]) -> Result<usize, CodecError> {
    let b = take(data, 4)?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

fn string<'a>(data: &mut &'a [u8]) -> Result<&'a [u8], CodecError> {
    let len = length(data)?;
    take(data, len)?.strip_suffix(&[0]).ok_or_else(|| invalid("unterminated tool string"))
}

// Navigate the DiskObject envelope only. Serialized pointer values are flags, not offsets.
fn tool_types<'a>(data: &mut &'a [u8]) -> Result<(&'a [u8], usize), CodecError> {
    if !data.starts_with(&[0xe3, 0x10, 0, 1]) {
        return Err(CodecError::UnknownFormat);
    }
    let header = take(data, 78)?;
    let present = |offset: usize| header[offset..offset + 4] != [0; 4];
    if !(1..=8).contains(&header[48]) || !present(22) || header[17] & 4 == 0 {
        return Err(invalid("invalid icon header"));
    }
    if present(66) {
        take(data, 56)?;
    }
    for pointer in [22, 26] {
        if present(pointer) {
            let image = take(data, 20)?;
            let word = |i: usize| i16::from_be_bytes([image[i], image[i + 1]]);
            let (w, h, planes) = (word(4), word(6), word(8));
            if w <= 0 || h <= 0 || !(1..=8).contains(&planes) || image[16..] != [0; 4] {
                return Err(invalid("unsupported fallback layout"));
            }
            // Positive signed 16-bit dimensions and at most eight planes fit also on wasm32.
            take(data, (w as usize).div_ceil(16) * 2 * h as usize * planes as usize)?;
        }
    }
    if present(50) {
        string(data)?;
    }
    if !present(54) {
        return Err(invalid("no enhanced image"));
    }
    let size = length(data)?;
    if size < 4 || !size.is_multiple_of(4) || size / 4 - 1 > data.len() / 5 {
        return Err(invalid("invalid tool type count"));
    }
    Ok((header, size / 4 - 1))
}

// Each line starts a fresh bit stream. Consume complete values and discard the
// residual fragment. It can be nonzero. Encoders can round the last group up to
// seven values with extra zeroes, including after the palette.
fn unpack(line: &[u8], bits: u8, output: &mut Vec<u8>, target: usize) -> Result<(), CodecError> {
    let start = output.len();
    let mut extra = 0;
    let mut buffer = 0u16;
    let mut available = 0u8;
    for &byte in line {
        let (value, repeat) = match byte {
            0x20..=0x6f => (byte - 0x20, 1),
            0xa1..=0xd0 => (byte - 0x51, 1),
            0xd1..=0xff => (0, byte - 0xd0),
            _ => return Err(invalid("invalid seven-bit code")),
        };
        for _ in 0..repeat {
            buffer = (buffer << 7) | u16::from(value);
            available += 7;
            while available >= bits {
                available -= bits;
                let sample = ((buffer >> available) & ((1 << bits) - 1)) as u8;
                if output.len() < target {
                    output.push(sample);
                } else {
                    extra += 1;
                    if sample != 0 || extra > 6 {
                        return Err(invalid("excess image or palette data"));
                    }
                }
            }
        }
    }
    if output.len() == start {
        return Err(invalid("empty or excess image line"));
    }
    Ok(())
}

struct State {
    image: Bitmap,
    colors: usize,
    pixels: usize,
}

impl State {
    fn start(line: &[u8], budget: &mut Limits) -> Result<Self, CodecError> {
        let (head, codes) = line.split_at_checked(5).ok_or_else(|| invalid("short state header"))?;
        if !matches!(head[0], b'B' | b'C') || !head[1..3].iter().all(|v| (34..=126).contains(v)) || !head[3..].iter().all(|v| (33..=96).contains(v)) {
            return Err(invalid("invalid state header"));
        }
        let (width, height) = (u32::from(head[1] - 33), u32::from(head[2] - 33));
        let colors = usize::from(head[3] - 33) * 64 + usize::from(head[4] - 33);
        if !(2..=256).contains(&colors) {
            return Err(invalid("expected 2 to 256 colors"));
        }
        budget.check_size(width, height)?;
        let pixels = (width * height) as usize;
        let retained = pixels + colors * 3;
        budget.max_alloc =
            budget.max_alloc.checked_sub(retained as u64).ok_or_else(|| CodecError::LimitExceeded("NewIcons images and palettes".into()))?;
        budget.max_pixels -= pixels as u64;
        let mut palette_rgb = Vec::with_capacity(colors * 3);
        unpack(codes, 8, &mut palette_rgb, colors * 3)?;
        let image = Bitmap { width, height, transparent_zero: head[0] == b'B', palette_rgb, indices: Vec::with_capacity(pixels) };
        Ok(Self { image, colors, pixels })
    }

    fn append(&mut self, codes: &[u8]) -> Result<(), CodecError> {
        if self.image.palette_rgb.len() < self.colors * 3 {
            return unpack(codes, 8, &mut self.image.palette_rgb, self.colors * 3);
        }
        let bits = (self.colors - 1).ilog2() as u8 + 1;
        unpack(codes, bits, &mut self.image.indices, self.pixels)
    }

    fn finish(self) -> Result<Bitmap, CodecError> {
        if self.image.indices.len() != self.pixels || self.image.palette_rgb.len() != self.colors * 3 {
            return Err(invalid("incomplete enhanced image"));
        }
        if self.image.indices.iter().any(|&v| usize::from(v) >= self.colors) {
            return Err(invalid("pixel outside palette"));
        }
        Ok(self.image)
    }
}

/// Read normal IM1 and optional selected IM2 from length-delimited tool types.
/// Pixel and retained byte limits apply to both states together, including both
/// palettes in the byte limit. A later color icon or unknown trailer is refused.
pub fn decode(mut data: &[u8], mut limits: Limits) -> Result<Icon, CodecError> {
    let (header, count) = tool_types(&mut data)?;
    let mut normal: Option<State> = None;
    let mut selected: Option<State> = None;
    for _ in 0..count {
        let line = string(&mut data)?;
        let slot = match line.get(..4) {
            Some(b"IM1=") if selected.is_none() => &mut normal,
            Some(b"IM2=") if normal.is_some() => &mut selected,
            Some(b"IM1=" | b"IM2=") => return Err(invalid("out-of-order states")),
            _ => continue,
        };
        // Some historical writers use 128 bytes before the NUL rather than 127.
        if line.len() > 128 {
            return Err(invalid("oversized tool type image line"));
        }
        if let Some(state) = slot {
            state.append(&line[4..])?;
        } else {
            *slot = Some(State::start(&line[4..], &mut limits)?);
        }
    }
    if header[70..74] != [0; 4] {
        string(&mut data)?;
    }
    if header[66..70] != [0; 4] && header[47] == 1 {
        take(&mut data, 6)?;
    }
    if !data.is_empty() {
        return Err(invalid("unsupported extended data"));
    }
    let normal = normal.ok_or_else(|| invalid("no enhanced image"))?.finish()?;
    Ok(Icon { normal, selected: selected.map(State::finish).transpose()? })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Original one-plane, one-pixel fallback. It has no classic alternate.
    fn icon(lines: &[&[u8]]) -> Vec<u8> {
        let mut bytes = vec![0; 78];
        bytes[..4].copy_from_slice(&[0xe3, 0x10, 0, 1]);
        bytes[13] = 1;
        bytes[15] = 2;
        bytes[17] = 5;
        bytes[22] = 1;
        bytes[48] = 3;
        bytes[54] = 1;
        bytes.extend([0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0x80, 0]);
        bytes.extend(((lines.len() as u32 + 1) * 4).to_be_bytes());
        for line in lines {
            bytes.extend((line.len() as u32 + 1).to_be_bytes());
            bytes.extend_from_slice(line);
            bytes.push(0);
        }
        bytes
    }

    // Red/green, and an independent blue/orange/black palette. Packed MSB first.
    const FIRST: &[u8] = b"IM1=B$\x22!#\xd0\x60  '\xcd ";
    const SECOND: &[u8] = b"IM2=C$\x22!$  ?\xcf+\xce^    ";

    #[test]
    fn separates_states_and_resets_the_bit_stream_at_each_line() -> Result<(), CodecError> {
        // The first 2-bit line has a nonzero unused bit. Starting the next
        // line with it would change the second row.
        let mut tall = SECOND.to_vec();
        tall[6] = 35;
        let data = icon(&[b"A=B", FIRST, b"IM1=\xa1", &tall, b"IM2=-", b"IM2=,"]);
        let decoded = decode(&data, Limits::new(3, 2, 9, 24))?;
        assert_eq!(decoded.normal.palette_rgb, [255, 0, 0, 0, 255, 0]);
        assert_eq!(decoded.normal.indices, [1, 0, 1]);
        assert!(decoded.normal.transparent_zero);
        let alt = decoded.selected.ok_or_else(|| invalid("missing alternate"))?;
        assert_eq!(alt.palette_rgb, [0, 0, 255, 225, 127, 95, 0, 0, 0]);
        assert_eq!(alt.indices, [0, 1, 2, 0, 1, 2]);
        assert!(!alt.transparent_zero);
        Ok(())
    }

    #[test]
    fn accepts_long_historical_lines_and_bounded_zero_runs() -> Result<(), CodecError> {
        let mut header = FIRST.to_vec();
        header[5] = 33 + 31;
        header[6] = 33 + 28;
        let mut line = vec![0x20; 128];
        line[..4].copy_from_slice(b"IM1=");
        line[127] = 0x21;
        let decoded = decode(&icon(&[&header, &line]), Limits::default())?;
        assert_eq!(decoded.normal.indices.len(), 868);
        assert_eq!(decoded.normal.indices[867], 1);
        assert!(decoded.selected.is_none());
        let packed = decode(&icon(&[&header, b"IM1=\xff\xff\xee"]), Limits::default())?;
        assert!(packed.normal.indices.iter().all(|&v| v == 0));
        line.push(32);
        assert!(decode(&icon(&[&header, &line]), Limits::default()).is_err());
        Ok(())
    }

    #[test]
    fn rejects_incomplete_or_corrupt_states_instead_of_returning_the_fallback() {
        let data = icon(&[FIRST, b"IM1=\xa1", SECOND, b"IM2=,"]);
        for end in 0..data.len() {
            assert!(decode(&data[..end], Limits::default()).is_err(), "prefix {end}");
        }
        for bad in [
            icon(&[b"OTHER=IM1=abc"]),
            icon(&[SECOND, b"IM2=,"]),
            icon(&[FIRST, b"IM1=\x70"]),
            icon(&[FIRST, b"IM1=\xff"]),
            icon(&[FIRST, b"IM1=\xa1", SECOND, b"IM2=\xb1"]),
            icon(&[FIRST, b"IM1=\xa1", SECOND]),
            icon(&[FIRST, b"IM1=\xa1", b"IM1= "]),
            [data.as_slice(), b"FORM\0\0\0\x04ICON"].concat(),
        ] {
            assert!(decode(&bad, Limits::default()).is_err());
        }
    }

    #[test]
    fn charges_both_palettes_and_both_pixel_buffers() {
        let data = icon(&[FIRST, b"IM1=\xa1", SECOND, b"IM2=,"]);
        for limits in [Limits::new(3, 1, 6, 20), Limits::new(3, 1, 5, 21), Limits::new(2, 1, 6, 21)] {
            assert!(matches!(decode(&data, limits), Err(CodecError::LimitExceeded(_))));
        }
    }
}
