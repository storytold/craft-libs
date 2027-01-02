//! What the small painters (rules, handles, colour markers, scroll bars, the reset mark, the auto-scroll mark) draw,
//! read from tokens.

use super::tokens::UiTokens;
use craft_theme::{Rgba, Stateful, contrast_ratio, ensure_contrast, non_text_contrast_min, over, relative_luminance};
use egui::Color32;

use super::look::{StyleColor, SurfaceKind};

#[doc(hidden)]
pub fn color(c: Rgba) -> Color32 {
    let [r, g, b, a] = c.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn style_color(c: Rgba) -> StyleColor {
    StyleColor(color(c))
}

/// The line a rule draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RuleLook {
    /// The colour.
    pub color: Color32,
    /// The width.
    pub width: RuleWidth,
}

/// The width of a rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum RuleWidth {
    /// One physical pixel at every scale.
    #[default]
    Hairline,
    /// A width in points, rounded to whole physical pixels and never thinner than one.
    Points(f32),
}

impl RuleWidth {
    /// The width in whole physical pixels on a display of `pixels_per_point`.
    pub fn pixels(self, pixels_per_point: f32) -> f32 {
        match self {
            RuleWidth::Hairline => 1.0,
            RuleWidth::Points(width) => (width * pixels_per_point).round().max(1.0),
        }
    }

    /// The width in points on a display of `pixels_per_point`.
    pub fn points(self, pixels_per_point: f32) -> f32 {
        self.pixels(pixels_per_point) / pixels_per_point.max(f32::EPSILON)
    }
}

/// Which rule a look is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RuleKind {
    /// A separator between neighbours: `line.divider`, `stroke.thin` wide.
    Divider,
    /// A menu separator adjusted to the theme's non-text contrast minimum.
    EmphasizedDivider,
    /// The edge of a surface or region: `line.border`, `stroke.thin` wide.
    Edge,
    /// A grid line: `overlay.grid`, one physical pixel wide.
    Grid,
    /// The insertion mark of a drop.
    DropMark,
}

pub(crate) fn rule_look(tokens: &UiTokens, kind: RuleKind) -> RuleLook {
    let c = &tokens.color;
    let thin = RuleWidth::Points(tokens.stroke.thin);
    match kind {
        RuleKind::Divider => RuleLook { color: color(c.line.divider), width: thin },
        RuleKind::EmphasizedDivider => {
            let ink = c.line.divider.with_alpha(u8::MAX);
            let minimum = craft_theme::non_text_contrast_min(tokens.contrast());
            RuleLook { color: color(craft_theme::ensure_contrast(ink, c.surface.panel, minimum)), width: thin }
        }
        RuleKind::Edge => RuleLook { color: color(c.line.border), width: thin },
        // A grid over the document stays finer than the chrome around it.
        RuleKind::Grid => RuleLook { color: color(c.overlay.grid), width: RuleWidth::Hairline },
        RuleKind::DropMark => RuleLook { color: color(c.accent.indicator), width: RuleWidth::Points(tokens.stroke.thick) },
    }
}

/// The one builder of the focus ring, read from `tokens`.
pub(crate) fn focus_look(tokens: &UiTokens) -> super::FocusLook {
    super::FocusLook::new(egui::Stroke::new(tokens.stroke.focus, style_color(tokens.color.line.focus).egui()), 0.0)
}

/// The look of the rules between the parts of a panel: the rule above a header
/// ([`HeaderRegion::rule_above`](crate::contract::HeaderRegion::rule_above)) and a `Divider`. In bars and menus both keep
/// `Theme`; an app gives a bar or a tool rail a look of its own with `Bar::rules` and `ToolRail::rules`. An app sets it
/// around a panel's body (`with_values`); a layer opened from there (a menu, a popover, a dialog) starts with `Theme`.
/// The colors come from the theme's panel, text and accent colors. With the high contrast setting
/// every look is `Theme`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum PanelRules {
    /// The theme's divider color, `line.divider`.
    #[default]
    Theme,
    /// A line that stands out from the panel without the accent: `text.normal` toned toward the panel, which is gray
    /// unless the theme tints them.
    Neutral,
    /// A line in the accent, toned toward the panel.
    Accent,
    /// A line in the accent that is strongest in its middle, with a soft glow above and below it. The glow takes no room
    /// of its own and stays within the gap the line stands in: a line with no gap beside it, such as the rule above a
    /// header under `SectionRhythm::Tight` or a `Divider` shown at a rect (`show_at`), has no glow. An upright line looks
    /// as with `Accent`.
    AccentGlow,
}

