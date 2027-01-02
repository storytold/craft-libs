//! Every tunable number of the semantic layer in one place: the ramp step each colour token
//! takes, fixed colours, contrast minimums, Size presets, type roles, text-size factors,
//! elevation and motion choices. The gallery tunes these; nothing else should hold such values.

use super::color::Rgba;
use super::ramp::Mode;
use super::scale::{Duration, Easing, Elevation};
use super::tokens::{ColorToken, StatusKind};

use Bg::{HaloOver, Token};
use ColorToken as T;

/// Control derivation selected by an app section, without changing other apps' pinned palettes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub enum ControlDerivation {
    /// Filled controls share the hover fill and standard contrast preserves pins.
    #[default]
    Preserve,
    /// Controls rest on the panel and enforce their contrast pairs, including pins.
    Distinct,
}

impl ControlDerivation {
    /// An absent app section keeps the default derivation.
    pub(super) fn for_app(theme: &crate::ThemeDef, app: Option<&crate::AppId>) -> Self {
        app.and_then(|id| theme.apps.get(id)).map_or(Self::Preserve, |overrides| overrides.controls)
    }

    /// The option changes only the resting control source; the default hover alias stays intact.
    pub(super) fn source(self, token: ColorToken, mode: Mode) -> ColorSource {
        if self == Self::Distinct && token == T::SurfaceControl { ColorSource::Same(T::SurfacePanel) } else { source(token, mode) }
    }

    /// The ordinary contrast pass also corrects the opt-in control edge and handle boundary.
    pub(super) fn rules(self) -> std::borrow::Cow<'static, [PairRule]> {
        if self == Self::Preserve {
            return std::borrow::Cow::Borrowed(RULES);
        }
        let edge = rule(&[T::LineControlEdge], CONTROL_BGS, NON_TEXT_MIN.0, NON_TEXT_MIN.1);
        // The common rules start with the corrected edge. If pins make both minima impossible, the stricter control
        // minimum wins last and the bar miss is reported.
        let mut rules = vec![edge];
        rules.extend_from_slice(RULES);
        rules.push(edge);
        for rule in &mut rules {
            if rule.fgs == [T::OverlayHandleStroke] {
                rule.standard = NON_TEXT_MIN.0;
            }
        }
        std::borrow::Cow::Owned(rules)
    }
}

/// Where a colour token's default value comes from: a ramp step, a mix of two steps, a fixed
/// colour, or other tokens. [`explain`](crate::explain) reports it per token.
///
/// The background greys (surfaces, state fills, lines) are [`Anchored`](Self::Anchored) on
/// `surface.panel`, so they keep their curve distance from a panel the theme pins, in the
/// pinned panel's hue and chroma. A state variant keeps its distance from its own base instead
/// when the theme pins that base ([`StateVariant`](Self::StateVariant)). Bevel edges are the
/// panel lit and shaded ([`Lighting`](Self::Lighting)). Text greys stay on the curve and the
/// contrast pass keeps them readable, moving derived text first and pulling an anchored grey
/// back toward its anchor for the pairs text can't pass by moving.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ColorSource {
    /// A step (1 to 12) of the neutral ramp.
    Neutral(usize),
    /// A neutral step (1 to 12) at its curve distance from `surface.panel`: the step's lightness
    /// moved by as much as the panel's value lies from the panel's own step, clamped to 0..=1.
    /// Hue and chroma are the step's when the panel is not pinned, and the pinned panel's when it
    /// is: the pin defines the grey family. Equal to the step when the panel is not pinned. The
    /// distance is a target: when a contrast pair on the token fails and its foreground can't
    /// move (pinned) or can't pass by moving, the contrast pass pulls the token's lightness back
    /// toward the panel's, no further than needed and never past it.
    Anchored(usize),
    /// A state variant of `base` (`state.pressed` of `state.hover`, `state.selected_hover` of
    /// `state.selected`): neutral step `step` at its curve distance from `base`'s step when the
    /// theme pins `base`, in the pinned base's hue and chroma, so a pinned base carries its
    /// variants; the contrast pass pulls it back toward the base. When `base` is not pinned, as
    /// [`Anchored`](Self::Anchored)`(step)`.
    StateVariant {
        /// The state the variant derives from.
        base: ColorToken,
        /// The variant's neutral step.
        step: usize,
    },
    /// `surface.panel` lit (a positive amount) or shaded (a negative one), as a bevel's edges:
    /// its OKLCH lightness moved by the amount, clamped to 0..=1, hue and chroma kept.
    Lighting(f64),
    /// A neutral step with an alpha (0..=1).
    NeutralAlpha(usize, f64),
    /// Another token's colour with its alpha replaced (0..=255).
    Faded(ColorToken, u8),
    /// A step of the accent ramp.
    Accent(usize),
    /// The accent step `from` moved `t` (0..=1) of the way toward step `to`, in OKLab.
    AccentMix {
        /// The step mixed from.
        from: usize,
        /// The step mixed toward.
        to: usize,
        /// How far toward `to`, 0..=1.
        t: f64,
    },
    /// A step of a status ramp.
    Status(StatusKind, usize),
    /// The status step `from` moved `t` (0..=1) of the way toward step `to`, in OKLab.
    StatusMix {
        /// The status whose ramp is mixed.
        kind: StatusKind,
        /// The step mixed from.
        from: usize,
        /// The step mixed toward.
        to: usize,
        /// How far toward `to`, 0..=1.
        t: f64,
    },
    /// A fixed colour.
    Fixed(Rgba),
    /// An OKLCH colour (lightness, chroma, hue), gamut-mapped.
    Oklch(f64, f64, f64),
    /// The final value of another token.
    Same(ColorToken),
    /// A solid fill taken from another token: that token's value when the contrast pass reaches
    /// this token's text rule, which then moves the fill's lightness away from its text as far
    /// as the text needs.
    SolidFrom(ColorToken),
    /// A solid fill taken from `base` with its OKLCH lightness moved away from `away_from` (darker
    /// under light text, lighter under dark text) by how far `to` lies from `from` in the
    /// unpinned ramp defaults: the pointer or pressed variant of a solid under text. It always
    /// differs from `base`, and the text rule moves it further only if `base` itself misses.
    ShiftedFrom {
        /// The solid the fill starts from.
        base: ColorToken,
        /// The token whose default the offset is measured from.
        from: ColorToken,
        /// The token whose default the offset is measured to.
        to: ColorToken,
        /// The text the fill moves away from.
        away_from: ColorToken,
        /// The least OKLCH lightness distance from `base`, so a variant under a seed whose ramp
        /// steps lie close together (a light dark-mode accent) still shows.
        min: f64,
    },
    /// White or black, whichever has the higher lowest contrast on all of these tokens.
    OnSolid(&'static [ColorToken]),
    /// Another token's value, its pin included: a role that refines another (`surface.primary` of `accent.fill`)
    /// and is that token until the theme sets the role. Where the theme pins the other token, this one holds the pin
    /// too; otherwise it starts from the other token's value where the contrast pass reaches its own rule, which then
    /// moves it as the other token's rule moves that one.
    Follows(ColorToken),
    /// A disabled solid fill: another token dimmed towards `state.disabled_fill`, the way a disabled solid variant's
    /// fill dims.
    DisabledSolid(ColorToken),
}

