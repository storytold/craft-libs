//! Building app icons from what an app ships and from library app-icon sets, each drawing checked once, and
//! rasterising a drawing at a pixel size: SVG through the bounded SVG stack, PNG through tiny-skia's decoder.

use super::svg_tree;
use crate::style::{AppIconArt, AppIconDrawing, AppIconSet, AppIconSets, Art, SetEntry, small_index};
use craft_host::AppIconSource;
use craft_svg::tree::draw::tiny_skia;
use craft_theme::AppIconSetId;
use craft_theme::app_icons::{AppIcon, AppIconSetDef, Drawing, MAX_PNG_MASTER_SIDE, MAX_SMALL_SCALE, Png, SmallSize};
use egui::{Color32, ColorImage, IconData};
use std::hash::{Hash, Hasher};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, OnceLock};

/// The side, in pixels, the window icon is rasterised at: the largest size Windows and X11 show in a title bar,
/// task switcher or taskbar, which each scales down from it.
const WINDOW_ICON_SIDE: u32 = 256;

/// A PNG master is kept decoded at its least halving that is still at least this many pixels a side (1024 to 2047
/// px, at most 16 MiB), and every size up to that side is drawn from it: the largest an app icon is shown in a
/// window or a preview without a 2x screen's largest previews.
const HELD_MASTER_SIDE: u32 = 1024;

/// How far a view box may be from square, as a share of its larger side, and still count as square.
const SQUARE_TOLERANCE: f32 = 1e-3;

/// Which drawing of an app icon a drawing is checked as: the master, or the drawing for one small size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AppIconSlot {
    /// The full-colour master.
    Master,
    /// The drawing for a small size.
    Small(SmallSize),
}

impl AppIconSlot {
    /// The largest side a PNG drawing in this slot may have.
    fn max_png_side(self) -> u32 {
        match self {
            AppIconSlot::Master => MAX_PNG_MASTER_SIDE,
            AppIconSlot::Small(size) => size.px() * MAX_SMALL_SCALE,
        }
    }

    fn name(self) -> String {
        match self {
            AppIconSlot::Master => "master".to_owned(),
            AppIconSlot::Small(size) => format!("{} px drawing", size.key()),
        }
    }
}

impl AppIconArt {
    /// The icon an app ships ([`craft_host::Host::app_icon`]). `None` when its master fails its check (with a log
    /// line); a small drawing that fails is left out, so that size draws the master.
    pub fn of_source(source: &AppIconSource) -> Option<AppIconArt> {
        let small = source.small_drawings().iter().filter_map(|(side, drawing)| {
            let size = SmallSize::ALL.into_iter().find(|size| size.px() == *side);
            if size.is_none() {
                log::warn!("shipped app icon: a drawing for {side} points is not used; small drawings are for 16, 24 or 32");
            }
            Some((size?, Arc::<[u8]>::from(*drawing)))
        });
        build("shipped app icon", Arc::from(source.master()), small)
    }

    /// The icon a library set gives an app. `None` when its master fails its check (with a log line), so the app
    /// shows its shipped icon; a small drawing that fails is left out.
    pub fn of_set(icon: &AppIcon) -> Option<AppIconArt> {
        let bytes = |drawing: &Drawing| -> Arc<[u8]> {
            match drawing {
                Drawing::Svg(text) => Arc::<[u8]>::from(Arc::clone(text)),
                Drawing::Png(png) => Arc::clone(png.bytes()),
            }
        };
        build("app-icon set entry", bytes(&icon.master), icon.sizes.iter().map(|(size, drawing)| (*size, bytes(drawing))))
    }

    /// The drawing `drawing` at `side` x `side` physical pixels, fitted and centred; `None` for a side outside
    /// `1..=4096` or a drawing that does not draw.
    pub fn rasterise(&self, drawing: AppIconDrawing, side: u32) -> Option<ColorImage> {
        let art = self.art(drawing);
        match art {
            Art::Svg(svg) => svg_tree::rasterise(svg, side, side),
            Art::Png(png) if std::ptr::eq(art, &self.master) => match self.held_master(png) {
                Some(held) if side <= held.width() => scaled(held, side),
                // Larger than the held master: the file itself, for this one raster.
                Some(_) if side <= svg_tree::MAX_RASTER_SIDE => scaled(&self.decoded_master(png)?, side),
                Some(_) | None => None,
            },
            Art::Png(png) => png_at(png, side),
        }
    }

