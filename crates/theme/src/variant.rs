//! Variants: emphasis by tone, custom variants for one component's style key, and the look both resolve to.
//! Egui-free; a component's style turns a [`VariantLook`] into style parts.

use crate::color::Rgba;
use crate::parts::States;
use crate::tokens::{ColorToken, Tokens};
use std::any::TypeId;
use std::hash::{Hash, Hasher};

/// How strongly a variant stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Emphasis {
    /// A solid tone fill.
    Solid,
    /// A tinted fill with a tone edge and text.
    Soft,
    /// An outline, filled only by state.
    Outline,
    /// No fill or edge until a state fills it.
    Ghost,
    /// A neutral tile (`surface.control`) with no edge at rest; the pointer and the press fill it by state and edge it.
    Filled,
}

/// What a variant says about its subject. The one tone type of the component layer: messages, notices, badges and
/// status ink all name it, and `StyleCx::tone`, [`Tone::soft_fill`] and [`Tone::on_soft`] give its colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Tone {
    /// No status.
    #[default]
    Neutral,
    /// The accent.
    Accent,
    /// Information.
    Info,
    /// Success.
    Good,
    /// Needs attention.
    Warn,
    /// Failure.
    Bad,
}

impl Tone {
    /// Every tone, in declaration order.
    pub const ALL: [Tone; 6] = [Tone::Neutral, Tone::Accent, Tone::Info, Tone::Good, Tone::Warn, Tone::Bad];

    /// The tone's name in lower case (`"neutral"`, `"accent"`, `"info"`, `"good"`, `"warn"`, `"bad"`): the word hosts
    /// read and write in automation and saved data.
    pub fn name(self) -> &'static str {
        match self {
            Tone::Neutral => "neutral",
            Tone::Accent => "accent",
            Tone::Info => "info",
            Tone::Good => "good",
            Tone::Warn => "warn",
            Tone::Bad => "bad",
        }
    }

    /// The tone [`name`](Self::name) gives `name`; `None` for any other word.
    pub fn from_name(name: &str) -> Option<Tone> {
        Tone::ALL.into_iter().find(|tone| tone.name() == name)
    }

    /// The tone's tinted fill: `accent.soft`, the status background, and the sunken surface for no status.
    pub fn soft_fill(self, tokens: &Tokens) -> Rgba {
        tokens.color.get(ToneTokens::of(self).soft_fill)
    }

    /// The ink text and icons of the tone read in: `accent.text`, the status foreground, and the normal text for no status.
    pub fn ink(self, tokens: &Tokens) -> Rgba {
        tokens.color.get(ToneTokens::of(self).fg)
    }

    /// The ink text and icons read in on the tone's [`soft_fill`](Self::soft_fill): `accent.on_soft`, the status
    /// foreground, and the normal text for no status.
    pub fn on_soft(self, tokens: &Tokens) -> Rgba {
        tokens.color.get(ToneTokens::of(self).on_soft)
    }
}

/// Which radius of the theme's shape a look uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum RadiusStep {
    /// `radius.control`.
    #[default]
    Control,
    /// `radius.button`.
    Button,
    /// `radius.pill`.
    Pill,
    /// Maximal corners, independent of the theme's control and pill radii.
    Full,
}

/// The colours and shape of a variant. It holds no padding or width, so a variant cannot change layout.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct VariantLook {
    /// Background per state.
    pub fill: States<Rgba>,
    /// Label and icon per state.
    pub text: States<Rgba>,
    /// Secondary glyphs (a split button's chevron) per state: muted on a neutral button without fill, the text
    /// colour where muted ink would not read.
    pub muted: States<Rgba>,
    /// Edge per state; `None` draws no edge.
    pub edge: Option<States<Rgba>>,
    /// The corner radius step.
    pub radius: RadiusStep,
}

/// The colour tokens a tone's variants take their fills and inks from: the one place the variant table reads.
#[derive(Clone, Copy, Debug)]
struct ToneTokens {
    soft_fill: ColorToken,
    /// Text and icons on `soft_fill`.
    on_soft: ColorToken,
    fg: ColorToken,
    edge: ColorToken,
    solid: ColorToken,
    solid_hover: ColorToken,
    solid_pressed: ColorToken,
    on_solid: ColorToken,
}

