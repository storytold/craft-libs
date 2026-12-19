//! Entries of `/texture-cache`: the flattened layer-stack result per texture set and channel.
//! Paths are `/texture-cache/<set>/<n>` (2019) or `/texture-cache/<set>/<tile>/<n>` (2020 on), where `<n>` is
//! a single channel bit ([`crate::model::ProjectChannel::from_bit`] names them). In projects saved in the document's
//! compact layout `<n>` can be the channel's index in the mask instead, so the same name means another channel.

use super::layout::Layout;
use super::paths;
use crate::decode::document::Scalar;

/// How a project numbers its cache leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeafNumbering {
    /// The channel's bit.
    Bit,
    /// The channel's index in the mask.
    Index,
}

impl LeafNumbering {
    pub(super) fn compact(layout: &Layout) -> Self {
        // Indices run through user channel 71. A higher single bit identifies bit numbering
        // for the whole cache, including ambiguous names such as 1 and 2.
        if layout.datasets_under(paths::TEXTURE_CACHE).any(|d| d.name().parse::<u64>().is_ok_and(|n| n > 71 && n.is_power_of_two())) {
            Self::Bit
        } else {
            Self::Index
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntryRef {
    pub path: String,
    /// Texture set id.
    pub set: String,
    /// Middle level added in 2020; the same constant in every file seen so far.
    pub tile: Option<String>,
    /// Channel bit, e.g. 1 = base colour, 2 = height.
    pub channel_bit: u64,
    pub len: u64,
}

impl CacheEntryRef {
    /// Numeric leaf datasets below `/texture-cache`; `header` and `list` are skipped.
    pub fn all_in(layout: &Layout, numbering: LeafNumbering) -> Vec<CacheEntryRef> {
        layout.datasets_under(paths::TEXTURE_CACHE).filter_map(|d| Self::from_path(d.path, d.len, numbering)).collect()
    }

    fn from_path(path: &str, len: u64, numbering: LeafNumbering) -> Option<CacheEntryRef> {
        let rest = path.strip_prefix(paths::TEXTURE_CACHE)?.strip_prefix('/')?;
        let parts: Vec<&str> = rest.split('/').collect();
        let (set, tile, leaf) = match parts.as_slice() {
            [set, leaf] => (set, None, leaf),
            [set, tile, leaf] => (set, Some(tile.to_string()), leaf),
            _ => return None,
        };
        let leaf: u64 = leaf.parse().ok()?;
        let channel_bit = match numbering {
            LeafNumbering::Bit => leaf,
            LeafNumbering::Index => Scalar::Enum(leaf).channel_bit()?,
        };
        Some(CacheEntryRef { path: path.to_string(), set: set.to_string(), tile, channel_bit, len })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numeric_leaves_count() {
        assert_eq!(CacheEntryRef::from_path("/texture-cache/7/38/128", 4, LeafNumbering::Bit).map(|e| e.channel_bit), Some(128));
        assert_eq!(CacheEntryRef::from_path("/texture-cache/7/2", 4, LeafNumbering::Bit).map(|e| e.tile), Some(None));
        assert!(CacheEntryRef::from_path("/texture-cache/7/38/list", 4, LeafNumbering::Bit).is_none());
        assert!(CacheEntryRef::from_path("/texture-cache/header", 4, LeafNumbering::Bit).is_none());
    }

    #[test]
    fn compact_leaf_numbering_applies_to_the_whole_cache() {
        use crate::container::hdf5::{Entry, EntryKind};
        let bits = |leaves: &[u64]| {
            let layout =
                Layout::new(leaves.iter().map(|n| Entry { path: format!("/texture-cache/7/38/{n}"), kind: EntryKind::Dataset { len: 4 } }).collect());
            CacheEntryRef::all_in(&layout, LeafNumbering::compact(&layout)).into_iter().map(|e| e.channel_bit).collect::<Vec<_>>()
        };
        assert_eq!(bits(&[1, 2, 128, 8192, 4194304]), [1, 2, 128, 8192, 4194304]);
        assert_eq!(bits(&[0, 1, 7, 64]), [1, 2, 128, 1 << 14]);
    }

    #[test]
    fn compact_projects_number_leaves_by_index() {
        let bit = |path| CacheEntryRef::from_path(path, 4, LeafNumbering::Index).map(|e| e.channel_bit);
        assert_eq!(bit("/texture-cache/7/38/7"), Some(128));
        assert_eq!(bit("/texture-cache/7/38/0"), Some(1));
        assert_eq!(bit("/texture-cache/7/38/64"), Some(1 << 14));
        assert_eq!(bit("/texture-cache/7/38/1000"), None);
    }
}
