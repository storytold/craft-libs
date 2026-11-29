//! Faces and the providers that hold them: weight tweaks, the face list asked per family, the regular-weight
//! wrapper for the system font provider, and the baseline placement of fallback faces.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use egui::epaint::text::Tag;
use egui::{FallbackRequest, FontData, FontFamily, FontInsert, FontPriority, FontProvider, InsertFontFamily};
use skrifa::MetadataProvider as _;
use skrifa::raw::TableProvider as _;

use super::FontRef;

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

/// Wraps the system font provider so the text faces it finds sit on the row's baseline as
/// fallbacks, as craft faces do. Emoji and symbol faces stay centred in the row.
struct OnBaseline(Arc<dyn FontProvider>);

impl FontProvider for OnBaseline {
    fn fonts_for_family(&self, family: &FontFamily) -> Vec<FontInsert> {
        self.0.fonts_for_family(family).into_iter().map(on_baseline_insert).collect()
    }

    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        self.0.font_for(request).map(on_baseline_insert)
    }
}

/// `provider` with its text faces on the row's baseline.
pub(crate) fn on_baseline(provider: Arc<dyn FontProvider>) -> Arc<dyn FontProvider> {
    Arc::new(OnBaseline(provider))
}

fn on_baseline_insert(mut insert: FontInsert) -> FontInsert {
    if is_text_face(&insert.name, &insert.data) {
        insert.data = baseline_fallback(insert.data);
    }
    insert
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
}

/// A context's installed [`FaceList`], swapped in place when the stack is installed again, so the
/// providers added before it keep their place, and the provider asked when the list misses too
/// (on the web, the one that fetches served faces).
#[derive(Default)]
pub(crate) struct Installed(RwLock<(FaceList, Option<Arc<dyn FontProvider>>)>);

impl Installed {
    /// Replaces the list and the provider asked when it misses.
    pub(crate) fn set(&self, faces: FaceList, miss: Option<Arc<dyn FontProvider>>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = (faces, miss);
    }
}

impl FontProvider for Installed {
    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let (faces, miss) = &*self.0.read().unwrap_or_else(PoisonError::into_inner);
        faces.font_for(request).or_else(|| miss.as_ref()?.font_for(request))
    }
}

/// An [`OutlinePen`](skrifa::outline::OutlinePen) that counts the drawable segments of a glyph,
/// ignoring zero-length collapsed lines and curves whose control points and endpoint all coincide
/// with the current point.
#[derive(Default)]
struct ContourCount {
    segments: usize,
    start: Option<(f32, f32)>,
    current: Option<(f32, f32)>,
}

