//! Installing a stack in a context: definitions, providers, and the reinstall once the OS interface face resolves.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use egui::{Context, FontData, FontDefinitions, FontFamily, FontProvider};

use super::{CjkRows, SEMIBOLD, Stack, SystemFonts, TAB_TITLE, row_face};
use crate::fonts::digest::read_ahead;
use crate::fonts::earlier::{AsEarlier, Earlier};
use crate::fonts::faces::{Installed, InstalledFaces, RowFaces, on_baseline};
use crate::fonts::served::loader;
use crate::fonts::system::installed_system_font_provider;
use crate::fonts::system::ui_face::{self, SYSTEM_UI_REGULAR, SYSTEM_UI_SEMIBOLD, SystemUiFace};
use crate::fonts::{FontRef, RegularWeight, load_with, system_font_provider};
use crate::runtime::egui::fonts::{self as egui_fonts, GlyphProbe};
use crate::runtime::egui::memory;

/// Starts building the system font index for a context.
type StartIndex = fn(&Context);

/// What a context remembers of the stack installed in it and of the font definitions it was given last.
#[derive(Default)]
struct State {
    /// The facts of the definitions given last ([`record_facts`]).
    facts: StackFacts,
    /// The provider that serves the stack's faces after the system fonts, swapped in place by every install.
    installed: Option<Arc<Installed>>,
    /// The provider that serves the stack's packed faces ahead of the system fonts, swapped in place by every install.
    leading: Arc<Installed>,
    /// A stack installed before the OS face resolved, to install again with it.
    pending: Option<Stack>,
    /// The stack installed last, which answers what the context can draw ([`installed_covers`]).
    stack: Option<Stack>,
    /// How many stacks were installed.
    installs: u64,
    /// The configured row faces read by the context's system provider.
    system_rows: RowFaces,
    /// The look its text is laid out in now.
    earlier: Option<Earlier>,
}

/// How many stacks were installed in `ctx`.
pub(in crate::fonts) fn installs(ctx: &Context) -> u64 {
    memory::with::<State, _>(ctx, |state| state.installs)
}

/// The stack installed in `ctx` last, and the providers that only have faces of it.
pub(in crate::fonts) fn installed(ctx: &Context) -> (Option<Stack>, Vec<Arc<dyn FontProvider>>) {
    memory::with::<State, _>(ctx, |state| {
        let after = state.installed.clone().map(|installed| installed as Arc<dyn FontProvider>);
        (state.stack.clone(), after.into_iter().chain([Arc::clone(&state.leading) as Arc<dyn FontProvider>]).collect())
    })
}

/// What a context remembers of its stack, to tell the same of another context that has its fonts.
pub(crate) struct StackCopy {
    facts: StackFacts,
    installed: Option<Arc<Installed>>,
    leading: Arc<Installed>,
    stack: Option<Stack>,
    installs: u64,
}

impl StackCopy {
    pub(crate) fn of(ctx: &Context) -> Self {
        memory::with::<State, _>(ctx, |state| StackCopy {
            facts: state.facts,
            installed: state.installed.clone(),
            leading: Arc::clone(&state.leading),
            stack: state.stack.clone(),
            installs: state.installs,
        })
    }

    /// `ctx` has the fonts already.
    pub(crate) fn give(&self, ctx: &Context) {
        memory::with::<State, _>(ctx, |state| {
            state.facts = self.facts;
            state.installed.clone_from(&self.installed);
            state.leading = Arc::clone(&self.leading);
            state.stack.clone_from(&self.stack);
            state.installs = self.installs;
        });
    }
}

/// The size, in points, at which the leading face's line height is measured. Large, so the pixel rounding of a row
/// height is negligible in the ratio.
const LINE_PROBE_SIZE: f32 = 100.0;

