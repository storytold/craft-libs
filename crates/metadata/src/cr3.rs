//! Canon CR3: the ISO base media file container (ISO/IEC 14496-12 box structure; CR3 layout from Laurent
//! Clévy's public CR3 format notes, confirmed black-box on EOS R6 Mark III files).
//!
//! - `ftyp` with major brand `crx `.
//! - `moov` holds a Canon `uuid` box (85c0b687-820f-11e0-8111-f4ce462b6a48) whose children are `CMT1` (a TIFF
//!   stream: IFD0), `CMT2` (TIFF: the Exif IFD), `CMT3` (TIFF: the Canon maker note), `CMT4` (TIFF: GPS) and the
//!   `THMB` thumbnail, then one `trak` per stream: a full-size JPEG, a reduced raw, the full raw (`CRAW` sample
//!   entries; raws carry a `CMP1` coding header) and timed metadata (`CTMD`).
//! - A top-level `uuid` box with the XMP uuid (be7acfcb-97a9-42e8-9c71-999491e3afac, XMP spec part 3) holds the
//!   XMP packet.
//!
//! Every size and offset is checked against the buffer; nesting and box counts are bounded.

/// A track's sample-entry kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cr3TrackKind {
    /// `CRAW` with a `JPEG` child: the full-size JPEG.
    Jpeg,
    /// `CRAW` raw image: dimensions and the `CMP1` coding header (byte range in the file).
    Raw {
        width: u16,
        height: u16,
        cmp1: Option<(usize, usize)>,
        /// `CDI1/IAD1` image-area descriptor (byte range in the file).
        iad1: Option<(usize, usize)>,
    },
    /// Anything else (`CTMD` timed metadata, unknown entries).
    Other([u8; 4]),
}

/// One track's single sample: where it is in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cr3Track {
    pub kind: Cr3TrackKind,
    /// Byte offset and length of the sample (the first one) in the file, when the tables give them.
    pub data: Option<(usize, usize)>,
}

/// Canon's `CMP1` image coding descriptor, separate from the encoded track sample.
///
/// Parsed from the payload (after the eight-byte box header). Geometry is the full sensor mosaic,
/// including optically masked borders. Unsupported encoding modes are retained for the decoder to
/// report explicitly, rather than confused with the full-size embedded JPEG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cr3Compression {
    pub version: u16,
    pub width: u32,
    pub height: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    pub bit_depth: u8,
    pub planes: u8,
    /// 0 = RGGB, 1 = GRBG, 2 = GBRG, 3 = BGGR.
    pub cfa_pattern: u8,
    pub encoding: u8,
    pub levels: u8,
    pub tile_flags: u8,
    /// Number of bytes at the start of the sample before its entropy-coded data.
    pub header_size: u32,
    pub median_bit_depth: Option<u8>,
}

impl Cr3Compression {
    /// Read the public `CMP1` field layout. Truncated or impossible descriptors return `None`.
    pub fn parse(payload: &[u8]) -> Option<Self> {
        // The first word is reserved in the public notes; real files use FF00, although older
        // descriptions guessed FFFF. It is not a reliable format signature.
        let header_len = usize::from(be16(payload, 2)?).checked_add(4)?;
        if header_len < 52 || header_len > payload.len() {
            return None;
        }
        let packed = *payload.get(25)?;
        let coding = *payload.get(26)?;
        let mut out = Self {
            version: be16(payload, 4)?,
            width: be32(payload, 8)?,
            height: be32(payload, 12)?,
            tile_width: be32(payload, 16)?,
            tile_height: be32(payload, 20)?,
            bit_depth: *payload.get(24)?,
            planes: packed >> 4,
            cfa_pattern: packed & 15,
            encoding: coding >> 4,
            levels: coding & 15,
            tile_flags: *payload.get(27)?,
            header_size: be32(payload, 28)?,
            median_bit_depth: None,
        };
        if out.width == 0
            || out.height == 0
            || out.tile_width == 0
            || out.tile_height == 0
            || out.tile_width > out.width
            || out.tile_height > out.height
            || !(1..=16).contains(&out.bit_depth)
            || !(1..=4).contains(&out.planes)
            || (out.planes > 1 && out.cfa_pattern > 3)
            || out.header_size == 0
        {
            return None;
        }
        if payload.get(32).is_some_and(|flags| flags & 0x80 != 0) {
            // Extended CMP1: a four-byte length, flags, reserved bytes and six words. The optional
            // median precision is used by type-3 burst encodings, not ordinary Bayer raw/craw.
            let extension_len = usize::try_from(be32(payload, 52)?).ok()?;
            let extension_end = 52usize.checked_add(extension_len)?;
            if extension_len < 32 || extension_end > payload.len() {
                return None;
            }
            if payload.get(56).is_some_and(|flags| flags & 0x40 != 0) {
                let precision = *payload.get(84).filter(|_| extension_end > 84)?;
                if !(1..=16).contains(&precision) {
                    return None;
                }
                out.median_bit_depth = Some(precision);
            }
        }
        Some(out)
    }
}

/// `IAD1` geometry. Coordinates are inclusive sensor offsets: `[left, top, right, bottom]`.
/// A full raw descriptor distinguishes valid sensor pixels from the recommended final crop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cr3ImageArea {
    pub width: u16,
    pub height: u16,
    pub crop: [u16; 4],
    pub active: Option<[u16; 4]>,
    pub masked_left: [u16; 4],
    pub masked_top: Option<[u16; 4]>,
}

impl Cr3ImageArea {
    pub fn parse(payload: &[u8]) -> Option<Self> {
        let bounds = |at: usize| Some([be16(payload, at)?, be16(payload, at + 2)?, be16(payload, at + 4)?, be16(payload, at + 6)?]);
        let width = be16(payload, 4)?;
        let height = be16(payload, 6)?;
        if width == 0 || height == 0 {
            return None;
        }
        let full = be16(payload, 10)? == 2;
        Some(Self {
            width,
            height,
            crop: bounds(16)?,
            masked_left: bounds(24)?,
            masked_top: if full { Some(bounds(32)?) } else { None },
            active: if full { Some(bounds(40)?) } else { None },
        })
    }
}

impl Cr3Track {
    /// Decode this track's image coding descriptor without reading its pixel data.
    pub fn compression(&self, bytes: &[u8]) -> Option<Cr3Compression> {
        Cr3Compression::parse(self.compression_bytes(bytes)?)
    }

    /// Whether this track's CMP1 descriptor sets the extension flag.
    pub fn has_extended_compression(&self, bytes: &[u8]) -> bool {
        self.compression_bytes(bytes).and_then(|payload| payload.get(32)).is_some_and(|flags| flags & 0x80 != 0)
    }

    fn compression_bytes<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        let Cr3TrackKind::Raw { cmp1: Some((at, len)), .. } = self.kind else { return None };
        bytes.get(at..at.checked_add(len)?)
    }

    /// Number of samples when this raw track's size and chunk tables agree.
    /// This is independent of how many samples the parser exposes.
    pub fn raw_sample_count(&self, bytes: &[u8]) -> Option<u32> {
        if !is_cr3(bytes) || self.data.is_none() || self.compression_bytes(bytes).is_none() {
            return None;
        }
        let mut budget = MAX_BOXES;
        for movie in boxes(bytes, 0, bytes.len(), &mut budget).into_iter().filter(|b| &b.kind == b"moov") {
            for track in boxes(bytes, movie.body, movie.end, &mut budget).into_iter().filter(|b| &b.kind == b"trak") {
                if let Some((parsed, tables)) = trak(bytes, &track, &mut budget)
                    && &parsed == self
                {
                    return tables?.sample_count();
                }
            }
        }
        None
    }

    pub fn image_area(&self, bytes: &[u8]) -> Option<Cr3ImageArea> {
        let Cr3TrackKind::Raw { iad1: Some((at, len)), .. } = self.kind else { return None };
        Cr3ImageArea::parse(bytes.get(at..at.checked_add(len)?)?)
    }
}

