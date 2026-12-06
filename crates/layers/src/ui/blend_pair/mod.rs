//! `BlendPair`: a quiet blend-mode select and an opacity percent field, stacked or inline.

use craft_ui::contract::{Entry, NoValue, Outcome};
use egui::{Response, Ui};

use super::rows::LayerPropertyEdit;

craft_ui::words! {
    /// The words of the blend pair.
    pub struct BlendPairWords {
        /// The visible name of a pair that is off.
        off: "blendPair.off" = "Off";
        /// The blend select's name; `{owner}` is what the pair belongs to.
        blend_mode_of: "blendPair.blendModeOf" = "Blend Mode of {owner}";
        /// The opacity field's name; `{owner}` is what the pair belongs to.
        opacity_of: "blendPair.opacityOf" = "Opacity of {owner}";
    }
}

/// How the two controls of a [`BlendPair`] sit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BlendArrangement {
    /// The select above the opacity field.
    #[default]
    Stacked,
    /// The select and the opacity field on one line.
    Inline,
}

/// A quiet blend-mode select and an opacity percent field, stacked or inline. Its edits reuse
/// [`LayerPropertyEdit::Blend`] and [`LayerPropertyEdit::Opacity`].
#[must_use = "show the pair with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct BlendPair<'a> {
    modes: &'a [Entry<String>],
    mode: String,
    opacity: f64,
    arrangement: BlendArrangement,
    off: bool,
    owner: Option<String>,
}

/// What [`BlendPair::show`] returns.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the edits"]
pub struct BlendPairOutput {
    /// The pair.
    pub response: Response,
    /// The edits of this pass, in order.
    pub events: Vec<LayerPropertyEdit>,
}

impl Outcome for BlendPairOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl<'a> BlendPair<'a> {
    /// A pair offering `modes`, showing `mode` and `opacity` (0 to 100).
    pub fn new(modes: &'a [Entry<String>], mode: &str, opacity: f64) -> Self {
        let _ = (modes, mode, opacity);
        todo!("ly.F21")
    }

    /// Sets how the two controls sit; stacked by default.
    pub fn arrangement(self, a: BlendArrangement) -> Self {
        let _ = a;
        todo!("ly.F21")
    }

    /// Shows the pair as off: both controls disabled with the off word.
    pub fn off(self) -> Self {
        todo!("ly.F21")
    }

    /// Names the controls after `owner`, what the pair belongs to.
    pub fn name(self, owner: &str) -> Self {
        let _ = owner;
        todo!("ly.F21")
    }

    /// Draws the pair over the available width.
    pub fn show(self, ui: &mut Ui) -> BlendPairOutput {
        let Self { modes, mode, opacity, arrangement, off, owner } = self;
        let _ = (ui, modes, mode, opacity, arrangement, off, owner);
        todo!("ly.F21")
    }
}
