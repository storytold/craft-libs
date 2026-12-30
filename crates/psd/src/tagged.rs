//! Additional layer information ("tagged blocks").
//!
//! Every block is stored raw (signature, key, data and the exact padding that
//! followed it in the file) so unknown and partially-understood blocks
//! round-trip byte for byte. [`TaggedBlock::parsed`] offers typed views of
//! simple, well-known keys.

use crate::blend::BlendMode;
use crate::descriptor::UnicodeString;
use crate::error::{PsdError, Result};
use crate::header::Version;
use crate::io::{Reader, Sink, WriteExt};

/// Keys whose length field is 8 bytes in PSB files: the thirteen the Adobe
/// specification lists, plus keys Photoshop also writes with 8-byte lengths
/// although the specification omits them (observed in real PSB files, e.g.
/// `lnkE` and `cinf` in the ag-psd test set, and expected by other PSB
/// readers such as psd-tools). Reading one of these with a 4-byte length
/// misaligns every block after it (photocraft#200).
pub const PSB_LONG_KEYS: [&[u8; 4]; 21] = [
    b"LMsk", b"Lr16", b"Lr32", b"Layr", b"Mt16", b"Mt32", b"Mtrn", b"Alph", b"FMsk", b"lnk2", b"FEid", b"FXid", b"PxSD", // spec
    b"lnk3", b"lnkE", b"pths", b"extd", b"extn", b"FELS", b"cinf", b"artd", // observed
];

/// Returns `true` if `key` uses an 8-byte length in `version`.
pub fn uses_long_length(version: Version, key: &[u8; 4]) -> bool {
    version.is_psb() && PSB_LONG_KEYS.contains(&key)
}

/// A tagged block, stored raw.
///
/// A file parsed by [`PsdFile::from_source_deferring`](crate::PsdFile::from_source_deferring) may
/// leave a large block's data in the source (`stored`, with `data` empty); equality compares the
/// bytes wherever they are.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TaggedBlock {
    /// `8BIM` or `8B64`.
    pub signature: [u8; 4],
    /// Four-character key.
    pub key: [u8; 4],
    /// Block data exactly as covered by the length field.
    pub data: Vec<u8>,
    /// Bytes that followed the data before the next block. `None` means
    /// "default": zero-pad to a multiple of four for global blocks, two for
    /// layer blocks. Parsing yields `None` whenever
    /// the stored padding equals the default, so the model stays canonical.
    pub padding: Option<Vec<u8>>,
    /// Where the data is when it was left in the source. (Not serialized: load it first.)
    #[cfg_attr(feature = "serde", serde(skip))]
    pub stored: Option<crate::source::Stored>,
}

impl PartialEq for TaggedBlock {
    fn eq(&self, other: &Self) -> bool {
        if self.signature != other.signature
            || self.key != other.key
            || self.padding != other.padding
            || self.encoded_data_len() != other.encoded_data_len()
        {
            return false;
        }
        // The same bytes of the same source (a clone): equal without reading them, even when
        // the source can no longer be read.
        if let (Some(a), Some(b)) = (&self.stored, &other.stored)
            && a.same_range(b)
        {
            return true;
        }
        match (self.encoded(), other.encoded()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for TaggedBlock {}

/// Layer section divider type (`lsct`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SectionType {
    /// 0: any other type of layer.
    Other,
    /// 1: open folder.
    OpenFolder,
    /// 2: closed folder.
    ClosedFolder,
    /// 3: bounding section divider (hidden in the UI; marks the group end
    /// in bottom-to-top order).
    BoundingDivider,
    /// Unknown value.
    Unknown(u32),
}

impl SectionType {
    /// From stored value.
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => SectionType::Other,
            1 => SectionType::OpenFolder,
            2 => SectionType::ClosedFolder,
            3 => SectionType::BoundingDivider,
            v => SectionType::Unknown(v),
        }
    }
    /// Stored value.
    pub fn as_u32(self) -> u32 {
        match self {
            SectionType::Other => 0,
            SectionType::OpenFolder => 1,
            SectionType::ClosedFolder => 2,
            SectionType::BoundingDivider => 3,
            SectionType::Unknown(v) => v,
        }
    }
    /// `true` for open or closed folders.
    pub fn is_folder(self) -> bool {
        matches!(self, SectionType::OpenFolder | SectionType::ClosedFolder)
    }
}

/// Section divider setting (`lsct` / `lsdk`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SectionDivider {
    /// Divider type.
    pub kind: SectionType,
    /// Group blend mode (present if length >= 12).
    pub blend_mode: Option<BlendMode>,
    /// Sub type: 0 normal, 1 scene group (present if length >= 16).
    pub sub_type: Option<u32>,
}

/// Typed view of a known block.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum BlockData<'a> {
    /// `luni`
    UnicodeName(String),
    /// `lsct` / `lsdk`
    SectionDivider(SectionDivider),
    /// `lyid`
    LayerId(u32),
    /// `lnsr`
    NameSource([u8; 4]),
    /// `clbl`
    BlendClippedAsGroup(bool),
    /// `infx`
    BlendInteriorElements(bool),
    /// `knko`: 0 none, 1 shallow, 2 deep.
    Knockout(u8),
    /// `tsly`: Transparency Shapes Layer.
    TransparencyShapes(bool),
    /// `lmgm`: Layer Mask Hides Effects ("layer mask as global mask").
    LayerMaskHidesEffects(bool),
    /// `vmgm`: Vector Mask Hides Effects.
    VectorMaskHidesEffects(bool),
    /// `lspf`: bit 0 transparency, bit 1 composite, bit 2 position locked.
    Protection(u32),
    /// `lclr`: sheet color index (0 none, 1 red, 2 orange, 3 yellow, 4 green,
    /// 5 blue, 6 violet, 7 gray).
    SheetColor(u16),
    /// `iOpa`
    FillOpacity(u8),
    /// `shmd`: metadata setting, raw.
    MetadataSetting(&'a [u8]),
}