/// What text layout and control sizing read of the font definitions a context was given last ([`crate::fonts::load`],
/// which a stack's install calls), read once per layout or pass.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct StackFacts {
    /// Whether the OS's interface face draws in the proportional family ([`craft_theme::InterfaceFont::System`], once
    /// the face resolved).
    pub system_ui: bool,
    /// Whether the semibold family ([`SEMIBOLD`]) exists.
    pub semibold: bool,
    /// Whether the tab-title family ([`TAB_TITLE`]) exists.
    pub tab_title: bool,
    /// The line height per point of text of the face that leads the proportional family; 0 before a stack installs.
    pub line_ratio: f32,
    /// The look that text is laid out in instead of with all faces at hand ([`crate::fonts::earlier::Look`]).
    pub earlier: Option<Earlier>,
}

/// The facts of the font definitions `ctx` was given last, and the look its text has now.
pub(crate) fn stack_facts(ctx: &Context) -> StackFacts {
    memory::with::<State, _>(ctx, |state| StackFacts { earlier: state.earlier, ..state.facts })
}

/// Has the text of `ctx` laid out in the look `look` from now on. The look before.
pub(in crate::fonts) fn set_earlier(ctx: &Context, look: Option<Earlier>) -> Option<Earlier> {
    memory::with::<State, _>(ctx, |state| std::mem::replace(&mut state.earlier, look))
}

/// The families that the interface's text is laid out in.
pub(in crate::fonts) fn interface_families(ctx: &Context) -> Vec<FontFamily> {
    let facts = stack_facts(ctx);
    let named = [(facts.semibold, SEMIBOLD), (facts.tab_title, TAB_TITLE)].into_iter().filter(|(is_there, _)| *is_there);
    [FontFamily::Proportional, FontFamily::Monospace].into_iter().chain(named.map(|(_, name)| FontFamily::Name(name.into()))).collect()
}

/// Updates the system provider's row faces before egui takes the new definitions and rebuilds its fonts.
pub(crate) fn refresh_system_rows(ctx: &Context, definitions: &FontDefinitions) {
    memory::with::<State, _>(ctx, |state| {
        if let Some(stack) = &state.stack {
            let rows = cjk_row_faces(definitions, stack.cjk_rows);
            *state.system_rows.write().unwrap_or_else(PoisonError::into_inner) = rows;
        }
    });
}

/// The first configured face with data in each family, for fitting system CJK fallbacks with [`CjkRows::Fit`].
fn cjk_row_faces(definitions: &FontDefinitions, rows: CjkRows) -> BTreeMap<FontFamily, Arc<FontData>> {
    if rows != CjkRows::Fit {
        return BTreeMap::new();
    }
    definitions.families.keys().filter_map(|family| Some((family.clone(), Arc::clone(row_face(definitions, family)?)))).collect()
}

/// Records the facts of `definitions`, which `ctx` is given now: `providers` serve the characters their faces lack, to
/// the probe that measures the line ratio.
pub(in crate::fonts) fn record_facts(ctx: &Context, definitions: &FontDefinitions, providers: Vec<Arc<dyn FontProvider>>) {
    let proportional = definitions.families.get(&FontFamily::Proportional).map(Vec::as_slice).unwrap_or_default();
    let facts = StackFacts {
        system_ui: proportional.iter().any(|name| name == SYSTEM_UI_REGULAR) && definitions.font_data.contains_key(SYSTEM_UI_REGULAR),
        semibold: definitions.families.contains_key(&FontFamily::Name(SEMIBOLD.into())),
        tab_title: definitions.families.contains_key(&FontFamily::Name(TAB_TITLE.into())),
        line_ratio: GlyphProbe::new(definitions.clone(), providers).row_height(&FontRef::proportional(), LINE_PROBE_SIZE) / LINE_PROBE_SIZE,
        earlier: None,
    };
    memory::with::<State, _>(ctx, |state| state.facts = facts);
}

/// Whether the stack installed in `ctx` last covers `language` ([`Stack::covers_language`]); `false` before any
/// install. The stack is cloned out of the context's memory so the glyph probe runs without holding it.
pub(crate) fn installed_covers(ctx: &Context, language: &str, with_system: bool) -> bool {
    let stack = memory::with::<State, _>(ctx, |state| state.stack.clone());
    stack.is_some_and(|stack| stack.covers_language(language, with_system))
}

