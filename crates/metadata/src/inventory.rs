//! Complete metadata inventory for privacy-sensitive byte-for-byte copying.
//!
//! [`embedded`](crate::embedded) is deliberately best-effort: it reads what it can and leaves out
//! whatever is malformed or unsupported. A caller that must prove a file carries no location (an
//! export's "Remove Location" copy, for example) needs the opposite contract: every metadata block
//! of a supported container is returned, or the read fails with a typed reason saying why the
//! inventory is not complete. This module implements that contract for the containers this crate
//! walks itself (JPEG, PNG, WebP, TIFF-based, Fujifilm RAF, Canon CR3 and JPEG XL containers).
//!
//! PSD/PSB and HEIF/AVIF use their own shared craft crates; callers combine their complete item
//! or resource reads into [`MetadataInventory`].

use crate::container::{Embedded, XMP_EXT_SIG, XMP_SIG};
use crate::cr3::{CANON_UUID, Cr3, Cr3TrackKind, MAX_BOXES, XMP_UUID, checked_boxes, is_cr3, merged_exif};
use crate::jxl::{MAX_BROB, exif_tiff, is_jxl_container, unbrotli_limit};
use std::fmt;

/// Why a metadata inventory could not be proven complete.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InventoryError {
    /// The bytes are not in a container this crate can inventory completely.
    Unsupported,
    /// The container or a metadata structure could not be walked to its end.
    Incomplete(String),
    /// Metadata was located but could not be decoded or read whole.
    Unreadable(String),
}

impl InventoryError {
    /// The reason without the error category prefix, for a caller's own error reporting.
    pub fn reason(&self) -> &str {
        match self {
            Self::Unsupported => "unsupported metadata container",
            Self::Incomplete(reason) | Self::Unreadable(reason) => reason,
        }
    }
}

impl fmt::Display for InventoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("unsupported metadata container"),
            Self::Incomplete(reason) => write!(f, "incomplete metadata inventory: {reason}"),
            Self::Unreadable(reason) => write!(f, "unreadable metadata: {reason}"),
        }
    }
}

impl std::error::Error for InventoryError {}

/// What an XMP packet in an inventory is.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum XmpKind {
    /// A standard XMP packet.
    Standard,
    /// A linked Extended XMP packet, assembled across its APP1 chunks for `guid` (upper-case hex).
    Extended { guid: String },
}

/// One XMP packet found by [`inventory`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InventoryXmp {
    pub packet: String,
    pub kind: XmpKind,
}

/// Every metadata block of a container, read completely.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MetadataInventory {
    /// The best-effort-shaped projection, carrying the first block of each kind and ICC/IPTC when
    /// they are known.
    pub embedded: Embedded,
    /// Every XMP packet: all standard packets in file order, followed by each verified linked
    /// Extended XMP packet.
    pub xmp: Vec<InventoryXmp>,
    /// Every TIFF-structured Exif block (without a JPEG/PNG `Exif\0\0` prefix), in file order.
    pub exif: Vec<Vec<u8>>,
    /// Every IPTC-IIM stream found in the container, in file order.
    pub iptc: Vec<Vec<u8>>,
}

impl MetadataInventory {
    /// Build an inventory from blocks read completely by another shared format crate.
    pub fn from_parts(embedded: Embedded, xmp: Vec<InventoryXmp>, exif: Vec<Vec<u8>>, iptc: Vec<Vec<u8>>) -> Self {
        Self { embedded, xmp, exif, iptc }
    }
}

/// The most bytes an Extended XMP packet may have, and the most chunks it may be split into.
const MAX_EXTENDED_XMP_BYTES: usize = 16 * 1024 * 1024;
const MAX_EXTENDED_XMP_CHUNKS: usize = 4096;
/// The most bytes a compressed PNG metadata text may inflate to.
const MAX_PNG_TEXT_BYTES: usize = 4 << 20;
/// Decoded metadata kept over the input size (which is already in memory), shared by the whole
/// inventory build so repeated compressed metadata blocks cannot amplify memory without bound.
const MAX_EXTRA_METADATA_BYTES: usize = 64 << 20;
const MAX_JPEG_DEPTH: usize = 4;
const MISSING_EXTENSION: &str = "the XMP announces Extended XMP that the file doesn't hold in full under the same GUID";

// A maker note can contain both a preview directory and the bytes it names.
// Keep absolute TIFF ranges so the same preview is checked once and private
// payloads outside the declared ranges cannot hide another preview.
#[derive(Default)]
struct TiffPreviews {
    ranges: std::collections::BTreeMap<usize, usize>,
    pending: Vec<std::ops::Range<usize>>,
}

impl TiffPreviews {
    fn record(&mut self, start: usize, length: u64) -> Result<(), InventoryError> {
        let end = usize::try_from(length)
            .ok()
            .and_then(|len| start.checked_add(len))
            .ok_or_else(|| InventoryError::Incomplete("TIFF preview range overflow".into()))?;
        match self.ranges.insert(start, end) {
            None if start < end => self.pending.push(start..end),
            Some(old) if old == end => {}
            _ => return Err(InventoryError::Incomplete("ambiguous TIFF preview length".into())),
        }
        Ok(())
    }

    // Consume each directory's previews before projecting the next directory's tags.
    fn inspect_pending(&mut self, tiff: &[u8], depth: usize, builder: &mut InventoryBuilder) -> Result<(), InventoryError> {
        for range in self.pending.drain(..) {
            let preview = tiff.get(range).ok_or_else(|| InventoryError::Incomplete("truncated TIFF preview".into()))?;
            builder.tiff_preview(preview, depth)?;
        }
        Ok(())
    }

    fn validate_ranges(self, tiff: &[u8]) -> Result<(), InventoryError> {
        let mut cursor = 0;
        for (start, end) in self.ranges {
            let gap = tiff.get(cursor..start).ok_or_else(|| InventoryError::Incomplete("overlapping TIFF previews".into()))?;
            Self::check_gap(gap)?;
            cursor = end;
        }
        Self::check_gap(tiff.get(cursor..).ok_or_else(|| InventoryError::Incomplete("truncated TIFF preview".into()))?)
    }

    fn check_gap(bytes: &[u8]) -> Result<(), InventoryError> {
        // A RAW preview may have a vendor prefix or a replaced SOI byte.
        // Look for metadata-bearing APP segments directly. Pixel bytes resembling
        // a JPEG start alone do not establish that a preview contains metadata.
        for (i, header) in bytes.windows(4).enumerate() {
            let payload = &bytes[i + 4..];
            let hidden = match header {
                [0xff, 0xe1, ..] => payload.starts_with(XMP_SIG) || payload.starts_with(XMP_EXT_SIG) || payload.starts_with(b"Exif\0\0"),
                [0xff, 0xed, ..] => payload.starts_with(b"Photoshop 3.0\0"),
                [0, 0, 0, 12] => is_jxl_container(&bytes[i..]),
                _ => false,
            };
            if hidden {
                return Err(InventoryError::Incomplete("unverified embedded preview metadata".into()));
            }
        }
        Ok(())
    }

    fn directory(&mut self, ifd: &craft_tiff::Ifd, base: u64) -> Result<(), InventoryError> {
        use craft_tiff::tags::{JPEG_INTERCHANGE_FORMAT as OFFSET, JPEG_INTERCHANGE_FORMAT_LENGTH as LENGTH};
        if ifd.get(OFFSET).is_some() || ifd.get(LENGTH).is_some() {
            let scalar = |tag| ifd.get(tag).filter(|e| e.value.count() == 1).and_then(|e| e.value.get_u64(0));
            let start = scalar(OFFSET).and_then(|v| base.checked_add(v)).and_then(|v| usize::try_from(v).ok());
            let invalid = || InventoryError::Incomplete("invalid TIFF JPEG preview range".into());
            self.record(start.ok_or_else(invalid)?, scalar(LENGTH).ok_or_else(invalid)?)?;
        }
        self.payloads(ifd, base)
    }

    fn payloads(&mut self, ifd: &craft_tiff::Ifd, base: u64) -> Result<(), InventoryError> {
        use craft_tiff::tags;
        for entry in &ifd.entries {
            let (craft_tiff::Value::Undefined(data) | craft_tiff::Value::Byte(data)) = &entry.value else { continue };
            // A two-byte SOI alone is common in opaque binary tags. Unclaimed
            // bytes still go through the independent metadata signature check.
            if (data.starts_with(&[0xff, 0xd8, 0xff]) && trim_trailing_nuls(data).ends_with(&[0xff, 0xd9])) || is_jxl_container(data) {
                let start = usize::try_from(entry.offset).map_err(|_| InventoryError::Incomplete("invalid preview tag offset".into()))?;
                self.record(start, data.len() as u64)?;
            }
        }
        let strips = ifd.get(tags::STRIP_OFFSETS).is_some() || ifd.get(tags::STRIP_BYTE_COUNTS).is_some();
        let tiles = ifd.get(tags::TILE_OFFSETS).is_some() || ifd.get(tags::TILE_BYTE_COUNTS).is_some();
        if (strips || tiles) && matches!(ifd.u16(tags::COMPRESSION), Some(6 | 7 | 34892 | tags::compression::JPEG_XL)) {
            // The preview extractor can infer missing lengths or clip excess offsets.
            // Exhaustive inventory requires a single, explicitly bounded image.
            let invalid = || InventoryError::Incomplete("unsupported compressed TIFF preview layout".into());
            let fields = if tiles { [tags::TILE_OFFSETS, tags::TILE_BYTE_COUNTS] } else { [tags::STRIP_OFFSETS, tags::STRIP_BYTE_COUNTS] };
            if fields.iter().any(|&tag| ifd.get(tag).is_none_or(|entry| entry.count() != 1)) {
                return Err(invalid());
            }
            let image = ifd.image().map_err(|_| invalid())?;
            // The RAW reader takes chunk offsets from the file start. A distinct
            // maker-note base makes the target ambiguous.
            if base != 0
                || strips == tiles
                || tiles != ifd.get(tags::TILE_WIDTH).is_some()
                || image.grid() != (1, 1)
                || (image.planar == 2 && image.samples_per_pixel != 1)
            {
                return Err(invalid());
            }
            let ([offset], [length]) = (image.offsets.as_slice(), image.byte_counts.as_slice()) else { return Err(invalid()) };
            let start = usize::try_from(*offset).map_err(|_| invalid())?;
            self.record(start, *length)?;
        }
        Ok(())
    }
}

struct InventoryBuilder {
    inventory: MetadataInventory,
    scan_remaining: [usize; MAX_JPEG_DEPTH + 1],
    retained: usize,
    limit: usize,
    /// How many more bytes compressed metadata may decode to, whether or not they are kept.
    decode_remaining: usize,
}

impl InventoryBuilder {
    fn new(input_len: usize) -> Self {
        let limit = input_len.saturating_mul(3).saturating_add(MAX_EXTRA_METADATA_BYTES);
        Self { inventory: MetadataInventory::default(), scan_remaining: [input_len; MAX_JPEG_DEPTH + 1], retained: 0, limit, decode_remaining: limit }
    }

    // A track table or TIFF directory can point at the same bytes repeatedly.
    // Charge referenced spans even when scanning them yields no metadata.
    fn charge_scan(&mut self, depth: usize, len: usize) -> Result<(), InventoryError> {
        // Nested previews are contained in an already charged parent. Bound each
        // level separately so aliases cannot multiply the work within a level.
        let remaining = self.scan_remaining.get_mut(depth).ok_or_else(|| InventoryError::Incomplete("preview nesting is too deep".into()))?;
        *remaining = remaining.checked_sub(len).ok_or_else(|| InventoryError::Incomplete("referenced samples exceed file size".into()))?;
        Ok(())
    }

    /// Add an Exif block decoded from a compressed or encoded form. Its previews can be longer than
    /// the file, so its bytes extend the scan budget; `add_exif_at` charges them to the retained
    /// limit, which bounds what all the blocks of a file can add.
    fn add_decoded_exif(&mut self, tiff: &[u8], depth: usize) -> Result<(), InventoryError> {
        for remaining in &mut self.scan_remaining {
            *remaining = remaining.saturating_add(tiff.len());
        }
        self.add_exif_at(tiff, depth, None)
    }

    /// The most bytes the next compressed block may decode to.
    fn decode_limit(&self) -> usize {
        self.decode_remaining.min(self.limit.saturating_sub(self.retained))
    }

    /// Count a decoded block in full, as padding that is dropped later takes work too.
    fn charge_decoded(&mut self, bytes: usize) {
        self.decode_remaining = self.decode_remaining.saturating_sub(bytes);
    }

    fn charge(&mut self, bytes: usize) -> Result<(), InventoryError> {
        let total = self
            .retained
            .checked_add(bytes)
            .filter(|&total| total <= self.limit)
            .ok_or_else(|| InventoryError::Incomplete("metadata inventory exceeds the decoded size limit".into()))?;
        self.retained = total;
        Ok(())
    }

    fn add_exif(&mut self, tiff: &[u8]) -> Result<(), InventoryError> {
        self.add_exif_at(tiff, 0, None)
    }

    fn add_exif_at(&mut self, tiff: &[u8], depth: usize, jpeg_refs: Option<&mut Vec<String>>) -> Result<(), InventoryError> {
        self.add_parsed_exif(tiff, &complete_tiff(tiff)?, depth, jpeg_refs)
    }

    fn add_parsed_exif(
        &mut self,
        tiff: &[u8],
        parsed: &craft_tiff::Tiff,
        depth: usize,
        mut jpeg_refs: Option<&mut Vec<String>>,
    ) -> Result<(), InventoryError> {
        self.charge(tiff.len())?;
        self.inventory.exif.push(tiff.to_vec());
        if self.inventory.embedded.exif.is_none() {
            self.charge(tiff.len())?;
            self.inventory.embedded.exif = Some(tiff.to_vec());
        }
        let mut previews = TiffPreviews::default();
        let mut inspected_note = None;
        for ifd in parsed.all_ifds() {
            self.tiff_tags(ifd, parsed.order, jpeg_refs.as_deref_mut())?;
            previews.directory(ifd, 0)?;
            previews.inspect_pending(tiff, depth, self)?;
            let Some(entry) = ifd.get(craft_tiff::tags::MAKER_NOTE) else { continue };
            // A second note could revisit arbitrary file spans with a fresh IFD budget.
            let span = (entry.offset, entry.count());
            if let Some(previous) = inspected_note {
                if previous == span {
                    continue;
                }
                return Err(InventoryError::Incomplete("multiple TIFF maker notes".into()));
            }
            inspected_note = Some(span);
            let make = parsed.find(craft_tiff::tags::MAKE).and_then(|e| e.value.as_str()).unwrap_or_default();
            let Some((note, preview)) = craft_tiff::makernote::inventory_makernote(tiff, entry.offset, entry.count() as u64, parsed.order, &make)
            else {
                unreadable_maker_note(&entry.value)?;
                continue;
            };
            use craft_tiff::makernote::MakerNoteKind;
            self.tiff_tags(&note.ifd, note.order, jpeg_refs.as_deref_mut())?;
            if matches!(note.kind, MakerNoteKind::Pentax | MakerNoteKind::PentaxAoc)
                && (note.ifd.get(0x0003).is_some() || note.ifd.get(0x0004).is_some())
            {
                return Err(InventoryError::Incomplete("unsupported Pentax maker-note preview".into()));
            }
            if matches!(note.kind, MakerNoteKind::OlympusNew | MakerNoteKind::OlympusOld) {
                // Olympus uses 0x0201 and 0x0202 for camera settings. Its CameraSettings
                // directory can point at a separate preview we cannot yet certify.
                if note.ifd.get(0x2020).is_some() {
                    return Err(InventoryError::Incomplete("unsupported Olympus CameraSettings preview".into()));
                }
                // The RAW reader also probes these fields as a generic JPEG pair.
                // Treat a pair that actually points at a JPEG as ambiguous.
                if let Some(at) = note
                    .ifd
                    .u64(craft_tiff::tags::JPEG_INTERCHANGE_FORMAT)
                    .and_then(|off| note.base.checked_add(off))
                    .and_then(|off| usize::try_from(off).ok())
                    && tiff.get(at..).is_some_and(|s| s.starts_with(&[0xff, 0xd8]) || is_jxl_container(s))
                {
                    return Err(InventoryError::Incomplete("ambiguous Olympus preview pointer".into()));
                }
                previews.payloads(&note.ifd, note.base)?;
            } else {
                previews.directory(&note.ifd, note.base)?;
            }
            previews.inspect_pending(tiff, depth, self)?;
            // Nikon PreviewIFD offsets and the JPEG offset inside it share the note's base.
            if let Some(preview) = preview {
                self.tiff_tags(&preview, note.order, jpeg_refs.as_deref_mut())?;
                previews.directory(&preview, note.base)?;
                previews.inspect_pending(tiff, depth, self)?;
            }
        }
        previews.validate_ranges(tiff)
    }

