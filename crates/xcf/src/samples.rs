//! Precision-preserving, tile-sized source delivery. No profile/transfer conversion
//! or indexed expansion is performed. The f32 APIs retain their sample conversion
//! but share the source framing checks, which can reject previously accepted input.
use crate::{Channel, Error, Precision, Result, TILE, Xcf, invalid, props, tiles};

mod effect_masks;
pub use effect_masks::{EffectMaskError, EffectMaskHeader};

#[cfg(test)]
mod tests;

/// Preserve optional metadata policy separately from malformed source framing.
#[derive(Debug)]
pub(super) enum ChannelTailError {
    Source(Error),
    Metadata(crate::records::StopReason),
}

impl From<Error> for ChannelTailError {
    fn from(error: Error) -> Self {
        Self::Source(error)
    }
}

impl From<ChannelTailError> for Error {
    fn from(error: ChannelTailError) -> Self {
        match error {
            ChannelTailError::Source(error) => error,
            ChannelTailError::Metadata(reason) => invalid(match reason {
                crate::records::StopReason::WorkLimit => "channel effect pointers exceed the metadata work limit",
                _ => "channel effect pointer scan exceeds a metadata limit",
            }),
        }
    }
}

/// Byte order of drawable samples only. Structural words/pointers are always big-endian.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleOrder {
    BigEndian,
    LittleEndian,
}

/// Caller policy for high-depth historical samples. The spec warns about XCF 7-11;
/// this reader conservatively offers the same choice for development versions 4-6.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum HistoricalOrder {
    /// Preserve existing shared callers' big-endian interpretation.
    #[default]
    Default,
    /// The caller explicitly selected an order for this source.
    Explicit(SampleOrder),
    /// Refuse ambiguous samples until the caller obtains an explicit choice.
    RequireExplicit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SampleOptions {
    pub historical_order: HistoricalOrder,
}

