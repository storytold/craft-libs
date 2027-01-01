//! Faces and the providers that hold them: weight tweaks, the face list asked per family, the regular-weight
//! wrapper for the system font provider, and the placement of fallback faces in the row.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use craft_behavior::stable_id;
use egui::epaint::text::Tag;
use egui::{FallbackRequest, FontData, FontFamily, FontInsert, FontPriority, FontProvider, InsertFontFamily};
use skrifa::MetadataProvider as _;

use super::FontRef;
use super::digest::named;
use super::earlier::plain;
use super::stack::{cjk_ink_extent, fitted_name, into_row};

/// Sets a variable face's weight axis to `weight`, within the axis's range.
///
/// Leaves a face with no weight axis, or one whose weight is already set, as it is. Returns
/// whether it changed the face. Variable system fonts often default to their lightest instance,
/// e.g. Thin (100), so a face installed without this draws as hairlines.
pub fn set_weight(data: &mut FontData, weight: u16) -> bool {
    let wght = Tag::new(b"wght");
    if data.tweak.coords.as_ref().iter().any(|(tag, _)| *tag == wght) {
        return false;
    }
    let Some(axis) = data.variation_axes().into_iter().find(|axis| axis.tag == wght) else { return false };
    let value = f32::from(weight).clamp(axis.range.min, axis.range.max);
    if value == axis.default {
        return false;
    }
    data.tweak.coords.push(*b"wght", value);
    true
}

/// Wraps a font provider, usually the system font provider, so variable faces it finds draw
/// at each family's weight (regular, 400, unless set with [`Self::with_weight`]).
pub struct RegularWeight {
    inner: Arc<dyn FontProvider>,
    weights: Vec<(FontRef, u16)>,
}

impl RegularWeight {
    /// Wraps `inner`, with every family at the regular weight.
    pub fn new(inner: Arc<dyn FontProvider>) -> Self {
        Self { inner, weights: Vec::new() }
    }

    /// Draws faces found for `family` at `weight`, e.g. 600 for a semibold family.
    pub fn with_weight(mut self, family: FontRef, weight: u16) -> Self {
        self.weights.retain(|(f, _)| *f != family);
        self.weights.push((family, weight));
        self
    }

    fn weight(&self, family: &FontFamily) -> u16 {
        self.weights.iter().find(|(f, _)| f.family() == *family).map_or(400, |(_, w)| *w)
    }
}

impl FontProvider for RegularWeight {
    fn fonts_for_family(&self, family: &FontFamily) -> Vec<FontInsert> {
        let weight = self.weight(family);
        self.inner.fonts_for_family(family).into_iter().map(|insert| weighted(insert, weight)).collect()
    }

    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let insert = self.inner.font_for(request)?;
        Some(weighted(insert, self.weight(request.family)))
    }

    fn fingerprint(&self) -> Option<u64> {
        let inner = self.inner.fingerprint()?;
        Some(stable_id([inner.to_le_bytes().as_slice(), format!("{:?}", self.weights).as_bytes()]))
    }
}

fn weighted(mut insert: FontInsert, weight: u16) -> FontInsert {
    // egui's face store keys faces by name, so a face set to another weight needs its own.
    if set_weight(&mut insert.data, weight) && weight != 400 {
        insert.name = format!("{} @{weight}", insert.name);
    }
    insert
}

/// A craft face's data, set to sit on the primary face's baseline (the suite's egui fork puts a fallback face's glyphs
/// on the primary face's baseline and grows the row to fit them).
pub(crate) fn baseline_fallback(mut data: FontData) -> FontData {
    data.tweak.set_baseline_fallback(true);
    data
}

/// The configured row faces that system CJK fallbacks fit into, shared with the stack that updates them.
pub(super) type RowFaces = Arc<RwLock<BTreeMap<FontFamily, Arc<FontData>>>>;

