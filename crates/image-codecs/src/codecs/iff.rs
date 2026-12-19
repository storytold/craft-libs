//! Amiga IFF/ILBM reader and writer (EA "Interchange File Format", "InterLeaved BitMap" and the
//! chunky "PBM " variant). Written from the published IFF/ILBM layout: a `FORM` chunk of four-byte
//! chunks (`BMHD` bitmap header, `CMAP` palette, `CAMG` Amiga viewport mode, `BODY` pixel data).
//!
//! Read: 1–8 bitplanes with a palette (or a gray ramp when there is none) with masking 0/1/2, and
//! 24-bitplane "deep" ILBMs (8 planes each of red, green and blue, least significant bit first,
//! no palette) with masking 0/1, both stored (0) and ByteRun1/PackBits (1) compressed. Anything
//! else is a clear `Unsupported`/`Malformed` error, never a panic.
//! Six-plane Extra Half-Brite (CAMG 0x80) uses the first 32 CMAP entries; indices 32–63
//! halve their 8-bit components, rounding down. Six-plane HAM (CAMG 0x800) selects
//! one of 16 CMAP colors or modifies one component of the previous pixel. Each row
//! starts with CMAP register 0; four-bit modifications scale to RGB8 by nibble replication.
//! CMAP keeps its stored RGB8 precision. Masks affect alpha, not the held color.
//! Eight-plane HAM uses 64 colors and six-bit modifications, preserving the modified
//! component's two low bits (Commodore AA specification, p. 4):
//! <https://shanson.com/spencer/Amiga-AA-Chipset.pdf>. ILBM files use high control
//! planes, unlike physical AGA's low control planes (LightWave ILBM CAMG note):
//! <https://documentation.help/LightWave/ilbm.html>.
//! See the ILBM specification (1986, CAMG updated 1988), Appendix F "How Amiga HALFBRITE
//! mode works" / "How Amiga HAM mode works": <https://wiki.amigaos.net/wiki/ILBM_IFF_Interleaved_Bitmap>.
//!
//! Write: a 24-bitplane ILBM, ByteRun1 compressed one plane row at a time, with a mask plane
//! (masking 1) when the image has alpha. The mask plane is one bit per pixel: alpha of 128 or
//! more is opaque.

use crate::error::CodecError;
use crate::fidelity::Plan;
use crate::format::{Format, looks_like_iff};
use crate::image::{ChannelLayout, Image, SampleType};
use crate::options::Limits;

const F: Format = Format::Iff;

/// One original ILBM `CRNG` record, including its reserved word and flags.
///
/// The EA ILBM specification (January 1986, CRNG update October 1988), CRNG
/// section defines these fields: <https://wiki.amigaos.net/wiki/ILBM_IFF_Interleaved_Bitmap#CRNG>.
/// Records are retained even when inactive, reversed, or outside the source palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IffColorRange {
    bytes: [u8; 8],
}

impl IffColorRange {
    /// The complete eight bytes as stored, in file order.
    pub fn raw_bytes(&self) -> [u8; 8] {
        self.bytes
    }

    /// The reserved first word, preserved without interpreting it.
    pub fn reserved(&self) -> u16 {
        u16::from_be_bytes([self.bytes[0], self.bytes[1]])
    }

    /// Signed rate, in units of 60/16384 steps per second.
    ///
    /// Negative and zero values are retained, not converted to positive speeds.
    /// The specification also records a historical inactive sentinel of 36,
    /// even when the active flag is set. This recovery API does not play cycles.
    pub fn rate(&self) -> i16 {
        i16::from_be_bytes([self.bytes[2], self.bytes[3]])
    }

    /// All flag bits, including reserved bits. Bit 0 is active and bit 1 reverse.
    /// An active bit alone does not establish playback: see [`Self::rate`].
    pub fn flags(&self) -> u16 {
        u16::from_be_bytes([self.bytes[4], self.bytes[5]])
    }

    /// First selected color register, inclusive.
    pub fn low(&self) -> u8 {
        self.bytes[6]
    }

