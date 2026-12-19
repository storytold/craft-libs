//! Indexed Amiga ColorIcons (GlowIcons, OS 3.5). See the public
//! [OS 3.5 extension](https://en.wikibooks.org/wiki/Aros/Developer/Docs/Libraries/Icon#OS3.5_extension)
//! and [DiskObject block order](https://fileformats.org/image/icon/info/data/).
//! The trailing IFF is located structurally. Classic planes and tool strings
//! are skipped, never rendered or interpreted as the color artwork.

use crate::{CodecError, Limits};
mod writer;
pub use writer::encode_project;

/// One indexed picture before Workbench display effects or palette remapping.
#[derive(Debug)]
#[non_exhaustive]
pub struct Picture {
    /// Row-major unpacked indices.
    pub indices: Vec<u8>,
    /// RGB triplets, including the hidden color at any transparent index.
    pub palette_rgb: Vec<u8>,
    pub transparent_index: Option<u8>,
    pub depth: u8,
    /// The selected picture may refer to the normal palette. In that case
    /// `palette_rgb` holds a copy of the resolved palette.
    pub inherited_palette: bool,
}

/// One or two pictures sharing a FACE. No alternate is synthesized.
#[derive(Debug)]
#[non_exhaustive]
pub struct Icon {
    pub width: u32,
    pub height: u32,
    pub frameless: bool,
    /// Original packed horizontal and vertical aspect nibbles.
    pub aspect: u8,
    pub normal: Picture,
    pub selected: Option<Picture>,
}

fn invalid(reason: &str) -> CodecError {
    CodecError::InvalidImage(format!("ColorIcon: {reason}"))
}

fn take<'a>(src: &mut &'a [u8], size: usize) -> Result<&'a [u8], CodecError> {
    let (item, rest) = src.split_at_checked(size).ok_or_else(|| invalid("truncated record"))?;
    *src = rest;
    Ok(item)
}

fn record<'a>(src: &mut &'a [u8]) -> Result<&'a [u8], CodecError> {
    let len = take(src, 4)?;
    take(src, u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize)
}

fn skip_string(src: &mut &[u8]) -> Result<(), CodecError> {
    if record(src)?.last() != Some(&0) {
        return Err(invalid("unterminated Workbench string"));
    }
    Ok(())
}

// Pointers on disk are presence flags. Only advance by serialized fields.
// A FORM signature inside a tool type or fallback image must never match.
fn extension(mut src: &[u8]) -> Result<&[u8], CodecError> {
    if !src.starts_with(&[0xe3, 0x10, 0, 1]) {
        return Err(CodecError::UnknownFormat);
    }
    let d = take(&mut src, 78)?;
    let has = |i: usize| d[i..i + 4] != [0; 4];
    if !(1..=8).contains(&d[48]) || !has(22) || d[17] & 4 == 0 {
        return Err(invalid("unsupported DiskObject"));
    }
    if has(66) {
        take(&mut src, 56)?;
    }
    for offset in [22, 26] {
        if has(offset) {
            let bitmap = take(&mut src, 20)?;
            let word = |i: usize| i16::from_be_bytes([bitmap[i], bitmap[i + 1]]);
            let (width, height, depth) = (word(4), word(6), word(8));
            if width <= 0 || height <= 0 || !(0..=8).contains(&depth) {
                return Err(invalid("unsupported fallback bitmap"));
            }
            // NextImage is ignored on disk. A zero-plane fallback has no data.
            // Positive signed dimensions and at most eight planes fit on wasm32.
            let row = (width as usize).div_ceil(16) * 2;
            take(&mut src, row * height as usize * depth as usize)?;
        }
    }
    if has(50) {
        skip_string(&mut src)?;
    }
    if has(54) {
        let len = take(&mut src, 4)?;
        let size = u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize;
        if size < 4 || !size.is_multiple_of(4) || size / 4 - 1 > src.len() / 5 {
            return Err(invalid("bad tool type table"));
        }
        for _ in 1..size / 4 {
            skip_string(&mut src)?;
        }
    }
    if has(70) {
        skip_string(&mut src)?;
    }
    if has(66) && d[47] == 1 {
        take(&mut src, 6)?;
    }
    if !src.starts_with(b"FORM") {
        return Err(invalid("no color icon extension"));
    }
    let mut rest = &src[4..];
    let body = record(&mut rest)?;
    if !rest.is_empty() {
        return Err(invalid("trailing data after ICON form"));
    }
    body.strip_prefix(b"ICON").ok_or_else(|| invalid("expected ICON form"))
}

struct Bits<'a> {
    bytes: &'a [u8],
    held: u16,
    left: u8,
}

impl Bits<'_> {
    fn read(&mut self, n: u8) -> Result<u8, CodecError> {
        if self.left < n {
            let (&byte, rest) = self.bytes.split_first().ok_or_else(|| invalid("short compressed stream"))?;
            self.bytes = rest;
            self.held = (self.held << 8) | u16::from(byte);
            self.left += 8;
        }
        self.left -= n;
        Ok(((self.held >> self.left) & ((1 << n) - 1)) as u8)
    }
}

