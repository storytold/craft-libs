//! The WOFF2 steps around `wuff`'s reconstruction. The Brotli stream is decoded once, after the
//! table directory shows it fits the caller's limit. Before `wuff` runs, a transformed `hmtx`
//! table beside a `glyf` table stored unchanged is rebuilt from the glyph bounds
//! (<https://www.w3.org/TR/WOFF2/#hmtx_table_format>), and a transformed `glyf` table with short
//! `loca` offsets whose glyphs can pass what those offsets address at four-byte alignment is
//! rebuilt with long offsets. After it runs, those glyphs are packed again at
//! two-byte alignment with short offsets, the format the `glyf` header's indexFormat names
//! (<https://www.w3.org/TR/WOFF2/#conform-mustRecordLocaOffsets>). When the longer form of such a
//! font can pass the most bytes `wuff` writes, the tables no step reads are left out of what
//! `wuff` is given, and put back when the glyphs are packed. In a collection, a transformed
//! `hmtx` table of a font that shares a transformed `glyf` table with an earlier font is filled in
//! from the rebuilt `glyf` table after `wuff` runs (<https://www.w3.org/TR/WOFF2/#collection_dir_format>).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use skrifa::raw::tables::compute_checksum;

use super::{SFNT_CHECKSUM, Woff2BoundedDecodeError, Woff2DecodeError, decode_brotli, padded_end};

const HEADER: usize = 48;
const GLYF_HEADER: usize = 36;
/// The largest `glyf` table short `loca` offsets address: each offset is half the byte offset in 16 bits.
const SHORT_GLYF_MAX: usize = 2 * 0xffff;
/// The largest font `wuff` rebuilds.
const MAX_REBUILT: u64 = 128 * 1024 * 1024;
/// The bytes `wuff` is given in place of a table [`Prepared::hold_back`] leaves out. They are not
/// zero, so that every stand-in has an offset of its own in the output.
const STAND_IN: usize = 4;

/// The tags of flag values 0 to 62 in a table directory entry
/// (<https://www.w3.org/TR/WOFF2/#table_dir_format>).
const KNOWN_TAGS: [[u8; 4]; 63] = [
    *b"cmap", *b"head", *b"hhea", *b"hmtx", *b"maxp", *b"name", *b"OS/2", *b"post", *b"cvt ", *b"fpgm", *b"glyf", *b"loca", *b"prep", *b"CFF ",
    *b"VORG", *b"EBDT", *b"EBLC", *b"gasp", *b"hdmx", *b"kern", *b"LTSH", *b"PCLT", *b"VDMX", *b"vhea", *b"vmtx", *b"BASE", *b"GDEF", *b"GPOS",
    *b"GSUB", *b"EBSC", *b"JSTF", *b"MATH", *b"CBDT", *b"CBLC", *b"COLR", *b"CPAL", *b"SVG ", *b"sbix", *b"acnt", *b"avar", *b"bdat", *b"bloc",
    *b"bsln", *b"cvar", *b"fdsc", *b"feat", *b"fmtx", *b"fvar", *b"gvar", *b"hsty", *b"just", *b"lcar", *b"mort", *b"morx", *b"opbd", *b"prop",
    *b"trak", *b"Zapf", *b"Silf", *b"Glat", *b"Gloc", *b"Feat", *b"Sill",
];

fn invalid() -> Woff2BoundedDecodeError {
    Woff2BoundedDecodeError::Invalid(Woff2DecodeError)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    bytes.get(at..at.checked_add(2)?).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..at.checked_add(4)?).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// One table directory entry.
struct Entry {
    flags: u8,
    tag: [u8; 4],
    original: u32,
    stored: u32,
    /// Where the table starts in the decompressed stream.
    offset: usize,
}

impl Entry {
    /// glyf and loca use transform version 0 and 3 for none; every other table uses version 0 for
    /// none (<https://www.w3.org/TR/WOFF2/#table_dir_format>).
    fn transformed(&self) -> bool {
        transformed(&self.tag, self.flags)
    }
}

fn transformed(tag: &[u8; 4], flags: u8) -> bool {
    match tag {
        b"glyf" | b"loca" => flags >> 6 == 0,
        _ => flags >> 6 != 0,
    }
}

/// The parts of a WOFF2 file the steps here read.
struct Container<'a> {
    tables: Vec<Entry>,
    /// The collection directory, copied into the rebuilt container unchanged.
    collection: &'a [u8],
    /// The table indices of each font, in the file's font order.
    fonts: Vec<Vec<usize>>,
    /// The bytes the fonts' header and table directories take in the output.
    directories: u64,
    compressed: &'a [u8],
    stream_size: usize,
}

impl<'a> Container<'a> {
    /// Reads the table and collection directories. `next` is the offset of the block after the
    /// compressed data.
    fn parse(bytes: &'a [u8], next: usize) -> Option<Self> {
        let count = usize::from(u16_at(bytes, 12)?);
        let mut at = HEADER;
        let mut tables = Vec::with_capacity(count);
        let mut stream_size = 0_usize;
        for _ in 0..count {
            let flags = *bytes.get(at)?;
            at += 1;
            let tag = match KNOWN_TAGS.get(usize::from(flags & 63)) {
                Some(tag) => *tag,
                None => {
                    let tag = bytes.get(at..at + 4)?;
                    at += 4;
                    [tag[0], tag[1], tag[2], tag[3]]
                }
            };
            let original = base128(bytes, &mut at)?;
            let stored = if transformed(&tag, flags) { base128(bytes, &mut at)? } else { original };
            if &tag == b"loca" && transformed(&tag, flags) && stored != 0 {
                return None;
            }
            // hmtx defines transform version 1 only (<https://www.w3.org/TR/WOFF2/#hmtx_table_format>).
            if &tag == b"hmtx" && flags >> 6 > 1 {
                return None;
            }
            tables.push(Entry { flags, tag, original, stored, offset: stream_size });
            stream_size = stream_size.checked_add(stored as usize)?;
        }
        let collection_start = at;
        let (fonts, directories) =
            if bytes.get(4..8)? == b"ttcf" { Self::fonts(bytes, &mut at, count)? } else { (vec![(0..count).collect()], 12 + 16 * count as u64) };
        let collection = bytes.get(collection_start..at)?;
        let end = at.checked_add(u32_at(bytes, 20)? as usize)?;
        let compressed = bytes.get(at..end)?;
        if end != next && padded_end(bytes, end) != Some(next) {
            return None;
        }
        Some(Self { tables, collection, fonts, directories, compressed, stream_size })
    }

    /// The table indices of each font in a collection directory, and the bytes the output's
    /// collection header and table directories take
    /// (<https://www.w3.org/TR/WOFF2/#collection_dir_format>).
    fn fonts(bytes: &[u8], at: &mut usize, count: usize) -> Option<(Vec<Vec<usize>>, u64)> {
        let version = u32_at(bytes, *at)?;
        *at += 4;
        let font_count = uint255(bytes, at)?;
        let mut directories = 12 + 4 * u64::from(font_count) + if version == 0x0002_0000 { 12 } else { 0 };
        // Each font takes at least 6 bytes of the directory, so the file bounds the list.
        let mut fonts = Vec::with_capacity(usize::from(font_count).min(bytes.len().saturating_sub(*at) / 6));
        for _ in 0..font_count {
            let table_count = uint255(bytes, at)?;
            *at += 4;
            let indices = (0..table_count).map(|_| uint255(bytes, at).map(usize::from).filter(|&index| index < count)).collect::<Option<Vec<_>>>()?;
            directories += 12 + 16 * u64::from(table_count);
            fonts.push(indices);
        }
        bytes.get(..*at)?;
        Some((fonts, directories))
    }
}