impl TaggedBlock {
    /// A new `8BIM` block with default padding.
    pub fn new(key: [u8; 4], data: Vec<u8>) -> Self {
        TaggedBlock { signature: *b"8BIM", key, data, padding: None, stored: None }
    }

    /// `true` for `MIB8` / `46B8`: the signatures [`crate::tiff`] gives a block whose data was
    /// kept verbatim from a little-endian TIFF because its layout is unknown. Such a block is
    /// written back exactly into a little-endian TIFF, and cannot go into a big-endian file
    /// (a PSD) without being dropped: see [`Self::is_foreign_order`].
    pub fn is_foreign_order_signature(b: &[u8]) -> bool {
        b.starts_with(b"MIB8") || b.starts_with(b"46B8")
    }

    /// Whether this block's data is in little-endian layout (see
    /// [`Self::is_foreign_order_signature`]).
    pub fn is_foreign_order(&self) -> bool {
        Self::is_foreign_order_signature(&self.signature)
    }

    /// `true` for a "Saving Merged Transparency" marker: the merged image's first extra channel
    /// is its transparency. The specification's keys are `Mtrn`, `Mt16` and `Mt32`; Photoshop
    /// (27.11) writes `MTrn`, with a positive layer count, in a layered TIFF saved with Save
    /// Transparency next to spot and alpha channels.
    pub fn is_merged_transparency_marker(&self) -> bool {
        matches!(&self.key, b"Mtrn" | b"MTrn" | b"Mt16" | b"Mt32")
    }

    /// Key as a string (lossy).
    pub fn key_str(&self) -> String {
        String::from_utf8_lossy(&self.key).into_owned()
    }

    pub(crate) fn default_padding(len: usize, alignment: usize) -> usize {
        (alignment - len % alignment) % alignment
    }

