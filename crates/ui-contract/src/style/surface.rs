//! What each surface kind looks like in a token set: fill, corners, edge and shadow.

use super::look::{PopupLook, SurfaceKind};
use super::tokens::UiTokens;
use craft_theme::variant::Tone;
use craft_theme::{Edge, Elevation, Rgba, Stroke as StrokeStep};
use egui::{Color32, CornerRadius, Shadow, Stroke};

/// What the band behind a header paints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BandFill {
    /// A surface's fill.
    Surface(SurfaceKind),
    /// A tone's tinted fill (`Tone::soft_fill`).
    Tone(Tone),
    /// No paint: the band only lays the header across the container's top edge, on the container's own surface (a
    /// dialog's flat title, whose close square sits in the corner).
    Clear,
}

/// A surface's edge, resolved from the theme's edge style.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum SurfaceEdge {
    /// Nothing around the fill.
    None,
    /// An outline inside the rect.
    Border(Stroke),
    /// A bevel of one or two rings inside the rect, each `width` wide, as Windows draws its 3D edges. Lighting does
    /// not mirror under right-to-left.
    #[non_exhaustive]
    Bevel {
        /// The ring along the rect's outline.
        outer: BevelRing,
        /// The ring inside `outer`; none for a thin, one-ring edge.
        inner: Option<BevelRing>,
        /// The width of each ring in points.
        width: f32,
    },
}

/// One ring of a bevel: `top_left` on the top and left sides, `bottom_right` on the bottom and right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BevelRing {
    /// The top and left sides.
    pub top_left: Color32,
    /// The bottom and right sides.
    pub bottom_right: Color32,
}

impl BevelRing {
    /// A ring with `top_left` on the top and left sides and `bottom_right` on the bottom and right.
    pub const fn new(top_left: Color32, bottom_right: Color32) -> Self {
        BevelRing { top_left, bottom_right }
    }
}

impl SurfaceEdge {
    /// How far the edge reaches into its rect at `pixels_per_point`, in points: where the surface's content starts.
    /// A bevel ring is whole physical pixels wide.
    pub fn thickness(&self, pixels_per_point: f32) -> f32 {
        match *self {
            SurfaceEdge::None => 0.0,
            SurfaceEdge::Border(stroke) => stroke.width,
            SurfaceEdge::Bevel { inner, width, .. } => ring_width(width, pixels_per_point) * if inner.is_some() { 2.0 } else { 1.0 },
        }
    }
}

/// A bevel ring's `width` at `pixels_per_point`: whole physical pixels, at least one.
pub(crate) fn ring_width(width: f32, pixels_per_point: f32) -> f32 {
    (width * pixels_per_point).round().max(1.0) / pixels_per_point
}

/// Everything a surface of one kind draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceStyle {
    /// The fill; a state fill replaces it.
    pub fill: Color32,
    /// The corner radii before `Corners` applies.
    pub radius: CornerRadius,
    /// The border or bevel.
    pub edge: SurfaceEdge,
    /// Drawn under the fill.
    pub shadow: Option<Shadow>,
}

impl SurfaceStyle {
    /// This look while disabled: opaque, the fill moved toward `panel` (the disabled fill) by `Opacity::DISABLED`, a
    /// line edge in `edge`, and no shadow. A bevel keeps its relief, as a disabled Windows control does.
    pub fn disabled(&self, panel: Color32, edge: Color32) -> SurfaceStyle {
        let edge = match self.edge {
            SurfaceEdge::Border(stroke) => SurfaceEdge::Border(Stroke::new(stroke.width, edge)),
            other => other,
        };
        SurfaceStyle { fill: craft_theme::Mix::mix(self.fill, panel, craft_theme::Opacity::DISABLED), edge, shadow: None, ..*self }
    }
}

impl craft_theme::Mix for SurfaceStyle {
    /// The fill blends; radius, edge and shadow switch to `to` from the halfway point.
    fn mix(self, to: SurfaceStyle, t: f32) -> SurfaceStyle {
        if t >= 0.5 {
            SurfaceStyle { fill: craft_theme::Mix::mix(self.fill, to.fill, t), ..to }
        } else {
            SurfaceStyle { fill: craft_theme::Mix::mix(self.fill, to.fill, t), ..self }
        }
    }
}

