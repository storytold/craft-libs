//! Read Atari Enhanced Simplex (.esm) pictures from TmS Cranach Paint and Studio.
//! The caller selects this reader explicitly. It preserves the original pixel
//! values and header, including the resolution and any unused palette entries.
//! See the [version 4 layout](https://atari-wiki.co.uk/index.php?title=TmS_Cranach_file_format&oldid=16971).

use crate::{CodecError, Limits};

const HEADER: usize = 812;

/// One complete picture in storage resolution, with rows in file order.
#[derive(Debug)]
#[non_exhaustive]
pub struct Picture<'a> {
    pub width: u32,
    pub height: u32,
    /// Original header, including the horizontal and vertical resolution
    /// in dots per inch at offsets 24 and 26 (big-endian words).
    pub header: &'a [u8],
    pub pixels: Pixels<'a>,
}

/// Samples in row order without padding.
#[derive(Debug)]
#[non_exhaustive]
pub enum Pixels<'a> {
    /// One byte per pixel. Zero is white and one is black.
    Monochrome(Vec<u8>),
    /// One byte per pixel indexing three separate 256-byte color tables.
    Indexed { indices: &'a [u8], red: &'a [u8], green: &'a [u8], blue: &'a [u8] },
    /// Interleaved red, green and blue bytes.
    Rgb(&'a [u8]),
}

fn invalid(reason: &str) -> CodecError {
    CodecError::InvalidImage(format!("Enhanced Simplex: {reason}"))
}

/// Read an unmasked version 4 picture with an 812-byte header.
///
/// # Errors
///
/// Rejects incomplete line ranges, unsupported component layouts, missing or
/// extra raster bytes, and images that exceed the caller's decoded size limits.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Picture<'_>, CodecError> {
    let (header, data) = bytes.split_at_checked(HEADER).ok_or_else(|| invalid("truncated header"))?;
    let word = |offset: usize| u16::from_be_bytes([header[offset], header[offset + 1]]);
    if !header.starts_with(b"TMS\0") || usize::from(word(4)) != HEADER || word(22) != 4 {
        return Err(invalid("unsupported signature, header size or version"));
    }
    let (width, height) = (word(6), word(8));
    if width == 0 || height == 0 || word(20) != 0 || word(34) != 0 {
        return Err(invalid("empty picture, extra channel or mask"));
    }
    // Both zero-based and one-based inclusive line ranges occur on disk.
    let lines = (word(30), word(32));
    if word(28) != height || (lines != (0, height - 1) && lines != (1, height)) {
        return Err(invalid("expected a complete range of scanlines"));
    }
    let depths = (word(14), word(16), word(18));
    if !matches!(depths, (0, 0, 0) | (8, 8, 8)) {
        return Err(invalid("unsupported component depths"));
    }
    let (depth, components) = (word(10), word(12));
    // Some indexed files declare two components with no depths, others
    // describe all three palette components. Each stores one index per pixel.
    let (width, height) = (u32::from(width), u32::from(height));
    let stride = match (depth, components) {
        (1, 1) => width.div_ceil(8),
        (8, 1) | (8, 3) => width,
        (8, 2) if depths == (0, 0, 0) => width,
        (24, 3) => width * 3,
        _ => return Err(invalid("unsupported pixel layout")),
    };
    if u64::from(stride) * u64::from(height) != data.len() as u64 {
        return Err(invalid("incorrect raster length"));
    }
    limits.check_bytes(width, height, if depth == 24 { 3 } else { 1 })?;
    let pixels = match depth {
        1 => {
            let mut samples = Vec::new();
            samples
                .try_reserve_exact(width as usize * height as usize)
                .map_err(|_| CodecError::LimitExceeded("Enhanced Simplex monochrome pixels".into()))?;
            for row in data.chunks_exact(stride as usize) {
                samples.extend((0..width as usize).map(|x| (row[x / 8] >> (7 - x % 8)) & 1));
            }
            Pixels::Monochrome(samples)
        }
        8 => Pixels::Indexed { indices: data, red: &header[36..292], green: &header[292..548], blue: &header[548..804] },
        _ => Pixels::Rgb(data),
    };
    Ok(Picture { width, height, header, pixels })
}
