//! The egui font calls only; the top-level `fonts` module owns the definitions, the providers and the coverage policy.
//!
//! One fonts plugin is registered per context, on first need. Its begin-pass hook runs the steps added with
//! `on_begin_pass`; its output hook runs the on-demand scan. The plugin holds no state: the provider list, the steps
//! and the loader live in the runtime store.
//!
//! The faces served one family at a time (`serve_face`: the document faces) reach egui through one provider that is
//! always last in the context's list. egui asks a provider for a family's faces the first time text is laid out in
//! it, so serving a face drops nothing egui has parsed, laid out or put in its atlas, as adding it to the definitions
//! would.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, PoisonError, RwLock};

use egui::epaint::ClippedShape;
use egui::epaint::text::{FontCacheRevision, Fonts, FontsView, GlyphRasterizer, LineBreaker, TextOptions};
use egui::{Context, FontData, FontDefinitions, FontFamily, FontId, FontInsert, FontPriority, FontProvider, FullOutput, InsertFontFamily};
use egui::{Plugin, Ui, ViewportId};

use crate::fonts::earlier::Earlier;
use crate::fonts::{FontRef, refresh_system_rows};
use crate::runtime::egui::{memory, pass, repaint};
use crate::runtime::frame;

/// Gives egui `definitions`; the next pass lays text out with them. The first definitions bring the served faces'
/// provider with them, so the served faces are found from the first pass that lays text out.
pub(crate) fn set_definitions(ctx: &Context, definitions: FontDefinitions) {
    let (served, first) = memory::with::<Providers, _>(ctx, |providers| (Arc::clone(&providers.served), providers.served_since.is_none()));
    refresh_system_rows(ctx, &definitions);
    let queued = crate::fonts::on_demand::queued_name(ctx);
    served.interface.write().unwrap_or_else(PoisonError::into_inner).seed(&definitions, queued.as_deref());
    served.earlier.write().unwrap_or_else(PoisonError::into_inner).clear();
    let (in_pass, pass) = (frame::in_pass(ctx), pass::pass_nr(ctx, ViewportId::ROOT));
    memory::with::<Providers, _>(ctx, |providers| {
        if in_pass || providers.in_begin_hook {
            providers.waiting_in = Some(pass);
        }
    });
    ctx.set_fonts(definitions);
    if first {
        reload_providers(ctx);
    }
}

/// Whether text is laid out with other fonts than the context was given last: in the rest of the root's pass in which it was
/// given definitions.
pub(crate) fn definitions_wait(ctx: &Context) -> bool {
    memory::with::<Providers, _>(ctx, |providers| providers.waiting_in) == Some(pass::pass_nr(ctx, ViewportId::ROOT))
}

/// A face served as a family of its own.
struct ServedFace {
    data: FontData,
    /// The proportional family's faces follow the face in its family.
    over_interface: bool,
    /// The served families whose faces follow the face, in order, before the interface faces: the sibling subsets of
    /// a font split over several.
    chain: Vec<String>,
}

/// The faces served one family at a time, by family name, and their interface fallback chain.
#[derive(Default)]
struct Served {
    families: RwLock<HashMap<String, ServedFace>>,
    interface: RwLock<InterfaceFaces>,
    /// The faces of the looks text on screen has from before a face came, by the names of their families.
    earlier: RwLock<HashMap<FontFamily, Vec<FontInsert>>>,
}

/// The most families of earlier looks kept: a list has one look for each face that came while it was on screen.
const MOST_EARLIER: usize = 256;

