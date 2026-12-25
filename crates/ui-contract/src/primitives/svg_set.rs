//! The SVG icon catalog the build embeds, the app icon sets registered beside it, and their rasteriser.

use craft_svg::tree::draw::{self as svg_draw, tiny_skia};
use egui::{Color32, ColorImage};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use super::svg_tree;
use crate::contract::{Revision, Tracked};
use crate::style::{IconPack, IconPacks, Icons, PackIcon};
use craft_theme::IconPackId;
use craft_theme::icon_pack::IconPackDef;

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

// The trials of the catalogue's drawings: beside the generated `svg`, `stroke_width` and `DIRECTIONAL`, whose routing
// they read without a public accessor. The module is `pub(crate)` so the crate's `registry!()` reaches its trials by
// path.
#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod inspector_trials;

/// An app's own icon set: SVG documents drawn beside the built-in catalog in every `IconSet`.
/// Unclassed parts take the ink, `accent` parts take the accent ink, and `fixed` parts keep their colours, in document
/// order; `on` and `off` parts paint only in the enabled and disabled look, respectively.
/// Each non-shared root child has one inherited colour class; differing nested colour classes are refused.
/// A root child's `accent` or `fixed` chooses its colour; otherwise it takes Ink. Descendants may inherit or repeat
/// that colour, and `on`/`off` affect visibility only. Shared `defs` and `style` do not consume run positions.
/// Visibility wrappers sit inside colour wrappers, and differing fill and stroke colours use consecutive parts,
/// fill first. Adjacent equal-colour runs retain source order; disabled icons form one silhouette.
/// A painted pointer draws an icon in its mark color. When unclassed parts in a dark or strong color stand beside opaque
/// plain white ones, the white takes the color of the pointer's halo, and a pale color is a shade between the two. An
/// icon with a pale `accent` part is drawn in the mark color alone.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct AppIcons {
    /// The set's name, for the log line that refuses a clashing registration.
    pub name: &'static str,
    /// The documents' own stroke width, `None` when they are drawn as drawn.
    pub stroke_width: Option<f32>,
    /// Each icon's name and SVG document.
    pub icons: &'static [(&'static str, &'static [u8])],
    /// For each icon name, an SVG document drawn under the icon in a fixed sRGBA colour; the icon itself stays tinted.
    pub fills: &'static [(&'static str, &'static [u8], [u8; 4])],
}

impl AppIcons {
    /// The set `name` of `icons`, each an icon name and its SVG document, drawn with `stroke_width` when it is `Some`.
    pub const fn new(name: &'static str, stroke_width: Option<f32>, icons: &'static [(&'static str, &'static [u8])]) -> Self {
        Self { name, stroke_width, icons, fills: &[] }
    }

    /// The set with `fills`: for each icon name, an SVG drawn under the icon in a fixed sRGBA colour.
    pub const fn with_fills(mut self, fills: &'static [(&'static str, &'static [u8], [u8; 4])]) -> Self {
        self.fills = fills;
        self
    }
}