/// Installs the stack kept for `ctx` once the OS face has resolved: the first pass after it resolves.
fn install_pending(ctx: &Context) {
    let Some(face) = ui_face::resolved() else { return };
    let pending = memory::with::<State, _>(ctx, |state| state.pending.take());
    if let Some(mut stack) = pending {
        stack.provide_system_ui(face);
        stack.install(ctx);
        egui_fonts::wake(ctx);
    }
}

impl Stack {
    /// Install the faces and providers in `ctx`. Call it again when the UI language changes. Inside
    /// a pass the new fonts ask one discard pass ([`crate::fonts::load`]).
    ///
    /// The stack's system font provider (the `system_fonts` feature on desktop, or
    /// [`super::UiFonts::system_provider`]) replaces the context's font providers, such as the one
    /// eframe adds, as does [`SystemFonts::Off`]. Without one, the context keeps the providers an
    /// earlier stack gave it and the stack's faces are asked after them. egui does not tell which
    /// providers it has, so any install drops those the app or eframe gave the context with egui's
    /// own calls: give the app's provider to [`super::UiFonts::system_provider`] instead.
    ///
    /// A stack with [`super::UiFonts::served_faces`] and a [`super::UiFonts::fetcher`] also fetches
    /// them (see there); the faces already fetched for an earlier stack are added at once.
    ///
    /// A stack built with [`craft_theme::InterfaceFont::System`] before the system face resolved is
    /// installed without it, then again with it at the start of the first pass after it resolves,
    /// unless another stack is installed in `ctx` first (see [`super::UiFonts::interface_font`]).
    pub fn install(&self, ctx: &Context) {
        if self.system_ui_pending
            && let Some(face) = ui_face::resolved()
        {
            let mut stack = self.clone();
            stack.provide_system_ui(face);
            return stack.install(ctx);
        }
        if !self.served.is_empty()
            && let Some(fetcher) = &self.fetcher
        {
            return loader::install(ctx, self.clone(), Arc::clone(fetcher));
        }
        self.install_faces(ctx, None);
    }

    /// [`Self::install`] without fetching; `miss` is asked for characters no face has.
    pub(in crate::fonts) fn install_faces(&self, ctx: &Context, miss: Option<Arc<dyn FontProvider>>) {
        let (installed, added, leading, replaced, rows) = memory::with::<State, _>(ctx, |state| {
            state.installs += 1;
            let replaced = (state.pending.take(), state.stack.replace(self.clone()));
            state.pending = self.system_ui_pending.then(|| self.clone());
            let rows = Arc::clone(&state.system_rows);
            let leading = Arc::clone(&state.leading);
            match &state.installed {
                Some(installed) => (Arc::clone(installed), false, leading, replaced, rows),
                None => {
                    let installed = Arc::new(Installed::default());
                    state.installed = Some(Arc::clone(&installed));
                    (installed, true, leading, replaced, rows)
                }
            }
        });
        // egui compares the definitions, which don't list the packed faces and those after the system fonts, and keeps the
        // faces it chose while they match.
        let found_changed = replaced.1.as_ref().is_some_and(|old| {
            let same_faces = old.packed.len() == self.packed.len()
                && self.packed.iter().all(|(name, face)| old.packed.get(name).is_some_and(|before| before.same_font(face)));
            let same_places = old.definitions.families == self.definitions.families && old.cjk_rows == self.cjk_rows;
            !same_faces || (!self.packed.is_empty() && !same_places) || !old.after_system.is_same(&self.after_system)
        });
        drop(replaced);
        read_ahead(self.definitions.font_data.values().map(|data| &**data).chain(self.after_system.faces().map(|(_, data)| data)));
        load_with(ctx, self.checked_definitions(), self.providers(false));
        let (system, start_index) = self.context_lookup(rows);
        if added && system.is_none() {
            egui_fonts::add_provider(ctx, Arc::clone(&installed) as Arc<dyn FontProvider>);
        }
        let (first, packed) = if system.is_some() { (self.packed_provider(), None) } else { (None, self.packed_provider()) };
        // The context may still ask this provider for an earlier stack that had system fonts.
        leading.set(InstalledFaces { packed: first, ..InstalledFaces::default() });
        installed.set(InstalledFaces { packed, faces: self.after_system.clone(), miss });
        if let Some(system) = system {
            let mut providers: Vec<_> = std::iter::once(leading as Arc<dyn FontProvider>).chain(system).collect();
            providers.push(installed as Arc<dyn FontProvider>);
            egui_fonts::set_providers(ctx, providers);
        } else if found_changed {
            egui_fonts::reload_providers(ctx);
        }
        if let Some(start) = start_index {
            start(ctx);
        }
        if self.system_ui_pending {
            egui_fonts::on_begin_pass(ctx, install_pending);
            ui_face::wake_on_resolve(ctx);
        }
    }