// Uncompressed indices are whole bytes. In compressed data even the
// eight-bit packet controls can straddle bytes. Each stream starts afresh.
fn expand(data: &[u8], mode: u8, depth: u8, count: usize) -> Result<Vec<u8>, CodecError> {
    if mode == 0 {
        if data.len() != count {
            return Err(invalid("wrong raw stream size"));
        }
        return Ok(data.to_vec());
    }
    if mode != 1 {
        return Err(invalid("unsupported compression"));
    }
    let mut bits = Bits { bytes: data, held: 0, left: 0 };
    let mut out = Vec::with_capacity(count);
    while out.len() < count || !bits.bytes.is_empty() {
        let code = bits.read(8)?;
        let run = match code {
            0..=127 => usize::from(code) + 1,
            128 => continue,
            _ => 257 - usize::from(code),
        };
        if run > count - out.len() {
            return Err(invalid("packet exceeds image or palette"));
        }
        if code < 128 {
            for _ in 0..run {
                out.push(bits.read(depth)?);
            }
        } else {
            let value = bits.read(depth)?;
            out.resize(out.len() + run, value);
        }
    }
    Ok(out)
}

fn picture(mut data: &[u8], pixels: usize, previous: Option<&Picture>, budget: &mut u64) -> Result<Picture, CodecError> {
    let head = take(&mut data, 10)?;
    let colors = usize::from(head[1]) + 1;
    let depth = head[5];
    let own = head[2] & 2 != 0;
    let transparent_index = (head[2] & 1 != 0).then_some(head[0]);
    if head[2] & !3 != 0 || !(1..=8).contains(&depth) {
        return Err(invalid("unsupported image flags or depth"));
    }
    let stream = take(&mut data, usize::from(u16::from_be_bytes([head[6], head[7]])) + 1)?;
    let inherited = if own { None } else { Some(previous.ok_or_else(|| invalid("first picture needs a palette"))?) };
    // FACE's palette storage hint is advisory. Actual lengths are local to
    // IMAG. A palette-less image has no second stream, regardless of its hint.
    let bytes = inherited.map_or(colors * 3, |p| p.palette_rgb.len());
    *budget = budget.checked_sub((pixels + bytes) as u64).ok_or_else(|| CodecError::LimitExceeded("ColorIcon images and palettes".into()))?;
    let palette_rgb = if let Some(first) = inherited {
        first.palette_rgb.clone()
    } else {
        let palette = take(&mut data, usize::from(u16::from_be_bytes([head[8], head[9]])) + 1)?;
        expand(palette, head[4], 8, bytes)?
    };
    if !data.is_empty() {
        return Err(invalid("extra IMAG data"));
    }
    let indices = expand(stream, head[3], depth, pixels)?;
    let entries = palette_rgb.len() / 3;
    if indices.iter().any(|&v| usize::from(v) >= entries || usize::from(v) >= (1usize << depth))
        || transparent_index.is_some_and(|i| usize::from(i) >= entries)
    {
        return Err(invalid("color index out of range"));
    }
    Ok(Picture { indices, palette_rgb, transparent_index, depth, inherited_palette: !own })
}

/// Read an indexed FORM ICON from a v1 Workbench .info file. Limits apply
/// to both pictures together, including any copied palette in the byte limit.
/// Reject ARGB rather than silently returning a lower-fidelity representation.
pub fn decode(data: &[u8], limits: Limits) -> Result<Icon, CodecError> {
    let mut chunks = extension(data)?;
    let (mut face, mut first, mut second) = (None, None, None);
    while !chunks.is_empty() {
        let tag = take(&mut chunks, 4)?;
        let payload = record(&mut chunks)?;
        if payload.len() % 2 != 0 {
            take(&mut chunks, 1)?;
        }
        match tag {
            b"FACE" if face.is_none() && payload.len() == 6 => face = Some(payload),
            b"FACE" => return Err(invalid("duplicate or malformed FACE")),
            b"IMAG" if first.is_none() => first = Some(payload),
            b"IMAG" if second.is_none() => second = Some(payload),
            b"IMAG" => return Err(invalid("too many images")),
            b"ARGB" => return Err(invalid("ARGB icons are unsupported")),
            _ => {}
        }
    }
    let face = face.ok_or_else(|| invalid("missing FACE"))?;
    let (width, height) = (u32::from(face[0]) + 1, u32::from(face[1]) + 1);
    limits.check_size(width, height)?;
    let pixels = (width * height) as usize;
    if second.is_some() && 2 * pixels as u64 > limits.max_pixels {
        return Err(CodecError::LimitExceeded("ColorIcon picture pair".into()));
    }
    let mut budget = limits.max_alloc;
    let normal = picture(first.ok_or_else(|| invalid("missing IMAG"))?, pixels, None, &mut budget)?;
    let selected = second.map(|bytes| picture(bytes, pixels, Some(&normal), &mut budget)).transpose()?;
    Ok(Icon { width, height, frameless: face[2] & 1 != 0, aspect: face[3], normal, selected })
}

#[cfg(test)]
mod tests;