/// Wraps the system font provider so its text faces sit on the row's baseline. A CJK face the provider supplies up
/// front or discovers for a family in `rows` is fitted to that family's first configured face. When fitting succeeds,
/// the face gets a name for that family ([`fitted_name`]) and is registered only there. Other text faces keep their
/// own metrics on the baseline. Emoji and symbol faces stay centered in the row.
struct OnBaseline {
    provider: Arc<dyn FontProvider>,
    rows: RowFaces,
    placed: Mutex<Vec<Placed>>,
}

/// A face that was placed in the rows of a family. egui asks for each new cluster, and few faces have all of them.
struct Placed {
    family: FontFamily,
    name: String,
    found: FontData,
    row: Option<Arc<FontData>>,
    placed: FontInsert,
}

impl FontProvider for OnBaseline {
    fn fonts_for_family(&self, family: &FontFamily) -> Vec<FontInsert> {
        let row = self.row(family);
        let row = row.as_deref().map(|data| (family, data));
        self.provider.fonts_for_family(family).into_iter().map(|insert| on_baseline_insert(row, insert)).collect()
    }

    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let insert = self.provider.font_for(request)?;
        let row = self.row(request.family);
        let mut placed = self.placed.lock().unwrap_or_else(PoisonError::into_inner);
        let is_it = |known: &Placed| {
            let same_row = known.row.as_ref().map(Arc::as_ptr) == row.as_ref().map(Arc::as_ptr);
            let (a, b) = (&known.found, &insert.data);
            let same_face = known.name == insert.name && std::ptr::eq(a.bytes(), b.bytes()) && a.index == b.index && a.tweak == b.tweak;
            same_row && same_face && known.family == *request.family
        };
        if let Some(known) = placed.iter().find(|known| is_it(known)) {
            return Some(known.placed.clone());
        }
        let (name, found) = (insert.name.clone(), insert.data.clone());
        let insert = on_baseline_insert(row.as_deref().map(|data| (request.family, data)), insert);
        if placed.len() >= MAX_PLACED {
            placed.clear();
        }
        placed.push(Placed { family: request.family.clone(), name, found, row, placed: insert.clone() });
        Some(insert)
    }

    /// The rows that faces are fitted to are not told: they come from the definitions of the context.
    fn fingerprint(&self) -> Option<u64> {
        self.provider.fingerprint()
    }
}

/// The most faces kept as they were placed. Each is a font that text on screen uses in a family.
const MAX_PLACED: usize = 256;

impl OnBaseline {
    fn row(&self, family: &FontFamily) -> Option<Arc<FontData>> {
        self.rows.read().unwrap_or_else(PoisonError::into_inner).get(family).cloned()
    }
}

/// Fits a CJK text face to the family's configured row when possible. Other text faces keep their own metrics on
/// the baseline.
fn on_baseline_insert(row: Option<(&FontFamily, &FontData)>, mut insert: FontInsert) -> FontInsert {
    if !is_text_face(&insert.name, &insert.data) {
        return insert;
    }
    if let Some((family, row)) = row
        && let Some(ink) = cjk_ink_extent(&insert.data)
    {
        let max_scale = insert.data.tweak.scale;
        if into_row(row, &mut insert.data, ink, max_scale) {
            insert.name = fitted_name(&insert.name, family);
            insert.families = vec![InsertFontFamily { family: family.clone(), priority: FontPriority::Lowest }];
            return insert;
        }
    }
    insert.data = baseline_fallback(insert.data);
    insert
}

/// Wraps `provider` to put text faces on the baseline and fit CJK faces to the configured rows in `rows`.
pub(super) fn on_baseline(provider: Arc<dyn FontProvider>, rows: RowFaces) -> Arc<dyn FontProvider> {
    Arc::new(OnBaseline { provider, rows, placed: Mutex::default() })
}

