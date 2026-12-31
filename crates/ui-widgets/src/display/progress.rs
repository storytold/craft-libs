//! `Progress`: a horizontal bar, filled by a fraction or moving a segment while the extent is unknown.

use crate::contract::{Access, Animate as _, Common, Component, Cx, MeasureCx, Meta as _, Numeric, PaintUi, Role, Styled as _, WordSetCx as _};
use crate::primitives::{PaintShape, steps};
use crate::style::{ComponentStyle, Flags, StyleColor, StyleCx, SurfaceKind, SurfaceLook, TrackLook, grown, held, within};
use craft_behavior::{Flow, Metrics, Sense};
use craft_theme::variant::{Emphasis, Tone, disabled_solid};
use craft_theme::{Rgba, Stateful, Variant, ensure_contrast, non_text_contrast_min};
use egui::{CornerRadius, Pos2, Rect, Response, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// Seconds for the unknown-extent segment to cross the track.
const SWEEP: f64 = 1.25;
/// The segment's length as a fraction of the track.
const SEGMENT: f32 = 0.3;
/// Where the still segment starts, as a fraction of the track.
const STILL_START: f32 = 0.3;
/// A bar's thickness in value-track grooves (`size.groove`).
const THICKNESS_IN_GROOVES: f32 = 2.0;
/// Dash and gap lengths of the still segment, in track heights.
const DASH: f32 = 2.0;
const DASH_GAP: f32 = 1.0;

/// The style of a progress bar.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[style(variants = [Variant::look(Emphasis::Solid, Tone::Accent), Variant::look(Emphasis::Solid, Tone::Good), Variant::look(Emphasis::Solid, Tone::Warn), Variant::DANGER])]
#[non_exhaustive]
pub struct ProgressStyle {
    /// Padding and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The track: a sunken surface, its edge the control edge on a flat theme.
    pub bar: SurfaceLook,
    /// The bar's height: twice `size.groove`. In a place of a fixed height, as a thumb row's groove, the bar is at most as
    /// high as the place.
    pub thickness: f32,
    /// The bar's height by the tokens.
    #[style(closed = "it is what `thickness` starts from, which tells a bar an adjustment enlarged")]
    own_thickness: f32,
    /// The filled part: the solid fill of the variant's tone.
    pub fill: Stateful<StyleColor>,
    /// The corners of the filled part: `shape.radius.pill`.
    pub radius: CornerRadius,
    /// The width the bar asks for: `size.length.track`.
    pub length: f32,
}

impl ProgressStyle {
    /// The height of a bar in `cx` where an app's adjustment makes it higher than the tokens do, else 0 ([`grown`]): a
    /// component that gives its bar a height of its own makes room by it.
    pub fn grown_height(cx: &StyleCx<'_>) -> f32 {
        if !cx.adjusts::<ProgressStyle>() {
            return 0.0;
        }
        let height = |style: &ProgressStyle| {
            let (padding, least) = (style.metrics.padding, style.metrics.min_size);
            (style.thickness + padding.top + padding.bottom).max(least.y)
        };
        let own = Progress::style(cx, Progress::new(0.0).style_key());
        let own_height = height(&own);
        grown(height(&cx.adjusted_style(own)), own_height)
    }
}

/// What a bar shows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Amount {
    Fraction(f32),
    Unknown,
}

/// A progress bar. The variant picks the fill's tone: accent by default, or a good, warning or danger fill. The fill grows from the reading start, so it mirrors under right-to-left, and is never shorter
/// than the bar is thick unless it is empty. While the extent is unknown a segment moves along the track; where
/// motion is off the segment stands still and is drawn as dashes, so it cannot be mistaken for a fill. AccessKit
/// reports a progress indicator with the fraction as its value, none while the extent is unknown.
#[derive(Clone, crate::contract::Component)]
pub struct Progress {
    #[common]
    common: Common,
    amount: Amount,
}

impl Progress {
    /// A bar `fraction` full, clamped to 0..=1; a fraction that is not a number counts as empty.
    pub fn new(fraction: f32) -> Self {
        Progress { common: Common::new(), amount: Amount::Fraction(fraction) }
    }

    /// A bar of unknown extent.
    pub fn indeterminate() -> Self {
        Progress { common: Common::new(), amount: Amount::Unknown }
    }

    /// `fraction` as drawn and reported: clamped to 0..=1, and 0 when it is not a number.
    pub fn clamped(fraction: f32) -> f32 {
        if fraction.is_nan() { 0.0 } else { fraction.clamp(0.0, 1.0) }
    }

    fn fraction(&self) -> Option<f32> {
        match self.amount {
            Amount::Fraction(fraction) => Some(Progress::clamped(fraction)),
            Amount::Unknown => None,
        }
    }
}

/// The still segment of an unknown extent, as dashes over a track `width` wide and `thickness` thick.
fn dashes(width: f32, thickness: f32) -> Vec<(f32, f32)> {
    let (dash, gap) = (DASH * thickness / width.max(1.0), DASH_GAP * thickness / width.max(1.0));
    let end = STILL_START + SEGMENT;
    steps(STILL_START, end, dash + gap).map(|at| (at, (at + dash).min(end))).collect()
}