    /// Read the raw descriptor prefix of `lfx2`, `SoCo` or `CgEd` with caller limits.
    ///
    /// This opt-in recovery ignores both version words of `lfx2` (eight bytes), or
    /// the one version word of `SoCo` / `CgEd` (four bytes). Trailing bytes are
    /// ignored and nonfinite descriptor numbers are retained. Strict validation
    /// and versioned-descriptor parsing are unchanged.
    ///
    /// Other keys return `None`. Recognized unloaded blocks, short headers and
    /// malformed or over-limit descriptors return `Some(Err)`.
    pub fn descriptor_prefix_recovering_versions_with_limits(
        &self,
        limits: crate::descriptor::ParseLimits,
    ) -> Option<Result<crate::descriptor::Descriptor>> {
        let words = match &self.key {
            b"lfx2" => 2,
            b"SoCo" | b"CgEd" => 1,
            _ => return None,
        };
        if self.stored.is_some() {
            return Some(Err(PsdError::invalid(format!("{}: block data is still in the source; load it first", self.key_str()))));
        }
        Some((|| {
            let mut r = Reader::new(&self.data);
            for _ in 0..words {
                let _version = r.u32()?;
            }
            crate::descriptor::Descriptor::read_with_limits(&mut r, limits)
        })())
    }
    /// Typed view for known keys. `None` for keys without a typed parser,
    /// `Some(Err)` if a known key's data is malformed.
    pub fn parsed(&self) -> Option<Result<BlockData<'_>>> {
        // Its views borrow `data`: a block still in the source must be loaded first, not read
        // as empty.
        if self.stored.is_some() {
            return Some(Err(PsdError::invalid(format!("{}: block data is still in the source; load it first", self.key_str()))));
        }
        let d = &self.data[..];
        let mut r = Reader::new(d);
        Some(match &self.key {
            b"luni" => UnicodeString::read(&mut r).map(|s| BlockData::UnicodeName(s.to_string_lossy())),
            b"lsct" | b"lsdk" => parse_section(d).map(BlockData::SectionDivider),
            b"lyid" => r.u32().map(BlockData::LayerId),
            b"lnsr" => r.array().map(BlockData::NameSource),
            b"clbl" => r.u8().map(|v| BlockData::BlendClippedAsGroup(v != 0)),
            b"infx" => r.u8().map(|v| BlockData::BlendInteriorElements(v != 0)),
            b"knko" => r.u8().map(BlockData::Knockout),
            b"tsly" => r.u8().map(|v| BlockData::TransparencyShapes(v != 0)),
            b"lmgm" => r.u8().map(|v| BlockData::LayerMaskHidesEffects(v != 0)),
            b"vmgm" => r.u8().map(|v| BlockData::VectorMaskHidesEffects(v != 0)),
            b"lspf" => r.u32().map(BlockData::Protection),
            b"lclr" => r.u16().map(BlockData::SheetColor),
            b"iOpa" => r.u8().map(BlockData::FillOpacity),
            b"shmd" => Ok(BlockData::MetadataSetting(d)),
            _ => return None,
        })
    }

    /// `luni` block. Data is padded to a multiple of 4, as Photoshop does.
    pub fn unicode_name(name: &str) -> Self {
        let mut d = Vec::new();
        UnicodeString::new(name).write(&mut d);
        while d.len() % 4 != 0 {
            d.push(0);
        }
        Self::new(*b"luni", d)
    }

    /// `lsct` block with all fields.
    pub fn section_divider(kind: SectionType, blend_mode: Option<BlendMode>, sub_type: Option<u32>) -> Self {
        let mut d = Vec::new();
        d.put_u32(kind.as_u32());
        if let Some(b) = blend_mode {
            d.put(b"8BIM");
            d.put(&b.key());
            if let Some(s) = sub_type {
                d.put_u32(s);
            }
        }
        Self::new(*b"lsct", d)
    }

    /// `lyid` block.
    pub fn layer_id(id: u32) -> Self {
        Self::new(*b"lyid", id.to_be_bytes().to_vec())
    }
    /// `lnsr` block.
    pub fn name_source(src: [u8; 4]) -> Self {
        Self::new(*b"lnsr", src.to_vec())
    }
    fn flag(key: [u8; 4], v: u8) -> Self {
        Self::new(key, vec![v, 0, 0, 0])
    }
    /// `clbl` block.
    pub fn blend_clipped_as_group(v: bool) -> Self {
        Self::flag(*b"clbl", u8::from(v))
    }
    /// `infx` block.
    pub fn blend_interior_elements(v: bool) -> Self {
        Self::flag(*b"infx", u8::from(v))
    }
    /// `knko` block.
    pub fn knockout(v: u8) -> Self {
        Self::flag(*b"knko", v)
    }
    /// `tsly` block.
    pub fn transparency_shapes(v: bool) -> Self {
        Self::flag(*b"tsly", u8::from(v))
    }
    /// `lmgm` block.
    pub fn layer_mask_hides_effects(v: bool) -> Self {
        Self::flag(*b"lmgm", u8::from(v))
    }
    /// `vmgm` block.
    pub fn vector_mask_hides_effects(v: bool) -> Self {
        Self::flag(*b"vmgm", u8::from(v))
    }
    /// `lspf` block.
    pub fn protection(flags: u32) -> Self {
        Self::new(*b"lspf", flags.to_be_bytes().to_vec())
    }
    /// `lclr` block.
    pub fn sheet_color(color: u16) -> Self {
        let mut d = color.to_be_bytes().to_vec();
        d.extend_from_slice(&[0; 6]);
        Self::new(*b"lclr", d)
    }
    /// `iOpa` block.
    pub fn fill_opacity(v: u8) -> Self {
        Self::flag(*b"iOpa", v)
    }

    /// Strictly re-parses the internal structure of blocks whose data carries
    /// its own sizes, so a block that a strict reader would reject is caught
    /// here: `PlLd` (a `plcL` placed layer), `SoLd`/`SoLE` (`soLD` placed
    /// layer data), `lnk2`/`lnk3`/`lnkD` (length-prefixed linked files) and
    /// `lfx2` (object effects). Every inner length must stay inside the block
    /// and the parse must end at the end of the data, apart from up to three
    /// zero padding bytes. Other keys are not checked and return `Ok`.
    ///
    /// Layouts follow the Adobe Photoshop File Format specification
    /// ("Additional Layer Information": Placed Layer, Placed Layer Data,
    /// Linked Layer, Object Based Effects Layer Info).
    pub fn check_structure(&self) -> Result<()> {
        // A block left in the source (an embedded smart-object file) is checked from there.
        let data = self.encoded()?;
        let d = &data[..];
        let mut r = Reader::new(d);
        match &self.key {
            b"PlLd" => {
                expect_kind(&mut r, b"plcL")?;
                let _version = r.u32()?;
                crate::io::read_pascal(&mut r, 1)?;
                // Page, total pages, anti-alias policy, layer type; transform (8 doubles).
                r.skip(4 * 4 + 8 * 8)?;
                let _warp_version = r.u32()?;
                crate::descriptor::VersionedDescriptor::read(&mut r)?;
            }
            b"SoLd" | b"SoLE" => {
                expect_kind(&mut r, b"soLD")?;
                let _version = r.u32()?;
                let d = crate::descriptor::VersionedDescriptor::read(&mut r)?;
                check_placed_descriptor(&d.descriptor).map_err(|e| PsdError::invalid(format!("{}: {e}", self.key_str())))?;
            }
            b"lfx2" => {
                let _effects_version = r.u32()?;
                crate::descriptor::VersionedDescriptor::read(&mut r)?;
            }
            b"lnk2" | b"lnk3" | b"lnkD" => {
                while r.remaining() >= 8 {
                    let len = r.u64()?;
                    let item = r.bytes_u64(len)?;
                    if !matches!(item.get(..4), Some(b"liFD" | b"liFE" | b"liFA")) {
                        return Err(PsdError::invalid(format!("{}: linked item of unknown type", self.key_str())));
                    }
                    if item.get(..4) == Some(b"liFD") {
                        check_embedded_item(item).map_err(|e| PsdError::invalid(format!("{}: embedded file: {e}", self.key_str())))?;
                    }
                    // Items are padded to a multiple of 4.
                    let pad = ((4 - len % 4) % 4).min(r.remaining() as u64);
                    r.skip(pad as usize)?;
                }
            }
            b"FEid" | b"FXid" | b"FELS" => {
                crate::filter_effects::FilterEffects::parse(d).map_err(|e| PsdError::invalid(format!("{}: {e}", self.key_str())))?;
                return Ok(());
            }
            _ => return Ok(()),
        }
        let rest = r.peek_rest();
        if rest.len() > 3 || rest.iter().any(|&b| b != 0) {
            return Err(PsdError::invalid(format!("{}: {} unexpected bytes after the block structure", self.key_str(), rest.len())));
        }
        Ok(())
    }

    pub(crate) fn write(&self, out: &mut Vec<u8>, version: Version, alignment: usize) -> Result<()> {
        Self::write_parts(out, self.signature, self.key, &self.encoded()?, self.padding.as_deref(), version, alignment)
    }

    /// The data: borrowed from `data`, or read from the source when it was left there.
    pub fn encoded(&self) -> Result<std::borrow::Cow<'_, [u8]>> {
        crate::source::encoded(&self.data, self.stored.as_ref())
    }

    /// Length of the data, wherever it is.
    pub fn encoded_data_len(&self) -> u64 {
        self.stored.as_ref().map_or(self.data.len() as u64, |s| s.len)
    }

    /// Reads data left in the source into `data`.
    pub fn load(&mut self) -> Result<()> {
        if let Some(s) = &self.stored {
            self.data = s.read()?;
            self.stored = None;
        }
        Ok(())
    }

    /// Writes a block from its parts (no owned [`TaggedBlock`] needed). `padding: None` writes
    /// zeros up to `alignment`.
    pub(crate) fn write_parts(
        out: &mut Vec<u8>,
        signature: [u8; 4],
        key: [u8; 4],
        data: &[u8],
        padding: Option<&[u8]>,
        version: Version,
        alignment: usize,
    ) -> Result<()> {
        out.put(&signature);
        out.put(&key);
        out.put_len(data.len() as u64, uses_long_length(version, &key))?;
        out.put(data);
        match padding {
            Some(p) => out.put(p),
            None => out.extend(std::iter::repeat_n(0u8, Self::default_padding(data.len(), alignment))),
        }
        Ok(())
    }

    /// Serialized size in bytes as a layer block (two-byte alignment).
    pub fn encoded_len(&self, version: Version) -> usize {
        usize::try_from(self.encoded_len_aligned(version, 2)).unwrap_or(usize::MAX)
    }

    /// Serialized size in bytes as [`Self::write`] writes it with `alignment`. In `u64`: a
    /// deferred PSB block can be longer than a 32-bit `usize`.
    pub(crate) fn encoded_len_aligned(&self, version: Version, alignment: usize) -> u64 {
        let l: u64 = if uses_long_length(version, &self.key) { 8 } else { 4 };
        let n = self.encoded_data_len();
        let p = self.padding.as_ref().map_or(Self::default_padding((n % alignment as u64) as usize, alignment), Vec::len);
        (8 + l + p as u64).saturating_add(n)
    }
}

