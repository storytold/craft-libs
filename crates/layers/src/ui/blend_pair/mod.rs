//! `BlendPair`: a quiet blend-mode select and an opacity percent field, stacked or inline.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{Metrics, Proposal, Sense};
use craft_ui::contract::{
    Bind, Common, Component, Cx, Entry, MeasureCx, NoValue, Outcome, PaintUi, Props as _, Role, Sizing, TooltipSpec, WordSetCx as _,
};
use craft_ui::pickers::{Select, SelectLook};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, StyleCx};
use craft_ui::text::{FieldLook, NumberField};
use egui::{Rect, Response, Vec2};

use super::rows::{BlendRowsWords, LayerPropertyEdit, PERCENT, percent_events, percent_number};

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
    /// The select and the opacity field on one line, both as text on the row and each as wide as its text, the field
    /// without its pop-up slider and scrubbed by a drag, so the pair fits beside a row's name (an effect row's).
    Inline,
    /// The select over the opacity field, each as text on the row as [`Inline`](Self::Inline) shows them and as wide as
    /// its text, at the cell's end edge: a narrow blend column (TextureCraft's "Norm ⌄" over "100%") that leaves the
    /// row's name the rest.
    StackedText,
}

/// The style of the pair: no look of its own, the select and the field are children; the gap between them is a body
/// row's.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BlendPairStyle {
    /// Padding, the least size and the gap between the select and the field.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// A quiet blend-mode select and an opacity percent field, stacked or inline: the blend cell of a row, and a leaf a
/// row hosts ([`LayersPanel::trailing`](super::panel::LayersPanel::trailing)). Its edits reuse
/// [`LayerPropertyEdit::Blend`] and [`LayerPropertyEdit::Opacity`].
///
/// - **Select**: stacked, [`SelectLook::Quiet`] filling the cell; inline, [`SelectLook::Mark`] with no mark, the
///   shown mode (its entry's closed label) and the chevron as text, as wide as they are. It proposes nothing on hover:
///   a pick, an arrow key or a wheel notch is a `Set`.
/// - **Opacity**: the 0 to 100 % field [`BlendRows`](super::rows::BlendRows) uses, without a visible caption; its name
///   says what it belongs to. Stacked, it has its pop-up slider; inline, it is the percent as text on the row
///   ([`FieldLook::Inline`]) that a drag on it scrubs, as wide as its widest percent.
/// - **Modes**: the pair owns its entries, built each pass in the language shown (`tr(mode.label())`).
/// - **Names**: with [`name`](Self::name), "Blend Mode of {owner}" and "Opacity of {owner}"; else "Blend Mode" and
///   "Opacity".
/// - **Off**: both controls disabled, the off word their reason, shown in their tooltips and read in their
///   descriptions. A pair disabled by its scope is not off: its controls give no reason, so they take no focus.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component]
pub struct BlendPair {
    #[common]
    common: Common,
    modes: Vec<Entry<String>>,
    mode: String,
    opacity: f64,
    /// Sets how the two controls sit; stacked by default.
    #[prop(must_use)]
    arrangement: BlendArrangement,
    off: bool,
    /// Names the controls after `owner`, what the pair belongs to.
    #[prop(must_use, into, name = "name")]
    owner: Option<String>,
    /// The sizes the select and the field measured, which `paint` places them by.
    sizes: [Vec2; 2],
    /// The least widths of the select and the field, which an inline pair narrows them toward in a rect narrower
    /// than its sizes.
    least: [f32; 2],
    /// The edits the two controls reported in this pass.
    events: Vec<LayerPropertyEdit>,
}

/// What a [`BlendPair`] returns.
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

impl BlendPair {
    /// A pair offering `modes`, showing `mode` and `opacity` (0 to 100).
    pub fn new(modes: Vec<Entry<String>>, mode: &str, opacity: f64) -> Self {
        BlendPair {
            common: Common::new(),
            modes,
            mode: mode.to_owned(),
            opacity,
            arrangement: BlendArrangement::default(),
            off: false,
            owner: None,
            sizes: [Vec2::ZERO; 2],
            least: [0.0; 2],
            events: Vec::new(),
        }
        .sizing(Sizing::FillWidth)
    }