/// Registers `set` in the process-wide list beside the built-in catalog; runs before the first pass.
///
/// Registering the same set again is a no-op; a name the built-in catalog or an earlier app set has is refused with a
/// log line.
/// Icons follow [`AppIcons`]'s homogeneous root-part convention and paint adjacent equal-colour runs in document
/// order. Registration records the names only: each document is parsed the first time its name is looked up. Invalid
/// documents are logged and refused individually at that lookup, so valid siblings remain available, and a later set's
/// valid document with the same name is drawn instead.
pub fn register_app_icons(set: &'static AppIcons) {
    let mut guard = APPS.write().unwrap_or_else(PoisonError::into_inner);
    let registry = &mut *guard;
    if registry.sets.iter().any(|known| std::ptr::eq(*known, set)) {
        return;
    }
    let set_at = registry.sets.len();
    registry.sets.push(set);
    registry.runs.push(set.icons.iter().map(|_| OnceLock::new()).collect());
    for (icon, (name, _)) in set.icons.iter().enumerate() {
        if find(name).is_some() {
            log::warn!("app icon set {:?}: icon {name:?} is refused, the built-in catalog has it", set.name);
            continue;
        }
        match registry.index.binary_search_by(|named| named.name.cmp(name)) {
            Ok(at) => {
                let named = &mut registry.index[at];
                match named.chosen.get() {
                    Some(Some((earlier, _))) => {
                        let earlier = registry.sets[*earlier].name;
                        log::warn!("app icon set {:?}: icon {name:?} is refused, set {earlier:?} has it", set.name);
                    }
                    resolved => {
                        // A name that no earlier document could draw is looked up again, this document included.
                        if resolved.is_some() {
                            named.chosen = OnceLock::new();
                        }
                        named.candidates.push((set_at, icon));
                    }
                }
            }
            Err(at) => registry.index.insert(at, Named { name, candidates: vec![(set_at, icon)], chosen: OnceLock::new() }),
        }
    }
    let names: Arc<[&'static str]> = registry.index.iter().map(|named| named.name).collect();
    match &mut registry.listed {
        Some(listed) if **listed == names => {}
        Some(listed) => **listed = names,
        None => registry.listed = Some(Tracked::new(names)),
    }
}

/// The names the registered app icon sets draw, sorted, with the revision of the registry's list: as props of a
/// memoized view or the key of a derived value, it keys by that revision, so a set registered with new names (an app
/// or a story may register one after the first pass) runs exactly the views that listed them.
#[derive(Clone, Debug, crate::contract::MemoProps)]
pub struct AppIconNames {
    revision: Revision,
    #[memo_props(covered_by = "revision", reason = "the registry writes its list's tracked value at every change")]
    names: Arc<[&'static str]>,
}

impl std::ops::Deref for AppIconNames {
    type Target = [&'static str];

    fn deref(&self) -> &[&'static str] {
        &self.names
    }
}

/// The names the registered app icon sets draw, sorted; app sets registered later move its revision.
pub fn app_icon_names() -> AppIconNames {
    let read = |registry: &Registry| registry.listed.as_ref().map(|listed| AppIconNames { revision: listed.revision(), names: Arc::clone(listed) });
    if let Some(names) = read(&APPS.read().unwrap_or_else(PoisonError::into_inner)) {
        return names;
    }
    let mut registry = APPS.write().unwrap_or_else(PoisonError::into_inner);
    let listed = registry.listed.get_or_insert_with(|| Tracked::new(Arc::from([])));
    AppIconNames { revision: listed.revision(), names: Arc::clone(listed) }
}

/// Whether `svg` is a drawing an icon pack can hold: the parse a pack gives each drawing at its first lookup. The error is the
/// parser's reason.
pub fn check_icon_svg(svg: &str) -> Result<(), String> {
    svg_tree::parse(svg.as_bytes()).map(|_| ())
}

/// A drawing of the built-in catalog, as a set draws it: what an icon pack can hold to draw one icon as another.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct CatalogDrawing {
    /// The SVG document.
    pub svg: &'static str,
    /// The document's own stroke width; `None` when it is drawn with fills or as drawn.
    pub stroke_width: Option<f32>,
}

impl IconSet {
    /// The set's drawing of the built-in icon called `name`; `None` for a name the catalog lacks.
    pub fn drawing(self, name: &str) -> Option<CatalogDrawing> {
        let index = find(name)?;
        let svg = std::str::from_utf8(svg(index, self)).ok()?;
        Some(CatalogDrawing { svg, stroke_width: stroke_width(index, self) })
    }
}

/// Whether the catalog marks the icon called `name` as directional (it flips under right-to-left, and so does a
/// pack's drawing of it); false for names the catalog lacks.
pub(crate) fn is_directional(name: &str) -> bool {
    find(name).is_some_and(|index| DIRECTIONAL[index])
}

/// The registered sets, the sorted index of their icon names, and each icon's runs.
struct Registry {
    sets: Vec<&'static AppIcons>,
    index: Vec<Named>,
    /// The names of `index` as one tracked list, made at the first registration or read.
    listed: Option<Tracked<Arc<[&'static str]>>>,
    /// Each set's icons' runs in set order, split the first time a lookup reaches the icon; `None` for a refused document.
    runs: Vec<Vec<OnceLock<Option<IconRuns>>>>,
}

/// An app icon name: the icons that registered it, as set and position in the set in registration order, and the one
/// the first lookup chose (`None` when none of them parses).
struct Named {
    name: &'static str,
    candidates: Vec<(usize, usize)>,
    chosen: OnceLock<Option<(usize, usize)>>,
}

impl Registry {
    /// The icon the name at `at` draws: the first of its documents that parses. Later documents with the name are refused
    /// with a log line.
    fn resolve(&self, at: usize) -> Option<(usize, usize)> {
        let named = &self.index[at];
        *named.chosen.get_or_init(|| {
            let mut chosen: Option<(usize, usize)> = None;
            for &(set, icon) in &named.candidates {
                match chosen {
                    Some((earlier, _)) => log::warn!(
                        "app icon set {:?}: icon {:?} is refused, set {:?} has it",
                        self.sets[set].name,
                        named.name,
                        self.sets[earlier].name
                    ),
                    None if self.runs_at(set, icon).is_some() => chosen = Some((set, icon)),
                    None => {}
                }
            }
            chosen
        })
    }

    /// The runs of icon `icon` of set `set`, split on the first call; `None` for a document that is refused.
    fn runs_at(&self, set: usize, icon: usize) -> Option<&IconRuns> {
        self.runs[set][icon]
            .get_or_init(|| {
                let (name, svg) = self.sets[set].icons[icon];
                match icon_runs(svg) {
                    Ok(runs) => Some(runs),
                    Err(reason) => {
                        log::warn!("app icon set {:?}: icon {name:?} is refused: {reason}", self.sets[set].name);
                        None
                    }
                }
            })
            .as_ref()
    }
}

struct IconRuns {
    documents: Vec<Arc<[u8]>>,
    order: Arc<[(u16, Class)]>,
    /// How far the one-ink icon's strongest color is from white, in 255ths, when it has white parts beside its marks;
    /// found when a pointer first draws it.
    marks_ink: OnceLock<Option<u8>>,
}

/// How many icons of the registered set called `name` have been split into runs, refused ones included.
#[cfg(feature = "suite")]
pub(crate) fn icons_split(name: &str) -> usize {
    let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
    let Some(set) = registry.sets.iter().position(|set| set.name == name) else { return 0 };
    registry.runs[set].iter().filter(|runs| runs.get().is_some()).count()
}

fn icon_runs(svg: &[u8]) -> Result<IconRuns, String> {
    let documents = svg_tree::classified_runs(svg)?;
    let mut order = Vec::with_capacity(documents.len());
    for (run, (class, _)) in documents.iter().enumerate() {
        let run = u16::try_from(run).map_err(|e| e.to_string())?;
        order.push((run, *class));
    }
    Ok(IconRuns {
        documents: documents.into_iter().map(|(_, document)| Arc::from(document.into_bytes())).collect(),
        order: Arc::from(order),
        marks_ink: OnceLock::new(),
    })
}

/// Process-wide like the generated catalog: it is the icon catalog, not pass state.
static APPS: RwLock<Registry> = RwLock::new(Registry { sets: Vec::new(), index: Vec::new(), listed: None, runs: Vec::new() });

impl IconPack {
    /// The pack `def` defines. Its drawings are checked at their first lookup: one that fails to parse is passed over
    /// with a log line, so that id draws what it would without the pack.
    pub fn new(def: &IconPackDef) -> IconPack {
        IconPack::built(Arc::new(def.clone()), pack_key(def))
    }

    fn built(def: Arc<IconPackDef>, key: u64) -> IconPack {
        let icons = def
            .icons
            .iter()
            .map(|(name, svg)| PackIcon {
                name: Arc::from(name.as_str()),
                svg: Arc::clone(svg),
                directional: find(name).is_some_and(|index| DIRECTIONAL[index]),
                parses: OnceLock::new(),
                marks_ink: OnceLock::new(),
            })
            .collect();
        let base = match &def.base {
            None => IconSet::default(),
            Some(base) => IconSet::of_pack(base).unwrap_or_else(|| {
                log::warn!("icon pack {:?}: base {:?} is not a built-in set here; the default set is drawn", def.id.as_str(), base.as_str());
                IconSet::default()
            }),
        };
        IconPack { id: def.id.clone(), key, base, stroke_width: def.stroke_width, icons, def }
    }

    /// The content key the pack `def` defines would have ([`key`](IconPack::key)), without building it.
    pub fn key_of(def: &IconPackDef) -> u64 {
        pack_key(def)
    }
}

impl PackIcon {
    /// Whether the drawing parses, checked on the first call (with a log line naming `pack` when it does not).
    pub(crate) fn check(&self, pack: &IconPackId) -> bool {
        *self.parses.get_or_init(|| match svg_tree::parse(self.svg.as_bytes()) {
            Ok(_) => true,
            Err(reason) => {
                log::warn!("icon pack {:?}: icon {:?} is left out: {reason}", pack.as_str(), &*self.name);
                false
            }
        })
    }
}

/// How many drawings of `pack` have been checked, for the trials that a build parses nothing.
#[cfg(feature = "suite")]
pub(crate) fn drawings_checked(pack: &IconPack) -> usize {
    pack.icons.iter().filter(|icon| icon.parses.get().is_some()).count()
}

/// The content key of `def`: its id, stroke width and every drawing.
fn pack_key(def: &IconPackDef) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    def.id.as_str().hash(&mut hasher);
    def.base.as_ref().map(|base| base.as_str()).hash(&mut hasher);
    def.stroke_width.map(f32::to_bits).hash(&mut hasher);
    def.icons.hash(&mut hasher);
    hasher.finish()
}

impl IconPacks {
    /// The packs `defs` define, as `held` holds them where it can: `held` itself when `defs` give the same packs,
    /// and otherwise a new collection that keeps each of `held`'s packs built from the same definition or one of
    /// equal content, so only a new or changed pack is built. Only a definition `held` has no pack of by pointer
    /// is hashed. A host calls it when its suite snapshot changes.
    pub fn follow<'a>(held: &Arc<IconPacks>, defs: impl IntoIterator<Item = &'a Arc<IconPackDef>>) -> Arc<IconPacks> {
        let mut wanted: Vec<&Arc<IconPackDef>> = defs.into_iter().collect();
        wanted.sort_by(|a, b| a.id.cmp(&b.id));
        wanted.dedup_by(|a, b| a.id == b.id);
        let same = wanted.len() == held.packs.len() && wanted.iter().zip(&held.packs).all(|(def, pack)| Arc::ptr_eq(def, &pack.def));
        if same {
            return Arc::clone(held);
        }
        let packs = wanted
            .into_iter()
            .map(|def| {
                if let Some(kept) = held.packs.iter().find(|pack| Arc::ptr_eq(def, &pack.def)) {
                    return Arc::clone(kept);
                }
                let key = pack_key(def);
                match held.packs.iter().find(|pack| pack.id == def.id && pack.key == key) {
                    Some(kept) => Arc::clone(kept),
                    None => Arc::new(IconPack::built(Arc::clone(def), key)),
                }
            })
            .collect::<Vec<_>>();
        if packs.len() == held.packs.len() && packs.iter().zip(&held.packs).all(|(new, kept)| Arc::ptr_eq(new, kept)) {
            return Arc::clone(held);
        }
        Arc::new(IconPacks { packs })
    }

    /// These packs with the one `def` defines in place of any pack of its id: a theme editor's draft of a library pack
    /// over the packs the host loaded, so a preview of the draft draws it while the root keeps the library's.
    pub fn with_pack(&self, def: &IconPackDef) -> Arc<IconPacks> {
        let pack = Arc::new(IconPack::new(def));
        let mut packs = self.packs.clone();
        match packs.binary_search_by(|held| held.id.cmp(&def.id)) {
            Ok(at) => packs[at] = pack,
            Err(at) => packs.insert(at, pack),
        }
        Arc::new(IconPacks { packs })
    }
}

/// An icon the lookup found: a catalog position, an app set's icon or a library pack's drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Entry {
    /// The position in the built-in catalog.
    Catalog(usize),
    /// The icon `icon` of the registered set `set`.
    App { set: usize, icon: usize },
    /// The drawing `icon` of the library pack whose content key is `key`.
    Pack { key: u64, icon: u32 },
}

