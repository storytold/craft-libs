//! `FontsMeasure`: measures the texts of a row plan with a context's fonts, by the layout that paints them.

use super::measure_seed::MeasureSeed;
use super::plan_text::{PlanText, SpanPaint};
use super::text::{TextEnv, TextLayout};
use crate::fonts::{self, FontSet, StackFacts, on_demand};
use crate::runtime::egui::fonts as egui_fonts;
use crate::runtime::env::Env;
use crate::style::UiTokens;
use craft_behavior::{AwaitedFaces, FacesNow, MeasureId, MeasureParts, Reliance, TextExtent, TextMeasure, TextSpec};
use craft_i18n::Direction;
use egui::text::LayoutJob;
use egui::{Color32, Context, Ui};
use std::cell::RefCell;
use std::sync::Arc;

/// The egui fork whose text layout measures and paints: the commit the workspace is built with.
const EGUI_REV: &str = "8906b7e406af0cf62f00be22641ec3f4cf47906e";

/// The version of the way from a [`TextSpec`] to a laid-out text ([`PlanText`], the layout of its run and the line heights
/// it sets). Raise it with a change after which any text can have another size, so no size measured before is used.
const LAYOUT: u32 = 2;

/// A [`TextMeasure`] with the fonts of a context. It lays a text out just as [`Draw::plan_text`](super::Draw::plan_text)
/// does in the same room, so a text of a [`RowPlan`](craft_behavior::RowPlan) is painted at the size it was measured at.
///
/// Make one in a pass. A worker that measures rows ahead has one with a context of its own, on its own thread, from the
/// [`seed`](Self::seed) of the window's; [`WorkerMeasure`](super::WorkerMeasure) does all of that for a list. Two contexts
/// measure alike where the [`identity`](TextMeasure::identity) of their measures is the same: also those that an app sets
/// up by itself, with the same [`UiFonts`](crate::fonts::UiFonts) installed, the same root values and host given to
/// [`set_input`](crate::runtime::frame::set_input), and the same scale.
///
/// The size of a text depends on the text, the context's setup and the faces at hand, and not on what was laid out before.
/// The identity names the setup: it is the same in every context set up alike, from the first pass and in every run of the
/// app. It is `None` in the rest of a pass in which the context was given other fonts, which come with the next pass.
/// [`faces`](TextMeasure::faces) names the faces that come while the app runs:
///
/// - A face loaded on demand. Measuring a text loads the faces for the characters that have none, as painting it does: each
///   at the end of a pass, and the context asks for the next one while more are needed. The contexts that share the faces
///   ([`UiFonts::on_demand_from`](crate::fonts::UiFonts::on_demand_from)) come to the same sizes.
/// - What a font provider finds, such as the one for the system's fonts. A provider that has no
///   [`fingerprint`](egui::FontProvider::fingerprint) counts as another one in each run of the app.
///
/// Only a text that such a face can still change says so, with its [`reliance`](TextExtent::reliance).
#[derive(Debug)]
pub struct FontsMeasure {
    ctx: Context,
    tokens: Arc<UiTokens>,
    direction: Direction,
    line_breaker: Option<String>,
    identity: RefCell<Option<(Measured, Option<MeasureId>)>>,
    apart: Option<Apart>,
}

/// What a measure with a context of its own has besides.
#[derive(Debug)]
struct Apart {
    /// The context whose fonts it has, which loads the faces.
    window: Context,
    /// The scale and the greatest side of the atlas.
    input: (f32, usize),
    /// The texts laid out in this pass of its context.
    texts: u32,
}

/// The texts a measure with a context of its own lays out before egui drops them.
const TEXTS_A_PASS: u32 = 64;

/// What can change under a measure and changes its identity.
#[derive(Clone, Debug, PartialEq)]
struct Measured {
    fonts: u64,
    facts: StackFacts,
    pixels_per_point: f32,
    /// Whether outlines are fitted to the pixels, and whether a letter can start between two.
    options: (bool, bool),
    language: String,
}

impl FontsMeasure {
    /// A measure for text shown in `ui`.
    pub fn of(ui: &Ui) -> Self {
        let env = Env::of(ui);
        FontsMeasure::new(ui.ctx(), Arc::clone(&env.tokens), env.text_direction)
    }

    /// A measure with the fonts of `ctx`, in the type sizes of `tokens` and the interface direction `direction`.
    pub fn new(ctx: &Context, tokens: Arc<UiTokens>, direction: Direction) -> Self {
        FontsMeasure { ctx: ctx.clone(), tokens, direction, line_breaker: None, identity: RefCell::default(), apart: None }
    }

    /// A measure with `ctx` for itself, which has the fonts of `window`.
    pub(super) fn apart(
        ctx: Context,
        (window, input): (Context, (f32, usize)),
        tokens: Arc<UiTokens>,
        direction: Direction,
        line_breaker: Option<String>,
    ) -> Self {
        let apart = Some(Apart { window, input, texts: 0 });
        FontsMeasure { ctx, tokens, direction, line_breaker, identity: RefCell::default(), apart }
    }

    /// What a measure on another thread is made from. `None` in the rest of a pass in which the context was given other
    /// fonts.
    pub fn seed(&self) -> Option<MeasureSeed> {
        MeasureSeed::of(&self.ctx, Arc::clone(&self.tokens), self.direction, self.line_breaker.clone())
    }

    /// Names the line breaker the app gave the context (`Context::set_line_breaker`), with its version and that of its
    /// dictionaries. One that tells its own [`name`](egui::epaint::text::LineBreaker::name) needs none. Without either, the
    /// identity is another one in each run of the app.
    pub fn line_breaker(mut self, name: impl Into<String>) -> Self {
        self.line_breaker = Some(name.into());
        self.identity = RefCell::default();
        self
    }