    fn tiff_tags(&mut self, ifd: &craft_tiff::Ifd, order: craft_tiff::ByteOrder, jpeg_refs: Option<&mut Vec<String>>) -> Result<(), InventoryError> {
        if let Some(entry) = ifd.get(craft_tiff::tags::XMP) {
            let raw = match &entry.value {
                craft_tiff::Value::Byte(bytes) | craft_tiff::Value::Undefined(bytes) => bytes.as_slice(),
                _ => return Err(InventoryError::Unreadable("malformed TIFF XMP tag type (expected BYTE or UNDEFINED)".into())),
            };
            let text = std::str::from_utf8(raw).map_err(|_| InventoryError::Unreadable("invalid TIFF XMP text".into()))?;
            if let Some(refs) = jpeg_refs {
                xmp_reference(text, refs)?;
                self.add_xmp(text.to_string(), XmpKind::Standard)?;
            } else {
                self.add_standalone_xmp(text)?;
            }
        }
        if let Some(entry) = ifd.get(craft_tiff::tags::IPTC_NAA) {
            let data = match &entry.value {
                craft_tiff::Value::Byte(bytes) | craft_tiff::Value::Undefined(bytes) => bytes.clone(),
                craft_tiff::Value::Long(_) => craft_tiff::writer::encode(order, &entry.value),
                _ => return Err(InventoryError::Unreadable("malformed TIFF IPTC tag type (expected BYTE, UNDEFINED or LONG)".into())),
            };
            self.add_iptc(&data)?;
        }
        if let Some(entry) = ifd.get(craft_tiff::tags::PHOTOSHOP_IMAGE_RESOURCES) {
            let (craft_tiff::Value::Byte(data) | craft_tiff::Value::Undefined(data)) = &entry.value else {
                return Err(InventoryError::Unreadable("invalid TIFF Photoshop resource type".into()));
            };
            for record in photoshop_iptc_records(data)? {
                self.add_iptc(&record)?;
            }
        }
        Ok(())
    }

    fn tiff_preview(&mut self, preview: &[u8], depth: usize) -> Result<(), InventoryError> {
        if depth >= MAX_JPEG_DEPTH {
            return Err(InventoryError::Incomplete("TIFF preview nesting is too deep".into()));
        }
        self.charge_scan(depth + 1, preview.len())?;
        if is_jxl_container(preview) {
            jxl_inventory_into(preview, depth + 1, self)
        } else if preview.starts_with(&[0xff, 0x0a]) {
            Err(InventoryError::Incomplete("unsupported bare JPEG XL preview".into()))
        } else {
            jpeg_inventory_into(preview, depth + 1, self)
        }
    }

    fn set_embedded_exif(&mut self, tiff: &[u8]) -> Result<(), InventoryError> {
        if self.inventory.embedded.exif.is_none() {
            self.charge(tiff.len())?;
            self.inventory.embedded.exif = Some(tiff.to_vec());
        }
        Ok(())
    }

    fn add_xmp(&mut self, packet: String, kind: XmpKind) -> Result<(), InventoryError> {
        self.charge(packet.len())?;
        if self.inventory.embedded.xmp.is_none() && matches!(&kind, XmpKind::Standard) {
            self.charge(packet.len())?;
            self.inventory.embedded.xmp = Some(packet.clone());
        }
        self.inventory.xmp.push(InventoryXmp { packet, kind });
        Ok(())
    }

    /// Add a standard packet from a container that has no place for Extended XMP: one that
    /// announces an extension is refused, as the file cannot hold it.
    fn add_standalone_xmp(&mut self, packet: &str) -> Result<(), InventoryError> {
        let mut refs = Vec::new();
        xmp_reference(packet, &mut refs)?;
        if !refs.is_empty() {
            return Err(InventoryError::Incomplete(MISSING_EXTENSION.into()));
        }
        self.add_xmp(packet.to_owned(), XmpKind::Standard)
    }

    fn set_embedded_extended(&mut self, packet: &str, guid: &str) -> Result<(), InventoryError> {
        if self.inventory.embedded.xmp_extended.is_none() {
            self.charge(packet.len())?;
            self.inventory.embedded.xmp_extended = Some(packet.to_string());
            self.inventory.embedded.xmp_extended_guid = Some(guid.to_string());
        }
        Ok(())
    }

    fn add_iptc(&mut self, iptc: &[u8]) -> Result<(), InventoryError> {
        crate::iptc_has_location(iptc).map_err(InventoryError::Unreadable)?;
        self.charge(iptc.len())?;
        self.inventory.iptc.push(iptc.to_vec());
        if self.inventory.embedded.iptc.is_none() {
            self.charge(iptc.len())?;
            self.inventory.embedded.iptc = Some(iptc.to_vec());
        }
        Ok(())
    }

    fn set_embedded_icc(&mut self, icc: Option<Vec<u8>>) -> Result<(), InventoryError> {
        if let Some(icc) = icc
            && self.inventory.embedded.icc.is_none()
        {
            self.charge(icc.len())?;
            self.inventory.embedded.icc = Some(icc);
        }
        Ok(())
    }

    fn finish(mut self) -> MetadataInventory {
        self.inventory.xmp.sort_by_key(|entry| match &entry.kind {
            XmpKind::Extended { .. } => 1u8,
            _ => 0u8,
        });
        self.inventory
    }
}

/// Read every metadata block of `bytes`, or say why that inventory cannot be complete.
///
/// Recognizes JPEG, PNG, WebP, TIFF/BigTIFF and TIFF-based raws, Fujifilm RAF, Canon CR3, and
/// JPEG XL containers. A JPEG XL bare codestream is refused: its metadata layout is not an ISO
/// base media container this walker can prove complete. Other containers are refused as
/// [`InventoryError::Unsupported`].
/// The exhaustive walk rejects unverified previews, including unsupported maker-note
/// directories, multiple maker notes, multi-chunk JPEG layouts and Photoshop resources
/// carrying additional XMP, Exif or thumbnails.
pub fn inventory(bytes: &[u8]) -> Result<MetadataInventory, InventoryError> {
    if bytes.starts_with(b"FUJIFILMCCD-RAW") {
        return raf_inventory(bytes);
    }
    if is_cr3(bytes) {
        return cr3_inventory(bytes);
    }
    if is_jxl_container(bytes) {
        return jxl_inventory(bytes);
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        return jpeg_inventory(bytes);
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png_inventory(bytes);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return webp_inventory(bytes);
    }
    if looks_like_tiff(bytes) {
        return tiff_inventory(bytes);
    }
    Err(InventoryError::Unsupported)
}

fn looks_like_tiff(bytes: &[u8]) -> bool {
    craft_tiff::Tiff::sniff(bytes).is_some()
        || [&b"II*\0"[..], b"MM\0*", b"II+\0", b"MM\0+", b"IIRO", b"IIRS", b"MMOR", b"IIU\0"].into_iter().any(|magic| bytes.starts_with(magic))
}

fn trim_trailing_nuls(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().rposition(|&byte| byte != 0).map_or(0, |last| last + 1);
    bytes.get(..end).unwrap_or_default()
}

struct JpegExtension<'a> {
    guid: &'a [u8],
    full: u32,
    offset: u32,
    data: &'a [u8],
}

enum JpegMetadataEvent<'a> {
    Standard(&'a [u8]),
    Exif(&'a [u8]),
    Photoshop(&'a [u8]),
}

/// Add the Extended XMP packet that a standard packet announces to `refs`.
fn xmp_reference(text: &str, refs: &mut Vec<String>) -> Result<(), InventoryError> {
    let parsed = crate::parse_xmp(text).map_err(|error| InventoryError::Unreadable(format!("malformed embedded XMP: {error}")))?;
    if parsed.properties_truncated {
        return Err(InventoryError::Unreadable("the embedded XMP property inventory exceeds the size limit".into()));
    }
    if let Some(guid) =
        crate::xmp::extended_xmp_reference(&parsed).map_err(|error| InventoryError::Unreadable(format!("malformed embedded XMP: {error}")))?
        && !refs.iter().any(|known| known.eq_ignore_ascii_case(&guid))
    {
        refs.push(guid);
    }
    Ok(())
}

/// Accept a maker note whose directory cannot be read whole (an unknown vendor, or a layout without
/// the next-directory field) when nothing in it looks like XMP, Exif or IPTC. The bytes stay in the
/// Exif block, and `TiffPreviews::validate_ranges` still searches all of it for previews.
fn unreadable_maker_note(value: &craft_tiff::Value) -> Result<(), InventoryError> {
    // The notes of these vendors point at previews elsewhere in the file.
    const WITH_PREVIEWS: [&[u8]; 5] = [b"Nikon\0", b"OLYMP", b"OM SYSTEM\0", b"PENTAX \0", b"AOC\0"];
    const METADATA: [&[u8]; 5] = [b"<x:xmpmeta", b"<rdf:RDF", b"http://ns.adobe.com/", b"Exif\0\0", b"8BIM"];
    let (craft_tiff::Value::Undefined(note) | craft_tiff::Value::Byte(note)) = value else {
        return Err(InventoryError::Incomplete("cannot inspect maker-note previews".into()));
    };
    if WITH_PREVIEWS.iter().any(|header| note.starts_with(header)) {
        return Err(InventoryError::Incomplete("cannot inspect maker-note previews".into()));
    }
    // A record 2 dataset outside a Photoshop resource: its header, then as much text as it declares.
    let dataset = |bytes: &[u8]| {
        let [0x1c, 2, _, 0, length, text @ ..] = bytes else { return false };
        *length > 0 && text.get(..usize::from(*length)).is_some_and(|text| text.iter().all(|&byte| byte >= b' '))
    };
    if (0..note.len()).any(|at| dataset(&note[at..]) || METADATA.iter().any(|mark| note[at..].starts_with(mark))) {
        return Err(InventoryError::Incomplete("unreadable maker note holds metadata".into()));
    }
    Ok(())
}

fn photoshop_iptc_records(mut bytes: &[u8]) -> Result<Vec<Vec<u8>>, InventoryError> {
    let mut records = Vec::new();
    while !bytes.is_empty() {
        if bytes.len() < 12 || &bytes[..4] != b"8BIM" {
            return Err(InventoryError::Incomplete("malformed Photoshop image resource".into()));
        }
        let id = u16::from_be_bytes([bytes[4], bytes[5]]);
        let name_len = usize::from(bytes[6]);
        let name_total = (1 + name_len).next_multiple_of(2);
        let size_at = 6usize.checked_add(name_total).ok_or_else(|| InventoryError::Incomplete("malformed Photoshop image resource".into()))?;
        let size_bytes = bytes
            .get(size_at..size_at.checked_add(4).ok_or_else(|| InventoryError::Incomplete("truncated Photoshop image resource".into()))?)
            .ok_or_else(|| InventoryError::Incomplete("truncated Photoshop image resource".into()))?;
        let size = u32::from_be_bytes([size_bytes[0], size_bytes[1], size_bytes[2], size_bytes[3]]) as usize;
        let data_at = size_at + 4;
        let data_end = data_at
            .checked_add(size)
            .filter(|&end| end <= bytes.len())
            .ok_or_else(|| InventoryError::Incomplete("truncated Photoshop image resource".into()))?;
        let data = bytes.get(data_at..data_end).ok_or_else(|| InventoryError::Incomplete("truncated Photoshop image resource".into()))?;
        match id {
            0x0404 => records.push(data.to_vec()),
            // Thumbnail, Exif and XMP resources need their own container walks.
            0x0409 | 0x040c | 0x0422..=0x0424 => {
                return Err(InventoryError::Incomplete("unsupported Photoshop metadata resource".into()));
            }
            _ => {}
        }
        let padded_end = data_at
            .checked_add(size.next_multiple_of(2))
            .filter(|&end| end <= bytes.len())
            .ok_or_else(|| InventoryError::Incomplete("truncated Photoshop image resource".into()))?;
        bytes = bytes.get(padded_end..).ok_or_else(|| InventoryError::Incomplete("truncated Photoshop image resource".into()))?;
    }
    Ok(records)
}

fn jpeg_inventory(bytes: &[u8]) -> Result<MetadataInventory, InventoryError> {
    let mut builder = InventoryBuilder::new(bytes.len());
    jpeg_inventory_into(bytes, 0, &mut builder)?;
    let mut out = builder.finish();
    let projection = crate::container::jpeg_segments(bytes);
    if out.embedded.icc.is_none() {
        out.embedded.icc = projection.icc;
    }
    if out.embedded.iptc.is_none() {
        out.embedded.iptc = projection.iptc;
    }
    Ok(out)
}

/// Walk all of a JPEG's scans and markers to EOI, collecting metadata in every scan and in the
/// images its MPF index appends. `depth` bounds nested MPF chains.
fn jpeg_inventory_into(bytes: &[u8], depth: usize, builder: &mut InventoryBuilder) -> Result<(), InventoryError> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return Err(if depth == 0 { InventoryError::Unsupported } else { InventoryError::Incomplete("MPF image is not a JPEG".into()) });
    }
    let mut events = Vec::new();
    let mut extensions: Vec<JpegExtension<'_>> = Vec::new();
    let mut mpf: Option<(&[u8], usize)> = None;
    let mut i = 2usize;
    let mut in_scan = false;
    let eoi_at = loop {
        if in_scan {
            let mut found = None;
            let mut p = i;
            while p < bytes.len() {
                if bytes.get(p) == Some(&0xff) {
                    let mut q = p + 1;
                    while bytes.get(q) == Some(&0xff) {
                        q += 1;
                    }
                    let code = *bytes.get(q).ok_or_else(|| InventoryError::Incomplete("JPEG marker stream is truncated".into()))?;
                    match code {
                        0x00 | 0xd0..=0xd7 => {
                            p = q + 1;
                            continue;
                        }
                        _ => {
                            found = Some(q - 1);
                            break;
                        }
                    }
                }
                p += 1;
            }
            let Some(marker_at) = found else {
                return Err(InventoryError::Incomplete("JPEG scan data has no end marker".into()));
            };
            i = marker_at;
            in_scan = false;
            continue;
        }
        if i >= bytes.len() {
            return Err(InventoryError::Incomplete("JPEG marker stream is truncated".into()));
        }
        if bytes.get(i) != Some(&0xff) {
            return Err(InventoryError::Incomplete("JPEG marker stream is malformed".into()));
        }
        let mut code_at = i + 1;
        while bytes.get(code_at) == Some(&0xff) {
            code_at += 1;
        }
        let marker = *bytes.get(code_at).ok_or_else(|| InventoryError::Incomplete("JPEG marker stream is truncated".into()))?;
        let after_marker = code_at + 1;
        match marker {
            0xd8 | 0x01 | 0xd0..=0xd7 => {
                i = after_marker;
                continue;
            }
            0xd9 => break after_marker,
            0xda => {
                let (_, end) = jpeg_segment_bounds(bytes, after_marker)?;
                i = end;
                in_scan = true;
                continue;
            }
            0x00 => return Err(InventoryError::Incomplete("JPEG marker stream is malformed".into())),
            _ => {}
        }
        let (payload_start, end) = jpeg_segment_bounds(bytes, after_marker)?;
        let payload = bytes.get(payload_start..end).unwrap_or_default();
        if marker == 0xe0 && payload.starts_with(b"JFXX\0\x10") {
            return Err(InventoryError::Incomplete("unverified JFXX JPEG thumbnail".into()));
        }
        if matches!(marker, 0xe0..=0xef | 0xfe) && !(marker == 0xe1 && payload.starts_with(b"Exif\0\0")) {
            TiffPreviews::check_gap(payload)?;
        }
        if marker == 0xe1 {
            if let Some(packet) = payload.strip_prefix(XMP_SIG) {
                events.push(JpegMetadataEvent::Standard(packet));
            } else if let Some(p) = payload.strip_prefix(XMP_EXT_SIG) {
                if p.len() < 40 {
                    return Err(InventoryError::Incomplete(MISSING_EXTENSION.into()));
                }
                let full = u32::from_be_bytes([p[32], p[33], p[34], p[35]]);
                let offset = u32::from_be_bytes([p[36], p[37], p[38], p[39]]);
                extensions.push(JpegExtension { guid: &p[..32], full, offset, data: &p[40..] });
            } else if let Some(exif) = payload.strip_prefix(b"Exif\0\0") {
                events.push(JpegMetadataEvent::Exif(exif));
            }
        }
        if marker == 0xed
            && let Some(rest) = payload.strip_prefix(b"Photoshop 3.0\0")
        {
            events.push(JpegMetadataEvent::Photoshop(rest));
        }
        if marker == 0xe2
            && let Some(index) = payload.strip_prefix(b"MPF\0")
        {
            if mpf.is_some() {
                return Err(InventoryError::Incomplete("JPEG has more than one MPF index".into()));
            }
            mpf = Some((index, payload_start + 4));
        }
        i = end;
    };

    // Establish container completeness before interpreting packet contents.
    let mut referenced_guids = Vec::new();
    for event in events {
        match event {
            JpegMetadataEvent::Standard(packet) => {
                let text = std::str::from_utf8(packet).map_err(|_| InventoryError::Unreadable("malformed embedded XMP: invalid UTF-8".into()))?;
                xmp_reference(text, &mut referenced_guids)?;
                builder.add_xmp(text.to_owned(), XmpKind::Standard)?;
            }
            JpegMetadataEvent::Exif(exif) => builder.add_exif_at(exif, depth, Some(&mut referenced_guids))?,
            JpegMetadataEvent::Photoshop(rest) => {
                for record in photoshop_iptc_records(rest)? {
                    builder.add_iptc(&record)?;
                }
            }
        }
    }
    if !extensions.is_empty() && referenced_guids.is_empty() {
        return Err(InventoryError::Incomplete(MISSING_EXTENSION.into()));
    }
    for guid in &referenced_guids {
        let mut chunks: Vec<(u32, &[u8])> = Vec::new();
        let mut total: Option<u32> = None;
        let mut received = 0usize;
        for extension in extensions.iter().filter(|extension| extension.guid.eq_ignore_ascii_case(guid.as_bytes())) {
            let declared = *total.get_or_insert(extension.full);
            if declared != extension.full {
                return Err(InventoryError::Incomplete(MISSING_EXTENSION.into()));
            }
            received = received.saturating_add(extension.data.len());
            if extension.full == 0
                || usize::try_from(extension.full).map_or(true, |full| full > MAX_EXTENDED_XMP_BYTES)
                || received > MAX_EXTENDED_XMP_BYTES
                || chunks.len() >= MAX_EXTENDED_XMP_CHUNKS
            {
                return Err(InventoryError::Incomplete(MISSING_EXTENSION.into()));
            }
            chunks.push((extension.offset, extension.data));
        }
        if total.is_none() {
            return Err(InventoryError::Incomplete(MISSING_EXTENSION.into()));
        }
        chunks.sort_by_key(|&(offset, _)| offset);
        let mut packet = Vec::with_capacity(received);
        for (offset, data) in chunks {
            if usize::try_from(offset).ok() != Some(packet.len()) {
                return Err(InventoryError::Incomplete(MISSING_EXTENSION.into()));
            }
            packet.extend_from_slice(data);
        }
        if u32::try_from(packet.len()).ok() != total {
            return Err(InventoryError::Incomplete(MISSING_EXTENSION.into()));
        }
        let text = String::from_utf8(packet).map_err(|_| InventoryError::Unreadable("malformed Extended XMP: invalid UTF-8".into()))?;
        builder.set_embedded_extended(&text, guid)?;
        builder.add_xmp(text, XmpKind::Extended { guid: guid.clone() })?;
    }
    if extensions.iter().any(|extension| !referenced_guids.iter().any(|guid| extension.guid.eq_ignore_ascii_case(guid.as_bytes()))) {
        return Err(InventoryError::Incomplete(MISSING_EXTENSION.into()));
    }
    jpeg_mpf_into(bytes, eoi_at, mpf, depth, builder)
}

