//! What SVG icons draw from under a theme: the icon set and the library pack the theme names, and the library packs
//! a host loaded. The resolved tokens carry these, so they sit beside the tokens; the catalog builds and reads the
//! packs (`primitives::svg_set`).

use super::{AddedDrawing, AddedIcons};
use crate::primitives::IconSet;
use craft_theme::icon_pack::IconPackDef;
use craft_theme::{IconPackId, Mode};
use std::sync::{Arc, OnceLock};

/// A library icon pack as SVG icons draw from it, built from its definition ([`IconPack::new`]); each drawing is
/// checked the first time its name is looked up, so building a pack parses nothing.
///
/// Its content key covers the id, the stroke width and every drawing, so two packs never share a texture and an
/// unchanged pack keeps its textures and its place in the token cache however often it is rebuilt.
#[derive(crate::contract::PlainData)]
pub struct IconPack {
    pub(crate) id: IconPackId,
    pub(crate) key: u64,
    /// The definition the pack was built from, so [`IconPacks::follow`] keeps the pack while the host holds the same
    /// `Arc`, without hashing its content.
    #[plain_data(assume = "the definition the key covers; it never changes after the pack is built")]
    pub(crate) def: Arc<IconPackDef>,
    /// The built-in set the icons the pack does not draw fall back to.
    #[plain_data(assume = "a fieldless enum the build script generates")]
    pub(crate) base: IconSet,
    /// The drawings' own stroke width in view-box units; `None` draws them as drawn.
    pub(crate) stroke_width: Option<f32>,
    /// Sorted by name; a drawing that does not parse is passed over at lookup, so its id falls back.
    pub(crate) icons: Vec<PackIcon>,
}

/// One drawing of a pack.
#[derive(crate::contract::PlainData)]
pub(crate) struct PackIcon {
    pub(crate) name: Arc<str>,
    pub(crate) svg: Arc<str>,
    /// Whether the catalog marks the id as one that flips under right-to-left.
    pub(crate) directional: bool,
    /// Whether the drawing parses, found at its first lookup.
    #[plain_data(assume = "a check of `svg`, which never changes")]
    pub(crate) parses: OnceLock<bool>,
    /// How far the drawing's strongest color is from white, in 255ths, when it has white parts beside its marks; found
    /// when a pointer first draws it.
    #[plain_data(assume = "a check of `svg`, which never changes")]
    pub(crate) marks_ink: OnceLock<Option<u8>>,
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

    /// The position of the drawing for `name`, if it parses.
    pub(crate) fn find(&self, name: &str) -> Option<usize> {
        let at = self.icons.binary_search_by(|icon| (*icon.name).cmp(name)).ok()?;
        self.icons[at].check(&self.id).then_some(at)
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

/// What SVG icons draw from under one theme: the icon set, the library pack the theme names, whose drawings come
/// first, and the icons the app added while it runs.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Icons {
    /// The built-in set.
    pub set: IconSet,
    /// The library pack drawn over the set.
    pub pack: Option<Arc<IconPack>>,
    /// The icons the app added, with the mode that picks their drawings; `None` when it added none.
    pub(crate) added: Option<(Arc<AddedIcons>, Mode)>,
    /// The app's own icons in place of shared ones.
    pub(crate) own: OwnLists,
}

impl Icons {
    /// The drawing of the added icon called `name` in the theme's mode.
    pub(crate) fn added_drawing(&self, name: &str) -> Option<&Arc<AddedDrawing>> {
        let (added, mode) = self.added.as_ref()?;
        added.drawing(name, *mode)
    }
}

/// The lists of an app's own icons that apply in a place. For a shared icon the lists of `scopes` go before the icons the
/// theme names, and those of `app` after them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct OwnLists {
    /// The lists for the whole app (`Looks::own_icons`), in the order it gave them. A later one goes first.
    pub(crate) app: Arc<[&'static super::OwnIcons]>,
    /// The lists of the scopes around the place, outermost first.
    pub(crate) scopes: Vec<&'static super::OwnIcons>,
}

impl OwnLists {
    pub(crate) fn is_empty(&self) -> bool {
        self.app.is_empty() && self.scopes.is_empty()
    }
}
