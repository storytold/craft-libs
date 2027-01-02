//! What a theme supplies (seeds, pins, optional shape) and what the user chooses (appearance).

use std::collections::{BTreeMap, BTreeSet};

use super::color::Rgba;
use super::ramp::Mode;
use super::tokens::{ColorToken, ColorTokens, Edge, KnobShape, RadiusSet, Status, WellShape};
use crate::{AppIconSetId, AppId, IconPackId, ThemeId};

/// Colours whose default follows the accent but whose pin is a theme's own colour, not an accent shade: a user's accent
/// ([`ThemeDef::with_accent`]) leaves their pins as they are. The pointer and canvas inks, and the primary-button fills
/// a theme sets in place of the accent fill (Classic's grey default buttons).
const PINS_OUTLAST_ACCENT: [ColorToken; 7] = [
    ColorToken::OverlayCursor,
    ColorToken::OverlayGhost,
    ColorToken::OverlayCaret,
    ColorToken::SurfacePrimary,
    ColorToken::SurfacePrimaryHover,
    ColorToken::SurfacePrimaryPressed,
    ColorToken::SurfacePrimaryDisabled,
];

/// A theme: seeds to derive from, values that override the derivation, and an optional shape.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct ThemeDef {
    /// Stable identity.
    pub id: ThemeId,
    /// Display name.
    pub name: String,
    /// The author's revision of the theme; 1 for a new theme.
    pub version: u32,
    /// The theme this one was copied from; `None` for a theme made from scratch. Only a record: nothing is
    /// inherited from the base at run time.
    pub based_on: Option<BasedOn>,
    /// Who made the theme, as they want to be named; `None` when the file names no one.
    pub author: Option<String>,
    /// What the theme is for, in a sentence or two; `None` when the file has none.
    pub description: Option<String>,
    /// The colours every token derives from.
    pub seeds: Seeds,
    /// Per-mode seeds that replace the matching `seeds` fields in that mode.
    pub mode_seeds: ModeSeeds,
    /// Radius and edge of themes with their own shape (Classic, Breeze); `None` takes the Size
    /// preset's.
    pub shape: Option<ShapeSeed>,
    /// Which modes the theme has.
    pub variants: Variants,
    /// Fixed colours per mode, replacing derived ones.
    pub pins: ModePins,
    /// Fixed colours used only with [`Contrast::High`], applied over `pins`.
    pub high_contrast: ModePins,
    /// Whether the theme is meant to have low contrast.
    pub contrast_intent: ContrastIntent,
    /// The icon pack the theme draws its icons from; `None` draws the suite's default set. Icons the pack lacks fall
    /// back to the default drawings.
    pub icon_pack: Option<IconPackId>,
    /// The app-icon set the theme draws app icons from; `None`, or an app the set lacks, shows the app's shipped icon.
    pub app_icons: Option<AppIconSetId>,
    /// Per-app overrides, applied over the theme's own values when resolving for that app.
    pub apps: BTreeMap<AppId, AppOverrides>,
}

/// What a theme changes for one app. The pins apply after the theme's pins and before its
/// high-contrast pins, and the high-contrast pins after the theme's high-contrast pins.
#[derive(Clone, Debug, Default, PartialEq, craft_ui_macros::PlainData)]
pub struct AppOverrides {
    /// Control derivation selected independently of the app's identity; the default preserves pins.
    // PLAN: An absent selector uses Preserve rather than None, matching the parser, writer and derivation.
    pub controls: crate::values::ControlDerivation,
    /// Fixed colours per mode.
    pub pins: ModePins,
    /// Fixed colours per mode used only with [`Contrast::High`].
    pub high_contrast: ModePins,
    /// The app's own shape, merged over the theme's `shape` field by field for that app (an app whose buttons are
    /// rounded rectangles under a theme of capsules); see [`ShapeSeed::over`]. `None` keeps the theme's.
    pub shape: Option<ShapeSeed>,
}