/// How far the glow of [`PanelRules::AccentGlow`] reaches above and below its line, in points.
pub const RULE_GLOW_REACH: f32 = 3.0;

/// The least contrast of a `PanelRules` line against the panel.
const PANEL_RULE_CONTRAST: f64 = 1.4;

/// The least contrast of a glow's ink against the panel.
const GLOW_INK_CONTRAST: f64 = 1.6;

/// The share of the ink in the middle of a glowing line, before the line is moved to [`PANEL_RULE_CONTRAST`].
const GLOW_LINE_SHARE: f32 = 0.8;

/// The line between two parts of a panel, and its glow.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PanelRuleLook {
    /// The plain line, used for every line that is not level even when a glow is set.
    pub line: RuleLook,
    /// The glow of a level line.
    pub glow: Option<RuleGlow>,
}

/// The colors of a glowing line.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RuleGlow {
    /// The accent, which the glow shows at a share that falls outward and toward the line's ends.
    pub ink: Color32,
    /// The line at its middle: the ink toned toward the panel, with the least contrast of a panel's rule. It fades into
    /// `panel` toward the line's ends.
    pub line: Color32,
    /// The panel under the line.
    pub panel: Color32,
}

/// The look `rules` gives the line between two parts of a panel.
pub fn panel_rule_look(tokens: &UiTokens, rules: PanelRules) -> PanelRuleLook {
    let c = &tokens.color;
    let panel = c.surface.panel;
    let glow = (rules == PanelRules::AccentGlow && tokens.contrast() != craft_theme::Contrast::High).then(|| {
        let ink = ensure_contrast(c.accent.indicator, panel, GLOW_INK_CONTRAST);
        RuleGlow { ink: color(ink), line: toned(ink, GLOW_LINE_SHARE, panel), panel: color(panel) }
    });
    PanelRuleLook { line: plain_rule_look(tokens, rules, panel), glow }
}

/// The look `rules` gives a line between two groups of a bar or a tool rail that stands on `surface`. It has no glow:
/// with [`PanelRules::AccentGlow`] it is the line of [`PanelRules::Accent`]. On a [`SurfaceKind::Scrim`], which shows
/// what is behind it, it is the theme's divider.
pub fn bar_rule_look(tokens: &UiTokens, rules: PanelRules, surface: SurfaceKind) -> RuleLook {
    if surface == SurfaceKind::Scrim {
        return rule_look(tokens, RuleKind::Divider);
    }
    let colors = &tokens.color;
    plain_rule_look(tokens, rules, surface.fill_token().map_or(colors.surface.panel, |token| colors.get(token)))
}

/// The line of `rules` on the color `ground`, without a glow.
fn plain_rule_look(tokens: &UiTokens, rules: PanelRules, ground: Rgba) -> RuleLook {
    let c = &tokens.color;
    let theme = rule_look(tokens, RuleKind::Divider);
    if tokens.contrast() == craft_theme::Contrast::High {
        return theme;
    }
    let dark = relative_luminance(ground) < relative_luminance(c.text.normal);
    let color = match rules {
        PanelRules::Theme => return theme,
        PanelRules::Neutral => toned(c.text.normal, if dark { 0.16 } else { 0.29 }, ground),
        PanelRules::Accent | PanelRules::AccentGlow => toned(c.accent.indicator, if dark { 0.36 } else { 0.55 }, ground),
    };
    RuleLook { color, ..theme }
}

/// `share` of `ink` over `ground`, with the least contrast of a panel's rule.
fn toned(ink: Rgba, share: f32, ground: Rgba) -> Color32 {
    let mixed = over(ink.with_alpha((share * 255.0).round() as u8), ground);
    color(ensure_contrast(mixed, ground, PANEL_RULE_CONTRAST))
}

/// Set by a bar or a tool rail for what it holds: the look the app gave its rules and the surface they stand on. `None`
/// where neither set a look: the rules are then the theme's in a bar and the scope's [`PanelRules`] elsewhere. A layer
/// or pane opened from the bar starts without it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[doc(hidden)]
pub struct BarRules(pub Option<(PanelRules, SurfaceKind)>);

