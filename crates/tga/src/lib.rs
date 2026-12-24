#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! Truevision Targa (`.tga`), read and written from the Truevision TGA File Format Specification 2.0.
//!
//! Reading ([`decode`]): image types 1, 2 and 3 (colour-mapped, true-colour, grayscale) and their
//! run-length encoded forms 9, 10 and 11; 15- and 16-bit (5-5-5, the top bit as alpha when the
//! descriptor says one attribute bit), 24-bit BGR and 32-bit BGRA true-colour, 8-bit grayscale and
//! 16-bit grayscale with alpha, colour maps of 15-, 16-, 24- or 32-bit entries indexed by 8 or 16
//! bits; any origin corner. Run-length packets may cross scan lines (older writers do it). The
//! result is straight-alpha RGBA8, top row first, with [`Picture::layout`] naming what the file
//! stored. Premultiplied alpha declared by a TGA 2.0 extension is converted to straight alpha.
//!
//! Writing ([`encode`]): 8-bit grayscale, grayscale with alpha, RGB or RGBA, run-length encoded
//! (types 10 and 11), rows stored bottom-up (the bottom-left origin every reader assumes, also
//! those that ignore the origin bits), alpha bits in the descriptor and the TGA 2.0 footer. A
//! packet never crosses a scan line: TGA 2.0 forbids it, and readers that decode a row at a time
//! misread files that do. The top-left writer also supports a footerless, uncompressed compatibility stream.
//!
//! Input is treated as hostile: the picture size is capped by [`Limits`], and a run-length file
//! must be long enough to hold the pixels its header declares before anything is allocated.

/// Uncompressed RGBA8-to-Targa encoding.
pub mod rgba8_raw;

#[cfg(test)]
mod metadata_tests;
#[cfg(test)]
mod tests;

/// Length of the fixed header.
const HEADER: usize = 18;
/// TGA 2.0 files end with this signature (after two 32-bit area offsets).
const SIGNATURE: &[u8] = b"TRUEVISION-XFILE.\0";
/// The TGA 2.0 footer written: no extension or developer area, then the signature.
const FOOTER: &[u8; 26] = b"\0\0\0\0\0\0\0\0TRUEVISION-XFILE.\0";
/// Most pixels one packet holds (a 7-bit count, plus one).
const MAX_PACKET: usize = 128;

/// Why a file could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The header or the pixel data is damaged or cut short.
    #[error("Targa: {0}")]
    Malformed(&'static str),
    /// A Targa image type this reader does not cover.
    #[error("unsupported Targa: image type {0}")]
    Unsupported(u8),
    /// The file declares more than [`Limits`] allow.
    #[error("Targa exceeds a limit: {0}")]
    LimitExceeded(&'static str),
    /// The picture handed to the writer cannot be stored.
    #[error("Targa: cannot write: {0}")]
    Encode(String),
}

/// Result of this crate's functions.
pub type Result<T> = std::result::Result<T, Error>;

/// Caps on what a header may ask the reader to allocate, checked before anything is allocated.
/// `#[non_exhaustive]`: start from [`Limits::default`] and set the fields you change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// Most pixels (width × height) a picture may have. Default 2^28 (16384 × 16384).
    pub max_pixels: u64,
    /// Maximum combined palette, stored-pixel and RGBA allocation bytes. Default 256 MiB.
    pub max_decoded_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_pixels: 1 << 28, max_decoded_bytes: 256 << 20 }
    }
}

/// What a picture's pixels are: what a file stored, or what the writer is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// One byte a pixel.
    Gray,
    /// Two bytes a pixel: gray, alpha.
    GrayAlpha,
    /// Three bytes a pixel.
    Rgb,
    /// Four bytes a pixel, straight alpha.
    Rgba,
}

impl Layout {
    /// Bytes of one pixel.
    pub fn channels(self) -> usize {
        match self {
            Layout::Gray => 1,
            Layout::GrayAlpha => 2,
            Layout::Rgb => 3,
            Layout::Rgba => 4,
        }
    }
}