/// Whether a face draws text rather than emoji or symbols: it has no colour glyphs, and neither
/// its egui name nor its family name says emoji or symbols.
pub(crate) fn is_text_face(name: &str, data: &FontData) -> bool {
    let pictorial = |name: &str| {
        let name = name.to_lowercase();
        ["emoji", "symbol"].iter().any(|word| name.contains(word))
    };
    if pictorial(name) {
        return false;
    }
    let Ok(font) = skrifa::FontRef::from_index(data.bytes(), data.index) else { return true };
    let colour = [b"COLR", b"CBDT", b"sbix", b"SVG "].iter().any(|tag| font.table_data(skrifa::Tag::new(tag)).is_some());
    let family = font.localized_strings(skrifa::string::StringId::FAMILY_NAME).english_or_first().map(|s| s.to_string());
    !colour && !family.is_some_and(|family| pictorial(&family))
}

/// Embedded faces asked in order, per family, for a character no earlier face or provider has.
#[derive(Clone, Default)]
pub struct FaceList {
    faces: BTreeMap<String, FontData>,
    chains: BTreeMap<FontFamily, Vec<String>>,
}

impl FaceList {
    /// The faces asked for `family`, in order. A family without its own list uses the
    /// proportional one.
    pub fn chain(&self, family: &FontRef) -> &[String] {
        self.chain_of(&family.family())
    }

    fn chain_of(&self, family: &FontFamily) -> &[String] {
        self.chains.get(family).or_else(|| self.chains.get(&FontFamily::Proportional)).map_or(&[], Vec::as_slice)
    }

    /// Replaces `family`'s list. Names without data from `Self::insert` are skipped when asked.
    pub fn set_chain(&mut self, family: FontRef, names: Vec<String>) {
        self.chains.insert(family.family(), names);
    }

    /// Adds a face under `name` unless the list has one, and returns the name.
    pub(crate) fn add(&mut self, name: String, data: FontData) -> String {
        self.faces.entry(name.clone()).or_insert(data);
        name
    }

    /// Each family's list, for renaming entries in place.
    pub(crate) fn chains_mut(&mut self) -> impl Iterator<Item = (&FontFamily, &mut Vec<String>)> {
        self.chains.iter_mut()
    }

    /// Adds or replaces a face's data.
    pub fn insert(&mut self, name: &str, data: FontData) {
        self.faces.insert(name.to_owned(), data);
    }

    /// Whether the list has data for the face called `name`.
    pub fn contains(&self, name: &str) -> bool {
        self.faces.contains_key(name)
    }

    /// The data of the face called `name`, with its tweak.
    pub fn get(&self, name: &str) -> Option<&FontData> {
        self.faces.get(name)
    }

    /// Every face in the list with its name, in name order.
    pub fn faces(&self) -> impl Iterator<Item = (&str, &FontData)> {
        self.faces.iter().map(|(name, data)| (name.as_str(), data))
    }

    /// Whether both lists have the same files in the same places. A copy of a file counts as another file.
    pub(super) fn is_same(&self, other: &Self) -> bool {
        let same = |a: &FontData, b: &FontData| std::ptr::eq(a.bytes(), b.bytes()) && a.index == b.index && a.tweak == b.tweak;
        self.chains == other.chains
            && self.faces.len() == other.faces.len()
            && self.faces.iter().all(|(name, data)| other.faces.get(name).is_some_and(|other| same(data, other)))
    }

    /// Removes the face called `name` and drops it from every chain.
    pub fn remove(&mut self, name: &str) {
        self.faces.remove(name);
        for chain in self.chains.values_mut() {
            chain.retain(|n| n != name);
        }
    }
}