/// The theme a theme was copied from, and that theme's revision when it was copied.
#[derive(Clone, Debug, PartialEq, Eq, craft_ui_macros::PlainData)]
pub struct BasedOn {
    /// The base theme's id.
    pub id: ThemeId,
    /// The base theme's `version` at the time of the copy.
    pub version: u32,
}

impl ThemeDef {
    /// The shape in force for `app`: the app's own shape merged over the theme's, or the theme's.
    pub fn shape_for(&self, app: Option<&AppId>) -> Option<ShapeSeed> {
        let own = app.and_then(|id| self.apps.get(id)).and_then(|a| a.shape);
        match (own, self.shape) {
            (Some(own), Some(theme)) => Some(own.over(theme)),
            (own, theme) => own.or(theme),
        }
    }

    /// The seeds `mode` derives from: the theme's `seeds` with that mode's overrides applied.
    pub fn seeds_for(&self, mode: Mode) -> Seeds {
        let o = self.mode_seeds.get(mode);
        Seeds {
            neutral: o.neutral.unwrap_or(self.seeds.neutral),
            accent: o.accent.unwrap_or(self.seeds.accent),
            status: Status {
                good: o.status.good.unwrap_or(self.seeds.status.good),
                warn: o.status.warn.unwrap_or(self.seeds.status.warn),
                bad: o.status.bad.unwrap_or(self.seeds.status.bad),
                info: o.status.info.unwrap_or(self.seeds.status.info),
            },
        }
    }

    /// This theme with `seed` as its accent in both modes: a user's accent over the theme they picked. The accent
    /// colours (the tokens the accent ramp gives, and the ones derived from them) and the text of every contrast pair
    /// drawn on an accent colour drop their pins and references, so they derive from the seed and the contrast pass fits
    /// them as it fits an unpinned theme. Each layer decides this with the layers in force whenever it is: an app
    /// section that draws a fill in the accent frees that fill's text in its own section only, and a theme's
    /// high-contrast layer in high contrast only. A reference to a colour that follows the seed keeps its reference,
    /// and so follows the seed. A pinned `overlay.cursor`, `overlay.ghost`, `overlay.caret` or primary fill keeps its
    /// pin, although its default follows the accent.
    #[must_use]
    pub fn with_accent(&self, seed: Rgba) -> ThemeDef {
        self.with_accents(AccentSeeds::same(seed))
    }

    /// This theme with `seeds.light` as its accent in light mode and `seeds.dark` in dark mode: a user's accent family,
    /// a deeper shade for light panels and a brighter one for dark ones. The pins give way as in
    /// [`with_accent`](Self::with_accent).
    #[must_use]
    pub fn with_accents(&self, seeds: AccentSeeds) -> ThemeDef {
        let mut theme = self.clone();
        theme.seeds.accent = seeds.dark;
        theme.mode_seeds.light.accent = (theme.variants.mode_for(Mode::Light) == Mode::Light).then_some(seeds.light);
        theme.mode_seeds.dark.accent = None;
        for mode in [Mode::Light, Mode::Dark] {
            let (pins, high) = (self.pins.get(mode), self.high_contrast.get(mode));
            give_way_to_accent(theme.pins.get_mut(mode), mode, &[pins]);
            give_way_to_accent(theme.high_contrast.get_mut(mode), mode, &[pins, high]);
            for (id, own) in &mut theme.apps {
                let (app_pins, app_high) = (self.apps[id].pins.get(mode), self.apps[id].high_contrast.get(mode));
                give_way_to_accent(own.pins.get_mut(mode), mode, &[pins, app_pins]);
                give_way_to_accent(own.high_contrast.get_mut(mode), mode, &[pins, app_pins, high, app_high]);
            }
        }
        theme
    }
}

/// Drops the pins and references of `layer` that a user's accent replaces in `mode`, where `scope` is the layer as the
/// theme defines it with the layers beneath it that are in force whenever it is, in the order resolution applies them.
fn give_way_to_accent(layer: &mut Pins, mode: Mode, scope: &[&Pins]) {
    let (derived, follows) = accent_derived(mode, scope);
    layer.colors.retain(|token, _| !derived.contains(token));
    layer.refs.retain(|token, to| !derived.contains(token) || follows.contains(to));
}