    /// Last selected color register, inclusive; retained even if below `low`.
    pub fn high(&self) -> u8 {
        self.bytes[7]
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct IndexedData {
    indices: Vec<u8>,
    palette: Vec<[u8; 3]>,
    source_palette: Option<Vec<u8>>,
    ranges: Vec<IffColorRange>,
    range_count: usize,
    enhanced_size: usize,
    enhanced: Vec<u8>,
    masking: u8,
    transparent: u16,
}

/// An ordinary indexed ILBM's initial still and the source data needed to
/// interpret its CRNG instructions without guessing indices from RGB colors.
///
/// This is data recovery, not animation playback or an indexed ILBM writer.
/// HAM, EHB, deep images, PBM, dual playfields, per-scanline palettes,
/// DEST/CLUT/DCOL/XBMI interpretations and other cycling models are outside this API. [`crate::decode`]
/// retains its existing broader still-image support.
#[derive(Debug, Clone, PartialEq)]
pub struct IffIndexedImage {
    image: Image,
    indexed: IndexedData,
}

impl IffIndexedImage {
    /// The complete initial RGB/RGBA image, including original mask alpha.
    pub fn image(&self) -> &Image {
        &self.image
    }

    /// Original palette indices, one byte per pixel, row-major with no padding.
    /// Equal palette colors do not collapse distinct source indices.
    pub fn indices(&self) -> &[u8] {
        &self.indexed.indices
    }

    /// Effective RGB8 palette used by the initial still, with 2^nPlanes entries.
    /// Absent/empty CMAP uses the reader's gray ramp; missing entries are black.
    pub fn palette(&self) -> &[[u8; 3]] {
        &self.indexed.palette
    }

    /// Exact last CMAP payload before BODY. `None` and an explicitly empty CMAP
    /// remain distinct; extra entries and incomplete trailing bytes are retained.
    pub fn source_palette(&self) -> Option<&[u8]> {
        self.indexed.source_palette.as_deref()
    }

    /// Every CRNG before BODY, in file order, including inactive/default ranges.
    /// Range bounds and reserved bits are preserved without playback validation.
    pub fn color_ranges(&self) -> &[IffColorRange] {
        &self.indexed.ranges
    }

    /// Original DRNG payloads prefixed by two big-endian u32 words:
    /// count of preceding CRNGs and payload length, in file order.
    pub fn enhanced_ranges(&self) -> &[u8] {
        &self.indexed.enhanced
    }

    /// Original BMHD masking mode: 0 opaque, 1 mask plane, 2 transparent index.
    pub fn masking(&self) -> u8 {
        self.indexed.masking
    }

    /// Original BMHD transparent-color word (only meaningful for masking 2).
    pub fn transparent_color(&self) -> u16 {
        self.indexed.transparent
    }
}

fn bad(msg: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(F, msg)
}

fn unsupported(msg: impl Into<String>) -> CodecError {
    CodecError::unsupported(F, msg)
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_be_bytes(s))
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    let s = b.get(at..at.checked_add(2)?)?.try_into().ok()?;
    Some(u16::from_be_bytes(s))
}

/// Bitplanes of a "deep" ILBM: red, green and blue, 8 each, least significant bit first.
const DEEP_PLANES: u8 = 24;

/// The bitmap header fields decoding needs.
struct Header {
    width: u32,
    height: u32,
    planes: u8,
    masking: u8,
    compression: u8,
    transparent: u16,
    /// `PBM ` stores one palette index per byte, padded to even row lengths.
    chunky: bool,
}

/// The properties in effect at the image's BODY chunk.
struct Chunks<'a> {
    bmhd: &'a [u8],
    cmap: Option<&'a [u8]>,
    camg: Option<&'a [u8]>,
    scanline_palette: bool,
    body: &'a [u8],
}

/// Validate every child against FORM's declared end, including unknown chunks and padding.
/// ILBM Standard Properties / Appendix A: the last property before BODY wins; properties
/// after BODY are superfluous. Bytes following the FORM cannot supply its chunks or data.
fn chunks(b: &[u8]) -> Result<Chunks<'_>, CodecError> {
    walk_chunks(b, |_, _| Ok(()))
}

/// The optional visitor sees only chunks before BODY, after their bounds and
/// padding have been validated. Both still and indexed recovery use this walker.
fn walk_chunks(b: &[u8], mut before_body: impl FnMut(&[u8], &[u8]) -> Result<(), CodecError>) -> Result<Chunks<'_>, CodecError> {
    let len = be32(b, 4).ok_or_else(|| bad("short FORM header"))? as usize;
    if len < 4 {
        return Err(bad("FORM is too short for its type"));
    }
    let end = len.checked_add(8).ok_or_else(|| bad("FORM length overflow"))?;
    let mut rest = b.get(12..end).ok_or_else(|| bad("truncated FORM"))?;
    let (mut bmhd, mut cmap, mut camg, mut body) = (None, None, None, None);
    let mut scanline_palette = false;
    while !rest.is_empty() {
        let id = rest.get(..4).ok_or_else(|| bad("truncated chunk header"))?;
        let len = be32(rest, 4).ok_or_else(|| bad("truncated chunk header"))? as usize;
        let data_end = 8usize.checked_add(len).ok_or_else(|| bad("chunk length overflow"))?;
        let padded_end = data_end.checked_add(len & 1).ok_or_else(|| bad("chunk padding overflow"))?;
        let data = rest.get(8..data_end).ok_or_else(|| bad("chunk extends beyond FORM"))?;
        let next = rest.get(padded_end..).ok_or_else(|| bad("chunk padding extends beyond FORM"))?;
        if len & 1 != 0 && rest[data_end] != 0 {
            return Err(bad("nonzero chunk padding"));
        }
        if id == b"BODY" {
            if body.replace(data).is_some() {
                return Err(bad("multiple BODY chunks"));
            }
        } else if body.is_none() {
            before_body(id, data)?;
            match id {
                b"BMHD" => bmhd = Some(data),
                b"CMAP" => cmap = Some(data),
                b"CAMG" => camg = Some(data),
                b"PCHG" | b"CTBL" | b"SHAM" | b"DYCP" => scanline_palette = true,
                _ => {}
            }
        }
        rest = next;
    }
    Ok(Chunks {
        bmhd: bmhd.ok_or_else(|| bad("no BMHD chunk before BODY"))?,
        cmap,
        camg,
        scanline_palette,
        body: body.ok_or_else(|| bad("no BODY chunk"))?,
    })
}