fn jpeg_mpf_into(
    bytes: &[u8],
    eoi_at: usize,
    mpf: Option<(&[u8], usize)>,
    depth: usize,
    builder: &mut InventoryBuilder,
) -> Result<(), InventoryError> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    if let Some((index, base)) = mpf {
        if depth >= MAX_JPEG_DEPTH {
            return Err(InventoryError::Incomplete("JPEG MPF image nesting is too deep".into()));
        }
        let opts = craft_tiff::ParseOptions::default();
        let (parsed, complete) = craft_tiff::Tiff::parse_for_inventory(index, &opts)
            .map_err(|error| InventoryError::Incomplete(format!("malformed JPEG MPF index: {error}")))?;
        if !complete {
            return Err(InventoryError::Incomplete("malformed JPEG MPF index".into()));
        }
        let ifd = parsed.ifds.first().ok_or_else(|| InventoryError::Incomplete("malformed JPEG MPF index".into()))?;
        let count = ifd
            .u32(0xB001)
            .and_then(|count| usize::try_from(count).ok())
            .filter(|&count| count > 0 && count <= crate::mpf::MAX_ENTRIES)
            .ok_or_else(|| InventoryError::Incomplete("malformed JPEG MPF image count".into()))?;
        let entries = ifd.bytes(0xB002).ok_or_else(|| InventoryError::Incomplete("JPEG MPF index has no image entries".into()))?;
        if entries.len() != count.checked_mul(16).ok_or_else(|| InventoryError::Incomplete("malformed JPEG MPF entry table".into()))? {
            return Err(InventoryError::Incomplete("malformed JPEG MPF entry table".into()));
        }
        for entry in entries.as_chunks::<16>().0.iter().skip(1) {
            let len = entry.get(4..8).map(|b| parsed.order.u32([b[0], b[1], b[2], b[3]]) as usize).unwrap_or(0);
            let offset = entry.get(8..12).map(|b| parsed.order.u32([b[0], b[1], b[2], b[3]]) as usize).unwrap_or(0);
            let start = base.checked_add(offset).filter(|&start| offset > 0 && len > 0 && start >= eoi_at);
            let end = start.and_then(|start| start.checked_add(len)).filter(|&end| end <= bytes.len());
            let (Some(start), Some(end)) = (start, end) else {
                return Err(InventoryError::Incomplete("JPEG MPF image lies outside the file or overlaps the primary image".into()));
            };
            ranges.push((start, end));
        }
        ranges.sort_by_key(|&(start, _)| start);
        for pair in ranges.windows(2) {
            if pair[1].0 < pair[0].1 {
                return Err(InventoryError::Incomplete("JPEG MPF images overlap".into()));
            }
        }
        let mut cursor = eoi_at;
        for &(start, end) in &ranges {
            if bytes.get(cursor..start).is_some_and(|gap| gap.iter().any(|&byte| byte != 0)) {
                return Err(InventoryError::Incomplete("JPEG has data after EOI that its MPF index does not cover".into()));
            }
            let image = bytes.get(start..end).ok_or_else(|| InventoryError::Incomplete("JPEG MPF image is truncated".into()))?;
            jpeg_inventory_into(image, depth + 1, builder).map_err(|error| match error {
                InventoryError::Incomplete(reason) => InventoryError::Incomplete(format!("JPEG MPF image: {reason}")),
                InventoryError::Unreadable(reason) => InventoryError::Unreadable(format!("JPEG MPF image: {reason}")),
                InventoryError::Unsupported => InventoryError::Incomplete("JPEG MPF image is not a JPEG".into()),
            })?;
            cursor = end;
        }
        if bytes.get(cursor..).is_some_and(|tail| tail.iter().any(|&byte| byte != 0)) {
            return Err(InventoryError::Incomplete("JPEG has data after EOI that its MPF index does not cover".into()));
        }
    } else if bytes.get(eoi_at..).is_some_and(|tail| tail.iter().any(|&byte| byte != 0)) {
        return Err(InventoryError::Incomplete("JPEG has data after EOI".into()));
    }
    Ok(())
}

fn jpeg_segment_bounds(bytes: &[u8], length_at: usize) -> Result<(usize, usize), InventoryError> {
    let raw = bytes
        .get(length_at..length_at.checked_add(2).ok_or_else(|| InventoryError::Incomplete("JPEG marker stream is truncated".into()))?)
        .ok_or_else(|| InventoryError::Incomplete("JPEG marker stream is truncated".into()))?;
    let len = usize::from(u16::from_be_bytes([raw[0], raw[1]]));
    if len < 2 {
        return Err(InventoryError::Incomplete("JPEG segment has an invalid length".into()));
    }
    let payload_start = length_at + 2;
    let end = length_at.checked_add(len).ok_or_else(|| InventoryError::Incomplete("JPEG segment length overflows".into()))?;
    if end > bytes.len() {
        return Err(InventoryError::Incomplete("JPEG segment is truncated".into()));
    }
    Ok((payload_start, end))
}

fn png_inventory(bytes: &[u8]) -> Result<MetadataInventory, InventoryError> {
    const INVALID: &str = "incomplete PNG chunk inventory";
    let mut builder = InventoryBuilder::new(bytes.len());
    let mut i = 8usize;
    loop {
        let header_end = i.checked_add(8).filter(|&end| end <= bytes.len()).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let header = bytes.get(i..header_end).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let len_bytes: [u8; 4] = header.get(..4).and_then(|b| b.try_into().ok()).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let len = u32::from_be_bytes(len_bytes) as usize;
        let kind = header.get(4..8).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let data_end = header_end.checked_add(len).filter(|&end| end <= bytes.len()).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let chunk_end = data_end.checked_add(4).filter(|&end| end <= bytes.len()).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let data = bytes.get(header_end..data_end).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        match kind {
            b"eXIf" => builder.add_exif(crate::strip_exif_header(data))?,
            b"tEXt" | b"zTXt" | b"iTXt" => png_text_inventory(kind, data, &mut builder)?,
            b"IEND" => {
                if len != 0 || chunk_end != bytes.len() {
                    return Err(InventoryError::Incomplete(INVALID.into()));
                }
                break;
            }
            _ => {}
        }
        i = chunk_end;
    }
    Ok(builder.finish())
}

/// Collect the metadata a PNG text chunk holds: XMP under its reserved keyword (some writers use the
/// Latin-1 chunks for it, and PNG readers accept it there), or an ImageMagick raw profile.
fn png_text_inventory(kind: &[u8], data: &[u8], builder: &mut InventoryBuilder) -> Result<(), InventoryError> {
    const PROFILE: &[u8] = b"raw profile type ";
    let nul = data.iter().position(|&byte| byte == 0);
    let nul = nul.ok_or_else(|| InventoryError::Incomplete("PNG text chunk has no keyword separator".into()))?;
    let (keyword, value) = (&data[..nul], &data[nul + 1..]);
    if keyword == b"XML:com.adobe.xmp" {
        let text = png_text_value(kind, value, builder)?;
        return builder.add_standalone_xmp(&text);
    }
    let Some((_, name)) = keyword.split_at_checked(PROFILE.len()).filter(|(prefix, _)| prefix.eq_ignore_ascii_case(PROFILE)) else {
        return Ok(());
    };
    let name = name.to_ascii_lowercase();
    if matches!(name.as_slice(), b"icc" | b"icm") {
        return Ok(());
    }
    let profile =
        png_raw_profile(&png_text_value(kind, value, builder)?).ok_or_else(|| InventoryError::Unreadable("malformed PNG raw profile".into()))?;
    let xmp = profile.strip_prefix(XMP_SIG);
    match name.as_slice() {
        b"iptc" if profile.first() == Some(&0x1c) => builder.add_iptc(&profile),
        b"iptc" | b"8bim" => photoshop_iptc_records(&profile)?.iter().try_for_each(|record| builder.add_iptc(record)),
        b"xmp" | b"app1" if xmp.is_some() || name == b"xmp" => {
            let text = std::str::from_utf8(xmp.unwrap_or(&profile)).map_err(|_| InventoryError::Unreadable("invalid PNG XMP text".into()))?;
            builder.add_standalone_xmp(text)
        }
        b"exif" | b"app1" => builder.add_decoded_exif(crate::strip_exif_header(&profile), 0),
        _ => Err(InventoryError::Unreadable("unknown PNG raw profile".into())),
    }
}

/// The bytes of a raw profile: a line break, its name, its length, then that many bytes in hexadecimal.
fn png_raw_profile(text: &str) -> Option<Vec<u8>> {
    let mut lines = text.strip_prefix('\n')?.splitn(3, '\n');
    let (_name, length, hex) = (lines.next()?, lines.next()?, lines.next()?);
    let mut digits = hex.bytes().filter(|byte| !byte.is_ascii_whitespace()).map(|byte| char::from(byte).to_digit(16));
    let mut out = Vec::with_capacity(hex.len() / 2);
    while let Some(high) = digits.next() {
        out.push(u8::try_from((high? << 4) | digits.next()??).ok()?);
    }
    (length.trim().parse() == Ok(out.len())).then_some(out)
}

/// The value of a PNG text chunk, after its keyword.
fn png_text_value(kind: &[u8], value: &[u8], builder: &mut InventoryBuilder) -> Result<String, InventoryError> {
    let (compressed, text) = match (kind, value) {
        (b"tEXt", text) => (false, text),
        (b"zTXt", [0, text @ ..]) => (true, text),
        (b"iTXt", [flag @ (0 | 1), 0, rest @ ..]) => {
            // The language and the translated keyword come first.
            let text = rest.splitn(3, |&byte| byte == 0).nth(2);
            (*flag == 1, text.ok_or_else(|| InventoryError::Unreadable("truncated PNG text language fields".into()))?)
        }
        _ => return Err(InventoryError::Unreadable("unknown PNG text compression".into())),
    };
    let inflated;
    let text = if compressed {
        inflated = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(text, MAX_PNG_TEXT_BYTES.min(builder.decode_limit()))
            .map_err(|_| InventoryError::Unreadable("invalid or oversized compressed PNG text".into()))?;
        builder.charge_decoded(inflated.len());
        inflated.as_slice()
    } else {
        text
    };
    std::str::from_utf8(text).map(str::to_owned).map_err(|_| InventoryError::Unreadable("invalid PNG metadata text".into()))
}