/// A UIntBase128 value (<https://www.w3.org/TR/WOFF2/#DataTypes>).
fn base128(bytes: &[u8], at: &mut usize) -> Option<u32> {
    let mut value = 0_u32;
    for index in 0..5 {
        let byte = *bytes.get(*at)?;
        *at += 1;
        if (index == 0 && byte == 0x80) || value >> 25 != 0 {
            return None;
        }
        value = value << 7 | u32::from(byte & 127);
        if byte & 128 == 0 {
            return Some(value);
        }
    }
    None
}

fn push_base128(out: &mut Vec<u8>, value: u32) {
    let mut started = false;
    for shift in (0..5).rev() {
        let part = (value >> (7 * shift)) & 127;
        if part != 0 || started || shift == 0 {
            started = true;
            out.push(part as u8 | if shift == 0 { 0 } else { 128 });
        }
    }
}

/// A 255UInt16 value (<https://www.w3.org/TR/WOFF2/#DataTypes>).
fn uint255(bytes: &[u8], at: &mut usize) -> Option<u16> {
    let code = *bytes.get(*at)?;
    *at += 1;
    let next = |at: &mut usize| {
        let byte = *bytes.get(*at)?;
        *at += 1;
        Some(u16::from(byte))
    };
    match code {
        253 => {
            let value = u16_at(bytes, *at)?;
            *at += 2;
            Some(value)
        }
        254 => Some(next(at)? + 506),
        255 => Some(next(at)? + 253),
        value => Some(u16::from(value)),
    }
}

/// The glyph count of a transformed `glyf` table, whether it uses short `loca` offsets, and the
/// most bytes its glyphs rebuild to. A rebuilt glyph has a 12-byte header (contour count, bounds
/// and instruction length) and up to 3 bytes of padding. Each contour takes at least 1 byte of
/// the point-count stream and adds a 2-byte end point. Each point takes a byte of the flag stream
/// and rebuilds to at most a flag and two 2-byte coordinates. Component records and instructions
/// are copied (<https://www.w3.org/TR/WOFF2/#glyf_table_format>).
struct GlyfHeader {
    glyphs: u16,
    short: bool,
    bound: u64,
}

impl GlyfHeader {
    fn read(table: &[u8]) -> Option<Self> {
        let header = table.get(..GLYF_HEADER)?;
        let streams: Vec<u64> = header[8..].as_chunks::<4>().0.iter().map(|size| u64::from(u32::from_be_bytes(*size))).collect();
        if streams.iter().sum::<u64>() + GLYF_HEADER as u64 > table.len() as u64 {
            return None;
        }
        let [_, points, flags, _, components, _, instructions] = streams[..] else {
            return None;
        };
        let glyphs = u16::from_be_bytes([header[4], header[5]]);
        let bound = 15 * u64::from(glyphs) + 2 * points + 5 * flags + components + instructions;
        Some(Self { glyphs, short: header[6..8] == [0, 0], bound })
    }
}

/// The decompressed stream and directory values `wuff` is given.
struct Prepared<'a> {
    data: Vec<&'a [u8]>,
    /// The length each table has in the stream `wuff` is given.
    lengths: Vec<usize>,
    /// The stream offsets of the transformed `glyf` headers whose indexFormat becomes long.
    patches: Vec<usize>,
    flags: Vec<u8>,
    original: Vec<u64>,
    /// The most bytes each table takes in the output.
    output: Vec<u64>,
    /// The transformed `glyf` tables whose `loca` table is rebuilt long, then made short again.
    short: BTreeSet<usize>,
    /// The transformed `hmtx` tables to rebuild once the bound is checked.
    rebuilds: Vec<HmtxRebuild>,
    /// The transformed `hmtx` tables to fill in after `wuff` runs.
    shared: Vec<SharedHmtx>,
    /// The tables left out of the stream `wuff` is given, which [`shorten_loca`] puts back.
    held: BTreeSet<usize>,
}

/// A transformed `hmtx` table of a font that shares a transformed `glyf` table with an earlier
/// font in a collection. `wuff` keeps the glyph bounds of a `glyf` table only while it rebuilds
/// the first font that holds it, so the table is written to `wuff` as zeros of its rebuilt length
/// and filled in from the rebuilt `glyf` and `loca` tables by [`fill_shared_hmtx`].
struct SharedHmtx {
    /// The font's position in the collection.
    font: usize,
    hmtx: usize,
    /// The table in its transformed form.
    transformed: Vec<u8>,
    glyphs: usize,
    metrics: usize,
}

/// A transformed `hmtx` table rebuilt from its font's `glyf` and `loca` tables stored unchanged.
struct HmtxRebuild {
    hmtx: usize,
    glyf: usize,
    loca: usize,
    long: bool,
    glyphs: usize,
    metrics: usize,
}

impl<'a> Prepared<'a> {
    /// Reads the sizes the output tables can take. No table is rebuilt yet.
    fn new(container: &Container<'_>, stream: &'a [u8]) -> Result<Self, Woff2BoundedDecodeError> {
        let tables = &container.tables;
        let data = tables
            .iter()
            .map(|table| stream.get(table.offset..table.offset + table.stored as usize))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(invalid)?;
        let mut prepared = Self {
            lengths: data.iter().map(|data| data.len()).collect(),
            data,
            patches: Vec::new(),
            flags: tables.iter().map(|table| table.flags).collect(),
            original: tables.iter().map(|table| u64::from(table.original)).collect(),
            output: tables.iter().map(|table| u64::from(if table.transformed() { table.original } else { table.stored })).collect(),
            short: BTreeSet::new(),
            rebuilds: Vec::new(),
            shared: Vec::new(),
            held: BTreeSet::new(),
        };
        let mut glyphs = BTreeMap::new();
        for font in &container.fonts {
            prepared.glyf(tables, font, &mut glyphs)?;
        }
        // The tables the fonts before the current one hold, which `wuff` has rebuilt by then.
        let mut earlier = BTreeSet::new();
        for (index, font) in container.fonts.iter().enumerate() {
            prepared.hmtx(tables, index, font, &glyphs, &earlier)?;
            earlier.extend(font.iter().copied());
        }
        Ok(prepared)
    }

    /// Bounds a font's transformed `glyf` table, and switches one with short offsets to long
    /// offsets when its glyphs can pass what short offsets address at `wuff`'s four-byte
    /// alignment. `glyphs` collects the glyph count of each transformed `glyf` table.
    fn glyf(&mut self, tables: &[Entry], font: &[usize], glyphs: &mut BTreeMap<usize, u16>) -> Result<(), Woff2BoundedDecodeError> {
        let find = |tag: &[u8; 4]| font.iter().copied().find(|&index| &tables[index].tag == tag && tables[index].transformed());
        let Some(glyf) = find(b"glyf").filter(|glyf| !glyphs.contains_key(glyf)) else {
            return Ok(());
        };
        let header = GlyfHeader::read(self.data[glyf]).ok_or_else(invalid)?;
        glyphs.insert(glyf, header.glyphs);
        // The output holds the glyph data, so the declared origLength, which a decoder must not
        // reject for a mismatch, is replaced by the bound.
        self.original[glyf] = header.bound;
        self.output[glyf] = header.bound;
        let Some(loca) = find(b"loca").filter(|_| header.short) else {
            return Ok(());
        };
        let entries = u64::from(header.glyphs) + 1;
        // <https://www.w3.org/TR/WOFF2/#conform-mustRejectLoca>
        if self.original[loca] != 2 * entries {
            return Err(invalid());
        }
        if header.bound <= SHORT_GLYF_MAX as u64 {
            return Ok(());
        }
        self.patches.push(tables[glyf].offset + 6);
        self.original[loca] = 4 * entries;
        self.output[loca] = 4 * entries;
        self.short.insert(glyf);
        Ok(())
    }

