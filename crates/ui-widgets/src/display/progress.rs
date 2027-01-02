//! `Progress`: a horizontal bar, filled by a fraction or moving a segment while the extent is unknown, thin or a control
//! high with its value text inside.

use crate::contract::{Access, Animate as _, Common, Component, Cx, MeasureCx, Meta as _, Numeric, PaintUi, Role, Styled as _, WordSetCx as _};
use crate::primitives::{PaintShape, TextRun, Wrap, steps};
use crate::style::{ComponentStyle, Flags, StyleColor, StyleCx, SurfaceKind, SurfaceLook, TextLook, TrackLook, TypeRole, grown, held, within};
use craft_behavior::{Flow, Metrics, Sense};
use craft_theme::variant::{Emphasis, Tone, disabled_solid};
use craft_theme::{Rgba, Stateful, Variant, contrast_ratio, ensure_contrast, extreme_ink, non_text_contrast_min, text_contrast_min};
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
    /// The bar's height: twice `size.groove`, or a control's height for a bar with its value text inside. In a place of a
    /// fixed height, as a thumb row's groove, the bar is at most as high as the place.
    pub thickness: f32,
    /// The bar's height by the tokens.
    #[style(closed = "it is what `thickness` starts from, which tells a bar an adjustment enlarged")]
    own_thickness: f32,
    /// The filled part: the solid fill of the variant's tone.
    pub fill: Stateful<StyleColor>,
    /// The corners of the filled part: `shape.radius.pill`, or `shape.radius.control` for a bar with its value text inside.
    pub radius: CornerRadius,
    /// The value text of a bar that shows one inside, over the unfilled part: the ink of the sunken surface.
    #[style(text)]
    pub text: TextLook,
    /// The colour of the same text over the filled part: the variant's text colour, moved to the text minimum on `fill`
    /// where it is below it.
    pub text_on_fill: Stateful<StyleColor>,
    /// The room between each end of the bar and the value text inside it: a control's padding at its ends.
    pub text_inset: f32,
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
///
/// [`value_inside`](Self::value_inside) gives the bar a text of its value, such as "5 / 12": the bar then stands a
/// control high with the corners of a control, and the text is centred in it. The text over the unfilled part is in
/// the ink of the track, and over the filled part in an ink that reaches the text minimum on the fill, so it reads on
/// both.
#[derive(Clone, crate::contract::Component)]
pub struct Progress {
    #[common]
    common: Common,
    amount: Amount,
    /// The text shown inside the bar.
    value_text: Option<String>,
    /// Whether the bar shows a text inside: what its height, corners and fill follow.
    #[style_key]
    value_inside: bool,
}

impl Progress {
    /// A bar `fraction` full, clamped to 0..=1; a fraction that is not a number counts as empty.
    pub fn new(fraction: f32) -> Self {
        Progress { common: Common::new(), amount: Amount::Fraction(fraction), value_text: None, value_inside: false }
    }

    /// A bar of unknown extent.
    pub fn indeterminate() -> Self {
        Progress { common: Common::new(), amount: Amount::Unknown, value_text: None, value_inside: false }
    }