/// The tokens a user's accent derives in `mode` under the pin layers `scope`: the ones whose default follows the accent
/// ramp, and the text of each contrast pair drawn on a colour that shows the accent, counting the tokens the scope
/// refers to one. The edges of panels and controls are not text: they keep their pins on a bar in the accent, and high
/// contrast moves them as it moves any pin. Second, every token whose value follows the seed: those, and the ones referring
/// to one.
fn accent_derived(mode: Mode, scope: &[&Pins]) -> (BTreeSet<ColorToken>, BTreeSet<ColorToken>) {
    use crate::values::{Bg, CONTROL_EDGE_MIN, RULES, follows_accent};
    let own: BTreeSet<ColorToken> =
        ColorToken::ALL.iter().copied().filter(|token| !PINS_OUTLAST_ACCENT.contains(token) && follows_accent(*token, mode)).collect();
    // The reference each token ends with: a later layer's pin or reference replaces an earlier one.
    let mut refs: BTreeMap<ColorToken, ColorToken> = BTreeMap::new();
    for pins in scope {
        refs.retain(|token, _| !pins.colors.contains_key(token));
        refs.extend(pins.refs.iter().map(|(&token, &to)| (token, to)));
    }
    let mut shown = own.clone();
    while let Some(token) = refs.iter().find(|(token, to)| shown.contains(to) && !shown.contains(token)).map(|(&token, _)| token) {
        shown.insert(token);
    }
    let texts = RULES
        .iter()
        .filter(|rule| (rule.standard, rule.high) != CONTROL_EDGE_MIN)
        .filter(|rule| rule.bgs.iter().any(|bg| matches!(bg, Bg::Token(fill) if shown.contains(fill))))
        .flat_map(|rule| rule.fgs.iter().copied());
    let derived: BTreeSet<ColorToken> = own.iter().copied().chain(texts).collect();
    let mut follows: BTreeSet<ColorToken> = shown.union(&derived).copied().collect();
    while let Some(token) = refs.iter().find(|(token, to)| follows.contains(to) && !follows.contains(token)).map(|(&token, _)| token) {
        follows.insert(token);
    }
    (derived, follows)
}

/// Seed colours. Each one becomes a 12-step ramp per mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub struct Seeds {
    /// The grey family and its tint.
    pub neutral: Rgba,
    /// The accent hue.
    pub accent: Rgba,
    /// One hue per status.
    pub status: Status<Rgba>,
}

/// A user's accent in each mode: the seed the accent ramp derives from on light panels and on dark ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AccentSeeds {
    /// The seed in light mode.
    pub light: Rgba,
    /// The seed in dark mode.
    pub dark: Rgba,
}

impl AccentSeeds {
    /// `seed` in both modes.
    pub fn same(seed: Rgba) -> Self {
        AccentSeeds { light: seed, dark: seed }
    }
}

/// Seeds one mode replaces; a field left `None` keeps the theme's value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub struct SeedOverrides {
    /// Replaces the neutral seed.
    pub neutral: Option<Rgba>,
    /// Replaces the accent seed.
    pub accent: Option<Rgba>,
    /// Replaces individual status seeds.
    pub status: Status<Option<Rgba>>,
}

impl SeedOverrides {
    /// Whether no field is overridden.
    pub fn is_empty(&self) -> bool {
        *self == SeedOverrides::default()
    }
}

/// Seed overrides for each mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub struct ModeSeeds {
    /// Used in light mode.
    pub light: SeedOverrides,
    /// Used in dark mode.
    pub dark: SeedOverrides,
}

impl ModeSeeds {
    /// The overrides of `mode`.
    pub fn get(&self, mode: Mode) -> &SeedOverrides {
        match mode {
            Mode::Light => &self.light,
            Mode::Dark => &self.dark,
        }
    }
}