/// The longest name, in bytes, whose lookup [`RESOLVED`] keeps.
const MAX_CACHED_NAME_BYTES: usize = 64;

/// The icon called `name` under `icons`: the library pack first, then the built-in catalog, then the registered app
/// sets.
///
/// Each thread caches successful catalog and app set lookups of names up to [`MAX_CACHED_NAME_BYTES`]. A hit skips the
/// name searches and the registry lock that name resolution takes; painting an app icon still reads the registry for its
/// stroke width, fill and runs. The library pack is searched first on every call and is not cached, since each `icons`
/// may carry a different pack. Longer names bypass the cache, and misses are searched again. Cached entries survive
/// registration because catalog positions and app set/icon pairs are stable, and registration refuses names that already
/// resolve.
pub(crate) fn lookup(name: &str, icons: &Icons) -> Option<Entry> {
    if let Some(pack) = &icons.pack
        && let Some(icon) = pack.find(name)
    {
        return Some(Entry::Pack { key: pack.key, icon: icon as u32 });
    }
    if name.len() > MAX_CACHED_NAME_BYTES {
        return search(name).map(|(_, entry)| entry);
    }
    // While the thread's map is torn down or already borrowed, the lookup searches without it.
    let cached = RESOLVED.try_with(|resolved| {
        let mut resolved = resolved.try_borrow_mut().ok()?;
        if let Some(entry) = resolved.get(name) {
            return Some(Some(*entry));
        }
        let found = search(name);
        if let Some((known, entry)) = found {
            resolved.insert(known, entry);
        }
        Some(found.map(|(_, entry)| entry))
    });
    match cached {
        Ok(Some(entry)) => entry,
        Ok(None) | Err(_) => search(name).map(|(_, entry)| entry),
    }
}

/// The icon called `name`, found by searching the catalog and then the registered app sets, with the catalog's or the
/// registry index's copy of the name (the copy the first set to register the name supplied).
fn search(name: &str) -> Option<(&'static str, Entry)> {
    #[cfg(feature = "suite")]
    crate::testing::icon_trials::count_name_search();
    if let Some(index) = find(name) {
        return Some((NAMES[index], Entry::Catalog(index)));
    }
    let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
    let at = registry.index.binary_search_by(|named| named.name.cmp(name)).ok()?;
    let (set, icon) = registry.resolve(at)?;
    Some((registry.index[at].name, Entry::App { set, icon }))
}

/// Resolved entries keyed by the catalog's or the registry index's copy of each name.
type ResolvedNames = HashMap<&'static str, Entry, BuildHasherDefault<Fnv>>;

thread_local! {
    /// The entries one thread resolves.
    static RESOLVED: RefCell<ResolvedNames> = RefCell::new(HashMap::default());
}

/// Runs `work` while borrowing this thread's name cache to exercise the lookup fallback in tests.
#[cfg(feature = "suite")]
pub(crate) fn with_name_cache_borrowed_for_test(work: impl FnOnce()) {
    RESOLVED.with(|resolved| {
        let _borrow = resolved.borrow();
        work();
    });
}

