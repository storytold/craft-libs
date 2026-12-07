//! What an app's icon draws from: the drawings of one app's icon, shipped or from a library app-icon set, and the
//! app-icon sets a host loaded. The resolved tokens carry the set their theme names, so they sit beside the tokens;
//! `primitives::app_icon_art` builds and rasterises them.

use craft_theme::AppIconSetId;
use craft_theme::app_icons::{AppIcon, AppIconSetDef, SmallSize};
use std::sync::{Arc, OnceLock};

/// One app's icon as it is drawn: the full-colour master and the drawings for the small sizes where the master does
/// not read, each checked once when the icon is built ([`AppIconArt::of_source`], [`AppIconArt::of_set`]). It is what
/// the window icon and `AppIcon` draw, whether the app shipped it or a theme's app-icon set replaced it.
///
/// Its content key covers every drawing, so two icons never share a raster and an unchanged icon keeps its rasters
/// however often it is rebuilt.
#[derive(crate::contract::PlainData)]
pub struct AppIconArt {
    pub(crate) key: u64,
    pub(crate) master: Art,
    /// The drawings for 16, 24 and 32 points, in [`SmallSize::ALL`] order.
    pub(crate) small: [Option<Art>; 3],
    /// A PNG master decoded once, at the side every raster of it up to that side starts from.
    #[plain_data(assume = "decoded once from the master, which the key covers; it never changes what the icon is")]
    pub(crate) held_master: OnceLock<Option<craft_svg::tree::draw::tiny_skia::Pixmap>>,
    /// How many times the PNG master was decoded, for the trials that it decodes once.
    #[plain_data(assume = "a count of work done; it never changes what the icon is")]
    pub(crate) master_decodes: std::sync::atomic::AtomicUsize,
    /// The window icon, rasterised from the master the first time it is asked for.
    #[plain_data(assume = "a raster built once from the master, which the key covers; it never changes what the icon is")]
    pub(crate) window: OnceLock<Option<Arc<egui::IconData>>>,
}

/// One drawing of an app icon.
#[derive(Clone, crate::contract::PlainData)]
pub(crate) enum Art {
    /// SVG text whose view box is square.
    Svg(Arc<[u8]>),
    /// PNG data whose header gives a square image no larger than the drawing's limit.
    Png(Arc<[u8]>),
}

/// Which drawing of an app icon shows at a size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AppIconDrawing {
    /// The master.
    Master,
    /// The icon's own drawing for that small size.
    Small(SmallSize),
}

impl AppIconArt {
    /// Equal for icons of equal content.
    pub fn key(&self) -> u64 {
        self.key
    }

    /// The drawing that shows at `side` points: the icon's own small drawing when `side` rounds to 16, 24 or 32 and
    /// it has one for that size, else the master. The chosen drawing is rasterised at the physical pixel size, so a
    /// 16-point place on a 2x screen draws the 16 drawing at 32 pixels.
    pub fn drawing_at(&self, side: f32) -> AppIconDrawing {
        let rounded = side.round();
        SmallSize::ALL
            .into_iter()
            .zip(&self.small)
            .find(|(size, art)| art.is_some() && rounded == size.px() as f32)
            .map_or(AppIconDrawing::Master, |(size, _)| AppIconDrawing::Small(size))
    }

    /// Whether the icon has its own drawing for `size`.
    pub fn has_small(&self, size: SmallSize) -> bool {
        self.small[small_index(size)].is_some()
    }

    pub(crate) fn art(&self, drawing: AppIconDrawing) -> &Art {
        match drawing {
            AppIconDrawing::Master => &self.master,
            AppIconDrawing::Small(size) => self.small[small_index(size)].as_ref().unwrap_or(&self.master),
        }
    }
}

/// The position of `size` in [`SmallSize::ALL`].
pub(crate) fn small_index(size: SmallSize) -> usize {
    match size {
        SmallSize::Px16 => 0,
        SmallSize::Px24 => 1,
        SmallSize::Px32 => 2,
    }
}

/// Two icons are equal when their content keys are.
impl PartialEq for AppIconArt {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl std::fmt::Debug for AppIconArt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let small: Vec<SmallSize> = SmallSize::ALL.into_iter().filter(|size| self.has_small(*size)).collect();
        f.debug_struct("AppIconArt").field("key", &self.key).field("small", &small).finish()
    }
}

/// A library app-icon set as apps draw from it ([`AppIconSet::new`]): each app's icon is built from the set's
/// definition the first time the app is looked up, so building a set checks no drawing; an entry whose master fails
/// its check is left out then, so that app shows its shipped icon.
#[derive(crate::contract::PlainData)]
pub struct AppIconSet {
    pub(crate) id: AppIconSetId,
    pub(crate) key: u64,
    /// The definition the set was built from, so [`AppIconSets::follow`] keeps the set while the host holds the same
    /// `Arc`, without hashing its content.
    #[plain_data(assume = "the definition the key covers; it never changes after the set is built")]
    pub(crate) def: Arc<AppIconSetDef>,
    /// Sorted by app id.
    pub(crate) apps: Vec<SetEntry>,
}

/// One app's entry in an [`AppIconSet`]: its drawings, and the icon built from them at the first lookup.
#[derive(crate::contract::PlainData)]
pub(crate) struct SetEntry {
    pub(crate) app: Arc<str>,
    pub(crate) icon: AppIcon,
    #[plain_data(assume = "built once from `icon`, which never changes")]
    pub(crate) art: OnceLock<Option<Arc<AppIconArt>>>,
}

impl AppIconSet {
    /// The set's id.
    pub fn id(&self) -> &AppIconSetId {
        &self.id
    }

    /// Equal for sets of equal content.
    pub fn key(&self) -> u64 {
        self.key
    }

    /// The icon the set has for the app `app` (its `AppInfo::id`), built on the first call.
    pub fn get(&self, app: &str) -> Option<&Arc<AppIconArt>> {
        let at = self.apps.binary_search_by(|entry| (*entry.app).cmp(app)).ok()?;
        self.apps[at].art(&self.id).as_ref()
    }
}

/// Two sets are equal when their ids and content keys are.
impl PartialEq for AppIconSet {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.key == other.key
    }
}

impl std::fmt::Debug for AppIconSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppIconSet").field("id", &self.id).field("key", &self.key).field("apps", &self.apps.len()).finish()
    }
}

/// The library app-icon sets a host loaded, by id: what a theme naming a set draws its apps' icons from. The root
/// holds one collection ([`RootEnv::set_app_icon_sets`](crate::runtime::env::RootEnv::set_app_icon_sets)), and every
/// theme scope under it reads the same one. [`AppIconSets::follow`] builds it from the sets a suite snapshot loaded.
#[derive(Debug, Default, PartialEq, crate::contract::PlainData)]
pub struct AppIconSets {
    /// Sorted by id.
    pub(crate) sets: Vec<Arc<AppIconSet>>,
}

impl AppIconSets {
    /// The set `id`, if the host loaded it.
    pub fn get(&self, id: &AppIconSetId) -> Option<&Arc<AppIconSet>> {
        self.sets.binary_search_by(|set| set.id.cmp(id)).ok().map(|at| &self.sets[at])
    }

    /// Whether the collection has no sets.
    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }

    /// The sets, by id.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<AppIconSet>> {
        self.sets.iter()
    }
}