impl skrifa::outline::OutlinePen for ContourCount {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = Some((x, y));
        self.current = Some((x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        if self.current != Some((x, y)) {
            self.segments = self.segments.saturating_add(1);
        }
        self.current = Some((x, y));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        if self.current != Some((cx0, cy0)) || self.current != Some((x, y)) {
            self.segments = self.segments.saturating_add(1);
        }
        self.current = Some((x, y));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        if self.current != Some((cx0, cy0)) || self.current != Some((cx1, cy1)) || self.current != Some((x, y)) {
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

/// Whether `font` draws at least one outline segment for `glyph_id` at `location`.
fn has_outline_contour(font: &skrifa::FontRef<'_>, glyph_id: skrifa::GlyphId, location: skrifa::instance::LocationRef<'_>) -> bool {
    let Some(outline) = font.outline_glyphs().get(glyph_id) else { return false };
    let mut pen = ContourCount::default();
    let settings = skrifa::outline::DrawSettings::unhinted(skrifa::instance::Size::unscaled(), location);
    outline.draw(settings, &mut pen).is_ok() && pen.segments > 0
}

/// Whether `font` stores a readable, non-empty `COLR` glyph for `glyph_id`.
fn has_color_glyph(font: &skrifa::FontRef<'_>, glyph_id: skrifa::GlyphId, location: skrifa::instance::LocationRef<'_>) -> bool {
    if font.color_glyphs().get_with_format(glyph_id, skrifa::color::ColorGlyphFormat::ColrV1).is_some() {
        return true;
    }
    let Ok(colr) = font.colr() else { return false };
    let Ok(Some(range)) = colr.v0_base_glyph(glyph_id) else { return false };
    let Some(layers) = colr.layer_records().and_then(Result::ok) else { return false };
    let Some(slice) = layers.get(range) else { return false };
    !slice.is_empty() && slice.iter().any(|layer| layer.glyph_id().to_u16() != 0 && has_outline_contour(font, layer.glyph_id().into(), location))
}

/// Whether `font` stores a non-empty bitmap strike glyph for `glyph_id`.
fn has_bitmap_glyph(font: &skrifa::FontRef<'_>, glyph_id: skrifa::GlyphId) -> bool {
    font.bitmap_strikes().glyph_for_size(skrifa::instance::Size::unscaled(), glyph_id).is_some_and(|bitmap| bitmap.width > 0 && bitmap.height > 0)
}

/// Bounded limits for inspecting a single OpenType `SVG ` table glyph document on the UI thread.
fn svg_glyph_limits() -> craft_svg::tree::Limits {
    craft_svg::tree::Limits {
        bytes: 1 << 20,
        depth: 32,
        tree_depth: 32,
        xml_nodes: 10_000,
        allow_dtd: false,
        refuse_entity_markup: true,
        embedded_bytes: 0,
        embedded_depth: 0,
        embedded_raster_pixels: 0,
        ..craft_svg::tree::Limits::default()
    }
}

fn svg_preflight_limits(limits: &craft_svg::tree::Limits) -> craft_svg::preflight::Limits {
    craft_svg::preflight::Limits {
        bytes: limits.bytes,
        depth: limits.depth,
        entity_bytes: limits.entity_bytes,
        refuse_entity_markup: limits.refuse_entity_markup,
        attributes: limits.attributes,
        attribute_work: limits.attribute_work,
        xml_nodes: limits.xml_nodes,
        allow_dtd: limits.allow_dtd,
    }
}

fn svg_group_has_drawable(group: &craft_svg::tree::usvg::Group) -> bool {
    group.opacity().get() > 0.0 && group.children().iter().any(svg_node_has_drawable)
}

fn svg_node_has_drawable(node: &craft_svg::tree::usvg::Node) -> bool {
    match node {
        craft_svg::tree::usvg::Node::Group(group) => svg_group_has_drawable(group),
        craft_svg::tree::usvg::Node::Path(path) => {
            path.is_visible()
                && (path.fill().is_some_and(|fill| fill.opacity().get() > 0.0) || path.stroke().is_some_and(|stroke| stroke.opacity().get() > 0.0))
        }
        craft_svg::tree::usvg::Node::Image(image) => image.is_visible(),
        craft_svg::tree::usvg::Node::Text(text) => svg_group_has_drawable(text.flattened()),
    }
}

fn svg_group_has_drawable_id(group: &craft_svg::tree::usvg::Group, target_id: &str) -> bool {
    if group.opacity().get() <= 0.0 {
        return false;
    }
    group.children().iter().any(|child| {
        if child.id() == target_id {
            svg_node_has_drawable(child)
        } else if let craft_svg::tree::usvg::Node::Group(inner) = child {
            svg_group_has_drawable_id(inner, target_id)
        } else {
            false
        }
    })
}

/// Whether `font` stores a valid `SVG ` document containing a drawable glyph description for `glyph_id`.
fn has_svg_glyph(font: &skrifa::FontRef<'_>, glyph_id: skrifa::GlyphId) -> bool {
    let Ok(svg) = font.svg() else { return false };
    let Ok(list) = svg.svg_document_list() else { return false };
    let Ok(glyph_id) = skrifa::raw::types::GlyphId16::try_from(glyph_id) else { return false };
    let records = list.document_records();
    let Ok(index) = records.binary_search_by(|record| {
        if record.start_glyph_id() > glyph_id {
            std::cmp::Ordering::Greater
        } else if record.end_glyph_id() < glyph_id {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    }) else {
        return false;
    };
    let Some(record) = records.get(index) else { return false };
    let Ok(start) = usize::try_from(record.svg_doc_offset()) else { return false };
    let Ok(len) = usize::try_from(record.svg_doc_length()) else { return false };
    let Some(end) = start.checked_add(len) else { return false };
    let Some(slice) = list.offset_data().as_bytes().get(start..end).filter(|data| !data.is_empty()) else {
        return false;
    };

    let limits = svg_glyph_limits();
    let Ok(text) = craft_svg::svgz::text(slice, limits.bytes) else { return false };
    let Ok(xml) = craft_svg::preflight::parse_text(&text, &svg_preflight_limits(&limits)) else { return false };
    let root = xml.root_element();
    if root.tag_name().name() != "svg" {
        return false;
    }

    let target_id = format!("glyph{}", glyph_id.to_u16());
    let root_is_glyph = root.attribute("id") == Some(target_id.as_str());
    if !root_is_glyph && !xml.descendants().any(|node| node.is_element() && node.attribute("id") == Some(target_id.as_str())) {
        return false;
    }

    let options = craft_svg::tree::usvg::Options {
        image_href_resolver: craft_svg::tree::usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..craft_svg::tree::usvg::Options::default()
    };
    let Ok(tree) = craft_svg::tree::parse_text(&text, &limits, &options) else { return false };
    if root_is_glyph { svg_group_has_drawable(tree.root()) } else { svg_group_has_drawable_id(tree.root(), &target_id) }
}

/// Whether `font` stores colour, bitmap or SVG glyph data for `glyph_id`.
fn has_non_outline_glyph(font: &skrifa::FontRef<'_>, glyph_id: skrifa::GlyphId, location: skrifa::instance::LocationRef<'_>) -> bool {
    has_color_glyph(font, glyph_id, location) || has_bitmap_glyph(font, glyph_id) || has_svg_glyph(font, glyph_id)
}

/// Maps `c` to a non-`.notdef` glyph ID in `font`.
fn mapped_glyph_id(font: &skrifa::FontRef<'_>, c: char) -> Option<skrifa::GlyphId> {
    font.charmap().map(c).filter(|&id| id != skrifa::GlyphId::NOTDEF)
}

/// Whether `font` maps `c` to a non-`.notdef` glyph that the active renderer draws
/// (a drawable outline, or when `color_fonts` is enabled a `COLR` or bitmap glyph, or any
/// mapped glyph for whitespace).
pub(crate) fn font_is_drawable(font: &skrifa::FontRef<'_>, c: char) -> bool {
    let Some(id) = mapped_glyph_id(font, c) else { return false };
    let location = skrifa::instance::LocationRef::default();
    if c.is_whitespace() || has_outline_contour(font, id, location) {
        return true;
    }
    #[cfg(feature = "color_fonts")]
    return has_color_glyph(font, id, location) || has_bitmap_glyph(font, id);
    #[cfg(not(feature = "color_fonts"))]
    false
}

/// Whether the face maps `c` to a non-`.notdef` glyph with a drawable outline (or colour, bitmap
/// or SVG data, or any mapped glyph for whitespace).
pub(crate) fn has_char(data: &FontData, c: char) -> bool {
    let Ok(font) = skrifa::FontRef::from_index(data.bytes(), data.index) else { return false };
    let Some(id) = mapped_glyph_id(&font, c) else { return false };
    if c.is_whitespace() {
        return true;
    }
    let location = variation_location(&font, data);
    let location = location.as_ref().map_or_else(skrifa::instance::LocationRef::default, Into::into);
    has_non_outline_glyph(&font, id, location) || has_outline_contour(&font, id, location)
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