/// The parts of a CR3 file that are read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cr3<'a> {
    /// `CMT1`…`CMT4` (index 0…3).
    pub cmt: [Option<&'a [u8]>; 4],
    pub thumbnail: Option<&'a [u8]>,
    pub xmp: Option<&'a [u8]>,
    pub tracks: Vec<Cr3Track>,
}

/// One independent TIFF block from Canon timed metadata. Its offsets remain relative to this block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cr3TimedExif<'a> {
    /// CTMD record type (7, 8 or 9).
    pub record_type: u16,
    /// Exif IFD (`0x8769`) or Canon maker note (`0x927c`).
    pub tag: u32,
    pub data: &'a [u8],
}

impl Cr3<'_> {
    /// Read TIFF blocks in the first samples of CTMD tracks. As-shot white balance and sensor
    /// levels often live here rather than in the static `CMT3` maker note. Both record layers use
    /// little-endian byte lengths; TIFF blocks retain their own byte order and offset origin.
    pub fn timed_exif<'a>(&self, bytes: &'a [u8]) -> Vec<Cr3TimedExif<'a>> {
        let mut out = Vec::new();
        let mut budget = MAX_BOXES;
        for track in &self.tracks {
            if track.kind != Cr3TrackKind::Other(*b"CTMD") {
                continue;
            }
            let Some(sample) = track.data.and_then(|(at, len)| at.checked_add(len).and_then(|end| bytes.get(at..end))) else { continue };
            let mut at = 0usize;
            while budget > 0 {
                budget -= 1;
                let Some(len) = le32(sample, at).and_then(|v| usize::try_from(v).ok()) else { break };
                let Some(end) = at.checked_add(len).filter(|&end| len >= 12 && end <= sample.len()) else { break };
                let Some(record) = sample.get(at..end) else { break };
                let Some(kind) = le16(record, 4) else { break };
                if matches!(kind, 7..=9) {
                    let mut item_at = 12usize;
                    while budget > 0 {
                        budget -= 1;
                        let Some(item_len) = le32(record, item_at).and_then(|v| usize::try_from(v).ok()) else { break };
                        let Some(item_end) = item_at.checked_add(item_len).filter(|&end| item_len >= 8 && end <= record.len()) else { break };
                        let Some(item) = record.get(item_at..item_end) else { break };
                        if let Some(tag @ (0x8769 | 0x927c)) = le32(item, 4)
                            && let Some(data) = item.get(8..)
                        {
                            out.push(Cr3TimedExif { record_type: kind, tag, data });
                        }
                        item_at = item_end;
                    }
                }
                at = end;
            }
        }
        out
    }
}

pub(crate) const CANON_UUID: [u8; 16] = [0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a, 0x48];
/// The `uuid` of the top-level box holding the XMP packet.
pub const XMP_UUID: [u8; 16] = [0xbe, 0x7a, 0xcf, 0xcb, 0x97, 0xa9, 0x42, 0xe8, 0x9c, 0x71, 0x99, 0x94, 0x91, 0xe3, 0xaf, 0xac];
const MAX_DEPTH: usize = 12;
pub(crate) const MAX_BOXES: usize = 4096;
/// A `VisualSampleEntry` (78 bytes after the box header) plus 4 bytes Canon adds before the child boxes.
const CRAW_CHILDREN_AT: usize = 82;

/// Does this look like a CR3 file (`ftyp` box with major brand `crx `)?
pub fn is_cr3(bytes: &[u8]) -> bool {
    bytes.get(4..12) == Some(b"ftypcrx ".as_slice())
}

/// Parse a CR3 file's boxes; `None` when it is not a CR3 file. Of the top-level boxes only `moov`
/// and the XMP `uuid` are read (a reader of a sparse file relies on it to skip the others).
pub fn parse_cr3(bytes: &[u8]) -> Option<Cr3<'_>> {
    if !is_cr3(bytes) {
        return None;
    }
    let mut out = Cr3::default();
    let mut budget = MAX_BOXES;
    for b in boxes(bytes, 0, bytes.len(), &mut budget) {
        match &b.kind {
            b"moov" => moov(bytes, &b, &mut out, &mut budget),
            b"uuid" if b.uuid == Some(XMP_UUID) => out.xmp = bytes.get(b.body..b.end),
            _ => {}
        }
    }
    Some(out)
}

pub(crate) struct BoxRef {
    pub(crate) kind: [u8; 4],
    /// Start of the payload (after the header and, for `uuid`, the 16-byte uuid).
    pub(crate) body: usize,
    pub(crate) end: usize,
    pub(crate) uuid: Option<[u8; 16]>,
}

/// The boxes directly inside `[from, to)`; stops at the first malformed header.
pub(crate) fn boxes(bytes: &[u8], from: usize, to: usize, budget: &mut usize) -> Vec<BoxRef> {
    let mut out = Vec::new();
    let mut at = from;
    let to = to.min(bytes.len());
    while at.saturating_add(8) <= to && *budget > 0 {
        *budget -= 1;
        let (Some(size), Some(kind)) = (be32(bytes, at), bytes.get(at + 4..at + 8)) else { break };
        let mut kind4 = [0u8; 4];
        kind4.copy_from_slice(kind);
        let (len, mut hdr) = match size {
            0 => (to - at, 8),
            1 => match be64(bytes, at + 8).and_then(|v| usize::try_from(v).ok()) {
                Some(l) => (l, 16),
                None => break,
            },
            n => (n as usize, 8),
        };
        let Some(end) = at.checked_add(len).filter(|&e| e <= to && len >= hdr) else { break };
        let mut uuid = None;
        if &kind4 == b"uuid" {
            let Some(u) = bytes.get(at + hdr..at + hdr + 16).filter(|_| at + hdr + 16 <= end) else { break };
            let mut a = [0u8; 16];
            a.copy_from_slice(u);
            uuid = Some(a);
            hdr += 16;
        }
        out.push(BoxRef { kind: kind4, body: at + hdr, end, uuid });
        at = end;
    }
    out
}

/// Walk every box in `[from, to)`, refusing a malformed header, a box outside the range, or a
/// walk that runs out of box budget instead of stopping early.
pub(crate) fn checked_boxes(bytes: &[u8], from: usize, to: usize, budget: &mut usize) -> Result<Vec<BoxRef>, &'static str> {
    if from > to || to > bytes.len() {
        return Err("box range is outside the file");
    }
    let mut out = Vec::new();
    let mut at = from;
    while at < to {
        if at.checked_add(8).is_none_or(|end| end > to) {
            return Err("truncated box header");
        }
        if *budget == 0 {
            return Err("box count limit exceeded");
        }
        *budget -= 1;
        let size = be32(bytes, at).ok_or("truncated box header")?;
        let kind = bytes.get(at + 4..at + 8).ok_or("truncated box header")?;
        let mut kind4 = [0u8; 4];
        kind4.copy_from_slice(kind);
        let (len, mut hdr) = match size {
            0 => (to - at, 8usize),
            1 => {
                let len = be64(bytes, at + 8).and_then(|v| usize::try_from(v).ok()).ok_or("truncated 64-bit box size")?;
                (len, 16usize)
            }
            n => (n as usize, 8usize),
        };
        if len < hdr {
            return Err("box is smaller than its header");
        }
        let end = at.checked_add(len).filter(|&end| end <= to).ok_or("box extends past its container")?;
        let mut uuid = None;
        if &kind4 == b"uuid" {
            let start = at.checked_add(hdr).ok_or("box offset overflow")?;
            let stop = start.checked_add(16).filter(|&stop| stop <= end).ok_or("truncated uuid box")?;
            let u = bytes.get(start..stop).ok_or("truncated uuid box")?;
            let mut a = [0u8; 16];
            a.copy_from_slice(u);
            uuid = Some(a);
            hdr += 16;
        }
        out.push(BoxRef { kind: kind4, body: at + hdr, end, uuid });
        at = end;
    }
    Ok(out)
}