    /// Shows the pair as off: both controls disabled with the off word.
    #[must_use]
    pub fn off(mut self) -> Self {
        self.off = true;
        self
    }

    /// The names of the select and the field, and the reason both give while off.
    fn names(&self, words: &BlendPairWords, plain: &BlendRowsWords) -> (Label, Label, Label) {
        let (blend, opacity): (Label, Label) = match self.owner.as_deref() {
            Some(owner) => (words.blend_mode_of.fill(&[("owner", owner)]).into(), words.opacity_of.fill(&[("owner", owner)]).into()),
            None => (plain.blend_mode.clone(), plain.opacity.clone()),
        };
        (blend, opacity, words.off.clone())
    }

    /// The blend select: stacked, a quiet box filling the cell; inline, the shown mode and its chevron as text on the
    /// row, as wide as they are, so the name beside the pair keeps the room. While off, `reason` is its disabled tooltip
    /// and its description.
    fn select<'s>(&'s self, name: &Label, reason: &Label) -> Select<'s, String> {
        let tip = TooltipSpec::new(name.clone());
        let (look, sizing) = match self.arrangement {
            BlendArrangement::Stacked => (SelectLook::Quiet, Sizing::FillWidth),
            BlendArrangement::Inline | BlendArrangement::StackedText => (SelectLook::Mark, Sizing::Content),
        };
        let select = Select::new(name.clone(), Bind::given(self.mode.clone()), &self.modes).look(look).sizing(sizing).enabled(!self.off);
        if self.off { select.tooltip(tip.disabled_text(reason.clone())).description(reason.as_str()) } else { select.tooltip(tip) }
    }

    /// The opacity field: stacked with its pop-up slider, inline the percent as text on the row (the inline field
    /// look) that a drag on it scrubs, as wide as its widest percent rather than a number cell, so the name beside the
    /// pair keeps the row's middle. While off, `reason` is its disabled tooltip and its description.
    fn field(&self, name: &Label, reason: &Label) -> NumberField<'static> {
        let field = percent_number(name, self.opacity, !self.off, self.off.then_some(reason));
        let field = match self.arrangement {
            BlendArrangement::Stacked => field.popup_slider(PERCENT),
            BlendArrangement::Inline | BlendArrangement::StackedText => field.look(FieldLook::Inline).sizing(Sizing::Content),
        };
        if self.off { field.description(reason.as_str()) } else { field }
    }
}

impl Component for BlendPair {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = BlendPairStyle;
    type Output = BlendPairOutput;