impl FontProvider for FaceList {
    /// The first face with the cluster's first character, preferring one that also has the
    /// cluster's other visible characters: egui shapes the whole cluster with this face.
    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let mut chars = request.cluster.chars();
        let first = chars.next()?;
        let rest: Vec<char> = chars.filter(|&c| draws(c)).collect();
        let faces =
            self.chain_of(request.family).iter().filter_map(|name| Some((name, self.faces.get(name)?))).filter(|(_, data)| has_char(data, first));
        let (name, data) = faces.clone().find(|(_, data)| rest.iter().all(|&c| has_char(data, c))).or_else(|| faces.clone().next())?;
        Some(FontInsert::new(name, data.clone(), vec![InsertFontFamily { family: request.family.clone(), priority: FontPriority::Lowest }]))
    }

    fn fingerprint(&self) -> Option<u64> {
        let faces = self.faces.iter().map(|(name, data)| named(name, data));
        Some(stable_id([format!("{:?}", self.chains).into_bytes()].into_iter().chain(faces)))
    }
}

/// A context's installed [`FaceList`], swapped in place when the stack is installed again, so the
/// providers added before it keep their place, and the provider asked when the list misses too
/// (on the web, the one that fetches served faces).
#[derive(Default)]
pub(crate) struct Installed(RwLock<InstalledFaces>);

/// What [`Installed`] asks, in the order of the fields.
#[derive(Default)]
pub(crate) struct InstalledFaces {
    /// The stack's packed faces.
    pub(crate) packed: Option<Arc<dyn FontProvider>>,
    /// The stack's faces asked after the system fonts.
    pub(crate) faces: FaceList,
    /// The provider asked when the others miss.
    pub(crate) miss: Option<Arc<dyn FontProvider>>,
}

impl Installed {
    /// Replaces what is asked.
    pub(crate) fn set(&self, faces: InstalledFaces) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = faces;
    }
}

impl FontProvider for Installed {
    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let InstalledFaces { packed, faces, miss } = &*self.0.read().unwrap_or_else(PoisonError::into_inner);
        let request = &FallbackRequest { cluster: request.cluster, family: &plain(request.family) };
        let ask = |provider: &Option<Arc<dyn FontProvider>>| provider.as_ref()?.font_for(request);
        ask(packed).or_else(|| faces.font_for(request)).or_else(|| ask(miss))
    }
}

/// An [`OutlinePen`](skrifa::outline::OutlinePen) that counts drawable segments and tracks the
/// bounding box of non-collapsed segments, ignoring zero-length collapsed lines and curves whose
/// control points and endpoint all coincide with the current point.
#[derive(Default)]
struct ContourCount {
    segments: usize,
    start: Option<(f32, f32)>,
    current: Option<(f32, f32)>,
    bounds: Option<(f32, f32, f32, f32)>,
    /// The first point of the contour in progress, and the first point after it that differs.
    origin: Option<(f32, f32)>,
    direction: Option<(f32, f32)>,
    /// Whether some contour has points off one line (a contour that retraces a line has no area; a
    /// self-intersecting one still fills its lobes, whatever its signed area).
    spread: bool,
}

impl ContourCount {
    fn include(&mut self, x: f32, y: f32) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        match (self.origin, self.direction) {
            (None, _) => self.origin = Some((x, y)),
            (Some(o), None) => {
                if o != (x, y) {
                    self.direction = Some((x - o.0, y - o.1));
                }
            }
            (Some(o), Some(d)) => {
                if f64::from(d.0) * f64::from(y - o.1) != f64::from(d.1) * f64::from(x - o.0) {
                    self.spread = true;
                }
            }
        }
        self.bounds = Some(match self.bounds {
            Some((min_x, min_y, max_x, max_y)) => (min_x.min(x), min_y.min(y), max_x.max(x), max_y.max(y)),
            None => (x, y, x, y),
        });
    }

    fn has_drawable_bounds(&self) -> bool {
        self.segments > 0 && self.spread && self.bounds.is_some_and(|(min_x, min_y, max_x, max_y)| max_x > min_x && max_y > min_y)
    }
}