    /// The faces on their way for those of `chars` that have none ([`Reliance::Open`]), which takes a pass or some: what the
    /// row with these characters waits for ([`ItemSource::awaited_faces`](craft_behavior::ItemSource::awaited_faces)). The
    /// faces are loaded, also where no text with the characters was measured. Each character is looked up, so give it once.
    pub fn awaited_faces(&self, chars: impl IntoIterator<Item = char>) -> AwaitedFaces {
        on_demand::awaited(self.apart.as_ref().map_or(&self.ctx, |apart| &apart.window), &self.ctx, chars).into_iter().collect()
    }

    /// The laid-out text, and its whole text where the layout has only what a cut leaves of it.
    fn layout(&mut self, text: &TextSpec, width: f32) -> (TextLayout, Option<LayoutJob>) {
        let is_apart = self.apart.is_some();
        if let Some(apart) = &mut self.apart {
            if apart.texts == TEXTS_A_PASS {
                egui_fonts::next_pass(&self.ctx, apart.input.0, apart.input.1);
                apart.texts = 0;
            }
            apart.texts += 1;
        }
        // No colour changes a size.
        let env = TextEnv { tokens: &self.tokens, direction: self.direction, ink: Color32::PLACEHOLDER, fonts: fonts::stack_facts(&self.ctx) };
        let run = PlanText::new(text, |_| SpanPaint::default()).run;
        let layout = if is_apart { run.layout_once(&self.ctx, &env, width) } else { run.layout(&self.ctx, &env, width) };
        (layout, run.whole_job(&self.ctx, &env))
    }

    fn identity_of(&self, measured: &Measured, fonts: &FontSet) -> Option<MeasureId> {
        let last = format!("{:?}/{:?}", measured.facts, measured.options);
        // Also where there is no face at all, so the list is never empty.
        let entries: Vec<&[u8]> = fonts.entries.iter().map(Vec::as_slice).chain([last.as_bytes()]).collect();
        let engine = format!("craft-ui {}/{LAYOUT}, egui {EGUI_REV}, colour {}", env!("CARGO_PKG_VERSION"), cfg!(feature = "color_fonts"));
        let language = if measured.language.is_empty() { "none" } else { &measured.language };
        let parts = MeasureParts {
            engine: &engine,
            fonts: &entries,
            types: &self.tokens.typography,
            pixels_per_point: measured.pixels_per_point,
            line_breaker: &fonts.line_breaker(self.line_breaker.as_deref()),
            language,
            direction: self.direction,
        };
        MeasureId::from_parts(&parts)
    }
}

impl TextMeasure for FontsMeasure {
    fn measure(&mut self, text: &TextSpec, width: f32) -> TextExtent {
        let (layout, whole) = self.layout(text, width);
        let size = layout.size();
        let mut ends: Vec<f32> = layout.galley.rows.iter().skip(1).map(|row| row.pos.y).collect();
        // The last line ends with the text: rows are placed and rounded apart, so its own height can say another place.
        ends.push(size.y);
        let reliance = FontSet::of(&self.ctx).map_or(Reliance::Open, |fonts| {
            // The window reads the faces, for its texts and for those measured apart.
            let window = self.apart.as_ref().map_or(&self.ctx, |apart| &apart.window);
            // A text is cut where the whole of it is too wide, so what is left out decides the size too.
            let jobs = [Some(&*layout.galley.job), whole.as_ref()];
            jobs.into_iter().flatten().fold(Reliance::Fixed, |reliance, job| {
                let (of, without) = fonts.reliance(&self.ctx, job);
                // A look from before lacks faces that are there now.
                if fonts::stack_facts(&self.ctx).earlier.is_none() {
                    on_demand::ask(window, &without);
                }
                reliance.max(of)
            })
        });
        TextExtent::new(size.x, ends).relying(reliance)
    }

    fn identity(&self) -> Option<MeasureId> {
        let fonts = FontSet::of(&self.ctx)?;
        let measured = Measured {
            fonts: fonts.number,
            // The faces at hand are told apart from the identity.
            facts: StackFacts { earlier: None, ..fonts::stack_facts(&self.ctx) },
            pixels_per_point: self.ctx.pixels_per_point(),
            options: egui_fonts::glyph_placing(&self.ctx),
            language: Env::host_of(&self.ctx).map_or_else(|| "en".to_owned(), |host| host.language_code().to_owned()),
        };
        if let Some((of, id)) = &*self.identity.borrow()
            && *of == measured
        {
            return *id;
        }
        let id = self.identity_of(&measured, &fonts);
        self.identity.replace(Some((measured, id)));
        id
    }

    fn faces(&self) -> FacesNow {
        if let Some(look) = fonts::stack_facts(&self.ctx).earlier {
            return look.faces();
        }
        FontSet::of(&self.ctx).map_or_else(FacesNow::default, |fonts| fonts.faces(&self.ctx))
    }
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod trials {
    use super::EGUI_REV;
    use crate::testing::trial;

    /// A saved row height is used again only with the text layout that measured it.
    #[trial]
    fn the_layout_is_named_by_the_egui_the_workspace_is_built_with() {
        let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml")).unwrap_or_default();
        let manifest: toml::Table = manifest.parse().unwrap_or_default();
        let rev = |table: &toml::Table| Some(table.get("patch")?.get("crates-io")?.get("epaint")?.get("rev")?.as_str()?.to_owned());
        assert_eq!(rev(&manifest).as_deref(), Some(EGUI_REV));
    }
}