fn moov<'a>(bytes: &'a [u8], m: &BoxRef, out: &mut Cr3<'a>, budget: &mut usize) {
    for b in boxes(bytes, m.body, m.end, budget) {
        match &b.kind {
            b"uuid" if b.uuid == Some(CANON_UUID) => {
                for c in boxes(bytes, b.body, b.end, budget) {
                    let slot = match &c.kind {
                        b"CMT1" => 0,
                        b"CMT2" => 1,
                        b"CMT3" => 2,
                        b"CMT4" => 3,
                        b"THMB" => {
                            out.thumbnail = bytes.get(c.body..c.end);
                            continue;
                        }
                        _ => continue,
                    };
                    // a damaged CMTn gives way to a later readable one; the first readable one stays
                    let readable = |b: Option<&[u8]>| b.is_some_and(|b| craft_tiff::Tiff::parse(b).is_ok());
                    let body = bytes.get(c.body..c.end);
                    if let Some(kept) = out.cmt.get_mut(slot)
                        && !readable(*kept)
                        && (kept.is_none() || readable(body))
                    {
                        *kept = body;
                    }
                }
            }
            b"trak" => {
                if let Some((t, _)) = trak(bytes, &b, budget) {
                    out.tracks.push(t);
                }
            }
            _ => {}
        }
    }
}

struct SampleTables<'a> {
    sizes: u32,
    chunks: u32,
    mapping: &'a [u8],
}

impl SampleTables<'_> {
    fn sample_count(&self) -> Option<u32> {
        let (mut first_chunk, mut samples_per_chunk) = (0, 0);
        let mut total = 0u64;
        for entry in self.mapping.as_chunks::<12>().0 {
            let chunk = be32(entry, 0)?;
            let samples = be32(entry, 4)?;
            if chunk <= first_chunk || chunk > self.chunks || samples == 0 || be32(entry, 8)? == 0 {
                return None;
            }
            total += u64::from(chunk - first_chunk) * u64::from(samples_per_chunk);
            (first_chunk, samples_per_chunk) = (chunk, samples);
        }
        total += (u64::from(self.chunks - first_chunk) + 1) * u64::from(samples_per_chunk);
        (total == u64::from(self.sizes)).then_some(self.sizes)
    }
}

/// Descend `trak` → `mdia` → `minf` → `stbl` and read its sample entry and first sample's location.
fn trak<'a>(bytes: &'a [u8], t: &BoxRef, budget: &mut usize) -> Option<(Cr3Track, Option<SampleTables<'a>>)> {
    let mut stbl = None;
    let mut unique_tables = true;
    let mut stack = vec![(t.body, t.end, 0usize)];
    while let Some((from, to, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            continue;
        }
        for b in boxes(bytes, from, to, budget) {
            match &b.kind {
                b"mdia" | b"minf" => stack.push((b.body, b.end, depth + 1)),
                b"stbl" => unique_tables &= stbl.replace(b).is_none(),
                _ => {}
            }
        }
    }
    let stbl = stbl?;
    let (mut kind, mut mapping, mut sizes, mut offsets) = (None, None, None, None);
    let children = boxes(bytes, stbl.body, stbl.end, budget);
    unique_tables &= children.last().is_some_and(|b| b.end == stbl.end);
    for b in children {
        let body = bytes.get(b.body..b.end)?;
        let table = match &b.kind {
            // full box: version/flags, entry count, entries
            b"stsd" if be32(body, 4)? > 0 => {
                kind = boxes(bytes, b.body + 8, b.end, budget).first().and_then(|e| sample_entry(bytes, e, budget, false).ok());
                continue;
            }
            b"stsc" => &mut mapping,
            b"stsz" => &mut sizes,
            b"co64" | b"stco" => &mut offsets,
            _ => continue,
        };
        unique_tables &= table.replace((b.kind, body)).is_none();
    }

    // Malformed tables can deny sample access without hiding the track's identity
    // and accidentally causing the raw decoder to select a reduced image.
    let sample = (|| {
        let (_, mapping) = mapping?;
        let (_, sizes) = sizes?;
        let (offset_kind, offsets) = offsets?;
        let entries = be32(mapping, 4)? as usize;
        if be32(mapping, 0)? != 0 || entries == 0 || entries > mapping.len().saturating_sub(8) / 12 {
            return None;
        }
        let mapping = mapping.get(8..8 + entries * 12)?;
        let count = be32(sizes, 8)?;
        // Chunk 1 must use the first sample description, which is what we parsed.
        if be32(mapping, 0)? != 1 || be32(mapping, 8)? != 1 || !(1..=count).contains(&be32(mapping, 4)?) {
            return None;
        }
        let size = match be32(sizes, 4)? {
            0 if count as usize <= sizes.len().saturating_sub(12) / 4 => be32(sizes, 12)?,
            n if n > 0 && u64::from(n) * u64::from(count) <= bytes.len() as u64 => n,
            _ => return None,
        } as usize;
        let chunks = be32(offsets, 4)?;
        let stride = if &offset_kind == b"co64" { 8 } else { 4 };
        if chunks == 0 || chunks as usize > offsets.len().saturating_sub(8) / stride {
            return None;
        }
        let offset = if stride == 8 { usize::try_from(be64(offsets, 8)?).ok()? } else { be32(offsets, 8)? as usize };
        if offset.checked_add(size)? > bytes.len() {
            return None;
        }
        let tables = (unique_tables && be32(sizes, 0)? == 0 && be32(offsets, 0)? == 0).then_some(SampleTables { sizes: count, chunks, mapping });
        Some(((offset, size), tables))
    })();
    let (data, tables) = sample.map_or((None, None), |(data, tables)| (Some(data), tables));
    Some((Cr3Track { kind: kind?, data }, tables))
}

fn sample_entry(bytes: &[u8], e: &BoxRef, budget: &mut usize, strict: bool) -> Result<Cr3TrackKind, &'static str> {
    if &e.kind != b"CRAW" {
        return Ok(Cr3TrackKind::Other(e.kind));
    }
    if strict && e.end.saturating_sub(e.body) < CRAW_CHILDREN_AT {
        return Err("truncated CRAW sample entry");
    }
    let Some(body) = bytes.get(e.body..e.end) else { return Ok(Cr3TrackKind::Other(e.kind)) };
    let (Some(width), Some(height)) = (be16(body, 24), be16(body, 26)) else {
        return Ok(Cr3TrackKind::Other(e.kind));
    };
    let children = |from, to, budget: &mut usize| {
        if strict { checked_boxes(bytes, from, to, budget) } else { Ok(boxes(bytes, from, to, budget)) }
    };
    let (mut cmp1, mut iad1, mut rendered) = (None, None, None);
    let mut codecs = 0usize;
    for c in children(e.body.saturating_add(CRAW_CHILDREN_AT), e.end, budget)? {
        codecs += usize::from(matches!(&c.kind, b"JPEG" | b"HEVC" | b"CMP1"));
        match &c.kind {
            b"JPEG" => rendered = Some(Cr3TrackKind::Jpeg),
            // HDR-capable cameras also put an HEVC preview in a CRAW entry,
            // often with the same displayed dimensions as the main raw track.
            b"HEVC" => rendered = Some(Cr3TrackKind::Other(c.kind)),
            b"CMP1" => cmp1 = Some((c.body, c.end - c.body)),
            b"CDI1" => {
                for area in children(c.body.saturating_add(4), c.end, budget)? {
                    if &area.kind == b"IAD1" {
                        iad1 = Some((area.body, area.end - area.body));
                    }
                }
            }
            _ => {}
        }
    }
    if strict && codecs > 1 {
        return Err("ambiguous CRAW sample entry codec");
    }
    // A present, malformed CMP1 must remain a raw descriptor so its corruption
    // is reported. Only an explicitly identified rendered codec can establish
    // that a CRAW entry without CMP1 is a preview rather than a broken raw.
    if cmp1.is_none()
        && let Some(kind) = rendered
    {
        return Ok(kind);
    }
    Ok(Cr3TrackKind::Raw { width, height, cmp1, iad1 })
}

