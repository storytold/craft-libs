//! `MeasureSeed`: a [`FontsMeasure`] for another thread, which lays text out as the window it was made from does.

use super::fonts_measure::FontsMeasure;
use crate::fonts::{FontSet, ShelfUse, StackCopy, on_demand};
use crate::runtime::egui::fonts::FontsCopy;
use crate::runtime::env::Env;
use crate::style::UiTokens;
use craft_i18n::Direction;
use egui::{Context, ViewportId};
use std::fmt;
use std::sync::Arc;

/// All that a window's texts are laid out with, to measure alike on another thread, from [`FontsMeasure::seed`]. It is
/// `Send`, a clone is cheap, and it has nothing of a pass.
///
/// [`measure`](Self::measure) gives a measure with the same [`identity`](craft_behavior::TextMeasure::identity) and
/// [`faces`](craft_behavior::TextMeasure::faces) as that of the window had when the seed was made, and they stay so. When
/// the window's change, make a new seed.
#[derive(Clone)]
pub struct MeasureSeed(Arc<Seed>);

struct Seed {
    window: Context,
    fonts: FontsCopy,
    stack: StackCopy,
    shelf: (u64, Option<Arc<ShelfUse>>),
    env: Option<Env>,
    tokens: Arc<UiTokens>,
    direction: Direction,
    line_breaker: Option<String>,
}

impl MeasureSeed {
    /// `None` in the rest of a pass in which `ctx` was given other fonts.
    pub(super) fn of(ctx: &Context, tokens: Arc<UiTokens>, direction: Direction, line_breaker: Option<String>) -> Option<Self> {
        FontSet::of(ctx)?;
        Some(MeasureSeed(Arc::new(Seed {
            window: ctx.clone(),
            fonts: FontsCopy::of(ctx),
            stack: StackCopy::of(ctx),
            shelf: on_demand::shelf_use(ctx),
            env: Env::root_for(ctx, ViewportId::ROOT),
            tokens,
            direction,
            line_breaker,
        })))
    }

    /// A measure of its own, with the fonts of the seed read anew: make one for a thread, and measure many texts with it.
    ///
    /// It loads no face. The characters that no face has are asked of the window, which loads faces for them as for a text
    /// it paints. They change the [`faces`](craft_behavior::TextMeasure::faces) of its measure, and then this seed is old.
    pub fn measure(&self) -> FontsMeasure {
        let Seed { window, fonts, stack, shelf, env, tokens, direction, line_breaker } = &*self.0;
        let ctx = fonts.context();
        stack.give(&ctx);
        on_demand::give_shelf_use(&ctx, shelf.clone());
        if let Some(env) = env {
            Env::set_root(&ctx, ViewportId::ROOT, env.clone());
        }
        FontsMeasure::apart(ctx, (window.clone(), fonts.input()), Arc::clone(tokens), *direction, line_breaker.clone())
    }

    /// Whether both are the same seed.
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for MeasureSeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeasureSeed").field("direction", &self.0.direction).finish_non_exhaustive()
    }
}