/// Source transfer interpretation; sample delivery never applies a transfer curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    Linear,
    Nonlinear,
    Perceptual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourcePrecision {
    pub storage: Precision,
    pub transfer: Transfer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleOrderRequest {
    pub version: u32,
    pub precision: SourcePrecision,
}

/// Exact stored values. F16 retains its IEEE binary16 bits, including signed zero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SourceSample {
    U8(u8),
    U16(u16),
    U32(u32),
    F16(u16),
    F32(f32),
    F64(f64),
}
impl SourceSample {
    /// Normalize integer endpoints, preserving floating HDR and nonfinite values.
    /// Coverage policy and rejection of nonfinite values belong to the consumer.
    pub fn normalized_f64(self) -> f64 {
        match self {
            Self::U8(v) => f64::from(v) / 255.,
            Self::U16(v) => f64::from(v) / 65535.,
            Self::U32(v) => f64::from(v) / f64::from(u32::MAX),
            Self::F16(v) => f64::from(crate::half_to_f32(v)),
            Self::F32(v) => f64::from(v),
            Self::F64(v) => v,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceDrawable {
    pub width: u32,
    pub height: u32,
    /// Stored components, including alpha when present. Indexed color is not expanded.
    pub channels: usize,
    pub indexed: bool,
    pub precision: SourcePrecision,
    pub sample_order: SampleOrder,
    /// The precision describes the image header. For a mask, channel or
    /// floating selection the payload's transfer is unresolved. Do not use
    /// the image transfer as a coverage transform.
    pub transfer_is_assumed: bool,
}

/// Whether this tile has stored bytes or comes from an empty level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TileOrigin {
    Stored,
    SynthesizedZero,
}

/// Interleaved samples borrowed for the duration of the callback.
/// A zero first tile pointer represents an empty level. Its tiles contain
/// generated zero bytes, including edge tiles, with no backing sample range
/// in the file. Other tiles contain the decoded source samples.
#[derive(Clone, Copy, Debug)]
pub struct SourceTile<'a> {
    /// Coordinates within the drawable, before its layer offset is applied.
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub drawable: SourceDrawable,
    pub origin: TileOrigin,
    pub data: &'a [u8],
}
impl SourceTile<'_> {
    /// Iterate exact F32 source words after validating the tile's complete interleaved layout
    /// once. Other storage representations return `None`; no narrowing, transfer conversion,
    /// or nonfinite-value policy is applied. Signed zero and NaN payload bits are preserved.
    #[inline]
    pub fn f32_samples(&self) -> Result<Option<impl ExactSizeIterator<Item = f32> + '_>> {
        let precision = self.drawable.precision.storage;
        if !precision.float || precision.bytes != 4 {
            return Ok(None);
        }
        let samples = self.component_count()?;
        let expected = samples.checked_mul(4).ok_or_else(|| invalid("tile byte count overflow"))?;
        if self.data.len() != expected {
            return Err(invalid("F32 source bytes do not match the tile dimensions and channels"));
        }
        let (words, trailing) = self.data.as_chunks::<4>();
        if !trailing.is_empty() {
            return Err(invalid("incomplete F32 source word"));
        }
        let little = self.drawable.sample_order == SampleOrder::LittleEndian;
        Ok(Some(words.iter().map(move |word| if little { f32::from_le_bytes(*word) } else { f32::from_be_bytes(*word) })))
    }

    fn component_count(&self) -> Result<usize> {
        (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|pixels| pixels.checked_mul(self.drawable.channels))
            .ok_or_else(|| invalid("tile sample count overflow"))
    }

    /// Read one interleaved stored component without f32 narrowing or transfer conversion.
    pub fn sample(&self, index: usize) -> Result<SourceSample> {
        if index >= self.component_count()? {
            return Err(invalid("sample is outside its tile"));
        }
        let precision = self.drawable.precision.storage;
        let start = index.checked_mul(precision.bytes).ok_or_else(|| invalid("sample offset overflow"))?;
        let end = start.checked_add(precision.bytes).ok_or_else(|| invalid("sample offset overflow"))?;
        let bytes = self.data.get(start..end).ok_or_else(|| invalid("sample is outside its tile"))?;
        let little = self.drawable.sample_order == SampleOrder::LittleEndian;
        match (precision.float, precision.bytes) {
            (false, 1) => bytes.first().copied().map(SourceSample::U8).ok_or_else(|| invalid("missing byte sample")),
            (false, 2) | (true, 2) => {
                let raw = *bytes.first_chunk::<2>().ok_or_else(|| invalid("short 16-bit sample"))?;
                let value = if little { u16::from_le_bytes(raw) } else { u16::from_be_bytes(raw) };
                Ok(if precision.float { SourceSample::F16(value) } else { SourceSample::U16(value) })
            }
            (false, 4) | (true, 4) => {
                let raw = *bytes.first_chunk::<4>().ok_or_else(|| invalid("short 32-bit sample"))?;
                let value = if little { u32::from_le_bytes(raw) } else { u32::from_be_bytes(raw) };
                Ok(if precision.float { SourceSample::F32(f32::from_bits(value)) } else { SourceSample::U32(value) })
            }
            (true, 8) => {
                let raw = *bytes.first_chunk::<8>().ok_or_else(|| invalid("short 64-bit sample"))?;
                Ok(SourceSample::F64(if little { f64::from_le_bytes(raw) } else { f64::from_be_bytes(raw) }))
            }
            _ => Err(invalid("unsupported source sample representation")),
        }
    }
}

struct VisitTarget<'a> {
    pointer: usize,
    channels: usize,
    indexed: bool,
    dimensions: Option<(u32, u32)>,
    coverage: bool,
    transfer_is_assumed: bool,
    excluded_source: &'a [std::ops::Range<usize>],
}

pub(super) struct HierarchyHead {
    pub(super) header: std::ops::Range<usize>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) bpp: usize,
    pub(super) level: usize,
    unused: Vec<std::ops::Range<usize>>,
}

pub(super) struct ChannelRecord<'a> {
    name: &'a [u8],
    selection: bool,
    pointer: usize,
    span: std::ops::Range<usize>,
    pub(super) dimensions: (u32, u32),
}