impl ToneTokens {
    fn of(tone: Tone) -> Self {
        use ColorToken as T;
        let status = |fg, bg, edge, solid, solid_hover, solid_pressed| ToneTokens {
            soft_fill: bg,
            on_soft: fg,
            fg,
            edge,
            solid,
            solid_hover,
            solid_pressed,
            on_solid: T::TextOnStatus,
        };
        match tone {
            Tone::Neutral => ToneTokens {
                soft_fill: T::SurfaceSunken,
                on_soft: T::TextNormal,
                fg: T::TextNormal,
                edge: T::LineOutline,
                solid: T::TextMuted,
                solid_hover: T::TextMuted,
                solid_pressed: T::TextNormal,
                on_solid: T::SurfacePanel,
            },
            Tone::Accent => ToneTokens {
                soft_fill: T::AccentSoft,
                on_soft: T::AccentOnSoft,
                fg: T::AccentText,
                edge: T::AccentBorder,
                solid: T::AccentStrong,
                solid_hover: T::AccentStrongHover,
                solid_pressed: T::AccentStrongPressed,
                on_solid: T::TextOnStrong,
            },
            Tone::Info => {
                status(T::StatusInfoFg, T::StatusInfoBg, T::StatusInfoBorder, T::StatusInfoSolid, T::StatusInfoSolidHover, T::StatusInfoSolidPressed)
            }
            Tone::Good => {
                status(T::StatusGoodFg, T::StatusGoodBg, T::StatusGoodBorder, T::StatusGoodSolid, T::StatusGoodSolidHover, T::StatusGoodSolidPressed)
            }
            Tone::Warn => {
                status(T::StatusWarnFg, T::StatusWarnBg, T::StatusWarnBorder, T::StatusWarnSolid, T::StatusWarnSolidHover, T::StatusWarnSolidPressed)
            }
            Tone::Bad => {
                status(T::StatusBadFg, T::StatusBadBg, T::StatusBadBorder, T::StatusBadSolid, T::StatusBadSolidHover, T::StatusBadSolidPressed)
            }
        }
    }
}

/// The (ink, fill) token pairs of every soft and solid variant, in the variant table's own terms.
pub(crate) fn variant_pairs() -> Vec<(ColorToken, ColorToken)> {
    let mut pairs = Vec::new();
    for tone in Tone::ALL {
        let t = ToneTokens::of(tone);
        pairs.extend([(t.fg, t.soft_fill), (t.on_solid, t.solid), (t.on_solid, t.solid_hover), (t.on_solid, t.solid_pressed)]);
    }
    pairs
}

/// The variant table's pairs that the contrast pass does not measure (`measured` are the pairs it did), on the final
/// `colors`. No colour moves for them, so a shortfall is a finding about the theme: `Resolved::warnings` lists it and
/// the explanation reports it.
pub(crate) fn unmeasured_pairs(
    colors: &crate::tokens::ColorTokens,
    measured: &[crate::ContrastCheck],
    contrast: crate::Contrast,
) -> Vec<crate::ContrastCheck> {
    let minimum = match contrast {
        crate::Contrast::Standard => crate::values::TEXT_MIN.0,
        crate::Contrast::High => crate::values::TEXT_MIN.1,
    };
    variant_pairs()
        .into_iter()
        .filter(|&(fg, bg)| !measured.iter().any(|p| p.fg == fg && p.bg == bg))
        .map(|(fg, bg)| crate::ContrastCheck { fg, bg, ratio: crate::contrast::contrast_ratio(colors.get(fg), colors.get(bg)), minimum })
        .collect()
}

impl VariantLook {
    /// A look with no edge and control corners.
    pub const fn new(fill: States<Rgba>, text: States<Rgba>) -> Self {
        VariantLook { fill, text, muted: text, edge: None, radius: RadiusStep::Control }
    }