/// A decoded picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Straight-alpha RGBA8, top row first, whatever the file stored.
    pub rgba: Vec<u8>,
    /// What the file stored (a colour-mapped file reports its map entries' layout).
    pub layout: Layout,
    /// Whether any pixel is not fully opaque.
    pub has_alpha: bool,
}

/// Whether `bytes` looks like a Targa file: a plausible header and either a TGA 2.0 footer or,
/// for the original format (which has no signature), a Targa file extension on `name`.
pub fn sniff(name: &str, bytes: &[u8]) -> bool {
    let header_ok = || {
        let Some(h) = bytes.first_chunk::<HEADER>() else { return false };
        let (map_type, kind, depth) = (h[1], h[2], h[16]);
        let (w, ht) = (u16::from_le_bytes([h[12], h[13]]), u16::from_le_bytes([h[14], h[15]]));
        map_type <= 1 && matches!(kind, 1 | 2 | 3 | 9 | 10 | 11) && w > 0 && ht > 0 && matches!(depth, 8 | 15 | 16 | 24 | 32)
    };
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let named = matches!(ext.as_deref(), Some("tga" | "targa" | "icb" | "vda" | "vst"));
    header_ok() && (named || bytes.ends_with(SIGNATURE))
}

/// Pixel layout of the stored values (after the colour-map lookup, for mapped images).
#[derive(Clone, Copy)]
enum Stored {
    /// 15/16-bit `ARRRRRGG GGGBBBBB`, little-endian; `alpha`: the top bit is an alpha bit.
    Rgb555 {
        alpha: bool,
    },
    Bgr24,
    Bgra32,
    Gray8,
    GrayAlpha16,
}

impl Stored {
    fn true_colour(depth: u8, attr_bits: u8) -> Option<Self> {
        Some(match depth {
            15 => Stored::Rgb555 { alpha: false },
            16 => Stored::Rgb555 { alpha: attr_bits == 1 },
            24 => Stored::Bgr24,
            32 => Stored::Bgra32,
            _ => return None,
        })
    }

    fn bytes(self) -> usize {
        match self {
            Stored::Rgb555 { .. } | Stored::GrayAlpha16 => 2,
            Stored::Bgr24 => 3,
            Stored::Bgra32 => 4,
            Stored::Gray8 => 1,
        }
    }

    fn layout(self) -> Layout {
        match self {
            Stored::Rgb555 { alpha: false } | Stored::Bgr24 => Layout::Rgb,
            Stored::Rgb555 { alpha: true } | Stored::Bgra32 => Layout::Rgba,
            Stored::Gray8 => Layout::Gray,
            Stored::GrayAlpha16 => Layout::GrayAlpha,
        }
    }

    /// RGBA of one stored value (`p` holds exactly [`bytes`](Self::bytes) bytes).
    fn rgba(self, p: &[u8]) -> [u8; 4] {
        let b = |i: usize| p.get(i).copied().unwrap_or(0);
        match self {
            Stored::Rgb555 { alpha } => {
                let v = u16::from_le_bytes([b(0), b(1)]);
                // Scale each 5-bit channel across 0..=255, as other readers (Pillow) do. Repeating
                // the top bits instead reads one higher for 15 of the 32 values.
                let eight = |s: u16| (((v >> s) & 31) * 255 / 31) as u8;
                let a = if !alpha || v & 0x8000 != 0 { 255 } else { 0 };
                [eight(10), eight(5), eight(0), a]
            }
            Stored::Bgr24 => [b(2), b(1), b(0), 255],
            Stored::Bgra32 => [b(2), b(1), b(0), b(3)],
            Stored::Gray8 => [b(0), b(0), b(0), 255],
            Stored::GrayAlpha16 => [b(0), b(0), b(0), b(1)],
        }
    }
}

fn metadata_offset(body: &[u8], offset: usize, first_pixel: usize) -> Option<usize> {
    // Optional metadata cannot replace the header, image ID, or colour map.
    (offset >= first_pixel && offset < body.len()).then_some(offset)
}