/// Fixed colours for some colour tokens, and references: tokens
/// that take another token's final value (`"{accent.indicator}"` in a theme file).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub struct Pins {
    /// Tokens pinned to a colour.
    pub colors: BTreeMap<ColorToken, Rgba>,
    /// Tokens pinned to the final value of another colour token, after
    /// derivation and the contrast pass, in the same theme, mode, contrast and size. Resolution
    /// replaces each with a colour pin. A reference to a token pinned in the theme reads the
    /// pinned value. A token in `colors` and `refs` of the same layer takes the reference.
    pub refs: BTreeMap<ColorToken, ColorToken>,
}

impl Pins {
    /// The pinned colour of `token`, if any. A reference is not a colour until resolution.
    pub fn get(&self, token: ColorToken) -> Option<Rgba> {
        self.colors.get(&token).copied()
    }

    /// Whether nothing is pinned or referenced.
    pub fn is_empty(&self) -> bool {
        self.colors.is_empty() && self.refs.is_empty()
    }
}

impl FromIterator<(ColorToken, Rgba)> for Pins {
    fn from_iter<I: IntoIterator<Item = (ColorToken, Rgba)>>(iter: I) -> Pins {
        Pins { colors: iter.into_iter().collect(), refs: BTreeMap::new() }
    }
}

/// Pins for each mode.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub struct ModePins {
    /// Used in light mode.
    pub light: Pins,
    /// Used in dark mode.
    pub dark: Pins,
}

impl ModePins {
    /// The pins of `mode`.
    pub fn get(&self, mode: Mode) -> &Pins {
        match mode {
            Mode::Light => &self.light,
            Mode::Dark => &self.dark,
        }
    }

    /// The pins of `mode`, to change.
    pub fn get_mut(&mut self, mode: Mode) -> &mut Pins {
        match mode {
            Mode::Light => &mut self.light,
            Mode::Dark => &mut self.dark,
        }
    }
}

/// One set of pins in the order resolution applies them; a later layer wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum PinLayer {
    /// [`ThemeDef::pins`].
    Theme,
    /// The app's [`AppOverrides::pins`].
    App,
    /// [`ThemeDef::high_contrast`], with [`Contrast::High`] only.
    ThemeHighContrast,
    /// The app's [`AppOverrides::high_contrast`], with [`Contrast::High`] only.
    AppHighContrast,
}

/// A theme's own shape. Fields left `None` come from the Size preset.
#[derive(Clone, Copy, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct ShapeSeed {
    /// Replaces the preset's radii, each key its own radius.
    pub radius: Option<RadiusSeed>,
    /// Added to the control, surface, window and panel radii in force (the preset's, or `radius`'s), so a
    /// theme keeps its own shape at every Size. A result below 0 is 0; a "full" radius stays full.
    pub radius_offset: Option<RadiusOffset>,
    /// Replaces the preset's edge style.
    pub edge: Option<EdgeSeed>,
    /// The knob shape; round when unset.
    pub knob: Option<KnobShape>,
    /// The shape of colour wells that stand on their own; square when unset.
    pub wells: Option<WellShape>,
    /// Text and value fields show a line along their bottom edge instead of a frame, and group boxes drop their outline;
    /// framed when unset.
    pub field_line: Option<bool>,
}

impl ShapeSeed {
    /// This shape over `base`, field by field: each field this shape sets wins, and `radius` and `radius_offset` merge
    /// key by key. `edge` is taken whole.
    #[must_use]
    pub fn over(self, base: ShapeSeed) -> ShapeSeed {
        let radius = match (self.radius, base.radius) {
            (Some(own), Some(base)) => Some(own.over(base)),
            (own, base) => own.or(base),
        };
        let radius_offset = match (self.radius_offset, base.radius_offset) {
            (Some(own), Some(base)) => Some(own.over(base)),
            (own, base) => own.or(base),
        };
        ShapeSeed {
            radius,
            radius_offset,
            edge: self.edge.or(base.edge),
            knob: self.knob.or(base.knob),
            wells: self.wells.or(base.wells),
            field_line: self.field_line.or(base.field_line),
        }
    }
}