    /// The PNG master `png` decoded and halved to the held side, on the first call.
    fn held_master(&self, png: &[u8]) -> Option<&tiny_skia::Pixmap> {
        self.held_master.get_or_init(|| self.decoded_master(png).and_then(|master| halved(master, HELD_MASTER_SIDE))).as_ref()
    }

    /// The PNG master `png` decoded, counted.
    fn decoded_master(&self, png: &[u8]) -> Option<tiny_skia::Pixmap> {
        self.master_decodes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        decoded(png)
    }

    /// The window icon: the master at 256 pixels, rasterised the first time it is asked for and kept, so every
    /// window shows the same `Arc` while the icon is unchanged.
    pub fn window_icon(&self) -> Option<Arc<IconData>> {
        self.window
            .get_or_init(|| {
                let image = self.rasterise(AppIconDrawing::Master, WINDOW_ICON_SIDE)?;
                let rgba = image.pixels.iter().flat_map(|pixel| pixel.to_srgba_unmultiplied()).collect();
                Some(Arc::new(IconData { rgba, width: WINDOW_ICON_SIDE, height: WINDOW_ICON_SIDE }))
            })
            .clone()
    }
}

/// The icon of `master` and `small` (labelled `what` in log lines), each drawing checked once.
fn build(what: &str, master: Arc<[u8]>, small: impl IntoIterator<Item = (SmallSize, Arc<[u8]>)>) -> Option<AppIconArt> {
    let master = checked(what, AppIconSlot::Master, master)?;
    let mut drawings: [Option<Art>; 3] = [None, None, None];
    for (size, bytes) in small {
        drawings[small_index(size)] = checked(what, AppIconSlot::Small(size), bytes);
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hash_art(&master, &mut hasher);
    for art in &drawings {
        art.as_ref().map(|art| hash_art(art, &mut hasher)).hash(&mut hasher);
    }
    Some(AppIconArt {
        key: hasher.finish(),
        master,
        small: drawings,
        held_master: OnceLock::new(),
        master_decodes: AtomicUsize::new(0),
        window: OnceLock::new(),
    })
}

fn hash_art(art: &Art, hasher: &mut impl Hasher) {
    match art {
        Art::Svg(bytes) => (0u8, &**bytes).hash(hasher),
        Art::Png(bytes) => (1u8, &**bytes).hash(hasher),
    }
}

/// `bytes` as a drawing for `slot`, or why it is left out (with a log line naming `what`).
fn checked(what: &str, slot: AppIconSlot, bytes: Arc<[u8]>) -> Option<Art> {
    match drawing_kind(slot, &bytes) {
        Ok(true) => Some(Art::Png(bytes)),
        Ok(false) => Some(Art::Svg(bytes)),
        Err(reason) => {
            log::warn!("{what}: the {} is left out: {reason}", slot.name());
            None
        }
    }
}

/// Whether `bytes` draw as an app icon's `slot` where the icon is shown: a PNG whose header gives a square image
/// within the slot's largest side, or an SVG the bounded parser takes whose view box is square. The reason when not,
/// as a sentence part ("the PNG is 900 x 1024 px, not square"). A theme editor checks a picked file with it, so it
/// refuses what an app would leave out; the set file's own limits are [`AppIconSetDef::validate`]'s.
pub fn check_app_icon_drawing(slot: AppIconSlot, bytes: &[u8]) -> Result<(), String> {
    drawing_kind(slot, bytes).map(|_| ())
}

/// Whether `bytes` are a PNG (true) or an SVG (false) that draws in `slot`, or why they do not.
fn drawing_kind(slot: AppIconSlot, bytes: &[u8]) -> Result<bool, String> {
    if let Some(png) = Png::read(Arc::from(bytes)) {
        let limit = slot.max_png_side();
        if png.width() != png.height() {
            return Err(format!("the PNG is {} x {} px, not square", png.width(), png.height()));
        }
        if png.width() > limit {
            return Err(format!("the PNG is {} px a side, over {limit}", png.width()));
        }
        return Ok(true);
    }
    let size = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| svg_tree::parse(bytes).map(|tree| tree.size())));
    match size {
        Ok(Ok(size)) if (size.width() - size.height()).abs() <= SQUARE_TOLERANCE * size.width().max(size.height()) => Ok(false),
        Ok(Ok(size)) => Err(format!("the SVG view box is {} x {}, not square", size.width(), size.height())),
        Ok(Err(reason)) => Err(reason),
        Err(_) => Err("the SVG does not parse".to_owned()),
    }
}