/// The declared directory end and the half-open ranges of its nonempty developer payloads.
/// Retain declared extents even when malformed metadata extends beyond the file.
fn developer_metadata_ranges(body: &[u8], directory: usize) -> (usize, Vec<(usize, usize)>) {
    let Some(count) =
        body.get(directory..directory.saturating_add(2)).and_then(|v| v.first_chunk::<2>()).map(|v| usize::from(u16::from_le_bytes(*v)))
    else {
        return (directory, Vec::new());
    };
    let directory_end = directory.saturating_add(2 + count * 10);
    let Some(fields) = body.get(directory.saturating_add(2)..) else {
        return (directory_end, Vec::new());
    };
    let payloads = fields
        .chunks(10)
        .take(count)
        .filter_map(|field| {
            let start = field.get(2..6).and_then(|v| v.first_chunk::<4>()).map(|v| u32::from_le_bytes(*v) as usize)?;
            let length = field.get(6..10).and_then(|v| v.first_chunk::<4>()).map(|v| u32::from_le_bytes(*v))?;
            (length != 0).then_some((start, start.saturating_add(length as usize)))
        })
        .collect();
    (directory_end, payloads)
}

// End of the pixel data and whether the extension declares premultiplied alpha.
fn image_data_info(bytes: &[u8], first_pixel: usize) -> Result<(usize, bool)> {
    if !bytes.ends_with(SIGNATURE) {
        return Ok((bytes.len(), false));
    }
    // A TGA 2.0 footer cannot begin inside the mandatory header. A legacy image
    // may end with the same signature as pixel bytes.
    let Some(footer) = bytes.len().checked_sub(SIGNATURE.len() + 8).filter(|&at| at >= HEADER) else {
        return Ok((bytes.len(), false));
    };
    let offsets = bytes.get(footer..footer + 8).and_then(|b| b.first_chunk::<8>()).ok_or(Error::Malformed("truncated footer"))?;
    let extension = offsets.first_chunk::<4>().map(|v| u32::from_le_bytes(*v) as usize).ok_or(Error::Malformed("truncated footer"))?;
    let directory =
        offsets.get(4..).and_then(|v| v.first_chunk::<4>()).map(|v| u32::from_le_bytes(*v) as usize).ok_or(Error::Malformed("truncated footer"))?;
    let body = bytes.get(..footer).ok_or(Error::Malformed("truncated footer"))?;
    let mut end = footer;
    let mut premultiplied = false;

    if let Some(offset) = metadata_offset(body, extension, first_pixel) {
        // An in-body reference is a conservative image boundary, even if it overlaps
        // required pixels. Those bytes cannot be distinguished from a truncated image
        // whose missing pixels are supplied by metadata.
        end = end.min(offset);
        // TGA 2.0 extension fields at byte offsets 482, 486 and 490 point to the colour
        // correction, postage-stamp and scan-line tables. The record's first two bytes give
        // its size (495 in TGA 2.0); a shorter record has no such fields, and a record never
        // reaches into a developer directory that follows it, so those bytes are not read as
        // table offsets. Tables may precede the record.
        let declared =
            body.get(offset..offset.saturating_add(2)).and_then(|v| v.first_chunk::<2>()).map_or(0, |v| usize::from(u16::from_le_bytes(*v)));
        let mut record_end = offset.saturating_add(declared.min(495));
        // The developer directory and its payloads may precede or follow the extension.
        // Compare half-open ranges so adjacent metadata remains valid, while a range
        // starting before the extension cannot lend it an ambiguous alpha declaration.
        // A directory offset of zero means there is none: the header is not read as one.
        let (directory_end, payloads) = metadata_offset(body, directory, first_pixel).map(|d| developer_metadata_ranges(body, d)).unwrap_or_default();
        let extension_shared = directory == offset
            || (directory < record_end && offset < directory_end)
            || payloads.iter().any(|&(start, end)| start < record_end && offset < end);
        for next in std::iter::once(directory).chain(payloads.into_iter().map(|(start, _)| start)) {
            if next > offset {
                record_end = record_end.min(next);
            }
        }
        if let Some(area) = body.get(offset..record_end.min(body.len())) {
            // TGA 2.0 extension field 24 (byte 494): type 4 is premultiplied
            // alpha. Read only within the bounded extension, never from
            // a following developer payload, directory or footer.
            premultiplied = area.get(494) == Some(&4) && !extension_shared;
            for field in [482, 486, 490] {
                if let Some(value) = area.get(field..field + 4).and_then(|v| v.first_chunk::<4>())
                    && let Some(table) = metadata_offset(body, u32::from_le_bytes(*value) as usize, first_pixel)
                {
                    end = end.min(table);
                    // TGA 2.0 fields 25–27: scan-line offsets,
                    // uncompressed postage stamp and colour correction.
                    // The stamp uses the stored sample width, including
                    // colour-map indices, rather than decoded RGBA.
                    let length = match field {
                        482 => 256 * 4 * 2,
                        486 => {
                            let sample_bytes = usize::from(body[16]).div_ceil(8);
                            body.get(table..table.saturating_add(2))
                                .and_then(|v| v.first_chunk::<2>())
                                .map_or(2, |&[w, h]| 2 + usize::from(w) * usize::from(h) * sample_bytes)
                        }
                        _ => usize::from(u16::from_le_bytes([body[14], body[15]])) * 4,
                    };
                    if table < offset + area.len() && offset < table.saturating_add(length) {
                        premultiplied = false;
                    }
                }
            }
        }
    }

    if let Some(offset) = metadata_offset(body, directory, first_pixel) {
        end = end.min(offset);
        if let Some(count) =
            body.get(offset..offset.saturating_add(2)).and_then(|v| v.first_chunk::<2>()).map(|v| usize::from(u16::from_le_bytes(*v)))
            && let Some(fields) = body.get(offset.saturating_add(2)..)
        {
            // A corrupt count or final entry does not hide earlier payload offsets. Each
            // entry has a 2-byte tag followed by a 4-byte offset and 4-byte length.
            for field in fields.chunks(10).take(count) {
                if let Some(value) = field.get(2..6).and_then(|v| v.first_chunk::<4>())
                    && let Some(length) = field.get(6..10).and_then(|v| v.first_chunk::<4>())
                    && u32::from_le_bytes(*length) != 0
                    && let Some(payload) = metadata_offset(body, u32::from_le_bytes(*value) as usize, first_pixel)
                {
                    end = end.min(payload);
                }
            }
        }
    }
    Ok((end, premultiplied))
}

