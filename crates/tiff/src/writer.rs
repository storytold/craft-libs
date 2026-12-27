//! TIFF writer: IFD trees with strips / tiles, `SubIFDs` and pointer IFDs (Exif, GPS, Interop, …).
//!
//! Layout: header, then for each IFD of the main chain its image chunks, child IFDs, out-of-line values
//! and finally the IFD itself (all word-aligned). Children are written before their parent so every
//! pointer is known when the parent's entries are emitted; only the chain's next-IFD pointers are patched.
//! [`TiffWriter::write_directories_first`] puts each IFD before everything it points to instead, 8-byte-aligned in a
//! BigTIFF.

use crate::{ByteOrder, Result, TiffError, Value, tags};
use std::collections::{BTreeMap, BTreeSet};

/// Pixel data attached to an IFD. The writer fills in the offset / byte-count tags.
#[derive(Clone, Debug, PartialEq)]
pub enum ImageData {
    /// Strips (each already compressed as the IFD's `Compression` says). Sets `RowsPerStrip`.
    Strips { rows_per_strip: u32, strips: Vec<Vec<u8>> },
    /// Tiles in row-major tile order. Sets `TileWidth` / `TileLength`.
    Tiles { tile_width: u32, tile_height: u32, tiles: Vec<Vec<u8>> },
}

/// An IFD to be written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IfdBuilder {
    pub entries: BTreeMap<u16, Value>,
    /// Written and referenced through the `SubIFDs` (330) tag.
    pub sub_ifds: Vec<IfdBuilder>,
    /// Pointer IFDs keyed by the pointer tag (e.g. [`tags::EXIF_IFD`], [`tags::GPS_IFD`], [`tags::INTEROP_IFD`]).
    pub children: BTreeMap<u16, IfdBuilder>,
    pub image: Option<ImageData>,
}

impl IfdBuilder {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set(&mut self, tag: u16, value: Value) -> &mut Self {
        self.entries.insert(tag, value);
        self
    }
    /// Builder-style [`IfdBuilder::set`].
    pub fn with(mut self, tag: u16, value: Value) -> Self {
        self.entries.insert(tag, value);
        self
    }
    pub fn set_child(&mut self, tag: u16, child: IfdBuilder) -> &mut Self {
        self.children.insert(tag, child);
        self
    }
    pub fn add_sub_ifd(&mut self, sub: IfdBuilder) -> &mut Self {
        self.sub_ifds.push(sub);
        self
    }
    pub fn set_image(&mut self, image: ImageData) -> &mut Self {
        self.image = Some(image);
        self
    }

    /// The tags the written directory holds: the entries, and those the writer sets for the image, the `SubIFDs`
    /// and the pointer IFDs.
    fn tags(&self) -> BTreeSet<u16> {
        let image: &[u16] = match &self.image {
            Some(ImageData::Strips { .. }) => &[tags::ROWS_PER_STRIP, tags::STRIP_OFFSETS, tags::STRIP_BYTE_COUNTS],
            Some(ImageData::Tiles { .. }) => &[tags::TILE_WIDTH, tags::TILE_LENGTH, tags::TILE_OFFSETS, tags::TILE_BYTE_COUNTS],
            None => &[],
        };
        let subs = (!self.sub_ifds.is_empty()).then_some(tags::SUB_IFDS);
        self.entries.keys().chain(self.children.keys()).chain(image).copied().chain(subs).collect()
    }
}

/// Serialises IFD chains.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TiffWriter {
    pub order: ByteOrder,
    pub bigtiff: bool,
}

impl TiffWriter {
    pub fn new(order: ByteOrder, bigtiff: bool) -> Self {
        Self { order, bigtiff }
    }

    /// Write `chain` (IFD0, IFD1, …) as a complete TIFF stream.
    pub fn write(&self, chain: &[IfdBuilder]) -> Result<Vec<u8>> {
        self.write_chain(chain, false)
    }

    /// [`TiffWriter::write`] with IFD0 right after the header and every IFD before its values and child IFDs, the
    /// way cameras write Exif. Both layouts are valid, but some Exif readers get a value wrong when it comes before
    /// the IFD that points to it: PHP's `exif_read_data` up to 5.6.20 and 7.0.0 at least reads it from elsewhere in the
    /// JPEG file. In a BigTIFF everything out of line starts at a multiple of 8 bytes.
    pub fn write_directories_first(&self, chain: &[IfdBuilder]) -> Result<Vec<u8>> {
        self.write_chain(chain, true)
    }

