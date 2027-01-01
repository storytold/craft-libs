//! What a context's text layout rests on: the faces it has in every run of the app, which name a measure, and those that
//! come while it runs, which a measured text says it rests on.
//!
//! Which face draws a character depends on nothing but the character, the family's faces and the providers. So a text whose
//! characters all have a face of the first kind keeps its size whatever else is loaded.

use super::digest::{Numbers, named, unique};
use super::earlier;
use super::on_demand::{self, ShelfUse};
use super::stack::{self, Stack};
use super::{FontRef, SEMIBOLD, TAB_TITLE};
use crate::runtime::egui::fonts as egui_fonts;
use crate::runtime::egui::memory;
use craft_behavior::{FacesNow, Reliance, stable_id};
use egui::epaint::text::{ClusterFace, FontCacheRevision, LineBreaker};
use egui::text::LayoutJob;
use egui::{Context, FontFamily, FontPriority, FontProvider};
use std::sync::Arc;

/// The font set of a context, read once for each change of it.
pub(crate) struct FontSet {
    /// Goes to another number with each change.
    pub(crate) number: u64,
    /// What names it: the faces of each family of the interface in the order they stand in for each other, those that the
    /// stack brings for the characters they lack, and what else draws text. No entry has a face that was loaded on demand,
    /// unless a face that was not follows it.
    pub(crate) entries: Vec<Vec<u8>>,
    line_breaker: Arc<dyn LineBreaker>,
    /// The faces loaded on demand that egui has.
    loaded: Vec<String>,
    shelf: Option<Arc<ShelfUse>>,
    /// egui's providers after the definitions.
    providers: Vec<Provider>,
    /// How many of `providers`, from the first, only have faces of the stack, which are in the entries.
    settled: usize,
}

struct Provider {
    asked: Arc<dyn FontProvider>,
    is_own: bool,
}

/// When a font set was read.
#[derive(PartialEq)]
struct ReadAt {
    fonts: FontCacheRevision,
    installs: u64,
    loader: u64,
}

#[derive(Default)]
struct Known(Option<(ReadAt, Arc<FontSet>)>);

impl FontSet {
    /// The font set `ctx` lays text out with now. `None` in the rest of a pass in which the context was given other fonts,
    /// which it uses from the next one on. Call it after the context's first pass has begun, as all that lays text out.
    pub(crate) fn of(ctx: &Context) -> Option<Arc<FontSet>> {
        if egui_fonts::definitions_wait(ctx) {
            return None;
        }
        let (loader, shelf) = on_demand::shelf_use(ctx);
        let at = ReadAt { fonts: egui_fonts::revision(ctx), installs: stack::installs(ctx), loader };
        let known = memory::with::<Known, _>(ctx, |known| known.0.as_ref().filter(|(of, _)| *of == at).map(|(_, set)| Arc::clone(set)));
        if known.is_some() {
            return known;
        }
        let set = Arc::new(FontSet::read(ctx, shelf));
        memory::with::<Known, _>(ctx, |known| known.0.replace((at, Arc::clone(&set))));
        Some(set)
    }

    fn read(ctx: &Context, shelf: Option<Arc<ShelfUse>>) -> Self {
        let (stack, mut own) = stack::installed(ctx);
        own.push(egui_fonts::served_provider(ctx));
        let is_own = |provider: &Arc<dyn FontProvider>| own.iter().any(|own| std::ptr::addr_eq(Arc::as_ptr(own), Arc::as_ptr(provider)));
        let (providers, rasterizers, line_breaker) = egui_fonts::with_view(ctx, |fonts| {
            let providers = fonts.font_providers().iter().map(|asked| Provider { asked: Arc::clone(asked), is_own: is_own(asked) });
            let rasterizers = fonts.glyph_rasterizers().iter().map(|one| (Arc::clone(&one.key), one.priority == FontPriority::Highest));
            (providers.collect::<Vec<_>>(), rasterizers.collect::<Vec<_>>(), Arc::clone(fonts.line_breaker()))
        });
        let copies: Vec<String> = shelf.iter().flat_map(|shelf| shelf.faces.iter().flatten().cloned()).collect();
        let families = [FontRef::proportional(), FontRef::monospace(), FontRef::named(SEMIBOLD), FontRef::named(TAB_TITLE)].map(|font| font.family());
        let mut entries = Vec::new();
        for family in &families {
            let mut chain = egui_fonts::configured(ctx, family);
            // One that another face follows stays in: it is in the way of that face.
            while chain.last().is_some_and(|(name, _)| copies.contains(name)) {
                chain.pop();
            }
            let provided = providers.iter().flat_map(|provider| provider.asked.fonts_for_family(family));
            chain.extend(provided.map(|insert| (insert.name, insert.data)));
            entries.extend(chain.iter().map(|(name, data)| [format!("{family:?}/").as_bytes(), &named(name, data)].concat()));
        }
        entries.extend(stack.iter().flat_map(|stack| stack.later_faces(&families)));
        let ask = |(key, first): &(Arc<str>, bool)| format!("rasterizer {} the fonts/{key}", if *first { "before" } else { "after" }).into_bytes();
        entries.extend(rasterizers.iter().map(ask));
        FontSet {
            number: unique(),
            entries,
            line_breaker,
            loaded: copies.into_iter().filter(|name| egui_fonts::has_face(ctx, name)).collect(),
            shelf,
            settled: providers.iter().take_while(|provider| provider.is_own).count(),
            providers,
        }
    }