/// Decodes a Targa file to straight-alpha RGBA8, top row first.
pub fn decode(bytes: &[u8], limits: &Limits) -> Result<Picture> {
    let err = Error::Malformed;
    let h = bytes.first_chunk::<HEADER>().ok_or(err("truncated header"))?;
    let (id_len, map_type, kind) = (usize::from(h[0]), h[1], h[2]);
    let map_first = usize::from(u16::from_le_bytes([h[3], h[4]]));
    let map_len = usize::from(u16::from_le_bytes([h[5], h[6]]));
    let map_depth = h[7];
    let (w, ht) = (usize::from(u16::from_le_bytes([h[12], h[13]])), usize::from(u16::from_le_bytes([h[14], h[15]])));
    let (depth, descriptor) = (h[16], h[17]);
    let attr_bits = descriptor & 0x0F;
    let (right_to_left, top_to_bottom) = (descriptor & 0x10 != 0, descriptor & 0x20 != 0);
    if w == 0 || ht == 0 {
        return Err(err("empty picture"));
    }
    // Both are 16-bit, so the product fits.
    let pixels = w * ht;
    if pixels as u64 > limits.max_pixels {
        return Err(Error::LimitExceeded("pixel count"));
    }
    let rle = kind >= 9;
    // The stored value layout and, for colour-mapped images, the palette.
    let mut palette: Vec<[u8; 4]> = Vec::new();
    let map_entry = if map_type == 1 {
        Some(Stored::true_colour(map_depth, if map_depth == 16 { attr_bits.min(1) } else { 0 }).ok_or(err("colour map entry size"))?)
    } else {
        None
    };
    let map_start = HEADER + id_len;
    let first_pixel = match map_entry {
        Some(layout) => map_start.checked_add(map_len * layout.bytes()).ok_or(err("colour map"))?,
        None => map_start,
    };
    let (end, premultiplied) = image_data_info(bytes, first_pixel)?;
    let bytes = bytes.get(..end).ok_or(err("truncated image data"))?;
    let at = first_pixel;
    let (stored_as, mapped) = match kind & 7 {
        1 => {
            if map_type != 1 || !matches!(depth, 8 | 16) {
                return Err(err("colour-mapped picture without an 8/16-bit index and a colour map"));
            }
            (if depth == 8 { Stored::Gray8 } else { Stored::GrayAlpha16 }, true)
        }
        2 => (Stored::true_colour(depth, attr_bits).ok_or(err("true-colour pixel depth"))?, false),
        3 => match depth {
            8 => (Stored::Gray8, false),
            16 => (Stored::GrayAlpha16, false),
            _ => return Err(err("grayscale pixel depth")),
        },
        _ => return Err(Error::Unsupported(kind)),
    };
    let data = bytes.get(at..).unwrap_or_default();
    let bpp = stored_as.bytes();
    let stored_bytes = pixels.checked_mul(bpp).ok_or(Error::LimitExceeded("image size"))?;
    let rgba_bytes = pixels.checked_mul(4).ok_or(Error::LimitExceeded("image size"))?;
    let palette_bytes = if map_entry.is_some() { map_len * 4 } else { 0 };
    let aggregate =
        stored_bytes.checked_add(rgba_bytes).and_then(|n| n.checked_add(palette_bytes)).ok_or(Error::LimitExceeded("decode allocation bytes"))?;
    if aggregate > limits.max_decoded_bytes {
        return Err(Error::LimitExceeded("decode allocation bytes"));
    }
    if let Some(layout) = map_entry {
        let map = bytes.get(map_start..first_pixel).ok_or(err("truncated colour map"))?;
        palette.try_reserve_exact(map_len).map_err(|_| Error::LimitExceeded("allocation failed"))?;
        palette.extend(map.chunks_exact(layout.bytes()).map(|entry| layout.rgba(entry)));
    }
    // The stored values, in file order.
    let stored: Vec<u8> = if rle {
        unpack_rle(data, pixels, bpp)?
    } else {
        let n = pixels.checked_mul(bpp).ok_or(Error::LimitExceeded("image size"))?;
        {
            let source = data.get(..n).ok_or(err("truncated pixel data"))?;
            let mut values = Vec::new();
            values.try_reserve_exact(n).map_err(|_| Error::LimitExceeded("allocation failed"))?;
            values.extend_from_slice(source);
            values
        }
    };
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(rgba_bytes).map_err(|_| Error::LimitExceeded("allocation failed"))?;
    rgba.resize(rgba_bytes, 0u8);
    for (i, v) in stored.chunks_exact(bpp).enumerate().take(pixels) {
        let (x, y) = (i % w, i / w);
        let x = if right_to_left { w - 1 - x } else { x };
        let y = if top_to_bottom { y } else { ht - 1 - y };
        let px = if mapped {
            let byte = |i: usize| v.get(i).copied().unwrap_or(0);
            let index = if bpp == 1 { usize::from(byte(0)) } else { usize::from(u16::from_le_bytes([byte(0), byte(1)])) };
            *index.checked_sub(map_first).and_then(|k| palette.get(k)).ok_or(err("colour index outside the colour map"))?
        } else {
            stored_as.rgba(v)
        };
        let o = (y * w + x) * 4;
        if let Some(d) = rgba.get_mut(o..o + 4) {
            d.copy_from_slice(&px);
        }
    }
    let layout = match (mapped, map_entry) {
        (true, Some(entry)) => entry.layout(),
        _ => stored_as.layout(),
    };

    let premultiplied = premultiplied && matches!(layout, Layout::Rgba | Layout::GrayAlpha);

    if premultiplied {
        // Picture promises straight alpha, including for palette and grayscale pixels.
        for pixel in rgba.as_chunks_mut::<4>().0 {
            let alpha = u32::from(pixel[3]);
            match alpha {
                0 => pixel[..3].fill(0),
                255 => {}
                _ => {
                    for channel in &mut pixel[..3] {
                        *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                    }
                }
            }
        }
    } else {
        // 32-bit files from writers that leave the attribute bits unset often store zero alpha
        // everywhere: such a picture is opaque, not invisible.
        let bgra32 = matches!(stored_as, Stored::Bgra32) && !mapped || matches!(map_entry, Some(Stored::Bgra32)) && mapped;
        let alpha_used = !bgra32 || attr_bits != 0 || rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
        if !alpha_used {
            rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
        }
    }

    let has_alpha = rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
    Ok(Picture { width: w as u32, height: ht as u32, rgba, layout, has_alpha })
}