/// The groove of a bar: two value-track grooves thick, its unfilled part the sunken colour. The well around it is
/// [`bar_well`].
pub fn bar_track(cx: &StyleCx<'_>) -> TrackLook {
    let colors = &cx.tokens.color;
    let mut track = cx.track();
    let sunken = cx.color(colors.surface.sunken);
    track.unfilled = Stateful::new(sunken);
    track.thickness = cx.tokens.size.groove * THICKNESS_IN_GROOVES;
    track
}

/// The well of a bar (a progress bar's track, a level meter's well): the sunken surface with `radius` corners, its edge
/// the control edge on a flat theme and the bevel on a bevelled one.
pub fn bar_well(cx: &StyleCx<'_>, radius: CornerRadius) -> SurfaceLook {
    let colors = &cx.tokens.color;
    let edge = cx.kind_edge(SurfaceKind::Sunken, Stateful::new(cx.color(colors.line.control_edge)));
    SurfaceLook::new(Stateful::new(cx.color(colors.surface.sunken)))
        .kind(SurfaceKind::Sunken)
        .radius(radius)
        .border(edge, cx.tokens.stroke.thin)
        .border_replaces_edge()
}

/// The fill of a bar against [`bar_track`]: the variant's solid fill, or for the accent tone the accent indicator, since
/// no text sits on it. Each enabled state is pushed to the non-text minimum on the well; disabled, the fill is dimmed as
/// a disabled solid fill dims, so the bar keeps its reading.
pub fn bar_fill(cx: &StyleCx<'_>) -> Stateful<StyleColor> {
    let well = cx.tokens.color.surface.sunken;
    let minimum = non_text_contrast_min(cx.contrast());
    let mut fill = cx.variant_look().fill;
    if matches!(cx.variant, Variant::Look { tone: Tone::Accent, .. }) {
        let colors = &cx.tokens.color;
        fill.off = cx.accent_indicator().off;
        fill.off.disabled = cx.color(disabled_solid(colors.accent.indicator, colors.state.disabled_fill));
    }
    let states = &mut fill.off;
    for ink in [&mut states.rest, &mut states.hover, &mut states.pressed] {
        *ink = cx.color(ensure_contrast(Rgba::from(ink.egui()), well, minimum));
    }
    fill
}

impl Component for Progress {
    const ROLE: Role = Role::PROGRESS_INDICATOR;
    const PARTS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = ProgressStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: ProgressStyleKey) -> ProgressStyle {
        let radius = crate::style::UiTokens::corner(cx.tokens.shape.radius.pill);
        ProgressStyle {
            metrics: Metrics::new(),
            bar: bar_well(cx, radius),
            thickness: cx.tokens.size.groove * THICKNESS_IN_GROOVES,
            own_thickness: cx.tokens.size.groove * THICKNESS_IN_GROOVES,
            fill: bar_fill(cx),
            radius,
            length: cx.tokens.size.length.track,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(cx.style.length, cx.style.thickness)
    }

    fn sense(&self) -> Sense {
        super::display_sense(&self.common, true)
    }

    fn flags(&self) -> Flags {
        if self.fraction().is_none() { Flags::BUSY } else { Flags::empty() }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        match self.fraction() {
            Some(fraction) => {
                let text = cx.format().percent(f64::from(fraction), 0);
                access.numeric(Numeric::new(f64::from(fraction), 0.0..=1.0).settable(false).text(text));
            }
            None => {
                access.numeric(Numeric::empty(0.0..=1.0).settable(false));
                access.busy(true);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (content, thickness) = (cx.content_rect, held(cx.style.thickness, cx.style.own_thickness, cx.content_rect.height()));
        // In a place too low for the padding the bar keeps inside the place.
        let (middle, spare) = (cx.rect.center().y, ((cx.rect.height() - thickness) / 2.0).max(0.0));
        let centre = Pos2::new(content.center().x, within(content.center().y, middle - spare, middle + spare));
        let track = Rect::from_center_size(centre, Vec2::new(content.width(), thickness));
        let draw = ui.draw();
        // The fill stays inside the well's edge, so it never covers the bevel or the outline.
        let inside = draw.surface_look(track, &cx.style.bar, cx.state());
        let (width, thickness) = (inside.width(), inside.height());
        let spans = match self.fraction() {
            Some(fraction) if fraction > 0.0 => vec![(0.0, fraction.max(thickness / width.max(1.0)).min(1.0))],
            Some(_) => Vec::new(),
            None => match cx.phase(SWEEP, None) {
                Some(phase) => {
                    let start = -SEGMENT + phase * (1.0 + SEGMENT);
                    vec![(start.max(0.0), (start + SEGMENT).min(1.0))]
                }
                None => dashes(width, thickness),
            },
        };
        let flow = Flow::new(inside, cx.flow.is_rtl());
        let color = cx.resolve(&cx.style.fill);
        for (from, to) in spans {
            let span = flow.span(from * width, (to - from) * width);
            if span.width() > 0.0 {
                draw.fill(&PaintShape::Rect(span, cx.style.radius), color);
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