fn webp_inventory(bytes: &[u8]) -> Result<MetadataInventory, InventoryError> {
    const INVALID: &str = "incomplete WebP RIFF inventory";
    let size_bytes: [u8; 4] = bytes.get(4..8).and_then(|b| b.try_into().ok()).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
    let riff_size = u32::from_le_bytes(size_bytes) as usize;
    let riff_end = 8usize.checked_add(riff_size).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
    if riff_size < 4 || riff_end != bytes.len() {
        return Err(InventoryError::Incomplete(INVALID.into()));
    }
    let mut builder = InventoryBuilder::new(bytes.len());
    let mut i = 12usize;
    while i < riff_end {
        let header_end = i.checked_add(8).filter(|&end| end <= riff_end).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let header = bytes.get(i..header_end).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let len_bytes: [u8; 4] = header.get(4..8).and_then(|b| b.try_into().ok()).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let len = u32::from_le_bytes(len_bytes) as usize;
        let id = header.get(..4).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let data_end = header_end.checked_add(len).filter(|&end| end <= riff_end).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let chunk_end = data_end.checked_add(len & 1).filter(|&end| end <= riff_end).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        let data = bytes.get(header_end..data_end).ok_or_else(|| InventoryError::Incomplete(INVALID.into()))?;
        match id {
            b"EXIF" => builder.add_exif(crate::strip_exif_header(data))?,
            b"XMP " => {
                let text = std::str::from_utf8(data).map_err(|_| InventoryError::Unreadable("invalid WebP XMP text".into()))?;
                builder.add_standalone_xmp(text)?;
            }
            b"ICCP" => builder.set_embedded_icc(Some(data.to_vec()))?,
            _ => {}
        }
        i = chunk_end;
    }
    Ok(builder.finish())
}

fn complete_tiff(tiff: &[u8]) -> Result<craft_tiff::Tiff, InventoryError> {
    let opts = craft_tiff::ParseOptions::default();
    let (parsed, complete) =
        craft_tiff::Tiff::parse_for_inventory(tiff, &opts).map_err(|error| InventoryError::Incomplete(format!("TIFF parse failed: {error}")))?;
    if !complete {
        return Err(InventoryError::Incomplete("TIFF structure is incomplete or malformed".into()));
    }
    Ok(parsed)
}

fn tiff_inventory(bytes: &[u8]) -> Result<MetadataInventory, InventoryError> {
    let mut builder = InventoryBuilder::new(bytes.len());
    builder.add_exif(bytes)?;
    builder.set_embedded_icc(crate::embedded(bytes).icc)?;
    Ok(builder.finish())
}
fn raf_inventory(bytes: &[u8]) -> Result<MetadataInventory, InventoryError> {
    if bytes.len() < 92 {
        return Err(InventoryError::Incomplete("truncated Fujifilm RAF header".into()));
    }
    let offset = u32::from_be_bytes([bytes[84], bytes[85], bytes[86], bytes[87]]) as usize;
    let length = u32::from_be_bytes([bytes[88], bytes[89], bytes[90], bytes[91]]) as usize;
    if offset == 0 || length == 0 {
        return Err(InventoryError::Incomplete("RAF embedded JPEG is missing".into()));
    }
    let end = offset
        .checked_add(length)
        .filter(|&end| end <= bytes.len())
        .ok_or_else(|| InventoryError::Incomplete("RAF embedded JPEG is truncated".into()))?;
    let jpeg = bytes.get(offset..end).ok_or_else(|| InventoryError::Incomplete("RAF embedded JPEG is truncated".into()))?;
    let mut builder = InventoryBuilder::new(bytes.len());
    jpeg_inventory_into(jpeg, 0, &mut builder)?;
    builder.set_embedded_icc(crate::container::jpeg_segments(jpeg).icc)?;
    raf_raw_block(bytes, &mut builder)?;
    Ok(builder.finish())
}

/// The directories of a RAF raw block. It is a TIFF in current bodies, with the sensor fields in a
/// directory that a private tag of IFD0 points to; in older ones it is sensor data alone.
fn raf_raw_block(bytes: &[u8], builder: &mut InventoryBuilder) -> Result<(), InventoryError> {
    const RAW_IFD: u16 = 0xf000;
    let field = |at: usize| bytes.get(at..at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let (offset, length) = (field(100), field(104));
    if offset == 0 || length == 0 {
        return Ok(());
    }
    let incomplete = |reason: &str| InventoryError::Incomplete(format!("RAF raw block {reason}"));
    let block = offset.checked_add(length).and_then(|end| bytes.get(offset..end)).ok_or_else(|| incomplete("is truncated"))?;
    if craft_tiff::Tiff::sniff(block).is_none() {
        return Ok(());
    }
    let parsed = complete_tiff(block)?;
    let mut inspected = None;
    for ifd in parsed.all_ifds() {
        // The block also holds the sensor data, so it is not kept as an Exif block.
        if ifd.exif.is_some() || ifd.gps.is_some() {
            return Err(incomplete("holds an Exif directory"));
        }
        builder.tiff_tags(ifd, parsed.order, None)?;
        if let Some(entry) = ifd.get(RAW_IFD) {
            let at = entry.value.get_u64(0).filter(|_| entry.count() == 1).ok_or_else(|| incomplete("has an invalid directory pointer"))?;
            // Each read has a value budget of its own, so one directory is read, and only once.
            match inspected.replace(at) {
                None => {}
                Some(previous) if previous == at => continue,
                Some(_) => return Err(incomplete("has several sensor directories")),
            }
            let raw = craft_tiff::inventory_ifd(block, at, parsed.order, 0, &craft_tiff::ParseOptions::default())
                .map_err(|error| incomplete(&format!("directory: {error}")))?;
            builder.tiff_tags(&raw, parsed.order, None)?;
        }
    }
    Ok(())
}

/// A CR3 `PRVW` or `THMB` box: where its payload starts in the file, and the payload.
struct Cr3Preview<'a> {
    at: usize,
    thumbnail: bool,
    body: &'a [u8],
}

/// The JPEG of a preview box, which follows 16 header bytes. The two kinds keep its length in
/// different places. A thumbnail in another codec is refused, as it does not start like a JPEG.
fn cr3_preview_jpeg<'a>(preview: &Cr3Preview<'a>) -> Result<&'a [u8], InventoryError> {
    let length_at = if preview.thumbnail { 8 } else { 12 };
    let (header, rest) = preview.body.split_at_checked(16).ok_or_else(|| InventoryError::Unreadable("truncated CR3 preview header".into()))?;
    let length = header.get(length_at..length_at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    match rest.split_at_checked(length) {
        Some((jpeg, padding)) if length > 0 && padding.iter().all(|&byte| byte == 0) => Ok(jpeg),
        _ => Err(InventoryError::Unreadable("CR3 preview JPEG length does not match its box".into())),
    }
}

/// Add the `PRVW`/`THMB` boxes in `bytes[from..to]` (a range outside the media data) that the box
/// walk did not reach. The RAW preview reader finds them by their tag, whichever box holds them:
/// cameras keep `PRVW` in a vendor `uuid` box whose body starts with other fields.
fn cr3_unwalked_previews<'a>(bytes: &'a [u8], from: usize, to: usize, previews: &mut Vec<Cr3Preview<'a>>) -> Result<(), InventoryError> {
    let walked: std::collections::BTreeSet<usize> = previews.iter().map(|preview| preview.at).collect();
    let region = bytes.get(from..to).unwrap_or_default();
    // size, tag, 12 header bytes, JPEG length, then the JPEG's start marker
    for (i, head) in region.windows(26).enumerate() {
        if !matches!(&head[4..8], b"PRVW" | b"THMB") || head[24..] != [0xff, 0xd8] || walked.contains(&(from + i + 8)) {
            continue;
        }
        let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let body = size.checked_sub(8).and_then(|len| region.get(i + 8..)?.get(..len));
        let body = body.ok_or_else(|| InventoryError::Incomplete("CR3 preview box extends past its container".into()))?;
        previews.push(Cr3Preview { at: from + i + 8, thumbnail: &head[4..8] == b"THMB", body });
    }
    Ok(())
}

/// Refuse an XMP `uuid` box in `bytes[from..to]` (a range outside the media data) that is in neither
/// of the places the box walk reads: the top level and `moov`.
fn cr3_refuse_unwalked_xmp(bytes: &[u8], from: usize, to: usize, packets: &[(usize, &[u8])]) -> Result<(), InventoryError> {
    let region = bytes.get(from..to).unwrap_or_default();
    // A packet's payload starts right after its uuid.
    let header = |window: &[u8]| window.starts_with(b"uuid") && window.ends_with(&XMP_UUID);
    let hidden = region.windows(20).enumerate().any(|(i, window)| header(window) && !packets.iter().any(|&(at, _)| at == from + i + 20));
    if hidden { Err(InventoryError::Incomplete("CR3 XMP box is in an unsupported place".into())) } else { Ok(()) }
}

fn cr3_timed_exif_blocks(sample: &[u8]) -> Result<Vec<&[u8]>, InventoryError> {
    let le32 = |at: usize| sample.get(at..at.checked_add(4)?).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    let mut blocks = Vec::new();
    let mut at = 0usize;
    while at < sample.len() {
        let end = le32(at)
            .and_then(|v| usize::try_from(v).ok())
            .filter(|&len| len >= 12)
            .and_then(|len| at.checked_add(len))
            .filter(|&end| end <= sample.len())
            .ok_or_else(|| InventoryError::Incomplete("malformed CR3 timed metadata record".into()))?;
        let record = sample.get(at..end).ok_or_else(|| InventoryError::Incomplete("malformed CR3 timed metadata record".into()))?;
        let kind = u16::from_le_bytes([record[4], record[5]]);
        if matches!(kind, 7..=9) {
            let mut item_at = 12usize;
            while item_at < record.len() {
                let item_len = record
                    .get(item_at..item_at.checked_add(4).ok_or_else(|| InventoryError::Incomplete("malformed CR3 timed metadata item".into()))?)
                    .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
                    .filter(|&len| len >= 8);
                let item_end = item_len.and_then(|len| item_at.checked_add(len)).filter(|&end| end <= record.len());
                let Some(item_end) = item_end else {
                    return Err(InventoryError::Incomplete("malformed CR3 timed metadata item".into()));
                };
                let item = record.get(item_at..item_end).ok_or_else(|| InventoryError::Incomplete("malformed CR3 timed metadata item".into()))?;
                let tag = item.get(4..8).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).unwrap_or(0);
                if matches!(tag, 0x8769 | 0x927c) {
                    blocks.push(item.get(8..).ok_or_else(|| InventoryError::Incomplete("truncated CR3 timed Exif block".into()))?);
                }
                item_at = item_end;
            }
        }
        at = end;
    }
    Ok(blocks)
}

fn validate_tiff_block(block: &[u8], what: &str) -> Result<(), InventoryError> {
    let (_, complete) = craft_tiff::Tiff::parse_for_inventory(block, &craft_tiff::ParseOptions::default())
        .map_err(|error| InventoryError::Incomplete(format!("malformed {what}: {error}")))?;
    if !complete {
        return Err(InventoryError::Incomplete(format!("{what} is incomplete")));
    }
    Ok(())
}