impl BarRules {
    /// `rules` on `surface`, or nothing for [`PanelRules::Theme`].
    pub fn new(rules: PanelRules, surface: SurfaceKind) -> Self {
        BarRules((rules != PanelRules::Theme).then_some((rules, surface)))
    }

    /// The look of a rule in a scope that has this value, is `in_bar` (`InBar`) and has the look `panel` for the rules
    /// of its panel.
    pub fn look(self, tokens: &UiTokens, in_bar: bool, panel: PanelRules) -> PanelRuleLook {
        match self.0 {
            Some((rules, surface)) => PanelRuleLook { line: bar_rule_look(tokens, rules, surface), glow: None },
            None => panel_rule_look(tokens, if in_bar { PanelRules::Theme } else { panel }),
        }
    }
}

/// The line of a resize divider: a split handle between panes, a table column's edge.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ResizeLineLook {
    /// A line drawn at rest too: `line.border`, the accent under the pointer and while dragged.
    pub line: Stateful<StyleColor>,
    /// A line drawn only under the pointer and while dragged, in the accent: an edge something else draws at rest, or
    /// none does.
    pub edge: Stateful<StyleColor>,
    /// The width: thin at rest, thick under the pointer and while dragged.
    pub width: Stateful<f32>,
    /// The line while the keyboard resizes it: `line.focus`.
    pub focus: StyleColor,
    /// The line's width while the keyboard resizes it: thick.
    pub focus_width: f32,
}

/// The resize divider's line, read from `tokens`.
pub fn resize_line_look(tokens: &UiTokens) -> ResizeLineLook {
    let c = &tokens.color;
    let (rest, accent, clear) = (style_color(c.line.border), style_color(c.accent.indicator), style_color(Rgba::TRANSPARENT));
    let (thin, thick) = (tokens.stroke.thin, tokens.stroke.thick);
    ResizeLineLook {
        line: Stateful::new(rest).off(craft_theme::States::new(rest, accent, accent, rest)),
        edge: Stateful::new(clear).off(craft_theme::States::new(clear, accent, accent, clear)),
        width: Stateful::new(thin).off(craft_theme::States::new(thin, thick, thick, thin)),
        focus: style_color(c.line.focus),
        focus_width: thick,
    }
}

/// The outline of a handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum HandleShape {
    /// A square.
    #[default]
    Square,
    /// A circle.
    Circle,
    /// A square turned 45 degrees.
    Diamond,
}

/// A canvas handle's shape, fills and stroke.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct HandleLook {
    /// The side or diameter.
    pub side: f32,
    /// The fill per state; `Flags::SELECTED` opts into the attached handle's solid accent fill.
    pub fill: Stateful<StyleColor>,
    /// The stroke colour.
    pub stroke: StyleColor,
    /// The stroke width.
    pub stroke_width: f32,
    /// The outline of every handle drawn in this look. `None` keeps the one the component gives each point: a square
    /// corner, a round direction end. Two marks keep their own: the round ports of a graph node, whose look is no public
    /// field, and the cross at the start of a text on a path.
    pub shape: Option<HandleShape>,
}

pub(crate) fn handle_look(tokens: &UiTokens, hover: super::HandleHover) -> HandleLook {
    let c = &tokens.color;
    let rest = style_color(c.overlay.handle_fill);
    let (hovered, pressed) = match hover {
        super::HandleHover::Tint => (style_color(c.accent.indicator_hover), style_color(c.accent.indicator_pressed)),
        super::HandleHover::Plain => (rest, rest),
    };
    let fill = Stateful::new(rest)
        .off(craft_theme::States::new(rest, hovered, pressed, style_color(c.state.disabled_fill)))
        .when(craft_theme::Flags::SELECTED, style_color(c.accent.indicator));
    HandleLook { side: tokens.size.handle.md, fill, stroke: style_color(c.overlay.handle_stroke), stroke_width: tokens.stroke.thin, shape: None }
}

/// A colour marker: the mark on a colour field, wheel, disc or gradient line that shows where a colour sits. Its ring
/// and the halo just outside it make one of the two read on any colour.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MarkerLook {
    /// The radius of a marker, out to the inner edge of its ring.
    pub radius: f32,
    /// The radius of a large marker (a set's base colour).
    pub large: f32,
    /// The ring colour.
    pub ring: StyleColor,
    /// The ring colour of a selected marker.
    pub selected: StyleColor,
    /// The ring's width.
    pub ring_width: f32,
    /// The halo ring's colour, just outside the ring.
    pub halo: StyleColor,
    /// The halo ring's width.
    pub halo_width: f32,
    /// The fill under a translucent marked colour.
    pub backing: StyleColor,
}

