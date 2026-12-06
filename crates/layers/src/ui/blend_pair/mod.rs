//! `BlendPair`: a quiet blend-mode select and an opacity percent field, stacked or inline.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_ui::contract::{Bind, Entry, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, Sizing, TooltipSpec};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::{Select, SelectLook};
use craft_ui::runtime::env::{Env, Label};
use egui::{Response, Ui};

use super::rows::{BlendRowsWords, LayerPropertyEdit, percent_input};

craft_ui::words! {
    /// The words of the blend pair.
    pub struct BlendPairWords {
        /// Why both controls of a pair that is off are disabled.
        off: "blendPair.off" = "Off";
        /// The blend select's name; `{owner}` is what the pair belongs to.
        blend_mode_of: template "blendPair.blendModeOf" = "Blend Mode of {owner}";
        /// The opacity field's name; `{owner}` is what the pair belongs to.
        opacity_of: template "blendPair.opacityOf" = "Opacity of {owner}";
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

/// A quiet blend-mode select and an opacity percent field, stacked or inline: the blend cell of a row. Its edits reuse
/// [`LayerPropertyEdit::Blend`] and [`LayerPropertyEdit::Opacity`].
///
/// - **Select**: [`SelectLook::Quiet`], taking the width the field leaves. It proposes nothing on hover: a pick, an
///   arrow key or a wheel notch is a `Set`.
/// - **Opacity**: the 0 to 100 % field [`BlendRows`](super::rows::BlendRows) uses, with its pop-up slider, as wide as
///   its content and without a visible caption; its name says what it belongs to.
/// - **Names**: with [`name`](Self::name), "Blend Mode of {owner}" and "Opacity of {owner}"; else "Blend Mode" and
///   "Opacity".
/// - **Off**: both controls disabled, the off word their reason.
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
        Self { modes, mode: mode.to_owned(), opacity, arrangement: BlendArrangement::default(), off: false, owner: None }
    }

    /// Sets how the two controls sit; stacked by default.
    pub fn arrangement(mut self, a: BlendArrangement) -> Self {
        self.arrangement = a;
        self
    }

    /// Shows the pair as off: both controls disabled with the off word.
    pub fn off(mut self) -> Self {
        self.off = true;
        self
    }

    /// Names the controls after `owner`, what the pair belongs to.
    pub fn name(mut self, owner: &str) -> Self {
        self.owner = Some(owner.to_owned());
        self
    }

    /// Draws the pair over the available width.
    pub fn show(self, ui: &mut Ui) -> BlendPairOutput {
        let Self { modes, mode, opacity, arrangement, off, owner } = self;
        let words = Env::of(ui).words::<BlendPairWords>();
        let plain = Env::of(ui).words::<BlendRowsWords>();
        let (blend_name, opacity_name): (Label, Label) = match owner.as_deref() {
            Some(owner) => (words.blend_mode_of.fill(&[("owner", owner)]).into(), words.opacity_of.fill(&[("owner", owner)]).into()),
            None => (plain.blend_mode.clone(), plain.opacity.clone()),
        };
        let reason = words.off.clone();
        let enabled = !off;

        let mut events = Vec::new();
        // The select takes the room the field leaves, in either arrangement.
        let mut controls = |ui: &mut Ui| {
            let picked = Select::new(blend_name.clone(), Bind::given(mode.clone()), modes)
                .look(SelectLook::Quiet)
                .sizing(Sizing::FillWidth)
                .enabled(enabled)
                .tooltip(TooltipSpec::new(blend_name.clone()).disabled_text(reason.clone()))
                .show(ui);
            events.extend(picked.events.into_iter().map(LayerPropertyEdit::Blend));
            // The field takes its content's width, with no number-cell floor, so the select keeps the rest of a
            // narrow cell.
            let edits = percent_input(ui, &opacity_name, opacity, enabled, &reason, Some(Sizing::Content));
            events.extend(edits.into_iter().map(LayerPropertyEdit::Opacity));
        };
        let response = match arrangement {
            BlendArrangement::Stacked => Stack::new().fill_width().show(ui, |ui, _| controls(ui)).output,
            BlendArrangement::Inline => Row::new().fill_width().show(ui, |ui, _| controls(ui)).output,
        };
        BlendPairOutput { response, events }
    }
}