/// FNV-1a over the bytes hashed: icon names are short, so it costs less than the default hasher.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// The name, document and own stroke width of an app icon.
fn app_icon(set: usize, icon: usize) -> (&'static str, &'static [u8], Option<f32>) {
    let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
    let set = registry.sets[set];
    let (name, svg) = set.icons[icon];
    (name, svg, set.stroke_width)
}

/// The fill drawn under an app icon: its SVG document and fixed sRGBA colour. `None` for a catalog entry and for an icon
/// its set gives no fill.
pub(crate) fn fill_of(entry: Entry) -> Option<(&'static [u8], [u8; 4])> {
    let Entry::App { set, icon } = entry else { return None };
    let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
    let set = registry.sets[set];
    let name = set.icons[icon].0;
    set.fills.iter().find(|(fill, ..)| *fill == name).map(|&(_, svg, color)| (svg, color))
}

/// A fill document in white at `px` x `px` physical pixels, drawn as drawn and never mirrored: no app icon is
/// directional.
pub(crate) fn rasterise_fill(svg: &[u8], px: u32) -> ColorImage {
    image(draw(svg, None, None, px, 0.0, false), px, Layer::Silhouette, || "app icon fill".to_owned())
}

/// The position of the icon called `name` in the catalog.
pub(crate) fn find(name: &str) -> Option<usize> {
    NAMES.binary_search(&name).ok()
}

/// Every icon name, sorted.
pub(crate) fn names() -> &'static [&'static str] {
    &NAMES
}

/// Whether `entry`, found under `icons`, flips under right-to-left: a catalog icon the catalog marks, and a pack's
/// drawing of such an id; no app icon does.
pub(crate) fn directional(entry: Entry, icons: &Icons) -> bool {
    match entry {
        Entry::Catalog(index) => DIRECTIONAL[index],
        Entry::App { .. } => false,
        Entry::Pack { icon, .. } => icons.pack.as_ref().and_then(|pack| pack.icons.get(icon as usize)).is_some_and(|drawing| drawing.directional),
    }
}

/// The document's own stroke width of `entry` in `set`, `None` for a document drawn with fills or as drawn. `pack` is
/// the pack a pack entry was found in.
pub(crate) fn entry_stroke_width(entry: Entry, set: IconSet, pack: Option<&IconPack>) -> Option<f32> {
    match entry {
        Entry::Catalog(index) => stroke_width(index, set),
        Entry::App { set: s, icon } => app_icon(s, icon).2,
        Entry::Pack { .. } => pack.and_then(|pack| pack.stroke_width),
    }
}

/// The ink class of a run of consecutive icon parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Class {
    /// Unclassed parts take the icon's ink.
    Ink,
    /// Accent parts take the accent ink.
    Accent,
    /// Fixed parts retain their drawn colours.
    Fixed,
}

impl Class {
    /// The colour chosen by a root part; an unclassed part takes the icon's ink.
    pub(crate) fn root(classes: Option<&str>) -> Result<Self, String> {
        Ok(Self::of(classes)?.unwrap_or(Self::Ink))
    }

    /// The explicit colour class, refusing ambiguous parts; visibility classes do not choose an ink.
    pub(crate) fn of(classes: Option<&str>) -> Result<Option<Self>, String> {
        let mut color = None;
        for class in classes.unwrap_or_default().split_ascii_whitespace() {
            let next = match class {
                "accent" => Self::Accent,
                "fixed" => Self::Fixed,
                _ => continue,
            };
            if color.is_some_and(|known| known != next) {
                return Err("an icon part declares differing colour classes".to_owned());
            }
            color = Some(next);
        }
        Ok(color)
    }
}

/// The paint order of an icon's runs, split once, at the first lookup of its name.
pub(crate) fn runs_of(entry: Entry) -> Arc<[(u16, Class)]> {
    let Entry::App { set, icon } = entry else { return Arc::from([]) };
    let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
    registry.runs_at(set, icon).map_or_else(|| Arc::from([]), |runs| Arc::clone(&runs.order))
}

/// The [`Layer::Marks`] a pointer draws apart from the white parts of `entry`, found once for each drawing; `None` for an
/// icon it draws whole. Catalog drawings are in one ink. `pack` is the pack a pack entry was found in.
pub(crate) fn marks_of(entry: Entry, pack: Option<&IconPack>) -> Option<Layer> {
    let ink = match entry {
        Entry::Catalog(_) => None,
        Entry::App { set, icon } => {
            let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
            let svg = registry.sets[set].icons[icon].1;
            *registry.runs_at(set, icon)?.marks_ink.get_or_init(|| find_marks_ink(svg, Layer::Silhouette.style_sheet_for(svg)))
        }
        Entry::Pack { icon, .. } => {
            let drawing = pack?.icons.get(icon as usize)?;
            *drawing.marks_ink.get_or_init(|| find_marks_ink(drawing.svg.as_bytes(), None))
        }
    };
    ink.map(|ink| Layer::Marks { ink })
}

/// The side, in pixels, an icon is drawn at to look for its white parts: four to a unit of the usual 24-unit box, so a
/// thin line has pixels of its own.
const WHITE_CHECK_PX: u32 = 96;
/// Hides every part but the unclassed ones.
const UNCLASSED: &str = ".accent, .accent *, .fixed, .fixed *, .on, .on *, .off, .off * { visibility: hidden }";
/// Hides every part but the `accent` ones.
const ACCENTS: &str = "* { visibility: hidden } .accent, .accent * { visibility: visible }";

/// How far the strongest unclassed color of `svg` is from white, in 255ths, when the icon has white parts to draw apart:
/// it shows opaque plain white and a mark (a color nearer black than white) under the style sheet `whole`, and its
/// unclassed parts show a mark by themselves. Unclassed parts all in white are a drawing for a dark ground, whose white
/// is its mark; a faint shadow or a part under the white does not change that. An `accent` part's color stands for the
/// accent ink, so an icon with a pale accent has no white parts. Neither has a drawing that fails.
fn find_marks_ink(svg: &[u8], whole: Option<&str>) -> Option<u8> {
    let drawn = |sheet| draw(svg, sheet, None, WHITE_CHECK_PX, 0.0, false).ok();
    let icon = drawn(whole)?;
    let shows_white = icon.pixels().iter().any(|p| [p.red(), p.green(), p.blue(), p.alpha()] == [u8::MAX; 4]);
    if !shows_white || !icon.pixels().iter().any(|p| without_white(*p) > u8::MAX / 2) {
        return None;
    }
    // A translucent accent is as pale as its color. The channels are rounded up for the color and again for the edge's
    // coverage, which alone makes the faintest edge pixel of a dark accent look pale. `whole` comes last, so an accent the
    // icon hides stays hidden.
    const ROUNDING: u8 = 2;
    let pale = |p: &tiny_skia::PremultipliedColorU8| without_white(*p).saturating_add(ROUNDING) <= p.alpha() / 2;
    let accents = format!("{ACCENTS} {}", whole.unwrap_or_default());
    if svg_may_match_class(svg, b"accent") && drawn(Some(&accents))?.pixels().iter().any(pale) {
        return None;
    }
    let unclassed = drawn(Some(UNCLASSED))?;
    let strongest = unclassed.pixels().iter().max_by_key(|p| without_white(**p))?;
    let mark = without_white(*strongest);
    (mark > u8::MAX / 2).then(|| share_of(mark, strongest.alpha()))
}