    /// Sets the edge colours.
    pub const fn edge(mut self, edge: States<Rgba>) -> Self {
        self.edge = Some(edge);
        self
    }

    /// Sets the colours of secondary glyphs.
    pub const fn muted(mut self, muted: States<Rgba>) -> Self {
        self.muted = muted;
        self
    }

    /// Sets the corner radius step.
    pub const fn radius(mut self, radius: RadiusStep) -> Self {
        self.radius = radius;
        self
    }

    /// The look of `emphasis` in `tone`, from the resolved tokens.
    pub fn of(emphasis: Emphasis, tone: Tone, tokens: &Tokens) -> VariantLook {
        let c = &tokens.color;
        let clear = Rgba::TRANSPARENT;
        let flat = |color: Rgba| States::new(clear, clear, clear, color);
        let text = |color: Rgba| States::new(color, color, color, c.text.disabled);
        let state_fill = States::new(clear, c.state.hover, c.state.pressed, clear);
        let t = ToneTokens::of(tone);
        let (soft_fill, fg, edge, solid, solid_hover, solid_pressed, on_solid) =
            (c.get(t.soft_fill), c.get(t.fg), c.get(t.edge), c.get(t.solid), c.get(t.solid_hover), c.get(t.solid_pressed), c.get(t.on_solid));
        let button = RadiusStep::Button;
        // A neutral button without fill shows its secondary glyphs muted; a toned one keeps its tone.
        let muted = if tone == Tone::Neutral { text(c.text.muted) } else { text(fg) };
        match emphasis {
            // A disabled solid button keeps its shape: its solid colour dimmed towards the disabled fill, which alone
            // would match the panel and leave only the label.
            Emphasis::Solid => {
                // Dimmed towards the disabled fill until it differs from the enabled fill by
                // `DISABLED_SOLID_SEPARATION`, so a dark theme's disabled button is not taken for an enabled one. A theme
                // whose disabled fill is itself close to the solid colour dims towards black, then white, instead.
                let dim = |to: Rgba| {
                    let mut at = DISABLED_SOLID_DIM;
                    let mut fill = crate::derive::mix(solid, to, at);
                    while at < DISABLED_SOLID_DIM_MAX && crate::contrast::contrast_ratio(fill, solid) < DISABLED_SOLID_SEPARATION {
                        at += 0.05;
                        fill = crate::derive::mix(solid, to, at);
                    }
                    fill
                };
                let apart = |fill: Rgba| crate::contrast::contrast_ratio(fill, solid) >= DISABLED_SOLID_SEPARATION;
                let dimmed = [c.state.disabled_fill, Rgba::BLACK, Rgba::WHITE]
                    .into_iter()
                    .map(dim)
                    .find(|fill| apart(*fill))
                    .unwrap_or_else(|| dim(c.state.disabled_fill));
                // Its label is the disabled ink moved off the dimmed fill until it reads (4.5:1): the disabled grey alone
                // is pale on a pale blue block and says nothing.
                let label =
                    crate::contrast::ensure_contrast(c.text.disabled, dimmed, crate::contrast::text_contrast_min(crate::theme::Contrast::Standard));
                let text = States::new(on_solid, on_solid, on_solid, label);
                VariantLook::new(States::new(solid, solid_hover, solid_pressed, dimmed), text).radius(button)
            }
            Emphasis::Soft => VariantLook::new(States::new(soft_fill, soft_fill, soft_fill, c.state.disabled_fill), text(fg))
                .edge(States::new(edge, edge, edge, c.line.divider))
                .radius(button),
            // A neutral outline darkens to the strongest ink under the pointer and the press; a toned one keeps its edge.
            Emphasis::Outline => {
                let lit = if tone == Tone::Neutral { c.text.normal } else { edge };
                VariantLook::new(state_fill, text(fg)).muted(muted).edge(States::new(edge, lit, lit, c.line.divider)).radius(button)
            }
            Emphasis::Ghost => VariantLook::new(state_fill, text(fg)).muted(muted).radius(button).edge(flat(clear)),
            // A neutral tile takes the control edge under the pointer and the accent's under the press; a toned one keeps
            // its edge. Disabled, it dims as a solid one does.
            Emphasis::Filled => {
                let (lit, pressed) = if tone == Tone::Neutral { (c.line.control_edge, c.accent.border) } else { (edge, edge) };
                let dimmed = crate::derive::mix(c.surface.control, c.state.disabled_fill, DISABLED_SOLID_DIM);
                VariantLook::new(States::new(c.surface.control, c.state.hover, c.state.pressed, dimmed), text(fg))
                    .muted(muted)
                    .edge(States::new(clear, lit, pressed, clear))
                    .radius(button)
            }
        }
    }
}