    /// Names the line breaker: by itself, by what the app says of it, or without either as another one than in any other run
    /// of the app.
    pub(crate) fn line_breaker(&self, named: Option<&str>) -> String {
        static NUMBERS: Numbers<dyn LineBreaker> = Numbers::new();
        match (self.line_breaker.name(), named) {
            (Some(own), named) => format!("breaker {own}/{}", named.unwrap_or_default()),
            (None, Some(named)) => format!("named {named}"),
            (None, None) => format!("number {}", NUMBERS.of(&self.line_breaker)),
        }
    }

    /// The faces at hand now that no entry names.
    pub(crate) fn faces(&self, ctx: &Context) -> FacesNow {
        static NUMBERS: Numbers<dyn FontProvider> = Numbers::new();
        // What a provider finds is named by its fingerprint. Without one it is another provider in every run.
        let mut lasting = true;
        let known = egui_fonts::with_view(ctx, |fonts| fonts.provider_fingerprints());
        let others = self.providers.iter().zip(known).filter(|(provider, _)| !provider.is_own);
        let numbers = others.map(|(provider, known)| {
            lasting &= known.is_some();
            known.unwrap_or_else(|| NUMBERS.of(&provider.asked))
        });
        let numbers: Vec<u64> = numbers.collect();
        let open = stable_id(numbers.iter().map(|number| number.to_le_bytes())).max(1);
        earlier::tell(ctx, open, &numbers);
        match &self.shelf {
            Some(shelf) => {
                let is_loaded = |copies: &&Vec<String>| copies.iter().any(|name| self.loaded.contains(name));
                let loaded = shelf.faces.iter().filter(is_loaded).count();
                let faces = FacesNow::new(shelf.id, u32::try_from(loaded).unwrap_or(u32::MAX), open);
                let faces = if lasting { faces.from_lasting_providers() } else { faces };
                shelf.coming.map_or(faces, |coming| faces.from_lasting_shelf(coming))
            }
            None if lasting => FacesNow::lasting(open),
            None => FacesNow::new(0, 0, open),
        }
    }

    /// How far the size of the laid out `job` rests on [`faces`](Self::faces), and the characters no face was found for.
    pub(crate) fn reliance(&self, ctx: &Context, job: &LayoutJob) -> (Reliance, Vec<char>) {
        let mut reliance = Reliance::Fixed;
        let mut without = Vec::new();
        let mut look = |cluster: &str, face: Option<ClusterFace<'_>>| {
            let Some(first) = cluster.chars().next().filter(|first| !first.is_control()) else { return };
            let of = match face {
                None => {
                    without.push(first);
                    Reliance::Open
                }
                // A face that is loaded comes before what a provider finds.
                Some(face) if face.found_by.is_some_and(|by| self.shelf.is_some() || by >= self.settled) => Reliance::Open,
                Some(face) if self.loaded.iter().any(|loaded| loaded == face.name) => Reliance::Loaded,
                Some(_) => Reliance::Fixed,
            };
            reliance = reliance.max(of);
        };
        // What a text that is cut short ends with.
        let end = job.wrap.overflow_character.filter(|_| job.wrap.max_rows != usize::MAX).map(String::from);
        egui_fonts::with_view(ctx, |fonts| {
            for section in &job.sections {
                let family: &FontFamily = &section.format.font_id.family;
                let text = job.text.get(section.byte_range.start.0..section.byte_range.end.0).unwrap_or_default();
                fonts.faces_of_text(family, text, &mut look);
                if let Some(end) = &end {
                    fonts.faces_of_text(family, end, &mut look);
                }
            }
        });
        without.sort_unstable();
        without.dedup();
        (reliance, without)
    }
}

impl Stack {
    /// The faces that are not in the families' definitions, with the order in which `families` ask them.
    fn later_faces(&self, families: &[FontFamily]) -> Vec<Vec<u8>> {
        let mut entries = vec![format!("{:?}/{:?}", self.cjk_rows, self.weights).into_bytes()];
        for family in families {
            let after = self.after_system.chain(&FontRef::from_family(family.clone()));
            entries.push(format!("{family:?}/{:?}/{after:?}", self.chain_of(family)).into_bytes());
        }
        entries.extend(self.packed.iter().map(|(name, face)| face.named(name)));
        entries.extend(self.after_system.faces().map(|(name, data)| named(name, data)));
        entries
    }
}