/// The alpha of `pixel` less the white in its color: all of it for black, nothing for white. tiny-skia's pixels are
/// premultiplied.
fn without_white(pixel: tiny_skia::PremultipliedColorU8) -> u8 {
    pixel.alpha().saturating_sub(pixel.red().min(pixel.green()).min(pixel.blue()))
}

/// `part` as a share of `whole` in 255ths, at most all of it.
fn share_of(part: u8, whole: u8) -> u8 {
    (u16::from(part) * 255 / u16::from(whole).max(1)).min(255) as u8
}

/// The working point of `entry` in `set` (a pen's nib), in the 24-unit icon box as drawn unmirrored; `None` for an
/// app icon, a library pack's icon and a catalog icon the manifest names no tip for.
pub(crate) fn entry_tip(entry: Entry, set: IconSet) -> Option<[f32; 2]> {
    match entry {
        Entry::Catalog(index) => tip(index, set),
        Entry::App { .. } | Entry::Pack { .. } => None,
    }
}

/// One run under its class sheet, the whole icon as one silhouette, or that silhouette less its white parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Layer {
    /// A run in document order, painted under its class sheet.
    Run {
        /// The run's position in the icon.
        run: u16,
        /// The run's ink class.
        class: Class,
    },
    /// The whole icon in one ink.
    Silhouette,
    /// The silhouette without the white it shows: a pointer's marks over the halo color of its white parts.
    Marks {
        /// How far the icon's strongest color is from white, in 255ths: 255 for black, less for gray.
        ink: u8,
    },
}

impl Layer {
    /// The style sheet that hides every part outside the layer; the SVG engine applies it, so the class is matched
    /// by its own selectors.
    fn style_sheet(self) -> Option<&'static str> {
        Some(match self {
            Layer::Run { class: Class::Ink, .. } => ".accent, .accent *, .fixed, .fixed *, .off, .off * { visibility: hidden }",
            Layer::Run { class: Class::Accent, .. } => {
                "* { visibility: hidden } .accent, .accent * { visibility: visible } .off, .off * { visibility: hidden }"
            }
            Layer::Run { class: Class::Fixed, .. } => {
                "* { visibility: hidden } .fixed, .fixed * { visibility: visible } .off, .off * { visibility: hidden }"
            }
            Layer::Silhouette | Layer::Marks { .. } => ".on, .on * { visibility: hidden }",
        })
    }

    /// The texel of the layer for a pixel of its drawing: as drawn for a fixed run, otherwise white with the drawing's
    /// alpha, for [`Layer::Marks`] less the white in the pixel's color, so that the strongest ink keeps all its alpha.
    fn texel(self, pixel: tiny_skia::PremultipliedColorU8) -> Color32 {
        let [r, g, b, a] = [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()];
        // Both tiny-skia's pixels and egui's colours are premultiplied.
        match self {
            Layer::Run { class: Class::Fixed, .. } => Color32::from_rgba_premultiplied(r, g, b, a),
            Layer::Marks { ink } => Color32::from_white_alpha(share_of(without_white(pixel), ink).min(a)),
            Layer::Run { .. } | Layer::Silhouette => Color32::from_white_alpha(a),
        }
    }

    /// `style_sheet` when `svg` may match any class selector this layer hides; `None` when none of those classes can
    /// match, saving CSS parsing and selector matching in `usvg`.
    fn style_sheet_for(self, svg: &[u8]) -> Option<&'static str> {
        match self {
            Layer::Run { class: Class::Ink, .. }
                if !svg_may_match_class(svg, b"accent") && !svg_may_match_class(svg, b"fixed") && !svg_may_match_class(svg, b"off") =>
            {
                None
            }
            Layer::Silhouette | Layer::Marks { .. } if !svg_may_match_class(svg, b"on") => None,
            _ => self.style_sheet(),
        }
    }
}

/// Conservative class-token check on raw SVG bytes: returns `true` when `class` appears bounded by ASCII whitespace
/// or quotes, when character references (`&`) are present, or when the payload is UTF-16 (BOM) or SVGZ so
/// non-UTF-8/entity documents are never skipped.
fn svg_may_match_class(svg: &[u8], class: &[u8]) -> bool {
    if svg.starts_with(&[0xfe, 0xff]) || svg.starts_with(&[0xff, 0xfe]) || svg.starts_with(&[0x1f, 0x8b]) || svg.contains(&b'&') {
        return true;
    }
    let is_delim = |byte: u8| byte.is_ascii_whitespace() || matches!(byte, b'"' | b'\'');
    svg.windows(class.len()).enumerate().any(|(start, window)| {
        window == class
            && start.checked_sub(1).and_then(|i| svg.get(i)).is_some_and(|&b| is_delim(b))
            && svg.get(start + class.len()).is_some_and(|&b| is_delim(b))
    })
}