pub(crate) fn marker_look(tokens: &UiTokens) -> MarkerLook {
    let (o, stroke, handle) = (&tokens.color.overlay, &tokens.stroke, &tokens.size.handle);
    MarkerLook {
        radius: handle.sm,
        large: handle.md,
        ring: style_color(o.handle_fill),
        selected: style_color(o.handle_stroke),
        ring_width: stroke.medium,
        halo: style_color(o.halo),
        halo_width: stroke.thin,
        backing: style_color(o.handle_fill),
    }
}

/// Which of the two scroll bar looks a bar has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScrollBarKind {
    /// The indicator of a scroll area, over the content at its edge. At rest the thumb is a thin dim line along the
    /// track's outer edge and the track is clear; under the pointer or while pressed the thumb takes the track's whole
    /// thickness over a tinted track.
    #[default]
    Floating,
    /// The bar beside a canvas view, always shown: the thumb has the track's whole thickness in every state, on a
    /// `surface.chrome` track, quiet at rest (`line.control_edge`).
    Docked,
}

/// A scroll bar's track and thumb, of a [`ScrollBarKind`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScrollBarLook {
    /// The track fill per state.
    pub track: Stateful<StyleColor>,
    /// The thumb fill per state.
    pub thumb: Stateful<StyleColor>,
    /// The bar's thickness: its track, the room content leaves for it, and its thumb at its widest.
    pub thickness: f32,
    /// The thumb's thickness per state: thin at rest along the track's outer edge, the bar's thickness under the
    /// pointer or while pressed.
    pub thumb_width: Stateful<f32>,
    /// The shortest the thumb gets along the bar.
    pub min_thumb: f32,
    /// The round grips at the thumb's ends when its ends zoom ([`ZoomEnds::Grips`](super::ZoomEnds)): their fill
    /// and ring, and the ring's width. `None` draws no grips.
    pub grips: Option<(StyleColor, StyleColor, f32)>,
}

impl ScrollBarLook {
    /// The room the bar takes across its length: its `thickness`, or 0 where that is negative or not finite.
    #[doc(hidden)]
    pub fn lane(&self) -> f32 {
        if self.thickness.is_finite() { self.thickness.max(0.0) } else { 0.0 }
    }

    /// This look with a round grip at each end of a thumb whose ends zoom, under [`ZoomEnds::Grips`](super::ZoomEnds).
    pub fn zoom_ends(mut self, tokens: &UiTokens, ends: super::ZoomEnds) -> Self {
        self.grips = None;
        if ends == super::ZoomEnds::Grips { self.with_grips(zoom_grips(tokens)) } else { self }
    }

    /// This look with `grips` at the thumb's ends. Each grip stands in a bar-thick end of the thumb, so a thumb with
    /// grips is at least two grips long and half a grip more: both ends show, with a part of the thumb between them that
    /// lights under the pointer.
    pub(crate) fn with_grips(mut self, grips: (StyleColor, StyleColor, f32)) -> Self {
        self.grips = Some(grips);
        self.min_thumb = self.min_thumb.max(2.5 * self.thickness);
        self
    }
}

/// The grips of [`ZoomEnds::Grips`](super::ZoomEnds::Grips): ringed in the text ink on the chrome's fill.
pub(crate) fn zoom_grips(tokens: &UiTokens) -> (StyleColor, StyleColor, f32) {
    (style_color(tokens.color.surface.chrome), style_color(tokens.color.text.normal), tokens.stroke.thick)
}

/// The shortest a scroll bar's thumb gets along the bar, whatever the bar's kind.
pub(crate) fn min_thumb(tokens: &UiTokens) -> f32 {
    tokens.size.handle.md * 2.0
}

/// The thickness of a scroll area's bar in the theme, which the grip of a table column's edge is as wide as.
pub(crate) fn scroll_bar_thickness(tokens: &UiTokens) -> f32 {
    tokens.size.handle.sm
}

