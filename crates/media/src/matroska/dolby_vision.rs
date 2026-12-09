//! The Dolby Vision configuration of a track: the decoder configuration record that Matroska keeps
//! in the `BlockAddIDExtraData` of a `BlockAdditionMapping` (RFC 9559 §5.1.4.1.17), whose
//! `BlockAddIDType` is `dvcC`, `dvvC` or `dvwC` (the Block Additional Mappings of the Matroska codec
//! specifications). It is the record ISO BMFF keeps in a box of the same name, so it is read into
//! the same [`DolbyVisionSummary`], with the same length limits.

use crate::dolby_vision::{DolbyVisionSummary, RECORD_TYPES};
use crate::matroska::ebml::{Children, Elem, uint};
use crate::matroska::ids::{BLOCK_ADD_ID_EXTRA_DATA, BLOCK_ADD_ID_TYPE, BLOCK_ADDITION_MAPPING};

/// The `BlockAddIDType`s of a Dolby Vision configuration: the codes of [`RECORD_TYPES`], read as
/// big-endian unsigned integers, as the registry lists them.
const DOLBY_VISION_TYPES: [u64; 3] =
    [u32::from_be_bytes(RECORD_TYPES[0]) as u64, u32::from_be_bytes(RECORD_TYPES[1]) as u64, u32::from_be_bytes(RECORD_TYPES[2]) as u64];

/// The one item of `items`, or `None` when it has none or more than one.
fn only<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    items.next().filter(|_| items.next().is_none())
}

/// The children of `master`, or `None` when one of their headers doesn't decode: a scan stops
/// there, so what follows, such as a second mapping, type or record, is unseen.
fn children(master: &[u8]) -> Option<Children<'_>> {
    let mut scan = Children::new(master);
    scan.by_ref().for_each(drop);
    (!scan.damaged()).then(|| Children::new(master))
}

/// True for a `BlockAdditionMapping` that states a `BlockAddIDType` of a Dolby Vision
/// configuration, or whose children don't all decode, since that type could be among them. A type
/// longer than the 8 bytes of an unsigned integer (RFC 8794 §7.2) is none of them: [`uint`] reads
/// only its first 8, which would give a value the element doesn't state.
fn is_dolby_vision(mapping: &Elem<'_>) -> bool {
    let is_type = |e: Elem<'_>| e.id == BLOCK_ADD_ID_TYPE && e.data.len() <= 8 && DOLBY_VISION_TYPES.contains(&uint(e.data));
    mapping.id == BLOCK_ADDITION_MAPPING && children(mapping.data).is_none_or(|mut c| c.any(is_type))
}

/// The Dolby Vision configuration in `entry`, the body of a `TrackEntry`. Only an entry with
/// exactly one Dolby Vision mapping has one: with two, even if one of them doesn't read, which
/// record applies is unknown, as with a second configuration box in ISO BMFF.
pub(crate) fn parse_dolby_vision(entry: &[u8]) -> Option<DolbyVisionSummary> {
    let mapping = only(children(entry)?.filter(is_dolby_vision)).filter(|m| !m.truncated)?;
    // RFC 9559 allows each child once. A type or record stated twice, or cut short by the end of
    // its mapping or track entry, is not one the muxer wrote: a type cut short reads as fewer bytes
    // than it states, so as another value.
    let field = |id: u32| only(children(mapping.data)?.filter(move |e| e.id == id)).filter(|e| !e.truncated);
    field(BLOCK_ADD_ID_TYPE)?;
    DolbyVisionSummary::from_record(field(BLOCK_ADD_ID_EXTRA_DATA)?.data)
}
