//! The style trace: which colour role produced each colour of a component's style.
//!
//! A traced region ([`record_traced`](crate::runtime::inspect::record_traced)) runs each component's pure `style` a
//! second time under the trace token set ([`UiTokens::traced`]), where every colour role holds a sentinel colour of
//! its own, and reads the sentinels back from the style's named slots ([`ComponentStyle::visit_colors`]). Each slot
//! is checked against the real style, so a style that branches on colour values never names a role it did not use.

use super::look::{ComponentStyle, SlotState, StyleColor};
use craft_theme::{ColorToken, ColorTokens, Edge, Rgba, Tokens};
use egui::Color32;

/// The channel levels of the sentinels: none is 0 or 255, so black, white and transparent never read as a role, and
/// two sentinels stay apart down to an alpha of about 6.
const LEVELS: [u8; 5] = [27, 75, 123, 171, 219];

const _: () = assert!(ColorToken::ALL.len() <= LEVELS.len().pow(3), "one sentinel per colour role");

/// The sentinel channels of the role at `index` of `ColorToken::ALL`.
const fn sentinel_rgb(index: usize) -> [u8; 3] {
    [LEVELS[index / 25 % 5], LEVELS[index / 5 % 5], LEVELS[index % 5]]
}

/// The alpha of a role's sentinel: the real role's, so fades and translucent roles run as in the real style; opaque
/// for a transparent role, whose sentinel would otherwise read as nothing.
fn sentinel_alpha(real: Rgba) -> u8 {
    if real.a() == 0 { 255 } else { real.a() }
}

/// `tokens` with every colour role replaced by its sentinel; everything else is kept.
pub(super) fn traced_tokens(tokens: &Tokens) -> Tokens {
    let mut traced = tokens.clone();
    for (index, &token) in ColorToken::ALL.iter().enumerate() {
        let [r, g, b] = sentinel_rgb(index);
        traced.color.set(token, Rgba([r, g, b, sentinel_alpha(tokens.color.get(token))]));
    }
    // The bevel's colours are copies of the `edge.light` and `edge.dark` roles.
    if let Edge::Bevel { light, dark, .. } = &mut traced.shape.edge {
        (*light, *dark) = (traced.color.edge.light, traced.color.edge.dark);
    }
    traced
}

/// Where a colour of a style comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SlotSource {
    /// The role's colour as it is.
    Role(ColorToken),
    /// The role's colour at another alpha.
    Faded(ColorToken, u8),
    /// Worked out from roles: a blend, a contrast move, or a pick between roles by their values.
    Computed,
    /// Not from a role: a constant or a value the theme sets outside the roles.
    Fixed,
}

/// Decodes the colour `traced` that a slot holds under the trace tokens, given the colour `real` the same slot holds
/// under the real roles `colors`. A sentinel names its role only when the real colour is that role's at the same
/// alpha; otherwise the style chose by colour value and took another branch under the sentinels, and the slot is
/// `Computed`. A colour that is the same under both token sets does not come from the roles.
pub fn decode(traced: StyleColor, real: StyleColor, colors: &ColorTokens) -> SlotSource {
    let (traced, real) = (traced.egui(), real.egui());
    let alpha = traced.a();
    if alpha > 0 {
        for (index, &token) in ColorToken::ALL.iter().enumerate() {
            let [r, g, b] = sentinel_rgb(index);
            if Color32::from_rgba_unmultiplied(r, g, b, alpha) != traced {
                continue;
            }
            let value = colors.get(token);
            let [vr, vg, vb, va] = value.0;
            let expected = if va == 0 { Color32::TRANSPARENT } else { Color32::from_rgba_unmultiplied(vr, vg, vb, alpha) };
            if expected == real {
                return if alpha == sentinel_alpha(value) { SlotSource::Role(token) } else { SlotSource::Faded(token, alpha) };
            }
        }
    }
    if traced == real { SlotSource::Fixed } else { SlotSource::Computed }
}

/// One colour of a traced style.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TraceSlot {
    /// The field path, `surface.fill`.
    pub slot: String,
    /// The state the colour belongs to.
    pub state: SlotState,
    /// Where the colour comes from.
    pub source: SlotSource,
    /// The colour the component shows.
    pub color: StyleColor,
}

/// Where every colour of one component's style comes from: the real style's slots, in field order.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct StyleTrace {
    /// The component's type name, without its path.
    pub component: &'static str,
    /// The slots.
    pub slots: Vec<TraceSlot>,
}

impl StyleTrace {
    /// The trace of `real`, the style under the roles `colors`, from `traced`, the same style under the trace tokens.
    /// A real slot with no traced slot of the same path and state (a branch on colour values that changed which slots
    /// exist) is `Computed`.
    pub(crate) fn of<S: ComponentStyle>(component: &'static str, real: &S, traced: &S, colors: &ColorTokens) -> Self {
        let mut under_trace: Vec<(String, SlotState, StyleColor)> = Vec::new();
        traced.visit_colors(&mut |slot| under_trace.push((slot.slot.to_string(), slot.state, slot.color)));
        let mut slots = Vec::new();
        real.visit_colors(&mut |slot| {
            let (name, state) = (slot.slot.to_string(), slot.state);
            // The walks run in field order, so the partner is almost always at the same place.
            let at = slots.len();
            let partner = under_trace
                .get(at)
                .filter(|(n, s, _)| *n == name && *s == state)
                .or_else(|| under_trace.iter().find(|(n, s, _)| *n == name && *s == state));
            let source = partner.map_or(SlotSource::Computed, |&(_, _, color)| decode(color, slot.color, colors));
            slots.push(TraceSlot { slot: name, state, source, color: slot.color });
        });
        StyleTrace { component, slots }
    }

    /// The slot at the path `slot` in `state`.
    pub fn slot(&self, slot: &str, state: SlotState) -> Option<&TraceSlot> {
        self.slots.iter().find(|s| s.slot == slot && s.state == state)
    }

    /// Whether a slot takes the role `token`'s colour, as it is or faded, in any state: the component is a place where
    /// the role shows.
    pub fn names(&self, token: ColorToken) -> bool {
        self.slots.iter().any(|slot| matches!(slot.source, SlotSource::Role(role) | SlotSource::Faded(role, _) if role == token))
    }
}