    /// Add the system face's data to its slots ([`SYSTEM_UI_REGULAR`], [`SYSTEM_UI_SEMIBOLD`]) and
    /// fit the CJK faces into its rows, or with `None` (no face resolves) drop the empty slots.
    pub(in crate::fonts) fn provide_system_ui(&mut self, face: Option<&SystemUiFace>) {
        self.system_ui_pending = false;
        for (name, data) in [(SYSTEM_UI_REGULAR, face.map(|f| &f.regular)), (SYSTEM_UI_SEMIBOLD, face.map(|f| &f.semibold))] {
            match data {
                Some(data) => {
                    if self.definitions.families.values().any(|chain| chain.iter().any(|n| n == name)) {
                        self.definitions.font_data.insert(name.to_owned(), Arc::new(data.clone()));
                    }
                }
                None if !self.definitions.font_data.contains_key(name) => {
                    for chain in self.definitions.families.values_mut() {
                        chain.retain(|n| n != name);
                    }
                }
                None => {}
            }
        }
        if face.is_some() {
            let cjk_faces = self.cjk_faces.clone();
            self.fit_into_rows(&cjk_faces);
        }
    }

    /// A glyph probe over the stack, for coverage checks. `with_system` adds the system font
    /// provider.
    pub(in crate::fonts) fn probe(&self, with_system: bool) -> GlyphProbe {
        GlyphProbe::new(self.checked_definitions(), self.providers(with_system))
    }

    fn providers(&self, with_system: bool) -> Vec<Arc<dyn FontProvider>> {
        let mut providers: Vec<Arc<dyn FontProvider>> = self.packed_provider().into_iter().collect();
        if with_system {
            let rows = Arc::new(RwLock::new(cjk_row_faces(&self.definitions, self.cjk_rows)));
            providers.extend(self.system_lookup(rows).flatten());
        }
        providers.push(Arc::new(self.after_system.clone()));
        providers
    }

    /// The system font lookup that goes before the stack's own providers: `Some(None)` for none
    /// ([`SystemFonts::Off`]), `None` when the stack has no provider of its own and leaves the
    /// lookup to whatever the context has.
    fn system_lookup(&self, rows: RowFaces) -> Option<Option<Arc<dyn FontProvider>>> {
        if self.system == SystemFonts::Off {
            return Some(None);
        }
        let system = self.system_provider.clone().or_else(|| system_font_provider(&self.ui_language))?;
        Some(Some(self.regular_weight(system, rows)))
    }

    /// [`Self::system_lookup`] for [`Self::install`]. The default system provider doesn't block
    /// the UI thread; the returned function starts its index for the context.
    fn context_lookup(&self, rows: RowFaces) -> (Option<Option<Arc<dyn FontProvider>>>, Option<StartIndex>) {
        if self.system_provider.is_none()
            && self.system != SystemFonts::Off
            && let Some((provider, start)) = installed_system_font_provider(&self.ui_language)
        {
            return (Some(Some(self.regular_weight(provider, rows))), Some(start));
        }
        (self.system_lookup(rows), None)
    }

    /// `provider` at each family's weight, its text faces on the row's baseline and its CJK faces fitted into the
    /// rows with [`super::CjkRows::Fit`].
    fn regular_weight(&self, provider: Arc<dyn FontProvider>, rows: RowFaces) -> Arc<dyn FontProvider> {
        let weighted =
            self.weights.iter().fold(RegularWeight::new(provider), |p, (family, weight): &(FontRef, u16)| p.with_weight(family.clone(), *weight));
        Arc::new(AsEarlier(on_baseline(Arc::new(weighted), rows)))
    }
}