/// Serves the looks that `families` had with the faces `look`. False where egui does not ask for served faces yet, so that
/// text must be laid out with the faces at hand.
pub(crate) fn serve_earlier(ctx: &Context, look: Earlier, families: &[FontFamily]) -> bool {
    if !is_served(ctx) {
        return false;
    }
    let (served, kept) = memory::with::<Providers, _>(ctx, |providers| (Arc::clone(&providers.served), providers.kept.clone()));
    let lacks = |family: &&FontFamily| !served.earlier.read().unwrap_or_else(PoisonError::into_inner).contains_key(&look.family(family));
    let lacking: Vec<&FontFamily> = families.iter().filter(lacks).collect();
    if lacking.is_empty() {
        return true;
    }
    // The faces that came since. Of another shelf none is known to have come.
    let shelf = crate::fonts::on_demand::shelf_use(ctx).1.filter(|shelf| shelf.id == look.shelf);
    let since: Vec<&String> = shelf.iter().flat_map(|shelf| shelf.faces.iter().skip(look.loaded as usize).flatten()).collect();
    for family in lacking {
        let configured = configured(ctx, family).into_iter().map(|(name, data)| FontInsert::new(&name, data, Vec::new()));
        let provided =
            kept.iter().map(|provider| &**provider).chain([&*served as &dyn FontProvider]).flat_map(|provider| provider.fonts_for_family(family));
        let faces: Vec<FontInsert> = configured.chain(provided).filter(|face| !since.contains(&&face.name)).collect();
        let mut earlier = served.earlier.write().unwrap_or_else(PoisonError::into_inner);
        if earlier.len() >= MOST_EARLIER {
            earlier.clear();
        }
        earlier.insert(look.family(family), faces);
    }
    true
}

#[derive(Default)]
struct InterfaceFaces {
    /// The proportional family's faces, with baseline copies where needed. Set when definitions are given or a
    /// face over the interface is first served.
    faces: Option<Vec<FontInsert>>,
    /// Baseline copies of fitted faces, keyed by the proportional copy's name.
    baselines: HashMap<String, FontInsert>,
}

impl InterfaceFaces {
    fn seed(&mut self, definitions: &FontDefinitions, queued: Option<&str>) {
        self.baselines.retain(|name, _| definitions.font_data.contains_key(name) || queued == Some(name.as_str()));
        let names = definitions.families.get(&FontFamily::Proportional).map(Vec::as_slice).unwrap_or_default();
        let faces = names
            .iter()
            .filter_map(|name| {
                self.baselines
                    .get(name)
                    .cloned()
                    .or_else(|| definitions.font_data.get(name).map(|data| FontInsert::new(name, (**data).clone(), Vec::new())))
            })
            .chain(
                queued
                    .filter(|name| !definitions.font_data.contains_key(*name) && !names.iter().any(|entry| entry.as_str() == *name))
                    .and_then(|name| self.baselines.get(name))
                    .cloned(),
            )
            .collect();
        self.faces = Some(faces);
    }
}

impl FontProvider for Served {
    fn fonts_for_family(&self, family: &FontFamily) -> Vec<FontInsert> {
        let FontFamily::Name(name) = family else { return Vec::new() };
        if let Some(faces) = self.earlier.read().unwrap_or_else(PoisonError::into_inner).get(family) {
            return faces.clone();
        }
        let families = self.families.read().unwrap_or_else(PoisonError::into_inner);
        let Some(face) = families.get(&**name) else { return Vec::new() };
        let mut faces = vec![FontInsert::new(name, face.data.clone(), Vec::new())];
        for link in face.chain.iter().filter(|link| **link != **name) {
            if let Some(linked) = families.get(link) {
                faces.push(FontInsert::new(link, linked.data.clone(), Vec::new()));
            }
        }
        if face.over_interface {
            let interface = self.interface.read().unwrap_or_else(PoisonError::into_inner);
            faces.extend(interface.faces.iter().flatten().filter(|face| *face.name != **name).cloned());
        }
        faces
    }
}

/// The context's font providers, in the order egui asks them, and the served faces' provider, which follows them.
#[derive(Default)]
struct Providers {
    kept: Vec<Arc<dyn FontProvider>>,
    /// How many times `kept` changed.
    changes: u64,
    served: Arc<Served>,
    /// The root frame in which the served faces' provider was given to egui, and whether that was inside a pass.
    served_since: Option<(u64, bool)>,
    /// The root's pass in which the context was given definitions that it uses from the next one on.
    waiting_in: Option<u64>,
    /// The fonts plugin's begin-pass hook runs: egui has taken the definitions for this pass.
    in_begin_hook: bool,
}

