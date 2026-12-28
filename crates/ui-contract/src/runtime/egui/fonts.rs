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
use egui::epaint::text::{Fonts, TextOptions};
use egui::{Context, FontData, FontDefinitions, FontFamily, FontId, FontInsert, FontPriority, FontProvider, FullOutput, InsertFontFamily};
use egui::{Plugin, Ui, ViewportId};

use crate::fonts::{FontRef, refresh_system_rows};
use crate::runtime::egui::{memory, pass, repaint};
use crate::runtime::frame;

/// Gives egui `definitions`; the next pass lays text out with them. The first definitions bring the served faces'
/// provider with them, so the served faces are found from the first pass that lays text out.
pub(crate) fn set_definitions(ctx: &Context, definitions: FontDefinitions) {
    let (served, action) = memory::with::<Providers, _>(ctx, |providers| {
        let first = providers.served_since.is_none();
        let action = first.then(|| {
            if providers.replaced {
                ProviderAction::Replace(providers.all(ctx))
            } else {
                providers.mark_served(ctx);
                ProviderAction::Append(Arc::clone(&providers.served) as Arc<dyn FontProvider>)
            }
        });
        (Arc::clone(&providers.served), action)
    });
    refresh_system_rows(ctx, &definitions);
    let queued = crate::fonts::on_demand::queued_name(ctx);
    served.interface.write().unwrap_or_else(PoisonError::into_inner).seed(&definitions, queued.as_deref());
    // egui ignores an identical stack and applies a change immediately before
    // layout. Only a change deferred until the next pass needs protection.
    let pending = (ctx.cumulative_pass_nr() > 0 || frame::in_pass(ctx)) && ctx.fonts(|fonts| fonts.definitions() != &definitions);
    if pending {
        ensure_plugin(ctx);
        let pass = if frame::in_pass(ctx) { ctx.cumulative_pass_nr() } else { u64::MAX };
        memory::with::<Providers, _>(ctx, |providers| providers.pending_stack = Some(pass));
        ctx.set_fonts(definitions.clone());
        if ctx.fonts(|fonts| fonts.definitions() == &definitions) {
            memory::with::<Providers, _>(ctx, |providers| providers.pending_stack = None);
        }
    } else {
        ctx.set_fonts(definitions);
    }
    if let Some(action) = action {
        apply_provider_action(ctx, action);
    }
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
    served: Arc<Served>,
    /// The root frame in which the served faces' provider was given to egui, and whether that was inside a pass.
    served_since: Option<(u64, bool)>,
    /// Whether [`set_providers`] has taken ownership of the context's provider list. While false, pre-existing
    /// context providers (such as eframe's system font provider) are preserved by appending instead of replacing.
    replaced: bool,
    /// A stack queued after layout will rebuild the provider cache at the next pass.
    pending_stack: Option<u64>,
}

/// How to update egui's font providers on the context.
enum ProviderAction {
    Replace(Vec<Arc<dyn FontProvider>>),
    Append(Arc<dyn FontProvider>),
    Reload,
}

fn apply_provider_action(ctx: &Context, action: ProviderAction) {
    match action {
        ProviderAction::Replace(providers) => ctx.set_font_providers(providers),
        ProviderAction::Append(provider) => ctx.add_font_provider(provider),
        ProviderAction::Reload => {
            // egui has no public provider-cache reset, and skips identical definitions.
            // Before the first pass no face has been cached. Thereafter toggling one empty
            // family schedules the rebuild for the next layout without replacing or
            // extending the host's provider list.
            // A pending replacement already invalidates the cache. Cloning the
            // applied fonts here would overwrite that replacement in egui.
            if (ctx.cumulative_pass_nr() > 0 || frame::in_pass(ctx))
                && !memory::with::<Providers, _>(ctx, |providers| providers.pending_stack.is_some())
            {
                let mut definitions = ctx.fonts(|fonts| fonts.definitions().clone());
                let marker = FontFamily::Name("craft_ui.internal.reload".into());
                if definitions.families.remove(&marker).is_none() {
                    definitions.families.insert(marker, Vec::new());
                }
                ctx.set_fonts(definitions);
            }
            ctx.request_repaint();
        }
    }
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

/// Sets the context's font providers and remembers them for [`reload_providers`].
pub(crate) fn set_providers(ctx: &Context, providers: Vec<Arc<dyn FontProvider>>) {
    let all = memory::with::<Providers, _>(ctx, |kept| {
        kept.replaced = true;
        kept.kept.clone_from(&providers);
        kept.all(ctx)
    });
    ctx.set_font_providers(all);
}

/// Adds a font provider after the context's others.
pub(crate) fn add_provider(ctx: &Context, provider: Arc<dyn FontProvider>) {
    let action = memory::with::<Providers, _>(ctx, |kept| {
        kept.kept.push(Arc::clone(&provider));
        if kept.replaced { ProviderAction::Replace(kept.all(ctx)) } else { ProviderAction::Append(provider) }
    });
    apply_provider_action(ctx, action);
}

/// Sets the context's providers again, so egui forgets the characters they had no font for, drops the faces it
/// parsed (the served faces no longer served among them) and repaints. Callable from any thread.
pub(crate) fn reload_providers(ctx: &Context) {
    let action = memory::with::<Providers, _>(ctx, |kept| {
        if kept.replaced {
            ProviderAction::Replace(kept.all(ctx))
        } else if kept.served_since.is_none() {
            kept.mark_served(ctx);
            ProviderAction::Append(Arc::clone(&kept.served) as Arc<dyn FontProvider>)
        } else {
            ProviderAction::Reload
        }
    });
    apply_provider_action(ctx, action);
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

/// Whether egui's definitions hold the face called `name`.
pub(crate) fn has_face(ctx: &Context, name: &str) -> bool {
    ctx.fonts(|fonts| fonts.definitions().font_data.contains_key(name))
}

/// The first of `chars` that the proportional family has no glyph for.
pub(crate) fn first_without_glyph(ctx: &Context, chars: impl IntoIterator<Item = char>) -> Option<char> {
    // Whether a face has a glyph does not depend on the size.
    let font = FontId::default();
    ctx.fonts_mut(|fonts| chars.into_iter().find(|c| !fonts.has_glyph(&font, *c)))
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
        // Another begin-pass plugin can already have laid out text and queued a new
        // stack. Wait for it to apply before cleaning retired copies or refitting.
        let pass = ui.ctx().cumulative_pass_nr();
        let deferred = memory::with::<Providers, _>(ui.ctx(), |providers| {
            if providers.pending_stack == Some(pass) {
                return true;
            }
            providers.pending_stack = None;
            false
        });
        if deferred {
            ui.ctx().request_repaint();
        } else {
            crate::fonts::on_demand::before_pass(ui.ctx());
        }
        let steps = memory::with::<Steps, _>(ui.ctx(), |steps| steps.0.clone());
        for step in steps {
            step(ui.ctx());
        }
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