    /// Bounds a font's transformed `hmtx` table. One whose font stores `glyf` unchanged is
    /// recorded for [`Self::rebuild`], and one whose font shares a transformed `glyf` table with
    /// an earlier font is recorded for [`fill_shared_hmtx`]. Both are written to `wuff`
    /// untransformed. `index` is the font's position, and `earlier` holds the tables of the fonts
    /// before it.
    fn hmtx(
        &mut self,
        tables: &[Entry],
        index: usize,
        font: &[usize],
        glyphs: &BTreeMap<usize, u16>,
        earlier: &BTreeSet<usize>,
    ) -> Result<(), Woff2BoundedDecodeError> {
        let find = |tag: &[u8; 4]| font.iter().copied().find(|&index| &tables[index].tag == tag);
        let (Some(hmtx), Some(glyf)) = (find(b"hmtx"), find(b"glyf")) else {
            return Ok(());
        };
        if self.flags[hmtx] >> 6 != 1 {
            return Ok(());
        }
        let metrics = find(b"hhea").and_then(|hhea| u16_at(self.data[hhea], 34));
        if let Some(&count) = glyphs.get(&glyf) {
            // `wuff` records origLength as the rebuilt table's length, so origLength becomes the
            // length the rebuilt table has.
            if let Some(metrics) = metrics {
                let rebuilt = 2 * u64::from(count) + 2 * u64::from(metrics);
                // An `hmtx` table an earlier font holds is rebuilt with that font.
                if earlier.contains(&glyf) && !earlier.contains(&hmtx) {
                    if metrics == 0 || metrics > count {
                        return Err(invalid());
                    }
                    self.flags[hmtx] &= 63;
                    self.lengths[hmtx] = rebuilt as usize;
                    let transformed = self.data[hmtx].to_vec();
                    self.shared.push(SharedHmtx { font: index, hmtx, transformed, glyphs: usize::from(count), metrics: usize::from(metrics) });
                }
                self.original[hmtx] = rebuilt;
                self.output[hmtx] = rebuilt;
            }
            return Ok(());
        }
        let (Some(loca), Some(head), Some(maxp), Some(metrics)) = (find(b"loca"), find(b"head"), find(b"maxp"), metrics) else {
            return Ok(());
        };
        if [loca, head, maxp, glyf].iter().any(|&index| tables[index].transformed()) {
            return Ok(());
        }
        let long = u16_at(self.data[head], 50).ok_or_else(invalid)? != 0;
        let count = u16_at(self.data[maxp], 4).ok_or_else(invalid)?;
        if metrics == 0 || metrics > count {
            return Err(invalid());
        }
        let size = 2 * usize::from(count) + 2 * usize::from(metrics);
        self.flags[hmtx] &= 63;
        self.original[hmtx] = size as u64;
        self.output[hmtx] = size as u64;
        self.lengths[hmtx] = size;
        self.rebuilds.push(HmtxRebuild { hmtx, glyf, loca, long, glyphs: usize::from(count), metrics: usize::from(metrics) });
        Ok(())
    }

    /// Leaves the tables no step reads out of the stream `wuff` is given when a font has long
    /// offsets for a time and the output can take more than `most` bytes with them. The font with
    /// short offsets can still fit. [`shorten_loca`] puts the tables back.
    fn hold_back(&mut self, container: &Container<'_>, most: u64) {
        if self.short.is_empty() || self.bound(container.directories) <= most {
            return;
        }
        // A table is found in the output by its tag, so nothing is held when a font repeats one.
        let repeats = |font: &Vec<usize>| font.iter().map(|&index| container.tables[index].tag).collect::<BTreeSet<_>>().len() != font.len();
        if container.fonts.iter().any(repeats) {
            return;
        }
        for (index, table) in container.tables.iter().enumerate() {
            // `wuff` copies every table that is not transformed, and reads these two.
            let read = matches!(&table.tag, b"head" | b"hhea");
            if read || table.transformed() || table.stored as usize <= STAND_IN {
                continue;
            }
            self.lengths[index] = STAND_IN;
            self.original[index] = STAND_IN as u64;
            self.output[index] = STAND_IN as u64;
            self.held.insert(index);
        }
    }

    /// Rebuilds the `hmtx` tables [`Self::hmtx`] recorded for [`Self::rebuild`], by table index,
    /// with zeros in place of the ones recorded for [`fill_shared_hmtx`] and of the held tables.
    fn rebuild(&self) -> Result<BTreeMap<usize, Vec<u8>>, Woff2BoundedDecodeError> {
        let mut rebuilt = BTreeMap::new();
        for rebuild in &self.rebuilds {
            let bounds = Bounds { glyf: self.data[rebuild.glyf], loca: self.data[rebuild.loca], long: rebuild.long };
            let table = rebuild_hmtx(self.data[rebuild.hmtx], &bounds, rebuild.glyphs, rebuild.metrics).ok_or_else(invalid)?;
            rebuilt.insert(rebuild.hmtx, table);
        }
        for shared in &self.shared {
            rebuilt.insert(shared.hmtx, vec![0; self.lengths[shared.hmtx]]);
        }
        for &index in &self.held {
            rebuilt.insert(index, vec![0; STAND_IN]);
        }
        Ok(rebuilt)
    }

    /// The most bytes the output can take.
    fn bound(&self, directories: u64) -> u64 {
        self.original
            .iter()
            .zip(&self.output)
            .fold(directories, |sum, (&original, &output)| sum.saturating_add(original.max(output).next_multiple_of(4)))
    }

    /// A container `wuff` reads with these directory values. Its compressed block holds no data:
    /// the stream is handed over directly. The block only makes the container long enough for
    /// the compression ratio `wuff` checks, which [`decode`] checks on the file itself.
    fn container(&self, bytes: &[u8], container: &Container<'_>, bound: u32) -> Option<Vec<u8>> {
        let mut out = bytes.get(..HEADER)?.to_vec();
        for (index, table) in container.tables.iter().enumerate() {
            let flags = self.flags[index];
            out.push(flags);
            if flags & 63 == 63 {
                out.extend_from_slice(&table.tag);
            }
            push_base128(&mut out, u32::try_from(self.original[index]).ok()?);
            if transformed(&table.tag, flags) {
                push_base128(&mut out, u32::try_from(self.lengths[index]).ok()?);
            }
        }
        out.extend_from_slice(container.collection);
        let stream: usize = self.lengths.iter().sum();
        // Half the ratio limit leaves room for the rounding of `wuff`'s f32 division.
        let compressed = stream.div_ceil(MAX_COMPRESSION_RATIO as usize / 2).saturating_sub(out.len());
        out.resize(out.len().checked_add(compressed)?.checked_next_multiple_of(4)?, 0);
        let length = u32::try_from(out.len()).ok()?;
        out[8..12].copy_from_slice(&length.to_be_bytes());
        out[16..20].copy_from_slice(&bound.to_be_bytes());
        out[20..24].copy_from_slice(&u32::try_from(compressed).ok()?.to_be_bytes());
        out[28..48].fill(0);
        Some(out)
    }
}

/// A font's `glyf` and `loca` tables, stored unchanged.
struct Bounds<'a> {
    glyf: &'a [u8],
    loca: &'a [u8],
    long: bool,
}

impl Bounds<'_> {
    /// The xMin of glyph `index`, which is 0 for an empty glyph.
    fn x_min(&self, index: usize) -> Option<i16> {
        let offset = |index: usize| {
            if self.long {
                u32_at(self.loca, 4 * index).map(|offset| offset as usize)
            } else {
                u16_at(self.loca, 2 * index).map(|offset| 2 * usize::from(offset))
            }
        };
        let glyph = self.glyf.get(offset(index)?..offset(index + 1)?)?;
        if glyph.is_empty() {
            return Some(0);
        }
        // A glyph record starts with its contour count and bounds: 10 bytes.
        glyph.get(..10).and_then(|header| u16_at(header, 2)).map(|x_min| x_min as i16)
    }
}