impl Providers {
    /// The providers egui is given: the kept ones, then the served faces'.
    fn all(&mut self, ctx: &Context) -> Vec<Arc<dyn FontProvider>> {
        self.mark_served(ctx);
        self.kept.iter().cloned().chain(std::iter::once(Arc::clone(&self.served) as Arc<dyn FontProvider>)).collect()
    }

    fn mark_served(&mut self, ctx: &Context) {
        if self.served_since.is_none() {
            self.served_since = Some((pass::root_frame_nr(ctx), frame::in_pass(ctx)));
        }
    }
}

fn served(ctx: &Context) -> Arc<Served> {
    memory::with::<Providers, _>(ctx, |providers| Arc::clone(&providers.served))
}

/// The steps the fonts plugin runs at the start of every pass.
#[derive(Default)]
struct Steps(Vec<fn(&Context)>);

/// Sets the context's font providers and remembers them for [`reload_providers`]. Callable from any thread.
pub(crate) fn set_providers(ctx: &Context, providers: Vec<Arc<dyn FontProvider>>) {
    memory::with::<Providers, _>(ctx, |known| {
        known.kept = providers;
        known.changes += 1;
    });
    reload_providers(ctx);
}

/// Gives egui the served faces' provider if it does not have it: for a context that was never given definitions by us.
pub(crate) fn ensure_served(ctx: &Context) {
    if memory::with::<Providers, _>(ctx, |providers| providers.served_since.is_none()) {
        reload_providers(ctx);
    }
}

/// Adds a font provider after the context's others. Callable from any thread.
pub(crate) fn add_provider(ctx: &Context, provider: Arc<dyn FontProvider>) {
    memory::with::<Providers, _>(ctx, |known| {
        known.kept.push(provider);
        known.changes += 1;
    });
    reload_providers(ctx);
}

/// Sets the context's providers again, so egui forgets the characters they had no font for, drops the faces it
/// parsed (the served faces no longer served among them) and repaints. Callable from any thread.
pub(crate) fn reload_providers(ctx: &Context) {
    // egui takes the list outside the lock, so another thread can change it and give egui its own list in between. This
    // older one then replaced that, and the list is given again.
    loop {
        let (providers, given) = memory::with::<Providers, _>(ctx, |known| (known.all(ctx), known.changes));
        #[cfg(feature = "testing")]
        if let Some(step) = BEFORE_GIVING.take() {
            step();
        }
        ctx.set_font_providers(providers);
        if memory::with::<Providers, _>(ctx, |known| known.changes) == given {
            return;
        }
    }
}

#[cfg(feature = "testing")]
thread_local! {
    static BEFORE_GIVING: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

/// Runs `step` on this thread the next time it gives a context its providers, after it read them and before egui has
/// them: where another thread can change them.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn before_providers_given(step: impl FnOnce() + 'static) {
    BEFORE_GIVING.set(Some(Box::new(step)));
}

/// Adds a face to every family using the name and data `place` gives for each family. In replacement definitions,
/// it reuses the previous copy's slot and any unchanged font data. A new copy has the lowest priority.
/// Served families get `baseline` among their interface fallbacks. Returns the proportional copy's name.
pub(crate) fn add_face_per_family(
    ctx: &Context,
    replacement: Option<(&mut FontDefinitions, &[String])>,
    baseline: (&str, &FontData),
    mut place: impl FnMut(&FontFamily) -> (String, FontData),
) -> String {
    let mut inserts = BTreeMap::new();
    let mut proportional_name = String::new();
    let families = match &replacement {
        Some((definitions, _)) => every_family(definitions),
        None => ctx.fonts(|fonts| every_family(fonts.definitions())),
    };
    for family in families {
        let (name, data) = place(&family);
        if family == FontFamily::Proportional {
            proportional_name.clone_from(&name);
        }
        // egui skips an insertion if the name is already installed, so families sharing a name use one insert.
        let insert = inserts.entry(name.clone()).or_insert_with(|| FontInsert::new(&name, data, Vec::new()));
        insert.families.push(InsertFontFamily { family, priority: FontPriority::Lowest });
    }
    {
        let served = served(ctx);
        let mut interface = served.interface.write().unwrap_or_else(PoisonError::into_inner);
        let (name, data) = baseline;
        let baseline = FontInsert::new(name, data.clone(), Vec::new());
        if replacement.is_none()
            && let Some(faces) = &mut interface.faces
        {
            faces.push(baseline.clone());
        }
        if name != proportional_name {
            interface.baselines.insert(proportional_name.clone(), baseline);
        }
    }
    if let Some((definitions, previous_copies)) = replacement {
        for insert in inserts.into_values() {
            for family in insert.families {
                let chain = definitions.families.entry(family.family).or_default();
                if let Some(index) = chain.iter().position(|name| previous_copies.contains(name)) {
                    chain.retain(|name| !previous_copies.contains(name));
                    chain.insert(index, insert.name.clone());
                } else {
                    chain.push(insert.name.clone());
                }
            }
            if definitions.font_data.get(&insert.name).is_none_or(|data| **data != insert.data) {
                definitions.font_data.insert(insert.name, Arc::new(insert.data));
            }
        }
    } else {
        for insert in inserts.into_values() {
            ctx.add_font(insert);
        }
    }
    proportional_name
}