/// A theme's own corner radii, in logical pixels. A key left `None` keeps the Size preset's radius, and an app's shape
/// leaves the theme's value for it in force.
#[derive(Clone, Copy, Debug, Default, PartialEq, craft_ui_macros::PlainData)]
pub struct RadiusSeed {
    /// Replaces `control`.
    pub control: Option<f32>,
    /// Replaces `surface`.
    pub surface: Option<f32>,
    /// Replaces `window`.
    pub window: Option<f32>,
    /// Replaces `panel`.
    pub panel: Option<f32>,
    /// Replaces `button`; `"full"` gives pills.
    pub button: Option<f32>,
    /// Replaces `pill`.
    pub pill: Option<f32>,
}

impl RadiusSeed {
    /// `radius` with each radius this seed sets replaced.
    pub fn apply(self, radius: RadiusSet) -> RadiusSet {
        RadiusSet {
            control: self.control.unwrap_or(radius.control),
            surface: self.surface.unwrap_or(radius.surface),
            window: self.window.unwrap_or(radius.window),
            panel: self.panel.unwrap_or(radius.panel),
            button: self.button.unwrap_or(radius.button),
            pill: self.pill.unwrap_or(radius.pill),
            ..radius
        }
    }

    /// These radii with each key they leave unset taken from `base`.
    #[must_use]
    pub fn over(self, base: RadiusSeed) -> RadiusSeed {
        RadiusSeed {
            control: self.control.or(base.control),
            surface: self.surface.or(base.surface),
            window: self.window.or(base.window),
            panel: self.panel.or(base.panel),
            button: self.button.or(base.button),
            pill: self.pill.or(base.pill),
        }
    }
}

/// Per-tier additions to the corner radii, in logical pixels. A tier left `None` is not set: it adds nothing, and an
/// app's shape leaves the theme's value for it in force.
#[derive(Clone, Copy, Debug, Default, PartialEq, craft_ui_macros::PlainData)]
pub struct RadiusOffset {
    /// Added to `control`.
    pub control: Option<f32>,
    /// Added to `surface`.
    pub surface: Option<f32>,
    /// Added to `window`.
    pub window: Option<f32>,
    /// Added to `panel`.
    pub panel: Option<f32>,
}

impl RadiusOffset {
    /// `radius` with the offsets added; `button` and `pill` are not offset.
    pub fn apply(self, radius: RadiusSet) -> RadiusSet {
        let add = |r: f32, d: Option<f32>| if r >= crate::scale::Radius::Full.px() { r } else { (r + d.unwrap_or(0.0)).max(0.0) };
        RadiusSet {
            control: add(radius.control, self.control),
            surface: add(radius.surface, self.surface),
            window: add(radius.window, self.window),
            panel: add(radius.panel, self.panel),
            ..radius
        }
    }

    /// These offsets with each tier they leave unset taken from `base`.
    #[must_use]
    pub fn over(self, base: RadiusOffset) -> RadiusOffset {
        RadiusOffset {
            control: self.control.or(base.control),
            surface: self.surface.or(base.surface),
            window: self.window.or(base.window),
            panel: self.panel.or(base.panel),
        }
    }
}

/// A theme's edge style. A bevel's colours are the `bevel.*` colour tokens: `surface.panel` lit and
/// shaded unless pinned.
#[derive(Clone, Copy, Debug, PartialEq, craft_ui_macros::PlainData)]
pub enum EdgeSeed {
    /// No edge effect.
    Flat,
    /// A bevel of two rings.
    Bevel {
        /// The width of each ring in logical pixels.
        width: f32,
    },
}

impl EdgeSeed {
    /// The edge this seed gives, a bevel taking its four tones from the `bevel.*` tokens of `color`.
    pub fn resolve(self, color: &ColorTokens) -> Edge {
        match self {
            EdgeSeed::Flat => Edge::Flat,
            EdgeSeed::Bevel { width } => {
                let b = color.bevel;
                Edge::Bevel { light: b.light, midlight: b.midlight, shadow: b.shadow, dark: b.dark, width }
            }
        }
    }
}

/// Which modes a theme has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub enum Variants {
    /// Light and dark.
    Both,
    /// Light only; dark mode shows the light variant.
    LightOnly,
    /// Dark only; light mode shows the dark variant.
    DarkOnly,
}