    fn style(cx: &StyleCx<'_>, _: BlendPairStyleKey) -> BlendPairStyle {
        BlendPairStyle { metrics: Metrics::new().gap(cx.tokens.space.gap.row) }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    /// Stacked, the select over the field, filling the width offered; inline, the select's own width and the field's
    /// after it, so the name beside it keeps the rest. At its least, each control is at its own least: a row with
    /// little room keeps the pair narrowed rather than dropping it.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let (blend, opacity, reason) = self.names(&cx.words::<BlendPairWords>(), &cx.words::<BlendRowsWords>());
        let gap = cx.gap();
        let least_select = cx.built_child("mode", self.select(&blend, &reason), Proposal::Min);
        let least_field = cx.built_child("opacity", self.field(&opacity, &reason), Proposal::Min);
        self.least = [least_select.x, least_field.x];
        if cx.proposal == Proposal::Min {
            return match self.arrangement {
                BlendArrangement::Stacked | BlendArrangement::StackedText => {
                    Vec2::new(least_select.x.max(least_field.x), least_select.y + gap + least_field.y)
                }
                BlendArrangement::Inline => Vec2::new(least_select.x + gap + least_field.x, least_select.y.max(least_field.y)),
            };
        }
        let field = cx.built_child("opacity", self.field(&opacity, &reason), Proposal::Ideal);
        let select = {
            // Inline, the select takes its own width, not what the field leaves of the room.
            let room = match (self.arrangement, cx.room.filter(|room| room.is_finite())) {
                (BlendArrangement::Stacked, Some(room)) => Proposal::Width(room),
                _ => Proposal::Ideal,
            };
            cx.built_child("mode", self.select(&blend, &reason), room)
        };
        self.sizes = [select, field];
        let natural = match self.arrangement {
            BlendArrangement::Stacked | BlendArrangement::StackedText => Vec2::new(select.x.max(field.x), select.y + gap + field.y),
            BlendArrangement::Inline => Vec2::new(select.x + gap + field.x, select.y.max(field.y)),
        };
        match self.arrangement {
            BlendArrangement::Stacked => Vec2::new(cx.room.filter(|room| room.is_finite()).unwrap_or(natural.x).max(field.x), natural.y),
            // A cell beside a row's name asks for its own width: offered the row's room, it would leave the name only
            // its least.
            BlendArrangement::Inline | BlendArrangement::StackedText => natural,
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (blend, opacity, reason) = self.names(&cx.words::<BlendPairWords>(), &cx.words::<BlendRowsWords>());
        let rect = cx.content_rect;
        let rtl = cx.flow.is_rtl();
        let gap = cx.style.metrics.gap;
        let [select, field] = self.sizes;
        let field_width = field.x.min(rect.width());
        let (mode_at, field_at) = match self.arrangement {
            BlendArrangement::Stacked => {
                let top = Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.min.y + select.y));
                let x = if rtl { rect.max.x - field_width } else { rect.min.x };
                (top, Rect::from_min_size(egui::pos2(x, top.max.y + gap), Vec2::new(field_width, field.y)))
            }
            BlendArrangement::Inline => {
                // In a rect narrower than the two sizes, the select narrows to its least first, then the field to its.
                // In a wider one the two keep their sizes at the end edge.
                let [least_select, least_field] = self.least;
                let field_width = field_width.min((rect.width() - gap - least_select).max(least_field)).min(rect.width());
                let rest = (rect.width() - field_width - gap).max(0.0).min(select.x);
                let (mode_x, field_x) = if rtl {
                    ((rect.min.x + field_width + gap).min(rect.max.x - rest), rect.min.x)
                } else {
                    ((rect.max.x - field_width - gap - rest).max(rect.min.x), rect.max.x - field_width)
                };
                let centred =
                    |x: f32, width: f32, height: f32| Rect::from_min_size(egui::pos2(x, rect.center().y - height / 2.0), Vec2::new(width, height));
                (centred(mode_x, rest, select.y), centred(field_x, field_width, field.y))
            }
            BlendArrangement::StackedText => {
                // The two lines as one block in the middle of the cell, each at the end edge as wide as it is
                let mode_width = select.x.min(rect.width());
                // The host can give the pair less than its ideal height. Lose the gap first, then share the
                // remaining height so neither control takes input from the neighbouring row.
                let gap = gap.min((rect.height() - select.y - field.y).max(0.0));
                let line = (rect.height() - gap) * 0.5;
                let mode_height = select.y.min(line);
                let field_height = field.y.min(line);
                let top = rect.center().y - (mode_height + gap + field_height) / 2.0;
                let at_end = |width: f32| if rtl { rect.min.x } else { rect.max.x - width };
                (
                    Rect::from_min_size(egui::pos2(at_end(mode_width), top), Vec2::new(mode_width, mode_height)),
                    Rect::from_min_size(egui::pos2(at_end(field_width), top + mode_height + gap), Vec2::new(field_width, field_height)),
                )
            }
        };
        let picked = ui.child("mode", mode_at, self.select(&blend, &reason));
        self.events.extend(picked.events.into_iter().map(LayerPropertyEdit::Blend));
        let typed = ui.child("opacity", field_at, self.field(&opacity, &reason));
        self.events.extend(percent_events(typed.edit.events, self.opacity).into_iter().map(LayerPropertyEdit::Opacity));
    }

    fn finish(self, cx: Cx<'_, Self>) -> BlendPairOutput {
        BlendPairOutput { response: cx.response.clone(), events: self.events }
    }
}