/// The PNG `bytes` at `side` x `side` pixels, as [`scaled`] draws it.
fn png_at(bytes: &[u8], side: u32) -> Option<ColorImage> {
    if !(1..=svg_tree::MAX_RASTER_SIDE).contains(&side) {
        return None;
    }
    scaled(&decoded(bytes)?, side)
}

/// How many times `art`'s PNG master was decoded.
#[cfg(feature = "suite")]
pub(crate) fn master_decodes(art: &AppIconArt) -> usize {
    art.master_decodes.load(std::sync::atomic::Ordering::Relaxed)
}

/// The PNG `bytes` decoded; `None` when they do not decode.
fn decoded(bytes: &[u8]) -> Option<tiny_skia::Pixmap> {
    craft_png::check_palette(bytes).ok()?;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tiny_skia::Pixmap::decode_png(bytes).ok())).ok().flatten()
}

/// `pixmap` halved by averaging while it is at least twice `least` a side.
fn halved(mut pixmap: tiny_skia::Pixmap, least: u32) -> Option<tiny_skia::Pixmap> {
    while pixmap.width() >= least * 2 && pixmap.height() >= least * 2 {
        pixmap = drawn(&pixmap, pixmap.width().div_ceil(2), pixmap.height().div_ceil(2), tiny_skia::FilterQuality::Bilinear)?;
    }
    Some(pixmap)
}

/// `source` at `side` x `side` pixels: halved by averaging while at least twice the side, then scaled once with
/// bicubic filtering, so a large master shrinks without aliasing.
fn scaled(source: &tiny_skia::Pixmap, side: u32) -> Option<ColorImage> {
    if !(1..=svg_tree::MAX_RASTER_SIDE).contains(&side) {
        return None;
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Option<ColorImage> {
        let smaller;
        let source = if source.width() >= side * 2 && source.height() >= side * 2 {
            let half = drawn(source, source.width().div_ceil(2), source.height().div_ceil(2), tiny_skia::FilterQuality::Bilinear)?;
            smaller = halved(half, side)?;
            &smaller
        } else {
            source
        };
        let image = drawn(source, side, side, tiny_skia::FilterQuality::Bicubic)?;
        let pixels = image.pixels().iter().map(|p| Color32::from_rgba_premultiplied(p.red(), p.green(), p.blue(), p.alpha())).collect();
        Some(ColorImage::new([side as usize, side as usize], pixels))
    }))
    .ok()
    .flatten()
}

/// `source` scaled onto a new `width` x `height` pixmap with `quality`.
fn drawn(source: &tiny_skia::Pixmap, width: u32, height: u32, quality: tiny_skia::FilterQuality) -> Option<tiny_skia::Pixmap> {
    let mut target = tiny_skia::Pixmap::new(width, height)?;
    let scale = tiny_skia::Transform::from_scale(width as f32 / source.width() as f32, height as f32 / source.height() as f32);
    let paint = tiny_skia::PixmapPaint { quality, ..tiny_skia::PixmapPaint::default() };
    target.draw_pixmap(0, 0, source.as_ref(), &paint, scale, None);
    Some(target)
}

impl AppIconSet {
    /// The set `def` defines. Each app's icon is built at its first lookup ([`get`](AppIconSet::get)); an entry whose
    /// master fails its check is left out then, with a log line, so that app shows its shipped icon.
    pub fn new(def: &AppIconSetDef) -> AppIconSet {
        AppIconSet::built(Arc::new(def.clone()), set_key(def))
    }

    fn built(def: Arc<AppIconSetDef>, key: u64) -> AppIconSet {
        let apps = def.apps.iter().map(|(app, icon)| SetEntry { app: Arc::from(app.as_str()), icon: icon.clone(), art: OnceLock::new() }).collect();
        AppIconSet { id: def.id.clone(), key, def, apps }
    }

