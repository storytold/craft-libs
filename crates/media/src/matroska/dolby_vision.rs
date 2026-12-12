//! The Dolby Vision configuration of a track: the decoder configuration record that Matroska keeps
//! in the `BlockAddIDExtraData` of a `BlockAdditionMapping` (RFC 9559 §5.1.4.1.17), whose
//! `BlockAddIDType` is `dvcC`, `dvvC` or `dvwC` (the Block Additional Mappings of the Matroska codec
//! specifications). It is the record ISO BMFF keeps in a box of the same name, so it is read into
//! the same [`DolbyVisionSummary`], with the same length limits, and an ISO BMFF configuration is
//! written as that mapping.

use crate::dolby_vision::{DolbyVisionSummary, RECORD_TYPES};
#[cfg(feature = "isobmff")]
use crate::isobmff::DolbyVisionConfig;
use crate::matroska::ebml::{Children, Elem, uint};
use crate::matroska::ids::{BLOCK_ADD_ID_EXTRA_DATA, BLOCK_ADD_ID_TYPE, BLOCK_ADDITION_MAPPING};
#[cfg(feature = "isobmff")]
use crate::matroska::mux::BlockAdditionMapping;

/// The `BlockAddIDType` of a four-character code: its bytes read as a big-endian unsigned integer,
/// as the registry lists the codes of [`RECORD_TYPES`].
const fn block_add_id_type(code: [u8; 4]) -> u64 {
    u32::from_be_bytes(code) as u64
}

/// The `BlockAddIDType`s of a Dolby Vision configuration: the codes of [`RECORD_TYPES`].
const DOLBY_VISION_TYPES: [u64; 3] = [block_add_id_type(RECORD_TYPES[0]), block_add_id_type(RECORD_TYPES[1]), block_add_id_type(RECORD_TYPES[2])];

/// True when `id_type` is the `BlockAddIDType` of a Dolby Vision configuration. The reader reads
/// no configuration from a track with two such mappings, and the writer refuses that track, so
/// both decide by this one test.
pub(crate) fn is_dolby_vision_type(id_type: u64) -> bool {
    DOLBY_VISION_TYPES.contains(&id_type)
}

#[cfg(feature = "isobmff")]
impl BlockAdditionMapping {
    /// The mapping that carries `config` in a Matroska track entry: its `BlockAddIDType` is the
    /// config's box type (`dvcC`, `dvvC` or `dvwC`) as a big-endian integer, and its
    /// `BlockAddIDExtraData` the record, byte for byte. It has no value, since the configuration
    /// describes the whole track rather than block additions, and no name.
    /// [`Track::dolby_vision`](crate::matroska::Track::dolby_vision) reads it back as the config's
    /// [`summary`](DolbyVisionConfig::summary).
    pub fn dolby_vision(config: &DolbyVisionConfig) -> Self {
        Self::new(block_add_id_type(config.box_kind().0), config.record())
    }
}

/// The one item of `items`, or `None` when it has none or more than one.
fn only<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    items.next().filter(|_| items.next().is_none())
}

/// The children of `master`, or `None` when one of their headers doesn't decode or one of them
/// states no size: a scan stops at the first, and the second takes in everything after it, so
/// either hides what follows, such as a second mapping, type or record.
fn children(master: &[u8]) -> Option<Children<'_>> {
    let mut scan = Children::new(master);
    let sized = scan.by_ref().all(|e| !e.unknown_size);
    (sized && !scan.damaged()).then(|| Children::new(master))
}

/// True when `e` is whole: it states its size and the element around it holds every byte it states.
/// An element that states no size — EBML reserves that for a master whose schema marks it for
/// streaming (RFC 8794 §6.2) — doesn't say which of the bytes after it are its own, and one cut
/// short stops before the bytes it states. Either way, what it hides could be a second mapping,
/// type or record.
fn whole(e: &Elem<'_>) -> bool {
    !e.truncated && !e.unknown_size
}

/// True for a `BlockAdditionMapping` that may hold a Dolby Vision configuration. A mapping is set
/// aside only when it shows it isn't: it is whole, its children all decode and state their size,
/// and each `BlockAddIDType` among them is whole and not one of the Dolby Vision types, or is cut
/// short after holding at least 8 bytes — its whole then declares more than an unsigned integer
/// holds (RFC 8794 §7.2), so even the 8 bytes [`uint`] reads state no type the element states. What
/// an element that isn't whole lacks or takes in, and what follows a header that doesn't decode,
/// could make a Dolby Vision type, so only whole, decoded content shows anything.
fn may_be_dolby_vision(mapping: &Elem<'_>) -> bool {
    let may_be_type = |e: Elem<'_>| {
        e.id == BLOCK_ADD_ID_TYPE
            && ((e.truncated && e.data.len() < 8) || (whole(&e) && uint(e.data).is_some_and(is_dolby_vision_type)))
    };
    mapping.id == BLOCK_ADDITION_MAPPING && (!whole(mapping) || children(mapping.data).is_none_or(|mut c| c.any(may_be_type)))
}

/// The Dolby Vision configuration in `entry`, the `TrackEntry` element of a video track. The
/// entry and the one mapping that reads must be whole, and so must every child of that mapping:
/// what an element that isn't whole lacks or takes in could be a second mapping, type or record,
/// beside whatever its held bytes say. Only an entry with exactly one mapping that may be Dolby
/// Vision's has one: with two, even if one of them doesn't read, which record applies is unknown,
/// as with a second configuration box in ISO BMFF.
pub(crate) fn parse_dolby_vision(entry: Elem<'_>) -> Option<DolbyVisionSummary> {
    if !whole(&entry) {
        return None;
    }
    let mapping = only(children(entry.data)?.filter(may_be_dolby_vision)).filter(|m| whole(m))?;
    // Every child of the mapping that reads must be whole: what a child that isn't lacks or takes
    // in could be a second type or record, beside whatever its held bytes say. A child whose
    // header doesn't decode or which states no size is already refused by `children`.
    if !children(mapping.data)?.all(|e| whole(&e)) {
        return None;
    }
    // RFC 9559 allows each child once: a type or record stated twice is not the one the muxer
    // wrote, and which of them it wrote is unknown.
    let field = |id: u32| only(children(mapping.data)?.filter(move |e| e.id == id));
    field(BLOCK_ADD_ID_TYPE)?;
    DolbyVisionSummary::from_record(field(BLOCK_ADD_ID_EXTRA_DATA)?.data)
}
