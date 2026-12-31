//! `FontsMeasure`: measures the texts of a row plan with a context's fonts, by the layout that paints them.

use super::plan_text::SpanPaint;
use super::text::{TextEnv, TextLayout, TextRun};
use crate::fonts::{self, StackFacts};
use crate::runtime::egui::fonts as egui_fonts;
use crate::runtime::env::Env;
use crate::style::UiTokens;
use craft_behavior::{MeasureId, MeasureParts, TextExtent, TextMeasure, TextSpec};
use craft_i18n::Direction;
use egui::{Color32, Context, Ui};
use std::cell::RefCell;
use std::sync::Arc;

/// The egui fork whose text layout measures and paints: the commit the workspace is built with.
const EGUI_REV: &str = "1934b1694837761c72bc078cf4ea737ff24d76aa";

/// The version of the way from a [`TextSpec`] to a laid-out text ([`TextRun::of_plan`], the layout of a [`TextRun`] and the
/// line heights it sets). Raise it with a change after which any text can have another size, so no size measured before
/// is used.
const LAYOUT: u32 = 1;

/// The line breaker of a context that was given none.
const DEFAULT_BREAKER: &str = "egui simple";

/// A [`TextMeasure`] with the fonts of a context. It lays a text out just as `Draw::text` does in a rect as wide, so a text
/// of a [`RowPlan`](craft_behavior::RowPlan) is painted at the size it was measured at.
///
/// Make one in a pass. A worker that measures rows ahead has a context of its own, on its own thread, set up as the
/// window's is: the same [`UiFonts`](crate::fonts::UiFonts) installed, the same root values and host given to
/// [`set_input`](crate::runtime::frame::set_input), and the same scale. Two contexts measure alike where the
/// [`identity`](TextMeasure::identity) of their measures is the same.
///
/// The identity changes when a face is loaded ([`loaded_faces`](crate::fonts::loaded_faces)), which can happen while a text
/// is measured. It does not tell of a character that no face had when it was laid out first.
#[derive(Debug)]
pub struct FontsMeasure {
    ctx: Context,
    tokens: Arc<UiTokens>,
    direction: Direction,
    line_breaker: String,
    identity: RefCell<Option<(Measured, MeasureId)>>,
}

/// What can change under a measure and changes its identity.
#[derive(Clone, Debug, PartialEq)]
struct Measured {
    faces: u64,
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
        FontsMeasure { ctx: ctx.clone(), tokens, direction, line_breaker: DEFAULT_BREAKER.to_owned(), identity: RefCell::default() }
    }

    /// Names the line breaker the app gave the context (`Context::set_line_breaker`), with its version and that of its
    /// dictionaries. A context does not tell which one it has, so an app that sets one must say so here.
    pub fn line_breaker(mut self, name: impl Into<String>) -> Self {
        self.line_breaker = name.into();
        self.identity = RefCell::default();
        self
    }

    fn layout(&self, text: &TextSpec, width: f32) -> TextLayout {
        // No colour changes a size.
        let env = TextEnv { tokens: &self.tokens, direction: self.direction, ink: Color32::PLACEHOLDER, fonts: fonts::stack_facts(&self.ctx) };
        TextRun::of_plan(text, |_| SpanPaint::default()).layout(&self.ctx, &env, width)
    }

    fn measured(&self) -> Measured {
        Measured {
            faces: fonts::loaded_faces(&self.ctx).revision,
            facts: fonts::stack_facts(&self.ctx),
            pixels_per_point: self.ctx.pixels_per_point(),
            options: egui_fonts::glyph_placing(&self.ctx),
            language: Env::host_of(&self.ctx).map_or_else(|| "en".to_owned(), |host| host.language_code().to_owned()),
        }
    }

    fn identity_of(&self, measured: &Measured) -> MeasureId {
        let faces = fonts::loaded_faces(&self.ctx).faces;
        let mut entries: Vec<Vec<u8>> = faces
            .iter()
            .map(|face| {
                let named = format!("{:?}/{}/{}/{:?}/", face.family, face.name, face.index, face.tweak);
                [named.as_bytes(), &face.digest].concat()
            })
            .collect();
        // Also where there is no face at all, so the list is never empty.
        entries.push(format!("{:?}/{:?}", measured.facts, measured.options).into_bytes());
        let entries: Vec<&[u8]> = entries.iter().map(Vec::as_slice).collect();
        let engine = format!("craft-ui {}/{LAYOUT}, egui {EGUI_REV}, colour {}", env!("CARGO_PKG_VERSION"), cfg!(feature = "color_fonts"));
        let named = |name: &str| if name.is_empty() { "none".to_owned() } else { name.to_owned() };
        let (line_breaker, language) = (named(&self.line_breaker), named(&measured.language));
        let parts = MeasureParts {
            engine: &engine,
            fonts: &entries,
            types: &self.tokens.typography,
            pixels_per_point: measured.pixels_per_point,
            line_breaker: &line_breaker,
            language: &language,
            direction: self.direction,
        };
        // Every part is there: egui has no window with a scale that is not above zero.
        MeasureId::from_parts(&parts).unwrap_or(MeasureId(0))
    }
}

impl TextMeasure for FontsMeasure {
    fn measure(&mut self, text: &TextSpec, width: f32) -> TextExtent {
        let layout = self.layout(text, width);
        let size = layout.size();
        let mut ends: Vec<f32> = layout.galley.rows.iter().skip(1).map(|row| row.pos.y).collect();
        // The last line ends with the text: rows are placed and rounded apart, so its own height can say another place.
        ends.push(size.y);
        TextExtent::new(size.x, ends)
    }

    fn identity(&self) -> MeasureId {
        let measured = self.measured();
        if let Some((of, id)) = &*self.identity.borrow()
            && *of == measured
        {
            return *id;
        }
        let id = self.identity_of(&measured);
        self.identity.replace(Some((measured, id)));
        id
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