/// Expands run-length packets into `pixels` stored values of `bpp` bytes each. Packets may span
/// scan lines (the TGA 2.0 spec discourages it; older writers do it), but a packet may not hold
/// more pixels than the picture has left: one that does is rejected rather than cut short.
fn unpack_rle(mut data: &[u8], pixels: usize, bpp: usize) -> Result<Vec<u8>> {
    let short = Error::Malformed("truncated run-length data");
    // A two-byte packet expands to at most 128 values: a header asking for more is lying.
    let bound = data.len().saturating_mul(64).saturating_add(128);
    if pixels > bound {
        return Err(short);
    }
    let total = pixels.checked_mul(bpp).ok_or(Error::LimitExceeded("image size"))?;
    let mut out = Vec::new();
    out.try_reserve_exact(total).map_err(|_| Error::LimitExceeded("allocation failed"))?;
    while out.len() < total {
        let (&head, rest) = data.split_first().ok_or(short.clone())?;
        let count = usize::from(head & 0x7F) + 1;
        if count > (total - out.len()) / bpp {
            return Err(Error::Malformed("run-length packet overruns the picture"));
        }
        let n = count * bpp;
        if head & 0x80 != 0 {
            let v = rest.get(..bpp).ok_or(short.clone())?;
            for _ in 0..count {
                out.extend_from_slice(v);
            }
            data = rest.get(bpp..).unwrap_or_default();
        } else {
            let v = rest.get(..n).ok_or(short.clone())?;
            out.extend_from_slice(v);
            data = rest.get(n..).unwrap_or_default();
        }
    }
    Ok(out)
}