/// Every sample byte range of a `trak` box, strictly, for complete metadata inventories.
/// Returns the track kind and all samples in order; malformed or partially mapped sample tables
/// are refused instead of exposing only the first sample.
const MAX_TRACK_SAMPLES: usize = 1 << 18;

pub(crate) struct Cr3TrackSamples {
    pub kind: Cr3TrackKind,
    pub samples: Vec<(usize, usize)>,
}

/// The size of a full box body holding `count` entries of `entry` bytes; `None` when it overflows.
fn table_len(count: usize, entry: usize) -> Option<usize> {
    count.checked_mul(entry)?.checked_add(8)
}

pub(crate) fn trak_samples(bytes: &[u8], t: &BoxRef, budget: &mut usize) -> Result<Cr3TrackSamples, &'static str> {
    let mut stbl = None;
    let mut stack = vec![(t.body, t.end, 0usize)];
    while let Some((from, to, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err("track nesting depth exceeded");
        }
        for b in checked_boxes(bytes, from, to, budget)? {
            if &b.kind == b"mdia" || &b.kind == b"minf" {
                stack.push((b.body, b.end, depth + 1));
            } else if &b.kind == b"stbl" && stbl.replace(b).is_some() {
                return Err("track has multiple sample tables");
            }
        }
    }
    let stbl = stbl.ok_or("track has no sample table")?;
    let (mut kind, mut sizes, mut constant_size, mut sample_count, mut chunk_offsets, mut stsc) = (None, None, None, None, None, None);
    for b in checked_boxes(bytes, stbl.body, stbl.end, budget)? {
        let body = bytes.get(b.body..b.end).ok_or("truncated track box")?;
        // Choosing one of two tables could hide the samples the other one describes.
        let repeated = match &b.kind {
            b"stsd" => kind.is_some(),
            b"stsc" => stsc.is_some(),
            b"stsz" => sample_count.is_some(),
            b"stco" | b"co64" => chunk_offsets.is_some(),
            _ => false,
        };
        if repeated {
            return Err("track repeats a sample table");
        }
        match &b.kind {
            b"stsd" => {
                if be32(body, 0).ok_or("truncated stsd")? != 0 || be32(body, 4).ok_or("truncated stsd")? != 1 {
                    return Err("unsupported track sample description table");
                }
                let entries = checked_boxes(bytes, b.body.checked_add(8).ok_or("stsd overflow")?, b.end, budget)?;
                let entry = entries.first().ok_or("track stsd has no sample entry")?;
                if entries.len() != 1 {
                    return Err("track sample description must have one entry");
                }
                kind = Some(sample_entry(bytes, entry, budget, true)?);
            }
            b"stsc" => {
                let count = be32(body, 4).ok_or("truncated stsc")? as usize;
                if be32(body, 0).ok_or("truncated stsc")? != 0
                    || count == 0
                    || count > body.len().saturating_sub(8) / 12
                    || body.len() != 8 + count * 12
                {
                    return Err("malformed stsc table");
                }
                let mut table = Vec::with_capacity(count);
                let mut previous_first = 0u32;
                for i in 0..count {
                    let at = 8 + i * 12;
                    let first = be32(body, at).ok_or("truncated stsc")?;
                    let per_chunk = be32(body, at + 4).ok_or("truncated stsc")?;
                    let description = be32(body, at + 8).ok_or("truncated stsc")?;
                    if first == 0 || (i == 0 && first != 1) || (i > 0 && first <= previous_first) || per_chunk == 0 || description != 1 {
                        return Err("malformed stsc entry");
                    }
                    previous_first = first;
                    table.push((first as usize, per_chunk as usize));
                }
                stsc = Some(table);
            }
            b"stsz" => {
                if be32(body, 0).ok_or("truncated stsz")? != 0 {
                    return Err("unsupported stsz version");
                }
                let fixed = be32(body, 4).ok_or("truncated stsz")? as usize;
                let count = be32(body, 8).ok_or("truncated stsz")? as usize;
                if count > MAX_TRACK_SAMPLES {
                    return Err("track sample count limit exceeded");
                }
                if count == 0 {
                    sizes = Some(Vec::new());
                    sample_count = Some(0);
                    constant_size = Some(0);
                } else if fixed == 0 {
                    if body.len() != 12 + count * 4 {
                        return Err("malformed stsz table");
                    }
                    let mut table = Vec::with_capacity(count);
                    for i in 0..count {
                        table.push(be32(body, 12 + i * 4).ok_or("truncated stsz")? as usize);
                    }
                    sizes = Some(table);
                    sample_count = Some(count);
                } else {
                    if body.len() != 12 {
                        return Err("malformed stsz box");
                    }
                    constant_size = Some(fixed);
                    sample_count = Some(count);
                }
            }
            b"co64" => {
                let count = be32(body, 4).ok_or("truncated co64")? as usize;
                if be32(body, 0).ok_or("truncated co64")? != 0 || count == 0 || table_len(count, 8) != Some(body.len()) {
                    return Err("malformed co64 table");
                }
                let mut offsets = Vec::with_capacity(count);
                for i in 0..count {
                    offsets.push(be64(body, 8 + i * 8).ok_or("truncated co64")?);
                }
                chunk_offsets = Some(offsets);
            }
            b"stco" => {
                let count = be32(body, 4).ok_or("truncated stco")? as usize;
                if be32(body, 0).ok_or("truncated stco")? != 0 || count == 0 || table_len(count, 4) != Some(body.len()) {
                    return Err("malformed stco table");
                }
                let mut offsets = Vec::with_capacity(count);
                for i in 0..count {
                    offsets.push(u64::from(be32(body, 8 + i * 4).ok_or("truncated stco")?));
                }
                chunk_offsets = Some(offsets);
            }
            _ => {}
        }
    }
    let kind = kind.ok_or("track has no sample description")?;
    let count = sample_count.ok_or("track has no sample sizes")?;
    if let Some(table) = &sizes {
        if table.len() != count {
            return Err("malformed sample sizes");
        }
    } else if constant_size.is_none() {
        return Err("track has no sample sizes");
    }
    let offsets = chunk_offsets.ok_or("track has no chunk offsets")?;
    let stsc = stsc.ok_or("track has no sample-to-chunk table")?;
    let mut samples = Vec::with_capacity(count);
    let mut sample_index = 0usize;
    for (entry_index, &(first_chunk, per_chunk)) in stsc.iter().enumerate() {
        let next_first = stsc.get(entry_index + 1).map_or(offsets.len() + 1, |&(first, _)| first);
        if first_chunk > offsets.len() || next_first <= first_chunk {
            return Err("malformed stsc chunk range");
        }
        let last_chunk = next_first.saturating_sub(1).min(offsets.len());
        for chunk in first_chunk..=last_chunk {
            let mut offset = offsets.get(chunk - 1).copied().ok_or("chunk offset missing")?;
            if per_chunk > count.saturating_sub(sample_index) {
                return Err("more samples mapped than sized");
            }
            for _ in 0..per_chunk {
                let size = match &sizes {
                    Some(table) => *table.get(sample_index).ok_or("more samples mapped than sized")?,
                    None => constant_size.ok_or("track has no sample sizes")?,
                };
                let start = usize::try_from(offset).map_err(|_| "sample offset does not fit")?;
                let end = start.checked_add(size).ok_or("sample range overflow")?;
                if end > bytes.len() {
                    return Err("track sample lies outside the file");
                }
                samples.push((start, end));
                sample_index += 1;
                offset = offset.checked_add(u64::try_from(size).map_err(|_| "sample size overflow")?).ok_or("sample offset overflow")?;
            }
        }
    }
    if sample_index != count {
        return Err("track samples are not fully mapped");
    }
    Ok(Cr3TrackSamples { kind, samples })
}