/// A CR3 metadata source, inventoried in file order.
enum Cr3Block<'a> {
    Xmp(&'a [u8]),
    Exif(&'a [u8]),
    /// A JPEG with its own metadata, and what it is.
    Jpeg(&'static str, &'a [u8]),
    /// A timed metadata sample, which holds Exif blocks.
    Timed(&'a [u8]),
}

fn cr3_inventory(bytes: &[u8]) -> Result<MetadataInventory, InventoryError> {
    let mut budget = MAX_BOXES;
    let top =
        checked_boxes(bytes, 0, bytes.len(), &mut budget).map_err(|error| InventoryError::Incomplete(format!("malformed CR3 container: {error}")))?;
    let mut xmp_raw: Vec<(usize, &[u8])> = Vec::new();
    let mut cmt: [Option<&[u8]>; 4] = [None; 4];
    let mut cmt_at = [0usize; 4];
    let mut previews: Vec<Cr3Preview> = Vec::new();
    let mut trak_boxes: Vec<crate::cr3::BoxRef> = Vec::new();
    for block in &top {
        if &block.kind == b"uuid" && block.uuid == Some(XMP_UUID) {
            let payload = bytes.get(block.body..block.end).ok_or_else(|| InventoryError::Incomplete("malformed CR3 XMP box".into()))?;
            xmp_raw.push((block.body, payload));
        }
        if matches!(&block.kind, b"PRVW" | b"THMB") {
            let payload = bytes.get(block.body..block.end).ok_or_else(|| InventoryError::Incomplete("malformed CR3 PRVW box".into()))?;
            previews.push(Cr3Preview { at: block.body, thumbnail: &block.kind == b"THMB", body: payload });
        }
        if &block.kind != b"moov" {
            continue;
        }
        let children = checked_boxes(bytes, block.body, block.end, &mut budget)
            .map_err(|error| InventoryError::Incomplete(format!("malformed CR3 moov box: {error}")))?;
        for child in children {
            if &child.kind == b"trak" {
                trak_boxes.push(child);
                continue;
            }
            if child.uuid == Some(XMP_UUID) {
                let payload = bytes.get(child.body..child.end).ok_or_else(|| InventoryError::Incomplete("malformed CR3 XMP box".into()))?;
                xmp_raw.push((child.body, payload));
                continue;
            }
            if &child.kind != b"uuid" || child.uuid != Some(CANON_UUID) {
                continue;
            }
            let inner = checked_boxes(bytes, child.body, child.end, &mut budget)
                .map_err(|error| InventoryError::Incomplete(format!("malformed CR3 Canon box: {error}")))?;
            for item in inner {
                let payload = bytes.get(item.body..item.end).ok_or_else(|| InventoryError::Incomplete("malformed CR3 Canon metadata box".into()))?;
                match &item.kind {
                    b"CMT1" | b"CMT2" | b"CMT3" | b"CMT4" => {
                        let slot = match &item.kind {
                            b"CMT1" => 0,
                            b"CMT2" => 1,
                            b"CMT3" => 2,
                            _ => 3,
                        };
                        if cmt[slot].is_some() {
                            return Err(InventoryError::Incomplete("CR3 repeats an Exif metadata box".into()));
                        }
                        cmt[slot] = Some(payload);
                        cmt_at[slot] = item.body;
                    }
                    b"THMB" | b"PRVW" => previews.push(Cr3Preview { at: item.body, thumbnail: &item.kind == b"THMB", body: payload }),
                    _ => {}
                }
            }
        }
    }
    let mut outside_media = 0;
    let media = top.iter().filter(|block| &block.kind == b"mdat").map(|block| (block.body, block.end));
    for (start, end) in media.chain([(bytes.len(), bytes.len())]) {
        cr3_unwalked_previews(bytes, outside_media, start, &mut previews)?;
        cr3_refuse_unwalked_xmp(bytes, outside_media, start, &xmp_raw)?;
        outside_media = end;
    }
    for block in cmt.iter().flatten() {
        validate_tiff_block(block, "CR3 Exif block")?;
    }
    if cmt[0].is_none() && (cmt[1].is_some() || cmt[2].is_some() || cmt[3].is_some()) {
        return Err(InventoryError::Incomplete("CR3 Exif metadata is missing its IFD0 block".into()));
    }
    let merged = if cmt[0].is_some() {
        let cr3 = Cr3 { cmt, thumbnail: previews.first().map(|preview| preview.body), xmp: xmp_raw.first().map(|&(_, raw)| raw), tracks: Vec::new() };
        Some(merged_exif(&cr3).ok_or_else(|| InventoryError::Incomplete("CR3 Exif metadata could not be merged".into()))?)
    } else {
        None
    };

    let mut builder = InventoryBuilder::new(bytes.len());
    if let Some(merged) = merged {
        builder.set_embedded_exif(&merged)?;
    }
    let mut blocks: Vec<(usize, Cr3Block)> = Vec::new();
    blocks.extend(xmp_raw.into_iter().map(|(at, raw)| (at, Cr3Block::Xmp(raw))));
    blocks.extend(cmt_at.into_iter().zip(cmt).filter_map(|(at, block)| Some((at, Cr3Block::Exif(block?)))));
    for preview in previews {
        // The whole box, before its padding is read: boxes found by their tag can overlap.
        builder.charge_scan(0, preview.body.len())?;
        let jpeg = cr3_preview_jpeg(&preview)?;
        blocks.push((preview.at, Cr3Block::Jpeg("CR3 preview", jpeg)));
    }
    for trak in &trak_boxes {
        let track = crate::cr3::trak_samples(bytes, trak, &mut budget)
            .map_err(|reason| InventoryError::Incomplete(format!("malformed CR3 track: {reason}")))?;
        let jpeg = match &track.kind {
            Cr3TrackKind::Jpeg => true,
            Cr3TrackKind::Other([b'C', b'T', b'M', b'D']) => false,
            Cr3TrackKind::Raw { .. } | Cr3TrackKind::Other(_) => continue,
        };
        for (at, end) in track.samples {
            // Charged before it is listed, so repeated tracks cannot grow the list without bound.
            builder.charge_scan(0, end - at)?;
            let sample = bytes.get(at..end).ok_or_else(|| InventoryError::Incomplete("CR3 track sample is truncated".into()))?;
            blocks.push((at, if jpeg { Cr3Block::Jpeg("CR3 JPEG track", sample) } else { Cr3Block::Timed(sample) }));
        }
    }
    blocks.sort_by_key(|&(at, _)| at);
    for (_, block) in blocks {
        match block {
            Cr3Block::Xmp(raw) => {
                let text = std::str::from_utf8(trim_trailing_nuls(raw)).map_err(|_| InventoryError::Unreadable("invalid CR3 XMP text".into()))?;
                builder.add_standalone_xmp(text)?;
            }
            Cr3Block::Exif(block) => builder.add_exif(block)?,
            Cr3Block::Jpeg(what, jpeg) => jpeg_inventory_into(jpeg, 0, &mut builder).map_err(|error| match error {
                InventoryError::Incomplete(reason) => InventoryError::Incomplete(format!("{what}: {reason}")),
                InventoryError::Unreadable(reason) => InventoryError::Unreadable(format!("{what}: {reason}")),
                InventoryError::Unsupported => InventoryError::Incomplete(format!("{what} is not a JPEG")),
            })?,
            Cr3Block::Timed(sample) => {
                for block in cr3_timed_exif_blocks(sample)? {
                    let malformed = |reason: &str| InventoryError::Incomplete(format!("CR3 timed Exif block {reason}"));
                    let (parsed, complete) = craft_tiff::Tiff::parse_unlinked_for_inventory(block, &craft_tiff::ParseOptions::default())
                        .map_err(|error| malformed(&format!("is malformed: {error}")))?;
                    if !complete {
                        return Err(malformed("is incomplete"));
                    }
                    builder.add_parsed_exif(block, &parsed, 0, None)?;
                }
            }
        }
    }
    Ok(builder.finish())
}

fn jxl_inventory(bytes: &[u8]) -> Result<MetadataInventory, InventoryError> {
    if !is_jxl_container(bytes) {
        return Err(InventoryError::Unsupported);
    }
    let mut builder = InventoryBuilder::new(bytes.len());
    jxl_inventory_into(bytes, 0, &mut builder)?;
    Ok(builder.finish())
}

fn jxl_inventory_into(bytes: &[u8], depth: usize, builder: &mut InventoryBuilder) -> Result<(), InventoryError> {
    let mut budget = MAX_BOXES;
    let boxes = checked_boxes(bytes, 12, bytes.len(), &mut budget)
        .map_err(|error| InventoryError::Incomplete(format!("malformed JPEG XL container: {error}")))?;
    for block in boxes {
        let payload = bytes.get(block.body..block.end).ok_or_else(|| InventoryError::Incomplete("malformed JPEG XL box".into()))?;
        match &block.kind {
            b"Exif" => builder.add_exif_at(jxl_exif(payload)?, depth, None)?,
            b"xml " => jxl_add_xmp(builder, payload)?,
            b"brob" => {
                let kind = payload.get(..4).ok_or_else(|| InventoryError::Unreadable("truncated JPEG XL brob box".into()))?;
                if kind != b"Exif" && kind != b"xml " {
                    return Err(InventoryError::Incomplete("unsupported compressed JPEG XL box".into()));
                }
                let stream = payload.get(4..).ok_or_else(|| InventoryError::Unreadable("truncated JPEG XL brob box".into()))?;
                let limit = MAX_BROB.min(builder.decode_limit());
                let data =
                    unbrotli_limit(stream, limit).ok_or_else(|| InventoryError::Unreadable("invalid or oversized JPEG XL brotli metadata".into()))?;
                builder.charge_decoded(data.len());
                if kind == b"Exif" {
                    builder.add_decoded_exif(jxl_exif(&data)?, depth)?;
                } else {
                    jxl_add_xmp(builder, &data)?;
                }
            }
            // What rebuilds a losslessly converted JPEG: its other segments, IPTC and Extended XMP among
            // them, compressed where a search cannot see them.
            b"jbrd" => return Err(InventoryError::Incomplete("unsupported JPEG XL reconstruction data".into())),
            _ => TiffPreviews::check_gap(payload)?,
        }
    }
    Ok(())
}

fn jxl_exif(payload: &[u8]) -> Result<&[u8], InventoryError> {
    exif_tiff(payload).ok_or_else(|| InventoryError::Unreadable("malformed JPEG XL Exif box".into()))
}

fn jxl_add_xmp(builder: &mut InventoryBuilder, payload: &[u8]) -> Result<(), InventoryError> {
    let raw = trim_trailing_nuls(payload);
    let text = std::str::from_utf8(raw).map_err(|_| InventoryError::Unreadable("invalid JPEG XL XMP text".into()))?;
    builder.add_standalone_xmp(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(marker: u8, payload: &[u8]) -> Vec<u8> {
        let mut v = vec![0xff, marker];
        v.extend_from_slice(&u16::try_from(payload.len() + 2).unwrap().to_be_bytes());
        v.extend_from_slice(payload);
        v
    }

    fn xmp(body: &str) -> String {
        format!(
            "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description {body}/></rdf:RDF></x:xmpmeta>"
        )
    }

    fn standard(packet: &str) -> Vec<u8> {
        let mut p = XMP_SIG.to_vec();
        p.extend_from_slice(packet.as_bytes());
        seg(0xe1, &p)
    }

    fn extension(guid: &[u8], full: u32, offset: u32, data: &[u8]) -> Vec<u8> {
        let mut p = XMP_EXT_SIG.to_vec();
        p.extend_from_slice(guid);
        p.extend_from_slice(&full.to_be_bytes());
        p.extend_from_slice(&offset.to_be_bytes());
        p.extend_from_slice(data);
        seg(0xe1, &p)
    }

    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [u32::try_from(data.len()).unwrap().to_be_bytes().as_slice(), kind, data, &[0; 4]].concat()
    }

    fn itxt(packet: &[u8], compressed: bool) -> Vec<u8> {
        let mut field = b"XML:com.adobe.xmp\0".to_vec();
        if compressed {
            field.extend_from_slice(&[1, 0, 0, 0]);
            field.extend_from_slice(&miniz_oxide::deflate::compress_to_vec_zlib(packet, 6));
        } else {
            field.extend_from_slice(&[0, 0, 0, 0]);
            field.extend_from_slice(packet);
        }
        png_chunk(b"iTXt", &field)
    }

    fn simple_jpeg(standard_packet: &str) -> Vec<u8> {
        let mut jpeg = vec![0xff, 0xd8];
        jpeg.extend(standard(standard_packet));
        jpeg.extend_from_slice(&[0xff, 0xda, 0, 2, 1, 2, 3, 0xff, 0xd9]);
        jpeg
    }

    #[test]
    fn jpeg_returns_all_standard_packets_and_the_linked_extension() {
        let guid = "0123456789ABCDEF0123456789ABCDEF";
        let main = xmp(&format!("xmlns:xmpNote='http://ns.adobe.com/xmp/note/' xmpNote:HasExtendedXMP='{guid}'"));
        let extended = xmp("xmlns:exif='http://ns.adobe.com/exif/1.0/' exif:GPSLatitude='45,0N'");
        let split = extended.len() / 2;
        let mut jpeg = vec![0xff, 0xd8];
        jpeg.extend(standard(&main));
        jpeg.extend(standard("<second/>"));
        jpeg.extend(extension(guid.as_bytes(), extended.len() as u32, split as u32, &extended.as_bytes()[split..]));
        jpeg.extend(extension(guid.as_bytes(), extended.len() as u32, 0, &extended.as_bytes()[..split]));
        jpeg.extend_from_slice(&[0xff, 0xda, 0, 2, 1, 2, 3, 0xff, 0xd9]);
        let inv = inventory(&jpeg).unwrap();
        assert_eq!(inv.xmp.len(), 3);
        assert!(matches!(inv.xmp[0].kind, XmpKind::Standard));
        assert_eq!(inv.xmp[0].packet, main);
        assert_eq!(inv.xmp[1].packet, "<second/>");
        assert_eq!(inv.xmp[2].kind, XmpKind::Extended { guid: guid.to_string() });
        assert_eq!(inv.xmp[2].packet, extended);
    }

    // Synthetic JPEG segments and TIFF directories built here from scratch.
    #[test]
    fn jpeg_exif_links_extensions_and_keeps_interleaved_metadata_in_order() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let guid = "0123456789ABCDEF0123456789ABCDEF";
        let link = xmp(&format!("xmlns:xmpNote='http://ns.adobe.com/xmp/note/' xmpNote:HasExtendedXMP='{guid}'"));
        let first = b"\x1c\x02Z\0\x01A";
        let second = b"\x1c\x02Z\0\x01B";
        let ifd = IfdBuilder::new().with(tags::XMP, Value::Byte(link.as_bytes().to_vec())).with(tags::IPTC_NAA, Value::Byte(second.to_vec()));
        let tiff = TiffWriter::new(ByteOrder::Little, false).write(&[ifd]).unwrap();
        let mut jpeg = vec![0xff, 0xd8];
        jpeg.extend(seg(0xed, &[&b"Photoshop 3.0\x008BIM\x04\x04\0\0"[..], &(first.len() as u32).to_be_bytes(), first].concat()));
        jpeg.extend(seg(0xe1, &[&b"Exif\0\0"[..], &tiff].concat()));
        jpeg.extend(standard("<later/>"));
        let end = [0xff, 0xd9];
        assert!(matches!(inventory(&[jpeg.as_slice(), &end].concat()), Err(InventoryError::Incomplete(_))));
        let extra = "<extended/>";
        jpeg.extend(extension(guid.as_bytes(), extra.len() as u32, 0, extra.as_bytes()));
        jpeg.extend(end);
        let inv = inventory(&jpeg).unwrap();
        assert_eq!(inv.embedded.iptc.as_deref(), Some(first.as_slice()));
        assert_eq!(inv.iptc, [first.to_vec(), second.to_vec()]);
        assert_eq!(inv.xmp.iter().map(|x| x.packet.as_str()).collect::<Vec<_>>(), [link.as_str(), "<later/>", extra]);
    }

    // Synthetic TIFFs built here with the workspace writer, including a Nikon-style
    // maker note with its own offset base and a separate preview directory.
    #[test]
    fn maker_note_preview_offsets_are_relative_to_the_note_header() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let jpeg = simple_jpeg("<maker/>");
        let writer = TiffWriter::new(ByteOrder::Little, false);
        let build = |offset| {
            let preview = IfdBuilder::new()
                .with(tags::XMP, Value::Byte(b"<directory/>".to_vec()))
                .with(tags::COMPRESSION, Value::Short(vec![6]))
                .with(tags::JPEG_INTERCHANGE_FORMAT, Value::Long(vec![offset]))
                .with(tags::JPEG_INTERCHANGE_FORMAT_LENGTH, Value::Long(vec![jpeg.len() as u32]));
            let mut note = IfdBuilder::new();
            note.set_child(0x0011, preview);
            writer.write(&[note]).unwrap()
        };
        let wrap = |offset| {
            let note = [&b"Nikon\0\x02\0\0\0"[..], &build(offset), &jpeg].concat();
            let mut root = IfdBuilder::new();
            root.set_child(tags::EXIF_IFD, IfdBuilder::new().with(tags::MAKER_NOTE, Value::Undefined(note)));
            let mut first = IfdBuilder::new();
            first.set_child(tags::EXIF_IFD, IfdBuilder::new().with(tags::ISO_SPEED, Value::Short(vec![100])));
            writer.write(&[first, root]).unwrap()
        };
        let inv = inventory(&wrap(build(0).len() as u32)).unwrap();
        assert!(inv.xmp.iter().any(|entry| entry.packet == "<directory/>"));
        assert!(inv.xmp.iter().any(|entry| entry.packet == "<maker/>"));
        assert!(inventory(&wrap(u32::MAX)).is_err());
    }

    #[test]
    fn olympus_settings_are_not_jpeg_offsets_and_partial_notes_are_refused() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let writer = TiffWriter::new(ByteOrder::Little, false);
        let settings = IfdBuilder::new().with(0x0201, Value::Short(vec![2])).with(0x0202, Value::Short(vec![1]));
        let directory = writer.write(&[settings]).unwrap();
        let wrap = |data: &[u8]| {
            let note = [&b"OLYMPUS\0II\x03\0"[..], data].concat();
            let mut root = IfdBuilder::new();
            root.set_child(tags::EXIF_IFD, IfdBuilder::new().with(tags::MAKER_NOTE, Value::Undefined(note)));
            writer.write(&[root]).unwrap()
        };
        inventory(&wrap(&directory[8..])).unwrap();
        let mut malformed = directory[8..].to_vec();
        // Keep one readable entry and give the other an unknown TIFF field type.
        malformed[16..18].copy_from_slice(&u16::MAX.to_le_bytes());
        assert!(matches!(inventory(&wrap(&malformed)), Err(InventoryError::Incomplete(_))));
    }

    #[test]
    fn tiff_preview_in_tag_or_strip_cannot_hide_metadata() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags, writer::ImageData};
        let writer = TiffWriter::new(ByteOrder::Little, false);
        let packet = format!("<preview>{}</preview>", "x".repeat(1100));
        let jpeg = simple_jpeg(&packet);
        let tag = IfdBuilder::new().with(0xc123, Value::Undefined(jpeg.clone()));
        let mut padded = jpeg.clone();
        padded.insert(2, 0xff);
        let prefixed = IfdBuilder::new().with(0xc123, Value::Undefined([&b"vendor"[..], &padded].concat()));
        assert!(matches!(inventory(&writer.write(&[prefixed]).unwrap()), Err(InventoryError::Incomplete(_))));
        let mut substituted = jpeg.clone();
        substituted[0] = 0x37;
        let hidden = IfdBuilder::new().with(0xc123, Value::Undefined(substituted));
        assert!(matches!(inventory(&writer.write(&[hidden]).unwrap()), Err(InventoryError::Incomplete(_))));
        let strip = |compression, data| {
            let mut ifd = IfdBuilder::new()
                .with(tags::IMAGE_WIDTH, Value::Long(vec![1]))
                .with(tags::IMAGE_LENGTH, Value::Long(vec![1]))
                .with(tags::COMPRESSION, Value::Short(vec![compression]))
                .with(tags::PHOTOMETRIC, Value::Short(vec![tags::photometric::RGB]));
            ifd.set_image(ImageData::Strips { rows_per_strip: 1, strips: vec![data] });
            ifd
        };
        let mut extra = strip(7, jpeg.clone());
        extra.set_image(ImageData::Strips { rows_per_strip: 1, strips: vec![jpeg.clone(), jpeg.clone()] });
        assert!(matches!(inventory(&writer.write(&[extra]).unwrap()), Err(InventoryError::Incomplete(_))));
        for ifd in [tag, strip(7, jpeg)] {
            let inv = inventory(&writer.write(&[ifd]).unwrap()).unwrap();
            assert!(inv.xmp.iter().any(|entry| entry.packet == packet));
        }
        let jxl = [&b"\0\0\0\x0cJXL \r\n\x87\n"[..], &((packet.len() + 8) as u32).to_be_bytes(), b"xml ", packet.as_bytes()].concat();
        let unknown = [&jxl[..12], &((padded.len() + 8) as u32).to_be_bytes(), b"free", &padded].concat();
        assert!(matches!(inventory(&unknown), Err(InventoryError::Incomplete(_))));
        let direct = IfdBuilder::new().with(0xc123, Value::Byte(jxl.clone()));
        assert!(inventory(&writer.write(&[direct]).unwrap()).unwrap().xmp.iter().any(|entry| entry.packet == packet));
        let file = writer.write(&[strip(tags::compression::JPEG_XL, jxl)]).unwrap();
        assert!(inventory(&file).unwrap().xmp.iter().any(|entry| entry.packet == packet));
    }

    #[test]
    fn nested_exif_thumbnail_shares_bytes_with_the_parent_preview() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value};
        let wrap = |data| TiffWriter::new(ByteOrder::Little, false).write(&[IfdBuilder::new().with(0xc123, Value::Undefined(data))]).unwrap();
        let packet = format!("<inside>{}</inside>", "x".repeat(4096));
        let inner = wrap(simple_jpeg(&packet));
        let mut outer = vec![0xff, 0xd8];
        outer.extend(seg(0xe1, &[&b"Exif\0\0"[..], &inner].concat()));
        outer.extend([0xff, 0xd9]);
        assert_eq!(inventory(&wrap(outer)).unwrap().embedded.xmp.as_deref(), Some(packet.as_str()));
        inventory(&wrap(vec![0, 0xd8, 0xff, 0xe0, 0, 2, 0xff, 0])).unwrap();
        inventory(&wrap(vec![0xff, 0xd8, 0x12, 0x34])).unwrap();
    }

    #[test]
    fn first_page_preview_precedes_second_page_metadata() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let first = IfdBuilder::new().with(0xc123, Value::Undefined(simple_jpeg("<first/>")));
        let second = IfdBuilder::new().with(tags::XMP, Value::Byte(b"<second/>".to_vec()));
        let bytes = TiffWriter::new(ByteOrder::Little, false).write(&[first, second]).unwrap();
        let inv = inventory(&bytes).unwrap();
        assert_eq!(inv.embedded.xmp.as_deref(), Some("<first/>"));
        assert_eq!(inv.xmp.iter().map(|p| p.packet.as_str()).collect::<Vec<_>>(), ["<first/>", "<second/>"]);
    }

    #[test]
    fn jpeg_extension_thumbnail_cannot_hide_a_nested_packet() {
        let nested = simple_jpeg("<nested/>");
        let mut file = vec![0xff, 0xd8];
        file.extend(seg(0xe0, &[&b"JFXX\0\x10"[..], &nested].concat()));
        file.extend([0xff, 0xd9]);
        assert!(matches!(inventory(&file), Err(InventoryError::Incomplete(_))));
    }

    #[test]
    fn photoshop_tiff_iptc_requires_complete_datasets() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let file = |id: u16, stream: &[u8]| {
            let resources = [&b"8BIM"[..], &id.to_be_bytes(), &[0, 0], &(stream.len() as u32).to_be_bytes(), stream].concat();
            let ifd = IfdBuilder::new().with(tags::PHOTOSHOP_IMAGE_RESOURCES, Value::Byte(resources));
            TiffWriter::new(ByteOrder::Little, false).write(&[ifd]).unwrap()
        };
        assert!(matches!(inventory(&file(0x0424, b"<hidden/> ")), Err(InventoryError::Incomplete(_))));
        let city = b"\x1c\x02Z\0\x01A";
        assert_eq!(inventory(&file(0x0404, city)).unwrap().iptc, [city.to_vec()]);
        assert!(matches!(inventory(&file(0x0404, b"\x1c\x02Z\0\x02A")), Err(InventoryError::Unreadable(_))));
    }

    #[test]
    fn tiff_preview_metadata_is_included_or_refused_when_truncated() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let jpeg = simple_jpeg("<preview/>");
        let build = |offset| {
            let ifd = IfdBuilder::new()
                .with(tags::COMPRESSION, Value::Short(vec![6]))
                .with(tags::JPEG_INTERCHANGE_FORMAT, Value::Long(vec![offset]))
                .with(tags::JPEG_INTERCHANGE_FORMAT_LENGTH, Value::Long(vec![jpeg.len() as u32]));
            TiffWriter::new(ByteOrder::Little, false).write(&[ifd]).unwrap()
        };
        let mut file = build(build(0).len() as u32);
        file.extend(jpeg);
        assert!(inventory(&file).unwrap().xmp.iter().any(|entry| entry.packet == "<preview/>"));
        file.pop();
        assert!(matches!(inventory(&file), Err(InventoryError::Incomplete(_))));
    }

    #[test]
    fn jpeg_extension_link_is_namespace_aware_and_strict() {
        let guid = "0123456789ABCDEF0123456789ABCDEF";
        let missing = xmp(&format!("xmlns:note='http://ns.adobe.com/xmp/note/' note:HasExtendedXMP='{guid}'"));
        let mut jpeg = vec![0xff, 0xd8];
        jpeg.extend(standard(&missing));
        jpeg.extend_from_slice(&[0xff, 0xda, 0, 2, 1, 2, 3, 0xff, 0xd9]);
        assert!(matches!(inventory(&jpeg), Err(InventoryError::Incomplete(_))), "native reference needs its chunks");
        let extended = xmp("xmlns:dc='http://purl.org/dc/elements/1.1/' dc:title='x'");
        let mut jpeg = vec![0xff, 0xd8];
        jpeg.extend(standard(&missing));
        jpeg.extend(extension(guid.as_bytes(), (extended.len() + 1) as u32, 0, extended.as_bytes()));
        jpeg.extend_from_slice(&[0xff, 0xda, 0, 2, 1, 2, 3, 0xff, 0xd9]);
        assert!(inventory(&jpeg).is_err());
        // A foreign-namespace property is not an announcement, so no extension means complete.
        let foreign = xmp(&format!("xmlns:custom='urn:example:custom' custom:HasExtendedXMP='{guid}'"));
        let inv = inventory(&simple_jpeg(&foreign)).unwrap();
        assert_eq!(inv.xmp.len(), 1);
        // The same foreign packet plus an unlinked extension is refused.
        let mut jpeg = vec![0xff, 0xd8];
        jpeg.extend(standard(&foreign));
        jpeg.extend(extension(guid.as_bytes(), extended.len() as u32, 0, extended.as_bytes()));
        jpeg.extend_from_slice(&[0xff, 0xda, 0, 2, 1, 2, 3, 0xff, 0xd9]);
        assert!(inventory(&jpeg).is_err());
    }

    #[test]
    fn jpeg_rejects_truncated_metadata_and_malformed_xmp() {
        let mut jpeg = vec![0xff, 0xd8];
        jpeg.extend(standard("<not-xml"));
        assert!(matches!(inventory(&jpeg), Err(InventoryError::Incomplete(_))), "no scan/EOI");
        jpeg.extend_from_slice(&[0xff, 0xda, 0, 2, 1, 2, 3, 0xff, 0xd9]);
        assert!(matches!(inventory(&jpeg), Err(InventoryError::Unreadable(_))));

        // A complete SOS header with no scan data or EOI is not a complete JPEG.
        let mut jpeg = vec![0xff, 0xd8];
        jpeg.extend_from_slice(&[0xff, 0xda, 0, 2]);
        assert!(matches!(inventory(&jpeg), Err(InventoryError::Incomplete(_))));

        let mut jpeg = vec![0xff, 0xd8];
        jpeg.extend_from_slice(b"\xff\xe1\x00\x20short");
        assert!(matches!(inventory(&jpeg), Err(InventoryError::Incomplete(_))));
    }

    #[test]
    fn jpeg_inventories_metadata_after_scans_and_in_mpf_images() {
        let later = xmp("xmlns:photoshop='http://ns.adobe.com/photoshop/1.0/' photoshop:City='Rome'");
        let mut jpeg = simple_jpeg("");
        jpeg.pop();
        jpeg.pop();
        // continuation of scan data, then another APP1 before a second scan and final EOI
        jpeg.extend_from_slice(&[1, 2, 3]);
        jpeg.extend(standard(&later));
        jpeg.extend_from_slice(&[0xff, 0xda, 0, 2, 4, 5, 0xff, 0xd9]);
        let inv = inventory(&jpeg).unwrap();
        assert!(inv.xmp.iter().any(|entry| entry.packet == later));

        // MPF-appended image with its own XMP is inventoried too.
        let primary = simple_jpeg("");
        let secondary = simple_jpeg(&later);
        let combined = crate::mpf::write(&primary, &[(crate::mpf::GAIN_MAP, &secondary)]).unwrap();
        let inv = inventory(&combined).unwrap();
        assert!(inv.xmp.iter().any(|entry| entry.packet == later));
        // Unindexed bytes after EOI are refused.
        let mut trailing = primary.clone();
        trailing.extend_from_slice(b"JUNK");
        assert!(matches!(inventory(&trailing), Err(InventoryError::Incomplete(_))));
    }

    #[test]
    fn png_decodes_every_xmp_and_rejects_bad_compression_or_structure() {
        let clean = xmp("xmlns:photoshop='http://ns.adobe.com/photoshop/1.0/' photoshop:City=''");
        let located = xmp("xmlns:exif='http://ns.adobe.com/exif/1.0/' exif:GPSLatitude='37,46N'");
        for (packet, located) in [(clean.as_str(), false), (located.as_str(), true)] {
            let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
            png.extend(itxt(clean.as_bytes(), false));
            png.extend(itxt(packet.as_bytes(), true));
            png.extend(png_chunk(b"IEND", &[]));
            let inv = inventory(&png).unwrap();
            assert_eq!(inv.xmp.len(), 2);
            assert_eq!(inv.xmp[1].packet, packet);
            assert_eq!(crate::parse_xmp(&inv.xmp[1].packet).unwrap().has_location_metadata(), located);
        }

        let mut bad = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut field = b"XML:com.adobe.xmp\0\x01\x00\0\0".to_vec();
        field.extend_from_slice(b"not zlib");
        bad.extend(png_chunk(b"iTXt", &field));
        bad.extend(png_chunk(b"IEND", &[]));
        assert!(matches!(inventory(&bad), Err(InventoryError::Unreadable(_))));

        let mut unknown = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut field = b"XML:com.adobe.xmp\0\x02\x00\0\0".to_vec();
        field.extend_from_slice(b"x");
        unknown.extend(png_chunk(b"iTXt", &field));
        unknown.extend(png_chunk(b"IEND", &[]));
        assert!(matches!(inventory(&unknown), Err(InventoryError::Unreadable(_))));

        let mut truncated = b"\x89PNG\r\n\x1a\n".to_vec();
        truncated.extend(itxt(clean.as_bytes(), false));
        assert!(matches!(inventory(&truncated), Err(InventoryError::Incomplete(_))));
    }

    #[test]
    fn png_latin1_text_chunks_cannot_hide_xmp() {
        let packet = xmp("xmlns:exif='http://ns.adobe.com/exif/1.0/' exif:GPSLatitude='37,46N'");
        let png = |kind: &[u8; 4], keyword: &[u8], value: &[u8]| {
            [b"\x89PNG\r\n\x1a\n".to_vec(), png_chunk(kind, &[keyword, b"\0", value].concat()), png_chunk(b"IEND", &[])].concat()
        };
        let deflated = |method: u8| [&[method][..], &miniz_oxide::deflate::compress_to_vec_zlib(packet.as_bytes(), 6)].concat();
        const KEYWORD: &[u8] = b"XML:com.adobe.xmp";
        for file in [png(b"tEXt", KEYWORD, packet.as_bytes()), png(b"zTXt", KEYWORD, &deflated(0))] {
            let inv = inventory(&file).unwrap();
            assert_eq!(inv.xmp.iter().map(|x| &x.packet).collect::<Vec<_>>(), [&packet]);
        }
        for (kind, value) in [(b"tEXt", b"<x>\xff</x>".to_vec()), (b"zTXt", deflated(1)), (b"zTXt", b"\0not zlib".to_vec()), (b"zTXt", Vec::new())] {
            assert!(matches!(inventory(&png(kind, KEYWORD, &value)), Err(InventoryError::Unreadable(_))));
        }
        assert!(inventory(&png(b"tEXt", b"Comment", b"\xff")).unwrap().xmp.is_empty());
    }

    #[test]
    fn png_raw_profiles_cannot_hide_metadata() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let profile = |data: &[u8]| {
            let hex: Vec<String> = data.chunks(36).map(|line| line.iter().map(|b| format!("{b:02x}")).collect()).collect();
            format!("\nprofile\n{:8}\n{}\n", data.len(), hex.join("\n")).into_bytes()
        };
        let png = |kind: &[u8; 4], name: &str, text: &[u8]| {
            let deflated = || miniz_oxide::deflate::compress_to_vec_zlib(text, 6);
            let value = match kind {
                b"tEXt" => text.to_vec(),
                b"zTXt" => [vec![0], deflated()].concat(),
                _ => [vec![1, 0, 0, 0], deflated()].concat(),
            };
            let chunk = png_chunk(kind, &[b"Raw profile type ", name.as_bytes(), b"\0", &value].concat());
            [b"\x89PNG\r\n\x1a\n".to_vec(), chunk, png_chunk(b"IEND", &[])].concat()
        };
        let city = b"\x1c\x02\x5a\x00\x04Rome".to_vec();
        let resource = [b"8BIM\x04\x04\0\0\0\0\0\x09".to_vec(), city.clone(), vec![0]].concat();
        let tiff = TiffWriter::new(ByteOrder::Little, false).write(&[IfdBuilder::new().with(tags::MAKE, Value::Ascii("Canon".into()))]).unwrap();
        let exif = [b"Exif\0\0".to_vec(), tiff.clone()].concat();
        let packet = xmp("xmlns:photoshop='http://ns.adobe.com/photoshop/1.0/' photoshop:City='Rome'");
        let app1_xmp = [XMP_SIG, packet.as_bytes()].concat();
        for kind in [b"tEXt", b"zTXt", b"iTXt"] {
            let read = |name: &str, data: &[u8]| inventory(&png(kind, name, &profile(data)));
            for (name, data) in [("iptc", &city), ("iptc", &resource), ("8bim", &resource)] {
                assert_eq!(read(name, data).unwrap().iptc, std::slice::from_ref(&city), "{name}");
            }
            for (name, data) in [("exif", &exif), ("exif", &tiff), ("APP1", &exif)] {
                assert_eq!(read(name, data).unwrap().exif, std::slice::from_ref(&tiff), "{name}");
            }
            for (name, data) in [("xmp", packet.as_bytes()), ("APP1", &app1_xmp)] {
                assert_eq!(read(name, data).unwrap().xmp.iter().map(|x| &x.packet).collect::<Vec<_>>(), [&packet], "{name}");
            }
            assert_eq!(read("icc", b"colour"), Ok(MetadataInventory::default()));
            // A profile that cannot be identified or decoded whole is refused.
            assert!(read("APP7", b"unknown").is_err());
            assert!(read("APP1", b"unknown").is_err());
            let whole = String::from_utf8(profile(&city)).unwrap();
            for damaged in [whole.replace("1c", "1"), whole.replace("1c", "zz"), whole.replace("       9", "       8"), "iptc".into(), String::new()]
            {
                assert!(inventory(&png(kind, "iptc", damaged.as_bytes())).is_err(), "{damaged:?}");
            }
        }
    }

    #[test]
    fn png_text_without_a_keyword_separator_is_refused() {
        for kind in [b"tEXt", b"zTXt", b"iTXt"] {
            let png = |data: &[u8]| [b"\x89PNG\r\n\x1a\n".to_vec(), png_chunk(kind, data), png_chunk(b"IEND", &[])].concat();
            assert!(matches!(inventory(&png(b"XML:com.adobe.xmp")), Err(InventoryError::Incomplete(_))));
            assert_eq!(inventory(&png(b"Comment\0")), Ok(MetadataInventory::default()));
        }
    }

    #[test]
    fn previews_in_compressed_exif_are_scanned_beyond_the_file_size() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value};
        use std::io::Write;
        let packet = xmp("");
        let jpeg = simple_jpeg(&packet);
        let jpeg = [&jpeg[..2], &seg(0xfe, &[0; 4096]), &jpeg[2..]].concat();
        let tiff = TiffWriter::new(ByteOrder::Little, false).write(&[IfdBuilder::new().with(0xc123, Value::Undefined(jpeg.clone()))]).unwrap();
        let hex: String = tiff.iter().map(|b| format!("{b:02x}")).collect();
        let text = miniz_oxide::deflate::compress_to_vec_zlib(format!("\nexif\n{}\n{hex}\n", tiff.len()).as_bytes(), 9);
        let chunk = png_chunk(b"zTXt", &[&b"Raw profile type exif\0\0"[..], &text].concat());
        let png = [b"\x89PNG\r\n\x1a\n".to_vec(), chunk, png_chunk(b"IEND", &[])].concat();
        let mut brob = b"Exif".to_vec();
        brotli::CompressorWriter::new(&mut brob, 4096, 9, 22).write_all(&[&[0; 4][..], &tiff].concat()).unwrap();
        let brob = [&((brob.len() + 8) as u32).to_be_bytes()[..], b"brob", &brob].concat();
        let jxl = [b"\0\0\0\x0cJXL \r\n\x87\n".to_vec(), brob].concat();
        for file in [png, jxl] {
            assert!(file.len() < jpeg.len());
            assert_eq!(inventory(&file).unwrap().xmp.iter().map(|x| &x.packet).collect::<Vec<_>>(), [&packet]);
        }
    }

    #[test]
    fn raf_raw_block_metadata_is_collected_or_refused() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let (camera, hidden) = (xmp("n='camera'"), xmp("n='hidden'"));
        let jpeg = simple_jpeg(&camera);
        let raf = |block: &[u8], length: usize| {
            let mut file = b"FUJIFILMCCD-RAW 0201FF000000TEST".to_vec();
            file.resize(120, 0);
            for (at, value) in [(84, 120), (88, jpeg.len()), (100, 120 + jpeg.len()), (104, length)] {
                file[at..at + 4].copy_from_slice(&(value as u32).to_be_bytes());
            }
            [file, jpeg.clone(), block.to_vec()].concat()
        };
        let tiff = |root: IfdBuilder| TiffWriter::new(ByteOrder::Little, false).write(&[root]).unwrap();
        let read = |block: &[u8]| inventory(&raf(block, block.len()));
        let raw_ifd = |ifd: IfdBuilder| {
            let mut root = IfdBuilder::new();
            root.set_child(0xf000, ifd);
            tiff(root)
        };
        let located = || IfdBuilder::new().with(tags::XMP, Value::Byte(hidden.clone().into_bytes()));
        for block in [tiff(located()), raw_ifd(located())] {
            let inv = read(&block).unwrap();
            assert_eq!(inv.xmp.iter().map(|x| &x.packet).collect::<Vec<_>>(), [&camera, &hidden]);
            assert!(matches!(inventory(&raf(&block, block.len() + 1)), Err(InventoryError::Incomplete(_))));
        }
        // Sensor fields alone, and the block of an older body that is not a TIFF, hold no metadata.
        for block in [raw_ifd(IfdBuilder::new().with(0xf001, Value::Long(vec![6000]))), b"older sensor data".to_vec()] {
            assert_eq!(read(&block).unwrap().xmp.len(), 1);
        }
        let mut exif = IfdBuilder::new();
        exif.set_child(tags::EXIF_IFD, IfdBuilder::new().with(tags::ISO_SPEED, Value::Short(vec![100])));
        for block in [tiff(exif.clone()), raw_ifd(exif), tiff(IfdBuilder::new().with(0xf000, Value::Long(vec![u32::MAX])))] {
            assert!(matches!(read(&block), Err(InventoryError::Incomplete(_))));
        }
    }

    #[test]
    fn repeated_raf_raw_directories_are_read_once() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let packet = xmp("");
        let jpeg = [0xff, 0xd8, 0xff, 0xd9];
        let read = |block: &[u8]| {
            let mut file = b"FUJIFILMCCD-RAW 0201FF000000TEST".to_vec();
            file.resize(120, 0);
            for (at, value) in [(84, 120), (88, jpeg.len()), (100, 120 + jpeg.len()), (104, block.len())] {
                file[at..at + 4].copy_from_slice(&(value as u32).to_be_bytes());
            }
            inventory(&[&file[..], &jpeg, block].concat())
        };
        let write = |at: u32| {
            let mut first = IfdBuilder::new();
            first.set_child(0xf000, IfdBuilder::new().with(tags::XMP, Value::Byte(packet.clone().into_bytes())));
            let second = IfdBuilder::new().with(0xf000, Value::Long(vec![at]));
            TiffWriter::new(ByteOrder::Little, false).write(&[first, second]).unwrap()
        };
        let at = craft_tiff::Tiff::parse(&write(8)).unwrap().ifds[0].u64(0xf000).unwrap();
        assert_eq!(read(&write(at as u32)).unwrap().xmp.len(), 1);
        assert!(matches!(read(&write(8)), Err(InventoryError::Incomplete(_))));
    }

    #[test]
    fn decoded_bytes_that_are_not_kept_use_the_decode_budget() {
        use std::io::Write;
        let packet = xmp("");
        let padded = [packet.as_bytes(), &[0; 4096]].concat();
        let mut brob = b"xml ".to_vec();
        brotli::CompressorWriter::new(&mut brob, 4096, 9, 22).write_all(&padded).unwrap();
        let brob = [&((brob.len() + 8) as u32).to_be_bytes()[..], b"brob", &brob].concat();
        let blank = format!("\n8bim\n0\n{}", " ".repeat(4096));
        let profile = [&b"Raw profile type 8bim\0\0"[..], &miniz_oxide::deflate::compress_to_vec_zlib(blank.as_bytes(), 9)].concat();
        for (count, fits) in [(2, true), (3, false)] {
            let mut builder = InventoryBuilder::new(0);
            builder.decode_remaining = 2 * padded.len();
            let jxl = [&b"\0\0\0\x0cJXL \r\n\x87\n"[..], &brob.repeat(count)].concat();
            assert_eq!(jxl_inventory_into(&jxl, 0, &mut builder).is_err(), !fits, "{count} brob boxes");
            let mut builder = InventoryBuilder::new(0);
            builder.decode_remaining = 2 * blank.len();
            let last = (0..count).map(|_| png_text_inventory(b"zTXt", &profile, &mut builder)).last().unwrap();
            assert_eq!(last.is_err(), !fits, "{count} raw profiles");
        }
    }

    #[test]
    fn apple_maker_notes_are_inspected() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let read = |next: u32| {
            // Offsets in the note count from its start: the text begins after the directory.
            let mut note = b"Apple iOS\0\0\x01MM\0\x02".to_vec();
            note.extend(b"\0\x01\0\x09\0\0\0\x01\0\0\0\x0e");
            note.extend(b"\0\x11\0\x02\0\0\0\x08\0\0\0\x2c");
            note.extend(next.to_be_bytes());
            note.extend(b"content\0");
            let mut root = IfdBuilder::new().with(tags::MAKE, Value::Ascii("Apple".into()));
            root.set_child(tags::EXIF_IFD, IfdBuilder::new().with(tags::MAKER_NOTE, Value::Undefined(note)));
            let tiff = TiffWriter::new(ByteOrder::Big, false).write(&[root]).unwrap();
            let app1 = seg(0xe1, &[&b"Exif\0\0"[..], &tiff].concat());
            (inventory(&[&[0xff, 0xd8][..], &app1, &[0xff, 0xd9]].concat()), tiff)
        };
        let (inv, tiff) = read(0);
        assert_eq!(inv.unwrap().exif, [tiff]);
        // A directory that cannot be read whole is searched like the note of an unknown vendor.
        read(14).0.unwrap();
    }

    #[test]
    fn unreadable_maker_notes_are_searched_for_metadata() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let read = |note: &[u8]| {
            let mut root = IfdBuilder::new();
            root.set_child(tags::EXIF_IFD, IfdBuilder::new().with(tags::MAKER_NOTE, Value::Undefined(note.to_vec())));
            inventory(&TiffWriter::new(ByteOrder::Little, false).write(&[root]).unwrap())
        };
        let private = b"HDRP\x02 private vendor data".as_slice();
        assert_eq!(read(private).unwrap().exif.len(), 1);
        let packet = xmp("");
        let resource = b"8BIM\x04\x04\0\0\0\0\0\x06\x1c\x02\x5a\x00\x01A";
        // The start of an IPTC dataset, by chance, in binary data is not one.
        read(b"HDRP\x02\x1c\x02\x5a\x00\x04\x00\x01\x02\x03").unwrap();
        for hidden in [packet.as_bytes(), b"Exif\0\0II*\0", resource, &simple_jpeg(&packet), b"\x1c\x02\x5a\x00\x04Rome"] {
            assert!(matches!(read(&[private, hidden].concat()), Err(InventoryError::Incomplete(_))));
        }
        // These vendors keep pointers to previews in the note, so a damaged one is not passed over.
        for vendor in [b"Nikon\0\x02\x10\0\0".as_slice(), b"OLYMPUS\0II\x03\0", b"OM SYSTEM\0\0\0II", b"PENTAX \0II", b"AOC\0II"] {
            assert!(matches!(read(&[vendor, b"damaged"].concat()), Err(InventoryError::Incomplete(_))));
        }
    }

    #[test]
    fn overlapping_cr3_preview_padding_is_charged_before_it_is_read() {
        // Every header claims the same padding, up to the end of the file.
        const COUNT: usize = 64;
        let jpeg = [0xff, 0xd8, 0xff, 0xd9];
        let size = COUNT * 28 + 100_000;
        let mut region = Vec::new();
        for i in 0..COUNT {
            region.extend(((size - i * 28) as u32).to_be_bytes());
            region.extend(b"PRVW");
            region.extend([0; 12]);
            // The JPEG reaches past the headers that follow, so only padding is left after it.
            region.extend(((COUNT - i - 1) as u32 * 28 + 4).to_be_bytes());
            region.extend(jpeg);
        }
        region.resize(size, 0);
        let bx = |kind: &[u8], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat();
        let file = [bx(b"ftyp", b"crx \0\0\0\0crx "), bx(b"uuid", &[&[0x85; 16][..], &region].concat())].concat();
        let Err(InventoryError::Incomplete(reason)) = inventory(&file) else { panic!("overlapping previews were accepted") };
        assert!(reason.contains("exceed file size"), "refused by the budget: {reason}");
    }

    #[test]
    fn timed_exif_without_a_next_directory_field_is_read() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let packet = xmp("");
        let bx = |kind: &[u8], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat();
        let read = |tiff: &[u8]| {
            let item = [&((tiff.len() + 8) as u32).to_le_bytes()[..], &0x927cu32.to_le_bytes(), tiff].concat();
            let sample = [&((item.len() + 12) as u32).to_le_bytes()[..], &[8, 0, 0, 0, 0, 0, 0, 0], &item].concat();
            let ftyp = bx(b"ftyp", b"crx \0\0\0\0crx ");
            let words = |words: &[u32]| words.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>();
            let stbl = [
                bx(b"stsd", &[&words(&[0, 1])[..], &bx(b"CTMD", &[])].concat()),
                bx(b"stsc", &words(&[0, 1, 1, 1, 1])),
                bx(b"stsz", &words(&[0, 0, 1, sample.len() as u32])),
                bx(b"stco", &words(&[0, 1, ftyp.len() as u32 + 8])),
            ];
            let trak = bx(b"trak", &bx(b"mdia", &bx(b"minf", &bx(b"stbl", &stbl.concat()))));
            inventory(&[ftyp, bx(b"mdat", &sample), bx(b"moov", &trak)].concat())
        };
        // Cameras put the first value, or the end of the block, right after the last entry.
        let mut unlinked = b"II*\0\x08\0\0\0\x01\0\xbc\x02\x01\0".to_vec();
        unlinked.extend((packet.len() as u32).to_le_bytes());
        unlinked.extend(22u32.to_le_bytes());
        unlinked.extend(packet.as_bytes());
        assert_eq!(read(&unlinked).unwrap().xmp.iter().map(|x| &x.packet).collect::<Vec<_>>(), [&packet]);
        let inline = b"II*\0\x08\0\0\0\x01\0\x01\0\x03\0\x01\0\0\0\x07\0\0\0";
        assert_eq!(read(inline).unwrap().exif, [inline.to_vec()]);
        // Small numbers in a first value (an exposure time, the offset of the directory itself) are not links.
        for numerator in [1u32, 2, 4, 8, 10, 13, 22, 30] {
            let mut exposure = b"II*\0\x08\0\0\0\x02\0\x9a\x82\x05\0\x01\0\0\0\x22\0\0\0\x9d\x82\x05\0\x01\0\0\0\x2a\0\0\0".to_vec();
            exposure.extend([numerator, 60, 28, 10].iter().flat_map(|v| v.to_le_bytes()));
            assert_eq!(read(&exposure).unwrap().exif, [exposure], "numerator {numerator}");
        }
        // The bytes of a value that also link to a directory are ambiguous.
        let mut shared = b"II*\0\x08\0\0\0\x01\0\x01\0\x01\0\x05\0\0\0\x16\0\0\0".to_vec();
        shared.extend(32u32.to_le_bytes());
        shared.extend([0; 6]);
        shared.extend(b"\x01\0\xbb\x83\x07\0\x09\0\0\0\x32\0\0\0\0\0\0\0\x1c\x02\x5a\x00\x04Rome");
        assert!(matches!(read(&shared), Err(InventoryError::Incomplete(_))));
        // A next field that no value covers is still a link to follow, or to refuse when it is broken.
        let mut linked =
            TiffWriter::new(ByteOrder::Little, false).write(&[IfdBuilder::new().with(tags::ISO_SPEED, Value::Short(vec![100]))]).unwrap();
        let next = linked.len() - 4;
        read(&linked).unwrap();
        linked[next] = 0xff;
        assert!(matches!(read(&linked), Err(InventoryError::Incomplete(_))));
    }

    #[test]
    fn jxl_compressed_boxes_that_are_not_inspected_are_refused() {
        use std::io::Write;
        let bx = |kind: &[u8], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat();
        let read = |boxes: &[u8]| inventory(&[&b"\0\0\0\x0cJXL \r\n\x87\n"[..], boxes].concat());
        // A JPEG kept losslessly has the segments that are not Exif or XMP in here, IPTC among them.
        let segment = seg(0xed, b"Photoshop 3.0\08BIM\x04\x04\0\0\0\0\0\x0a\x1c\x02\x5a\x00\x04Rome\0");
        let mut packed = Vec::new();
        brotli::CompressorWriter::new(&mut packed, 4096, 9, 22).write_all(&[&b"Photoshop 3.1 8BIN Rome ".repeat(40), &segment[..]].concat()).unwrap();
        assert!(!packed.windows(13).any(|bytes| bytes == b"Photoshop 3.0"), "the marker is only visible once decoded");
        for hidden in [bx(b"jbrd", &packed), bx(b"brob", &[b"jumb", &packed[..]].concat())] {
            assert!(matches!(read(&hidden), Err(InventoryError::Incomplete(_))));
        }
        assert_eq!(read(&bx(b"jxlc", &[0xff, 0x0a, 1, 2])), Ok(MetadataInventory::default()));
    }

    #[test]
    fn cr3_xmp_boxes_below_the_top_level_are_not_skipped() {
        let packet = xmp("");
        let bx = |kind: &[u8], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat();
        let file = |body: Vec<u8>| [bx(b"ftyp", b"crx \0\0\0\0crx "), body].concat();
        let hidden = bx(b"uuid", &[&XMP_UUID[..], packet.as_bytes()].concat());
        let inv = inventory(&file(bx(b"moov", &hidden))).unwrap();
        assert_eq!(inv.xmp.iter().map(|x| &x.packet).collect::<Vec<_>>(), [&packet]);
        for holder in [bx(b"moov", &bx(b"udta", &hidden)), bx(b"uuid", &[&[0x85; 16][..], &hidden].concat())] {
            assert!(matches!(inventory(&file(holder)), Err(InventoryError::Incomplete(_))));
        }
        assert!(inventory(&file(bx(b"mdat", &hidden))).unwrap().xmp.is_empty());
    }

    #[test]
    fn unresolved_extension_references_are_refused_in_every_container() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let bx = |kind: &[u8], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat();
        let files = |packet: &str| {
            let packet = packet.as_bytes();
            let mut webp = [b"WEBPXMP ".to_vec(), (packet.len() as u32).to_le_bytes().to_vec(), packet.to_vec()].concat();
            webp.resize(webp.len().next_multiple_of(2), 0);
            let tiff = IfdBuilder::new().with(tags::XMP, Value::Byte(packet.to_vec()));
            [
                [b"\x89PNG\r\n\x1a\n".to_vec(), itxt(packet, false), png_chunk(b"IEND", &[])].concat(),
                [b"RIFF".to_vec(), (webp.len() as u32).to_le_bytes().to_vec(), webp].concat(),
                TiffWriter::new(ByteOrder::Little, false).write(&[tiff]).unwrap(),
                [bx(b"ftyp", b"crx \0\0\0\0crx "), bx(b"uuid", &[&XMP_UUID[..], packet].concat())].concat(),
                [b"\0\0\0\x0cJXL \r\n\x87\n".to_vec(), bx(b"xml ", packet)].concat(),
            ]
        };
        let linked = xmp("xmlns:xmpNote='http://ns.adobe.com/xmp/note/' xmpNote:HasExtendedXMP='0123456789ABCDEF0123456789ABCDEF'");
        let foreign = xmp("xmlns:n='http://ns.example.com/' n:HasExtendedXMP='0123456789ABCDEF0123456789ABCDEF'");
        for (i, (linked, foreign)) in files(&linked).iter().zip(files(&foreign)).enumerate() {
            assert!(matches!(inventory(linked), Err(InventoryError::Incomplete(_))), "container {i}");
            assert_eq!(inventory(&foreign).unwrap().xmp.len(), 1, "container {i}");
        }
    }

    #[test]
    fn webp_walks_to_the_riff_end_or_refuses() {
        let packet = xmp("xmlns:photoshop='http://ns.adobe.com/photoshop/1.0/' photoshop:City='Rome'");
        let mut webp = b"RIFF\0\0\0\0WEBP".to_vec();
        webp.extend_from_slice(b"VP8X");
        webp.extend_from_slice(&10u32.to_le_bytes());
        webp.extend_from_slice(&[0; 10]);
        webp.extend_from_slice(b"XMP ");
        webp.extend_from_slice(&(packet.len() as u32).to_le_bytes());
        webp.extend_from_slice(packet.as_bytes());
        if packet.len() % 2 == 1 {
            webp.push(0);
        }
        let size = (webp.len() - 8) as u32;
        webp[4..8].copy_from_slice(&size.to_le_bytes());
        let inv = inventory(&webp).unwrap();
        assert_eq!(inv.xmp.len(), 1);
        assert_eq!(inv.xmp[0].packet, packet);
        webp.pop();
        assert!(matches!(inventory(&webp), Err(InventoryError::Incomplete(_))));
    }

    #[test]
    fn tiff_collects_xmp_and_reports_incomplete_structures() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let packet = xmp("xmlns:photoshop='http://ns.adobe.com/photoshop/1.0/' photoshop:City='Rome'");
        let mut ifd = IfdBuilder::new();
        ifd.set(tags::MAKE, Value::Ascii("Camera".into()));
        ifd.set(tags::XMP, Value::Byte(packet.as_bytes().to_vec()));
        let tiff = TiffWriter::new(ByteOrder::Little, false).write(&[ifd]).unwrap();
        let inv = inventory(&tiff).unwrap();
        assert_eq!(inv.xmp.len(), 1);
        assert_eq!(inv.xmp[0].packet, packet);
        assert_eq!(inv.exif, vec![tiff.clone()]);
        assert!(matches!(inventory(&tiff[..tiff.len() - 2]), Err(InventoryError::Incomplete(_)) | Err(InventoryError::Unreadable(_))));
    }

    #[test]
    fn raf_cr3_and_jxl_inventories_cover_their_metadata_and_refuse_damage() {
        let packet = xmp("xmlns:photoshop='http://ns.adobe.com/photoshop/1.0/' photoshop:City='Rome'");
        // RAF's embedded JPEG is its metadata container.
        let jpeg = simple_jpeg(&packet);
        let mut raf = b"FUJIFILMCCD-RAW 0201FF000000TEST".to_vec();
        raf.resize(120, 0);
        raf[84..88].copy_from_slice(&120u32.to_be_bytes());
        raf[88..92].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
        raf.extend_from_slice(&jpeg);
        let inv = inventory(&raf).unwrap();
        assert_eq!(inv.xmp.len(), 1);
        assert_eq!(inv.xmp[0].packet, packet);
        let mut short = raf.clone();
        short[88..92].copy_from_slice(&(jpeg.len() as u32 + 1).to_be_bytes());
        assert!(matches!(inventory(&short), Err(InventoryError::Incomplete(_))));

        // CR3: ftyp + an XMP uuid box, and a CR3 with no metadata is still complete.
        let bx = |kind: &[u8], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat();
        let mut cr3 = bx(b"ftyp", b"crx \0\0\0\0crx ");
        let uuid_body = [&XMP_UUID[..], packet.as_bytes()].concat();
        cr3.extend(bx(b"uuid", &uuid_body));
        let inv = inventory(&cr3).unwrap();
        assert_eq!(inv.xmp.len(), 1);
        assert_eq!(inv.xmp[0].packet, packet);
        assert!(matches!(inventory(&cr3[..cr3.len() - 1]), Err(InventoryError::Incomplete(_))));

        // JPEG XL container: plain xml box, then malformed brotli.
        let mut jxl = b"\0\0\0\x0cJXL \r\n\x87\n".to_vec();
        jxl.extend(bx(b"ftyp", b"jxl \0\0\0\0jxl "));
        jxl.extend(bx(b"xml ", packet.as_bytes()));
        let inv = inventory(&jxl).unwrap();
        assert_eq!(inv.xmp.len(), 1);
        assert_eq!(inv.xmp[0].packet, packet);
        let mut bad = jxl.clone();
        bad.extend(bx(b"brob", b"xml \xff\xff\xff\xff"));
        assert!(matches!(inventory(&bad), Err(InventoryError::Unreadable(_))));
        assert!(matches!(inventory(&jxl[..jxl.len() - 1]), Err(InventoryError::Incomplete(_))));
    }

    #[test]
    fn cr3_previews_and_timed_exif_are_inventoried() {
        let packet = xmp("xmlns:photoshop='http://ns.adobe.com/photoshop/1.0/' photoshop:City='Rome'");
        let preview_jpeg = simple_jpeg(&packet);
        let bx = |kind: &[u8], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat();
        let preview_body = [
            &0u32.to_be_bytes()[..],
            &0u16.to_be_bytes(),
            &16u16.to_be_bytes(),
            &16u16.to_be_bytes(),
            &0u16.to_be_bytes(),
            &(preview_jpeg.len() as u32).to_be_bytes(),
            preview_jpeg.as_slice(),
        ]
        .concat();
        let mut cr3 = bx(b"ftyp", b"crx \0\0\0\0crx ");
        cr3.extend(bx(b"PRVW", &preview_body));
        let inv = inventory(&cr3).unwrap();
        assert!(inv.xmp.iter().any(|entry| entry.packet == packet), "PRVW JPEG metadata is inventoried");

        // THMB holds the length four bytes earlier: version, width, height, length, 1, 0, JPEG.
        let thumbnail = |jpeg: &[u8]| [&[0, 0, 0, 0, 0, 160, 0, 120][..], &(jpeg.len() as u32).to_be_bytes(), &[0, 1, 0, 0], jpeg].concat();
        let preview_body = thumbnail(&preview_jpeg);
        let top = [bx(b"ftyp", b"crx \0\0\0\0crx "), bx(b"THMB", &preview_body)].concat();
        assert!(inventory(&top).unwrap().xmp.iter().any(|entry| entry.packet == packet));

        let canon = [&CANON_UUID[..], &bx(b"THMB", &preview_body)].concat();
        let cr3 = [bx(b"ftyp", b"crx \0\0\0\0crx "), bx(b"moov", &bx(b"uuid", &canon))].concat();
        let inv = inventory(&cr3).unwrap();
        assert!(inv.xmp.iter().any(|entry| entry.packet == packet), "THMB JPEG metadata is inventoried");
        // Another codec, a wrong length and unexplained bytes after the JPEG are refused; padding is not.
        let read = |body: &[u8]| inventory(&[bx(b"ftyp", b"crx \0\0\0\0crx "), bx(b"THMB", body)].concat());
        read(&[&preview_body[..], &[0; 3]].concat()).unwrap();
        for body in [thumbnail(b"hvcC"), [&preview_body[..], b"x"].concat(), preview_body[..preview_body.len() - 1].to_vec()] {
            assert!(read(&body).is_err());
        }

        // A CTMD track sample with an Exif TIFF block reaches the inventory.
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let tiff = TiffWriter::new(ByteOrder::Little, false).write(&[IfdBuilder::new().with(tags::MAKE, Value::Ascii("Canon".into()))]).unwrap();
        let mut item = ((tiff.len() + 8) as u32).to_le_bytes().to_vec();
        item.extend_from_slice(&0x8769u32.to_le_bytes());
        item.extend_from_slice(&tiff);
        let mut sample = vec![0u8; 12];
        sample[0..4].copy_from_slice(&((12 + item.len()) as u32).to_le_bytes());
        sample[4..6].copy_from_slice(&7u16.to_le_bytes());
        sample.extend(item);
        let build = |offset: u64| {
            let stsd = bx(b"stsd", &[&[0u8, 0, 0, 0, 0, 0, 0, 1][..], &bx(b"CTMD", &[])].concat());
            let stsc =
                bx(b"stsc", &[&[0u8, 0, 0, 0][..], &1u32.to_be_bytes(), &1u32.to_be_bytes(), &1u32.to_be_bytes(), &1u32.to_be_bytes()].concat());
            let stsz = bx(b"stsz", &[&[0u8, 0, 0, 0][..], &0u32.to_be_bytes(), &1u32.to_be_bytes(), &(sample.len() as u32).to_be_bytes()].concat());
            let co64 = bx(b"co64", &[&[0u8, 0, 0, 0][..], &1u32.to_be_bytes(), &offset.to_be_bytes()].concat());
            let stbl = bx(b"stbl", &[stsd, stsc, stsz, co64].concat());
            let trak = bx(b"trak", &bx(b"mdia", &bx(b"minf", &stbl)));
            bx(b"moov", &trak)
        };
        let ftyp = bx(b"ftyp", b"crx \0\0\0\0crx ");
        let trial = build(0);
        let sample_at = (ftyp.len() + trial.len() + 8) as u64;
        let mut file = ftyp;
        file.extend(build(sample_at));
        file.extend(bx(b"mdat", &sample));
        let inv = inventory(&file).unwrap();
        assert_eq!(inv.exif, vec![tiff]);
    }

    #[test]
    fn cr3_previews_in_any_box_outside_media_data_are_inventoried() {
        let packet = xmp("xmlns:photoshop='http://ns.adobe.com/photoshop/1.0/' photoshop:City='Rome'");
        let bx = |kind: &[u8], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat();
        let ftyp = bx(b"ftyp", b"crx \0\0\0\0crx ");
        let jpeg = simple_jpeg(&packet);
        for kind in [b"THMB", b"PRVW"] {
            let preview = |jpeg: &[u8]| {
                let (before, after) = if kind == b"THMB" { (8, 4) } else { (12, 0) };
                [&vec![0; before][..], &(jpeg.len() as u32).to_be_bytes(), &vec![0; after], jpeg].concat()
            };
            // A leading field, as some vendor uuid boxes have, means the body is not a plain box list.
            for prefix in [&[][..], &[0, 0, 0, 0, 0, 0, 0, 1]] {
                let uuid = |jpeg: &[u8]| bx(b"uuid", &[&[0x85; 16][..], prefix, &bx(kind, &preview(jpeg))].concat());
                for file in [[ftyp.clone(), uuid(&jpeg)].concat(), [ftyp.clone(), bx(b"mdat", &[0; 9]), bx(b"moov", &uuid(&jpeg))].concat()] {
                    assert_eq!(inventory(&file).unwrap().xmp.iter().map(|x| &x.packet).collect::<Vec<_>>(), [&packet]);
                }
                // A preview that cannot be walked to its end is refused, not skipped.
                assert!(matches!(inventory(&[ftyp.clone(), uuid(&jpeg[..jpeg.len() - 2])].concat()), Err(InventoryError::Incomplete(_))));
            }
            // Pixel data that looks like a preview box is not one.
            assert!(inventory(&[ftyp.clone(), bx(b"mdat", &bx(kind, &preview(&jpeg)))].concat()).unwrap().xmp.is_empty());
        }
    }

    #[test]
    fn cr3_metadata_keeps_file_order_and_the_merged_projection() {
        use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags};
        let bx = |kind: &[u8], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat();
        let city = |name: &str| xmp(&format!("xmlns:photoshop='http://ns.adobe.com/photoshop/1.0/' photoshop:City='{name}'"));
        let tiff =
            |make: &str| TiffWriter::new(ByteOrder::Little, false).write(&[IfdBuilder::new().with(tags::MAKE, Value::Ascii(make.into()))]).unwrap();
        let (first, second) = (city("first"), city("second"));
        let app1 = seg(0xe1, &[b"Exif\0\0".to_vec(), tiff("preview")].concat());
        let jpeg = simple_jpeg(&first);
        let jpeg = [&jpeg[..2], &app1, &jpeg[2..]].concat();
        let preview = bx(b"PRVW", &[&[0; 12][..], &(jpeg.len() as u32).to_be_bytes(), &jpeg].concat());
        let main = bx(b"uuid", &[&XMP_UUID[..], second.as_bytes()].concat());
        let moov = bx(b"moov", &bx(b"uuid", &[&CANON_UUID[..], &bx(b"CMT1", &tiff("camera"))].concat()));
        for preview_first in [true, false] {
            let mut parts = [preview.clone(), moov.clone(), main.clone()];
            let (mut packets, mut blocks) = (vec![&first, &second], vec![tiff("preview"), tiff("camera")]);
            if !preview_first {
                parts.rotate_left(1);
                packets.reverse();
                blocks.reverse();
            }
            let inv = inventory(&[bx(b"ftyp", b"crx \0\0\0\0crx "), parts.concat()].concat()).unwrap();
            assert_eq!(inv.xmp.iter().map(|x| &x.packet).collect::<Vec<_>>(), packets);
            assert_eq!(inv.embedded.xmp.as_ref(), Some(packets[0]));
            assert_eq!(inv.exif, blocks);
            let merged = crate::read_exif(inv.embedded.exif.as_deref().unwrap());
            assert_eq!(merged.make.as_deref(), Some("camera"), "the camera's merged Exif stays the projection");
        }
    }

    #[test]
    fn unsupported_containers_are_explicitly_refused() {
        assert_eq!(inventory(b"GIF89a"), Err(InventoryError::Unsupported));
        assert_eq!(inventory(b"BM\0\0\0\0"), Err(InventoryError::Unsupported));
        assert_eq!(inventory(&[0xff, 0x0a, 1, 2, 3]), Err(InventoryError::Unsupported));
    }
}