/// Strict check of a `soLD` descriptor: the unique id and transform Photoshop needs to place the
/// layer, and a well-formed smart filter stack (`filterFX`: a `filterFXList` of `filterFX`
/// objects, each with a name, blend options, an enabled flag and a filter id).
fn check_placed_descriptor(d: &crate::descriptor::Descriptor) -> Result<()> {
    use crate::descriptor::Value;
    if !matches!(d.get("Idnt"), Some(Value::Text(_))) {
        return Err(PsdError::invalid("no Idnt (unique id)"));
    }
    match d.get("Trnf") {
        Some(Value::List(l)) if l.len() == 8 && l.iter().all(|v| matches!(v, Value::Double(_))) => {}
        _ => return Err(PsdError::invalid("Trnf is not eight doubles")),
    }
    let Some(fx) = d.get("filterFX") else { return Ok(()) };
    let Value::Descriptor(fx) = fx else { return Err(PsdError::invalid("filterFX is not an object")) };
    let Some(Value::List(list)) = fx.get("filterFXList") else { return Err(PsdError::invalid("filterFX has no filterFXList")) };
    for (i, item) in list.iter().enumerate() {
        let Value::Descriptor(f) = item else { return Err(PsdError::invalid(format!("filter {i} is not an object"))) };
        let ok = matches!(f.get("Nm  "), Some(Value::Text(_)))
            && matches!(f.get("blendOptions"), Some(Value::Descriptor(_)))
            && matches!(f.get("enab"), Some(Value::Boolean(_)))
            && matches!(f.get("filterID"), Some(Value::Integer(_)))
            && f.get("Fltr").is_none_or(|v| matches!(v, Value::Descriptor(_)));
        if !ok {
            return Err(PsdError::invalid(format!("filter {i} lacks Nm/blendOptions/enab/filterID")));
        }
    }
    Ok(())
}

/// Strict check of one embedded (`liFD`) linked-layer item: type, version, unique id, file name,
/// file type and creator, data length, optional open descriptor, then the file data, which must
/// fit in the item (version 5+ fields follow it).
fn check_embedded_item(item: &[u8]) -> Result<()> {
    let mut r = Reader::new(item);
    r.skip(4)?;
    let version = r.u32()?;
    if !(1..=16).contains(&version) {
        return Err(PsdError::invalid(format!("version {version}")));
    }
    crate::io::read_pascal(&mut r, 1)?;
    crate::io::read_unicode_units(&mut r)?;
    r.skip(8)?; // file type, creator
    let len = r.u64()?;
    if r.u8()? != 0 {
        crate::descriptor::VersionedDescriptor::read(&mut r)?;
    }
    r.bytes_u64(len)?;
    Ok(())
}

fn expect_kind(r: &mut Reader<'_>, kind: &'static [u8; 4]) -> Result<()> {
    let found = r.array::<4>()?;
    if &found != kind {
        return Err(PsdError::invalid(format!("expected {} structure, found {:?}", String::from_utf8_lossy(kind), String::from_utf8_lossy(&found))));
    }
    Ok(())
}

impl SectionDivider {
    /// Read a divider while recovering a missing or invalid optional blend signature.
    ///
    /// The four-byte kind is required. Fewer than eight bytes after the kind, or a suffix
    /// whose signature is not `8BIM`, leaves both blend mode and subtype absent.
    /// Unlike this opt-in recovery, [`TaggedBlock::parsed`] still rejects an invalid
    /// complete signature. Unknown kinds and blend keys are preserved.
    pub fn from_bytes_recovering_blend(data: &[u8]) -> Result<Self> {
        parse_section_with_recovery(data, true)
    }
}

fn parse_section(d: &[u8]) -> Result<SectionDivider> {
    parse_section_with_recovery(d, false)
}

fn parse_section_with_recovery(d: &[u8], recover_blend: bool) -> Result<SectionDivider> {
    let mut r = Reader::new(d);
    let kind = SectionType::from_u32(r.u32()?);
    let mut blend_mode = None;
    let mut sub_type = None;
    if r.remaining() >= 8 {
        let sig = r.array::<4>()?;
        if &sig != b"8BIM" {
            if recover_blend {
                return Ok(SectionDivider { kind, blend_mode, sub_type });
            }
            return Err(PsdError::InvalidSignature { expected: "8BIM", found: sig });
        }
        blend_mode = Some(BlendMode::from_key(r.array()?));
        if r.remaining() >= 4 {
            sub_type = Some(r.u32()?);
        }
    }
    Ok(SectionDivider { kind, blend_mode, sub_type })
}

/// `8BIM` / `8B64`, or the markers `MIB8` / `46B8` that [`crate::tiff`] gives a block kept
/// verbatim from a little-endian TIFF when its layout is unknown (its data is in that order).
pub(crate) fn is_sig(b: &[u8]) -> bool {
    b.starts_with(b"8BIM") || b.starts_with(b"8B64") || TaggedBlock::is_foreign_order_signature(b)
}

