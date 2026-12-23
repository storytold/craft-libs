//! The marks index: per-face bits and per-entry member sets, built from one version of the data.

use std::collections::{HashMap, HashSet};

use crate::data::LibraryData;
use crate::{FaceId, MarkId};

/// Bit 0 of a face's marks.
pub const FAVOURITE_BIT: u64 = 1;

/// The most collections and tags that get a bit; later ones are found through `members`.
pub const BITS: usize = 63;

/// Which faces are favorites and which collections and tags hold them.
#[derive(Debug, Default)]
pub struct MarksIndex {
    revision: u64,
    bits: HashMap<FaceId, u64>,
    bit_of: HashMap<MarkId, u32>,
    members: HashMap<MarkId, HashSet<FaceId>>,
    favourites: HashSet<FaceId>,
}

impl MarksIndex {
    /// The index of `data`, for the caller's `revision` of it.
    pub fn build(data: &LibraryData, revision: u64) -> Self {
        let mut index = Self { revision, ..Self::default() };
        for face in &data.favourites {
            index.favourites.insert(*face);
            *index.bits.entry(*face).or_default() |= FAVOURITE_BIT;
        }
        let groups = data.collections.iter().map(|c| (c.id, &c.members)).chain(data.tags.iter().map(|t| (t.id, &t.members)));
        for (n, (id, members)) in groups.enumerate() {
            // An id a hand-edited file repeats is its first entry's, which has its faces too.
            if index.members.contains_key(&id) {
                continue;
            }
            let bit = (n < BITS).then(|| n as u32 + 1);
            if let Some(bit) = bit {
                index.bit_of.insert(id, bit);
            }
            let set = index.members.entry(id).or_default();
            for face in members {
                set.insert(*face);
                if let Some(bit) = bit {
                    *index.bits.entry(*face).or_default() |= 1 << bit;
                }
            }
        }
        index
    }

    /// The revision this index was built for.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the user marked the face as a favorite.
    pub fn is_favourite(&self, face: FaceId) -> bool {
        self.favourites.contains(&face)
    }

    /// Bit 0 is the favorite mark; bits 1 to 63 are the first 63 collections, then tags, in
    /// list order. Zero when the face has no marks.
    pub fn marks_of(&self, face: FaceId) -> u64 {
        self.bits.get(&face).copied().unwrap_or(0)
    }

    /// The bit of a collection or tag in `marks_of`, if it has one.
    pub fn bit_of(&self, id: MarkId) -> Option<u32> {
        self.bit_of.get(&id).copied()
    }

    /// The faces in a collection or tag; `None` for an unknown id.
    pub fn members(&self, id: MarkId) -> Option<&HashSet<FaceId>> {
        self.members.get(&id)
    }

    /// The faces the user marked as favorites.
    pub fn favourites(&self) -> &HashSet<FaceId> {
        &self.favourites
    }
}