/// Converts an alpha in 0..=1 to a channel value.
pub(super) fn alpha(a: f64) -> u8 {
    (a.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// OKLCH hues of the categorical data series.
pub const DATA_HUES: [f64; 8] = [25.0, 70.0, 115.0, 160.0, 205.0, 250.0, 295.0, 340.0];
/// OKLCH lightness of the data series, dark and light mode.
pub const DATA_L: (f64, f64) = (0.72, 0.56);
/// OKLCH chroma of the data series.
pub const DATA_C: f64 = 0.15;

/// The status solids that `text.on_status` must read on.
const STATUS_SOLIDS: &[ColorToken] = &[
    T::StatusGoodSolid,
    T::StatusGoodSolidHover,
    T::StatusGoodSolidPressed,
    T::StatusWarnSolid,
    T::StatusWarnSolidHover,
    T::StatusWarnSolidPressed,
    T::StatusBadSolid,
    T::StatusBadSolidHover,
    T::StatusBadSolidPressed,
    T::StatusInfoSolid,
    T::StatusInfoSolidHover,
    T::StatusInfoSolidPressed,
];

/// The ramp step of a solid fill under the pointer (`accent.indicator_hover`, `status.<s>.solid_hover`).
const SOLID_HOVER: usize = 10;
/// A pressed solid fill: step `.0` moved `.2` of the way toward step `.1` (`accent.indicator_pressed`,
/// `status.<s>.solid_pressed`).
const SOLID_PRESSED: (usize, usize, f64) = (10, 11, 0.5);

/// The least OKLCH lightness a hovered `accent.fill` moves from rest, and a pressed one. The
/// dark ramp's steps 9 and 10 lie 0.01 apart for a light seed, which hides the hover.
const FILL_HOVER_MIN: f64 = 0.06;
const FILL_PRESSED_MIN: f64 = 0.10;

/// How far a bevel's lit edge (`bevel.light`) lies above `surface.panel` in OKLCH lightness, in
/// either mode. Windows 2000's #d4d0c8 face (L 0.86) has a white lit edge.
pub const BEVEL_LIT: f64 = 0.15;
/// How far a bevel's shadow tone (`bevel.shadow`) lies below `surface.panel` in OKLCH lightness, in
/// either mode: Windows 2000's #808080 shadow of its #d4d0c8 face.
pub const BEVEL_SHADED: f64 = 0.26;
/// How far a bevel's darkest tone (`bevel.dark`) lies below `surface.panel` in OKLCH lightness, in
/// either mode: Windows 2000's #404040 dark shadow of its #d4d0c8 face.
pub const BEVEL_DARK: f64 = 0.49;

/// The neutral step of `surface.panel` in `mode`: the step every [`ColorSource::Anchored`] token
/// keeps its distance from.
pub(super) fn panel_step(mode: Mode) -> usize {
    match mode {
        Mode::Dark => 3,
        Mode::Light => 2,
    }
}

/// Whether `token`'s default in `mode` comes from the accent ramp, directly or through the tokens it derives from (the
/// text on an accent fill, a faded accent).
pub(super) fn follows_accent(token: ColorToken, mode: Mode) -> bool {
    match source(token, mode) {
        ColorSource::Accent(_) | ColorSource::AccentMix { .. } => true,
        ColorSource::Same(other)
        | ColorSource::Faded(other, _)
        | ColorSource::SolidFrom(other)
        | ColorSource::ShiftedFrom { base: other, .. }
        | ColorSource::Follows(other)
        | ColorSource::DisabledSolid(other) => follows_accent(other, mode),
        ColorSource::OnSolid(solids) => solids.iter().any(|&solid| follows_accent(solid, mode)),
        _ => false,
    }
}

/// The default source of `token` in `mode`.
pub(super) fn source(token: ColorToken, mode: Mode) -> ColorSource {
    use ColorSource::{
        Accent, AccentMix, Anchored, DisabledSolid, Faded, Fixed, Follows, Lighting, Neutral, Oklch, OnSolid, Same, ShiftedFrom, SolidFrom,
        StateVariant, Status, StatusMix,
    };
    use StatusKind::{Bad, Good, Info, Warn};
    let dark = mode == Mode::Dark;
    let pick = |d: usize, l: usize| if dark { d } else { l };
    let pickf = |d: f64, l: f64| if dark { d } else { l };
    let series = |i: usize| Oklch(pickf(DATA_L.0, DATA_L.1), DATA_C, DATA_HUES[i]);
    let (pressed_from, pressed_to, pressed_t) = SOLID_PRESSED;
    let pressed = |kind| StatusMix { kind, from: pressed_from, to: pressed_to, t: pressed_t };
    match token {
        T::SurfaceBackground => Anchored(pick(2, 3)),
        T::SurfaceCanvas => Same(T::SurfaceBackground),
        T::SurfaceCanvasPattern => Same(T::SurfaceCanvas),
        T::SurfacePage => Same(T::SurfaceCanvas),
        T::SurfacePanel => Neutral(panel_step(mode)),
        T::SurfaceChrome => Same(T::SurfacePanel),
        T::SurfaceMenuBar | T::SurfaceOptionsBar | T::SurfaceToolBar | T::SurfaceStatusBar => Same(T::SurfaceChrome),
        T::SurfaceLane => Same(T::SurfaceSunken),
        // A step lighter than the panel in either mode, as a dialog's title strip stands apart from its body.
        T::SurfaceTitle => Same(T::SurfaceRaised),
        T::SurfaceRaised => Anchored(pick(4, 1)),
        T::SurfaceSunken => Anchored(1),
        T::SurfaceScreen => Fixed(Rgba::BLACK),
        // A filled tile rests on the theme's own hover fill, so the pointer adds only its edge.
        T::SurfaceControl => Same(T::StateHover),
        T::SurfacePrimary => Follows(T::AccentFill),
        // The rule `accent.fill_hover` and `accent.fill_pressed` take, on the primary fill and its text: unpinned,
        // the inputs and so the values are theirs.
        T::SurfacePrimaryHover => ShiftedFrom {
            base: T::SurfacePrimary,
            from: T::AccentIndicator,
            to: T::AccentIndicatorHover,
            away_from: T::TextOnPrimary,
            min: FILL_HOVER_MIN,
        },
        T::SurfacePrimaryPressed => ShiftedFrom {
            base: T::SurfacePrimary,
            from: T::AccentIndicator,
            to: T::AccentIndicatorPressed,
            away_from: T::TextOnPrimary,
            min: FILL_PRESSED_MIN,
        },
        T::SurfacePrimaryDisabled => DisabledSolid(T::SurfacePrimary),
        // Near white in both modes (dark: about 236/255), as macOS, GNOME and PhotoCraft knobs. A
        // knob face is not a background grey, so it stays on the curve.
        T::SurfaceKnob => Neutral(pick(12, 1)),
        // The opposite of the panel: a light card on a dark theme, a dark one on a light theme. Step 12 of the ramp
        // is the text colour's step, so the surface has the contrast text has in either mode.
        T::SurfaceInverse => Neutral(12),
        T::SurfaceScrim => Fixed(Rgba::BLACK.with_alpha(alpha(pickf(0.5, 0.35)))),
        T::SurfaceShadow => Fixed(Rgba::BLACK.with_alpha(pick(SHADOW_ALPHA.1, SHADOW_ALPHA.0) as u8)),
        T::TextNormal => Neutral(12),
        T::TextMuted => Neutral(11),
        T::TextFaint => Neutral(10),
        T::TextDisabled => Neutral(9),
        T::TextOnAccentIndicator => OnSolid(&[T::AccentIndicator]),
        T::TextOnAccentFill => Fixed(Rgba::WHITE),
        T::TextOnPicture => Fixed(Rgba::WHITE),
        T::TextOnPrimary => Follows(T::TextOnAccentFill),
        T::TextOnStatus => OnSolid(STATUS_SOLIDS),
        // `text.normal`'s step, so neutral selections look like the rest of the text.
        T::TextOnSelected => Neutral(12),
        // Step 1 is the far end of the ramp from the inverse surface's step 12 in either mode.
        T::TextOnInverse => Neutral(1),
        T::LineDivider => Anchored(6),
        T::LineBorder => Anchored(7),
        T::LineControlEdge => Anchored(8),
        T::LineButtonEdge => Same(T::TextMuted),
        // A light knob needs an outline on a light panel (PhotoCraft's `text_dim`); on a dark one
        // its face is the edge. The Pro themes pin PhotoCraft's dark ring.
        T::LineKnobEdge => {
            if dark {
                Fixed(Rgba::TRANSPARENT)
            } else {
                Same(T::TextMuted)
            }
        }
        // A picture's frame: the darkest step on the curve in dark mode, whatever panel the theme pins
        // (PhotoCraft's near-black thumbnail frame); the control edge's mid grey in light mode.
        T::LineFrame => {
            if dark {
                Neutral(1)
            } else {
                Same(T::LineControlEdge)
            }
        }
        // The contrast pass moves it to the non-text minimum on the control surfaces.
        T::LineMark => Neutral(8),
        // Two steps from the panel, whatever panel the theme pins: lighter in dark mode, darker in light mode, so a grip
        // is seen without standing out like an icon (photocraft#16406).
        T::LineGrip => Anchored(pick(5, 4)),
        T::LineFocus => Accent(9),
        // Half strength over whatever it stands on, as FilmCraft's ganged view outline.
        T::LineFocusWeak => Faded(T::LineFocus, 0x80),
        // No ring unless the theme draws one; a clear ring draws nothing.
        T::LineDefaultEdge => Fixed(Rgba::TRANSPARENT),
        T::AccentIndicator => Accent(9),
        T::AccentIndicatorHover => Accent(SOLID_HOVER),
        T::AccentIndicatorPressed => AccentMix { from: pressed_from, to: pressed_to, t: pressed_t },
        T::AccentFill => SolidFrom(T::AccentIndicator),
        T::AccentFillHover => ShiftedFrom {
            base: T::AccentFill,
            from: T::AccentIndicator,
            to: T::AccentIndicatorHover,
            away_from: T::TextOnAccentFill,
            min: FILL_HOVER_MIN,
        },
        T::AccentFillPressed => ShiftedFrom {
            base: T::AccentFill,
            from: T::AccentIndicator,
            to: T::AccentIndicatorPressed,
            away_from: T::TextOnAccentFill,
            min: FILL_PRESSED_MIN,
        },
        T::AccentSoft => Accent(pick(4, 3)),
        T::AccentBorder => Same(T::AccentIndicator),
        T::AccentText => Accent(11),
        T::AccentOnSoft => Same(T::AccentText),
        T::StatusGoodText => Status(Good, 11),
        T::StatusGoodOnNeutral => Same(T::StatusGoodText),
        T::StatusGoodSoft => Status(Good, 3),
        T::StatusGoodBorder => Status(Good, 7),
        T::StatusGoodSolid => Status(Good, 9),
        T::StatusGoodSolidHover => Status(Good, SOLID_HOVER),
        T::StatusGoodSolidPressed => pressed(Good),
        T::StatusWarnText => Status(Warn, 11),
        T::StatusWarnOnNeutral => Same(T::StatusWarnText),
        T::StatusWarnSoft => Status(Warn, 3),
        T::StatusWarnBorder => Status(Warn, 7),
        T::StatusWarnSolid => Status(Warn, 9),
        T::StatusWarnSolidHover => Status(Warn, SOLID_HOVER),
        T::StatusWarnSolidPressed => pressed(Warn),
        T::StatusBadText => Status(Bad, 11),
        T::StatusBadOnNeutral => Same(T::StatusBadText),
        T::StatusBadSoft => Status(Bad, 3),
        T::StatusBadBorder => Status(Bad, 7),
        T::StatusBadSolid => Status(Bad, 9),
        T::StatusBadSolidHover => Status(Bad, SOLID_HOVER),
        T::StatusBadSolidPressed => pressed(Bad),
        T::StatusInfoText => Status(Info, 11),
        T::StatusInfoOnNeutral => Same(T::StatusInfoText),
        T::StatusInfoSoft => Status(Info, 3),
        T::StatusInfoBorder => Status(Info, 7),
        T::StatusInfoSolid => Status(Info, 9),
        T::StatusInfoSolidHover => Status(Info, SOLID_HOVER),
        T::StatusInfoSolidPressed => pressed(Info),
        T::StateHover => Anchored(pick(4, 3)),
        T::StatePressed => StateVariant { base: T::StateHover, step: pick(5, 4) },
        // A selection is a state of its own, not a variant of hover.
        T::StateSelected => Anchored(pick(6, 5)),
        T::StateSelectedHover => StateVariant { base: T::StateSelected, step: pick(7, 6) },
        T::StateDisabledFill => Same(T::SurfacePanel),
        T::StateTextSelection => Faded(T::AccentIndicator, 0x46),
        T::StateTextSelectionInk => Same(T::TextNormal),
        T::StateMatch => Faded(T::DataYellow, 0x5a),
        T::StateMatchCurrent => Faded(T::StatusWarnSolid, 0x6e),
        T::StateStripe => Faded(T::StateHover, 0x40),
        T::OverlayStroke => Accent(9),
        T::OverlayCursor => Same(T::OverlayStroke),
        T::OverlayLine => Same(T::AccentIndicator),
        T::OverlayGhost => Same(T::OverlayLine),
        T::OverlayCaret => Same(T::OverlayStroke),
        T::OverlayHalo => Fixed(Rgba::BLACK.with_alpha(alpha(0.6))),
        T::OverlayHandleFill => Fixed(Rgba::WHITE),
        T::OverlayHandleStroke => Same(T::AccentIndicator),
        T::OverlayMarquee => Fixed(Rgba::WHITE),
        // Guides sit on the document, not the panel, so they keep one colour in both modes.
        T::OverlayGuide => Fixed(Rgba::rgb(0x4a, 0xff, 0xff)),
        // Drawn over the document, not the panel, so one colour in both modes (PhotoCraft's default).
        T::OverlayGrid => Fixed(Rgba::rgb(0x8c, 0x8c, 0x8c)),
        T::OverlayCheckerLight => Fixed(Rgba::rgb(0xfa, 0xfa, 0xfa)),
        T::OverlayCheckerDark => Fixed(Rgba::rgb(0xd6, 0xd6, 0xd6)),
        T::DataSeries0 => series(0),
        T::DataSeries1 => series(1),
        T::DataSeries2 => series(2),
        T::DataSeries3 => series(3),
        T::DataSeries4 => series(4),
        T::DataSeries5 => series(5),
        T::DataSeries6 => series(6),
        T::DataSeries7 => series(7),
        // PhotoCraft's histogram channel colours (`histogram_panel.rs:191`), the same in every theme and mode.
        T::DataRed => Fixed(Rgba::rgb(235, 30, 30)),
        T::DataGreen => Fixed(Rgba::rgb(30, 235, 30)),
        T::DataBlue => Fixed(Rgba::rgb(40, 40, 240)),
        T::DataLuma => Neutral(12),
        T::DataCyan => Fixed(Rgba::rgb(0, 200, 235)),
        T::DataMagenta => Fixed(Rgba::rgb(230, 0, 160)),
        T::DataYellow => Fixed(Rgba::rgb(240, 220, 0)),
        T::DataScope => Fixed(Rgba::rgb(0x28, 0x28, 0x28)),
        // A piano's keys keep their look in every mode: white keys at the knob's light step, black keys near the dark
        // end of the ramp in either mode, so the two read apart on any lane.
        T::DataKeyWhite => Neutral(pick(12, 1)),
        T::DataKeyBlack => Neutral(pick(3, 12)),
        T::DataPlayhead => Same(T::AccentIndicator),
        T::CaptionCloseHover => Fixed(Rgba::rgb(0xc4, 0x2b, 0x1c)),
        T::CaptionCloseText => Fixed(Rgba::WHITE),
        T::BevelLight => Lighting(BEVEL_LIT),
        // Windows 2000's 3DLIGHT is its face colour; a theme with a lighter one (Windows 98's) pins it.
        T::BevelMidlight => Same(T::SurfacePanel),
        T::BevelShadow => Lighting(-BEVEL_SHADED),
        T::BevelDark => Lighting(-BEVEL_DARK),
    }
}

/// A background in a contrast pair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Bg {
    /// A colour token.
    Token(ColorToken),
    /// `overlay.halo` composited over a fixed backdrop.
    HaloOver(Rgba),
}

/// A contrast requirement: each fg must reach the minimum on each bg.
#[derive(Clone, Copy, Debug)]
pub(super) struct PairRule {
    /// Foreground tokens.
    pub fgs: &'static [ColorToken],
    /// Backgrounds they appear on.
    pub bgs: &'static [Bg],
    /// Minimum ratio with standard contrast.
    pub standard: f64,
    /// Minimum ratio with high contrast.
    pub high: f64,
    /// The fg is white or black on solid fills; when neither reaches the minimum, the fills move.
    pub on_solid: bool,
}

const fn rule(fgs: &'static [ColorToken], bgs: &'static [Bg], standard: f64, high: f64) -> PairRule {
    PairRule { fgs, bgs, standard, high, on_solid: false }
}

/// WCAG AA text minimum. The large-text minimum (3:1) applies to 18.66 px semibold or 24 px
/// regular text; no type role is that large, so no rule uses it.
pub const TEXT_MIN: (f64, f64) = (4.5, 7.0);
/// WCAG non-text minimum (control boundaries, focus, indicators, overlays).
pub const NON_TEXT_MIN: (f64, f64) = (3.0, 4.5);
/// The cue of a selected or on state (a fill or an edge on what it sits on): required in high
/// contrast only. Standard contrast keeps the theme's own fills and has no minimum for it.
pub const STATE_CUE_MIN: (f64, f64) = (0.0, NON_TEXT_MIN.1);
/// The edge that identifies a control (a field's or button's border, a slider track, the active
/// row of a popup) against the surface it sits on: WCAG 1.4.11,
/// required in high contrast only. Standard contrast keeps the theme's own edges.
pub const CONTROL_EDGE_MIN: (f64, f64) = (0.0, 3.0);
/// Text of a disabled control: required in high contrast only, at the standard text minimum, so it can be read there
/// and still stands below enabled text.
pub const DISABLED_TEXT_MIN: (f64, f64) = (0.0, TEXT_MIN.0);

/// The bars a theme can colour one by one. Each is `surface.chrome` until the theme sets it, and every rule that lists
/// them lists the chrome too, so the contrast pass leaves out an unset bar: the chrome's pair covers it. Counting it again
/// would weigh the chrome five times where the pass compares how many pairs fail, which can move the colours of a theme
/// that sets no bar, and would report one failing pair five times.
pub(super) const BARS: [ColorToken; 4] = [T::SurfaceMenuBar, T::SurfaceOptionsBar, T::SurfaceToolBar, T::SurfaceStatusBar];

const TEXT_BGS: &[Bg] = &[
    Token(T::SurfaceBackground),
    Token(T::SurfacePanel),
    Token(T::SurfaceChrome),
    Token(T::SurfaceMenuBar),
    Token(T::SurfaceOptionsBar),
    Token(T::SurfaceToolBar),
    Token(T::SurfaceStatusBar),
    Token(T::SurfaceRaised),
    Token(T::SurfaceSunken),
    // A flat dialog's title strip: the title in `text.normal` stands on it.
    Token(T::SurfaceTitle),
    Token(T::SurfaceControl),
    Token(T::StateHover),
    Token(T::StatePressed),
];
/// Where disabled text stands: the surfaces and the disabled fill. The hover and pressed fills are left out, since a
/// disabled control takes neither.
const DISABLED_TEXT_BGS: &[Bg] = &[
    Token(T::SurfaceBackground),
    Token(T::SurfacePanel),
    Token(T::SurfaceChrome),
    Token(T::SurfaceMenuBar),
    Token(T::SurfaceOptionsBar),
    Token(T::SurfaceToolBar),
    Token(T::SurfaceStatusBar),
    Token(T::SurfaceRaised),
    Token(T::SurfaceSunken),
    Token(T::SurfaceTitle),
    Token(T::SurfaceControl),
    Token(T::StateDisabledFill),
];
const SELECTED_BGS: &[Bg] = &[Token(T::StateSelected), Token(T::StateSelectedHover)];
const CONTROL_BGS: &[Bg] = &[Token(T::SurfacePanel), Token(T::SurfaceRaised), Token(T::SurfaceSunken)];
/// The focus line also marks focus on the title bars and tab strips, which sit on the background.
const FOCUS_BGS: &[Bg] = &[
    Token(T::SurfaceBackground),
    Token(T::SurfacePanel),
    Token(T::SurfaceChrome),
    Token(T::SurfaceMenuBar),
    Token(T::SurfaceOptionsBar),
    Token(T::SurfaceToolBar),
    Token(T::SurfaceStatusBar),
    Token(T::SurfaceRaised),
    Token(T::SurfaceSunken),
];
/// Where a mark or a badge ring is drawn: control surfaces and the hover and pressed fills. The
/// selected fills are left out: no single colour reaches the minimum on both a light panel and
/// Classic's dark selection fill.
const MARK_BGS: &[Bg] = &[Token(T::SurfacePanel), Token(T::SurfaceRaised), Token(T::SurfaceSunken), Token(T::StateHover), Token(T::StatePressed)];
const HALO_BGS: &[Bg] = &[HaloOver(Rgba::BLACK), HaloOver(Rgba::WHITE)];
/// Where a panel's edge or a separator between panels is drawn: the window background and the panels and chrome it parts.
const PANEL_EDGE_BGS: &[Bg] = &[
    Token(T::SurfaceBackground),
    Token(T::SurfacePanel),
    Token(T::SurfaceChrome),
    Token(T::SurfaceMenuBar),
    Token(T::SurfaceOptionsBar),
    Token(T::SurfaceToolBar),
    Token(T::SurfaceStatusBar),
];

/// Fields and selects appear on the control surfaces, the chrome, and bars that hold controls.
const CONTROL_EDGE_BGS: &[Bg] = &[
    Token(T::SurfacePanel),
    Token(T::SurfaceRaised),
    Token(T::SurfaceSunken),
    Token(T::SurfaceChrome),
    Token(T::SurfaceMenuBar),
    Token(T::SurfaceOptionsBar),
    Token(T::SurfaceToolBar),
    Token(T::SurfaceStatusBar),
];

/// Every contrast pair, in the order the contrast pass fixes them: fills that serve as
/// backgrounds later (state fills, `accent.indicator`) come before the text drawn on them.
pub(super) const RULES: &[PairRule] = &[
    rule(&[T::LineFocus], FOCUS_BGS, NON_TEXT_MIN.0, NON_TEXT_MIN.1),
    rule(&[T::AccentIndicator], CONTROL_BGS, NON_TEXT_MIN.0, NON_TEXT_MIN.1),
    // The outline of a selected or on control is a state cue: Standard keeps PhotoCraft's translucent
    // one. Unpinned, it is the final `accent.indicator`.
    rule(&[T::AccentBorder], CONTROL_BGS, STATE_CUE_MIN.0, STATE_CUE_MIN.1),
    rule(&[T::LineMark], MARK_BGS, NON_TEXT_MIN.0, NON_TEXT_MIN.1),
    // The edges of panels and the lines between them are boundaries a user must find: high contrast draws them at the
    // boundary minimum on the surfaces they part, so the layout reads at a glance. Standard keeps the theme's own lines.
    rule(&[T::LineBorder, T::LineDivider], PANEL_EDGE_BGS, CONTROL_EDGE_MIN.0, CONTROL_EDGE_MIN.1),
    // Fields and selects get this edge minimum in High contrast. Control surfaces take priority when bars conflict.
    rule(&[T::LineControlEdge], CONTROL_EDGE_BGS, CONTROL_EDGE_MIN.0, CONTROL_EDGE_MIN.1),
    rule(&[T::LineControlEdge], CONTROL_BGS, CONTROL_EDGE_MIN.0, CONTROL_EDGE_MIN.1),
    rule(&[T::TextNormal, T::TextMuted, T::TextFaint], TEXT_BGS, TEXT_MIN.0, TEXT_MIN.1),
    // A canvas scroll bar's thumb is a boundary on its track: Standard keeps the theme's own greys.
    rule(&[T::TextFaint, T::TextMuted], &[Token(T::SurfaceChrome)], CONTROL_EDGE_MIN.0, CONTROL_EDGE_MIN.1),
    rule(&[T::TextOnSelected], SELECTED_BGS, TEXT_MIN.0, TEXT_MIN.1),
    rule(&[T::TextOnInverse], &[Token(T::SurfaceInverse)], TEXT_MIN.0, TEXT_MIN.1),
    rule(&[T::AccentText], CONTROL_BGS, TEXT_MIN.0, TEXT_MIN.1),
    // After `accent.text`, which it starts from.
    rule(&[T::AccentOnSoft], &[Token(T::AccentSoft)], TEXT_MIN.0, TEXT_MIN.1),
    // High contrast only: where the text reaches no further than white, the soft fill moves.
    PairRule { on_solid: true, ..rule(&[T::AccentOnSoft], &[Token(T::AccentSoft)], 0.0, TEXT_MIN.1) },
    rule(&[T::StatusGoodOnNeutral, T::StatusWarnOnNeutral, T::StatusBadOnNeutral, T::StatusInfoOnNeutral], TEXT_BGS, TEXT_MIN.0, TEXT_MIN.1),
    rule(&[T::StatusGoodText], &[Token(T::SurfacePanel), Token(T::SurfaceRaised), Token(T::StatusGoodSoft)], TEXT_MIN.0, TEXT_MIN.1),
    rule(&[T::StatusWarnText], &[Token(T::SurfacePanel), Token(T::SurfaceRaised), Token(T::StatusWarnSoft)], TEXT_MIN.0, TEXT_MIN.1),
    rule(&[T::StatusBadText], &[Token(T::SurfacePanel), Token(T::SurfaceRaised), Token(T::StatusBadSoft)], TEXT_MIN.0, TEXT_MIN.1),
    rule(&[T::StatusInfoText], &[Token(T::SurfacePanel), Token(T::SurfaceRaised), Token(T::StatusInfoSoft)], TEXT_MIN.0, TEXT_MIN.1),
    // The check, dash and dot marks are graphics, not text: the non-text minimum.
    PairRule {
        on_solid: true,
        ..rule(
            &[T::TextOnAccentIndicator],
            &[Token(T::AccentIndicator), Token(T::AccentIndicatorHover), Token(T::AccentIndicatorPressed)],
            NON_TEXT_MIN.0,
            NON_TEXT_MIN.1,
        )
    },
    // After every rule that moves `accent.indicator`, which `accent.fill` starts from.
    PairRule { on_solid: true, ..rule(&[T::TextOnAccentFill], &[Token(T::AccentFill)], TEXT_MIN.0, TEXT_MIN.1) },
    // After the rule on `accent.fill`, which the variants start from.
    PairRule { on_solid: true, ..rule(&[T::TextOnAccentFill], &[Token(T::AccentFillHover), Token(T::AccentFillPressed)], TEXT_MIN.0, TEXT_MIN.1) },
    // The primary pair after the fill pair it follows, in the same two steps, so a theme that sets no primary role
    // gets the fill pair's values.
    PairRule { on_solid: true, ..rule(&[T::TextOnPrimary], &[Token(T::SurfacePrimary)], TEXT_MIN.0, TEXT_MIN.1) },
    PairRule {
        on_solid: true,
        ..rule(&[T::TextOnPrimary], &[Token(T::SurfacePrimaryHover), Token(T::SurfacePrimaryPressed)], TEXT_MIN.0, TEXT_MIN.1)
    },
    PairRule {
        on_solid: true,
        ..rule(
            &[T::TextOnStatus],
            &[
                Token(T::StatusGoodSolid),
                Token(T::StatusGoodSolidHover),
                Token(T::StatusGoodSolidPressed),
                Token(T::StatusWarnSolid),
                Token(T::StatusWarnSolidHover),
                Token(T::StatusWarnSolidPressed),
                Token(T::StatusBadSolid),
                Token(T::StatusBadSolidHover),
                Token(T::StatusBadSolidPressed),
                Token(T::StatusInfoSolid),
                Token(T::StatusInfoSolidHover),
                Token(T::StatusInfoSolidPressed),
            ],
            TEXT_MIN.0,
            TEXT_MIN.1,
        )
    },
    rule(&[T::OverlayStroke, T::OverlayCursor, T::OverlayCaret], HALO_BGS, NON_TEXT_MIN.0, NON_TEXT_MIN.1),
    // A selected anchor is a handle filled with its outline colour: the outline on the fill is the
    // only mark of the selection. Standard keeps the accent PhotoCraft outlines its handles in.
    rule(&[T::OverlayHandleStroke], &[Token(T::OverlayHandleFill)], STATE_CUE_MIN.0, STATE_CUE_MIN.1),
    // A curve editor's curve and points in a channel colour, on its plot (`field.fill`, `surface.sunken`).
    // PhotoCraft's channel colours are the same in every theme, so Standard keeps them as they are.
    rule(
        &[T::DataRed, T::DataGreen, T::DataBlue, T::DataCyan, T::DataMagenta, T::DataYellow],
        &[Token(T::SurfaceSunken)],
        STATE_CUE_MIN.0,
        STATE_CUE_MIN.1,
    ),
    // Disabled text is exempt in WCAG, and Standard keeps the theme's own gray. High contrast holds it to the standard
    // text minimum, below the 7:1 of enabled text: the disabled state shows in the control's broken outline too. After
    // every rule that moves a surface, so it goes no further from its own gray than the final surfaces need.
    rule(&[T::TextDisabled], DISABLED_TEXT_BGS, DISABLED_TEXT_MIN.0, DISABLED_TEXT_MIN.1),
    // Guide and smart-guide colours have no pair: they are the user's choice, as in the apps'
    // preferences, and a bare line on an image can't promise a ratio. `overlay.line` neither, for
    // the same reason.
];

/// Scaled type sizes round to multiples of this, in points.
pub const TYPE_ROUNDING: f32 = 0.5;

/// The shadow of a floating window (`elevation.floating`): PhotoCraft's `window_shadow`
/// (`theme.rs:1036`), 10 points down with a 32 point blur, in `surface.shadow`'s alpha.
pub const WINDOW_SHADOW: Elevation = Elevation { offset: [0.0, 10.0], blur: 32.0, spread: 0.0, alpha: 0.0 };
/// The shadow of a popup, menu or dialog (`elevation.popup`): PhotoCraft's `popup_shadow` (`theme.rs:1037`), 6
/// points down with a 20 point blur. Its alpha is `surface.shadow`'s, like every cast shadow's.
pub const POPUP_SHADOW: Elevation = Elevation { offset: [0.0, 6.0], blur: 20.0, spread: 0.0, alpha: 0.0 };
/// The alpha of `surface.shadow` in light and dark mode (0..=255): PhotoCraft's Pro
/// `Tokens::shadow` (`theme.rs`), 50 in light and 150 in dark; themes pin their own.
pub const SHADOW_ALPHA: (usize, usize) = (50, 150);
/// The shadow of a knob on a track with a flat edge (`elevation.knob`): PhotoCraft's hard circle,
/// the knob's size grown by half a point, one point down, black at 90/255 in both modes
/// (`slider.rs:206-207`). egui rounds a shadow's spread to whole points.
pub const KNOB_SHADOW: Elevation = Elevation { offset: [0.0, 1.0], blur: 0.0, spread: 0.5, alpha: 90.0 / 255.0 };
/// Durations for hover feedback, opening and moving.
pub const MOTION_DURATIONS: (Duration, Duration, Duration) = (Duration::Fast, Duration::Normal, Duration::Normal);
/// Easing for every semantic motion.
pub const MOTION_EASING: Easing = Easing::Standard;

/// The alpha a menu row's label colour starts at before its text is derived against it
/// (PhotoCraft draws 0.3; 0.24 is the most that keeps `text.normal` at 4.5:1 on all its hues in
/// every built-in theme).
pub const MENU_TINT_ALPHA: f32 = 0.24;

/// Least contrast ratio (standard, high) between a list row's hover fill and the fills it sits
/// beside: the rest surface and the selected fill. The built-in hover steps are 1.1 to 1.4 away
/// from the panel; 1.12 is the least that still reads on a screen at normal brightness. A hover
/// step that is closer is moved away along OKLCH lightness.
pub const LIST_HOVER_MIN: (f64, f64) = (1.12, 1.12);

// Step 5 controls (S5C-F8).

/// Duration of a text caret's glide, in milliseconds (WordCraft's `caret_glide.rs`, measured from Word).
pub const MOTION_CARET_MS: u32 = 100;

/// Easing of a text caret's glide: Word's `cubic-bezier(0, 0, 0, 1)` (WordCraft's `caret_glide.rs`).
pub const MOTION_CARET_EASING: Easing = Easing::Enter;

/// Duration of a selection outline's glide, in milliseconds (GridCraft's `selection_glide.rs`).
pub const MOTION_OUTLINE_MS: u32 = 120;

/// Easing of a selection outline's glide. GridCraft's `ease_out` is `1 - (1 - t)^3` (0.875 at the
/// half way); `Standard` reaches 0.878 there and is the closest of the three curves.
pub const MOTION_OUTLINE_EASING: Easing = Easing::Standard;

/// Duration of a canvas view's zoom step, in milliseconds: the reference application's animated zoom step lands
/// 170-200 ms after its click or key, the same in and out (photocraft#18683).
pub const MOTION_ZOOM_STEP_MS: u32 = 185;

/// Easing of a canvas view's zoom step: it speeds up and stops at its zoom, as the reference application's step does
/// (photocraft#18683).
pub const MOTION_ZOOM_STEP_EASING: Easing = Easing::Accelerate;

/// How far switched content slides in, in points (WordCraft's ribbon `CONTENT_SWITCH_SLIDE`, 14 points).
pub const MOTION_SLIDE_PT: u32 = 14;