/// The `layer` of `entry` at `px` x `px` physical pixels, in white or, for a [`Class::Fixed`] run, as drawn. Catalog and
/// pack entries have only a silhouette and its marks, drawn with their set's or pack's stroke width; their run layers
/// are transparent. An app entry is drawn with its set's stroke width, the layer's parts only. `pack` is the pack a pack
/// entry was found in.
pub(crate) fn rasterise_entry(
    entry: Entry,
    set: IconSet,
    pack: Option<&IconPack>,
    px: u32,
    stroke_px: f32,
    mirrored: bool,
    layer: Layer,
) -> ColorImage {
    match (entry, layer) {
        // A catalog drawing has no white parts, so its marks are its silhouette.
        (Entry::Catalog(index), Layer::Silhouette | Layer::Marks { .. }) => rasterise(index, set, px, stroke_px, mirrored),
        (Entry::Pack { icon, .. }, Layer::Silhouette | Layer::Marks { .. }) => {
            match pack.and_then(|pack| Some((pack, pack.icons.get(icon as usize)?))) {
                Some((pack, drawing)) => {
                    let drawn = draw(drawing.svg.as_bytes(), None, pack.stroke_width, px, stroke_px, mirrored);
                    image(drawn, px, layer, || format!("icon {} in pack {}", drawing.name, pack.id.as_str()))
                }
                None => ColorImage::filled([px as usize; 2], Color32::TRANSPARENT),
            }
        }
        (Entry::Catalog(_) | Entry::Pack { .. }, _) => ColorImage::filled([px as usize; 2], Color32::TRANSPARENT),
        (Entry::App { set: s, icon }, layer) => {
            let (name, svg, own) = app_icon(s, icon);
            let run = match layer {
                Layer::Run { run, .. } => {
                    let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
                    registry.runs_at(s, icon).and_then(|runs| runs.documents.get(usize::from(run)).cloned())
                }
                Layer::Silhouette | Layer::Marks { .. } => None,
            };
            let doc = run.as_deref().unwrap_or(svg);
            let style = layer.style_sheet_for(doc);
            let drawn = match (&run, layer) {
                (None, Layer::Run { .. }) => Err("unknown icon run".to_owned()),
                _ => draw(doc, style, own, px, stroke_px, mirrored),
            };
            image(drawn, px, layer, || format!("app icon {name}"))
        }
    }
}

/// The image of a drawn pixmap as `layer` keeps it ([`Layer::texel`]); a failed drawing gives a transparent image and a
/// log line.
fn image(drawn: Result<tiny_skia::Pixmap, String>, px: u32, layer: Layer, label: impl FnOnce() -> String) -> ColorImage {
    let size = [px as usize; 2];
    match drawn {
        Ok(pixmap) => ColorImage::new(size, pixmap.pixels().iter().map(|pixel| layer.texel(*pixel)).collect()),
        Err(error) => {
            log::error!("{}: {error}", label());
            ColorImage::filled(size, Color32::TRANSPARENT)
        }
    }
}

/// The icon in white at `px` x `px` physical pixels, its alpha from the drawing; tinted when drawn.
///
/// A document drawn with strokes is drawn `stroke_px` physical pixels wide, one drawn with fills as drawn. `mirrored`
/// flips the drawing horizontally. A document that fails to parse gives a transparent image and a log line.
pub(crate) fn rasterise(index: usize, set: IconSet, px: u32, stroke_px: f32, mirrored: bool) -> ColorImage {
    let drawn = draw(svg(index, set), None, stroke_width(index, set), px, stroke_px, mirrored);
    image(drawn, px, Layer::Silhouette, || format!("icon {} in {}", NAMES[index], set.id()))
}

/// `svg` under `style_sheet` (one class set, see [`Layer`]); `own` is the document's own stroke width in view-box
/// units; a document without one is drawn as it is.
fn draw(svg: &[u8], style_sheet: Option<&str>, own: Option<f32>, px: u32, stroke_px: f32, mirrored: bool) -> Result<tiny_skia::Pixmap, String> {
    let mut tree = svg_tree::parse_styled(svg, style_sheet)?;
    let view = tree.size();
    if let Some(own) = own {
        // Every `stroke-width` scales by the same factor, so a set's thinner details stay thinner.
        let units = stroke_px * view.width() / px as f32;
        let text = svg_tree::icon_text(svg)?;
        tree = svg_tree::parse_styled(scale_stroke_widths(&text, units / own).as_bytes(), style_sheet)?;
    }
    let (sx, sy) = (px as f32 / view.width(), px as f32 / view.height());
    let transform =
        if mirrored { tiny_skia::Transform::from_row(-sx, 0.0, 0.0, sy, px as f32, 0.0) } else { tiny_skia::Transform::from_scale(sx, sy) };
    svg_draw::render(&tree, transform, px, px, 0, ICON_DRAW_BUDGET).map_err(|refusal| refusal.message)
}

/// Bytes drawing one icon may allocate, its target included.
const ICON_DRAW_BUDGET: u64 = 64 << 20;

/// `svg` with the value of each `stroke-width` attribute multiplied by `factor`.
///
/// Only attributes of start tags count. The value may be in double or single quotes, with white space around the
/// `=`. Other attributes, such as `data-stroke-width`, and the text of comments, CDATA sections, processing
/// instructions and character data are copied as they are.
fn scale_stroke_widths(svg: &str, factor: f32) -> String {
    /// Markup that holds no attributes: its opening and its closing.
    const OTHER_MARKUP: [(&str, &str); 4] = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>"), ("<!", ">")];
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let other = OTHER_MARKUP.iter().find(|(opening, _)| rest.starts_with(opening));
        rest = match other {
            Some((opening, closing)) => {
                let end = rest[opening.len()..].find(closing).map_or(rest.len(), |at| opening.len() + at + closing.len());
                out.push_str(&rest[..end]);
                &rest[end..]
            }
            None => scale_tag_stroke_width(rest, factor, &mut out),
        };
    }
    out.push_str(rest);
    out
}