/// An `hmtx` table from its transformed form, with the left side bearings the transform left out
/// taken from the glyph bounds (<https://www.w3.org/TR/WOFF2/#conform-mustReconstructLSBs>).
fn rebuild_hmtx(transformed: &[u8], bounds: &Bounds<'_>, glyphs: usize, metrics: usize) -> Option<Vec<u8>> {
    let flags = *transformed.first()?;
    if flags & 0xfc != 0 || flags & 3 == 0 || metrics == 0 || metrics > glyphs {
        return None;
    }
    let mut at = 1;
    let mut read = || {
        let value = u16_at(transformed, at);
        at += 2;
        value
    };
    let advances = (0..metrics).map(|_| read()).collect::<Option<Vec<_>>>()?;
    let mut bearings = Vec::with_capacity(glyphs);
    for index in 0..glyphs {
        let stored = if index < metrics { flags & 1 == 0 } else { flags & 2 == 0 };
        bearings.push(if stored { read()? } else { bounds.x_min(index)? as u16 });
    }
    if at != transformed.len() {
        return None;
    }
    let mut table = Vec::with_capacity(2 * glyphs + 2 * metrics);
    for (index, bearing) in bearings.iter().enumerate() {
        if let Some(advance) = advances.get(index) {
            table.extend_from_slice(&advance.to_be_bytes());
        }
        table.extend_from_slice(&bearing.to_be_bytes());
    }
    Some(table)
}

/// The highest ratio of decompressed table data to file size `wuff` accepts.
const MAX_COMPRESSION_RATIO: f32 = 100.0;

/// Decodes a WOFF2 file whose header was checked, with `next` the offset of the block after the
/// compressed data, into a font of at most `limit` bytes. With `estimate`, the most bytes the
/// rebuilt font can take is checked against `limit` before the tables are rebuilt.
pub(super) fn decode(bytes: &[u8], next: usize, limit: usize, estimate: bool) -> Result<Vec<u8>, Woff2BoundedDecodeError> {
    let container = Container::parse(bytes, next).ok_or_else(invalid)?;
    if container.stream_size > limit {
        return Err(Woff2BoundedDecodeError::TooLarge);
    }
    if container.stream_size as f32 / bytes.len() as f32 > MAX_COMPRESSION_RATIO {
        return Err(invalid());
    }
    let mut stream = decode_brotli(container.compressed, container.stream_size)?;
    let mut prepared = Prepared::new(&container, &stream)?;
    if estimate && prepared.bound(container.directories) > limit as u64 {
        return Err(Woff2BoundedDecodeError::TooLarge);
    }
    let total = prepared.lengths.iter().try_fold(0_usize, |sum, &length| sum.checked_add(length)).ok_or(Woff2BoundedDecodeError::TooLarge)?;
    if total > limit {
        return Err(Woff2BoundedDecodeError::TooLarge);
    }
    prepared.hold_back(&container, MAX_REBUILT);
    let total = prepared.lengths.iter().sum();
    let bound = prepared.bound(container.directories);
    let rebuilt = prepared.rebuild()?;
    let normalized = prepared.container(bytes, &container, u32::try_from(bound).unwrap_or(u32::MAX)).ok_or_else(invalid)?;
    let short = container.fonts.iter().map(|font| font.iter().any(|index| prepared.short.contains(index))).collect::<Vec<_>>();
    let shared = prepared.shared;
    let held = prepared.held;
    for at in prepared.patches {
        stream.get_mut(at..at + 2).ok_or_else(invalid)?.copy_from_slice(&1_u16.to_be_bytes());
    }
    // The stream is handed over as it is unless a table in it was rebuilt.
    let data = if rebuilt.is_empty() {
        std::mem::take(&mut stream)
    } else {
        let mut data = Vec::with_capacity(total);
        for (index, table) in container.tables.iter().enumerate() {
            match rebuilt.get(&index) {
                Some(rebuilt) => data.extend_from_slice(rebuilt),
                None => data.extend_from_slice(stream.get(table.offset..table.offset + table.stored as usize).ok_or_else(invalid)?),
            }
        }
        data
    };
    let mut data = Some(data);
    #[expect(clippy::disallowed_methods, reason = "`data` is decompressed and within `limit`, and a rebuilt font over 128 MiB is an error")]
    let font = wuff::decompress_woff2_with_custom_brotli(&normalized, &mut |_, size| {
        data.take().filter(|data| data.len() == size).ok_or_else(|| Woff2DecodeError.into())
    })
    .map_err(|_| invalid())?;
    let font = if shared.is_empty() { font } else { fill_shared_hmtx(font, &shared).ok_or_else(invalid)? };
    let font = if short.contains(&true) {
        let held = held_tables(&container, &held, &stream).ok_or_else(invalid)?;
        // With `estimate`, the bound has shown that the font is within the limit.
        shorten_loca(&font, &short, &held, limit).ok_or_else(invalid)?
    } else {
        font
    };
    if font.len() > limit {
        return Err(Woff2BoundedDecodeError::TooLarge);
    }
    Ok(font)
}

/// A table [`Prepared::hold_back`] left out of the stream `wuff` was given.
struct HeldTable<'a> {
    /// The position in the file's font order of a font that holds the table.
    font: usize,
    tag: [u8; 4],
    data: &'a [u8],
}

/// The tables `held` lists by index, once for each font that holds them, with their data from the
/// decompressed `stream`.
fn held_tables<'a>(container: &Container<'_>, held: &BTreeSet<usize>, stream: &'a [u8]) -> Option<Vec<HeldTable<'a>>> {
    let mut tables = Vec::new();
    for (font, indices) in container.fonts.iter().enumerate() {
        for index in indices.iter().filter(|index| held.contains(index)) {
            let table = container.tables.get(*index)?;
            let data = stream.get(table.offset..table.offset.checked_add(table.stored as usize)?)?;
            tables.push(HeldTable { font, tag: table.tag, data });
        }
    }
    Some(tables)
}

/// One table record of an output font.
struct Record {
    /// Where the record starts in the output.
    at: usize,
    tag: [u8; 4],
    offset: usize,
    length: usize,
}

