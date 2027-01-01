//! What a keymap's commands and default bindings come from, kept to tell whether another keymap has the same.

use std::sync::Arc;

use super::{CommandDef, Keymap};
use crate::chord::{Chord, Platform};
use crate::scope::Scopes;

/// The parts of a [`Keymap`] that are set when it is built and decide which commands and bindings it lists: the catalog,
/// the scopes, the platform, the reserved chords and whether tools share keys. A cache of something worked out from a
/// keymap keeps it, with the [`Overrides`](super::Overrides) and [`Keymap::holds`] when they matter, and asks
/// [`Keymap::has_basis`] whether the keymap was replaced by a different one. The typing rule and the delete keys only
/// decide what a press runs, and are not part of it.
#[derive(Clone, Debug)]
pub struct KeymapBasis {
    catalog: Arc<Vec<CommandDef>>,
    scopes: Scopes,
    platform: Platform,
    reserved: Vec<Chord>,
    shared_tool_keys: bool,
}

impl Keymap {
    /// The keymap's [`KeymapBasis`]. It shares the catalog with the keymap and does not copy it.
    pub fn basis(&self) -> KeymapBasis {
        KeymapBasis {
            catalog: self.catalog.clone(),
            scopes: self.scopes.clone(),
            platform: self.platform,
            reserved: self.reserved.clone(),
            shared_tool_keys: self.shared_tool_keys,
        }
    }

    /// Whether `basis` equals this keymap's [`basis`](Keymap::basis). The catalogs are compared entry by entry only when
    /// `basis` comes from a keymap that was built separately, not from this one or a clone of it.
    pub fn has_basis(&self, basis: &KeymapBasis) -> bool {
        self.platform == basis.platform
            && self.shared_tool_keys == basis.shared_tool_keys
            && self.scopes == basis.scopes
            && self.reserved == basis.reserved
            && (Arc::ptr_eq(&self.catalog, &basis.catalog) || self.catalog == basis.catalog)
    }
}