/// Copies the tag at the start of `rest`, which starts with `<`, to `out` with its `stroke-width` value multiplied
/// by `factor`, and gives what follows the tag.
fn scale_tag_stroke_width<'a>(rest: &'a str, factor: f32, out: &mut String) -> &'a str {
    let is_space = |c: char| c.is_ascii_whitespace();
    let name_end = rest[1..].find(|c: char| is_space(c) || c == '/' || c == '>').map_or(rest.len(), |at| 1 + at);
    out.push_str(&rest[..name_end]);
    let mut rest = &rest[name_end..];
    loop {
        let trimmed = rest.trim_start_matches(is_space);
        out.push_str(&rest[..rest.len() - trimmed.len()]);
        rest = trimmed;
        let Some(first) = rest.chars().next() else { return rest };
        if first == '>' {
            out.push(first);
            return &rest[1..];
        }
        let name_len = rest.find(|c: char| is_space(c) || c == '=' || c == '/' || c == '>').unwrap_or(rest.len());
        if name_len == 0 {
            // A `/` or a stray `=` or quote: copied, and the tag goes on after it.
            out.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let name = &rest[..name_len];
        let after_name = rest[name_len..].trim_start_matches(is_space);
        let Some(after_equals) = after_name.strip_prefix('=') else {
            out.push_str(name);
            rest = &rest[name_len..];
            continue;
        };
        let value = after_equals.trim_start_matches(is_space);
        out.push_str(&rest[..rest.len() - value.len()]);
        rest = value;
        let Some(quote) = rest.chars().next().filter(|&c| c == '"' || c == '\'') else { continue };
        let body = &rest[1..];
        let Some(end) = body.find(quote) else {
            out.push_str(rest);
            return "";
        };
        out.push(quote);
        match body[..end].trim().parse::<f32>() {
            Ok(width) if name == "stroke-width" => out.push_str(&format!("{:.3}", width * factor)),
            _ => out.push_str(&body[..end]),
        }
        out.push(quote);
        rest = &body[end + 1..];
    }
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod trials {
    use super::{
        APPS, AppIcons, Class, ColorImage, Entry, IconSet, Icons, Layer, PoisonError, app_icon, draw, image, lookup, rasterise_entry,
        register_app_icons, runs_of, scale_stroke_widths,
    };
    use crate::testing::trial;

    const PLAIN_WITH_SUBSTRINGS: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" version="1.1" viewBox="0 0 24 24"><polygon points="4,4 20,4 12,20" fill="none" stroke="black" stroke-width="2" stroke-linejoin="round" stroke-dashoffset="2"/><rect class="on-off accent-two" x="6" y="10" width="12" height="8" fill="black"/></svg>"#;
    const MULTI_CLASS_VISIBILITY: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="2" width="6" height="6" fill="black"/><circle class="foo on bar" cx="18" cy="6" r="3" fill="black"/><circle class="foo off bar" cx="18" cy="18" r="3" fill="black"/></svg>"#;
    const LAYERED_CLASSES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="8" width="6" height="8" fill="black"/><rect class="accent" x="10" y="8" width="4" height="8" fill="black"/><rect class="fixed" x="16" y="8" width="6" height="8" fill="#d02020"/></svg>"##;
    const ENTITY_CLASSES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="2" width="4" height="4" fill="black"/><rect class="&#111;n" x="16" y="2" width="4" height="4" fill="black"/><rect class="&#111;ff" x="2" y="16" width="4" height="4" fill="black"/><rect class="acc&#101;nt" x="10" y="16" width="4" height="4" fill="black"/><rect class="fi&#120;ed" x="16" y="16" width="4" height="4" fill="#d02020"/></svg>"##;
    const STROKED_PLAIN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" version="1.1" viewBox="0 0 24 24"><path d="M4 12 H20" fill="none" stroke="black" stroke-width="2" stroke-linejoin="round" stroke-dashoffset="1"/></svg>"#;

    const PLAIN_NAME: &str = concat!("zz_svg_set_", "plain_substrings");
    const VIS_NAME: &str = concat!("zz_svg_set_", "multi_visibility");
    const LAYERED_NAME: &str = concat!("zz_svg_set_", "layered");
    const ENTITY_NAME: &str = concat!("zz_svg_set_", "entities");
    const STROKED_NAME: &str = concat!("zz_svg_set_", "stroked_plain");
    const UTF16_LE_NAME: &str = concat!("zz_svg_set_", "utf16_le");
    const UTF16_BE_NAME: &str = concat!("zz_svg_set_", "utf16_be");

    fn utf16_bytes(svg: &str, big_endian: bool) -> &'static [u8] {
        let mut out = Vec::with_capacity(2 + svg.len() * 2);
        out.extend_from_slice(if big_endian { &[0xfe, 0xff] } else { &[0xff, 0xfe] });
        for unit in svg.encode_utf16() {
            out.extend_from_slice(&if big_endian { unit.to_be_bytes() } else { unit.to_le_bytes() });
        }
        Box::leak(out.into_boxed_slice())
    }

    const TEST_SET: AppIcons = AppIcons::new(
        "zz-svg-set-stylesheet-omission",
        None,
        &[(PLAIN_NAME, PLAIN_WITH_SUBSTRINGS), (VIS_NAME, MULTI_CLASS_VISIBILITY), (LAYERED_NAME, LAYERED_CLASSES), (ENTITY_NAME, ENTITY_CLASSES)],
    );
    const STROKED_SET: AppIcons = AppIcons::new("zz-svg-set-stroked", Some(2.0), &[(STROKED_NAME, STROKED_PLAIN)]);
    const UTF16_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><rect x=\"2\" y=\"2\" width=\"6\" height=\"6\" fill=\"black\"/><rect class=\"on\" x=\"16\" y=\"2\" width=\"6\" height=\"6\" fill=\"black\"/><rect class=\"fixed\" x=\"10\" y=\"14\" width=\"8\" height=\"8\" fill=\"#d02020\"/></svg>";

    /// The UTF-16 set, leaked for the registry's `'static` borrow.
    fn utf16_set() -> &'static AppIcons {
        let icons: &'static [(&'static str, &'static [u8])] =
            Box::leak(Box::new([(UTF16_LE_NAME, utf16_bytes(UTF16_SVG, false)), (UTF16_BE_NAME, utf16_bytes(UTF16_SVG, true))]));
        Box::leak(Box::new(AppIcons::new("zz-svg-set-utf16", None, icons)))
    }

    fn texel_alpha(image: &ColorImage, x: usize, y: usize) -> u8 {
        image.pixels[y * 24 + x].a()
    }

    #[trial]
    fn style_sheet_for_skips_plain_svg_substrings_and_keeps_class_tokens_entities_and_utf16() {
        let ink = Layer::Run { run: 0, class: Class::Ink };
        assert_eq!(ink.style_sheet_for(PLAIN_WITH_SUBSTRINGS), None);
        assert_eq!(Layer::Silhouette.style_sheet_for(PLAIN_WITH_SUBSTRINGS), None);

        assert!(Layer::Silhouette.style_sheet_for(b"<svg><path class=\"on\"/></svg>").is_some());
        assert!(Layer::Silhouette.style_sheet_for(b"<svg><path class='on'/></svg>").is_some());
        assert!(Layer::Silhouette.style_sheet_for(MULTI_CLASS_VISIBILITY).is_some());
        assert!(ink.style_sheet_for(MULTI_CLASS_VISIBILITY).is_some());
        assert!(ink.style_sheet_for(b"<svg><path class=\"accent\"/></svg>").is_some());
        assert!(ink.style_sheet_for(b"<svg><path class=\"fixed\"/></svg>").is_some());

        assert!(ink.style_sheet_for(b"<svg><path class=\"acc&#101;nt\"/></svg>").is_some());
        assert!(ink.style_sheet_for(b"<svg><path class=\"fi&#120;ed\"/></svg>").is_some());
        assert!(Layer::Silhouette.style_sheet_for(b"<svg><path class=\"&#111;n\"/></svg>").is_some());
        assert!(ink.style_sheet_for(&[0xff, 0xfe, 0x3c, 0x00]).is_some());
        assert!(Layer::Silhouette.style_sheet_for(&[0xfe, 0xff, 0x00, 0x3c]).is_some());
        assert!(ink.style_sheet_for(&[0x1f, 0x8b, 0x08, 0x00]).is_some());
    }

    #[trial]
    fn scale_stroke_widths_scales_both_quote_styles_and_leaves_other_attributes() {
        assert_eq!(scale_stroke_widths(r#"<path stroke-width="2"/>"#, 1.5), r#"<path stroke-width="3.000"/>"#);
        assert_eq!(scale_stroke_widths("<path stroke-width='2'/>", 1.5), "<path stroke-width='3.000'/>");
        assert_eq!(
            scale_stroke_widths("<path\tstroke-width = '2'/><path\nstroke-width=\"4\"/>", 0.5),
            "<path\tstroke-width = '1.000'/><path\nstroke-width=\"2.000\"/>"
        );

        let others = r#"<path stroke-linejoin="round" stroke-dashoffset='2' width="12" data-stroke-width='2' data-stroke-width="2"/>"#;
        assert_eq!(scale_stroke_widths(others, 1.5), others);
        assert_eq!(scale_stroke_widths("<path stroke-width='wide'/>", 1.5), "<path stroke-width='wide'/>");

        // Text that only looks like the attribute is copied, and the real attribute after it still scales.
        assert_eq!(
            scale_stroke_widths(r#"<path data-note="Set stroke-width='2" stroke-width="2"/>"#, 1.5),
            r#"<path data-note="Set stroke-width='2" stroke-width="3.000"/>"#
        );
        assert_eq!(
            scale_stroke_widths(
                "<svg><!-- stroke-width='2 --><![CDATA[ stroke-width='2 ]]><g> stroke-width='2 </g><path stroke-width='2'/></svg>",
                1.5
            ),
            "<svg><!-- stroke-width='2 --><![CDATA[ stroke-width='2 ]]><g> stroke-width='2 </g><path stroke-width='3.000'/></svg>"
        );
    }

    #[trial]
    fn draw_scales_single_quoted_stroke_widths_like_double_quoted_ones() {
        const DOUBLE: &[u8] =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 12 H20" fill="none" stroke="black" stroke-width="2"/></svg>"#;
        const SINGLE: &[u8] =
            br#"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><path d='M4 12 H20' fill='none' stroke='black' stroke-width='2'/></svg>"#;
        let drawn = |svg, own| image(draw(svg, None, own, 24, 1.0, false), 24, Layer::Silhouette, || String::from("stroke width test"));

        let unscaled = drawn(DOUBLE, None);
        let double = drawn(DOUBLE, Some(2.0));
        assert_ne!(double, unscaled, "a 2-unit stroke drawn 1 px wide should differ from the unscaled stroke");
        assert_eq!(drawn(SINGLE, None), unscaled);
        assert_eq!(drawn(SINGLE, Some(2.0)), double, "a single-quoted stroke-width should scale like a double-quoted one");
    }

    #[trial]
    fn rasterise_entry_matches_unconditional_stylesheet_pixels() {
        register_app_icons(&TEST_SET);
        register_app_icons(&STROKED_SET);
        register_app_icons(utf16_set());

        for name in [PLAIN_NAME, STROKED_NAME, VIS_NAME, LAYERED_NAME, ENTITY_NAME, UTF16_LE_NAME, UTF16_BE_NAME] {
            let Some(entry) = lookup(name, &Icons::default()) else {
                assert!(lookup(name, &Icons::default()).is_some(), "missing test icon {name}");
                return;
            };
            let Entry::App { set: s, icon } = entry else {
                assert!(matches!(entry, Entry::App { .. }), "expected app entry for {name}");
                return;
            };
            let (_, svg, own) = app_icon(s, icon);
            let mut layers = vec![Layer::Silhouette];
            layers.extend(runs_of(entry).iter().map(|&(run, class)| Layer::Run { run, class }));

            for layer in layers {
                let run_doc = match layer {
                    Layer::Run { run, .. } => {
                        let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
                        registry.runs_at(s, icon).and_then(|runs| runs.documents.get(usize::from(run)).cloned())
                    }
                    Layer::Silhouette | Layer::Marks { .. } => None,
                };
                let doc = run_doc.as_deref().unwrap_or(svg);
                if matches!(name, PLAIN_NAME | STROKED_NAME) {
                    assert_eq!(layer.style_sheet_for(doc), None, "{name} {layer:?} should omit stylesheet");
                }
                for mirrored in [false, true] {
                    let actual = rasterise_entry(entry, IconSet::Lucide, None, 24, 1.5, mirrored, layer);
                    let expected = image(draw(doc, layer.style_sheet(), own, 24, 1.5, mirrored), 24, layer, || format!("test {name}"));
                    assert_eq!(actual, expected, "{name} {layer:?} mirrored={mirrored} pixel mismatch when style sheet omitted");
                }
            }
        }

        // Verify class-based hiding still holds when the stylesheet is retained.
        if let Some(vis) = lookup(VIS_NAME, &Icons::default()) {
            let sil = rasterise_entry(vis, IconSet::Lucide, None, 24, 1.5, false, Layer::Silhouette);
            assert!(texel_alpha(&sil, 4, 4) > 0 && texel_alpha(&sil, 18, 6) == 0 && texel_alpha(&sil, 18, 18) > 0);
            let ink = rasterise_entry(vis, IconSet::Lucide, None, 24, 1.5, false, Layer::Run { run: 0, class: Class::Ink });
            assert!(texel_alpha(&ink, 4, 4) > 0 && texel_alpha(&ink, 18, 6) > 0 && texel_alpha(&ink, 18, 18) == 0);
        }
        if let Some(entity) = lookup(ENTITY_NAME, &Icons::default()) {
            let sil = rasterise_entry(entity, IconSet::Lucide, None, 24, 1.5, false, Layer::Silhouette);
            assert!(texel_alpha(&sil, 4, 4) > 0 && texel_alpha(&sil, 18, 4) == 0 && texel_alpha(&sil, 4, 18) > 0);
        }
        for name in [UTF16_LE_NAME, UTF16_BE_NAME] {
            if let Some(utf16) = lookup(name, &Icons::default()) {
                let sil = rasterise_entry(utf16, IconSet::Lucide, None, 24, 1.5, false, Layer::Silhouette);
                assert!(texel_alpha(&sil, 4, 4) > 0 && texel_alpha(&sil, 18, 4) == 0 && texel_alpha(&sil, 14, 18) > 0);
            }
        }
    }
}
