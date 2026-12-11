//! The style trace: which colour role produced each colour of a component's style.
//!
//! A traced region ([`record_traced`](crate::runtime::inspect::record_traced)) runs each component's pure `style` a
//! second time under the trace token set ([`UiTokens::traced`]), where every colour role holds a sentinel colour of
//! its own, and reads the sentinels back from the style's named slots ([`ComponentStyle::visit_colors`]). Each slot
//! is checked against the real style, so a style that branches on colour values never names a role it did not use.

use super::look::{ColorWalk, ComponentStyle, SlotPath, SlotState, StyleColor, StyleColors, SurfaceKind};
use super::state::StateSet;
use super::surface::{BandFill, band_color, surface_style};
use super::tokens::UiTokens;
use craft_theme::{ColorToken, ColorTokens, Edge, Flags, Rgba, State, Tokens};
use egui::Color32;
use std::sync::Arc;

/// The channel levels of the sentinels: none is 0 or 255, so black, white and transparent never read as a role, and
/// two sentinels stay apart down to an alpha of about 7.
const LEVELS: [u8; 6] = [23, 65, 107, 149, 191, 233];

const _: () = assert!(ColorToken::ALL.len() <= LEVELS.len().pow(3), "one sentinel per colour role");

/// The sentinel channels of the role at `index` of `ColorToken::ALL`.
const fn sentinel_rgb(index: usize) -> [u8; 3] {
    let n = LEVELS.len();
    [LEVELS[index / (n * n) % n], LEVELS[index / n % n], LEVELS[index % n]]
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

/// One colour of a traced style: where it comes from, not its value, so a value edit leaves the slot as it was.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TraceSlot {
    /// The field path, `surface.fill`.
    pub slot: String,
    /// The state the colour belongs to.
    pub state: SlotState,
    /// Where the colour comes from.
    pub source: SlotSource,
}

/// Where every colour of one component's style comes from: the real style's slots, in field order. It holds no
/// colour value; the colours the slots show are [`Traced::colors`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct StyleTrace {
    /// The component's type name, without its path.
    pub component: &'static str,
    /// The slots.
    pub slots: Vec<TraceSlot>,
}

/// A component's style trace and the colours its slots show, one per slot in the trace's order.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Traced {
    /// Where each colour comes from.
    pub trace: Arc<StyleTrace>,
    /// The colour each slot of `trace` shows.
    pub colors: Arc<[StyleColor]>,
}

/// What a container paints from its props rather than its style: its surface and the band behind its header. A
/// component that is no container paints neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct PropSurfaces {
    /// The surface kind the container paints (`ContainerProps::surface`).
    pub(crate) surface: Option<SurfaceKind>,
    /// What the band behind its header paints (`HeaderRegion::fill`).
    pub(crate) band: Option<BandFill>,
}

impl PropSurfaces {
    /// Gives `walk` the colours the container paints in `walk`'s tokens: the surface at `container.surface`, the band
    /// at `container.band`.
    fn visit_colors(&self, walk: &mut ColorWalk<'_>) {
        let container = SlotPath::ROOT.field("container");
        if let Some(kind) = self.surface {
            surface_style(walk.tokens(), kind).visit_colors_at(&container.field("surface"), SlotState::Any, walk);
        }
        if let Some(fill) = self.band {
            band_color(walk.tokens(), fill).visit_colors_at(&container.field("band"), SlotState::Any, walk);
        }
    }
}