/// The channels a `brst` block (channel blending restrictions) leaves out of blending, as a bit
/// mask: bit `i` for channel `i`. The block is a list of big-endian `u32` channel indices;
/// indices above 31 and a trailing partial index are ignored.
pub fn channel_restrictions(data: &[u8]) -> u32 {
    data.as_chunks::<4>().0.iter().map(|c| u32::from_be_bytes(*c)).filter(|&i| i < 32).fold(0, |m, i| m | 1 << i)
}

/// The data of a `brst` block for the channels `mask` leaves out ([`channel_restrictions`]);
/// `None` when every channel blends, which Photoshop writes as no block.
pub fn channel_restrictions_data(mask: u32) -> Option<Vec<u8>> {
    (mask != 0).then(|| (0..32u32).filter(|i| mask & 1 << i != 0).flat_map(u32::to_be_bytes).collect())
}

/// Reads tagged blocks until the reader is exhausted. Bytes that do not form
/// a block (fewer than 12 bytes or no valid signature) are returned as
/// trailing data.
#[cfg(test)]
pub(crate) fn read_blocks(r: &mut Reader<'_>, version: Version) -> Result<(Vec<TaggedBlock>, Vec<u8>)> {
    read_blocks_with(r, version, 2, |_, _, _, _, _| false)
}

/// [`read_blocks`] for a layer record's extra data, where a block whose length runs past the
/// record is damage: it and what follows are kept as trailing bytes (written back verbatim), so
/// the record keeps the blocks before it instead of failing, and with it every layer.
pub(crate) fn read_record_blocks(r: &mut Reader<'_>, version: Version) -> Result<(Vec<TaggedBlock>, Vec<u8>)> {
    read_blocks_impl(r, version, 2, true, |_, _, _, _, _| false)
}

/// The callback consumes selected payloads before they are copied into owned blocks.
pub(crate) fn read_blocks_with(
    r: &mut Reader<'_>,
    version: Version,
    alignment: usize,
    consume: impl FnMut(usize, [u8; 4], [u8; 4], &[u8], &Option<Vec<u8>>) -> bool,
) -> Result<(Vec<TaggedBlock>, Vec<u8>)> {
    read_blocks_impl(r, version, alignment, false, consume)
}

fn read_blocks_impl(
    r: &mut Reader<'_>,
    version: Version,
    alignment: usize,
    overlong_is_trailing: bool,
    mut consume: impl FnMut(usize, [u8; 4], [u8; 4], &[u8], &Option<Vec<u8>>) -> bool,
) -> Result<(Vec<TaggedBlock>, Vec<u8>)> {
    let mut blocks = Vec::new();
    loop {
        let rest = r.peek_rest();
        if rest.len() < 12 || !is_sig(rest) {
            let trailing = rest.to_vec();
            r.skip(rest.len())?;
            return Ok((blocks, trailing));
        }
        if overlong_is_trailing && !block_fits(r, version) {
            let trailing = rest.to_vec();
            r.skip(rest.len())?;
            return Ok((blocks, trailing));
        }
        let signature = r.array::<4>()?;
        let key = r.array::<4>()?;
        let len = r.len_field(uses_long_length(version, &key))?;
        let data = r.bytes_u64(len)?;
        // Detect padding: the smallest k in 0..=3 such that the next block
        // signature (or the end of the region) follows k bytes later.
        let rest = r.peek_rest();
        let mut pad = None;
        for k in 0..=3usize {
            if k == rest.len() || (k < rest.len() && is_sig(&rest[k..])) {
                pad = Some(k);
                break;
            }
        }
        // Opaque trailing bytes can follow canonical zero padding without another signature.
        let default = TaggedBlock::default_padding(data.len(), alignment);
        let pad = pad.unwrap_or_else(|| if rest.get(..default).is_some_and(|p| p.iter().all(|&b| b == 0)) { default } else { 0 });
        let pad_bytes = r.bytes(pad)?.to_vec();
        let padding = if pad_bytes.len() == TaggedBlock::default_padding(data.len(), alignment) && pad_bytes.iter().all(|&b| b == 0) {
            None
        } else {
            Some(pad_bytes)
        };
        if !consume(blocks.len(), signature, key, data, &padding) {
            blocks.push(TaggedBlock { signature, key, data: data.to_vec(), padding, stored: None });
        }
    }
}

/// Whether the block at `r` (signature and key already checked present) fits in what remains.
fn block_fits(r: &Reader<'_>, version: Version) -> bool {
    let mut probe = r.clone();
    let Ok(key) = probe.skip(4).and_then(|()| probe.array::<4>()) else { return false };
    probe.len_field(uses_long_length(version, &key)).is_ok_and(|len| len <= probe.remaining() as u64)
}

pub(crate) fn write_blocks(out: &mut Vec<u8>, blocks: &[TaggedBlock], version: Version, alignment: usize) -> Result<()> {
    for b in blocks {
        b.write(out, version, alignment)?;
    }
    Ok(())
}

/// [`write_blocks`] without the blocks in the other byte order when `drop_foreign`; the padding of
/// the blocks kept is zeroed then, as text there would fuse with the next signature.
pub(crate) fn write_blocks_filtered(out: &mut Vec<u8>, blocks: &[TaggedBlock], version: Version, alignment: usize, drop_foreign: bool) -> Result<()> {
    if !drop_foreign {
        return write_blocks(out, blocks, version, alignment);
    }
    for b in blocks.iter().filter(|b| !b.is_foreign_order()) {
        b.write(out, version, alignment)?;
        if let Some(p) = b.padding.as_deref()
            && p.iter().any(|&x| x != 0)
        {
            let start = out.len() - p.len();
            out[start..].fill(0);
        }
    }
    Ok(())
}