/// The families of the context's font definitions, with the proportional and monospace families.
fn every_family(definitions: &FontDefinitions) -> Vec<FontFamily> {
    let mut families: Vec<FontFamily> = definitions.families.keys().cloned().collect();
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        if !families.contains(&family) {
            families.push(family);
        }
    }
    families
}

/// Serves `data` as the family `family` (its face's name too): the face, then the faces of the served families of
/// `chain` that are served when egui first lays text out in the family, in order, then with `over_interface` the
/// proportional family's faces, so what the face lacks its chain and then the interface fonts draw. Returns whether
/// text laid out in the family in this pass finds it: false in the pass that first gives egui the served faces'
/// provider.
pub(crate) fn serve_face(ctx: &Context, family: &FontRef, data: FontData, over_interface: bool, chain: Vec<String>) -> bool {
    let FontFamily::Name(name) = family.family() else { return false };
    let (served, since) = memory::with::<Providers, _>(ctx, |providers| (Arc::clone(&providers.served), providers.served_since));
    if over_interface && served.interface.read().unwrap_or_else(PoisonError::into_inner).faces.is_none() {
        let queued = crate::fonts::on_demand::queued_name(ctx);
        ctx.fonts(|fonts| {
            let mut interface = served.interface.write().unwrap_or_else(PoisonError::into_inner);
            if interface.faces.is_none() {
                interface.seed(fonts.definitions(), queued.as_deref());
            }
        });
    }
    served.families.write().unwrap_or_else(PoisonError::into_inner).insert(name.to_string(), ServedFace { data, over_interface, chain });
    match since {
        Some(since) => served_live(ctx, since),
        None => {
            reload_providers(ctx);
            !frame::in_pass(ctx)
        }
    }
}

/// Whether the served faces' provider, given to egui in `since`, is the one this pass lays text out with.
fn served_live(ctx: &Context, (frame_nr, in_pass): (u64, bool)) -> bool {
    !in_pass || frame_nr < pass::root_frame_nr(ctx)
}

/// Whether text laid out in this pass finds the served faces: false before any is served and in the pass that first
/// gives egui their provider.
pub(crate) fn is_served(ctx: &Context) -> bool {
    memory::with::<Providers, _>(ctx, |providers| providers.served_since).is_some_and(|since| served_live(ctx, since))
}

/// Stops serving the families `gone`. egui keeps the faces it parsed from them until its fonts are made again
/// (`reload_providers`, or a change of the definitions or providers).
pub(crate) fn withdraw_faces(ctx: &Context, gone: &[String]) {
    let served = served(ctx);
    let mut families = served.families.write().unwrap_or_else(PoisonError::into_inner);
    for name in gone {
        families.remove(name);
    }
}