/// How far a disabled solid fill moves from its solid colour to the disabled fill.
const DISABLED_SOLID_DIM: f64 = 0.5;

/// The least contrast ratio between a disabled solid fill and the enabled one, and how far the fill may be dimmed to
/// get it.
const DISABLED_SOLID_SEPARATION: f64 = 1.5;
const DISABLED_SOLID_DIM_MAX: f64 = 0.95;

/// A look for one component's style key, built in a `const`. It describes itself; nothing registers it.
#[derive(Clone, Copy)]
pub struct CustomVariant {
    id: &'static str,
    look: fn(&Tokens) -> VariantLook,
    for_key: fn() -> TypeId,
}

fn type_id_of<K: 'static>() -> TypeId {
    TypeId::of::<K>()
}

impl CustomVariant {
    /// A variant with id `"crate.name"` (a const panic without a crate prefix) whose look is `look`. `K` is the
    /// component's style key type.
    pub const fn new<K: 'static>(id: &'static str, look: fn(&Tokens) -> VariantLook) -> Self {
        let bytes = id.as_bytes();
        let mut i = 1;
        let mut prefixed = false;
        while i + 1 < bytes.len() {
            if bytes[i] == b'.' {
                prefixed = true;
            }
            i += 1;
        }
        assert!(prefixed, "a custom variant id is `crate.name`");
        CustomVariant { id, look, for_key: type_id_of::<K> }
    }

    /// The id, `"crate.name"`.
    pub const fn id(&self) -> &'static str {
        self.id
    }

    /// The look in `tokens`.
    pub fn look(&self, tokens: &Tokens) -> VariantLook {
        (self.look)(tokens)
    }

    /// The `TypeId` of the style key the variant is for.
    pub fn key_type(&self) -> TypeId {
        (self.for_key)()
    }
}

impl PartialEq for CustomVariant {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for CustomVariant {}

impl Hash for CustomVariant {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl std::fmt::Debug for CustomVariant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CustomVariant({})", self.id)
    }
}

/// An emphasis in a tone, or a custom variant. Equal and hashed by id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Variant {
    /// A built-in look.
    #[non_exhaustive]
    Look {
        /// How strongly it stands out.
        emphasis: Emphasis,
        /// What it says.
        tone: Tone,
    },
    /// A look written for one component.
    Custom(CustomVariant),
}

impl Variant {
    /// Solid accent.
    pub const PRIMARY: Variant = Variant::look(Emphasis::Solid, Tone::Accent);
    /// Outline neutral.
    pub const SECONDARY: Variant = Variant::look(Emphasis::Outline, Tone::Neutral);
    /// Ghost neutral.
    pub const GHOST: Variant = Variant::look(Emphasis::Ghost, Tone::Neutral);
    /// Solid bad.
    pub const DANGER: Variant = Variant::look(Emphasis::Solid, Tone::Bad);

    /// A built-in variant; the constructor outside this crate, where `Look` cannot be built directly.
    pub const fn look(emphasis: Emphasis, tone: Tone) -> Variant {
        Variant::Look { emphasis, tone }
    }

    /// The look in `tokens`.
    pub fn resolve(&self, tokens: &Tokens) -> VariantLook {
        match self {
            Variant::Look { emphasis, tone } => VariantLook::of(*emphasis, *tone, tokens),
            Variant::Custom(custom) => custom.look(tokens),
        }
    }
}