/// [`write_blocks`] to a streaming [`Sink`]: each block's data goes straight through, so a large
/// opaque block (an embedded smart object) is never copied whole.
pub(crate) fn write_blocks_to<W: std::io::Write + std::io::Seek + ?Sized>(
    out: &mut Sink<'_, W>,
    blocks: &[TaggedBlock],
    version: Version,
    alignment: usize,
) -> std::io::Result<()> {
    for b in blocks {
        out.small(|o| {
            o.put(&b.signature);
            o.put(&b.key);
            o.put_len(b.encoded_data_len(), uses_long_length(version, &b.key))
        })?;
        // A block left in the source is copied from it piece by piece.
        out.put_encoded(&b.data, b.stored.as_ref())?;
        match &b.padding {
            Some(p) => out.put(p)?,
            // From the length's remainder: a PSB block can be longer than a 32-bit `usize`.
            None => out.zeros(TaggedBlock::default_padding((b.encoded_data_len() % alignment as u64) as usize, alignment))?,
        }
    }
    Ok(())
}

/// Append the data of an lfx2 block: fixed version words 0 and 16, then a descriptor.
///
/// No outer signature, key, length or padding is written. Existing output is preserved.
/// Descriptor semantics are the caller's responsibility; no values are normalized.
/// Views inherit the borrowed writer's finite, stable, acyclic contract and O(depth)
/// heap traversal. No owned model conversion or serialized temporary is created.
pub fn append_layer_effects_data(out: &mut Vec<u8>, descriptor: &dyn crate::descriptor::borrowed::DescriptorView) {
    out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 16]);
    crate::descriptor::borrowed::append_descriptor(out, descriptor);
}

/// Append the data of a SoCo block: fixed descriptor version 16, then a descriptor.
///
/// This is data-only, with the same append and borrowed-view contract as
/// [append_layer_effects_data]. The caller supplies the color descriptor unchanged.
pub fn append_solid_color_data(out: &mut Vec<u8>, descriptor: &dyn crate::descriptor::borrowed::DescriptorView) {
    out.extend_from_slice(&[0, 0, 0, 16]);
    crate::descriptor::borrowed::append_descriptor(out, descriptor);
}