/// Whether text laid out in `font` in this pass finds a face: always in the interface and monospace families, in
/// another when egui's definitions bind it to a face or it is a served family (`serve_face`). A family only an app's own
/// `FontProvider` knows counts as unknown. egui is not asked for the family itself: it would keep one it has no face for
/// as empty, also after the family is served.
pub(crate) fn has_family(ctx: &Context, font: &FontRef) -> bool {
    let family = font.family();
    let FontFamily::Name(name) = &family else { return true };
    let bound = ctx.fonts(|fonts| {
        let definitions = fonts.definitions();
        definitions.families.get(&family).is_some_and(|faces| faces.iter().any(|face| definitions.font_data.contains_key(face)))
    });
    bound || (is_served(ctx) && served(ctx).families.read().unwrap_or_else(PoisonError::into_inner).contains_key(&**name))
}

/// Whether egui's definitions hold the face called `name`.
pub(crate) fn has_face(ctx: &Context, name: &str) -> bool {
    ctx.fonts(|fonts| fonts.definitions().font_data.contains_key(name))
}

/// Stands for the fonts egui lays text out with, which then stay as they are until the pass ends.
pub(crate) fn revision(ctx: &Context) -> FontCacheRevision {
    ctx.fonts_mut(|fonts| fonts.cache_revision_and_mark_used())
}

