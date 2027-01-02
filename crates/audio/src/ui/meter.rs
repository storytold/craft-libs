//! Level meters: one bar over a dBFS range, and the bridge of several beside a dB scale.

use std::ops::RangeInclusive;
use std::sync::Arc;

use craft_behavior::{Axis, EditEvent, Metrics, Mixed, PartKey, Proposal, Sense};
use craft_theme::{
    Mix as _, Rgba, Stateful, Variant, contrast_ratio, non_text_contrast_min,
    variant::{Emphasis, Tone},
};
use craft_ui::contract::{Access, Bind, Common, Component, Cx, MeasureCx, Name, Numeric, PaintUi, PartsCx, Props, Role, Styled as _, WordSetCx as _};
use craft_ui::primitives::{HAlign, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, Ink, StyleColor, StyleCx, SurfaceLook, TrackLook, TypeRole, UiTokens};
use egui::{CornerRadius, Rect, Response, Vec2, pos2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

craft_ui::words! {
    /// The words of the level meter.
    pub struct MeterWords {
        /// The access name of the clip cell of a meter with a clip latch: a click clears the latch.
        clear_clip: "levelMeter.clearClip" = "Clear clip";
    }
}

/// The clip cell of a meter with a clip latch, keyed `<key>.clip`.
const CLIP: PartKey = PartKey::new("clip");

/// The track and semantic colours of a level meter.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LevelMeterStyle {
    /// Padding and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The bar's `thickness`, and in `unfilled` the colour of an unlit clip light and of the notches at the thresholds. A
    /// meter reads nothing else of it.
    pub track: TrackLook,
    /// The sunken well a bar stands in, as a progress bar's; in a bridge the bars stand in the bridge's.
    pub well: SurfaceLook,
    /// The bar below the warning threshold: the solid good tone, or the accent under [`MeterLook::Desk`]. The zone tones
    /// stand out against the well, in their rest looks in every enabled state, since a reading shows the same under the
    /// pointer as away from it.
    pub good: Stateful<StyleColor>,
    /// The bar from the warning threshold to the bad one: the solid warning tone, or `accent.text` under
    /// [`MeterLook::Desk`], whose zone shades up to it from `good`.
    pub warn: Stateful<StyleColor>,
    /// The bar past the bad threshold, a lit clip light, and the peak line past its danger level: the solid bad tone.
    pub bad: Stateful<StyleColor>,
    /// The thickness of the peak line and of the notches at the thresholds: `stroke.thin`.
    pub thin: f32,
    /// The app's meter look ([`MeterLook`]).
    #[style(closed = "other fields follow the look too; the app sets `MeterLook` at its root, which changes all of them")]
    look: MeterLook,
    /// The video and desk looks' good tone at the floor, from which the good zone shades up to `good`; an app changes the
    /// two together. The standard look does not read it.
    pub floor: Stateful<StyleColor>,
    /// The peak line below the danger peak: the warning tone, or `text.normal` under [`MeterLook::Desk`].
    pub peak: Stateful<StyleColor>,
}

/// How meters and meter bridges draw, app-wide. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum MeterLook {
    /// Flat zone tones; a bridge's well holds its bars inside a hairline edge, its scale beside it ticked to the bars,
    /// its names and readout values from the start edge.
    #[default]
    Standard,
    /// FilmCraft's, as production drew its Audio Meters: the good zone shading from a darker tone at the floor up to the
    /// good tone at the warning threshold; one edgeless well holding the bars and the scale, the bars a gap in from its
    /// edges; the scale's numbers small, faint and against the well's end with no ticks; the names centred under their
    /// bars; the readout across the bridge, its captions faint and its values in figures against its end.
    Video,
    /// Production's desk meter: one sunken well with a hairline edge holds every bar, the bars a hairline apart with no
    /// frames of their own, no scale ticks and no names; every zone shades from its floor tone up to the tone at the
    /// level, in steps.
    Desk,
}

/// Desk wells are passive recesses. Use the panel border (including its high-contrast
/// override) so the edge does not compete with the thin signal and peak indicators.
fn meter_well(cx: &StyleCx<'_>) -> SurfaceLook {
    let well = craft_ui::display::bar_well(cx, CornerRadius::ZERO);
    if cx.env::<MeterLook>() == MeterLook::Desk {
        well.border(Stateful::new(cx.color(cx.tokens.color.line.border)), cx.tokens.stroke.thin)
    } else {
        well
    }
}

/// A bar over a dBFS range (default −60…0) filled from its start, each stretch in its zone's tone, with a peak line and an
/// optional clip light at the bar's end. Thickness and groove come from `craft_ui::display::bar_track` and the well from `bar_well`, so this crate does no
/// token arithmetic; nothing carries between passes; the AccessKit role is `Role::METER`.
#[must_use = "show the meter"]
#[derive(Component, Props)]
pub struct LevelMeter<'a> {
    #[common]
    common: Common,
    level: f32,
    peak: Option<f32>,
    /// The dBFS range the bar covers.
    #[prop]
    range: RangeInclusive<f32>,
    /// The warning and bad thresholds.
    #[prop]
    zones: MeterZones,
    /// The peak from which the peak line shows the bad tone.
    #[prop]
    peak_danger: f32,
    /// The direction the bar fills along.
    #[prop]
    axis: Axis,
    /// The clip light: a cell at the bar's end, `Tone::Bad` once `peak >= threshold`, else the well's sunken fill.
    #[prop]
    clip_light: Option<f32>,
    /// The clip latch: when bound, the clip cell shows whether or not `clip_light` is set, lit while the latch is
    /// true, and a click on it sets the latch false.
    #[prop]
    clip_latch: Option<Bind<'a, bool>>,
    /// Whether the bar stands in a bridge's shared well, which draws the groove and edge behind every bar.
    in_well: bool,
    /// The bound clip latch as `update` left it this pass, which the clip cell shows.
    latched: bool,
}