fn parse_header(d: &[u8], chunky: bool) -> Result<Header, CodecError> {
    if d.len() < 20 {
        return Err(bad("BMHD chunk is too short"));
    }
    let width = u32::from(be16(d, 0).ok_or_else(|| bad("BMHD width"))?);
    let height = u32::from(be16(d, 2).ok_or_else(|| bad("BMHD height"))?);
    let planes = *d.get(8).ok_or_else(|| bad("BMHD planes"))?;
    let masking = *d.get(9).ok_or_else(|| bad("BMHD masking"))?;
    let compression = *d.get(10).ok_or_else(|| bad("BMHD compression"))?;
    if width == 0 || height == 0 {
        return Err(bad("zero-sized bitmap"));
    }
    if !(1..=8).contains(&planes) && planes != DEEP_PLANES {
        return Err(unsupported(format!("{planes} bitplanes (1–8 with a palette, or 24)")));
    }
    if masking > 2 {
        return Err(unsupported(format!("masking {masking}")));
    }
    if planes == DEEP_PLANES && masking == 2 {
        return Err(unsupported("a transparent color in a 24-bitplane ILBM"));
    }
    if compression > 1 {
        return Err(unsupported(format!("compression {compression} (only stored and ByteRun1)")));
    }
    if chunky && (planes != 8 || masking == 1) {
        return Err(unsupported("PBM requires 8-bit indices without a mask plane"));
    }
    let transparent = be16(d, 12).ok_or_else(|| bad("BMHD transparent colour"))?;
    Ok(Header { width, height, planes, masking, compression, transparent, chunky })
}

/// ByteRun1 / PackBits decode of one plane row into `out`; returns the bytes consumed. A `0x80`
/// control byte is a no-op, as the layout specifies.
fn unpack_byte_run1(src: &[u8], out: &mut [u8]) -> Result<usize, CodecError> {
    let (mut i, mut o) = (0usize, 0usize);
    while o < out.len() {
        let n = *src.get(i).ok_or_else(|| bad("truncated ByteRun1 data"))? as i8;
        i += 1;
        if n >= 0 {
            let count = n as usize + 1;
            let lit = src.get(i..i.checked_add(count).ok_or_else(|| bad("ByteRun1 overflow"))?).ok_or_else(|| bad("truncated ByteRun1 run"))?;
            if count > out.len() - o {
                return Err(bad("ByteRun1 run crosses the plane row"));
            }
            out[o..o + count].copy_from_slice(lit);
            i += count;
            o += count;
        } else if n != -128 {
            let count = (1 - n as i32) as usize;
            let value = *src.get(i).ok_or_else(|| bad("truncated ByteRun1 repeat"))?;
            i += 1;
            if count > out.len() - o {
                return Err(bad("ByteRun1 repeat crosses the plane row"));
            }
            out[o..o + count].fill(value);
            o += count;
        }
    }
    Ok(i)
}

pub(crate) fn decode(b: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    if !looks_like_iff(b) {
        return Err(bad("not an IFF/ILBM file (no FORM ... ILBM)"));
    }
    let chunks = chunks(b)?;
    decode_chunks(b, limits, chunks, None)
}

pub(crate) fn decode_indexed(b: &[u8], limits: &Limits, enhanced: bool) -> Result<IffIndexedImage, CodecError> {
    if !crate::caps(F).read {
        return Err(crate::left_out(F));
    }
    if !looks_like_iff(b) {
        return Err(bad("not an IFF/ILBM file (no FORM ... ILBM)"));
    }
    let mut indexed = IndexedData::default();
    let chunks = walk_chunks(b, |id, data| {
        if id == b"CRNG" {
            if data.len() != 8 {
                return Err(bad("CRNG must contain exactly eight bytes"));
            }
            indexed.range_count = indexed.range_count.checked_add(1).ok_or_else(|| bad("too many CRNG chunks"))?;
        } else if id == b"DRNG" && enhanced {
            super::iff_cycle::drng_size(data)?;
            indexed.enhanced_size =
                indexed.enhanced_size.checked_add(8).and_then(|n| n.checked_add(data.len())).ok_or_else(|| bad("DRNG storage overflow"))?;
        } else if matches!(id, b"DRNG" | b"CCRT") {
            return Err(unsupported("indexed CRNG recovery does not interpret DRNG or CCRT"));
        } else if matches!(id, b"DEST" | b"CLUT" | b"DCOL" | b"XBMI") {
            // ILBM DEST scatters source planes into destination color indices;
            // the published ILBM.CLUT supplement translates color values.
            // XBMI declares a pixel model, and DCOL marks direct-color data
            // (https://netpbm.sourceforge.net/doc/ppmtoilbm.html).
            // Raw indices and CMAP alone cannot describe these interpretations.
            return Err(unsupported("indexed CRNG recovery does not interpret DEST, CLUT, DCOL or XBMI"));
        }
        Ok(())
    })?;
    let image = decode_chunks(b, limits, chunks, Some(&mut indexed))?;
    Ok(IffIndexedImage { image, indexed })
}

pub(crate) fn has_color_cycling(b: &[u8]) -> Result<bool, CodecError> {
    if !looks_like_iff(b) {
        return Err(bad("not an IFF/ILBM file (no FORM ... ILBM)"));
    }
    let mut present = false;
    walk_chunks(b, |id, _| {
        present |= matches!(id, b"CRNG" | b"DRNG" | b"CCRT");
        Ok(())
    })?;
    Ok(present)
}