/// Write packed 8-bit grayscale, RGB, or RGBA as a footerless, uncompressed top-left Targa.
///
/// Rows and pixels arrive in display order. RGB and RGBA are stored as BGR and BGRA;
/// alpha bytes are copied verbatim. Dimensions, sample length, and the one-row conversion
/// buffer are checked before any output is written. The caller owns flushing the sink.
pub fn write_top_left_raw(mut out: impl std::io::Write, width: u32, height: u32, layout: Layout, data: &[u8]) -> Result<()> {
    let (image_type, bits, alpha_bits) = match layout {
        Layout::Gray => (3, 8, 0),
        Layout::Rgb => (2, 24, 0),
        Layout::Rgba => (2, 32, 8),
        Layout::GrayAlpha => return Err(Error::Encode("footerless writer accepts grayscale, RGB or RGBA".into())),
    };
    let (Ok(w), Ok(h)) = (u16::try_from(width), u16::try_from(height)) else {
        return Err(Error::Encode(format!("dimensions exceed 65535x65535: {width}x{height}")));
    };
    let bpp = layout.channels();
    let row_len = usize::from(w) * bpp;
    if w == 0 || h == 0 || row_len.checked_mul(usize::from(h)) != Some(data.len()) {
        return Err(Error::Encode("invalid dimensions or buffer size mismatch".into()));
    }
    let mut row = Vec::new();
    if bpp >= 3 {
        row.try_reserve_exact(row_len).map_err(|_| Error::Encode("row allocation failed".into()))?;
    }
    let mut header = [0u8; HEADER];
    header[2] = image_type;
    header[12..14].copy_from_slice(&w.to_le_bytes());
    header[14..16].copy_from_slice(&h.to_le_bytes());
    header[16] = bits;
    header[17] = 0x20 | alpha_bits;
    let io_err = |err: std::io::Error| Error::Encode(err.to_string());
    out.write_all(&header).map_err(io_err)?;
    if bpp == 1 {
        return out.write_all(data).map_err(io_err);
    }
    for line in data.chunks_exact(row_len) {
        row.clear();
        row.extend_from_slice(line);
        for pixel in row.chunks_exact_mut(bpp) {
            pixel.swap(0, 2);
        }
        out.write_all(&row).map_err(io_err)?;
    }
    Ok(())
}