/// Runs `f` with the fonts egui lays text out with.
pub(crate) fn with_view<R>(ctx: &Context, f: impl FnOnce(&mut FontsView<'_>) -> R) -> R {
    ctx.fonts_mut(f)
}

/// The faces that egui's definitions have for `family`, in order.
pub(crate) fn configured(ctx: &Context, family: &FontFamily) -> Vec<(String, FontData)> {
    ctx.fonts(|fonts| {
        let definitions = fonts.definitions();
        let names = definitions.families.get(family).into_iter().flatten();
        names.filter_map(|name| Some((name.clone(), (**definitions.font_data.get(name)?).clone()))).collect()
    })
}

/// The provider of the faces served one family at a time ([`serve_face`]).
pub(crate) fn served_provider(ctx: &Context) -> Arc<dyn FontProvider> {
    served(ctx)
}

/// How the context places letters: whether their outlines are fitted to the pixels, and whether one can start between two.
pub(crate) fn glyph_placing(ctx: &Context) -> (bool, bool) {
    ctx.fonts(|fonts| (fonts.options().font_hinting, fonts.options().subpixel_binning))
}

/// All that egui lays text out with in a context, to lay it out alike in another one.
pub(crate) struct FontsCopy {
    definitions: FontDefinitions,
    providers: Vec<Arc<dyn FontProvider>>,
    rasterizers: Vec<GlyphRasterizer>,
    line_breaker: Arc<dyn LineBreaker>,
    options: TextOptions,
    pixels_per_point: f32,
    served: Arc<Served>,
}

impl FontsCopy {
    /// Call it in a pass, on the thread of `ctx`: the scale is that of the window the pass is for.
    pub(crate) fn of(ctx: &Context) -> Self {
        let served = served(ctx);
        let pixels_per_point = ctx.pixels_per_point();
        with_view(ctx, |fonts| FontsCopy {
            definitions: fonts.definitions().clone(),
            providers: fonts.font_providers().to_vec(),
            rasterizers: fonts.glyph_rasterizers().to_vec(),
            line_breaker: Arc::clone(fonts.line_breaker()),
            options: *fonts.options(),
            pixels_per_point,
            served,
        })
    }

    /// The scale and the greatest side of the atlas, for [`next_pass`].
    pub(crate) fn input(&self) -> (f32, usize) {
        (self.pixels_per_point, self.options.max_texture_side)
    }

    /// A new context with these fonts, in which text can be laid out on any thread, between two of its passes.
    pub(crate) fn context(&self) -> Context {
        let ctx = Context::default();
        memory::with::<Providers, _>(&ctx, |providers| providers.served = Arc::clone(&self.served));
        ctx.all_styles_mut(|style| style.visuals.text_options = self.options);
        ctx.set_fonts(self.definitions.clone());
        ctx.set_font_providers(self.providers.clone());
        ctx.set_glyph_rasterizers(self.rasterizers.clone());
        ctx.set_line_breaker(Arc::clone(&self.line_breaker));
        next_pass(&ctx, self.pixels_per_point, self.options.max_texture_side);
        ctx
    }
}

/// Runs an empty pass of a context that only measures, in which egui drops the texts it laid out before the last one.
pub(crate) fn next_pass(ctx: &Context, pixels_per_point: f32, max_texture_side: usize) {
    let window = egui::ViewportInfo { native_pixels_per_point: Some(pixels_per_point), ..egui::ViewportInfo::default() };
    let input = egui::RawInput {
        max_texture_side: Some(max_texture_side),
        viewports: std::iter::once((ViewportId::ROOT, window)).collect(),
        ..egui::RawInput::default()
    };
    // Nothing is painted, so nothing of the output is.
    ctx.run_ui(input, |_| {}).textures_delta.clear();
}

/// The first of `chars` that the proportional family has no glyph for.
pub(crate) fn first_without_glyph(ctx: &Context, chars: impl IntoIterator<Item = char>) -> Option<char> {
    // Whether a face has a glyph does not depend on the size.
    let font = FontId::default();
    ctx.fonts_mut(|fonts| chars.into_iter().find(|c| !fonts.has_glyph(&font, *c)))
}

/// Those of `chars` that the proportional family has no glyph for.
pub(crate) fn without_glyph(ctx: &Context, mut chars: Vec<char>) -> Vec<char> {
    let font = FontId::default();
    ctx.fonts_mut(|fonts| chars.retain(|c| !fonts.has_glyph(&font, *c)));
    chars
}

/// Asks every viewport for a pass. Callable from any thread.
#[track_caller]
pub(crate) fn wake(ctx: &Context) {
    let viewports: Vec<ViewportId> = ctx.input(|input| input.raw.viewports.keys().copied().collect());
    repaint::request_of(ctx, ViewportId::ROOT);
    for viewport in viewports {
        repaint::request_of(ctx, viewport);
    }
}

/// Adds a step to the fonts plugin's begin-pass hook. A step added twice runs once.
pub(crate) fn on_begin_pass(ctx: &Context, step: fn(&Context)) {
    memory::with::<Steps, _>(ctx, |steps| {
        if !steps.0.iter().any(|known| std::ptr::fn_addr_eq(*known, step)) {
            steps.0.push(step);
        }
    });
    ensure_plugin(ctx);
}

/// Registers the fonts plugin on `ctx` unless it is there.
pub(crate) fn ensure_plugin(ctx: &Context) {
    if ctx.plugin_opt::<FontsPlugin>().is_none() {
        ctx.add_plugin(FontsPlugin);
    }
}

/// The fonts plugin. egui holds a plugin's mutex while it calls a hook, so the struct holds no state.
struct FontsPlugin;

impl Plugin for FontsPlugin {
    fn debug_name(&self) -> &'static str {
        "craft_ui.fonts"
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let hook_runs = |runs| memory::with::<Providers, _>(ui.ctx(), |providers| providers.in_begin_hook = runs);
        hook_runs(true);
        crate::fonts::on_demand::before_pass(ui.ctx());
        let steps = memory::with::<Steps, _>(ui.ctx(), |steps| steps.0.clone());
        for step in steps {
            step(ui.ctx());
        }
        hook_runs(false);
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut FullOutput) {
        let shapes: &[ClippedShape] = &output.shapes;
        crate::fonts::on_demand::after_pass(ctx, shapes);
    }
}

/// Measures text with a font set that belongs to no context, for coverage checks and row heights.
pub(crate) struct GlyphProbe(Fonts);

impl GlyphProbe {
    /// A probe over `definitions`, with `providers` asked for characters the faces lack.
    pub(crate) fn new(definitions: FontDefinitions, providers: Vec<Arc<dyn FontProvider>>) -> Self {
        Self(Fonts::new(TextOptions::default(), definitions).with_font_providers(providers))
    }

    /// Whether the faces of `family` have a glyph for `c`.
    pub(crate) fn has(&mut self, family: &FontRef, c: char) -> bool {
        self.0.has_glyph(&FontId { family: family.family(), ..FontId::default() }, c)
    }

    /// The height of a row of `family` text at `size` points.
    pub(crate) fn row_height(&mut self, family: &FontRef, size: f32) -> f32 {
        self.0.with_pixels_per_point(1.0).row_height(&FontId::new(size, family.family()))
    }
}