impl<'a> Xcf<'a> {
    /// Storage and transfer from the image header. XCF 12 codes 650 and 675
    /// have identical legacy storage fields but different transfer functions.
    /// This describes image colour, not the independent interpretation of coverage.
    pub fn source_precision(&self) -> SourcePrecision {
        let storage = self.image.precision;
        let transfer = if storage.linear {
            Transfer::Linear
        } else if (self.image.version, self.precision_code) == (12, 675) {
            Transfer::Perceptual
        } else {
            Transfer::Nonlinear
        };
        SourcePrecision { storage, transfer }
    }

    /// A caller choice, not a claim of a spec-documented defect in every version.
    /// The spec warns about 7-11; 4-6 is a conservative development-format policy.
    /// Default visitors still match legacy callers.
    pub fn historical_sample_order_request(&self) -> Option<SampleOrderRequest> {
        ((4..=11).contains(&self.image.version) && self.image.precision.bytes > 1)
            .then(|| SampleOrderRequest { version: self.image.version, precision: self.source_precision() })
    }

    fn source_order(&self, options: SampleOptions) -> Result<SampleOrder> {
        if self.historical_sample_order_request().is_none() {
            return Ok(SampleOrder::BigEndian);
        }
        match options.historical_order {
            HistoricalOrder::Default => Ok(SampleOrder::BigEndian),
            HistoricalOrder::Explicit(order) => Ok(order),
            HistoricalOrder::RequireExplicit => Err(invalid("historical XCF samples require an explicit byte order")),
        }
    }