    /// Shows `text` inside the bar, which then stands a control high: the value in the user's language, such as
    /// "5 / 12" or "40%". A screen reader speaks it as the bar's value in place of the percentage. A text longer than
    /// the bar is cut at its end.
    #[must_use]
    pub fn value_inside(mut self, text: impl Into<String>) -> Self {
        self.value_text = Some(text.into());
        self.value_inside = true;
        self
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

/// The fill of a bar with its value text inside, and the ink of that text on it. The fill is [`bar_fill`], and the ink the
/// variant's text colour, moved in each enabled state to the text minimum on the fill. On a fill of middling lightness no
/// ink reaches that minimum: there the ink is the white or black on the track's side of the fill, and the fill moves on
/// from it, so further from the track too.
fn fill_under_text(cx: &StyleCx<'_>) -> (Stateful<StyleColor>, Stateful<StyleColor>) {
    let (least, track) = (text_contrast_min(cx.contrast()), cx.tokens.color.surface.sunken);
    let (mut fill, mut ink) = (bar_fill(cx), cx.variant_look().text);
    let (fills, inks) = (&mut fill.off, &mut ink.off);
    for (ground, ink) in [(&mut fills.rest, &mut inks.rest), (&mut fills.hover, &mut inks.hover), (&mut fills.pressed, &mut inks.pressed)] {
        let under = Rgba::from(ground.egui());
        let mut on = ensure_contrast(Rgba::from(ink.egui()), under, least);
        if contrast_ratio(on, under) < least {
            // `on` is now the white or black that reads better on the fill. The one on the track's side is nearer the
            // track than the fill is.
            if contrast_ratio(on, track) > contrast_ratio(on, under) {
                on = extreme_ink([on]);
            }
            *ground = cx.color(ensure_contrast(under, on, least));
        }
        *ink = cx.color(on);
    }
    (fill, ink)
}

impl Component for Progress {
    const ROLE: Role = Role::PROGRESS_INDICATOR;
    const PARTS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = ProgressStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: ProgressStyleKey) -> ProgressStyle {
        let (shape, control) = (&cx.tokens.shape.radius, cx.control());
        // A bar with its text inside is a control high and has a control's corners, which leave the fill's end straight
        // behind the text.
        let (radius, thickness) =
            if key.value_inside { (shape.control, control.height) } else { (shape.pill, cx.tokens.size.groove * THICKNESS_IN_GROOVES) };
        let (fill, text_on_fill) = if key.value_inside { fill_under_text(cx) } else { (bar_fill(cx), cx.variant_look().text) };
        let radius = crate::style::UiTokens::corner(radius);
        let bar = bar_well(cx, radius);
        ProgressStyle {
            metrics: Metrics::new(),
            thickness,
            own_thickness: thickness,
            text: TextLook::new(TypeRole::Label, cx.text_on(&bar)).on(bar.fill.clone()),
            text_on_fill,
            text_inset: control.pad_x,
            bar,
            fill,
            radius,
            length: cx.tokens.size.length.track,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let text = self.value_text.as_deref().map_or(Vec2::ZERO, |text| {
            let size = cx.layout(&TextRun::new(text).look(&cx.style.text)).size();
            Vec2::new(size.x + 2.0 * cx.style.text_inset, size.y)
        });
        Vec2::new(cx.style.length.max(text.x), cx.style.thickness.max(text.y))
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
                let text = self.value_text.clone().unwrap_or_else(|| cx.format().percent(f64::from(fraction), 0));
                access.numeric(Numeric::new(f64::from(fraction), 0.0..=1.0).settable(false).text(text));
            }
            None => {
                let numeric = Numeric::empty(0.0..=1.0).settable(false);
                access.numeric(match &self.value_text {
                    Some(text) => numeric.text(text.as_str()),
                    None => numeric,
                });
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
            // The shortest fill of a thin bar is as long as the bar is thick; a bar a control high shows both corners of
            // its fill's start in less.
            Some(fraction) if fraction > 0.0 => {
                let least = if self.value_inside { thickness.min(2.0 * f32::from(cx.style.radius.nw.max(cx.style.radius.sw))) } else { thickness };
                vec![(0.0, fraction.max(least / width.max(1.0)).min(1.0))]
            }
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
        let filled: Vec<Rect> =
            spans.into_iter().map(|(from, to)| flow.span(from * width, (to - from) * width)).filter(|span| span.width() > 0.0).collect();
        for span in &filled {
            draw.fill(&PaintShape::Rect(*span, cx.style.radius), color);
        }
        let Some(text) = self.value_text.as_deref().filter(|text| !text.is_empty()) else { return };
        // The text is painted once in the track's ink, and once more in the fill's ink cut to each filled part, so a
        // letter the fill's end crosses is in either ink on its own ground.
        let room = inside.shrink2(Vec2::new(cx.style.text_inset.min(inside.width() / 2.0), 0.0));
        let run = |ink: &Stateful<StyleColor>| TextRun::new(text).look(&cx.style.text).color(cx.resolve(ink)).wrap(Wrap::Elide);
        let layout = draw.layout(&run(&cx.style.text.color), room.width());
        let at = room.center() - layout.size() / 2.0;
        draw.galley(at, &layout);
        let over = draw.layout(&run(&cx.style.text_on_fill), room.width());
        for span in filled {
            draw.clipped(span, |draw| draw.galley(at, &over));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