/// A scroll area's bar: the floating look, at the app's `rest`. Its thickness is the same at either rest.
pub(crate) fn scroll_bar_look(tokens: &UiTokens, rest: super::ScrollBarRest) -> ScrollBarLook {
    let look = scroll_bar_look_of(tokens, ScrollBarKind::Floating);
    match rest {
        super::ScrollBarRest::Thin => look,
        super::ScrollBarRest::Solid => {
            ScrollBarLook { track: solid_track(tokens), thumb: solid_thumb(tokens), thumb_width: Stateful::new(look.thickness), ..look }
        }
    }
}

/// A bar of `kind` at the app's `rest` and `size`: under [`ScrollBarRest::Solid`](super::ScrollBarRest) a docked bar (a
/// timeline's zoom bar) has the track and thumb colours of a scroll area's bar, so the app's bars look alike.
pub(crate) fn scroll_bar_look_at(tokens: &UiTokens, kind: ScrollBarKind, rest: super::ScrollBarRest, size: super::ScrollBarSize) -> ScrollBarLook {
    let mut look = scroll_bar_look_of(tokens, kind);
    if (kind, size) == (ScrollBarKind::Docked, super::ScrollBarSize::Slim) {
        let thickness = (tokens.size.icon.sm + tokens.size.icon.md) / 2.0;
        look = ScrollBarLook { thickness, thumb_width: Stateful::new(thickness), ..look };
    }
    match (kind, rest) {
        (ScrollBarKind::Docked, super::ScrollBarRest::Solid) => ScrollBarLook { track: solid_track(tokens), thumb: solid_thumb(tokens), ..look },
        _ => look,
    }
}

/// The tinted track of a bar that always shows (`ScrollBarRest::Solid`): the hover fill in every state. Under the
/// pointer only the thumb lights; the track stays at rest.
fn solid_track(tokens: &UiTokens) -> Stateful<StyleColor> {
    Stateful::new(style_color(tokens.color.state.hover))
}

/// How much more a solid bar's thumb shows on its track under the pointer than at rest, and pressed than under the
/// pointer, as a factor of its contrast.
const THUMB_STEP: f64 = 1.2;

/// The thumb on a [`solid_track`] over a panel. At rest it is `line.control_edge`, moved in lightness until it reaches
/// the theme's non-text minimum: most themes have it close to the hover fill. Under the pointer it is `text.faint` and
/// pressed `text.muted`, where that shows a [`THUMB_STEP`] more than the state before on the same side of the track;
/// otherwise the state before, moved that far. In a theme with no room left on that side the move goes to the other
/// side, or stops at black or white.
fn solid_thumb(tokens: &UiTokens) -> Stateful<StyleColor> {
    let states = *tokens.solid_thumb.get_or_init(|| solid_thumb_states(tokens));
    Stateful::new(states.rest).off(states)
}

fn solid_thumb_states(tokens: &UiTokens) -> craft_theme::States<StyleColor> {
    let c = &tokens.color;
    let track = over(c.state.hover, c.surface.panel);
    let shows = |ink: Rgba| contrast_ratio(ink, track);
    let lighter = |ink: Rgba| relative_luminance(ink) > relative_luminance(track);
    let stronger = |before: Rgba, ink: Rgba| {
        let (ink, least) = (over(ink, track), shows(before) * THUMB_STEP);
        if lighter(ink) == lighter(before) && shows(ink) >= least { ink } else { ensure_contrast(before, track, least) }
    };

    let rest = ensure_contrast(over(c.line.control_edge, track), track, non_text_contrast_min(tokens.contrast()));
    let hover = stronger(rest, c.text.faint);
    let pressed = stronger(hover, c.text.muted);

    craft_theme::States::new(style_color(rest), style_color(hover), style_color(pressed), style_color(c.state.disabled_fill))
}