fn decode_chunks(b: &[u8], limits: &Limits, chunks: Chunks<'_>, mut indexed: Option<&mut IndexedData>) -> Result<Image, CodecError> {
    let h = parse_header(chunks.bmhd, b.get(8..12) == Some(b"PBM "))?;
    let (mut ehb, mut ham) = (false, false);
    if let Some(camg) = chunks.camg {
        let mode = be32(camg, 0).ok_or_else(|| bad("short CAMG chunk"))?;
        if indexed.is_some() && mode & (0x80 | 0x800 | 0x400) != 0 {
            return Err(unsupported("indexed CRNG recovery requires ordinary single-playfield colors"));
        }
        ham = mode & 0x800 != 0;
        ehb = mode & 0x80 != 0;
        if ham && ehb {
            return Err(unsupported("combined HAM and EHB viewport modes"));
        }
        if ham && (h.chunky || !matches!(h.planes, 6 | 8)) {
            return Err(unsupported("HAM requires a six- or eight-bitplane ILBM"));
        }
        if ehb && (h.chunky || h.planes != 6) {
            return Err(unsupported("EHB requires a six-bitplane ILBM"));
        }
        // Both modes are single-playfield; DUALPF gives the planes a different meaning.
        if (ehb || ham) && mode & 0x400 != 0 {
            return Err(unsupported("EHB or HAM with dual-playfield mode"));
        }
    }
    // These extensions change palette registers between scanlines. Using only CMAP
    // would silently give the wrong colors (ILBM specification, ILBM.PCHG/CTBL.DYCP).
    if (ehb || ham) && chunks.scanline_palette {
        return Err(unsupported("EHB or HAM with per-scanline palette changes"));
    }
    if indexed.is_some() && (h.chunky || h.planes == DEEP_PLANES || chunks.scanline_palette) {
        return Err(unsupported("indexed CRNG recovery requires 1–8 ordinary ILBM planes without per-scanline palettes"));
    }
    let layout = if h.masking == 0 { ChannelLayout::Rgb } else { ChannelLayout::Rgba };
    limits.check(h.width, h.height, layout, SampleType::U8)?;

    // Palette: three bytes per colour; missing entries read as black.
    let cmap = chunks.cmap.filter(|p| !p.is_empty());
    let colors = if ham {
        1usize << (h.planes - 2)
    } else if ehb {
        32
    } else {
        1usize << h.planes
    };
    let palette = |idx: usize| -> [u8; 3] {
        let base = if ehb { idx & 31 } else { idx };
        let color = if let Some(p) = cmap {
            p.get(base * 3..base * 3 + 3).map(|c| [c[0], c[1], c[2]]).unwrap_or([0; 3])
        } else {
            let v = ((base as u32 * 255) / (colors as u32 - 1).max(1)) as u8;
            [v, v, v]
        };
        // Preserve CMAP's 8-bit precision; do not quantize it to a particular chipset.
        // Derive EHB after the usual missing-entry defaults (ILBM CMAP specification).
        // An optional second bank in CMAP cannot override the EHB-derived colours.
        if ehb && idx & 32 != 0 { color.map(|v| v >> 1) } else { color }
    };

    let body = chunks.body;
    let (w, hh) = (h.width as usize, h.height as usize);
    // Each plane row is stored as a whole number of 16-bit words.
    let plane_row = if h.chunky { w.div_ceil(2) * 2 } else { w.div_ceil(16) * 2 };
    // A masking type 1 bitmap carries one extra (mask) plane per row.
    let rows_planes: usize = if h.chunky { 1 } else { usize::from(h.planes) + usize::from(h.masking == 1) };

    // Decode every stored plane row up front, then recombine.
    let total_rows = hh.checked_mul(rows_planes).ok_or_else(|| CodecError::LimitExceeded("bitmap too large".into()))?;
    let total_bytes = total_rows.checked_mul(plane_row).ok_or_else(|| CodecError::LimitExceeded("bitmap too large".into()))?;
    if total_bytes as u64 > limits.max_alloc {
        return Err(CodecError::LimitExceeded("bitmap storage exceeds max_alloc".into()));
    }
    Limits::check_plausible(total_bytes as u64, body.len(), if h.compression == 0 { 1 } else { 128 })?;
    if let Some(retained) = indexed.as_deref_mut() {
        // Include every retained buffer and the simultaneously live planar work
        // buffer. Count CRNG before allocating, so many tiny chunks share the
        // same budget as pixels, indices and both palette representations.
        let pixels = u64::from(h.width) * u64::from(h.height);
        let range_bytes = (retained.range_count as u64).checked_mul(std::mem::size_of::<IffColorRange>() as u64);
        let required = range_bytes
            .and_then(|n| n.checked_add(total_bytes as u64))
            .and_then(|n| n.checked_add(retained.enhanced_size as u64))
            .and_then(|n| n.checked_add(pixels * (layout.channels() as u64 + 1)))
            .and_then(|n| n.checked_add((colors * 3) as u64))
            .and_then(|n| n.checked_add(chunks.cmap.map_or(0, |p| p.len() as u64)))
            .ok_or_else(|| CodecError::LimitExceeded("indexed ILBM storage overflow".into()))?;
        if required > limits.max_alloc || usize::try_from(required).is_err() {
            return Err(CodecError::LimitExceeded("indexed ILBM storage exceeds max_alloc".into()));
        }
        retained.indices = crate::options::alloc_zeroed::<u8>(pixels as usize)?;
        retained.palette.try_reserve_exact(colors).map_err(|_| CodecError::LimitExceeded("cannot allocate the ILBM palette".into()))?;
        retained.palette.extend((0..colors).map(&palette));
        if let Some(source) = chunks.cmap {
            let mut copy = crate::options::alloc_zeroed::<u8>(source.len())?;
            copy.copy_from_slice(source);
            retained.source_palette = Some(copy);
        }
        retained.ranges.try_reserve_exact(retained.range_count).map_err(|_| CodecError::LimitExceeded("cannot allocate CRNG records".into()))?;
        retained.enhanced.try_reserve_exact(retained.enhanced_size).map_err(|_| CodecError::LimitExceeded("cannot allocate DRNG records".into()))?;
        // A second walk reuses the same container validation, after the aggregate
        // allocation preflight. No borrowed-chunk vector is needed during counting.
        walk_chunks(b, |id, data| {
            if id == b"CRNG" {
                let bytes = data.try_into().map_err(|_| bad("CRNG must contain exactly eight bytes"))?;
                retained.ranges.push(IffColorRange { bytes });
            } else if id == b"DRNG" {
                retained.enhanced.extend_from_slice(&(retained.ranges.len() as u32).to_be_bytes());
                retained.enhanced.extend_from_slice(&(data.len() as u32).to_be_bytes());
                retained.enhanced.extend_from_slice(data);
            }
            Ok(())
        })?;
        retained.masking = h.masking;
        retained.transparent = h.transparent;
    }
    let mut stored = crate::options::alloc_zeroed::<u8>(total_bytes)?;
    let mut cursor = 0usize;
    for row in stored.chunks_mut(plane_row.max(1)).take(total_rows) {
        match h.compression {
            0 => {
                let src =
                    body.get(cursor..cursor.checked_add(plane_row).ok_or_else(|| bad("BODY overflow"))?).ok_or_else(|| bad("truncated BODY data"))?;
                let n = row.len().min(src.len());
                row[..n].copy_from_slice(&src[..n]);
                cursor += plane_row;
            }
            _ => {
                let tail = body.get(cursor..).ok_or_else(|| bad("truncated BODY data"))?;
                cursor += unpack_byte_run1(tail, row)?;
            }
        }
    }

    let mut out = Vec::new();
    out.try_reserve_exact(w.saturating_mul(hh).saturating_mul(layout.channels()))
        .map_err(|_| CodecError::LimitExceeded("cannot allocate the image".into()))?;
    let planes = usize::from(h.planes);
    for y in 0..hh {
        // HAM never carries the previous scanline's final color into the next row.
        let mut held = palette(0);
        for x in 0..w {
            let index = if h.chunky {
                usize::from(*stored.get(y * plane_row + x).ok_or_else(|| bad("PBM pixel outside BODY"))?)
            } else {
                (0..planes).filter(|&p| bit_at(&stored, (y * rows_planes + p) * plane_row, x)).fold(0usize, |acc, p| acc | (1 << p))
            };
            if let Some(retained) = indexed.as_deref_mut() {
                retained.indices[y * w + x] = index as u8;
            }
            let c = if ham && h.planes == 8 {
                ham8_color(index, &mut held, &palette)
            } else if ham {
                ham6_color(index, &mut held, &palette)
            } else if h.planes == DEEP_PLANES {
                [index as u8, (index >> 8) as u8, (index >> 16) as u8]
            } else {
                palette(index)
            };
            out.extend_from_slice(&c);
            if h.masking != 0 {
                let opaque =
                    if h.masking == 1 { bit_at(&stored, (y * rows_planes + planes) * plane_row, x) } else { index != usize::from(h.transparent) };
                out.push(if opaque { 255 } else { 0 });
            }
        }
    }
    Image::from_u8(h.width, h.height, layout, out)
}