impl Component for LevelMeter<'_> {
    const ROLE: Role = Role::METER;
    const PARTS: bool = true;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = LevelMeterStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: LevelMeterStyleKey) -> LevelMeterStyle {
        // A reading shows the same under the pointer as away from it: every enabled state takes the rest look.
        let fill = |tone| {
            let mut fill = craft_ui::display::bar_fill(&cx.with_variant(Variant::look(Emphasis::Solid, tone)));
            fill.off.hover = fill.off.rest;
            fill.off.pressed = fill.off.rest;
            fill
        };
        let look = cx.env::<MeterLook>();
        // The desk meter is the accent's: its low zone in the accent, its warning zone up to the accent's light text
        // tone, as production's desk drew it; its peak line in the normal ink.
        let desk = look == MeterLook::Desk;
        let good = fill(if desk { Tone::Accent } else { Tone::Good });
        let warn = if desk {
            let mut light = fill(Tone::Accent);
            let ink = cx.color(cx.tokens.color.accent.text);
            (light.off.rest, light.off.hover, light.off.pressed) = (ink, ink, ink);
            light
        } else {
            fill(Tone::Warn)
        };
        let peak = if desk { Stateful::new(cx.color(cx.tokens.color.text.normal)) } else { warn.clone() };
        let mut floor = good.clone();
        if matches!(look, MeterLook::Video | MeterLook::Desk) {
            // On a dark well the usual shadow can hide the bottom of the bar. Back off in the same
            // increments as the gradient, keeping the corrected green if no shade passes.
            let well = cx.tokens.color.surface.sunken;
            let minimum = non_text_contrast_min(cx.contrast());
            let shadow = cx.color(cx.tokens.color.surface.shadow.with_alpha(u8::MAX));
            let states = &mut floor.off;
            states.disabled = states.disabled.mix(shadow, SHADE_AT_FLOOR);
            for ink in [&mut states.rest, &mut states.hover, &mut states.pressed] {
                for step in (1..=SHADE_STEPS).rev() {
                    let shaded = ink.mix(shadow, SHADE_AT_FLOOR * step as f32 / SHADE_STEPS as f32);
                    if contrast_ratio(Rgba::from(shaded.egui()), well) >= minimum {
                        *ink = shaded;
                        break;
                    }
                }
            }
        }
        LevelMeterStyle {
            metrics: Metrics::new(),
            track: craft_ui::display::bar_track(cx),
            well: meter_well(cx),
            good,
            warn,
            bad: fill(Tone::Bad),
            thin: cx.tokens.stroke.thin,
            look,
            floor,
            peak,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if self.axis == Axis::X { Vec2::new(0.0, cx.style.track.thickness) } else { Vec2::new(cx.style.track.thickness, 0.0) }
    }

    fn fills(&self) -> Option<Axis> {
        Some(self.axis)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        // Only a bound latch makes the cell a target: a `clip_light` cell alone shows the peak and senses nothing.
        if self.clip_latch.is_none() {
            return;
        }
        let rtl = self.axis == Axis::X && cx.flow.is_rtl();
        if let Some((cell, _)) = self.clip_cell(cx.content_rect, rtl) {
            // The part takes focus as well as clicks: focus is its keyboard path (`check_parts`).
            cx.part(CLIP, cell).sense(Sense::CLICK | Sense::FOCUS).focusable();
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let range = f64::from(*self.range.start())..=f64::from(*self.range.end());
        if self.level.is_finite() {
            access.numeric(Numeric::new(f64::from(self.level), range).settable(false));
        } else {
            access.numeric(Numeric::empty(range).settable(false));
        }
        if self.clip_latch.is_some() {
            let node = access.node(CLIP, Role::BUTTON);
            node.name = Name::Text(cx.words::<MeterWords>().clear_clip.as_str().to_owned());
            node.automation_key("clip");
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(latch) = self.clip_latch.as_mut() else { return };
        let held = latch.reborrow().read(cx).and_then(|held| held.same().copied()).unwrap_or(false);
        // The activation is this pass's own: egui gives a frame's click to its first pass only, so a second pass in the
        // same frame finds none and writes nothing; the first pass's write already shows in the latch it reads.
        if held && cx.part_activated(CLIP).is_some() {
            let name: Arc<str> = Arc::from(cx.words::<MeterWords>().clear_clip.as_str());
            let _ = latch.reborrow().write(cx, &EditEvent::set(Mixed::Same(true), false, name, None));
            self.latched = false;
        } else {
            self.latched = held;
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let horizontal = self.axis == Axis::X;
        let rtl = horizontal && cx.flow.is_rtl();
        let draw = ui.draw();
        let mut bar = cx.content_rect;
        if let Some((cell, rest)) = self.clip_cell(cx.content_rect, rtl) {
            bar = rest;
            // A bound latch decides the cell; `clip_light` alone lights it while the peak reaches the threshold.
            let lit = if self.clip_latch.is_some() {
                self.latched
            } else {
                self.clip_light.is_some_and(|threshold| self.peak.is_some_and(|peak| peak >= threshold))
            };
            let color = if lit { cx.resolve(&cx.style.bad) } else { cx.resolve(&cx.style.track.unfilled) };
            draw.fill(&PaintShape::Rect(cell, CornerRadius::ZERO), color);
        }
        // The bars stay inside the well's edge; a bridge's bars come inside its shared well's edge already.
        if !self.in_well {
            bar = draw.surface_look(bar, &cx.style.well, cx.state());
        }
        let lo = *self.range.start();
        let hi = *self.range.end();
        let share = |value: f32| {
            if value.is_finite() && hi.is_finite() && lo.is_finite() && hi > lo { ((value - lo) / (hi - lo)).clamp(0.0, 1.0) } else { 0.0 }
        };
        let end = share(self.level);
        let warn = share(self.zones.warn).min(end);
        let bad = share(self.zones.bad).max(warn).min(end);
        let span = |a: f32, b: f32| {
            if horizontal {
                if rtl {
                    Rect::from_min_max(pos2(bar.max.x - b * bar.width(), bar.min.y), pos2(bar.max.x - a * bar.width(), bar.max.y))
                } else {
                    Rect::from_min_max(pos2(bar.min.x + a * bar.width(), bar.min.y), pos2(bar.min.x + b * bar.width(), bar.max.y))
                }
            } else {
                Rect::from_min_max(pos2(bar.min.x, bar.max.y - b * bar.height()), pos2(bar.max.x, bar.max.y - a * bar.height()))
            }
        };
        // Where each zone runs over the whole bar, filled or not: a shaded zone's tone follows its share of the zone.
        let warn_top = share(self.zones.warn);
        let bad_top = share(self.zones.bad).max(warn_top);
        for (zone, (a, b, color)) in [(0.0, warn, &cx.style.good), (warn, bad, &cx.style.warn), (bad, end, &cx.style.bad)].into_iter().enumerate() {
            if b <= a {
                continue;
            }
            let top = cx.resolve(color);
            // The zones that shade: the zone's extent and its floor tone. Video shades the good zone alone, from a darker
            // good tone; Desk shades every zone, the warn zone from the good tone and the bad zone from the warn tone.
            let shaded = match (cx.style.look, zone) {
                (MeterLook::Video | MeterLook::Desk, 0) => Some((0.0, warn_top, cx.resolve(&cx.style.floor))),
                (MeterLook::Desk, 1) => Some((warn_top, bad_top, cx.resolve(&cx.style.good))),
                (MeterLook::Desk, _) => Some((bad_top, 1.0, cx.resolve(&cx.style.warn))),
                (MeterLook::Standard | MeterLook::Video, _) => None,
            };
            if let Some((from_zone, to_zone, floor)) = shaded {
                // The zone shades in `SHADE_STEPS` strips over its whole extent, from its floor tone up to its own tone
                // at its top, filled up to `b`, so a partly filled zone ends in the tone its level reaches.
                let whole = (to_zone - from_zone).max(f32::EPSILON);
                let steps = (((b - from_zone) / whole * SHADE_STEPS as f32).ceil().max(1.0) as usize).min(SHADE_STEPS);
                for step in 0..steps {
                    let from = (from_zone + whole * step as f32 / SHADE_STEPS as f32).max(a);
                    let to = (from_zone + whole * (step + 1) as f32 / SHADE_STEPS as f32).min(b);
                    if to > from {
                        let ink = floor.mix(top, ((to - from_zone) / whole).clamp(0.0, 1.0));
                        draw.fill(&PaintShape::Rect(span(from, to), CornerRadius::ZERO), ink);
                    }
                }
            } else {
                draw.fill(&PaintShape::Rect(span(a, b), CornerRadius::ZERO), top);
            }
            // Adjacent hues can look alike. Notch the leading edge of each
            // reached threshold, deeper for danger. Leave the level and the
            // full-width peak line readable even in a narrow channel.
            if zone > 0 && a > 0.0 && cx.resolved.enabled {
                let length = if horizontal { bar.width() } else { bar.height() };
                if length > 0.0 {
                    let mut notch = span(a, (a + cx.style.thin / length).min(b));
                    let depth = zone as f32 / 3.0;
                    if horizontal {
                        notch.set_height(bar.height() * depth);
                    } else {
                        notch.set_width(bar.width() * depth);
                    }
                    draw.fill(&PaintShape::Rect(notch, CornerRadius::ZERO), cx.resolve(&cx.style.track.unfilled));
                }
            }
        }
        if let Some(peak) = self.peak.filter(|peak| peak.is_finite()) {
            let length = if horizontal { bar.width() } else { bar.height() };
            if length > 0.0 {
                let at = share(peak).max((cx.style.thin / length).min(1.0));
                let width = (cx.style.thin / length).min(at);
                let color = if peak > self.peak_danger { &cx.style.bad } else { &cx.style.peak };
                draw.fill(&PaintShape::Rect(span(at - width, at), CornerRadius::ZERO), cx.resolve(color));
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl LevelMeter<'_> {
    /// A meter named `label` at `level` dBFS.
    pub fn new(label: impl Into<Label>, level: f32) -> Self {
        let mut common = Common::new();
        common.label = label.into();
        Self {
            common,
            level,
            peak: None,
            range: -60.0..=0.0,
            zones: MeterZones::default(),
            peak_danger: -0.5,
            axis: Axis::Y,
            clip_light: None,
            clip_latch: None,
            in_well: false,
            latched: false,
        }
    }

    /// Sets the peak line, in dBFS.
    pub fn peak(mut self, peak: f32) -> Self {
        self.peak = Some(peak);
        self
    }

    /// The clip cell at the bar's end and the bar beside it, when the meter shows a clip light or a clip latch: a
    /// square of the bar's thickness, at the top of a vertical bar and the reading end of a horizontal one.
    fn clip_cell(&self, content: Rect, rtl: bool) -> Option<(Rect, Rect)> {
        if self.clip_light.is_none() && self.clip_latch.is_none() {
            return None;
        }
        let mut bar = content;
        let side = bar.width().min(bar.height());
        let cell = if self.axis == Axis::X {
            if rtl {
                let r = Rect::from_min_size(bar.min, Vec2::new(side, bar.height()));
                bar.min.x += side;
                r
            } else {
                let r = Rect::from_min_size(pos2(bar.max.x - side, bar.min.y), Vec2::new(side, bar.height()));
                bar.max.x -= side;
                r
            }
        } else {
            let r = Rect::from_min_size(bar.min, Vec2::new(bar.width(), side));
            bar.min.y += side;
            r
        };
        Some((cell, bar))
    }
}

/// The size of [`MeterLook::Video`]'s scale numbers and unit against the caption's, as production's small scale.
const SCALE_TEXT: f32 = 0.8;
/// The height of a figure against its type size: the least distance between two scale numbers that do not touch.
const FIGURE_HEIGHT: f32 = 0.95;
/// The size of [`MeterLook::Video`]'s readout captions against the caption's.
const READOUT_TEXT: f32 = 0.86;

/// How far toward the shadow's ink the good zone's floor shades in [`MeterLook::Video`].
const SHADE_AT_FLOOR: f32 = 0.28;
/// The steps the good zone shades in, from the floor to the warning threshold.
const SHADE_STEPS: usize = 32;

/// Zone thresholds in dB: from `warn` up the bar shows the warning tone, from `bad` up the bad tone.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MeterZones {
    /// Where the warning zone starts, in dB.
    pub warn: f32,
    /// Where the bad zone starts, in dB.
    pub bad: f32,
}

impl MeterZones {
    /// Zones starting at `warn` and `bad` dB.
    pub fn new(warn: f32, bad: f32) -> Self {
        Self { warn, bad }
    }
}

impl Default for MeterZones {
    /// −12 dB and −3 dB.
    fn default() -> Self {
        Self::new(-12.0, -3.0)
    }
}

/// Meters side by side with a dB scale (a step: the first of `steps` whose labels do not overlap), the names under them
/// when tall enough and an optional M/S/I/TP readout box. One `arrange(room, cx)`; nothing overlaps. Keys are
/// `<key>.channel.<name>`, `<key>.scale` and `<key>.loudness`.
// The gallery catalog lists every leaf of a family crate as a control, so MeterBridge shows among the controls although it
// is a composite; the catalog has no way yet to name a family crate's composites.
#[must_use = "show the bridge"]
#[derive(Component, Props)]
pub struct MeterBridge<'a> {
    #[common]
    common: Common,
    channels: &'a [ChannelLevel],
    /// The channel names under the bars, shown when the bridge is tall enough.
    #[prop]
    names: Vec<Label>,
    /// The dB scale beside the bars.
    #[prop]
    scale: Option<MeterScale>,
    /// The loudness readout box.
    #[prop]
    readout: Option<LoudnessReadout>,
    /// The clip light threshold of every bar.
    #[prop]
    clip_light: Option<f32>,
    /// The dBFS range the bars and the scale cover: the given range, else the scale's, else −60…0.
    #[prop]
    range: Option<RangeInclusive<f32>>,
    /// The bars' warn and bad thresholds.
    #[prop]
    zones: MeterZones,
}

/// The bridge's spacing, text and sunken well.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct MeterBridgeStyle {
    /// Padding and the least size; `gap` spaces the parts.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The `thickness` of a bar with room enough, and in `unfilled` the fill of the readout's box and of the video look's
    /// well. A bridge reads nothing else of it.
    pub track: TrackLook,
    /// The sunken well the bars stand in, as a progress bar's.
    pub well: SurfaceLook,
    /// The text.
    pub text: Stateful<StyleColor>,
    /// The integrated loudness in the readout: the accent ink.
    pub accent: Stateful<StyleColor>,
    /// The true peak in the readout once it passes its danger level: `status.bad.text`.
    pub bad: Stateful<StyleColor>,
    /// The gap between the bars, the scale and the readout, and round the readout's captions and values.
    pub gap: f32,
    /// The least gap between two bars of a narrow bridge, and the gap between them under [`MeterLook::Desk`]: `stroke.thin`.
    pub hairline: f32,
    /// The least thickness of a bar of a narrow bridge: `stroke.heavy`.
    pub thinnest: f32,
    /// The height of a line of the scale, of the channel names and of the readout: the caption role's line height.
    pub line: f32,
    /// A scale label's widths: the widest digit's, and the minus sign's.
    #[style(closed = "the text's own width, which the bridge keeps for it; a `TokenAdjust` of its type role changes both")]
    scale_digit: f32,
    /// The width of the minus sign in a scale label.
    #[style(closed = "the text's own width, which the bridge keeps for it; a `TokenAdjust` of its type role changes both")]
    scale_sign: f32,
    /// The width of the "dB" under the scale.
    #[style(closed = "the text's own width, which the bridge keeps for it; a `TokenAdjust` of its type role changes both")]
    unit_width: f32,
    /// The width of the readout's captions ("M", "S", "I", "TP"): the widest one's.
    #[style(closed = "the text's own width, which the bridge keeps for it; a `TokenAdjust` of its type role changes both")]
    label_width: f32,
    /// The width the readout keeps for a value without its unit ("−88.8").
    #[style(closed = "the text's own width, which the bridge keeps for it; a `TokenAdjust` of its type role changes both")]
    value_width: f32,
    /// The width the readout keeps for a value with its unit ("−88.8 dBTP"); a narrower bridge leaves the units out.
    #[style(closed = "the text's own width, which the bridge keeps for it; a `TokenAdjust` of its type role changes both")]
    units_width: f32,
    /// The least height for the bars and their names together at which the names show: five lines.
    pub feet_height: f32,
    /// The least height left above the readout at which the readout shows: eight lines.
    pub least_height: f32,
    /// The least height of the bars at which the scale shows: two lines.
    pub scale_height: f32,
    /// The app's meter look ([`MeterLook`]).
    #[style(closed = "other fields follow the look too; the app sets `MeterLook` at its root, which changes all of them")]
    look: MeterLook,
    /// The quieter ink of the video look's scale, names and captions: `text.faint`.
    pub faint: Stateful<StyleColor>,
    /// How far the video look's well reaches past its bars: the control gap.
    pub inset: f32,
    /// The size of the video look's scale numbers and readout values, against their role's. The bridge keeps room for
    /// text up to the role's own size.
    pub scale_text: f32,
    /// The size of the video look's readout captions, against the caption's, up to its own size.
    pub readout_text: f32,
    /// The caption role's size, which the video look's scale numbers are `scale_text` of.
    #[style(closed = "the numbers are set in the caption role; a `TokenAdjust` changes both")]
    caption_size: f32,
    /// The corners of the video look's readout box: the control radius.
    pub corner: CornerRadius,
}

impl MeterBridgeStyle {
    /// The height of the loudness readout: four lines, and a gap above and below them.
    fn readout_height(&self) -> f32 {
        self.line * 4.0 + self.gap * 2.0
    }

    /// The room across the readout besides its captions and values: a gap at its ends and between them.
    fn readout_padding(&self) -> f32 {
        self.gap * 3.0
    }

    /// The least distance between two of the video look's scale numbers: the height of their figures.
    fn scale_glyph(&self) -> f32 {
        self.caption_size * self.scale_text * FIGURE_HEIGHT
    }
}

struct Arrangement {
    /// The video look's one well round the bars and the scale.
    well: Option<Rect>,
    bars: Vec<Rect>,
    feet: Vec<Rect>,
    scale: Vec<(String, Rect)>,
    unit: Option<Rect>,
    readout: Option<(Rect, bool)>,
}

const SCALE: PartKey = PartKey::new("scale");
const LOUDNESS: PartKey = PartKey::new("loudness");

impl MeterBridge<'_> {
    /// The one range the bars and the scale cover: the given range, else the scale's, else −60…0.
    fn effective_range(&self) -> RangeInclusive<f32> {
        self.range.clone().or_else(|| self.scale.as_ref().map(|scale| scale.range.clone())).unwrap_or(-60.0..=0.0)
    }

    /// Whether the look shows a scale and names: the desk look shows neither.
    fn labelled(look: MeterLook) -> bool {
        match look {
            MeterLook::Standard | MeterLook::Video => true,
            MeterLook::Desk => false,
        }
    }

    /// The room the scale's labels take: its widest label, the end of its range further from zero, as production sized
    /// its scale column, so a narrow bridge keeps the scale while its labels fit. None in the desk look.
    fn scale_width(&self, style: &MeterBridgeStyle) -> f32 {
        if self.scale.is_none() || !Self::labelled(style.look) {
            return 0.0;
        }
        let label =
            |value: f32| format!("{value}").chars().map(|c| if c.is_ascii_digit() { style.scale_digit } else { style.scale_sign }).sum::<f32>();
        let range = self.effective_range();
        label(*range.start()).max(label(*range.end()))
    }

    // Each scale label is one line high. The first candidate step with enough space between centres fits.
    fn arrange(&self, room: Rect, style: &MeterBridgeStyle, rtl: bool) -> Arrangement {
        let video = style.look == MeterLook::Video;
        // The desk look keeps its bars a hairline apart in one edged well, with no scale and no names.
        let desk = style.look == MeterLook::Desk;
        let labelled = Self::labelled(style.look);
        let range = self.effective_range();
        let (lo, hi) = (*range.start(), *range.end());
        // The video look's well reaches `inset` past the bars and the scale; the standard look's is the bars' own.
        // A bridge too small for the inset gives it up, so its bars keep a share of the room.
        let inset = if video { style.inset.min(room.width().max(0.0) / 4.0) } else { 0.0 };
        let gap = style.gap;
        let line = style.line;
        let width = room.width().max(0.0);
        let height = room.height().max(0.0);
        let n = self.channels.len();
        // The video look's scale numbers are set small: their column and their lines shrink with them.
        let small = if video { style.scale_text } else { 1.0 };
        let label_width = self.scale_width(style) * small;
        let scale_line = line * small;
        // A narrow bridge keeps its scale and narrows its bars, down to a heavy stroke, and the gaps between them, down
        // to a hairline, before the scale goes: a surround strip's six bars stand beside their scale.
        let least_bars = n as f32 * style.thinnest.min(style.track.thickness);
        let min_bars = least_bars + n.saturating_sub(1) as f32 * style.hairline;
        let plain = style.label_width + style.value_width + style.readout_padding();
        let with_units = style.label_width + style.units_width + style.readout_padding();
        let read_height = style.readout_height();
        let readout = if self.readout.is_some() && height >= read_height + style.least_height && width >= plain {
            // The video look's readout runs across the bridge, its values against its end.
            let box_width = if video {
                width
            } else if width >= with_units {
                with_units
            } else {
                plain
            };
            Some((Rect::from_min_size(pos2(room.min.x, room.max.y - read_height), Vec2::new(box_width, read_height)), width >= with_units))
        } else {
            None
        };
        let bottom = readout.map_or(room.max.y, |(r, _)| (r.min.y - gap).max(room.min.y));
        let feet_height = if labelled && !self.names.is_empty() && bottom - room.min.y >= style.feet_height { line } else { 0.0 };
        let well_bottom = (bottom - feet_height).max(room.min.y);
        // The bars and the scale stand inside the well's inset; in the video look the bars' ends stand at least half a
        // line in, so the numbers centred on their levels, 0 dB on the bars' top, stay in the well.
        let ends = if video { inset.max(scale_line / 2.0).min((well_bottom - room.min.y).max(0.0) / 4.0) } else { 0.0 };
        let inner = Rect::from_min_max(
            pos2(room.min.x + inset, room.min.y + ends),
            pos2((room.max.x - inset).max(room.min.x + inset), (well_bottom - ends).max(room.min.y + ends)),
        );
        let bars_bottom = inner.max.y;
        let scale =
            self.scale.as_ref().filter(|_| labelled && lo.is_finite() && hi.is_finite() && hi > lo && inner.width() >= min_bars + gap + label_width);
        let available_height = (bars_bottom - inner.min.y).max(0.0);
        let step = scale.and_then(|scale| {
            scale.steps.iter().copied().find(|step| {
                step.is_finite()
                    && *step > 0.0
                    && if video {
                        // The video look's numbers stand centred on their levels, apart while their figures do not
                        // touch, as production's small scale thinned out.
                        available_height * *step / (hi - lo) >= style.scale_glyph()
                    } else {
                        (available_height - scale_line).max(0.0) * *step / (hi - lo) >= scale_line
                    }
                    && available_height >= style.scale_height
            })
        });
        let scale_width = if step.is_some() { label_width + gap } else { 0.0 };
        let scale_start = scale.is_some_and(|s| matches!(s.side, ScaleSide::Start)) != rtl;
        let (bars_left, bars_right) = if scale_start { (inner.min.x + scale_width, inner.max.x) } else { (inner.min.x, inner.max.x - scale_width) };
        // The gaps give way first: they narrow toward a hairline while the bars keep their least.
        let span = (bars_right - bars_left).max(0.0);
        let bar_gap = if n > 1 {
            let between = (n - 1) as f32;
            // The desk look's bars stand a hairline apart at every width.
            let widest = if desk { style.hairline } else { gap };
            widest.min(((span - least_bars) / between).max(style.hairline)).min(span / (2 * n - 1) as f32)
        } else {
            0.0
        };
        let bar_width = if n == 0 { 0.0 } else { ((bars_right - bars_left - bar_gap * n.saturating_sub(1) as f32) / n as f32).max(0.0) };
        let mut bars = Vec::with_capacity(n);
        let mut feet = Vec::with_capacity(n);
        for i in 0..n {
            let column = if rtl { n - 1 - i } else { i };
            let x = bars_left + column as f32 * (bar_width + bar_gap);
            bars.push(Rect::from_min_max(pos2(x, inner.min.y), pos2(x + bar_width, bars_bottom)));
            if feet_height > 0.0 {
                feet.push(Rect::from_min_max(pos2(x, well_bottom), pos2(x + bar_width, bottom)));
            }
        }
        let mut labels = Vec::new();
        if let Some(step) = step {
            let x = if scale_start { inner.min.x } else { bars_right + gap };
            // The video look's numbers end against the well's end, wherever the bars leave the column's start.
            let column = if video && !scale_start { (inner.max.x - x).max(label_width) } else { label_width };
            let mut value = hi;
            // Starting at the high end keeps 0 dB at the top even when the range is not a multiple of the step.
            for _ in 0..=((hi - lo) / step).ceil() as usize {
                if value < lo {
                    break;
                }
                // The video look centres each number on its level on the bars, kept inside the well; the standard look
                // spreads them so the first and last stand within the bars' height.
                let y = if video {
                    inner.min.y + (hi - value) / (hi - lo) * available_height
                } else {
                    inner.min.y + line / 2.0 + (hi - value) / (hi - lo) * (available_height - line)
                };
                if y + scale_line / 2.0 > if video { well_bottom } else { bars_bottom } {
                    break;
                }
                labels.push((format!("{value}"), Rect::from_min_size(pos2(x, y - scale_line / 2.0), Vec2::new(column, scale_line))));
                value -= step;
            }
        }
        let unit = if step.is_some() && feet_height > 0.0 {
            let x = if scale_start { inner.min.x } else { bars_right + gap };
            let column = if video && !scale_start { (inner.max.x - x).max(label_width) } else { label_width };
            Some(Rect::from_min_size(pos2(x, well_bottom), Vec2::new(column.max(style.unit_width), line)))
        } else {
            None
        };
        let well = (video && n > 0).then(|| Rect::from_min_max(room.min, pos2(room.max.x, well_bottom)));
        Arrangement { well, bars, feet, scale: labels, unit, readout }
    }
}

impl Component for MeterBridge<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = MeterBridgeStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: MeterBridgeStyleKey) -> MeterBridgeStyle {
        let control = cx.control();
        let look = cx.variant_look();
        // The video look's readout values are set in figures of one width.
        let value_role = match cx.env::<MeterLook>() {
            MeterLook::Video => TypeRole::Mono,
            MeterLook::Standard | MeterLook::Desk => TypeRole::Caption,
        };
        MeterBridgeStyle {
            metrics: Metrics::new(),
            track: craft_ui::display::bar_track(cx),
            well: meter_well(cx),
            text: look.text,
            accent: Stateful::new(cx.ink(Ink::Accent)),
            // The readout is text on the panel, so an over-limit value takes the bad tone's text colour, not the text
            // that reads on its solid fill.
            bad: Stateful::new(cx.color(cx.tokens.color.status.bad.text)),
            gap: control.gap,
            hairline: cx.tokens.stroke.thin,
            thinnest: cx.tokens.stroke.heavy,
            line: cx.tokens.typography.caption.line_height,
            // The widest of the ten digits: the face's digits are not all one width.
            scale_digit: ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"]
                .iter()
                .map(|digit| cx.text_width(TypeRole::Caption, digit))
                .fold(0.0, f32::max),
            scale_sign: cx.text_width(TypeRole::Caption, "-"),
            unit_width: cx.text_width(TypeRole::Caption, "dB"),
            label_width: cx.text_width(TypeRole::Caption, "TP"),
            value_width: cx.text_width(value_role, "−88.8"),
            units_width: cx.text_width(value_role, "−88.8 dBTP"),
            feet_height: cx.tokens.typography.caption.line_height * 5.0,
            least_height: cx.tokens.typography.caption.line_height * 8.0,
            scale_height: cx.tokens.typography.caption.line_height * 2.0,
            look: cx.env::<MeterLook>(),
            faint: Stateful::new(cx.color(cx.tokens.color.text.faint)),
            inset: control.gap,
            scale_text: SCALE_TEXT,
            readout_text: READOUT_TEXT,
            caption_size: cx.tokens.typography.caption.size,
            corner: UiTokens::corner(cx.tokens.shape.radius.control),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let n = self.channels.len() as f32;
        let labelled = Self::labelled(style.look);
        let scale = if self.scale.is_some() && labelled { self.scale_width(style) + style.gap } else { 0.0 };
        // At its least the bars stand a heavy stroke wide with hairline gaps, as `arrange` narrows them; offered less
        // room than its full bars take, the bridge takes the room, down to that least, so a row that holds it (a
        // surround strip's six bars beside a fader) keeps it, scale and all, inside the row.
        let least = n * style.thinnest.min(style.track.thickness) + (n - 1.0).max(0.0) * style.hairline;
        let (full, inset, ends) = match style.look {
            MeterLook::Standard => (n * (style.track.thickness + style.gap), 0.0, 0.0),
            MeterLook::Video => {
                (n * (style.track.thickness + style.gap), 2.0 * style.inset, 2.0 * style.inset.max(style.line * style.scale_text / 2.0))
            }
            // The desk look's bars stand a hairline apart.
            MeterLook::Desk => (n * style.track.thickness + (n - 1.0).max(0.0) * style.hairline, 0.0, 0.0),
        };
        let bars = match (cx.proposal, cx.room) {
            (Proposal::Min, _) => least,
            (_, Some(room)) => full.min(room - scale - inset).max(least),
            _ => full,
        };
        Vec2::new(
            bars + scale + inset,
            ends + if self.readout.is_some() { style.readout_height() + style.gap } else { 0.0 }
                + if self.names.is_empty() || !labelled { 0.0 } else { style.line },
        )
    }
    fn fills(&self) -> Option<Axis> {
        Some(Axis::Y)
    }
    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let parts = self.arrange(cx.content_rect, cx.style, cx.flow.is_rtl());
        if let Some(rect) = parts.scale.iter().map(|(_, r)| *r).reduce(|a, b| a.union(b)) {
            let node = access.node(SCALE, Role::LABEL);
            node.name = Name::Text(parts.scale.iter().map(|(text, _)| text.as_str()).collect::<Vec<_>>().join(" "));
            node.bounds(rect).automation_key("scale");
        }
        if let (Some(readout), Some((rect, units))) = (self.readout, parts.readout) {
            let node = access.node(LOUDNESS, Role::GROUP);
            node.name = Name::Text(readout_text(readout, units));
            node.bounds(rect).automation_key("loudness");
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let parts = self.arrange(cx.content_rect, cx.style, cx.flow.is_rtl());
        let range = self.effective_range();
        let video = cx.style.look == MeterLook::Video;
        // One sunken well holds every bar, as a mixer's meter bridge draws it; the bars stand in it without edges of
        // their own. The video look's well is edgeless and holds the scale too; the standard and desk looks' well is
        // the bars' own, inside a hairline edge.
        let edged = match cx.style.look {
            MeterLook::Video => None,
            MeterLook::Standard | MeterLook::Desk => parts.bars.iter().copied().reduce(|a, b| a.union(b)),
        };
        let mut inside = None;
        if let Some(well) = parts.well {
            ui.draw().fill(&PaintShape::Rect(well, CornerRadius::ZERO), cx.resolve(&cx.style.track.unfilled));
        } else if let Some(well) = edged {
            inside = Some(ui.draw().surface_look(well, &cx.style.well, cx.state()));
        }
        for (i, (channel, rect)) in self.channels.iter().zip(&parts.bars).enumerate() {
            // The bars stand inside the shared well's edge, so the outer ones never cover it.
            let rect = inside.map_or(*rect, |inside| rect.intersect(inside));
            let name = self.names.get(i).map(|n| cx.env.resolve(n).as_str().to_owned()).unwrap_or_else(|| i.to_string());
            let mut meter = LevelMeter::new(name.clone(), channel.level).range(range.clone()).zones(self.zones);
            if let Some(peak) = channel.peak {
                meter = meter.peak(peak);
            }
            // Each bar is a separate access node and hover target inside the bridge.
            if let Some(tip) = cx.resolved.tooltip {
                meter = meter.tooltip(tip.clone());
            }
            meter.in_well = true;
            if let Some(key) = cx.resolved.automation_key {
                meter = meter.automation_key(craft_ui::runtime::access::part_key(key, &format!("channel.{name}")));
            }
            if let Some(threshold) = self.clip_light {
                meter = meter.clip_light(threshold);
            }
            ui.child(("meter", i), rect, meter);
        }
        let draw = ui.draw();
        let color = cx.resolve(&cx.style.text);
        // The video look's scale, names, unit and captions stand back in the faint ink.
        let quiet = if video { cx.resolve(&cx.style.faint) } else { color };
        for (text, rect) in &parts.scale {
            if video {
                let run = TextRun::new(text.as_str()).role(TypeRole::Caption).size_scale(cx.style.scale_text).align(HAlign::End).color(quiet);
                draw.text(*rect, &run.elide());
                continue;
            }
            draw.text(*rect, &TextRun::new(text.as_str()).role(TypeRole::Caption).color(color).elide());
            if let (Some(first), Some(last)) = (parts.bars.first(), parts.bars.last()) {
                let left = first.min.x.min(last.min.x);
                let right = first.max.x.max(last.max.x);
                let (a, b) = if rect.max.x <= left { (rect.max.x, left) } else { (right, rect.min.x) };
                if b > a {
                    draw.stroke(&PaintShape::Path(vec![pos2(a, rect.center().y), pos2(b, rect.center().y)]), StrokeWidth::Thin, color);
                }
            }
        }
        if let Some(rect) = parts.unit {
            let run = TextRun::new("dB").role(TypeRole::Caption).color(quiet);
            draw.text(rect, &if video { run.size_scale(cx.style.scale_text).align(HAlign::End) } else { run });
        }
        // The names stand under their bars all together or not at all: a row missing some (a surround bridge's LFE, Ls
        // and Rs under narrow bars) would name the wrong channels to a glance.
        let names: Vec<_> = self
            .names
            .iter()
            .zip(&parts.feet)
            .map(|(name, rect)| {
                let run = TextRun::new(cx.env.resolve(name).as_str().to_owned()).role(TypeRole::Caption).color(quiet);
                (if video { run.align(HAlign::Center) } else { run }, *rect)
            })
            .collect();
        if names.iter().all(|(run, rect)| draw.layout(run, f32::INFINITY).size().x <= rect.width()) {
            for (run, rect) in &names {
                draw.text(*rect, run);
            }
        }
        if let (Some(readout), Some((rect, units))) = (self.readout, parts.readout) {
            let corner = if video { cx.style.corner } else { CornerRadius::ZERO };
            draw.fill(&PaintShape::Rect(rect, corner), cx.resolve(&cx.style.track.unfilled));
            for (i, (row, value)) in readout_rows(readout, units).into_iter().enumerate() {
                let y = rect.min.y + cx.style.gap + i as f32 * cx.style.line;
                let left = Rect::from_min_size(pos2(rect.min.x + cx.style.gap, y), Vec2::new(cx.style.label_width, cx.style.line));
                let right = Rect::from_min_max(pos2(left.max.x + cx.style.gap, y), pos2(rect.max.x - cx.style.gap, y + cx.style.line));
                let label = TextRun::new(row.label()).role(TypeRole::Caption).color(quiet);
                draw.text(left, &if video { label.size_scale(cx.style.readout_text) } else { label });
                let ink = match row {
                    ReadoutRow::Integrated => cx.resolve(&cx.style.accent),
                    ReadoutRow::TruePeak if readout.true_peak > readout.true_peak_danger => cx.resolve(&cx.style.bad),
                    _ => color,
                };
                // The video look sets the values in figures of one width against the box's end, so they line up.
                let run = if video {
                    TextRun::new(value).role(TypeRole::Mono).size_scale(cx.style.scale_text).align(HAlign::End)
                } else {
                    TextRun::new(value).role(TypeRole::Caption)
                };
                draw.text(right, &run.color(ink).elide());
            }
        }
    }
    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[derive(Clone, Copy)]
enum ReadoutRow {
    Momentary,
    ShortTerm,
    Integrated,
    TruePeak,
}

impl ReadoutRow {
    fn label(self) -> &'static str {
        match self {
            Self::Momentary => "M",
            Self::ShortTerm => "S",
            Self::Integrated => "I",
            Self::TruePeak => "TP",
        }
    }
}

fn readout_rows(readout: LoudnessReadout, units: bool) -> [(ReadoutRow, String); 4] {
    let value = |v: f64, unit: &str| {
        let value = if v.is_finite() { format!("{v:.1}") } else { "—".to_owned() };
        if units { format!("{value} {unit}") } else { value }
    };
    [
        (ReadoutRow::Momentary, value(readout.momentary, "LUFS")),
        (ReadoutRow::ShortTerm, value(readout.short_term, "LUFS")),
        (ReadoutRow::Integrated, value(readout.integrated, "LUFS")),
        (ReadoutRow::TruePeak, value(readout.true_peak, "dBTP")),
    ]
}

fn readout_text(readout: LoudnessReadout, units: bool) -> String {
    readout_rows(readout, units).into_iter().map(|(label, value)| format!("{} {value}", label.label())).collect::<Vec<_>>().join(" ")
}

impl<'a> MeterBridge<'a> {
    /// A bridge over `channels`.
    pub fn new(label: impl Into<Label>, channels: &'a [ChannelLevel]) -> Self {
        let mut common = Common::new();
        common.label = label.into();
        Self { common, channels, names: Vec::new(), scale: None, readout: None, clip_light: None, range: None, zones: MeterZones::default() }
    }
}

/// The level and peak of one channel, in dBFS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChannelLevel {
    /// The level.
    pub level: f32,
    /// The held peak; `None` draws no peak line.
    pub peak: Option<f32>,
}

/// The dB scale beside a bridge.
#[derive(Clone, Debug, PartialEq)]
pub struct MeterScale {
    /// The dB range the scale covers.
    pub range: RangeInclusive<f32>,
    /// The label steps, in dB; the scale takes the first whose labels do not overlap.
    pub steps: &'static [f32],
    /// The side of the bridge the scale is on.
    pub side: ScaleSide,
}

/// Which side of the bars a scale is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScaleSide {
    /// At the start of the reading direction.
    Start,
    /// At its end.
    End,
}

/// The loudness box of a bridge: momentary, short-term and integrated loudness, and true peak.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoudnessReadout {
    /// Momentary loudness.
    pub momentary: f64,
    /// Short-term loudness.
    pub short_term: f64,
    /// Integrated loudness.
    pub integrated: f64,
    /// True peak.
    pub true_peak: f64,
    /// The true peak from which the readout shows the bad tone.
    pub true_peak_danger: f64,
}