pub(crate) fn scroll_bar_look_of(tokens: &UiTokens, kind: ScrollBarKind) -> ScrollBarLook {
    let c = &tokens.color;
    let clear = style_color(Rgba::TRANSPARENT);
    let disabled = style_color(c.state.disabled_fill);
    let thumb = match kind {
        ScrollBarKind::Floating => Stateful::new(style_color(c.text.faint)).off(craft_theme::States::new(
            style_color(c.text.faint),
            style_color(c.text.muted),
            style_color(c.text.normal),
            disabled,
        )),
        ScrollBarKind::Docked => Stateful::new(style_color(c.line.control_edge)).off(craft_theme::States::new(
            style_color(c.line.control_edge),
            style_color(c.text.faint),
            style_color(c.text.muted),
            disabled,
        )),
    };
    let hover = style_color(c.state.hover);
    let (thickness, thin) = match kind {
        ScrollBarKind::Floating => (scroll_bar_thickness(tokens), tokens.stroke.thick),
        ScrollBarKind::Docked => (tokens.size.icon.md, tokens.size.icon.md),
    };
    let (track, rest) = match kind {
        ScrollBarKind::Floating => (Stateful::new(clear).off(craft_theme::States::new(clear, hover, hover, clear)), thin),
        ScrollBarKind::Docked => {
            let chrome = style_color(c.surface.chrome);
            (Stateful::new(chrome).off(craft_theme::States::new(chrome, hover, hover, chrome)), thickness)
        }
    };
    ScrollBarLook {
        track,
        thumb,
        thickness,
        thumb_width: Stateful::new(rest).off(craft_theme::States::new(rest, thickness, thickness, rest)),
        min_thumb: min_thumb(tokens),
        grips: None,
    }
}

/// The reset dot's colours and diameter.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ResetMarkLook {
    /// The dot colour, while the value differs from its reset value.
    pub color: StyleColor,
    /// The ring colour, while the value is at its reset value: the slot shows before anything changes.
    pub ring: StyleColor,
    /// The ring's line width.
    pub ring_width: f32,
    /// The dot diameter.
    pub diameter: f32,
}

/// The auto-scroll mark's colours and sizes: a ring on the panel fill, a dot and two arrowheads in text ink.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct AutoScrollMarkLook {
    /// The ring colour.
    pub ring: StyleColor,
    /// The fill inside the ring.
    pub fill: StyleColor,
    /// The ink of the dot and the arrowheads.
    pub ink: StyleColor,
    /// The ring's line width.
    pub ring_width: f32,
    /// The mark's diameter.
    pub diameter: f32,
}

/// The state layer: the theme's hover and press fills, clear at rest and while disabled. An opaque state fill takes
/// the place of the rest fill of a part without a surface of its own.
pub(crate) fn state_layer_look(tokens: &UiTokens) -> Stateful<StyleColor> {
    let (clear, state) = (style_color(Rgba::TRANSPARENT), &tokens.color.state);
    Stateful::new(clear).off(craft_theme::States::new(clear, style_color(state.hover), style_color(state.pressed), clear))
}

pub(crate) fn reset_mark_look(tokens: &UiTokens) -> ResetMarkLook {
    ResetMarkLook {
        color: style_color(tokens.color.accent.indicator),
        ring: style_color(tokens.color.text.disabled),
        ring_width: tokens.stroke.thin,
        diameter: tokens.size.handle.sm / 2.0,
    }
}

pub(crate) fn auto_scroll_mark_look(tokens: &UiTokens) -> AutoScrollMarkLook {
    let c = &tokens.color;
    AutoScrollMarkLook {
        ring: style_color(c.text.normal),
        fill: style_color(c.surface.panel),
        ink: style_color(c.text.normal),
        ring_width: tokens.stroke.thin,
        diameter: tokens.size.icon.lg,
    }
}

/// The colour of `ink` in `tokens`.
#[doc(hidden)]
pub fn ink_color(tokens: &UiTokens, ink: super::key::Ink) -> Color32 {
    let text = &tokens.color.text;
    color(match ink {
        super::key::Ink::OnPanel => text.normal,
        super::key::Ink::OnDark => text.on_picture,
        super::key::Ink::OnAccentFill => text.on_accent_fill,
        super::key::Ink::Accent => tokens.color.accent.text,
        super::key::Ink::Muted => text.muted,
        super::key::Ink::Tone(tone) => tone.ink(tokens),
    })
}

/// The colour of the scrim behind a modal layer in `env`: `surface.scrim`, nothing under
/// [`ModalBackdrop::Clear`](super::ModalBackdrop::Clear), or the black of a
/// [`ModalBackdrop::Shade`](super::ModalBackdrop::Shade).
pub(crate) fn scrim_color(env: &crate::runtime::env::Env) -> Color32 {
    match env.get::<super::ModalBackdrop>() {
        super::ModalBackdrop::Dim => color(env.tokens.color.surface.scrim),
        super::ModalBackdrop::Clear => Color32::TRANSPARENT,
        super::ModalBackdrop::Shade(alpha) => Color32::from_black_alpha(alpha),
    }
}