impl StyleTrace {
    /// The trace of `real`, the style under the token set `tokens`, from `traced`, the same style under the trace
    /// tokens `traced_tokens`, with the colours `painted` adds. A real slot with no traced slot of the same path and
    /// state (a branch on colour values that changed which slots exist) is `Computed`.
    pub(crate) fn of<S: ComponentStyle>(
        component: &'static str,
        (real, tokens): (&S, &UiTokens),
        (traced, traced_tokens): (&S, &UiTokens),
        painted: PropSurfaces,
    ) -> Traced {
        let mut under_trace: Vec<(String, SlotState, StyleColor)> = Vec::new();
        let mut keep = |slot: super::look::ColorSlot<'_>| under_trace.push((slot.slot.to_string(), slot.state, slot.color));
        let mut walk = ColorWalk::new(traced_tokens, &mut keep);
        traced.visit_colors(&mut walk);
        painted.visit_colors(&mut walk);
        let colors = &tokens.color;
        let mut slots = Vec::new();
        let mut shown = Vec::new();
        let mut decode_slot = |slot: super::look::ColorSlot<'_>| {
            let (name, state) = (slot.slot.to_string(), slot.state);
            // The walks run in field order, so the partner is almost always at the same place.
            let at = slots.len();
            let partner = under_trace
                .get(at)
                .filter(|(n, s, _)| *n == name && *s == state)
                .or_else(|| under_trace.iter().find(|(n, s, _)| *n == name && *s == state));
            let source = partner.map_or(SlotSource::Computed, |&(_, _, color)| decode(color, slot.color, colors));
            slots.push(TraceSlot { slot: name, state, source });
            shown.push(slot.color);
        };
        let mut walk = ColorWalk::new(tokens, &mut decode_slot);
        real.visit_colors(&mut walk);
        painted.visit_colors(&mut walk);
        Traced { trace: Arc::new(StyleTrace { component, slots }), colors: shown.into() }
    }

    /// The slot at the path `slot` in `state`.
    pub fn slot(&self, slot: &str, state: SlotState) -> Option<&TraceSlot> {
        self.slots.iter().find(|s| s.slot == slot && s.state == state)
    }

    /// Whether a slot takes the role `token`'s colour, as it is or faded, in any state.
    pub fn names(&self, token: ColorToken) -> bool {
        self.slots.iter().any(|slot| slot.source.role() == Some(token))
    }

    /// The slots a component in `drawn` paints, as `Stateful::resolve` picks them: a plain colour always (unless it
    /// declares a state of its own); while disabled, the disabled look, the on one when the component is on; else the
    /// first flag look of a slot whose flags are all set, or the on look of the state when the component is on and
    /// the slot has on looks, or the off look of the state.
    pub fn shown(&self, drawn: Drawn) -> impl Iterator<Item = &TraceSlot> {
        self.slots.iter().filter(move |slot| self.drawn_in(slot, drawn))
    }

    /// Whether a slot the component paints in `drawn` takes the role `token`: the component is a place where the role
    /// shows.
    pub fn shows(&self, token: ColorToken, drawn: Drawn) -> bool {
        self.shown(drawn).any(|slot| slot.source.role() == Some(token))
    }

    fn drawn_in(&self, slot: &TraceSlot, drawn: Drawn) -> bool {
        let same = || self.slots.iter().filter(|other| other.slot == slot.slot);
        let on = drawn.flags.intersects(Flags::ON) && same().any(|other| matches!(other.state, SlotState::On(_)));
        let disabled = drawn.state == State::Disabled;
        let flag_look = || {
            same().find_map(|other| match other.state {
                SlotState::When(mask) if !mask.is_empty() && drawn.flags.contains(mask) => Some(other.state),
                _ => None,
            })
        };
        match slot.state {
            SlotState::Any => true,
            SlotState::When(_) => !disabled && flag_look() == Some(slot.state),
            SlotState::Off(state) => state == drawn.state && !on && (disabled || flag_look().is_none()),
            SlotState::On(state) => state == drawn.state && on && (disabled || flag_look().is_none()),
        }
    }
}

impl SlotSource {
    /// The role the colour comes from, as it is or faded.
    pub fn role(self) -> Option<ColorToken> {
        match self {
            SlotSource::Role(token) | SlotSource::Faded(token, _) => Some(token),
            SlotSource::Computed | SlotSource::Fixed => None,
        }
    }
}

/// The state a component is drawn in, as the style trace reads it: disabled, its flags, and pressed while one of its
/// popups is open. The pointer's hover and press are left out, so what a region records stays as it is while the
/// pointer moves over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Drawn {
    /// Rest, pressed while open, or disabled.
    pub state: State,
    /// The value flags.
    pub flags: Flags,
}

/// At rest with no flags.
impl Default for Drawn {
    fn default() -> Self {
        Drawn { state: State::Rest, flags: Flags::empty() }
    }
}

impl Drawn {
    /// The component in `state` with `flags`, as given.
    pub const fn new(state: State, flags: Flags) -> Self {
        Drawn { state, flags }
    }

    /// The settled part of the state set `set`.
    pub fn of(set: &StateSet) -> Self {
        let state = match set.state {
            State::Hover => State::Rest,
            State::Pressed if !set.flags.contains(Flags::OPEN) => State::Rest,
            state => state,
        };
        Drawn { state, flags: set.flags }
    }
}
