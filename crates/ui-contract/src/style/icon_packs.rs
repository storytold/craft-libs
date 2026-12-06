//! What SVG icons draw from under a theme: the icon set and the library pack the theme names, and the library packs
//! a host loaded. The resolved tokens carry these, so they sit beside the tokens; the catalog builds and reads the
//! packs (`primitives::svg_set`).

use crate::primitives::IconSet;
use craft_theme::IconPackId;
use std::sync::Arc;

/// A library icon pack as SVG icons draw from it, built once from its definition with each drawing checked once
/// ([`IconPack::new`]).
///
/// Its content key covers the id, the stroke width and every drawing, so two packs never share a texture and an
/// unchanged pack keeps its textures and its place in the token cache however often it is rebuilt.
#[derive(crate::contract::PlainData)]
pub struct IconPack {
    pub(crate) id: IconPackId,
    pub(crate) key: u64,
    /// The built-in set the icons the pack does not draw fall back to.
    #[plain_data(assume = "a fieldless enum the build script generates")]
    pub(crate) base: IconSet,
    /// The drawings' own stroke width in view-box units; `None` draws them as drawn.
    pub(crate) stroke_width: Option<f32>,
    /// Sorted by name; drawings that failed to parse are left out, so their ids fall back.
    pub(crate) icons: Vec<PackIcon>,
}

/// One drawing of a pack.
#[derive(crate::contract::PlainData)]
pub(crate) struct PackIcon {
    pub(crate) name: Arc<str>,
    pub(crate) svg: Arc<str>,
    /// Whether the catalog marks the id as one that flips under right-to-left.
    pub(crate) directional: bool,
}

impl IconPack {
    /// The pack's id.
    pub fn id(&self) -> &IconPackId {
        &self.id
    }

    /// Equal for packs of equal content.
    pub fn key(&self) -> u64 {
        self.key
    }

    /// Whether the pack draws the icon called `name`: it holds a drawing of it that parsed.
    pub fn draws(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// The position of the drawing for `name`.
    pub(crate) fn find(&self, name: &str) -> Option<usize> {
        self.icons.binary_search_by(|icon| (*icon.name).cmp(name)).ok()
    }
}

/// Two packs are equal when their ids and content keys are.
impl PartialEq for IconPack {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.key == other.key
    }
}

impl std::fmt::Debug for IconPack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IconPack").field("id", &self.id).field("key", &self.key).field("icons", &self.icons.len()).finish()
    }
}

/// The library icon packs a host loaded, by id: what a theme naming a library pack draws from. The root holds one set
/// ([`RootEnv::set_icon_packs`](crate::runtime::env::RootEnv::set_icon_packs)), and every theme scope under it reads
/// the same set. [`IconPacks::follow`] builds it from the packs a suite snapshot loaded.
#[derive(Debug, Default, PartialEq, crate::contract::PlainData)]
pub struct IconPacks {
    /// Sorted by id.
    pub(crate) packs: Vec<Arc<IconPack>>,
}

impl IconPacks {
    /// The pack `id`, if the host loaded it.
    pub fn get(&self, id: &IconPackId) -> Option<&Arc<IconPack>> {
        self.packs.binary_search_by(|pack| pack.id.cmp(id)).ok().map(|at| &self.packs[at])
    }

    /// Whether the set has no packs.
    pub fn is_empty(&self) -> bool {
        self.packs.is_empty()
    }

    /// The packs, by id.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<IconPack>> {
        self.packs.iter()
    }
}

/// What SVG icons draw from under one theme: the icon set, and the library pack the theme names, whose drawings come
/// first.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Icons {
    /// The built-in set.
    pub set: IconSet,
    /// The library pack drawn over the set.
    pub pack: Option<Arc<IconPack>>,
}