    /// Deliver decoded tiles without allocating a full-image sample buffer.
    /// A zero first tile pointer generates zero-filled [`SourceTile`]s for the
    /// entire level. These count against the same budget as stored samples.
    /// `budget` charges logical decoded source bytes once before the first callback.
    /// Pointer tables and one tile's scratch are separately bounded by file/tile limits.
    /// Charges are not refunded after errors. Callbacks may observe a prefix before
    /// failure/cancellation, so a consumer publishing atomically must stage its output.
    pub fn visit_layer_tiles(
        &self,
        index: usize,
        options: SampleOptions,
        budget: &mut usize,
        keep_going: &dyn Fn() -> bool,
        visit: impl FnMut(SourceTile<'_>) -> Result<()>,
    ) -> Result<Option<SourceDrawable>> {
        if !keep_going() {
            return Err(Error::Cancelled);
        }
        let layer = self.image.layers.get(index).ok_or_else(|| invalid("no such layer"))?;
        if layer.hierarchy == 0 {
            return Ok(None);
        }
        let (channels, indexed) = layer.source_layout(self.image.base_type)?;
        self.visit_hierarchy(
            VisitTarget {
                pointer: layer.hierarchy,
                channels,
                indexed,
                dimensions: Some((layer.width, layer.height)),
                coverage: false,
                transfer_is_assumed: layer.floating_selection,
                excluded_source: std::slice::from_ref(&layer.source_record),
            },
            options,
            budget,
            keep_going,
            visit,
        )
        .map(Some)
    }

    /// As with [`Self::visit_layer_tiles`], a zero first tile pointer yields
    /// generated zero-filled tiles for the entire level.
    pub fn visit_layer_mask_tiles(
        &self,
        index: usize,
        options: SampleOptions,
        budget: &mut usize,
        keep_going: &dyn Fn() -> bool,
        visit: impl FnMut(SourceTile<'_>) -> Result<()>,
    ) -> Result<Option<(Channel, SourceDrawable)>> {
        if !keep_going() {
            return Err(Error::Cancelled);
        }
        let layer = self.image.layers.get(index).ok_or_else(|| invalid("no such layer"))?;
        if layer.mask == 0 {
            return Ok(None);
        }
        self.visit_channel_at(layer.mask, Some(layer), options, budget, keep_going, visit).map(Some)
    }

    /// As with [`Self::visit_layer_tiles`], a zero first tile pointer yields
    /// generated zero-filled tiles for the entire level.
    pub fn visit_channel_tiles(
        &self,
        index: usize,
        options: SampleOptions,
        budget: &mut usize,
        keep_going: &dyn Fn() -> bool,
        visit: impl FnMut(SourceTile<'_>) -> Result<()>,
    ) -> Result<(Channel, SourceDrawable)> {
        if !keep_going() {
            return Err(Error::Cancelled);
        }
        let ptr = *self.channels.get(index).ok_or_else(|| invalid("no such channel"))?;
        self.visit_channel_at(ptr, None, options, budget, keep_going, visit)
    }

    fn visit_channel_at(
        &self,
        ptr: usize,
        owner: Option<&crate::Layer>,
        options: SampleOptions,
        budget: &mut usize,
        keep_going: &dyn Fn() -> bool,
        visit: impl FnMut(SourceTile<'_>) -> Result<()>,
    ) -> Result<(Channel, SourceDrawable)> {
        self.source_order(options)?;
        let record = match owner {
            Some(owner) => self.confirm_mask_record(owner, keep_going)?,
            None => self.channel_record(ptr, None, keep_going)?,
        };
        let dimensions = record.dimensions;
        self.with_channel(record, owner, |pointer, excluded_source| {
            self.visit_hierarchy(
                VisitTarget {
                    pointer,
                    channels: 1,
                    indexed: false,
                    dimensions: Some(dimensions),
                    coverage: true,
                    transfer_is_assumed: true,
                    excluded_source,
                },
                options,
                budget,
                keep_going,
                visit,
            )
        })
    }

    /// Read a channel and its bounded effect list without retaining its name.
    pub(super) fn channel_record(&self, ptr: usize, owner: Option<&crate::Layer>, keep_going: &dyn Fn() -> bool) -> Result<ChannelRecord<'a>> {
        let mut cursor = self.c.at(ptr);
        let dimensions = (cursor.u32()?, cursor.u32()?);
        let name = cursor.string_bytes()?;
        let properties = props(&mut cursor)?;
        let mut selection = false;
        if let Some(layer) = owner {
            if dimensions != (layer.width, layer.height) {
                return Err(invalid("mask dimensions do not match their owner"));
            }
        } else {
            for prop in properties.iter().filter(|p| p.kind == 4) {
                if !prop.data.is_empty() {
                    return Err(invalid("selection marker payload must be empty"));
                }
                selection = true;
            }
            if dimensions != (self.image.width, self.image.height) {
                return Err(invalid(if selection {
                    "selection dimensions do not match the canvas"
                } else {
                    "channel dimensions do not match the canvas"
                }));
            }
        }
        let pointer = cursor.ptr()?;
        self.channel_effects_tail(&mut cursor, pointer, keep_going, None)?;
        let span = ptr..cursor.pos;
        if owner.is_some_and(|layer| overlaps(&span, &layer.source_record)) {
            return Err(invalid("mask channel overlaps its owner record"));
        }
        Ok(ChannelRecord { name, selection, pointer, span, dimensions })
    }

    /// Reserve only the returned name. On failure, nested successful visits
    /// retain their own reservations and admitted pixel work stays charged.
    pub(super) fn with_channel<T>(
        &self,
        record: ChannelRecord<'_>,
        owner: Option<&crate::Layer>,
        read: impl FnOnce(usize, &[std::ops::Range<usize>]) -> Result<T>,
    ) -> Result<(Channel, T)> {
        let name = String::from_utf8_lossy(record.name).into_owned();
        self.meta_budget.set(self.meta_budget.get().checked_sub(name.len()).ok_or_else(|| invalid("channel metadata exceeds the budget"))?);
        let result = match owner {
            Some(layer) => read(record.pointer, &[record.span, layer.source_record.clone()]),
            None => read(record.pointer, std::slice::from_ref(&record.span)),
        };
        match result {
            Ok(value) => Ok((Channel { name, selection: record.selection }, value)),
            Err(error) => {
                self.meta_budget.set(self.meta_budget.get().saturating_add(name.len()));
                Err(error)
            }
        }
    }

    fn confirm_mask_record(&self, owner: &crate::Layer, keep_going: &dyn Fn() -> bool) -> Result<ChannelRecord<'a>> {
        if !keep_going() {
            return Err(Error::Cancelled);
        }
        let record = self.channel_record(owner.mask, Some(owner), keep_going)?;
        if !keep_going() {
            return Err(Error::Cancelled);
        }
        let head = self.hierarchy_head(record.pointer, 1)?;
        if (head.width, head.height) != record.dimensions || overlaps(&record.span, &head.header) {
            return Err(invalid("mask hierarchy does not match the owner"));
        }
        self.validate_first_level(&head)?;
        let level = head.level..crate::tile_framing::level_end(head.level, if self.c.wide { 8 } else { 4 }, 0)?;
        if overlaps(&head.header, &owner.source_record) || overlaps(&level, &owner.source_record) {
            return Err(invalid("mask framing overlaps its owner record"));
        }
        if overlaps(&level, &record.span) {
            return Err(invalid("mask level overlaps its channel"));
        }
        Ok(record)
    }

    // Since v26 channels append an effect-pointer list. Treat the entire
    // bounded list, including its terminator, as framing rather than samples.
    pub(super) fn channel_effects_tail(
        &self,
        cursor: &mut crate::Cursor<'_>,
        hierarchy: usize,
        keep_going: &dyn Fn() -> bool,
        mut budget: Option<&mut crate::records::Budget>,
    ) -> std::result::Result<(), ChannelTailError> {
        if self.image.version < 26 {
            // Older channels end at their hierarchy pointer. A later writer may
            // leave a zero word in the gap, but only a tile pointer can establish
            // that bytes in the gap are samples.
            return Ok(());
        }
        let width = if self.c.wide { 8 } else { 4 };
        let forward_boundary = (hierarchy != 0 && hierarchy >= cursor.pos).then_some(hierarchy);
        for count in 0..=1024 {
            if !keep_going() {
                return Err(Error::Cancelled.into());
            }
            if forward_boundary.is_some_and(|end| cursor.pos.checked_add(width).is_none_or(|next| next > end)) {
                return Err(invalid("channel effects overlap their hierarchy").into());
            }
            if let Some(budget) = budget.as_deref_mut() {
                budget.work(width).map_err(ChannelTailError::Metadata)?;
            }
            if cursor.take(width)?.iter().all(|byte| *byte == 0) {
                return Ok(());
            }
            if count == 1024 {
                return Err(invalid("too many channel effects").into());
            }
        }
        Err(invalid("unterminated channel effects").into())
    }

    /// End of the image header, including the path-pointer slots kept out of
    /// pixel data. A missing path-table zero leaves the general cursor at the
    /// table start, so the recovered slots are taken from the table.
    fn header_end(&self) -> usize {
        self.path_sources.map_or(self.c.pos, |table| table.tile_start.max(self.c.pos))
    }

    pub(super) fn hierarchy_head(&self, pointer: usize, channels: usize) -> Result<HierarchyHead> {
        Ok(self.hierarchy_head_with_budget(pointer, channels, None)?)
    }

    /// Include all level pointers through the terminator. The 32-level limit
    /// is reader policy. A dummy level has half the preceding dimensions and
    /// a 32-bit zero, even when the hierarchy itself uses wide pointers.
    pub(super) fn hierarchy_head_with_budget(
        &self,
        pointer: usize,
        channels: usize,
        mut budget: Option<&mut crate::records::Budget>,
    ) -> std::result::Result<HierarchyHead, ChannelTailError> {
        let mut charge = |bytes| -> std::result::Result<(), ChannelTailError> {
            if let Some(budget) = budget.as_deref_mut() {
                budget.work(bytes).map_err(ChannelTailError::Metadata)?;
            }
            Ok(())
        };
        if pointer < self.header_end() {
            return Err(invalid("hierarchy starts inside the image header").into());
        }
        charge(12)?;
        let mut cursor = self.c.at(pointer);
        let (width, height, bpp) = (cursor.u32()?, cursor.u32()?, cursor.u32()? as usize);
        if width == 0 || height == 0 || width > crate::MAX_SIDE || height > crate::MAX_SIDE {
            return Err(invalid(format!("drawable size {width}x{height} is out of range")).into());
        }
        let expected = channels.checked_mul(self.image.precision.bytes).ok_or_else(|| invalid("bpp overflow"))?;
        if !(1..=4).contains(&channels) || bpp != expected {
            return Err(invalid(format!("{bpp} bytes per pixel where {expected} were expected")).into());
        }
        let pointer_bytes = if cursor.wide { 8 } else { 4 };
        charge(pointer_bytes)?;
        let level = cursor.ptr()?;
        if level == 0 || level == pointer {
            return Err(invalid("missing or self-referential first hierarchy level").into());
        }
        let mut unused = Vec::new();
        let (mut w, mut h) = (width, height);
        for index in 0..32 {
            charge(pointer_bytes)?;
            let offset = cursor.wire_ptr()?;
            if offset == 0 {
                return Ok(HierarchyHead { header: pointer..cursor.pos, width, height, bpp, level, unused });
            }
            if index == 31 {
                break;
            }
            w /= 2;
            h /= 2;
            // An unused level can be outside the address space on 32-bit hosts.
            // It still consumes a slot, but cannot identify an in-file dummy header.
            let Ok(offset) = usize::try_from(offset) else { continue };
            if let Some(end) = offset.checked_add(12).filter(|&end| end <= cursor.b.len()) {
                charge(12)?;
                let mut dummy = cursor.at(offset);
                if (dummy.u32()?, dummy.u32()?, dummy.u32()?) == (w, h, 0) {
                    unused.push(offset..end);
                }
            }
        }
        Err(invalid("too many hierarchy levels").into())
    }

    pub(super) fn validate_first_level(&self, head: &HierarchyHead) -> Result<usize> {
        let mut level = self.c.at(head.level);
        if head.level < self.header_end() || (level.u32()?, level.u32()?) != (head.width, head.height) {
            return Err(invalid("the level does not match its hierarchy"));
        }
        let first = level.ptr()?;
        if overlaps(&head.header, &(head.level..level.pos)) {
            return Err(invalid("level overlaps its hierarchy"));
        }
        Ok(first)
    }

    pub(super) fn hierarchy_tiles(
        &self,
        head: &HierarchyHead,
        allow_empty: bool,
        excluded: &[std::ops::Range<usize>],
        keep_going: &dyn Fn() -> bool,
    ) -> Result<Option<crate::tile_framing::TileFrames>> {
        if !keep_going() {
            return Err(Error::Cancelled);
        }
        let first = self.validate_first_level(head)?;
        let across = head.width.div_ceil(TILE) as usize;
        let count = if first == 0 && allow_empty {
            0
        } else {
            across.checked_mul(head.height.div_ceil(TILE) as usize).ok_or_else(|| invalid("tile count overflow"))?
        };
        let pointer_bytes = if self.c.wide { 8 } else { 4 };
        let level_end = crate::tile_framing::level_end(head.level, pointer_bytes, count)?;
        let level = head.level..level_end;
        for span in excluded {
            if overlaps(&level, span) || overlaps(&head.header, span) {
                return Err(invalid("source record overlaps hierarchy or level"));
            }
        }
        if count == 0 {
            return Ok(None);
        }
        let mut frames = crate::tile_framing::read(self.c.b, head.header.clone(), head.level, pointer_bytes, count, keep_going)?;
        // A missing path-table zero leaves the general cursor at the channel
        // boundary. Tiles must still stay out of the recovered path slots.
        let image_header = 0..self.header_end();
        frames.exclude_owner(&image_header)?;
        for span in excluded {
            frames.exclude_owner(span)?;
        }
        let raw_size = |index: usize| {
            let x = (index % across) as u32 * TILE;
            let y = (index / across) as u32 * TILE;
            (head.width - x).min(TILE) as usize * (head.height - y).min(TILE) as usize * head.bpp
        };
        for dummy in &head.unused {
            if overlaps(dummy, &image_header)
                || overlaps(dummy, &level)
                || overlaps(dummy, &head.header)
                || excluded.iter().any(|span| overlaps(dummy, span))
            {
                continue;
            }
            frames.bound_dummy(dummy.clone(), |index| (self.image.compression == crate::Compression::None).then(|| raw_size(index)));
        }
        // A tile may start before a protected record but need bytes inside it.
        // Check all bounded raw extents before a visitor can publish a prefix.
        if !excluded.is_empty() && self.image.compression == crate::Compression::None {
            for (index, frame) in frames.ranges().enumerate() {
                if !keep_going() {
                    return Err(Error::Cancelled);
                }
                if frame.len() < raw_size(index) {
                    return Err(invalid("raw tile exceeds its bounded source range"));
                }
            }
        }
        Ok(Some(frames))
    }

    fn visit_hierarchy(
        &self,
        target: VisitTarget<'_>,
        options: SampleOptions,
        budget: &mut usize,
        keep_going: &dyn Fn() -> bool,
        mut visit: impl FnMut(SourceTile<'_>) -> Result<()>,
    ) -> Result<SourceDrawable> {
        if !keep_going() {
            return Err(Error::Cancelled);
        }
        let order = self.source_order(options)?;
        let VisitTarget { pointer, channels, indexed, dimensions, coverage, transfer_is_assumed, excluded_source } = target;
        let head = self.hierarchy_head(pointer, channels)?;
        if dimensions.is_some_and(|size| size != (head.width, head.height)) {
            return Err(invalid("drawable dimensions do not match their hierarchy"));
        }
        if indexed && self.image.precision.bytes != 1 {
            return Err(invalid("indexed samples must be 8-bit"));
        }
        let bytes = (head.width as usize)
            .checked_mul(head.height as usize)
            .and_then(|n| n.checked_mul(head.bpp))
            .ok_or_else(|| invalid("drawable overflow"))?;
        if bytes > crate::MAX_PIXEL_BYTES {
            return Err(invalid("drawable exceeds the source pixel limit"));
        }
        *budget = budget.checked_sub(bytes).ok_or_else(|| invalid("the layers exceed the source pixel limit"))?;
        let frames = self.hierarchy_tiles(&head, true, excluded_source, keep_going)?;
        let mut ranges = frames.as_ref().map(|tiles| tiles.ranges());
        let drawable = SourceDrawable {
            width: head.width,
            height: head.height,
            channels,
            indexed,
            precision: self.source_precision(),
            sample_order: order,
            transfer_is_assumed: coverage || transfer_is_assumed,
        };
        let across = head.width.div_ceil(TILE) as usize;
        let count = across.checked_mul(head.height.div_ceil(TILE) as usize).ok_or_else(|| invalid("tile count overflow"))?;
        for index in 0..count {
            if !keep_going() {
                return Err(Error::Cancelled);
            }
            let x = (index % across) as u32 * TILE;
            let y = (index / across) as u32 * TILE;
            let width = (head.width - x).min(TILE);
            let height = (head.height - y).min(TILE);
            let raw = if let Some(ranges) = &mut ranges {
                let range = ranges.next().ok_or_else(|| invalid("missing source tile range"))?;
                let input = self.c.b.get(range).ok_or_else(|| invalid("a tile range is outside the file"))?;
                tiles::decode(input, self.image.compression, head.bpp, width as usize * height as usize)?
            } else {
                let length = (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|n| n.checked_mul(head.bpp))
                    .ok_or_else(|| invalid("tile size overflow"))?;
                let mut raw = Vec::new();
                raw.try_reserve_exact(length).map_err(|_| invalid("not enough memory for a source tile"))?;
                raw.resize(length, 0);
                raw
            };
            let origin = if frames.is_some() { TileOrigin::Stored } else { TileOrigin::SynthesizedZero };
            visit(SourceTile { x, y, width, height, drawable, origin, data: &raw })?;
        }
        if !keep_going() {
            return Err(Error::Cancelled);
        }
        Ok(drawable)
    }
}

fn overlaps(a: &std::ops::Range<usize>, b: &std::ops::Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}