impl skrifa::outline::OutlinePen for ContourCount {
    fn move_to(&mut self, x: f32, y: f32) {
        self.origin = None;
        self.direction = None;
        self.start = Some((x, y));
        self.current = Some((x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        if self.current != Some((x, y)) {
            if let Some((cx, cy)) = self.current {
                self.include(cx, cy);
            }
            self.include(x, y);
            self.segments = self.segments.saturating_add(1);
        }
        self.current = Some((x, y));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        if self.current != Some((cx0, cy0)) || self.current != Some((x, y)) {
            if let Some((cx, cy)) = self.current {
                self.include(cx, cy);
            }
            self.include(cx0, cy0);
            self.include(x, y);
            self.segments = self.segments.saturating_add(1);
        }
        self.current = Some((x, y));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        if self.current != Some((cx0, cy0)) || self.current != Some((cx1, cy1)) || self.current != Some((x, y)) {
            if let Some((cx, cy)) = self.current {
                self.include(cx, cy);
            }
            self.include(cx0, cy0);
            self.include(cx1, cy1);
            self.include(x, y);
            self.segments = self.segments.saturating_add(1);
        }
        self.current = Some((x, y));
    }

    fn close(&mut self) {
        self.current = self.start;
    }
}

/// Effective variation location for `data` when `tweak.coords` overrides any axis.
fn variation_location(font: &skrifa::FontRef<'_>, data: &FontData) -> Option<skrifa::instance::Location> {
    let coords = data.tweak.coords.as_ref();
    (!coords.is_empty()).then(|| font.axes().location(coords))
}

/// Effective variation location for `font` when `set_weight(..., weight)` is applied.
fn weight_location(font: &skrifa::FontRef<'_>, weight: u16) -> Option<skrifa::instance::Location> {
    let wght = skrifa::Tag::new(b"wght");
    let axis = font.axes().iter().find(|axis| axis.tag() == wght)?;
    let (min, max) = (axis.min_value(), axis.max_value());
    let value = if min <= max { f32::from(weight).clamp(min, max) } else { f32::from(weight) };
    (value != axis.default_value()).then(|| font.axes().location([(wght, value)]))
}

/// Whether `font` draws a non-degenerate outline (nonzero width and height) for `glyph_id` at `location`.
fn has_outline_contour(font: &skrifa::FontRef<'_>, glyph_id: skrifa::GlyphId, location: skrifa::instance::LocationRef<'_>) -> bool {
    let Some(outline) = font.outline_glyphs().get(glyph_id) else { return false };
    let mut pen = ContourCount::default();
    let settings = skrifa::outline::DrawSettings::unhinted(skrifa::instance::Size::unscaled(), location);
    outline.draw(settings, &mut pen).is_ok() && pen.has_drawable_bounds()
}

#[cfg(feature = "color_fonts")]
struct DrawableColorPainter<'a> {
    font: &'a skrifa::FontRef<'a>,
    location: skrifa::instance::LocationRef<'a>,
    clips: Vec<bool>,
    drew: bool,
}

#[cfg(feature = "color_fonts")]
impl skrifa::color::ColorPainter for DrawableColorPainter<'_> {
    fn push_transform(&mut self, _transform: skrifa::color::Transform) {}

    fn pop_transform(&mut self) {}

    fn push_clip_glyph(&mut self, glyph_id: skrifa::GlyphId) {
        self.clips.push(has_outline_contour(self.font, glyph_id, self.location));
    }

    fn push_clip_box(&mut self, clip_box: skrifa::raw::types::BoundingBox<f32>) {
        self.clips.push(clip_box.x_max > clip_box.x_min && clip_box.y_max > clip_box.y_min);
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, brush: skrifa::color::Brush<'_>) {
        let visible = match brush {
            skrifa::color::Brush::Solid { alpha, .. } => alpha > 0.0,
            skrifa::color::Brush::LinearGradient { color_stops, .. }
            | skrifa::color::Brush::RadialGradient { color_stops, .. }
            | skrifa::color::Brush::SweepGradient { color_stops, .. } => color_stops.iter().any(|stop| stop.alpha > 0.0),
        };
        if visible && self.clips.iter().all(|&non_empty| non_empty) {
            self.drew = true;
        }
    }

