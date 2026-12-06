//! Level meters: one bar over a dBFS range, and the bridge of several beside a dB scale.

use std::ops::RangeInclusive;

use craft_behavior::{Axis, Metrics, PartKey, Proposal, Sense};
use craft_theme::{
    Stateful, Variant,
    variant::{Emphasis, Tone},
};
use craft_ui::contract::{Access, Common, Component, Cx, MeasureCx, Name, Numeric, PaintUi, Props, Role, Styled as _};
use craft_ui::primitives::{PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, Ink, StyleColor, StyleCx, TrackLook, TypeRole};
use egui::{CornerRadius, Rect, Response, Vec2, pos2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The track and semantic colours of a level meter.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LevelMeterStyle {
    #[style(metrics)]
    metrics: Metrics,
    track: TrackLook,
    good: Stateful<StyleColor>,
    warn: Stateful<StyleColor>,
    bad: Stateful<StyleColor>,
    thin: f32,
}

/// A bar over a dBFS range (default −60…0) filled from its start, each stretch in its zone's tone, with a peak line and an
/// optional clip light at the bar's end. Thickness and well come from `craft_ui::display::bar_track`, so this crate does no
/// token arithmetic; nothing carries between passes; the AccessKit role is `Role::METER`.
#[must_use = "show the meter"]
#[derive(Component, Props)]
pub struct LevelMeter {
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
    /// Whether the bar stands in a bridge's shared well, which draws the groove and edge behind every bar.
    in_well: bool,
}

impl Component for LevelMeter {
    const ROLE: Role = Role::METER;
    const PARTS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = LevelMeterStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: LevelMeterStyleKey) -> LevelMeterStyle {
        let fill = |tone| cx.with_variant(Variant::look(Emphasis::Solid, tone)).variant_look().fill;
        LevelMeterStyle {
            metrics: Metrics::new(),
            track: craft_ui::display::bar_track(cx),
            good: fill(Tone::Good),
            warn: fill(Tone::Warn),
            bad: fill(Tone::Bad),
            thin: cx.tokens.stroke.thin,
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

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        let range = f64::from(*self.range.start())..=f64::from(*self.range.end());
        if self.level.is_finite() {
            access.numeric(Numeric::new(f64::from(self.level), range));
        } else {
            access.numeric(Numeric::empty(range));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let mut bar = cx.content_rect;
        let horizontal = self.axis == Axis::X;
        let rtl = horizontal && cx.flow.is_rtl();
        let draw = ui.draw();
        if let Some(threshold) = self.clip_light {
            let side = if horizontal { bar.height().min(bar.width()) } else { bar.width().min(bar.height()) };
            let cell = if horizontal {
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
            let color =
                if self.peak.is_some_and(|peak| peak >= threshold) { cx.resolve(&cx.style.bad) } else { cx.resolve(&cx.style.track.unfilled) };
            draw.fill(&PaintShape::Rect(cell, CornerRadius::ZERO), color);
        }
        if !self.in_well {
            let outline = PaintShape::Rect(bar, CornerRadius::ZERO);
            draw.fill(&outline, cx.resolve(&cx.style.track.unfilled));
            draw.stroke(&outline, StrokeWidth::Thin, cx.resolve(&cx.style.track.edge));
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
        for (a, b, color) in [(0.0, warn, &cx.style.good), (warn, bad, &cx.style.warn), (bad, end, &cx.style.bad)] {
            if b > a {
                draw.fill(&PaintShape::Rect(span(a, b), CornerRadius::ZERO), cx.resolve(color));
            }
        }
        if let Some(peak) = self.peak.filter(|peak| peak.is_finite()) {
            let length = if horizontal { bar.width() } else { bar.height() };
            if length > 0.0 {
                let at = share(peak).max((cx.style.thin / length).min(1.0));
                let width = (cx.style.thin / length).min(at);
                let color = if peak > self.peak_danger { &cx.style.bad } else { &cx.style.warn };
                draw.fill(&PaintShape::Rect(span(at - width, at), CornerRadius::ZERO), cx.resolve(color));
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl LevelMeter {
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
            in_well: false,
        }
    }

    /// Sets the peak line, in dBFS.
    pub fn peak(mut self, peak: f32) -> Self {
        self.peak = Some(peak);
        self
    }
}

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
}

/// The bridge's spacing, text and sunken well.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct MeterBridgeStyle {
    #[style(metrics)]
    metrics: Metrics,
    track: TrackLook,
    text: Stateful<StyleColor>,
    accent: Stateful<StyleColor>,
    bad: Stateful<StyleColor>,
    gap: f32,
    /// The least gap between two bars of a narrow bridge: `stroke.thin`.
    hairline: f32,
    /// The least thickness of a bar of a narrow bridge: `stroke.heavy`.
    thinnest: f32,
    line: f32,
    /// A scale label's widths: the widest digit's, and the minus sign's.
    scale_digit: f32,
    scale_sign: f32,
    /// The width of the "dB" under the scale.
    unit_width: f32,
    label_width: f32,
    value_width: f32,
    units_width: f32,
    readout_height: f32,
    feet_height: f32,
    least_height: f32,
    scale_height: f32,
    readout_padding: f32,
}

struct Arrangement {
    bars: Vec<Rect>,
    feet: Vec<Rect>,
    scale: Vec<(String, Rect)>,
    unit: Option<Rect>,
    readout: Option<(Rect, bool)>,
}

const SCALE: PartKey = PartKey::new("scale");
const LOUDNESS: PartKey = PartKey::new("loudness");

impl MeterBridge<'_> {
    /// The room the scale's labels take: its widest label, the end of its range further from zero, as production sized
    /// its scale column, so a narrow bridge keeps the scale while its labels fit.
    fn scale_width(&self, style: &MeterBridgeStyle) -> f32 {
        let label =
            |value: f32| format!("{value}").chars().map(|c| if c.is_ascii_digit() { style.scale_digit } else { style.scale_sign }).sum::<f32>();
        self.scale.as_ref().map_or(0.0, |scale| label(*scale.range.start()).max(label(*scale.range.end())))
    }

    // Each scale label is one line high. The first candidate step with enough space between centres fits.
    fn arrange(&self, room: Rect, style: &MeterBridgeStyle, rtl: bool) -> Arrangement {
        let gap = style.gap;
        let line = style.line;
        let width = room.width().max(0.0);
        let height = room.height().max(0.0);
        let n = self.channels.len();
        let label_width = self.scale_width(style);
        // A narrow bridge keeps its scale and narrows its bars, down to a heavy stroke, and the gaps between them, down
        // to a hairline, before the scale goes: a surround strip's six bars stand beside their scale.
        let least_bars = n as f32 * style.thinnest.min(style.track.thickness);
        let min_bars = least_bars + n.saturating_sub(1) as f32 * style.hairline;
        let plain = style.label_width + style.value_width + style.readout_padding;
        let with_units = style.label_width + style.units_width + style.readout_padding;
        let read_height = style.readout_height;
        let readout = if self.readout.is_some() && height >= read_height + style.least_height && width >= plain {
            Some((
                Rect::from_min_size(
                    pos2(room.min.x, room.max.y - read_height),
                    Vec2::new(if width >= with_units { with_units } else { plain }, read_height),
                ),
                width >= with_units,
            ))
        } else {
            None
        };
        let bottom = readout.map_or(room.max.y, |(r, _)| (r.min.y - gap).max(room.min.y));
        let feet_height = if !self.names.is_empty() && bottom - room.min.y >= style.feet_height { line } else { 0.0 };
        let bars_bottom = (bottom - feet_height).max(room.min.y);
        let scale = self.scale.as_ref().filter(|scale| {
            scale.range.start().is_finite()
                && scale.range.end().is_finite()
                && scale.range.end() > scale.range.start()
                && width >= min_bars + gap + label_width
        });
        let available_height = (bars_bottom - room.min.y).max(0.0);
        let step = scale.and_then(|scale| {
            scale.steps.iter().copied().find(|step| {
                step.is_finite()
                    && *step > 0.0
                    && (available_height - line).max(0.0) * *step / (scale.range.end() - scale.range.start()) >= line
                    && available_height >= style.scale_height
            })
        });
        let scale_width = if step.is_some() { label_width + gap } else { 0.0 };
        let scale_start = scale.is_some_and(|s| matches!(s.side, ScaleSide::Start)) != rtl;
        let (bars_left, bars_right) = if scale_start { (room.min.x + scale_width, room.max.x) } else { (room.min.x, room.max.x - scale_width) };
        // The gaps give way first: they narrow toward a hairline while the bars keep their least.
        let span = (bars_right - bars_left).max(0.0);
        let bar_gap = if n > 1 {
            let between = (n - 1) as f32;
            gap.min(((span - least_bars) / between).max(style.hairline)).min(span / (2 * n - 1) as f32)
        } else {
            0.0
        };
        let bar_width = if n == 0 { 0.0 } else { ((bars_right - bars_left - bar_gap * n.saturating_sub(1) as f32) / n as f32).max(0.0) };
        let mut bars = Vec::with_capacity(n);
        let mut feet = Vec::with_capacity(n);
        for i in 0..n {
            let column = if rtl { n - 1 - i } else { i };
            let x = bars_left + column as f32 * (bar_width + bar_gap);
            bars.push(Rect::from_min_max(pos2(x, room.min.y), pos2(x + bar_width, bars_bottom)));
            if feet_height > 0.0 {
                feet.push(Rect::from_min_max(pos2(x, bars_bottom), pos2(x + bar_width, bottom)));
            }
        }
        let mut labels = Vec::new();
        if let (Some(scale), Some(step)) = (scale, step) {
            let lo = *scale.range.start();
            let hi = *scale.range.end();
            let x = if scale_start { room.min.x } else { bars_right + gap };
            let mut value = hi;
            // Starting at the high end keeps 0 dB at the top even when the range is not a multiple of the step.
            while value >= lo {
                let y = room.min.y + line / 2.0 + (hi - value) / (hi - lo) * (available_height - line);
                if y + line / 2.0 > bars_bottom {
                    break;
                }
                labels.push((format!("{value}"), Rect::from_min_size(pos2(x, y - line / 2.0), Vec2::new(label_width, line))));
                value -= step;
            }
        }
        let unit = if step.is_some() && feet_height > 0.0 {
            let x = if scale_start { room.min.x } else { bars_right + gap };
            Some(Rect::from_min_size(pos2(x, bars_bottom), Vec2::new(label_width.max(style.unit_width), line)))
        } else {
            None
        };
        Arrangement { bars, feet, scale: labels, unit, readout }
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
        MeterBridgeStyle {
            metrics: Metrics::new(),
            track: craft_ui::display::bar_track(cx),
            text: look.text,
            accent: Stateful::new(cx.ink(Ink::Accent)),
            // The readout is text on the panel, so an over-limit value takes the bad tone's text colour, not the text
            // that reads on its solid fill.
            bad: Stateful::new(cx.color(cx.tokens.color.status.bad.fg)),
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
            value_width: cx.text_width(TypeRole::Caption, "−88.8"),
            units_width: cx.text_width(TypeRole::Caption, "−88.8 dBTP"),
            readout_height: cx.tokens.typography.caption.line_height * 4.0 + control.gap * 2.0,
            feet_height: cx.tokens.typography.caption.line_height * 5.0,
            least_height: cx.tokens.typography.caption.line_height * 8.0,
            scale_height: cx.tokens.typography.caption.line_height * 2.0,
            readout_padding: control.gap * 3.0,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let n = self.channels.len() as f32;
        let scale = if self.scale.is_some() { self.scale_width(style) + style.gap } else { 0.0 };
        // At its least the bars stand a heavy stroke wide with hairline gaps, as `arrange` narrows them; offered less
        // room than its full bars take, the bridge takes the room, down to that least, so a row that holds it (a
        // surround strip's six bars beside a fader) keeps it, scale and all, inside the row.
        let least = n * style.thinnest.min(style.track.thickness) + (n - 1.0).max(0.0) * style.hairline;
        let full = n * (style.track.thickness + style.gap);
        let bars = match (cx.proposal, cx.room) {
            (Proposal::Min, _) => least,
            (_, Some(room)) => full.min(room - scale).max(least),
            _ => full,
        };
        Vec2::new(
            bars + scale,
            if self.readout.is_some() { style.readout_height + style.gap } else { 0.0 } + if self.names.is_empty() { 0.0 } else { style.line },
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
        let range = self.scale.as_ref().map_or(-60.0..=0.0, |s| s.range.clone());
        // One sunken well holds every bar, as a mixer's meter bridge draws it; the bars stand in it without edges of
        // their own.
        if let Some(well) = parts.bars.iter().copied().reduce(|a, b| a.union(b)) {
            let well = PaintShape::Rect(well, CornerRadius::ZERO);
            let draw = ui.draw();
            draw.fill(&well, cx.resolve(&cx.style.track.unfilled));
            draw.stroke(&well, StrokeWidth::Thin, cx.resolve(&cx.style.track.edge));
        }
        for (i, (channel, rect)) in self.channels.iter().zip(&parts.bars).enumerate() {
            let name = self.names.get(i).map(|n| cx.env.resolve(n).as_str().to_owned()).unwrap_or_else(|| i.to_string());
            let mut meter = LevelMeter::new(name.clone(), channel.level).peak(channel.peak).range(range.clone());
            meter.in_well = true;
            if let Some(key) = cx.resolved.automation_key {
                meter = meter.automation_key(craft_ui::runtime::access::part_key(key, &format!("channel.{name}")));
            }
            if let Some(threshold) = self.clip_light {
                meter = meter.clip_light(threshold);
            }
            ui.child(("meter", i), *rect, meter);
        }
        let draw = ui.draw();
        let color = cx.resolve(&cx.style.text);
        for (text, rect) in &parts.scale {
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
            draw.text(rect, &TextRun::new("dB").role(TypeRole::Caption).color(color));
        }
        // The names stand under their bars all together or not at all: a row missing some (a surround bridge's LFE, Ls
        // and Rs under narrow bars) would name the wrong channels to a glance.
        let names: Vec<_> = self
            .names
            .iter()
            .zip(&parts.feet)
            .map(|(name, rect)| (TextRun::new(cx.env.resolve(name).as_str().to_owned()).role(TypeRole::Caption).color(color), *rect))
            .collect();
        if names.iter().all(|(run, rect)| draw.layout(run, f32::INFINITY).size().x <= rect.width()) {
            for (run, rect) in &names {
                draw.text(*rect, run);
            }
        }
        if let (Some(readout), Some((rect, units))) = (self.readout, parts.readout) {
            draw.fill(&PaintShape::Rect(rect, CornerRadius::ZERO), cx.resolve(&cx.style.track.unfilled));
            for (i, (row, value)) in readout_rows(readout, units).into_iter().enumerate() {
                let y = rect.min.y + cx.style.gap + i as f32 * cx.style.line;
                let left = Rect::from_min_size(pos2(rect.min.x + cx.style.gap, y), Vec2::new(cx.style.label_width, cx.style.line));
                let right = Rect::from_min_max(pos2(left.max.x + cx.style.gap, y), pos2(rect.max.x - cx.style.gap, y + cx.style.line));
                draw.text(left, &TextRun::new(row.label()).role(TypeRole::Caption).color(color));
                let ink = match row {
                    ReadoutRow::Integrated => cx.resolve(&cx.style.accent),
                    ReadoutRow::TruePeak if readout.true_peak > readout.true_peak_danger => cx.resolve(&cx.style.bad),
                    _ => color,
                };
                draw.text(right, &TextRun::new(value).role(TypeRole::Caption).color(ink).elide());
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
        Self { common, channels, names: Vec::new(), scale: None, readout: None, clip_light: None }
    }
}

/// The level and peak of one channel, in dBFS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChannelLevel {
    /// The level.
    pub level: f32,
    /// The peak.
    pub peak: f32,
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