/// Encodes 8-bit pixels (`height` rows of `width × layout.channels()` bytes, top row first) as a
/// run-length encoded Targa.
pub fn encode(width: u32, height: u32, layout: Layout, data: &[u8]) -> Result<Vec<u8>> {
    let (bpp, image_type, alpha_bits) = match layout {
        Layout::Gray => (1usize, 11u8, 0u8),
        Layout::GrayAlpha => (2, 11, 8),
        Layout::Rgb => (3, 10, 0),
        Layout::Rgba => (4, 10, 8),
    };
    let (Ok(w16), Ok(h16)) = (u16::try_from(width), u16::try_from(height)) else {
        return Err(Error::Encode(format!("dimensions exceed 65535x65535: {width}x{height}")));
    };
    let row = usize::from(w16) * bpp;
    if data.len() != row * usize::from(h16) {
        return Err(Error::Encode("buffer size mismatch".into()));
    }
    let mut out = Vec::with_capacity(HEADER + data.len() + data.len() / MAX_PACKET + FOOTER.len());
    out.extend_from_slice(&[0, 0, image_type, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(&w16.to_le_bytes());
    out.extend_from_slice(&h16.to_le_bytes());
    // Bits per pixel; the descriptor holds the alpha bits, origin bits 0 (bottom-left).
    out.extend_from_slice(&[(bpp * 8) as u8, alpha_bits]);
    let mut px = vec![0u8; row];
    // `row` is 0 only for an empty picture, which has no rows to write.
    for line in data.chunks_exact(row.max(1)).rev() {
        px.copy_from_slice(line);
        // Targa stores colour as BGR.
        if bpp >= 3 {
            for p in px.chunks_exact_mut(bpp) {
                p.swap(0, 2);
            }
        }
        rle_row(&px, bpp, &mut out);
    }
    out.extend_from_slice(FOOTER);
    Ok(out)
}

/// One scan line as run-length packets that end with it: a run of two or more equal pixels is a
/// run packet, anything else goes out in raw packets.
fn rle_row(row: &[u8], bpp: usize, out: &mut Vec<u8>) {
    let px: Vec<&[u8]> = row.chunks_exact(bpp).collect();
    let n = px.len();
    let at = |i: usize| px.get(i).copied().unwrap_or_default();
    let mut i = 0;
    while i < n {
        let mut run = 1;
        while i + run < n && run < MAX_PACKET && at(i + run) == at(i) {
            run += 1;
        }
        if run >= 2 {
            out.push(0x80 | (run - 1) as u8);
            out.extend_from_slice(at(i));
            i += run;
            continue;
        }
        // Raw until two equal pixels start a run, the packet is full or the row ends. The first
        // pixel always goes in: it differs from the one after it, or it is the row's last.
        let start = i;
        while i < n && i - start < MAX_PACKET && !(i > start && i + 1 < n && at(i) == at(i + 1)) {
            i += 1;
        }
        out.push((i - start - 1) as u8);
        for p in px.get(start..i).unwrap_or_default() {
            out.extend_from_slice(p);
        }
    }
}