    fn push_layer(&mut self, _composite_mode: skrifa::color::CompositeMode) {}
}

/// Whether `font` stores a readable, non-empty `COLR` glyph for `glyph_id`.
#[cfg(feature = "color_fonts")]
fn has_color_glyph(font: &skrifa::FontRef<'_>, glyph_id: skrifa::GlyphId, location: skrifa::instance::LocationRef<'_>) -> bool {
    let Some(glyph) = font.color_glyphs().get(glyph_id) else { return false };
    let mut painter = DrawableColorPainter { font, location, clips: Vec::new(), drew: false };
    glyph.paint(location, &mut painter).is_ok() && painter.drew
}

/// Whether `font` stores a non-empty bitmap strike glyph for `glyph_id`.
#[cfg(feature = "color_fonts")]
fn has_bitmap_glyph(font: &skrifa::FontRef<'_>, glyph_id: skrifa::GlyphId) -> bool {
    font.bitmap_strikes().glyph_for_size(skrifa::instance::Size::unscaled(), glyph_id).is_some_and(|bitmap| bitmap.width > 0 && bitmap.height > 0)
}

/// Maps `c` to a non-`.notdef` glyph ID in `font`.
fn mapped_glyph_id(font: &skrifa::FontRef<'_>, c: char) -> Option<skrifa::GlyphId> {
    font.charmap().map(c).filter(|&id| id != skrifa::GlyphId::NOTDEF)
}

/// Whether `font` maps `c` to a non-`.notdef` glyph that the active renderer draws at `location`
/// (a drawable outline, or when `color_fonts` is enabled a `COLR` or bitmap glyph, or any
/// mapped glyph for whitespace or invisible format characters).
fn font_is_drawable_at(font: &skrifa::FontRef<'_>, c: char, location: skrifa::instance::LocationRef<'_>) -> bool {
    let Some(id) = mapped_glyph_id(font, c) else { return false };
    let drawn = !draws(c) || has_outline_contour(font, id, location);
    #[cfg(feature = "color_fonts")]
    let drawn = drawn || has_color_glyph(font, id, location) || has_bitmap_glyph(font, id);
    drawn
}

/// Whether `font` maps `c` to a non-`.notdef` glyph that the active renderer draws when
/// registered at `weight` (via [`set_weight`]): a drawable outline, or when `color_fonts` is
/// enabled a `COLR` or bitmap glyph, or any mapped glyph for whitespace or invisible format
/// characters.
pub(crate) fn font_is_drawable_at_weight(font: &skrifa::FontRef<'_>, c: char, weight: u16) -> bool {
    if !draws(c) {
        return mapped_glyph_id(font, c).is_some();
    }
    let location = weight_location(font, weight);
    let location = location.as_ref().map_or_else(skrifa::instance::LocationRef::default, Into::into);
    font_is_drawable_at(font, c, location)
}

/// Whether the face maps `c` to a non-`.notdef` glyph that the active renderer draws at the
/// face's effective variation location.
pub(crate) fn has_char(data: &FontData, c: char) -> bool {
    let Ok(font) = skrifa::FontRef::from_index(data.bytes(), data.index) else { return false };
    if !draws(c) {
        return mapped_glyph_id(&font, c).is_some();
    }
    let location = variation_location(&font, data);
    let location = location.as_ref().map_or_else(skrifa::instance::LocationRef::default, Into::into);
    font_is_drawable_at(&font, c, location)
}

/// Whether `c` shows a glyph: not whitespace, a control, a format character or another invisible
/// mark.
pub(crate) fn draws(c: char) -> bool {
    !(c.is_whitespace()
        || c.is_control()
        || matches!(
            c,
            '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'
        )
        || matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}'))
}