/// The table directory offsets of each font in an SFNT font or collection, and the records of each.
fn directories(font: &[u8]) -> Option<Vec<(usize, Vec<Record>)>> {
    let starts = if font.starts_with(b"ttcf") {
        let count = u32_at(font, 8)? as usize;
        (0..count).map(|index| u32_at(font, 12 + 4 * index).map(|start| start as usize)).collect::<Option<Vec<_>>>()?
    } else {
        vec![0]
    };
    starts
        .into_iter()
        .map(|start| {
            let count = usize::from(u16_at(font, start + 4)?);
            let records = (0..count)
                .map(|index| {
                    let at = start + 12 + 16 * index;
                    let tag = font.get(at..at + 4)?;
                    Some(Record {
                        at,
                        tag: [tag[0], tag[1], tag[2], tag[3]],
                        offset: u32_at(font, at + 8)? as usize,
                        length: u32_at(font, at + 12)? as usize,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some((start, records))
        })
        .collect()
}

/// Packs the glyphs of the fonts `short` marks at two-byte alignment with short `loca` offsets,
/// puts the `held` tables back in place of their stand-ins, lays out the tables again and updates
/// the table records and checksums. A font of more than `limit` bytes is refused before it is
/// copied.
fn shorten_loca(font: &[u8], short: &[bool], held: &[HeldTable<'_>], limit: usize) -> Option<Vec<u8>> {
    let fonts = directories(font)?;
    if fonts.len() != short.len() {
        return None;
    }
    // A table is known by its offset and length: an empty table can share its offset with the
    // table after it.
    let key = |record: &Record| (record.offset, record.length);
    let mut replaced: BTreeMap<(usize, usize), Cow<'_, [u8]>> = BTreeMap::new();
    for table in held {
        let (_, records) = fonts.get(table.font)?;
        let stand_in = records.iter().find(|record| record.tag == table.tag)?;
        replaced.insert(key(stand_in), Cow::Borrowed(table.data));
    }
    for ((_, records), _) in fonts.iter().zip(short).filter(|(_, short)| **short) {
        let find = |tag: &[u8; 4]| records.iter().find(|record| &record.tag == tag);
        let (glyf, loca) = (find(b"glyf")?, find(b"loca")?);
        if replaced.contains_key(&key(glyf)) {
            continue;
        }
        let table = |record: &Record| font.get(record.offset..record.offset.checked_add(record.length)?);
        let (packed, offsets) = short_tables(table(glyf)?, table(loca)?)?;
        replaced.insert(key(glyf), Cow::Owned(packed));
        replaced.insert(key(loca), Cow::Owned(offsets));
    }
    let tables: BTreeSet<(usize, usize)> = fonts.iter().flat_map(|(_, records)| records).map(key).collect();
    let header = fonts.iter().map(|(start, records)| start + 12 + 16 * records.len()).max()?;
    let length = |key: &(usize, usize)| replaced.get(key).map_or(key.1, |data| data.len());
    let size = tables.iter().fold(header, |sum, key| sum.next_multiple_of(4).saturating_add(length(key))).checked_next_multiple_of(4)?;
    if size > limit {
        return None;
    }
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(font.get(..header)?);
    let mut moved = BTreeMap::new();
    for &(offset, length) in &tables {
        out.resize(out.len().next_multiple_of(4), 0);
        let replacement = replaced.get(&(offset, length));
        let data = match replacement {
            Some(data) => data.as_ref(),
            None => font.get(offset..offset.checked_add(length)?)?,
        };
        moved.insert((offset, length), (out.len(), replacement.map(|data| (data.len(), compute_checksum(data)))));
        out.extend_from_slice(data);
    }
    out.resize(out.len().next_multiple_of(4), 0);
    for (_, records) in &fonts {
        for record in records {
            let &(offset, changed) = moved.get(&key(record))?;
            let entry = out.get_mut(record.at + 4..record.at + 16)?;
            if let Some((length, checksum)) = changed {
                entry[..4].copy_from_slice(&checksum.to_be_bytes());
                entry[8..].copy_from_slice(&u32::try_from(length).ok()?.to_be_bytes());
            }
            entry[4..8].copy_from_slice(&u32::try_from(offset).ok()?.to_be_bytes());
        }
    }
    adjust_checksums(&mut out, &fonts)?;
    Some(out)
}

/// Sets the checkSumAdjustment of each font's `head` table from its table directory and table
/// records. A `head` table several fonts share keeps the last font's value, as `wuff` writes it.
fn adjust_checksums(out: &mut [u8], fonts: &[(usize, Vec<Record>)]) -> Option<()> {
    for (start, records) in fonts {
        let Some(head) = records.iter().find(|record| &record.tag == b"head") else {
            continue;
        };
        let directory = out.get(*start..start + 12 + 16 * records.len())?;
        let sum = records.iter().filter_map(|record| u32_at(out, record.at + 4)).fold(compute_checksum(directory), u32::wrapping_add);
        let at = u32_at(out, head.at + 8)? as usize + 8;
        out.get_mut(at..at + 4)?.copy_from_slice(&SFNT_CHECKSUM.wrapping_sub(sum).to_be_bytes());
    }
    Some(())
}

/// Writes the `hmtx` tables [`Prepared::hmtx`] recorded for fonts that share a transformed
/// `glyf` table with an earlier font, with the left side bearings the transform left out taken
/// from the rebuilt `glyf` and `loca` tables, and updates the table records and checksums.
fn fill_shared_hmtx(mut font: Vec<u8>, shared: &[SharedHmtx]) -> Option<Vec<u8>> {
    let fonts = directories(&font)?;
    // The checksum of each rebuilt table, by its offset in the output.
    let mut checksums = BTreeMap::new();
    for entry in shared {
        let (_, records) = fonts.get(entry.font)?;
        let find = |tag: &[u8; 4]| records.iter().find(|record| &record.tag == tag);
        let (glyf, loca, hmtx) = (find(b"glyf")?, find(b"loca")?, find(b"hmtx")?);
        let entries = entry.glyphs + 1;
        let long = match loca.length {
            length if length == 4 * entries => true,
            length if length == 2 * entries => false,
            _ => return None,
        };
        let table = |record: &Record| font.get(record.offset..record.offset.checked_add(record.length)?);
        let bounds = Bounds { glyf: table(glyf)?, loca: table(loca)?, long };
        let rebuilt = rebuild_hmtx(&entry.transformed, &bounds, entry.glyphs, entry.metrics)?;
        if rebuilt.len() != hmtx.length {
            return None;
        }
        font.get_mut(hmtx.offset..hmtx.offset + rebuilt.len())?.copy_from_slice(&rebuilt);
        checksums.insert(hmtx.offset, compute_checksum(&rebuilt));
    }
    for record in fonts.iter().flat_map(|(_, records)| records).filter(|record| &record.tag == b"hmtx") {
        if let Some(checksum) = checksums.get(&record.offset) {
            font.get_mut(record.at + 4..record.at + 8)?.copy_from_slice(&checksum.to_be_bytes());
        }
    }
    adjust_checksums(&mut font, &fonts)?;
    Some(font)
}

/// A `glyf` table packed at two-byte alignment and its short `loca` table, from a `glyf` table
/// with four-byte alignment and its long `loca` table.
fn short_tables(glyf: &[u8], loca: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let (offsets, []) = loca.as_chunks::<4>() else {
        return None;
    };
    let offsets: Vec<usize> = offsets.iter().map(|offset| u32::from_be_bytes(*offset) as usize).collect();
    let mut packed = Vec::with_capacity(glyf.len());
    let mut short = Vec::with_capacity(loca.len() / 2);
    for pair in offsets.windows(2) {
        let glyph = glyf.get(pair[0]..pair[1])?;
        short.extend_from_slice(&u16::try_from(packed.len() / 2).ok()?.to_be_bytes());
        packed.extend_from_slice(glyph.get(..glyph_length(glyph)?)?);
        packed.resize(packed.len().next_multiple_of(2), 0);
    }
    if packed.len() > SHORT_GLYF_MAX || offsets.is_empty() {
        return None;
    }
    short.extend_from_slice(&u16::try_from(packed.len() / 2).ok()?.to_be_bytes());
    Some((packed, short))
}

/// The length of a glyph record without padding
/// (<https://learn.microsoft.com/en-us/typography/opentype/spec/glyf>).
fn glyph_length(glyph: &[u8]) -> Option<usize> {
    if glyph.is_empty() {
        return Some(0);
    }
    let contours = u16_at(glyph, 0)?;
    let length = if contours >= 0x8000 { composite_length(glyph)? } else { simple_length(glyph, usize::from(contours))? };
    (length <= glyph.len()).then_some(length)
}

fn simple_length(glyph: &[u8], contours: usize) -> Option<usize> {
    let instructions = 10 + 2 * contours;
    let points = if contours == 0 { 0 } else { usize::from(u16_at(glyph, instructions - 2)?) + 1 };
    let mut at = instructions + 2 + usize::from(u16_at(glyph, instructions)?);
    let (mut seen, mut coordinates) = (0, 0);
    while seen < points {
        let flag = *glyph.get(at)?;
        at += 1;
        let count = if flag & 8 == 0 {
            1
        } else {
            at += 1;
            usize::from(*glyph.get(at - 1)?) + 1
        };
        let size = |short: u8, same: u8| {
            if flag & short != 0 {
                1
            } else if flag & same != 0 {
                0
            } else {
                2
            }
        };
        coordinates += count * (size(2, 16) + size(4, 32));
        seen += count;
    }
    (seen == points).then_some(at + coordinates)
}

fn composite_length(glyph: &[u8]) -> Option<usize> {
    let mut at = 10;
    let mut instructions = false;
    loop {
        let flags = u16_at(glyph, at)?;
        let arguments = if flags & 1 == 0 { 2 } else { 4 };
        let transform = if flags & 8 != 0 {
            2
        } else if flags & 0x40 != 0 {
            4
        } else if flags & 0x80 != 0 {
            8
        } else {
            0
        };
        at += 4 + arguments + transform;
        instructions |= flags & 0x100 != 0;
        if flags & 0x20 == 0 {
            break;
        }
    }
    if instructions {
        at += 2 + usize::from(u16_at(glyph, at)?);
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use skrifa::raw::TableProvider;
    use skrifa::raw::tables::glyf::Glyph;
    use skrifa::{FontRef, GlyphId, Tag};

    use super::super::{BROTLI_STREAMS, decode_woff2, decode_woff2_bounded};
    use super::*;

    /// A Brotli stream that stores `data` in uncompressed meta-blocks (RFC 7932, section 9.2).
    fn stored_brotli(data: &[u8]) -> Vec<u8> {
        stored_brotli_with_window(data, 0, 1)
    }

    fn stored_brotli_with_window(data: &[u8], header_bits: usize, header_bit_count: usize) -> Vec<u8> {
        let mut bits = Vec::new();
        let mut out = Vec::new();
        let flush = |bits: &mut Vec<bool>, out: &mut Vec<u8>| {
            for byte in bits.chunks(8) {
                out.push(byte.iter().enumerate().fold(0, |value, (index, &bit)| value | u8::from(bit) << index));
            }
            bits.clear();
        };
        let push = |bits: &mut Vec<bool>, value: usize, count: usize| bits.extend((0..count).map(|index| value >> index & 1 == 1));
        push(&mut bits, header_bits, header_bit_count);
        for chunk in data.chunks(1 << 16) {
            push(&mut bits, 0, 1);
            push(&mut bits, 0, 2);
            push(&mut bits, chunk.len() - 1, 16);
            push(&mut bits, 1, 1);
            flush(&mut bits, &mut out);
            out.extend_from_slice(chunk);
        }
        push(&mut bits, 3, 2);
        flush(&mut bits, &mut out);
        out
    }

    /// A table directory entry: flags, original length, transform length and stored data.
    type Table<'a> = (u8, u32, Option<u32>, &'a [u8]);

    fn woff2(tables: &[Table<'_>], compressed: Option<&[u8]>) -> Vec<u8> {
        woff2_fonts(tables, compressed, &[])
    }

    /// A WOFF2 file of `tables`, with a collection directory of `fonts` (the table indices of
    /// each font, each under 253) unless `fonts` is empty.
    fn woff2_fonts(tables: &[Table<'_>], compressed: Option<&[u8]>, fonts: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![0; HEADER];
        out[..4].copy_from_slice(b"wOF2");
        out[4..8].copy_from_slice(if fonts.is_empty() { &[0, 1, 0, 0] } else { b"ttcf" });
        out[12..14].copy_from_slice(&(tables.len() as u16).to_be_bytes());
        out[16..20].copy_from_slice(&1_u32.to_be_bytes());
        let mut stream = Vec::new();
        for (flags, original, transform, data) in tables {
            out.push(*flags);
            push_base128(&mut out, *original);
            if let Some(transform) = transform {
                push_base128(&mut out, *transform);
            }
            stream.extend_from_slice(data);
        }
        if !fonts.is_empty() {
            out.extend_from_slice(&[0, 1, 0, 0, fonts.len() as u8]);
            for font in fonts {
                out.extend_from_slice(&[font.len() as u8, 0, 1, 0, 0]);
                out.extend_from_slice(font);
            }
        }
        let compressed = compressed.map_or_else(|| stored_brotli(&stream), <[u8]>::to_vec);
        out[20..24].copy_from_slice(&(compressed.len() as u32).to_be_bytes());
        out.extend_from_slice(&compressed);
        out.resize(out.len().next_multiple_of(4), 0);
        let length = out.len() as u32;
        out[8..12].copy_from_slice(&length.to_be_bytes());
        out
    }

    fn head(long: bool) -> Vec<u8> {
        let mut head = vec![0; 54];
        head[..4].copy_from_slice(&[0, 1, 0, 0]);
        head[12..16].copy_from_slice(&0x5f0f_3cf5_u32.to_be_bytes());
        head[18..20].copy_from_slice(&1000_u16.to_be_bytes());
        head[50..52].copy_from_slice(&u16::from(long).to_be_bytes());
        head
    }

    fn hhea(metrics: u16) -> Vec<u8> {
        let mut hhea = vec![0; 36];
        hhea[..4].copy_from_slice(&[0, 1, 0, 0]);
        hhea[34..36].copy_from_slice(&metrics.to_be_bytes());
        hhea
    }

    fn maxp(glyphs: u16) -> Vec<u8> {
        let mut maxp = vec![0, 0, 0x50, 0];
        maxp.extend_from_slice(&glyphs.to_be_bytes());
        maxp
    }

    /// A one-point TrueType glyph at (`x`, 2): 17 bytes.
    fn glyph(x: u8) -> Vec<u8> {
        let mut glyph = vec![0, 1];
        for value in [x, 2, x, 2] {
            glyph.extend_from_slice(&i16::from(value).to_be_bytes());
        }
        glyph.extend_from_slice(&[0, 0, 0, 0, 0x37, x, 2]);
        glyph
    }

    /// A font that stores `glyf` and `loca` unchanged beside a transformed `hmtx` table whose
    /// flags leave out both left side bearing arrays.
    fn untransformed_glyf() -> Vec<u8> {
        let mut glyf = glyph(7);
        glyf.resize(20, 0);
        glyf.extend_from_slice(&glyph(3));
        glyf.resize(40, 0);
        let loca: Vec<u8> = [0_u32, 0, 20, 40].iter().flat_map(|offset| offset.to_be_bytes()).collect();
        let hmtx = [3, 0x01, 0xf4, 0x02, 0x58];
        let (head, hhea, maxp) = (head(true), hhea(2), maxp(3));
        woff2(
            &[
                (1, 54, None, &head),
                (2, 36, None, &hhea),
                (0x43, 10, Some(5), &hmtx),
                (4, 6, None, &maxp),
                (0xca, 40, None, &glyf),
                (0xcb, 16, None, &loca),
            ],
            None,
        )
    }

    #[test]
    fn rebuilds_a_transformed_hmtx_beside_an_untransformed_glyf() -> Result<(), Box<dyn std::error::Error>> {
        let font = decode_woff2(&untransformed_glyf())?;
        let font = FontRef::new(&font)?;
        let hmtx = font.hmtx()?;
        let metrics: Vec<_> = (0..3).map(|glyph| (hmtx.advance(GlyphId::new(glyph)), hmtx.side_bearing(GlyphId::new(glyph)))).collect();
        assert_eq!(metrics, [(Some(500), Some(0)), (Some(600), Some(7)), (Some(600), Some(3))]);
        Ok(())
    }

    /// A font with a transformed `glyf` table of `glyphs` one-point glyphs at (1, 1), short `loca`
    /// offsets with the origLength `loca_length` and a transformed `hmtx` table. Each glyph
    /// rebuilds to 17 bytes. The `maxp` entry sits between `glyf` and `loca`.
    fn short_loca(glyphs: u16, loca_length: u32) -> Vec<u8> {
        short_loca_with(glyphs, loca_length, &[])
    }

    /// [`short_loca`] with more tables: the flags and the data of each.
    fn short_loca_with(glyphs: u16, loca_length: u32, more: &[(u8, &[u8])]) -> Vec<u8> {
        let glyf = transformed_glyf(glyphs);
        let (head, hhea, maxp) = (head(false), hhea(1), maxp(glyphs));
        let mut tables: Vec<Table<'_>> = vec![
            (1, 54, None, &head),
            (2, 36, None, &hhea),
            (0x43, 2 * u32::from(glyphs) + 2, Some(3), &[3, 0x01, 0xf4]),
            (10, 0, Some(glyf.len() as u32), &glyf),
            (4, 6, None, &maxp),
            (11, loca_length, Some(0), &[]),
        ];
        tables.extend(more.iter().map(|&(flags, data)| (flags, data.len() as u32, None, data)));
        woff2(&tables, None)
    }

    /// The bytes a table of `font` that takes four bytes can have within the limit.
    fn largest_table(font: &[u8]) -> usize {
        MAX_REBUILT as usize - (font.len() - 4)
    }

    /// Checks that each table record of `face` has the checksum of its data. `head` is left out:
    /// its record leaves out the adjustment.
    fn assert_checksums(face: &FontRef<'_>, tables: usize) {
        let records = face.table_directory.table_records();
        assert_eq!(records.len(), tables);
        for record in records.iter().filter(|record| record.tag() != Tag::new(b"head")) {
            let sum = face.table_data(record.tag()).map(|data| compute_checksum(data.as_bytes()));
            assert_eq!(sum, Some(record.checksum()), "{}", record.tag());
        }
    }

    #[test]
    fn a_font_at_the_size_limit_keeps_its_short_offsets() -> Result<(), Box<dyn std::error::Error>> {
        // With long offsets and four-byte alignment, the font takes about 29 KB more than with
        // short offsets, which is past the limit.
        let glyphs = 7281;
        let file = |sbix: &[u8]| short_loca_with(glyphs, 2 * (u32::from(glyphs) + 1), &[(37, sbix), (12, &[7; 6])]);
        let small = decode_woff2(&file(&[0x5a; 4]))?;
        let mut sbix = vec![0x5a; largest_table(&small)];
        sbix[0] = 1;
        let font = decode_woff2(&file(&sbix))?;
        assert_eq!((font.len(), font.capacity()), (MAX_REBUILT as usize, MAX_REBUILT as usize));
        assert_eq!(compute_checksum(&font), SFNT_CHECKSUM);
        let (face, small) = (FontRef::new(&font)?, FontRef::new(&small)?);
        assert_checksums(&face, 8);
        assert!(face.table_data(Tag::new(b"sbix")).is_some_and(|data| data.as_bytes() == sbix));
        for tag in [b"glyf", b"loca", b"hmtx", b"prep"] {
            let data = |face: &FontRef<'_>| face.table_data(Tag::new(tag)).map(|data| data.as_bytes().to_vec());
            assert!(data(&small).is_some_and(|small| Some(small) == data(&face)), "{}", Tag::new(tag));
        }
        drop(font);

        // Four bytes more are past the limit.
        sbix.extend_from_slice(&[0; 4]);
        assert!(decode_woff2(&file(&sbix)) == Err(Woff2DecodeError));
        Ok(())
    }

    #[test]
    fn a_collection_at_the_size_limit_keeps_the_tables_of_each_font() -> Result<(), Box<dyn std::error::Error>> {
        // Two faces share the glyphs and the sbix table, and each has its own prep table. A third
        // face stores a glyf table unchanged, which takes most of the file.
        let glyphs = 7281;
        let glyf = transformed_glyf(glyphs);
        let (head, hhea, maxp) = (head(false), hhea(1), maxp(glyphs));
        let file = |stored: &[u8]| {
            let tables: [Table<'_>; _] = [
                (1, 54, None, &head),
                (2, 36, None, &hhea),
                (4, 6, None, &maxp),
                (10, 0, Some(glyf.len() as u32), &glyf),
                (11, 2 * (u32::from(glyphs) + 1), Some(0), &[]),
                (37, 9, None, &[3; 9]),
                (12, 8, None, &[1; 8]),
                (12, 8, None, &[2; 8]),
                (0xca, stored.len() as u32, None, stored),
                (0xcb, 16, None, &[4; 16]),
            ];
            woff2_fonts(&tables, None, &[&[0, 1, 2, 3, 4, 5, 6], &[0, 1, 2, 3, 4, 5, 7], &[0, 1, 2, 8, 9]])
        };
        let stored = vec![0x5a; largest_table(&decode_woff2(&file(&[0x5a; 4]))?)];
        let font = decode_woff2(&file(&stored))?;
        assert_eq!(font.len(), MAX_REBUILT as usize);
        for (index, prep) in [(0, [1; 8]), (1, [2; 8])] {
            let face = FontRef::from_index(&font, index)?;
            assert_checksums(&face, 7);
            for (tag, expected) in [(b"sbix", &[3; 9][..]), (b"prep", &prep[..])] {
                assert_eq!(face.table_data(Tag::new(tag)).map(|data| data.as_bytes().to_vec()), Some(expected.to_vec()), "face {index}");
            }
            assert_eq!(face.loca(false)?.len(), usize::from(glyphs), "face {index}");
        }
        let face = FontRef::from_index(&font, 2)?;
        assert_checksums(&face, 5);
        assert!(face.table_data(Tag::new(b"glyf")).is_some_and(|data| data.as_bytes() == stored));
        assert_eq!(face.table_data(Tag::new(b"loca")).map(|data| data.as_bytes().to_vec()), Some(vec![4; 16]));
        Ok(())
    }

    #[test]
    fn only_tables_no_step_reads_are_held_back() -> Result<(), Box<dyn std::error::Error>> {
        let held = |glyphs: u16, more: &[(u8, &[u8])], over: bool| -> Result<Vec<usize>, Box<dyn std::error::Error>> {
            let file = short_loca_with(glyphs, 2 * (u32::from(glyphs) + 1), more);
            let container = Container::parse(&file, file.len()).ok_or("no container")?;
            let stream = decode_brotli(container.compressed, container.stream_size)?;
            let mut prepared = Prepared::new(&container, &stream)?;
            let bound = prepared.bound(container.directories);
            prepared.hold_back(&container, bound - u64::from(over));
            Ok(prepared.held.into_iter().collect())
        };
        // maxp and the added tables, without the one of four bytes: it is as large as its stand-in.
        let more: [(u8, &[u8]); 3] = [(37, &[1; 9]), (12, &[2; 4]), (9, &[3; 5])];
        assert_eq!(held(7281, &more, true)?, [4, 6, 8]);
        // The output fits, or the glyphs never have long offsets.
        let nothing: [usize; 0] = [];
        assert_eq!(held(7281, &more, false)?, nothing);
        assert_eq!(held(1000, &more, true)?, nothing);
        // Two tables of a font have the same tag.
        assert_eq!(held(7281, &[(37, &[1; 9]), (37, &[2; 9])], true)?, nothing);
        Ok(())
    }

    /// A transformed `glyf` table of `glyphs` one-point glyphs at (1, 1) with short `loca`
    /// offsets.
    fn transformed_glyf(glyphs: u16) -> Vec<u8> {
        let count = usize::from(glyphs);
        let bitmap = 4 * count.div_ceil(32);
        let mut glyf = vec![0, 0, 0, 0];
        glyf.extend_from_slice(&glyphs.to_be_bytes());
        glyf.extend_from_slice(&[0, 0]);
        for size in [2 * count, count, count, 2 * count, 0, bitmap, 0] {
            glyf.extend_from_slice(&(size as u32).to_be_bytes());
        }
        glyf.extend(std::iter::repeat_n([0, 1], count).flatten());
        glyf.extend(std::iter::repeat_n(1, count));
        glyf.extend(std::iter::repeat_n(23, count));
        glyf.extend(std::iter::repeat_n(0, 2 * count + bitmap));
        glyf
    }

    #[test]
    fn collection_faces_sharing_a_transformed_glyf_rebuild_their_own_hmtx() -> Result<(), Box<dyn std::error::Error>> {
        // Two faces share the transformed glyf and loca tables, and each has its own transformed
        // hmtx table with one advance and no left side bearings.
        let glyf = transformed_glyf(2);
        let (head, hhea, maxp) = (head(false), hhea(1), maxp(2));
        let file = woff2_fonts(
            &[
                (1, 54, None, &head),
                (2, 36, None, &hhea),
                (4, 6, None, &maxp),
                (10, 0, Some(glyf.len() as u32), &glyf),
                (11, 6, Some(0), &[]),
                (0x43, 6, Some(3), &[3, 0x01, 0xf4]),
                (0x43, 6, Some(3), &[3, 0x02, 0x58]),
            ],
            None,
            &[&[0, 1, 2, 3, 4, 5], &[0, 1, 2, 3, 4, 6]],
        );
        let font = decode_woff2(&file)?;
        for (index, advance) in [(0, 500), (1, 600)] {
            let face = FontRef::from_index(&font, index)?;
            let hmtx = face.hmtx()?;
            let metrics: Vec<_> = (0..2).map(|glyph| (hmtx.advance(GlyphId::new(glyph)), hmtx.side_bearing(GlyphId::new(glyph)))).collect();
            assert_eq!(metrics, [(Some(advance), Some(1)), (Some(advance), Some(1))], "face {index}");
            let record = face.table_directory.table_records().iter().find(|record| record.tag() == Tag::new(b"hmtx")).ok_or("no hmtx record")?;
            let data = face.table_data(record.tag()).ok_or("no hmtx data")?;
            assert_eq!(record.checksum(), compute_checksum(data.as_bytes()), "face {index}");
        }
        assert_eq!(decode_woff2_bounded(&file, 1 << 16)?, font);
        Ok(())
    }

    #[test]
    fn short_loca_glyphs_are_aligned_to_two_bytes() -> Result<(), Box<dyn std::error::Error>> {
        // 7,281 glyphs of 17 bytes take 131,058 bytes at two-byte alignment, which short offsets
        // address, and 145,620 at four-byte alignment, which they do not.
        let glyphs = 7281;
        let loca_length = 2 * (u32::from(glyphs) + 1);
        assert_eq!(decode_woff2(&short_loca(glyphs, loca_length + 2)), Err(Woff2DecodeError));
        let font = decode_woff2(&short_loca(glyphs, loca_length))?;
        let font = FontRef::new(&font)?;
        let (glyf, loca) = (font.glyf()?, font.loca(false)?);
        assert_eq!(glyf.offset_data().len(), 18 * usize::from(glyphs));
        for index in [0, u32::from(glyphs) - 1] {
            let Some(Glyph::Simple(glyph)) = loca.get_glyf(GlyphId::new(index), &glyf)? else {
                panic!("glyph {index} is not a simple glyph");
            };
            assert_eq!((glyph.x_min(), glyph.y_min(), glyph.num_points()), (1, 1, 1));
        }
        Ok(())
    }

    #[test]
    fn brotli_large_window_extension_is_refused() {
        let payload = b"font";
        let normal = stored_brotli(payload);
        let max_standard = stored_brotli_with_window(payload, 0b1111, 4);
        assert_eq!(decode_brotli(&normal, payload.len()).as_deref(), Ok(payload.as_slice()));
        assert_eq!(decode_brotli(&max_standard, payload.len()).as_deref(), Ok(payload.as_slice()));
        for window in [24_usize, 25] {
            // The extension marker takes one byte, followed by the six-bit window value.
            let extended = stored_brotli_with_window(payload, 0x11 | (window << 8), 14);
            assert_eq!(decode_brotli(&extended, payload.len()), Err(Woff2DecodeError), "a window of {window} bits");
        }
    }

    #[test]
    fn the_limit_applies_before_the_stream_is_decompressed() {
        let table = [0; 1000];
        let damaged = woff2(&[(7, 1000, None, &table)], Some(&[0xff; 8]));
        assert_eq!(decode_woff2_bounded(&damaged, 999), Err(Woff2BoundedDecodeError::TooLarge));
        assert_eq!(decode_woff2_bounded(&damaged, 4096), Err(invalid()));
    }

    /// Every reader of a WOFF2 file refuses a declared size past a limit before it allocates the output or decompresses the
    /// stream. The streams are damaged, so a size within the limits costs one attempt that fails.
    #[test]
    fn no_reader_decompresses_a_stream_past_a_limit() {
        type Fails = fn(&[u8]) -> bool;
        let readers: &[(&str, Fails)] = &[
            ("decode_woff2", |file| decode_woff2(file).is_err()),
            ("decode_woff2_bounded", |file| decode_woff2_bounded(file, usize::MAX).is_err()),
            ("preflight_font", |file| crate::preflight_font(file).is_err()),
            ("inspect_font", |file| crate::inspect_font(file).is_err()),
            ("font_character_coverage", |file| crate::font_character_coverage(file, 0, usize::MAX).is_err()),
            #[cfg(not(target_arch = "wasm32"))]
            ("a preview", |file| crate::preview::decode(file).is_err()),
        ];
        let streams = |read: Fails, file: &[u8]| {
            let before = BROTLI_STREAMS.get();
            assert!(read(file));
            BROTLI_STREAMS.get() - before
        };
        let declaring = |size: usize, stored: usize| woff2(&[(7, size as u32, None, &[])], Some(&vec![0xff; stored]));

        // 100 times the size of the file. Both sizes take two bytes in the directory.
        let ratio = 100 * declaring(6000, 8).len();
        // 128 MiB, declared by a file that is large enough for the ratio.
        let most = 128 << 20;
        for &(name, read) in readers {
            for (limit, stored) in [(ratio, 8), (most, 1_400_000)] {
                assert_eq!(streams(read, &declaring(limit, stored)), 1, "{name} at {limit}");
                assert_eq!(streams(read, &declaring(limit + 1, stored)), 0, "{name} past {limit}");
            }
        }

        // The limit of the caller.
        let file = declaring(1000, 8);
        assert_eq!(streams(|file| decode_woff2_bounded(file, 1000).is_err(), &file), 1);
        assert_eq!(streams(|file| decode_woff2_bounded(file, 999).is_err(), &file), 0);
        assert_eq!(streams(|file| crate::font_character_coverage(file, 0, 1000).is_err(), &file), 1);
        assert_eq!(streams(|file| crate::font_character_coverage(file, 0, 999).is_err(), &file), 0);
    }

    #[test]
    fn the_limit_covers_rebuilt_tables() -> Result<(), Box<dyn std::error::Error>> {
        let file = untransformed_glyf();
        let font = decode_woff2(&file)?;
        assert_eq!(decode_woff2_bounded(&file, font.len())?, font);
        assert_eq!(decode_woff2_bounded(&file, font.len() - 1), Err(Woff2BoundedDecodeError::TooLarge));
        // The transformed glyf table is under 45 KB, and its glyphs can rebuild to more than 100 KB.
        let file = short_loca(7281, 2 * 7282);
        assert!(file.len() < 50_000);
        assert_eq!(decode_woff2_bounded(&file, 100_000), Err(Woff2BoundedDecodeError::TooLarge));
        assert!(decode_woff2_bounded(&file, 1 << 20).is_ok());
        // 1,000 glyphs fit short offsets at four-byte alignment, so the bound keeps the 2,002-byte
        // short loca table: 26,216 bytes in all, where long offsets would make it 28,216.
        let font = decode_woff2_bounded(&short_loca(1000, 2002), 27_000)?;
        let font = FontRef::new(&font)?;
        assert_eq!(font.loca(false)?.len(), 1000);
        Ok(())
    }

    #[test]
    fn base128_round_trips() {
        for value in [0, 1, 127, 128, 16_383, 16_384, u32::MAX] {
            let mut bytes = Vec::new();
            push_base128(&mut bytes, value);
            assert_eq!(base128(&bytes, &mut 0), Some(value));
        }
    }
}
