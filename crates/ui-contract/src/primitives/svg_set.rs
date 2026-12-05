//! The SVG icon catalog the build embeds, the app icon sets registered beside it, and their rasteriser.

use craft_svg::tree::draw::{self as svg_draw, tiny_skia};
use egui::{Color32, ColorImage};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use super::svg_tree;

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
}

/// The registered sets, the sorted index of their icon names, and each icon's runs.
struct Registry {
    sets: Vec<&'static AppIcons>,
    index: Vec<Named>,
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
    Ok(IconRuns { documents: documents.into_iter().map(|(_, document)| Arc::from(document.into_bytes())).collect(), order: Arc::from(order) })
}

/// Process-wide like the generated catalog: it is the icon catalog, not pass state.
static APPS: RwLock<Registry> = RwLock::new(Registry { sets: Vec::new(), index: Vec::new(), runs: Vec::new() });

/// An icon the lookup found: a catalog position or an app set's icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Entry {
    /// The position in the built-in catalog.
    Catalog(usize),
    /// The icon `icon` of the registered set `set`.
    App { set: usize, icon: usize },
}

/// The icon called `name`: the built-in catalog first, then the registered app sets.
pub(crate) fn lookup(name: &str) -> Option<Entry> {
    if let Some(index) = find(name) {
        return Some(Entry::Catalog(index));
    }
    let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
    let at = registry.index.binary_search_by(|named| named.name.cmp(name)).ok()?;
    let (set, icon) = registry.resolve(at)?;
    Some(Entry::App { set, icon })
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
    image(draw(svg, None, None, px, 0.0, false), px, false, || "app icon fill".to_owned())
}

/// The position of the icon called `name` in the catalog.
pub(crate) fn find(name: &str) -> Option<usize> {
    NAMES.binary_search(&name).ok()
}

/// Every icon name, sorted.
pub(crate) fn names() -> &'static [&'static str] {
    &NAMES
}

/// Whether `entry` flips under right-to-left; no app icon does.
pub(crate) fn directional(entry: Entry) -> bool {
    match entry {
        Entry::Catalog(index) => DIRECTIONAL[index],
        Entry::App { .. } => false,
    }
}

/// The document's own stroke width of `entry` in `set`, `None` for a document drawn with fills or as drawn.
pub(crate) fn entry_stroke_width(entry: Entry, set: IconSet) -> Option<f32> {
    match entry {
        Entry::Catalog(index) => stroke_width(index, set),
        Entry::App { set: s, icon } => app_icon(s, icon).2,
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

/// One run under its class sheet, or the whole icon as one silhouette.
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
            Layer::Silhouette => ".on, .on * { visibility: hidden }",
        })
    }
}

/// The `layer` of `entry` at `px` x `px` physical pixels, in white or, for a [`Class::Fixed`] run, as drawn. A catalog entry
/// has only a silhouette, drawn as [`rasterise`]; its run layers are transparent. An app entry is drawn with its
/// set's stroke width, the layer's parts only.
pub(crate) fn rasterise_entry(entry: Entry, set: IconSet, px: u32, stroke_px: f32, mirrored: bool, layer: Layer) -> ColorImage {
    match (entry, layer) {
        (Entry::Catalog(index), Layer::Silhouette) => rasterise(index, set, px, stroke_px, mirrored),
        (Entry::Catalog(_), _) => ColorImage::filled([px as usize; 2], Color32::TRANSPARENT),
        (Entry::App { set: s, icon }, layer) => {
            let (name, svg, own) = app_icon(s, icon);
            let run = match layer {
                Layer::Run { run, .. } => {
                    let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
                    registry.runs_at(s, icon).and_then(|runs| runs.documents.get(usize::from(run)).cloned())
                }
                Layer::Silhouette => None,
            };
            let drawn = match (&run, layer) {
                (None, Layer::Run { .. }) => Err("unknown icon run".to_owned()),
                _ => draw(run.as_deref().unwrap_or(svg), layer.style_sheet(), own, px, stroke_px, mirrored),
            };
            image(drawn, px, matches!(layer, Layer::Run { class: Class::Fixed, .. }), || format!("app icon {name}"))
        }
    }
}

/// The image of a drawn pixmap, in white with the drawing's alpha or, when `as_drawn`, in its own colours; a failed
/// drawing gives a transparent image and a log line.
fn image(drawn: Result<tiny_skia::Pixmap, String>, px: u32, as_drawn: bool, label: impl FnOnce() -> String) -> ColorImage {
    let size = [px as usize; 2];
    match drawn {
        // Both tiny-skia's pixels and egui's colours are premultiplied.
        Ok(pixmap) if as_drawn => {
            ColorImage::new(size, pixmap.pixels().iter().map(|p| Color32::from_rgba_premultiplied(p.red(), p.green(), p.blue(), p.alpha())).collect())
        }
        Ok(pixmap) => ColorImage::new(size, pixmap.pixels().iter().map(|p| Color32::from_white_alpha(p.alpha())).collect()),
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
    image(drawn, px, false, || format!("icon {} in {}", NAMES[index], set.id()))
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

/// `svg` with each `stroke-width="..."` attribute multiplied by `factor`.
fn scale_stroke_widths(svg: &str, factor: f32) -> String {
    const ATTR: &str = "stroke-width=\"";
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(start) = rest.find(ATTR) {
        let value_start = start + ATTR.len();
        out.push_str(&rest[..value_start]);
        rest = &rest[value_start..];
        let end = rest.find('"').unwrap_or(rest.len());
        match rest[..end].parse::<f32>() {
            Ok(width) => out.push_str(&format!("{:.3}", width * factor)),
            Err(_) => out.push_str(&rest[..end]),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}