/// A big-endian `u16` at `at`, or `None` when the buffer is shorter than that.
pub(crate) fn be16(b: &[u8], at: usize) -> Option<u16> {
    b.get(at..at.checked_add(2)?).map(|s| u16::from_be_bytes([s[0], s[1]]))
}
/// A big-endian `u32` at `at`, or `None` when the buffer is shorter than that.
pub(crate) fn be32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at.checked_add(4)?).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}
/// A big-endian `u64` at `at`, or `None` when the buffer is shorter than that.
pub(crate) fn be64(b: &[u8], at: usize) -> Option<u64> {
    let s = b.get(at..at.checked_add(8)?)?;
    let mut a = [0u8; 8];
    a.copy_from_slice(s);
    Some(u64::from_be_bytes(a))
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    let s = b.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Merge `CMT1` (IFD0), `CMT2` (Exif) and `CMT4` (GPS) into one TIFF stream, so the Exif readers see a CR3
/// like any TIFF-based raw. The maker note (`CMT3`) is left out: its offsets are relative to its own block.
pub fn merged_exif(c: &Cr3<'_>) -> Option<Vec<u8>> {
    use craft_tiff::{IfdBuilder, Tiff, TiffWriter, tags as t};
    let ifd0 = Tiff::parse(c.cmt[0]?).ok()?;
    let order = ifd0.order;
    let first = |i: usize| c.cmt[i].and_then(|b| Tiff::parse(b).ok()).and_then(|t| t.ifds.into_iter().next());
    // pointers and offsets that would dangle once the IFDs move
    const SKIP: [u16; 9] = [t::EXIF_IFD, t::GPS_IFD, t::INTEROP_IFD, t::SUB_IFDS, t::MAKER_NOTE, 273, 279, 513, 514];
    let build = |ifd: &craft_tiff::Ifd| {
        let mut b = IfdBuilder::new();
        for e in ifd.entries.iter().filter(|e| !SKIP.contains(&e.tag)) {
            b.set(e.tag, e.value.clone());
        }
        b
    };
    let mut root = build(ifd0.ifds.first()?);
    if let Some(exif) = first(1) {
        root.set_child(t::EXIF_IFD, build(&exif));
    }
    if let Some(gps) = first(3) {
        root.set_child(t::GPS_IFD, build(&gps));
    }
    TiffWriter::new(order, false).write(&[root]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(body);
        v
    }
    fn uuid(u: &[u8; 16], body: &[u8]) -> Vec<u8> {
        let mut b = u.to_vec();
        b.extend_from_slice(body);
        bx(b"uuid", &b)
    }
    fn full(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 4];
        b.extend_from_slice(body);
        bx(kind, &b)
    }
    fn craw(w: u16, h: u16, children: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; CRAW_CHILDREN_AT];
        b[24..26].copy_from_slice(&w.to_be_bytes());
        b[26..28].copy_from_slice(&h.to_be_bytes());
        b.extend_from_slice(children);
        bx(b"CRAW", &b)
    }
    fn trak(entry: Vec<u8>, offset: u64, size: u32) -> Vec<u8> {
        let stsc = [1u32, 1, 1, 1].into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>();
        trak_with_mapping(entry, offset, size, &stsc)
    }
    fn trak_with_mapping(entry: Vec<u8>, offset: u64, size: u32, mapping: &[u8]) -> Vec<u8> {
        trak_with_table(entry, offset, size, b"stsc", mapping)
    }
    fn trak_with_table(entry: Vec<u8>, offset: u64, size: u32, table: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut stsz = 0u32.to_be_bytes().to_vec();
        stsz.extend(1u32.to_be_bytes());
        stsz.extend(size.to_be_bytes());
        let mut co64 = 1u32.to_be_bytes().to_vec();
        co64.extend(offset.to_be_bytes());
        let stsc = [1u32, 1, 1, 1].into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>();
        let offsets = if table == b"stco" { full(b"stco", payload) } else { full(b"co64", if table == b"co64" { payload } else { &co64 }) };
        let tables =
            [full(b"stsc", if table == b"stsc" { payload } else { &stsc }), full(b"stsz", if table == b"stsz" { payload } else { &stsz }), offsets];
        trak_with_tables(entry, &tables)
    }
    fn trak_with_tables(entry: Vec<u8>, tables: &[Vec<u8>]) -> Vec<u8> {
        let stsd = [1u32.to_be_bytes().to_vec(), entry].concat();
        let mut stbl = full(b"stsd", &stsd);
        for table in tables {
            stbl.extend(table);
        }
        bx(b"trak", &bx(b"mdia", &bx(b"minf", &bx(b"stbl", &stbl))))
    }
    fn tiff_with(tag: u16, v: craft_tiff::Value) -> Vec<u8> {
        let b = craft_tiff::IfdBuilder::new().with(tag, v);
        craft_tiff::TiffWriter::new(craft_tiff::ByteOrder::Little, false).write(&[b]).unwrap()
    }

    /// A small synthetic CR3: Canon uuid with CMT1/CMT2/CMT4, a JPEG track, a raw track, XMP.
    pub(crate) fn sample() -> Vec<u8> {
        use craft_tiff::{Value, tags as t};
        let cmt1 = tiff_with(t::MODEL, Value::Ascii("Canon EOS Test".into()));
        let cmt2 = tiff_with(t::ISO_SPEED, Value::Short(vec![400]));
        let cmt4 = tiff_with(1, Value::Ascii("N".into()));
        let canon = uuid(&CANON_UUID, &[bx(b"CMT1", &cmt1), bx(b"CMT2", &cmt2), bx(b"CMT4", &cmt4), bx(b"THMB", b"thumb")].concat());
        let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
        let payload_at = 4096u64;
        let jpeg_t = trak(craw(64, 48, &bx(b"JPEG", &[0; 4])), payload_at, 16);
        let raw_t = trak(craw(60, 40, &bx(b"CMP1", &[0xff, 0x10, 0, 0x30])), payload_at + 16, 32);
        file.extend(bx(b"moov", &[canon, jpeg_t, raw_t].concat()));
        file.extend(uuid(&XMP_UUID, b"<x:xmpmeta/>"));
        file.resize(payload_at as usize + 64, 0);
        file
    }

    #[test]
    fn strict_tracks_refuse_broken_children_and_overmapped_fixed_samples() {
        let read = |file: &[u8]| {
            let mut budget = MAX_BOXES;
            let track = &checked_boxes(file, 0, file.len(), &mut budget).unwrap()[0];
            trak_samples(file, track, &mut budget)
        };
        let mut child = bx(b"JPEG", &[0; 4]);
        let valid = trak(craw(16, 16, &child), 0, 1);
        assert!(matches!(read(&valid).unwrap().kind, Cr3TrackKind::Jpeg));
        child.pop();
        assert!(read(&trak(craw(16, 16, &child), 0, 1)).is_err());

        let fixed = [1u32, 1].into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>();
        let mut file = trak_with_table(craw(16, 16, &[]), 0, 1, b"stsz", &fixed);
        let at = file.windows(4).position(|w| w == b"stsc").unwrap() + 16;
        file[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(matches!(read(&file), Err("more samples mapped than sized")));
    }

    #[test]
    fn strict_tracks_refuse_ambiguous_tables_and_codecs() {
        let read = |file: &[u8]| {
            let mut budget = MAX_BOXES;
            let track = &checked_boxes(file, 0, file.len(), &mut budget).unwrap()[0];
            trak_samples(file, track, &mut budget)
        };
        // The later raw description would otherwise hide the timed metadata samples.
        let table = |kind: &[u8; 4], words: &[u32]| full(kind, &words.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>());
        let raw = full(b"stsd", &[&1u32.to_be_bytes()[..], &craw(16, 16, &bx(b"CMP1", &[0; 4]))].concat());
        let extras = [
            raw,
            table(b"stsc", &[1, 1, 1, 1]),
            table(b"stsz", &[1, 1]),
            table(b"co64", &[1, 0, 0]),
            table(b"stco", &[1, 0]),
            // Not a sample table: an unrelated extra box stays acceptable.
            table(b"stts", &[0]),
        ];
        let valid = trak(bx(b"CTMD", &[]), 0, 1);
        let stbl_body = valid.windows(4).position(|w| w == b"stbl").unwrap() + 4;
        for (i, extra) in extras.iter().enumerate() {
            let stbl = [&valid[stbl_body..], extra].concat();
            let track = read(&bx(b"trak", &bx(b"mdia", &bx(b"minf", &bx(b"stbl", &stbl)))));
            assert_eq!(track.is_ok(), i == 5, "extra table {i}");
        }
        for codecs in [[b"JPEG", b"HEVC"], [b"JPEG", b"CMP1"], [b"CMP1", b"JPEG"]] {
            assert!(read(&trak(craw(16, 16, &codecs.map(|kind| bx(kind, &[0; 4])).concat()), 0, 1)).is_err());
        }
    }

    #[test]
    fn repeated_jpeg_tracks_cannot_rescan_unbounded_media() {
        let mut file = bx(b"ftyp", b"crx \0\0\0\0crx ");
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xda, 0, 2];
        jpeg.resize(4096, 1);
        jpeg.extend([0xff, 0xd9]);
        let track = trak(craw(16, 16, &bx(b"JPEG", &[])), (file.len() + 8) as u64, jpeg.len() as u32);
        file.extend(bx(b"mdat", &jpeg));
        assert!(crate::inventory(&[file.clone(), bx(b"moov", &track)].concat()).is_ok());
        file.extend(bx(b"moov", &track.repeat(2)));
        assert!(matches!(crate::inventory(&file), Err(crate::InventoryError::Incomplete(_))));
    }

    #[test]
    fn parses_canon_boxes_tracks_and_xmp() {
        let f = sample();
        assert!(is_cr3(&f));
        let c = parse_cr3(&f).unwrap();
        assert!(c.cmt[0].is_some() && c.cmt[1].is_some() && c.cmt[2].is_none() && c.cmt[3].is_some());
        assert_eq!(c.thumbnail, Some(b"thumb".as_slice()));
        assert_eq!(c.xmp, Some(b"<x:xmpmeta/>".as_slice()));
        assert_eq!(c.tracks.len(), 2);
        assert_eq!(c.tracks[0], Cr3Track { kind: Cr3TrackKind::Jpeg, data: Some((4096, 16)) });
        let Cr3TrackKind::Raw { width, height, cmp1: Some((at, len)), .. } = c.tracks[1].kind else { panic!("{:?}", c.tracks[1]) };
        assert_eq!((width, height, len), (60, 40, 4));
        assert_eq!(&f[at..at + 2], &[0xff, 0x10]);
        assert_eq!(c.tracks[1].data, Some((4112, 32)));
    }

    #[test]
    fn first_sample_requires_a_complete_valid_sample_to_chunk_mapping() {
        let file = |track: Vec<u8>| {
            let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
            file.extend(bx(b"moov", &track));
            file.resize(4112, 0);
            file
        };
        let valid = trak(craw(16, 16, &bx(b"JPEG", &[0; 4])), 4096, 16);
        assert_eq!(parse_cr3(&file(valid.clone())).unwrap().tracks[0].data, Some((4096, 16)));
        let at = valid.windows(4).position(|bytes| bytes == b"stsc").unwrap();
        // Missing table, impossible first chunk, zero samples, a different
        // description and a count that extends beyond this box all deny data.
        for (field, value) in [(0, u32::from_be_bytes(*b"xxxx")), (8, 0), (8, 2), (12, 0), (12, 2), (16, 0), (16, 2), (4, u32::MAX)] {
            let mut damaged = valid.clone();
            let offset = if field == 0 { at } else { at + 4 + field };
            damaged[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
            let bytes = file(damaged);
            let parsed = parse_cr3(&bytes).unwrap();
            assert_eq!(parsed.tracks.len(), 1, "invalid mapping must not erase an identifiable track");
            assert_eq!(parsed.tracks[0].kind, Cr3TrackKind::Jpeg);
            assert!(parsed.tracks[0].data.is_none());
        }
        for entry in [craw(16, 16, &[]), craw(16, 16, &bx(b"CMP1", &[0xff, 0x10, 0, 0x30]))] {
            let bytes = file(trak(entry, 4096, 16));
            let parsed = parse_cr3(&bytes).unwrap();
            assert!(!matches!(parsed.tracks[0].kind, Cr3TrackKind::Jpeg));
        }
    }

    #[test]
    fn truncated_sample_mapping_preserves_larger_raw_track_identity_and_valid_reduced_track() {
        let reduced = trak(craw(4, 4, &bx(b"CMP1", &compression_payload(0))), 4096, 16);
        for table in [b"stsc", b"stsz", b"co64", b"stco"] {
            for payload in [Vec::new(), vec![0; 4], 1u32.to_be_bytes().to_vec()] {
                // full() supplies version/flags; an empty payload leaves only
                // those four bytes, with the table's required count missing.
                let main = trak_with_table(craw(8, 4, &bx(b"CMP1", &compression_payload(0))), 4112, 32, table, &payload);
                for main_first in [false, true] {
                    let tracks = if main_first { [main.clone(), reduced.clone()].concat() } else { [reduced.clone(), main.clone()].concat() };
                    let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
                    file.extend(bx(b"moov", &tracks));
                    file.resize(4144, 0);
                    let parsed = parse_cr3(&file).unwrap();
                    assert_eq!(parsed.tracks.len(), 2, "truncated {table:?} cannot hide the larger track");
                    let (main, reduced) = if main_first { (&parsed.tracks[0], &parsed.tracks[1]) } else { (&parsed.tracks[1], &parsed.tracks[0]) };
                    assert!(matches!(reduced.kind, Cr3TrackKind::Raw { width: 4, height: 4, .. }));
                    assert_eq!(reduced.data, Some((4096, 16)));
                    assert!(matches!(main.kind, Cr3TrackKind::Raw { width: 8, height: 4, cmp1: Some(_), .. }));
                    assert!(main.data.is_none());
                    assert!(main.compression(&file).is_some(), "only sample location is invalid");
                }
            }
            let mut offsets = 1u32.to_be_bytes().to_vec();
            offsets.extend(4112u64.to_be_bytes());
            let valid = match table {
                b"stsc" => [1u32, 1, 1, 1].into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>(),
                b"stsz" => [0u32, 1, 32].into_iter().flat_map(u32::to_be_bytes).collect(),
                b"stco" => [1u32, 4112].into_iter().flat_map(u32::to_be_bytes).collect(),
                _ => offsets,
            };
            let main = trak_with_table(craw(8, 4, &bx(b"CMP1", &compression_payload(0))), 4112, 32, table, &valid);
            for main_first in [false, true] {
                let tracks = if main_first { [main.clone(), reduced.clone()].concat() } else { [reduced.clone(), main.clone()].concat() };
                let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
                file.extend(bx(b"moov", &tracks));
                file.resize(4144, 0);
                let parsed = parse_cr3(&file).unwrap();
                assert_eq!(parsed.tracks.len(), 2);
                let main = &parsed.tracks[if main_first { 0 } else { 1 }];
                assert_eq!(main.data, Some((4112, 32)), "complete valid {table:?} stays usable");
            }
        }
    }

    #[test]
    fn first_sample_size_requires_a_complete_bounded_sample_table() {
        let valid = trak(craw(16, 16, &bx(b"JPEG", &[0; 4])), 4096, 16);
        let at = valid.windows(4).position(|bytes| bytes == b"stsz").unwrap();
        for (constant, count, accepted) in [(0u32, 1u32, true), (16, 1, true), (0, 2, false), (0, u32::MAX, false), (16, u32::MAX, false)] {
            let mut track = valid.clone();
            track[at + 8..at + 12].copy_from_slice(&constant.to_be_bytes());
            track[at + 12..at + 16].copy_from_slice(&count.to_be_bytes());
            let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
            file.extend(bx(b"moov", &track));
            file.resize(4112, 0);
            let parsed = parse_cr3(&file).unwrap();
            assert_eq!(parsed.tracks[0].data, accepted.then_some((4096, 16)), "size {constant}, count {count}");
        }
    }

    #[test]
    fn raw_sample_count_requires_unambiguous_size_and_chunk_tables() {
        let table = |kind, fields: &[u32]| bx(kind, &fields.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>());
        let mapping = table(b"stsc", &[0, 1, 1, 1, 1]);
        let size = table(b"stsz", &[0, 0, 1, 16]);
        let offset = table(b"stco", &[0, 1, 4096]);
        let wide_offset = table(b"co64", &[0, 1, 0, 4096]);
        let two_sizes = table(b"stsz", &[0, 16, 2]);
        let two_offsets = table(b"stco", &[0, 2, 4096, 4112]);
        let two_mappings = table(b"stsc", &[0, 2, 1, 1, 1, 2, 1, 1]);
        let cases = [
            (vec![mapping.clone(), size.clone(), offset.clone()], Some(1)),
            (vec![mapping.clone(), size.clone(), wide_offset.clone()], Some(1)),
            (vec![two_mappings.clone(), two_sizes.clone(), two_offsets.clone()], Some(2)),
            (vec![mapping.clone(), two_sizes, size.clone(), offset.clone()], None),
            (vec![mapping.clone(), size.clone(), offset.clone(), offset.clone()], None),
            (vec![mapping.clone(), size.clone(), offset.clone(), wide_offset], None),
            (vec![mapping.clone(), mapping.clone(), size.clone(), offset.clone()], None),
            (vec![mapping.clone(), table(b"stsz", &[1 << 24, 0, 1, 16]), offset.clone()], None),
            (vec![mapping.clone(), table(b"stsz", &[1, 0, 1, 16]), offset.clone()], None),
            (vec![mapping.clone(), size.clone(), table(b"stco", &[1, 1, 4096])], None),
            (vec![mapping, size.clone(), two_offsets], None),
            (vec![two_mappings, size, offset], None),
        ];
        for (tables, expected) in cases {
            let entry = craw(16, 16, &bx(b"CMP1", &compression_payload(0)));
            let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
            file.extend(bx(b"moov", &trak_with_tables(entry, &tables)));
            file.resize(4128, 0);
            let parsed = parse_cr3(&file).unwrap();
            let track = &parsed.tracks[0];
            assert_eq!(track.data, Some((4096, 16)), "first sample remains accessible");
            assert_eq!(track.raw_sample_count(&file), expected);
        }
    }

    #[test]
    fn hevc_preview_is_distinct_from_an_equal_size_raw_track() {
        let preview = trak(craw(6000, 4000, &bx(b"HEVC", &[0; 4])), 4096, 16);
        let reduced = trak(craw(1624, 1080, &bx(b"CMP1", &compression_payload(0))), 4112, 16);
        let sensor = trak(craw(6000, 4000, &bx(b"CMP1", &compression_payload(0))), 4128, 16);
        let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
        file.extend(bx(b"moov", &[preview, reduced, sensor].concat()));
        file.resize(4144, 0);
        let container = parse_cr3(&file).unwrap();
        assert_eq!(container.tracks[0].kind, Cr3TrackKind::Other(*b"HEVC"));
        assert!(container.tracks[0].compression(&file).is_none());
        assert!(matches!(container.tracks[2].kind, Cr3TrackKind::Raw { width: 6000, height: 4000, cmp1: Some(_), .. }));
        assert_eq!(container.tracks[2].compression(&file).unwrap().width, 6888);
    }

    #[test]
    fn rendered_child_does_not_hide_a_malformed_raw_descriptor() {
        for codec in [b"JPEG", b"HEVC"] {
            for first in [true, false] {
                let rendered = bx(codec, &[0; 4]);
                let corrupt = bx(b"CMP1", &[0xff, 0]);
                let children = if first { [rendered, corrupt] } else { [corrupt, rendered] }.concat();
                let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
                file.extend(bx(b"moov", &trak(craw(6000, 4000, &children), 4096, 16)));
                file.resize(4112, 0);
                let container = parse_cr3(&file).unwrap();
                assert!(matches!(container.tracks[0].kind, Cr3TrackKind::Raw { cmp1: Some(_), .. }));
                assert!(container.tracks[0].compression(&file).is_none());
            }
        }
        // Absence alone is not evidence of a preview: retain a broken raw so
        // main-track selection cannot quietly fall back to a reduced image.
        let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
        file.extend(bx(b"moov", &trak(craw(6000, 4000, &bx(b"free", &[])), 4096, 16)));
        file.resize(4112, 0);
        assert!(matches!(parse_cr3(&file).unwrap().tracks[0].kind, Cr3TrackKind::Raw { cmp1: None, .. }));
    }

    /// A damaged CMT2 before a readable one: the readable one is read, and a later one doesn't
    /// replace it. A damaged CMT2 with nothing better stays (merged_exif then leaves it out).
    #[test]
    fn a_damaged_cmt_box_gives_way_to_a_later_readable_one() {
        use craft_tiff::{Value, tags as t};
        let file = |cmts: &[(&[u8; 4], Vec<u8>)]| {
            let canon = uuid(&CANON_UUID, &cmts.iter().flat_map(|(k, b)| bx(k, b)).collect::<Vec<u8>>());
            [bx(b"ftyp", b"crx \0\0\0\x01crx isom"), bx(b"moov", &canon)].concat()
        };
        let cmt1 = tiff_with(t::MAKE, Value::Ascii("Canon".into()));
        let damaged = b"II*\0\xff\xff\0\0".to_vec();
        let iso = |v| tiff_with(t::ISO_SPEED, Value::Short(vec![v]));
        let f = file(&[(b"CMT1", cmt1.clone()), (b"CMT2", damaged.clone()), (b"CMT2", iso(800)), (b"CMT2", iso(100))]);
        let c = parse_cr3(&f).unwrap();
        assert_eq!(c.cmt[1], Some(iso(800).as_slice()));
        assert_eq!(crate::read_exif(&merged_exif(&c).unwrap()).iso, Some(800));
        let only_damaged = file(&[(b"CMT1", cmt1), (b"CMT2", damaged.clone())]);
        let c = parse_cr3(&only_damaged).unwrap();
        assert_eq!(c.cmt[1], Some(damaged.as_slice()));
        assert_eq!(crate::read_exif(&merged_exif(&c).unwrap()).make.as_deref(), Some("Canon"));
    }

    #[test]
    fn merged_exif_reads_like_a_tiff_raw() {
        let f = sample();
        let m = crate::read_exif(&merged_exif(&parse_cr3(&f).unwrap()).unwrap());
        assert_eq!(m.model.as_deref(), Some("Canon EOS Test"));
        assert_eq!(m.iso, Some(400));
    }

    fn compression_payload(levels: u8) -> Vec<u8> {
        let mut b = vec![0u8; 52];
        b[0..2].copy_from_slice(&0xff00u16.to_be_bytes());
        b[2..4].copy_from_slice(&48u16.to_be_bytes());
        b[4..6].copy_from_slice(&0x100u16.to_be_bytes());
        for (at, value) in [(8, 6888u32), (12, 4546), (16, 3444), (20, 4546), (28, 216)] {
            b[at..at + 4].copy_from_slice(&value.to_be_bytes());
        }
        b[24] = 14;
        b[25] = 0x40;
        b[26] = levels;
        b
    }

    #[test]
    fn compression_descriptor_retains_sensor_geometry_and_cfa() {
        let b = compression_payload(0);
        let h = Cr3Compression::parse(&b).unwrap();
        assert_eq!((h.width, h.height, h.tile_width, h.tile_height), (6888, 4546, 3444, 4546));
        assert_eq!((h.version, h.bit_depth, h.planes, h.cfa_pattern, h.encoding, h.levels, h.header_size), (0x100, 14, 4, 0, 0, 0, 216));
        let mut craw = compression_payload(3);
        craw[25] = 0x41;
        craw[27] = 0x80;
        let h = Cr3Compression::parse(&craw).unwrap();
        assert_eq!((h.cfa_pattern, h.levels, h.tile_flags), (1, 3, 0x80));
        for len in 0..b.len() {
            assert!(Cr3Compression::parse(&b[..len]).is_none());
        }
        for (at, value) in [(24, 0), (24, 17), (25, 0), (25, 0x44)] {
            let mut bad = b.clone();
            bad[at] = value;
            assert!(Cr3Compression::parse(&bad).is_none());
        }
    }

    #[test]
    fn extended_descriptor_checks_optional_median_precision() {
        let mut b = compression_payload(0x30);
        b[32] = 0x80;
        b.extend_from_slice(&33u32.to_be_bytes());
        b.resize(85, 0);
        b[56] = 0xc0;
        b[84] = 14;
        assert_eq!(Cr3Compression::parse(&b).unwrap().median_bit_depth, Some(14));
        assert!(Cr3Compression::parse(&b[..84]).is_none());
        b[84] = 0;
        assert!(Cr3Compression::parse(&b).is_none());
    }

    #[test]
    fn track_reports_cmp1_extension_flag_without_optional_precision() {
        let mut descriptor = compression_payload(0x33);
        descriptor.resize(84, 0);
        descriptor[52..56].copy_from_slice(&32u32.to_be_bytes());
        for flags in [0x40, 0x80] {
            descriptor[32] = flags;
            let entry = craw(16, 16, &bx(b"CMP1", &descriptor));
            let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
            file.extend(bx(b"moov", &trak(entry, 4096, 16)));
            file.resize(4112, 0);
            let parsed = parse_cr3(&file).unwrap();
            let track = &parsed.tracks[0];
            assert_eq!(track.compression(&file).unwrap().median_bit_depth, None);
            assert_eq!(track.has_extended_compression(&file), flags == 0x80);
            assert!(!track.has_extended_compression(&file[..12]));
        }
    }

    #[test]
    fn raw_track_reads_distinct_active_area_and_default_crop() {
        let mut area = vec![0u8; 48];
        for (at, value) in [
            (4, 6888u16),
            (6, 4546),
            (10, 2),
            (16, 156),
            (18, 158),
            (20, 6875),
            (22, 4537),
            (24, 0),
            (26, 0),
            (28, 143),
            (30, 4545),
            (32, 144),
            (34, 0),
            (36, 6887),
            (38, 45),
            (40, 144),
            (42, 46),
            (44, 6887),
            (46, 4545),
        ] {
            area[at..at + 2].copy_from_slice(&value.to_be_bytes());
        }
        let cmp1 = bx(b"CMP1", &compression_payload(0));
        let iad1 = full(b"CDI1", &bx(b"IAD1", &area));
        let track = trak(craw(6888, 4546, &[cmp1, iad1].concat()), 4096, 32);
        let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
        file.extend(bx(b"moov", &track));
        file.resize(4128, 0);
        let c = parse_cr3(&file).unwrap();
        assert_eq!(c.tracks[0].compression(&file).unwrap().width, 6888);
        let geometry = c.tracks[0].image_area(&file).unwrap();
        assert_eq!(geometry.crop, [156, 158, 6875, 4537]);
        assert_eq!(geometry.active, Some([144, 46, 6887, 4545]));
        assert_eq!(geometry.masked_left, [0, 0, 143, 4545]);
        for len in 0..area.len() {
            assert!(Cr3ImageArea::parse(&area[..len]).is_none());
        }
    }

    #[test]
    fn truncated_sample_table_does_not_read_the_next_box() {
        let stbl = [
            full(b"stsd", &[1u32.to_be_bytes().to_vec(), craw(16, 16, &bx(b"CMP1", &compression_payload(0)))].concat()),
            bx(b"stsz", &[]),
            full(b"co64", &[1u32.to_be_bytes().to_vec(), 256u64.to_be_bytes().to_vec()].concat()),
        ]
        .concat();
        let mut file = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
        file.extend(bx(b"moov", &bx(b"trak", &bx(b"mdia", &bx(b"minf", &bx(b"stbl", &stbl))))));
        file.resize(512, 0);
        let parsed = parse_cr3(&file).unwrap();
        assert_eq!(parsed.tracks.len(), 1, "a truncated table must not hide the identifiable raw track");
        assert!(matches!(parsed.tracks[0].kind, Cr3TrackKind::Raw { width: 16, height: 16, .. }));
        assert!(parsed.tracks[0].data.is_none(), "the empty stsz must not borrow size bytes from the following co64 box");
    }

    #[test]
    fn timed_metadata_exposes_the_dynamic_maker_note() {
        use craft_tiff::{Value, tags as t};
        let exif = tiff_with(t::ISO_SPEED, Value::Short(vec![800]));
        let maker = tiff_with(0x4001, Value::Short(vec![48, 100, 200]));
        let item = |tag: u32, data: &[u8]| {
            let mut b = ((data.len() + 8) as u32).to_le_bytes().to_vec();
            b.extend_from_slice(&tag.to_le_bytes());
            b.extend_from_slice(data);
            b
        };
        let items = [item(0x8769, &exif), item(0x927c, &maker)].concat();
        let mut sample = vec![0u8; 12];
        sample[0..4].copy_from_slice(&((12 + items.len()) as u32).to_le_bytes());
        sample[4..6].copy_from_slice(&8u16.to_le_bytes());
        sample.extend(items);
        let container = Cr3 { tracks: vec![Cr3Track { kind: Cr3TrackKind::Other(*b"CTMD"), data: Some((0, sample.len())) }], ..Default::default() };
        let parts = container.timed_exif(&sample);
        assert_eq!(parts.len(), 2);
        assert_eq!((parts[0].record_type, parts[0].tag, parts[0].data), (8, 0x8769, exif.as_slice()));
        assert_eq!((parts[1].record_type, parts[1].tag, parts[1].data), (8, 0x927c, maker.as_slice()));
        for len in 0..sample.len() {
            assert!(container.timed_exif(&sample[..len]).is_empty());
        }
        for at in [0, 12] {
            let mut corrupt = sample.clone();
            corrupt[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(container.timed_exif(&corrupt).is_empty());
            corrupt[at..at + 4].copy_from_slice(&0u32.to_le_bytes());
            assert!(container.timed_exif(&corrupt).is_empty());
        }
    }

    #[test]
    fn hostile_input_never_panics() {
        let f = sample();
        // every truncation and single-byte corruption parses to something or nothing
        for n in 0..f.len().min(800) {
            let _ = parse_cr3(&f[..n]).map(|c| merged_exif(&c));
        }
        for i in 0..f.len().min(800) {
            for v in [0u8, 1, 0x7f, 0xff] {
                let mut g = f.clone();
                g[i] = v;
                let _ = parse_cr3(&g).map(|c| merged_exif(&c));
            }
        }
        // a sample offset past the end is not reported
        let mut g = f.clone();
        g.truncate(4100);
        assert!(parse_cr3(&g).unwrap().tracks.iter().all(|t| t.data.is_none()));
    }
}