    fn write_chain(&self, chain: &[IfdBuilder], first: bool) -> Result<Vec<u8>> {
        if chain.is_empty() {
            return Err(TiffError::Invalid("no IFDs to write".into()));
        }
        let o = self.order;
        let mut buf = Vec::new();
        buf.extend_from_slice(match o {
            ByteOrder::Little => b"II",
            ByteOrder::Big => b"MM",
        });
        let mut patch = if self.bigtiff {
            o.put_u16(&mut buf, 43);
            o.put_u16(&mut buf, 8);
            o.put_u16(&mut buf, 0);
            let p = buf.len();
            o.put_u64(&mut buf, 0);
            p
        } else {
            o.put_u16(&mut buf, 42);
            let p = buf.len();
            o.put_u32(&mut buf, 0);
            p
        };
        for ifd in chain {
            let (off, next_pos) = self.write_ifd(&mut buf, ifd, 0, first)?;
            self.patch_offset(&mut buf, patch, off)?;
            patch = next_pos;
        }
        // (the values and chunks after the last directory: `write_ifd` checks only where each begins)
        if first && !self.bigtiff && u32::try_from(buf.len()).is_err() {
            return Err(TiffError::Limit("classic TIFF larger than 4 GiB"));
        }
        Ok(buf)
    }

    fn patch_offset(&self, buf: &mut [u8], pos: usize, v: u64) -> Result<()> {
        let mut tmp = Vec::with_capacity(8);
        if self.bigtiff {
            self.order.put_u64(&mut tmp, v);
        } else {
            self.order.put_u32(&mut tmp, u32::try_from(v).map_err(|_| TiffError::Limit("classic TIFF larger than 4 GiB"))?);
        }
        buf[pos..pos + tmp.len()].copy_from_slice(&tmp);
        Ok(())
    }

    fn offset_value(&self, v: Vec<u64>) -> Result<Value> {
        if self.bigtiff {
            Ok(Value::Long8(v))
        } else {
            Ok(Value::Long(
                v.into_iter().map(|x| u32::try_from(x).map_err(|_| TiffError::Limit("classic TIFF larger than 4 GiB"))).collect::<Result<_>>()?,
            ))
        }
    }

    /// The size of a directory of `entries` entries, with its count and next-IFD pointer.
    fn directory_size(&self, entries: usize) -> usize {
        if self.bigtiff { 8 + 20 * entries + 8 } else { 2 + 12 * entries + 4 }
    }

    /// Writes the IFD (and everything it references), the directory before the rest when `first`; returns (IFD
    /// offset, position of its next-IFD pointer).
    fn write_ifd(&self, buf: &mut Vec<u8>, ifd: &IfdBuilder, depth: usize, first: bool) -> Result<(u64, usize)> {
        if depth > 16 {
            return Err(TiffError::Limit("IFD nesting depth"));
        }
        let o = self.order;
        let mut entries = ifd.entries.clone();
        // (BigTIFF asks for 8 bytes; `write` keeps its layout)
        let unit = if first && self.bigtiff { 8 } else { 2 };
        // room for the directory, filled in once the positions of what it points to are known
        let room = first.then(|| {
            align(buf, unit);
            let at = buf.len();
            buf.resize(at + self.directory_size(ifd.tags().len()), 0);
            at
        });
        if let Some(img) = &ifd.image {
            let chunks = match img {
                ImageData::Strips { rows_per_strip, strips } => {
                    entries.insert(tags::ROWS_PER_STRIP, Value::Long(vec![*rows_per_strip]));
                    strips
                }
                ImageData::Tiles { tile_width, tile_height, tiles } => {
                    entries.insert(tags::TILE_WIDTH, Value::Long(vec![*tile_width]));
                    entries.insert(tags::TILE_LENGTH, Value::Long(vec![*tile_height]));
                    tiles
                }
            };
            let mut offs = Vec::with_capacity(chunks.len());
            let mut counts = Vec::with_capacity(chunks.len());
            for c in chunks {
                align(buf, unit);
                offs.push(buf.len() as u64);
                counts.push(c.len() as u64);
                buf.extend_from_slice(c);
            }
            let (ot, ct) = match img {
                ImageData::Strips { .. } => (tags::STRIP_OFFSETS, tags::STRIP_BYTE_COUNTS),
                ImageData::Tiles { .. } => (tags::TILE_OFFSETS, tags::TILE_BYTE_COUNTS),
            };
            entries.insert(ot, self.offset_value(offs)?);
            entries.insert(ct, self.offset_value(counts)?);
        }
        if !ifd.sub_ifds.is_empty() {
            let mut offs = Vec::new();
            for s in &ifd.sub_ifds {
                offs.push(self.write_ifd(buf, s, depth + 1, first)?.0);
            }
            entries.insert(tags::SUB_IFDS, self.offset_value(offs)?);
        }
        for (&tag, child) in &ifd.children {
            let off = self.write_ifd(buf, child, depth + 1, first)?.0;
            entries.insert(tag, self.offset_value(vec![off])?);
        }
        let inline = if self.bigtiff { 8 } else { 4 };
        // out-of-line values
        let mut encoded: Vec<(u16, &Value, Vec<u8>, Option<u64>)> = Vec::with_capacity(entries.len());
        for (&tag, v) in &entries {
            let bytes = encode(o, v);
            let pos = if bytes.len() > inline {
                align(buf, unit);
                let p = buf.len() as u64;
                buf.extend_from_slice(&bytes);
                Some(p)
            } else {
                None
            };
            encoded.push((tag, v, bytes, pos));
        }
        let at = room.unwrap_or_else(|| {
            align(buf, unit);
            buf.len()
        });
        if !self.bigtiff && at as u64 > u32::MAX as u64 {
            return Err(TiffError::Limit("classic TIFF larger than 4 GiB"));
        }
        let mut dir = Vec::with_capacity(self.directory_size(encoded.len()));
        if self.bigtiff {
            o.put_u64(&mut dir, encoded.len() as u64);
        } else {
            o.put_u16(&mut dir, u16::try_from(encoded.len()).map_err(|_| TiffError::Limit("more than 65535 entries"))?);
        }
        for (tag, v, bytes, pos) in &encoded {
            o.put_u16(&mut dir, *tag);
            o.put_u16(&mut dir, v.field_type() as u16);
            if self.bigtiff {
                o.put_u64(&mut dir, v.count() as u64);
            } else {
                o.put_u32(&mut dir, u32::try_from(v.count()).map_err(|_| TiffError::Limit("value count"))?);
            }
            match pos {
                Some(p) => {
                    if self.bigtiff {
                        o.put_u64(&mut dir, *p);
                    } else {
                        o.put_u32(&mut dir, u32::try_from(*p).map_err(|_| TiffError::Limit("classic TIFF larger than 4 GiB"))?);
                    }
                }
                None => {
                    dir.extend_from_slice(bytes);
                    dir.extend(std::iter::repeat_n(0u8, inline - bytes.len()));
                }
            }
        }
        let next_pos = at + dir.len();
        if self.bigtiff {
            o.put_u64(&mut dir, 0);
        } else {
            o.put_u32(&mut dir, 0);
        }
        if room.is_some() {
            buf[at..at + dir.len()].copy_from_slice(&dir);
        } else {
            buf.extend_from_slice(&dir);
        }
        Ok((at as u64, next_pos))
    }
}