fn color(c: Rgba) -> Color32 {
    let [r, g, b, a] = c.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn shadow(e: Elevation) -> Option<Shadow> {
    let [x, y] = e.offset;
    let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    let shadow = Shadow {
        offset: [x.round().clamp(-128.0, 127.0) as i8, y.round().clamp(-128.0, 127.0) as i8],
        blur: byte(e.blur),
        spread: byte(e.spread),
        color: Color32::from_black_alpha(byte(e.alpha * 255.0)),
    };
    (shadow.color.a() > 0).then_some(shadow)
}

/// The colour a band behind a header paints: the surface's fill, or the tone's tinted fill; none for a clear band.
pub(crate) fn band_color(tokens: &UiTokens, fill: BandFill) -> Option<Color32> {
    match fill {
        BandFill::Surface(kind) => Some(surface_style(tokens, kind).fill),
        BandFill::Tone(tone) => Some(color(tone.soft_fill(tokens))),
        BandFill::Clear => None,
    }
}

/// How far the edge of an outlined box ([`StyleCx::outlined`](super::StyleCx::outlined)) goes from the theme's line to its text.
pub(crate) const OUTLINED_EDGE_INK: f32 = 0.5;
/// How much of the app's background an outlined box lays over the surface it stands on.
pub(crate) const OUTLINED_FILL: f32 = 0.5;

/// The opaque colour `share` of the way from `from` to `to`.
fn between(from: Rgba, to: Rgba, share: f32) -> Rgba {
    let mix = |at: usize| (f32::from(from.0[at]) + (f32::from(to.0[at]) - f32::from(from.0[at])) * share).round() as u8;
    Rgba([mix(0), mix(1), mix(2), u8::MAX])
}

/// How much of `surface.background` a hard shadow keeps, the rest black.
const HARD_SHADOW_SHARE: f32 = 0.45;

/// The colour of a popup's hard shadow: the background, darkened.
fn hard_shadow(tokens: &UiTokens) -> Color32 {
    let [red, green, blue, _] = tokens.color.surface.background.0.map(|value| (f32::from(value) * HARD_SHADOW_SHARE).round() as u8);
    Color32::from_rgb(red, green, blue)
}

/// The surface of a container of `kind` in `tokens`: a popup's under the app's `look`, every other kind's as the theme
/// draws it. A bevelled theme keeps its own popups.
pub(crate) fn container_style(tokens: &UiTokens, kind: SurfaceKind, look: PopupLook) -> SurfaceStyle {
    let style = surface_style(tokens, kind);
    if kind != SurfaceKind::Popup || !matches!(tokens.shape.edge, Edge::Flat) {
        return style;
    }
    let (colors, radius) = (&tokens.color, &tokens.shape.radius);
    let hard = |offset| Some(Shadow { offset, blur: 0, spread: 0, color: hard_shadow(tokens) });
    let (fill, edge, radius, shadow) = match look {
        PopupLook::Theme => return style,
        PopupLook::Card => (style.fill, colors.line.divider, radius.surface + tokens.space.pad.chip, style.shadow),
        PopupLook::Tool => (color(colors.surface.background), colors.line.control_edge, radius.window, hard([3, 4])),
        PopupLook::Picker => (style.fill, colors.line.control_edge, radius.window + 1.0, hard([2, 4])),
        PopupLook::Joined => {
            let fill = between(colors.surface.panel, colors.surface.background, OUTLINED_FILL);
            let edge = between(colors.line.control_edge, colors.text.normal, OUTLINED_EDGE_INK);
            (color(fill), edge, radius.control, style.shadow)
        }
    };
    let edge = SurfaceEdge::Border(Stroke::new(StrokeStep::W1.width(1.0), color(edge)));
    let mut radius = UiTokens::corner(radius);
    if look == PopupLook::Tool {
        // The menu hangs from its button as from a tab, so the corner under the button is square.
        radius.nw = 0;
    }
    SurfaceStyle { fill, edge, radius, shadow }
}

/// The look of `kind` in `tokens`.
pub(crate) fn surface_style(tokens: &UiTokens, kind: SurfaceKind) -> SurfaceStyle {
    use SurfaceKind as K;
    let c = &tokens.color;
    let r = &tokens.shape.radius;
    let fill = kind.fill_token().map_or(Rgba::TRANSPARENT, |token| c.get(token));
    let radius = match kind {
        K::Background | K::Canvas | K::Chrome | K::Scrim | K::Brand | K::ToolPalette => 0.0,
        K::Panel | K::Frame => r.panel,
        K::Raised | K::Pressed | K::Sunken | K::Well | K::Knob => r.control,
        K::Popup | K::Dialog => r.surface,
        K::Floating => r.window,
    };
    let shadow = match kind {
        K::Popup | K::Dialog => shadow(tokens.elevation.popup),
        K::Floating => shadow(tokens.elevation.floating),
        K::ToolPalette => shadow(Elevation::level(1)),
        K::Knob => shadow(tokens.elevation.knob),
        _ => None,
    };
    let edge = match tokens.shape.edge {
        Edge::Flat => {
            let stroke = |c: Rgba| SurfaceEdge::Border(Stroke::new(StrokeStep::W1.width(1.0), color(c)));
            match kind {
                K::Background | K::Canvas | K::Chrome | K::Panel | K::Scrim | K::Brand => SurfaceEdge::None,
                K::Raised | K::Popup | K::Dialog | K::Floating | K::ToolPalette | K::Frame => stroke(c.line.border),
                K::Sunken | K::Pressed | K::Well => stroke(c.line.control_edge),
                K::Knob => stroke(c.line.knob_edge),
            }
        }
        // Windows' four-tone edges (Wine's `uitools.c`), outer ring then inner, each top-left / bottom-right: a raised
        // control is EDGE_RAISED|BF_SOFT, a window EDGE_RAISED (its brightest ring 1 px in), a sunken well
        // EDGE_SUNKEN, a pressed control EDGE_SUNKEN|BF_SOFT, and an unfilled frame (a group box) EDGE_ETCHED.
        Edge::Bevel { light, midlight, shadow, dark, width } => {
            let ring = |top_left: Rgba, bottom_right: Rgba| BevelRing::new(color(top_left), color(bottom_right));
            let rings = match kind {
                K::Background | K::Canvas | K::Chrome | K::Panel | K::Scrim | K::Brand => None,
                K::Raised | K::Knob => Some((ring(light, dark), ring(midlight, shadow))),
                K::Popup | K::Dialog | K::Floating | K::ToolPalette => Some((ring(midlight, dark), ring(light, shadow))),
                K::Sunken | K::Well => Some((ring(shadow, light), ring(dark, midlight))),
                K::Pressed => Some((ring(dark, light), ring(shadow, midlight))),
                K::Frame => Some((ring(shadow, light), ring(light, shadow))),
            };
            rings.map_or(SurfaceEdge::None, |(outer, inner)| SurfaceEdge::Bevel { outer, inner: Some(inner), width })
        }
    };
    SurfaceStyle { fill: color(fill), radius: UiTokens::corner(radius), edge, shadow }
}