    /// The content key the set `def` defines has ([`AppIconSet::key`]), without building the set.
    pub fn key_of(def: &AppIconSetDef) -> u64 {
        set_key(def)
    }
}

impl SetEntry {
    /// The app's icon in set `set`, built on the first call.
    pub(crate) fn art(&self, set: &AppIconSetId) -> &Option<Arc<AppIconArt>> {
        self.art.get_or_init(|| {
            let art = AppIconArt::of_set(&self.icon);
            if art.is_none() {
                log::warn!("app-icon set {:?}: the icon of {:?} is left out", set.as_str(), &*self.app);
            }
            art.map(Arc::new)
        })
    }
}

/// How many apps' icons of `set` have been built, for the trials that a build checks no drawing.
#[cfg(feature = "suite")]
pub(crate) fn icons_built(set: &AppIconSet) -> usize {
    set.apps.iter().filter(|entry| entry.art.get().is_some()).count()
}

/// The content key of `def`: its id and every app's drawings.
fn set_key(def: &AppIconSetDef) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    def.id.as_str().hash(&mut hasher);
    let drawing = |drawing: &Drawing, hasher: &mut std::collections::hash_map::DefaultHasher| match drawing {
        Drawing::Svg(text) => (0u8, text.as_bytes()).hash(hasher),
        Drawing::Png(png) => (1u8, &**png.bytes()).hash(hasher),
    };
    for (app, icon) in &def.apps {
        app.as_str().hash(&mut hasher);
        drawing(&icon.master, &mut hasher);
        for (size, small) in &icon.sizes {
            size.hash(&mut hasher);
            drawing(small, &mut hasher);
        }
    }
    hasher.finish()
}

impl AppIconSets {
    /// The sets with `def` added, or in place of the loaded set of its id: a theme editor's draft of a set, which its
    /// preview shows while the root keeps the library's. Every other set keeps its `Arc`.
    pub fn with_set(&self, def: &AppIconSetDef) -> Arc<AppIconSets> {
        let set = Arc::new(AppIconSet::new(def));
        let mut sets = self.sets.clone();
        match sets.binary_search_by(|held| held.id.cmp(&def.id)) {
            Ok(at) => sets[at] = set,
            Err(at) => sets.insert(at, set),
        }
        Arc::new(AppIconSets { sets })
    }

    /// The sets `defs` define, as `held` holds them where it can: `held` itself when `defs` give the same sets,
    /// and otherwise a new collection that keeps each of `held`'s sets built from the same definition or one of
    /// equal content, so only a new or changed set is built. Only a definition `held` has no set of by pointer
    /// is hashed. A host calls it when its suite snapshot changes.
    pub fn follow<'a>(held: &Arc<AppIconSets>, defs: impl IntoIterator<Item = &'a Arc<AppIconSetDef>>) -> Arc<AppIconSets> {
        let mut wanted: Vec<&Arc<AppIconSetDef>> = defs.into_iter().collect();
        wanted.sort_by(|a, b| a.id.cmp(&b.id));
        wanted.dedup_by(|a, b| a.id == b.id);
        let same = wanted.len() == held.sets.len() && wanted.iter().zip(&held.sets).all(|(def, set)| Arc::ptr_eq(def, &set.def));
        if same {
            return Arc::clone(held);
        }
        let sets = wanted
            .into_iter()
            .map(|def| {
                if let Some(kept) = held.sets.iter().find(|set| Arc::ptr_eq(def, &set.def)) {
                    return Arc::clone(kept);
                }
                let key = set_key(def);
                match held.sets.iter().find(|set| set.id == def.id && set.key == key) {
                    Some(kept) => Arc::clone(kept),
                    None => Arc::new(AppIconSet::built(Arc::clone(def), key)),
                }
            })
            .collect::<Vec<_>>();
        if sets.len() == held.sets.len() && sets.iter().zip(&held.sets).all(|(new, kept)| Arc::ptr_eq(new, kept)) {
            return Arc::clone(held);
        }
        Arc::new(AppIconSets { sets })
    }
}