/// The high two plane bits choose direct color, blue, red or green respectively.
/// Alpha is applied separately: even an invisible pixel updates the held color.
fn ham6_color(code: usize, held: &mut [u8; 3], palette: &impl Fn(usize) -> [u8; 3]) -> [u8; 3] {
    let value = ((code & 15) as u8) * 17;
    match code >> 4 {
        0 => *held = palette(code & 15),
        1 => held[2] = value,
        2 => held[0] = value,
        _ => held[1] = value,
    }
    *held
}

/// ILBM's high two bits select the operation; six data bits replace only the
/// high six component bits. The low two survive from the last direct color.
fn ham8_color(code: usize, held: &mut [u8; 3], palette: &impl Fn(usize) -> [u8; 3]) -> [u8; 3] {
    let value = ((code & 63) as u8) << 2;
    match code >> 6 {
        0 => *held = palette(code & 63),
        1 => held[2] = value | (held[2] & 3),
        2 => held[0] = value | (held[0] & 3),
        _ => held[1] = value | (held[1] & 3),
    }
    *held
}

/// The bit for pixel `x` of a stored plane row at `base` (bits run MSB-first).
fn bit_at(stored: &[u8], base: usize, x: usize) -> bool {
    stored.get(base + x / 8).is_some_and(|byte| byte & (0x80 >> (x % 8)) != 0)
}