impl Variants {
    /// The mode that is shown when `wanted` is asked for.
    pub fn mode_for(self, wanted: Mode) -> Mode {
        match self {
            Variants::Both => wanted,
            Variants::LightOnly => Mode::Light,
            Variants::DarkOnly => Mode::Dark,
        }
    }
}

/// The contrast a theme is designed for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub enum ContrastIntent {
    /// Meets the standard minimums except where pins say otherwise.
    #[default]
    Standard,
    /// Deliberately soft (Soft); the picker labels it.
    Low,
}

/// The user's contrast setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub enum Contrast {
    /// WCAG AA minimums; pinned colours are kept and reported.
    #[default]
    Standard,
    /// Higher minimums, enforced on every colour including pinned ones.
    High,
}

/// The density preset: control heights, padding, gaps, type and default shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    /// Dense, sharper corners (Pro).
    #[default]
    Compact,
    /// Roomier, rounder corners (Studio).
    Comfortable,
}

/// The text-size setting (Photoshop's Interface › UI Font Size); scales type roles only, by the
/// factor [`TextSizeSteps`] gives each step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextSize {
    /// Photoshop's Tiny (10 pt on a 12 pt base).
    Tiny,
    /// Photoshop's Small (12 pt), the default: factor 1.
    #[default]
    #[serde(alias = "default")]
    Small,
    /// Photoshop's Medium (14 pt).
    Medium,
    /// Photoshop's Large (16 pt).
    #[serde(alias = "larger")]
    Large,
}

impl TextSize {
    /// Every step, smallest first.
    pub const ALL: [TextSize; 4] = [TextSize::Tiny, TextSize::Small, TextSize::Medium, TextSize::Large];
}

/// The multipliers of the four text-size steps on the type roles, a runtime value an app may
/// replace through [`AppSizes::text_steps`](crate::AppSizes::text_steps). The default is
/// [`TextSizeSteps::PHOTOSHOP`]. Only the roles scale: faces, icon sizes and control heights
/// don't, so Size and Text size stay independent. Scaled sizes round as every type size does
/// (`values::TYPE_ROUNDING`).
#[derive(Clone, Copy, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct TextSizeSteps {
    /// Multipliers in [`TextSize::ALL`] order; the second is 1.0.
    pub factors: [f32; 4],
}

impl TextSizeSteps {
    /// Photoshop's UI Font Size ladder relative to Small (12 pt): Tiny 10, Medium 14, Large 16.
    pub const PHOTOSHOP: TextSizeSteps = TextSizeSteps { factors: [10.0 / 12.0, 1.0, 14.0 / 12.0, 16.0 / 12.0] };

    /// The multiplier of one step.
    pub fn factor(self, size: TextSize) -> f32 {
        match size {
            TextSize::Tiny => self.factors[0],
            TextSize::Small => self.factors[1],
            TextSize::Medium => self.factors[2],
            TextSize::Large => self.factors[3],
        }
    }
}

impl Default for TextSizeSteps {
    fn default() -> Self {
        TextSizeSteps::PHOTOSHOP
    }
}

/// The interface-font setting: the face the interface text draws with. Mono text keeps the suite's
/// face either way, and type sizes stay the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceFont {
    /// The suite's interface face.
    #[default]
    Suite,
    /// The OS's own interface face (San Francisco, Segoe UI, the Linux desktop's), where the app
    /// can read it; elsewhere the suite's face.
    System,
}

impl InterfaceFont {
    /// Every choice, default first.
    pub const ALL: [InterfaceFont; 2] = [InterfaceFont::Suite, InterfaceFont::System];
}

/// The user's appearance choices, after "System" has been replaced by what the OS reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Appearance {
    /// Light or dark.
    pub mode: Mode,
    /// Standard or high contrast.
    pub contrast: Contrast,
    /// Density preset.
    pub size: Size,
    /// Type scaling.
    pub text_size: TextSize,
    /// Whether animations are turned off.
    pub reduced_motion: bool,
}