fn align(buf: &mut Vec<u8>, unit: usize) {
    buf.resize(buf.len().next_multiple_of(unit), 0);
}

/// Serialise a value's bytes in `o` order.
pub fn encode(o: ByteOrder, v: &Value) -> Vec<u8> {
    let mut b = Vec::new();
    match v {
        Value::Byte(x) | Value::Undefined(x) => b.extend_from_slice(x),
        Value::Ascii(s) => {
            b.extend_from_slice(s.as_bytes());
            b.push(0);
        }
        Value::SByte(x) => b.extend(x.iter().map(|&c| c as u8)),
        Value::Short(x) => x.iter().for_each(|&c| o.put_u16(&mut b, c)),
        Value::SShort(x) => x.iter().for_each(|&c| o.put_u16(&mut b, c as u16)),
        Value::Long(x) | Value::Ifd(x) => x.iter().for_each(|&c| o.put_u32(&mut b, c)),
        Value::SLong(x) => x.iter().for_each(|&c| o.put_u32(&mut b, c as u32)),
        Value::Float(x) => x.iter().for_each(|&c| o.put_u32(&mut b, c.to_bits())),
        Value::Rational(x) => x.iter().for_each(|&(n, d)| {
            o.put_u32(&mut b, n);
            o.put_u32(&mut b, d);
        }),
        Value::SRational(x) => x.iter().for_each(|&(n, d)| {
            o.put_u32(&mut b, n as u32);
            o.put_u32(&mut b, d as u32);
        }),
        Value::Double(x) => x.iter().for_each(|&c| o.put_u64(&mut b, c.to_bits())),
        Value::Long8(x) | Value::Ifd8(x) => x.iter().for_each(|&c| o.put_u64(&mut b, c)),
        Value::SLong8(x) => x.iter().for_each(|&c| o.put_u64(&mut b, c as u64)),
    }
    b
}

/// Convenience: approximate `v` by an unsigned rational with denominator up to 1e6 (for writing Exif rationals).
pub fn rational(v: f64) -> (u32, u32) {
    if !v.is_finite() || v <= 0.0 {
        return (0, 1);
    }
    for d in [1u32, 10, 100, 1000, 10_000, 100_000, 1_000_000] {
        let n = v * d as f64;
        if n > u32::MAX as f64 {
            return ((v * (d / 10).max(1) as f64).round().min(u32::MAX as f64) as u32, (d / 10).max(1));
        }
        if (n - n.round()).abs() < 1e-9 * d as f64 || d == 1_000_000 {
            return (n.round() as u32, d);
        }
    }
    (0, 1)
}

/// Signed variant of [`rational`].
pub fn srational(v: f64) -> (i32, i32) {
    if !v.is_finite() {
        return (0, 1);
    }
    for d in [1i32, 10, 100, 1000, 10_000, 100_000, 1_000_000] {
        let n = v * d as f64;
        if n.abs() > i32::MAX as f64 {
            let d = (d / 10).max(1);
            return ((v * d as f64).round().clamp(i32::MIN as f64, i32::MAX as f64) as i32, d);
        }
        if (n - n.round()).abs() < 1e-9 * d as f64 || d == 1_000_000 {
            return (n.round() as i32, d);
        }
    }
    (0, 1)
}