/// ByteRun1 / PackBits encode of one plane row, appended to `out`: three or more equal bytes
/// become a repeat (at most 128), everything else literal runs (at most 128 bytes).
fn pack_byte_run1(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0usize;
    while let Some(&value) = row.get(i) {
        let repeat = row[i..].iter().take(128).take_while(|&&b| b == value).count();
        if repeat >= 3 {
            out.push((1 - repeat as i32) as i8 as u8);
            out.push(value);
            i += repeat;
            continue;
        }
        let start = i;
        while i < row.len() && i - start < 128 {
            if row.get(i..i + 3).is_some_and(|r| r[0] == r[1] && r[1] == r[2]) {
                break;
            }
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend_from_slice(&row[start..i]);
    }
}

fn push_chunk(out: &mut Vec<u8>, id: &[u8; 4], data: &[u8]) -> Result<(), CodecError> {
    let len = u32::try_from(data.len()).map_err(|_| CodecError::encode(F, "chunk too large for an IFF file (4 GiB)"))?;
    out.extend_from_slice(id);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(data);
    // Chunks are padded to an even length.
    if data.len() % 2 == 1 {
        out.push(0);
    }
    Ok(())
}

/// Writes a 24-bitplane `FORM ILBM`: `BMHD` then a ByteRun1-compressed `BODY`, each row stored as
/// the red, green and blue planes (least significant bit first) and, for RGBA, a mask plane.
pub(crate) fn encode(src: &Image, plan: Plan) -> Result<Vec<u8>, CodecError> {
    let enc = |msg: String| CodecError::encode(F, msg);
    let img = src.converted(plan.layout, plan.sample);
    let masked = match img.layout() {
        ChannelLayout::Rgb => false,
        ChannelLayout::Rgba => true,
        l => return Err(enc(format!("IFF/ILBM cannot store {l:?}"))),
    };
    if img.sample_type() != SampleType::U8 {
        return Err(enc(format!("IFF/ILBM cannot store {:?} samples", img.sample_type())));
    }
    let (w, h) = img.dimensions();
    let (Ok(w16), Ok(h16)) = (u16::try_from(w), u16::try_from(h)) else {
        return Err(enc("IFF/ILBM stores at most 65535 × 65535 pixels".into()));
    };
    let (w, ch) = (w as usize, img.layout().channels());
    let data = img.data();
    let row_len = w.checked_mul(ch).ok_or_else(|| enc("image too large".into()))?;
    if data.len() != row_len.checked_mul(h as usize).ok_or_else(|| enc("image too large".into()))? {
        return Err(enc("the image has the wrong number of samples".into()));
    }
    let planes = usize::from(DEEP_PLANES) + usize::from(masked);
    let mut plane_row = vec![0u8; w.div_ceil(16) * 2];
    let mut body = Vec::new();
    for px in data.chunks_exact(row_len.max(1)) {
        for plane in 0..planes {
            plane_row.fill(0);
            for (x, p) in px.chunks_exact(ch).enumerate() {
                let on = if plane == usize::from(DEEP_PLANES) { p[3] >= 128 } else { (p[plane / 8] >> (plane % 8)) & 1 == 1 };
                if on {
                    plane_row[x / 8] |= 0x80 >> (x % 8);
                }
            }
            pack_byte_run1(&plane_row, &mut body);
        }
    }

    let mut bmhd = Vec::with_capacity(20);
    bmhd.extend_from_slice(&w16.to_be_bytes());
    bmhd.extend_from_slice(&h16.to_be_bytes());
    bmhd.extend_from_slice(&[0, 0, 0, 0]); // x/y origin
    bmhd.push(DEEP_PLANES);
    bmhd.push(u8::from(masked)); // masking: 1 = a mask plane follows the color planes
    bmhd.push(1); // ByteRun1
    bmhd.push(0); // pad
    bmhd.extend_from_slice(&[0, 0]); // transparent color (unused)
    bmhd.extend_from_slice(&[1, 1]); // square pixels
    bmhd.extend_from_slice(&w16.to_be_bytes()); // page size
    bmhd.extend_from_slice(&h16.to_be_bytes());

    let mut out = b"FORM".to_vec();
    out.extend_from_slice(&[0; 4]); // patched below
    out.extend_from_slice(b"ILBM");
    push_chunk(&mut out, b"BMHD", &bmhd)?;
    push_chunk(&mut out, b"BODY", &body)?;
    let form_len = u32::try_from(out.len() - 8).map_err(|_| enc("image too large for an IFF file (4 GiB)".into()))?;
    out[4..8].copy_from_slice(&form_len.to_be_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `FORM ILBM` with a `BMHD`, `CMAP` and `BODY`. `planes` plane rows per row,
    /// `compression` 0 (stored) or 1 (ByteRun1), MSB-first.
    fn ilbm(w: u16, h: u16, planes: u8, palette: &[[u8; 3]], compression: u8, body: &[u8]) -> Vec<u8> {
        let mut b = b"FORM".to_vec();
        b.extend_from_slice(&0u32.to_be_bytes()); // patched below
        b.extend_from_slice(b"ILBM");
        // BMHD (20 bytes)
        b.extend_from_slice(b"BMHD");
        b.extend_from_slice(&20u32.to_be_bytes());
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[0, 0, 0, 0]); // x/y origin
        b.push(planes);
        b.push(0); // masking
        b.push(compression);
        b.push(0); // pad
        b.extend_from_slice(&[0, 0]); // transparent colour
        b.extend_from_slice(&[1, 1]); // aspect
        b.extend_from_slice(&[0, 0, 0, 0]); // page size
        // CMAP
        b.extend_from_slice(b"CMAP");
        b.extend_from_slice(&((palette.len() * 3) as u32).to_be_bytes());
        for c in palette {
            b.extend_from_slice(c);
        }
        if palette.len() % 2 == 1 {
            b.push(0);
        }
        // BODY
        b.extend_from_slice(b"BODY");
        b.extend_from_slice(&(body.len() as u32).to_be_bytes());
        b.extend_from_slice(body);
        if body.len() % 2 == 1 {
            b.push(0);
        }
        let size = (b.len() - 8) as u32;
        b[4..8].copy_from_slice(&size.to_be_bytes());
        b
    }

    #[test]
    fn reads_a_stored_two_plane_bitmap() {
        // 2×1, 2 planes: pixel 0 index 0 (plane bits 0,0), pixel 1 index 3 (bits 1,1).
        // Plane 0 = 0b0100_0000, plane 1 = 0b0100_0000, each padded to 2 bytes.
        let body = [0b0100_0000, 0, 0b0100_0000, 0];
        let pal = [[10, 20, 30], [40, 50, 60], [70, 80, 90], [100, 110, 120]];
        let b = ilbm(2, 1, 2, &pal, 0, &body);
        assert!(looks_like_iff(&b));
        let img = decode(&b, &Limits::default()).unwrap();
        assert_eq!((img.width(), img.height(), img.layout()), (2, 1, ChannelLayout::Rgb));
        assert_eq!(img.data(), &[10, 20, 30, 100, 110, 120]);
    }

    #[test]
    fn reads_byte_run1_compressed_rows() {
        // Same image, ByteRun1: literal run of two bytes (0x01) then the two plane bytes each row.
        let body = [0x01, 0b0100_0000, 0, 0x01, 0b0100_0000, 0];
        let pal = [[1, 2, 3], [4, 5, 6], [7, 8, 9], [250, 251, 252]];
        let b = ilbm(2, 1, 2, &pal, 1, &body);
        let img = decode(&b, &Limits::default()).unwrap();
        assert_eq!(img.data(), &[1, 2, 3, 250, 251, 252]);
    }

    #[test]
    fn no_palette_falls_back_to_a_grey_ramp() {
        // 2×1, 1 plane, no CMAP: indices 0 and 1 → black and white.
        let body = [0b0100_0000, 0];
        let b = ilbm(2, 1, 1, &[], 0, &body);
        let img = decode(&b, &Limits::default()).unwrap();
        assert_eq!(img.data(), &[0, 0, 0, 255, 255, 255]);
    }

    #[test]
    fn pbm_reads_chunky_indices_with_odd_width_padding() {
        let pal = [[10, 20, 30], [40, 50, 60], [70, 80, 90]];
        for (compression, body) in [(0, vec![2, 0, 1, 255, 1, 2, 0, 255]), (1, vec![3, 2, 0, 1, 255, 3, 1, 2, 0, 255])] {
            let mut b = ilbm(3, 2, 8, &pal, compression, &body);
            b[8..12].copy_from_slice(b"PBM ");
            let img = decode(&b, &Limits::default()).unwrap();
            assert_eq!(img.data(), &[70, 80, 90, 10, 20, 30, 40, 50, 60, 40, 50, 60, 70, 80, 90, 10, 20, 30]);
        }
    }

    #[test]
    fn transparency_uses_the_mask_plane_or_transparent_index() {
        for masking in [1, 2] {
            let mut b = ilbm(2, 1, 1, &[[10, 20, 30], [40, 50, 60]], 0, if masking == 1 { &[0x40, 0, 0x40, 0] } else { &[0x40, 0] });
            b[29] = masking;
            let img = decode(&b, &Limits::default()).unwrap();
            assert_eq!(img.layout(), ChannelLayout::Rgba);
            assert_eq!(img.data(), &[10, 20, 30, 0, 40, 50, 60, 255]);
        }
        let mut b = ilbm(2, 1, 8, &[[10, 20, 30], [40, 50, 60]], 0, &[0, 1]);
        b[8..12].copy_from_slice(b"PBM ");
        b[29] = 2;
        b[32..34].copy_from_slice(&1u16.to_be_bytes());
        assert_eq!(decode(&b, &Limits::default()).unwrap().data(), &[10, 20, 30, 255, 40, 50, 60, 0]);
    }

    #[test]
    fn rejects_ham_and_ehb_with_the_wrong_plane_count() {
        for mode in [0x80u32, 0x800] {
            let mut b = ilbm(1, 1, 1, &[], 0, &[0, 0]);
            // Properties take effect only before BODY; keep this mode-rejection fixture valid.
            let body = b.split_off(b.len() - 10);
            b.extend_from_slice(b"CAMG");
            b.extend_from_slice(&4u32.to_be_bytes());
            b.extend_from_slice(&mode.to_be_bytes());
            b.extend_from_slice(&body);
            let len = (b.len() - 8) as u32;
            b[4..8].copy_from_slice(&len.to_be_bytes());
            assert!(matches!(decode(&b, &Limits::default()), Err(CodecError::Unsupported { .. })));
        }
    }

    #[test]
    fn missing_palette_entries_are_black() {
        let b = ilbm(1, 1, 2, &[[10, 20, 30]], 0, &[0x80, 0, 0x80, 0]);
        assert_eq!(decode(&b, &Limits::default()).unwrap().data(), &[0, 0, 0]);
    }

    fn plan(layout: ChannelLayout) -> Plan {
        Plan { layout, sample: SampleType::U8 }
    }

    #[test]
    fn reads_a_stored_24_plane_bitmap() {
        // 2×1: pixel 0 = (1, 0, 128), pixel 1 = (0, 255, 0). Each plane row is 2 bytes; red bit 0
        // has pixel 0 set, green bits 0–7 have pixel 1 set, blue bit 7 has pixel 0 set.
        let mut body = Vec::new();
        for plane in 0..24 {
            let byte = match plane {
                0 | 23 => 0x80,
                8..=15 => 0x40,
                _ => 0,
            };
            body.extend_from_slice(&[byte, 0]);
        }
        let b = ilbm(2, 1, 24, &[], 0, &body);
        let img = decode(&b, &Limits::default()).unwrap();
        assert_eq!((img.width(), img.height(), img.layout()), (2, 1, ChannelLayout::Rgb));
        assert_eq!(img.data(), &[1, 0, 128, 0, 255, 0]);
    }

    #[test]
    fn writes_24_plane_byte_run1_that_reads_back_exactly() {
        // 37 pixels wide: three plane-row words, the last one partly padding.
        let (w, h) = (37u32, 3u32);
        let data: Vec<u8> = (0..w * h * 3).map(|i| (i * 7 % 256) as u8).collect();
        let img = Image::from_u8(w, h, ChannelLayout::Rgb, data.clone()).unwrap();
        let bytes = encode(&img, plan(ChannelLayout::Rgb)).unwrap();
        assert!(looks_like_iff(&bytes));
        assert_eq!(be32(&bytes, 4).unwrap() as usize, bytes.len() - 8, "FORM length");
        let chunks = chunks(&bytes).unwrap();
        let h = parse_header(chunks.bmhd, false).unwrap();
        assert_eq!((h.width, h.height, h.planes, h.masking, h.compression), (37, 3, 24, 0, 1));
        assert!(chunks.cmap.is_none(), "a deep ILBM has no palette");
        let back = decode(&bytes, &Limits::default()).unwrap();
        assert_eq!(back.layout(), ChannelLayout::Rgb);
        assert_eq!(back.data(), &data[..]);
    }

    #[test]
    fn alpha_is_written_as_a_mask_plane() {
        let data = [10, 20, 30, 0, 40, 50, 60, 127, 70, 80, 90, 128, 1, 2, 3, 255];
        let img = Image::from_u8(4, 1, ChannelLayout::Rgba, data.to_vec()).unwrap();
        let bytes = encode(&img, plan(ChannelLayout::Rgba)).unwrap();
        assert_eq!(parse_header(chunks(&bytes).unwrap().bmhd, false).unwrap().masking, 1);
        let back = decode(&bytes, &Limits::default()).unwrap();
        assert_eq!(back.layout(), ChannelLayout::Rgba);
        assert_eq!(back.data(), &[10, 20, 30, 0, 40, 50, 60, 0, 70, 80, 90, 255, 1, 2, 3, 255]);
    }

    #[test]
    fn byte_run1_round_trips_runs_literals_and_long_rows() {
        let mut rows: Vec<Vec<u8>> = vec![vec![], vec![5], vec![5, 5], vec![5, 5, 5], vec![1, 2, 2, 2, 3], vec![9; 300]];
        rows.push((0..300).map(|i| (i % 251) as u8).collect());
        rows.push([vec![1, 2], vec![7; 129], vec![3]].concat());
        for row in rows {
            let mut packed = Vec::new();
            pack_byte_run1(&row, &mut packed);
            let mut back = vec![0; row.len()];
            assert_eq!(unpack_byte_run1(&packed, &mut back).unwrap(), packed.len(), "{row:?}");
            assert_eq!(back, row);
        }
        // A long repeat packs into two-byte runs.
        let mut packed = Vec::new();
        pack_byte_run1(&[0; 256], &mut packed);
        assert_eq!(packed, [0x81, 0, 0x81, 0]);
    }

    #[test]
    fn rejects_what_ilbm_cannot_store() {
        let gray = Image::from_u8(1, 1, ChannelLayout::Gray, vec![0]).unwrap();
        assert!(encode(&gray, plan(ChannelLayout::Gray)).is_err());
        let wide = Image::from_u8(65536, 1, ChannelLayout::Rgb, vec![0; 65536 * 3]).unwrap();
        assert!(encode(&wide, plan(ChannelLayout::Rgb)).is_err());
        // A transparent color index has no meaning without a palette.
        let mut b = ilbm(1, 1, 24, &[], 0, &[0; 48]);
        b[29] = 2;
        assert!(matches!(decode(&b, &Limits::default()), Err(CodecError::Unsupported { .. })));
    }

    #[test]
    fn hostile_input_errors_not_panics() {
        // Truncations of a valid file never panic.
        let body = [0b0100_0000, 0, 0b0100_0000, 0];
        let full = ilbm(2, 1, 2, &[[1, 2, 3], [4, 5, 6], [7, 8, 9], [10, 11, 12]], 0, &body);
        for cut in [0, 4, 8, 12, 40, full.len() - 1] {
            assert!(decode(&full[..cut.min(full.len())], &Limits::default()).is_err(), "cut {cut}");
        }
        // Too many planes is unsupported.
        let bad = ilbm(1, 1, 9, &[], 0, &[0, 0]);
        assert!(matches!(decode(&bad, &Limits::default()), Err(CodecError::Unsupported { .. })));
    }
}