/// Append SoLd data: the soLD signature, version 4 and descriptor version 16.
///
/// No outer block key, length or padding is written. The descriptor is supplied
/// unchanged by the caller. This inherits the append semantics and finite,
/// stable, acyclic borrowed-view contract of [append_layer_effects_data].
pub fn append_smart_object_data(out: &mut Vec<u8>, descriptor: &dyn crate::descriptor::borrowed::DescriptorView) {
    out.extend_from_slice(b"soLD\0\0\0\x04\0\0\0\x10");
    crate::descriptor::borrowed::append_descriptor(out, descriptor);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_restrictions_round_trip_as_a_mask() {
        let data = [0u32, 2, 40].iter().flat_map(|i| i.to_be_bytes()).chain([0, 0]).collect::<Vec<u8>>();
        assert_eq!(channel_restrictions(&data), 0b101);
        assert_eq!(channel_restrictions_data(0b101), Some([0u32, 2].iter().flat_map(|i| i.to_be_bytes()).collect()));
        assert_eq!(channel_restrictions_data(0), None);
        assert_eq!(channel_restrictions(&[]), 0);
        assert_eq!(channel_restrictions(&channel_restrictions_data(u32::MAX).unwrap()), u32::MAX);
    }

    fn rt(blocks: &[TaggedBlock], version: Version) -> Vec<u8> {
        let mut out = Vec::new();
        write_blocks(&mut out, blocks, version, 2).unwrap();
        let (back, trailing) = read_blocks(&mut Reader::new(&out), version).unwrap();
        assert_eq!(back, blocks);
        assert!(trailing.is_empty());
        out
    }

    #[test]
    fn unicode_name_typed() {
        let b = TaggedBlock::unicode_name("Ebene \u{e4}\u{1F600}");
        assert_eq!(b.data.len() % 4, 0);
        assert_eq!(b.parsed(), Some(Ok(BlockData::UnicodeName("Ebene \u{e4}\u{1F600}".into()))));
        rt(&[b], Version::Psd);
    }

    #[test]
    fn section_divider_variants() {
        for (kind, bm, st, len) in [
            (SectionType::OpenFolder, None, None, 4),
            (SectionType::ClosedFolder, Some(BlendMode::PassThrough), None, 12),
            (SectionType::BoundingDivider, Some(BlendMode::Multiply), Some(1), 16),
        ] {
            let b = TaggedBlock::section_divider(kind, bm, st);
            assert_eq!(b.data.len(), len);
            match b.parsed() {
                Some(Ok(BlockData::SectionDivider(s))) => {
                    assert_eq!(s.kind, kind);
                    assert_eq!(s.blend_mode, bm);
                    assert_eq!(s.sub_type, st);
                }
                other => panic!("{other:?}"),
            }
        }
        let mut b = TaggedBlock::section_divider(SectionType::OpenFolder, Some(BlendMode::Normal), None);
        b.data[4] = b'X';
        assert!(matches!(b.parsed(), Some(Err(_))));
        let mut lsdk = TaggedBlock::section_divider(SectionType::OpenFolder, None, None);
        lsdk.key = *b"lsdk";
        assert!(matches!(lsdk.parsed(), Some(Ok(BlockData::SectionDivider(_)))));
    }

    #[test]
    fn section_type_values() {
        for v in 0..6 {
            assert_eq!(SectionType::from_u32(v).as_u32(), v);
        }
        assert!(SectionType::OpenFolder.is_folder());
        assert!(!SectionType::BoundingDivider.is_folder());
    }

    #[test]
    fn simple_typed_blocks() {
        assert_eq!(TaggedBlock::layer_id(7).parsed(), Some(Ok(BlockData::LayerId(7))));
        assert_eq!(TaggedBlock::name_source(*b"cont").parsed(), Some(Ok(BlockData::NameSource(*b"cont"))));
        assert_eq!(TaggedBlock::blend_clipped_as_group(true).parsed(), Some(Ok(BlockData::BlendClippedAsGroup(true))));
        assert_eq!(TaggedBlock::blend_interior_elements(false).parsed(), Some(Ok(BlockData::BlendInteriorElements(false))));
        assert_eq!(TaggedBlock::knockout(2).parsed(), Some(Ok(BlockData::Knockout(2))));
        assert_eq!(TaggedBlock::transparency_shapes(false).parsed(), Some(Ok(BlockData::TransparencyShapes(false))));
        assert_eq!(TaggedBlock::layer_mask_hides_effects(true).parsed(), Some(Ok(BlockData::LayerMaskHidesEffects(true))));
        assert_eq!(TaggedBlock::vector_mask_hides_effects(true).parsed(), Some(Ok(BlockData::VectorMaskHidesEffects(true))));
        assert_eq!(TaggedBlock::vector_mask_hides_effects(true).data, vec![1, 0, 0, 0]);
        assert!(matches!(TaggedBlock::new(*b"tsly", vec![]).parsed(), Some(Err(_))), "truncated flag is an error, not a panic");
        assert_eq!(TaggedBlock::protection(0x8000_0000).parsed(), Some(Ok(BlockData::Protection(0x8000_0000))));
        assert_eq!(TaggedBlock::sheet_color(3).parsed(), Some(Ok(BlockData::SheetColor(3))));
        assert_eq!(TaggedBlock::fill_opacity(128).parsed(), Some(Ok(BlockData::FillOpacity(128))));
        let shmd = TaggedBlock::new(*b"shmd", vec![0, 0, 0, 0]);
        assert_eq!(shmd.parsed(), Some(Ok(BlockData::MetadataSetting(&[0, 0, 0, 0]))));
        assert_eq!(TaggedBlock::new(*b"lfx2", vec![]).parsed(), None);
        assert!(matches!(TaggedBlock::new(*b"lyid", vec![1]).parsed(), Some(Err(_))));
    }

    #[test]
    fn default_padding_odd_data() {
        let b = TaggedBlock::new(*b"abcd", vec![1, 2, 3]);
        let out = rt(&[b.clone(), b], Version::Psd);
        assert_eq!(out.len(), 2 * (12 + 4));
    }

    #[test]
    fn explicit_padding_preserved() {
        let mut a = TaggedBlock::new(*b"abcd", vec![1, 2, 3]);
        a.padding = Some(vec![0; 3]); // pad-to-4 in a file that aligned to 4
        let mut b = TaggedBlock::new(*b"efgh", vec![1, 2]);
        b.padding = Some(vec![0, 0]);
        let mut c = TaggedBlock::new(*b"ijkl", vec![1]);
        c.padding = Some(vec![]); // no padding at all
        rt(&[a, b, c], Version::Psd);
    }

    #[test]
    fn signature_8b64_preserved() {
        let mut b = TaggedBlock::new(*b"Lr16", vec![0; 6]);
        b.signature = *b"8B64";
        rt(&[b], Version::Psb);
    }

    #[test]
    fn psb_long_keys() {
        for key in PSB_LONG_KEYS {
            assert!(uses_long_length(Version::Psb, key));
            assert!(!uses_long_length(Version::Psd, key));
            let b = TaggedBlock::new(*key, vec![7; 4]);
            let out = rt(std::slice::from_ref(&b), Version::Psb);
            assert_eq!(out.len(), 8 + 8 + 4);
            assert_eq!(b.encoded_len(Version::Psb), out.len());
            let out = rt(std::slice::from_ref(&b), Version::Psd);
            assert_eq!(out.len(), 8 + 4 + 4);
        }
        assert!(!uses_long_length(Version::Psb, b"luni"));
    }

    #[test]
    fn trailing_bytes_kept() {
        let mut out = Vec::new();
        write_blocks(&mut out, &[TaggedBlock::layer_id(1)], Version::Psd, 2).unwrap();
        out.extend_from_slice(&[0; 8]);
        let (blocks, trailing) = read_blocks(&mut Reader::new(&out), Version::Psd).unwrap();
        assert_eq!(blocks.len(), 1);
        // The detector attributes up to 3 bytes of zeros to padding only when
        // they reach the end; 8 zeros are not padding.
        assert_eq!(trailing, vec![0; 8]);
    }

    #[test]
    fn short_trailing_pad_attributed_to_block() {
        let mut out = Vec::new();
        write_blocks(&mut out, &[TaggedBlock::layer_id(1)], Version::Psd, 2).unwrap();
        out.extend_from_slice(&[0; 2]);
        let (blocks, trailing) = read_blocks(&mut Reader::new(&out), Version::Psd).unwrap();
        assert_eq!(blocks[0].padding, Some(vec![0, 0]));
        assert!(trailing.is_empty());
    }

    #[test]
    fn overlong_length_errors() {
        let mut out = Vec::new();
        out.put(b"8BIMabcd");
        out.put_u32(100);
        out.put(&[0; 4]);
        assert!(read_blocks(&mut Reader::new(&out), Version::Psd).is_err());
    }

    #[test]
    fn overlong_length_ends_a_records_blocks() {
        let mut out = Vec::new();
        write_blocks(&mut out, &[TaggedBlock::layer_id(1)], Version::Psd, 2).unwrap();
        let damaged = out.len();
        out.put(b"8BIMabcd");
        out.put_u32(100);
        out.put(&[0; 4]);
        // The blocks before the damage survive; the damaged one and what follows stay as bytes.
        let (blocks, trailing) = read_record_blocks(&mut Reader::new(&out), Version::Psd).unwrap();
        assert_eq!(blocks, vec![TaggedBlock::layer_id(1)]);
        assert_eq!(trailing, out[damaged..]);
    }

    #[test]
    fn section_recovering_blend_preserves_strict_parser_and_prefixes() {
        let full = [0, 0, 0, 99, b'8', b'B', b'I', b'M', b'z', b'z', b'z', b'z', 0, 0, 0, 7, 255];
        for len in 0..=17 {
            let data = &full[..len];
            let recovered = SectionDivider::from_bytes_recovering_blend(data);
            if len < 4 {
                assert!(recovered.is_err());
                assert!(parse_section(data).is_err());
                continue;
            }
            let value = recovered.unwrap();
            assert_eq!(value.kind, SectionType::Unknown(99));
            assert_eq!(value.blend_mode.map(BlendMode::key), (len >= 12).then_some(*b"zzzz"));
            assert_eq!(value.sub_type, (len >= 16).then_some(7));
            assert_eq!(parse_section(data).unwrap(), value);
            for key in [*b"lsct", *b"lsdk"] {
                assert_eq!(TaggedBlock::new(key, data.to_vec()).parsed(), Some(Ok(BlockData::SectionDivider(value))));
            }
        }
        for len in 12..=17 {
            let mut data = full[..len].to_vec();
            data[4..8].copy_from_slice(b"nope");
            let value = SectionDivider::from_bytes_recovering_blend(&data).unwrap();
            assert_eq!(value, SectionDivider { kind: SectionType::Unknown(99), blend_mode: None, sub_type: None });
            for key in [*b"lsct", *b"lsdk"] {
                assert!(matches!(TaggedBlock::new(key, data.clone()).parsed(), Some(Err(PsdError::InvalidSignature { .. }))));
            }
        }
    }

    #[test]
    fn descriptor_prefix_recovery_keeps_versions_suffixes_and_limits_explicit() {
        use crate::descriptor::{Descriptor, ParseLimits, Value, VersionedDescriptor};
        let limits = ParseLimits { max_descriptor_items: 1, max_list_items: 1 };
        // Independent raw descriptor: empty name, null class, one doub item named num .
        let mut raw = vec![0; 8];
        raw.extend(b"null");
        raw.extend(1u32.to_be_bytes());
        raw.extend(0u32.to_be_bytes());
        raw.extend(b"num doub");
        raw.extend(f64::NAN.to_be_bytes());
        for key in [*b"lfx2", *b"SoCo", *b"CgEd"] {
            let header = if key == *b"lfx2" { 8 } else { 4 };
            for word in [0u32, 16, u32::MAX] {
                let mut bytes = word.to_be_bytes().repeat(header / 4);
                bytes.extend(&raw);
                for cut in 0..bytes.len() {
                    assert!(TaggedBlock::new(key, bytes[..cut].to_vec()).descriptor_prefix_recovering_versions_with_limits(limits).unwrap().is_err());
                }
                for tail in [vec![], vec![255], vec![1, 2, 3, 4, 5]] {
                    let mut data = bytes.clone();
                    data.extend(tail);
                    let block = TaggedBlock::new(key, data);
                    let d = block.descriptor_prefix_recovering_versions_with_limits(limits).unwrap().unwrap();
                    assert!(matches!(d.get("num "), Some(Value::Double(v)) if v.is_nan()));
                    assert!(block.parsed().is_none());
                    if key == *b"lfx2" && word != 16 {
                        assert!(block.check_structure().is_err());
                    }
                }
                assert!(
                    TaggedBlock::new(key, bytes)
                        .descriptor_prefix_recovering_versions_with_limits(ParseLimits { max_descriptor_items: 0, ..limits })
                        .unwrap()
                        .is_err()
                );
            }
            let mut list = vec![0; header];
            list.extend(Descriptor::new("null").with("list", Value::List(vec![Value::Integer(1), Value::Integer(2)])).to_bytes());
            assert!(TaggedBlock::new(key, list).descriptor_prefix_recovering_versions_with_limits(limits).unwrap().is_err());
            let mut unloaded = TaggedBlock::new(key, vec![]);
            unloaded.stored = Some(crate::source::Stored { source: crate::source::Source::new(Vec::<u8>::new()), offset: 0, len: 0 });
            assert!(unloaded.descriptor_prefix_recovering_versions_with_limits(limits).unwrap().is_err());
        }
        assert!(TaggedBlock::new(*b"zzzz", raw.clone()).descriptor_prefix_recovering_versions_with_limits(limits).is_none());
        let mut versioned = 99u32.to_be_bytes().to_vec();
        versioned.extend(raw);
        assert!(VersionedDescriptor::parse_prefix(&versioned).is_err());
    }

    #[test]
    fn borrowed_block_headers_append_literal_empty_and_nonempty_data() {
        use crate::descriptor::borrowed::{ClassRef, DescriptorView, IdRef, UnicodeRef, ValueRef};
        struct View(bool);
        impl DescriptorView for View {
            fn class(&self) -> ClassRef<'_> {
                ClassRef { name: UnicodeRef::Units(&[]), id: IdRef::Code(*b"null") }
            }
            fn item(&self, index: usize) -> Option<(IdRef<'_>, ValueRef<'_>)> {
                (self.0 && index == 0).then_some((IdRef::Code(*b"enab"), ValueRef::Boolean(true)))
            }
        }
        for populated in [false, true] {
            let mut descriptor = b"\0\0\0\0\0\0\0\0null\0\0\0".to_vec();
            descriptor.push(u8::from(populated));
            if populated {
                descriptor.extend_from_slice(b"\0\0\0\0enabbool\x01");
            }
            let mut effects = vec![0xa5, 0x5a];
            append_layer_effects_data(&mut effects, &View(populated));
            let mut expected = vec![0xa5, 0x5a, 0, 0, 0, 0, 0, 0, 0, 16];
            expected.extend_from_slice(&descriptor);
            assert_eq!(effects, expected);
            let mut color = vec![0xa5, 0x5a];
            append_solid_color_data(&mut color, &View(populated));
            let mut expected = vec![0xa5, 0x5a, 0, 0, 0, 16];
            expected.extend_from_slice(&descriptor);
            assert_eq!(color, expected);
            let mut placed = vec![0xa5, 0x5a];
            append_smart_object_data(&mut placed, &View(populated));
            let mut expected = vec![0xa5, 0x5a, 0x73, 0x6f, 0x4c, 0x44, 0, 0, 0, 4, 0, 0, 0, 16];
            expected.extend_from_slice(&descriptor);
            assert_eq!(placed, expected);
        }
    }
}
