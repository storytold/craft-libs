//! Waveform, parade and histogram plots on a level graticule.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::words::ScopeWords;
use crate::ui::histogram::paint::PlotOrientation;
use crate::ui::histogram::{HistogramAxis, HistogramData, HistogramInks, HistogramLook, paint_bins};
use craft_behavior::{Metrics, Sense};
use craft_ui::contract::{Access, Common, Component, Cx, DisabledLook, MeasureCx, PaintUi, Props as _, Role, WordSetCx as _};
use craft_ui::fonts::FontRef;
use craft_ui::primitives::{DocRun, DocText, HAlign, PaintShape, Revision, StrokeWidth, TextureState, TextureStore, TextureStoreOptions};
use craft_ui::runtime::access::Name;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, DataColor, StyleColor, StyleCx, SurfaceKind, within};
use egui::{Color32, ColorImage, CornerRadius, Pos2, Rect, Response, Vec2, pos2, vec2};

// Match the vectorscope's graticule and default height range.
const RING_ALPHA: f32 = 0.45;
const MIN_ROWS: f32 = 3.6;
const MAX_ROWS: f32 = 7.8;
/// A scope's name inside its plot: the faint ink at this opacity, and this share of the caption's size (production's
/// dim 9 px names).
pub(crate) const NAME_ALPHA: f32 = 0.6;
pub(crate) const NAME_SIZE: f32 = 0.82;
// The side margin reserves room for the graticule's numeric labels.
const LABEL_MARGIN_ROWS: f32 = 1.4;

/// Counts laid out as channel-major grids, each grid level-major with columns across.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LevelFrame<'a> {
    /// Counts for all channels, from the lowest level upwards.
    pub counts: &'a [u32],
    /// Columns in each channel.
    pub columns: usize,
    /// Levels in each column.
    pub levels: usize,
    /// One waveform channel, or three or four channels: a parade's, or an overlaid waveform's.
    pub channels: usize,
    /// Producer revision, advanced whenever the counts change.
    pub revision: u64,
    /// How the channels share the plot.
    pub layout: ChannelLayout,
}

impl<'a> LevelFrame<'a> {
    /// A frame of level counts with a revision advanced whenever the counts change, its channels side by side.
    pub const fn new(counts: &'a [u32], columns: usize, levels: usize, channels: usize, revision: u64) -> Self {
        Self { counts, columns, levels, channels, revision, layout: ChannelLayout::Side }
    }

    /// The frame with its channels over each other across the whole plot: an RGB waveform.
    #[must_use]
    pub const fn overlaid(mut self) -> Self {
        self.layout = ChannelLayout::Overlay;
        self
    }

    /// Whether the frame is a waveform: one channel, or channels over each other.
    const fn is_waveform(&self) -> bool {
        self.channels == 1 || matches!(self.layout, ChannelLayout::Overlay)
    }

    /// The columns of the plot's image.
    fn image_columns(&self) -> Option<usize> {
        if matches!(self.layout, ChannelLayout::Overlay) { Some(self.columns) } else { self.columns.checked_mul(self.channels) }
    }
}

/// How a level frame's channels share the plot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChannelLayout {
    /// Side by side, each in a part of the plot: a parade.
    #[default]
    Side,
    /// Over each other across the whole plot, each in its tint and added as light: a waveform whose R, G and B traces
    /// show in their colours.
    Overlay,
}

/// Labels on the right edge of a percent scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LevelCodes {
    /// No code labels.
    None,
    /// Eight-bit integer codes.
    Bits8,
    /// Normalised floating point codes.
    Float,
}

/// The level axis and its labels.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum LevelScale {
    /// Percent values mapped into a signal range.
    #[non_exhaustive]
    Percent {
        /// Signal values at the bottom and top of the plot.
        range: (f32, f32),
        /// Labels on the opposite edge.
        codes: LevelCodes,
    },
    /// PQ levels in cd/m².
    #[non_exhaustive]
    Nits {
        /// Highest labelled luminance.
        peak: f32,
    },
}

impl LevelScale {
    /// A percent axis over `range` with optional code labels.
    pub const fn percent(range: (f32, f32), codes: LevelCodes) -> Self {
        Self::Percent { range, codes }
    }

    /// A PQ luminance axis labelled up to `peak` cd/m².
    pub const fn nits(peak: f32) -> Self {
        Self::Nits { peak }
    }
}

/// Theme values used by a level plot.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LevelPlotStyle {
    /// The least size. The plot draws over its whole rect: a padding only makes it larger.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The plot's background: `data.scope`.
    pub well: StyleColor,
    /// The scale's lines and numbers: `text.faint`, faded.
    pub ring: StyleColor,
    /// The lines between a parade's channels.
    pub divider: StyleColor,
    /// The name inside the plot: `text.faint`, faded.
    pub caption: StyleColor,
    /// The size of the name inside the plot.
    pub name_font: f32,
    /// The line at 203 cd/m² on a scale in nits: `status.warn.text`.
    pub warn: StyleColor,
    /// The traces of the red, green and blue channels, and `data.luma` for a fourth channel or a waveform of one.
    pub tints: [StyleColor; 4],
    /// The colours and the outline of a plot of a histogram; the plot behind it is the `well`.
    pub inks: HistogramInks,
    /// The corners of the plot's background: a control well's.
    pub radius: CornerRadius,
    /// The text size of the scale's numbers: the caption role's.
    #[style(closed = "the margins at both sides are made for numbers of this size")]
    font: f32,
    /// The width of a plot that is offered no room, and the plot's height, in points.
    pub height: [f32; 2],
    /// The margins between the background's edge and the scale's lines: the sides, which hold the numbers, and top and bottom.
    pub inset: Vec2,
    /// The gap between the scale's lines and their numbers, and before the name inside the plot.
    pub gap: f32,
}

/// What a [`LevelPlot`] draws inside its graticule.
#[derive(Clone, Copy)]
enum LevelContent<'a> {
    /// A waveform or parade image of level counts.
    Levels(LevelFrame<'a>),
    /// A histogram's ribbons, levels bottom to top, as an editor's scopes panel stands its histogram on the
    /// waveform's scale.
    Histogram(&'a HistogramData),
}

/// A waveform or parade image, or a histogram, with a level graticule: lines and numbers at the levels of the scale,
/// the numbers in the margins at both sides.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct LevelPlot<'a> {
    #[common]
    common: Common,
    content: LevelContent<'a>,
    scale: LevelScale,
    /// Multiplier of the counts' intensity, defaulting to one.
    #[prop(quantity = "gain")]
    gain: f32,
    /// A name written inside the plot's top start corner, after the scale's numbers and under its top line, as an
    /// editor's scope cell names its plot (`ScopeCells::Plot`).
    #[prop]
    caption: Option<Label>,
}

impl<'a> LevelPlot<'a> {
    /// A level plot for `frame` and `scale`.
    pub fn new(label: impl Into<Label>, frame: LevelFrame<'a>, scale: LevelScale) -> Self {
        Self { common: Common::new(), content: LevelContent::Levels(frame), scale, gain: 1.0, caption: None }.label(label)
    }

    /// A plot of the histogram `data`, levels bottom to top, on the graticule of `scale`.
    pub fn histogram(label: impl Into<Label>, data: &'a HistogramData, scale: LevelScale) -> Self {
        Self { common: Common::new(), content: LevelContent::Histogram(data), scale, gain: 1.0, caption: None }.label(label)
    }
}

impl Component for LevelPlot<'_> {
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const ROLE: Role = Role::IMAGE;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    type Style = LevelPlotStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: LevelPlotStyleKey) -> LevelPlotStyle {
        let colors = &cx.tokens.color;
        let row = cx.control().height;
        LevelPlotStyle {
            metrics: Metrics::new(),
            well: cx.color(colors.data.scope),
            ring: cx.color(colors.text.faint.faded(RING_ALPHA)),
            // In an editor's scope cells (`ScopeCells::Plot`) the parade's channels stand apart by a quiet line in the
            // border ink, as the cells do; elsewhere by the graticule's.
            divider: if cx.env::<super::video::ScopeCells>() == super::video::ScopeCells::Plot {
                cx.color(colors.line.border)
            } else {
                cx.color(colors.text.faint.faded(RING_ALPHA))
            },
            // The name inside the plot stands back, small and dim, as an editor's scope names its plot.
            caption: cx.color(colors.text.faint.faded(NAME_ALPHA)),
            name_font: cx.tokens.typography.caption.size * NAME_SIZE,
            warn: cx.color(colors.status.warn.text),
            tints: [cx.color(colors.data.red), cx.color(colors.data.green), cx.color(colors.data.blue), cx.color(colors.data.luma)],
            inks: HistogramInks::new(cx),
            radius: cx.surface(SurfaceKind::Well).radius,
            font: cx.tokens.typography.caption.size,
            height: [row * MIN_ROWS, row * MAX_ROWS],
            inset: vec2(row * LABEL_MARGIN_ROWS, cx.tokens.space.pad.regular),
            gap: cx.tokens.space.gap.tight,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        vec2(cx.picture_width(cx.style.height[0], f32::INFINITY), cx.style.height[1])
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<ScopeWords>();
        let name = match self.content {
            LevelContent::Levels(frame) if frame.is_waveform() => &words.waveform,
            LevelContent::Levels(_) => &words.parade,
            LevelContent::Histogram(_) => &words.histogram,
        };
        access.name(Name::Text(name.as_str().to_owned()));
        if matches!(self.scale, LevelScale::Nits { .. }) {
            access.description(words.nits_axis.as_str().to_owned());
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let LevelContent::Levels(frame) = self.content {
            if !matches!(frame.channels, 1 | 3 | 4) || frame.columns == 0 || frame.levels == 0 {
                return;
            }
            let Some(len) = frame.columns.checked_mul(frame.channels).and_then(|cells| cells.checked_mul(frame.levels)) else { return };
            if frame.image_columns().is_none() || frame.counts.len() != len {
                return;
            }
        }
        let style = cx.style;
        let rect = cx.rect;
        let plot = Rect::from_min_max(rect.min + style.inset, rect.max - style.inset);
        if !plot.is_positive() {
            return;
        }
        let draw = ui.draw();
        draw.fill(&PaintShape::Rect(rect, style.radius), style.well);

        let painter = ui.content_painter(cx);
        let parts = match self.content {
            LevelContent::Levels(frame) => {
                let colours = style.tints.map(|color| color.egui());
                let key = Revision::of(&(frame.revision, frame.columns, frame.levels, frame.channels, frame.layout, self.gain.to_bits(), colours));
                let store = TextureStore::<()>::in_context(&cx.ctx, (cx.id, "levels"), TextureStoreOptions::frames());
                let state = store.state(&cx.ctx, &(), key);
                let texture = if let TextureState::Ready(texture) = state {
                    texture
                } else {
                    store.put(&cx.ctx, (), key, level_image(frame, self.gain, colours))
                };
                painter.picture(texture.id, plot, texture.uv(), 0.0);
                if frame.is_waveform() { 1 } else { frame.channels }
            }
            LevelContent::Histogram(data) => {
                let look = if data.is_ribbons() { HistogramLook::Rgb } else { HistogramLook::Tone };
                paint_bins(&painter, plot, data, look, &style.inks, PlotOrientation { axis: HistogramAxis::LevelsUp, gain: self.gain });
                1
            }
        };
        // A hairline on a pixel's centre covers that one row of pixels; between two rows it would smear over both at
        // half strength.
        let ppp = cx.response.ctx.pixels_per_point().max(f32::EPSILON);
        let on_pixel = |at: f32| ((at * ppp).floor() + 0.5) / ppp;
        for channel in 1..parts {
            let x = on_pixel(plot.left() + plot.width() * channel as f32 / parts as f32);
            draw.stroke(&PaintShape::Path(vec![pos2(x, plot.top()), pos2(x, plot.bottom())]), StrokeWidth::Hairline, style.divider);
        }
        let line = |value: f32, range: (f32, f32), label: String, right: Option<String>, color: StyleColor| {
            if !range.0.is_finite() || !range.1.is_finite() || range.1 <= range.0 {
                return;
            }
            let fraction = (value - range.0) / (range.1 - range.0);
            if !(0.0..=1.0).contains(&fraction) {
                return;
            }
            let y = on_pixel(plot.bottom() - fraction * plot.height());
            draw.stroke(&PaintShape::Path(vec![pos2(plot.left(), y), pos2(plot.right(), y)]), StrokeWidth::Hairline, color);
            text(&painter, rect, pos2(plot.left() - style.gap, y), &label, style.font, style.ring, true);
            if let Some(right) = right {
                text(&painter, rect, pos2(plot.right() + style.gap, y), &right, style.font, style.ring, false);
            }
        };
        match self.scale {
            LevelScale::Percent { range, codes, .. } => {
                for i in 0..=10 {
                    let value = i as f32 / 10.0;
                    let right = match codes {
                        LevelCodes::None => None,
                        LevelCodes::Bits8 => Some(format!("{}", (value * 255.0).round() as u32)),
                        LevelCodes::Float => Some(format!("{value:.1}")),
                    };
                    line(value, range, format!("{}", i * 10), right, style.ring);
                }
            }
            LevelScale::Nits { peak, .. } => {
                for nits in [0_u32, 10, 100, 203, 1000, 4000, 10000] {
                    if nits as f32 <= peak {
                        line(
                            craft_color::pq_inverse_eotf(nits as f32 / 10_000.0),
                            (0.0, 1.0),
                            nits.to_string(),
                            None,
                            if nits == 203 { style.warn } else { style.ring },
                        );
                    }
                }
                text(
                    &painter,
                    rect,
                    // In the end margin, just under the top line, so it stands clear of the peak's line.
                    pos2(plot.right() + style.gap, plot.top() + style.font),
                    cx.words::<ScopeWords>().nits_unit.as_str(),
                    style.font,
                    style.ring,
                    false,
                );
            }
        }
        if let Some(caption) = &self.caption {
            let caption = cx.env.resolve(caption);
            text(&painter, plot, pos2(plot.left() + style.gap, plot.top() + style.font), caption.as_str(), style.name_font, style.caption, false);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

fn level_image(frame: LevelFrame<'_>, gain: f32, colours: [Color32; 4]) -> ColorImage {
    let width = frame.image_columns().unwrap_or(0);
    let mut pixels = vec![Color32::TRANSPARENT; width * frame.levels];
    let peak = frame.counts.iter().copied().max().unwrap_or(0) as f32;
    let normal = peak.ln_1p();
    if normal > 0.0 && matches!(frame.layout, ChannelLayout::Overlay) && frame.channels > 1 {
        // Each channel's tint is added as light, so where R, G and B meet the trace is white.
        for level in 0..frame.levels {
            for column in 0..frame.columns {
                let mut light = [0.0_f32; 4];
                for channel in 0..frame.channels {
                    let count = frame.counts[(channel * frame.levels + level) * frame.columns + column];
                    let alpha = ((count as f32).ln_1p() / normal * gain).clamp(0.0, 1.0);
                    let [r, g, b, a] = colours[channel.min(3)].to_array();
                    for (sum, value) in light.iter_mut().zip([r, g, b]) {
                        *sum += f32::from(value) * alpha;
                    }
                    light[3] = light[3].max(alpha * f32::from(a));
                }
                let [r, g, b, a] = light.map(|value| value.round().clamp(0.0, 255.0) as u8);
                pixels[(frame.levels - 1 - level) * width + column] = Color32::from_rgba_premultiplied(r.min(a), g.min(a), b.min(a), a);
            }
        }
    } else if normal > 0.0 {
        for channel in 0..frame.channels {
            let tint = colours[if frame.channels == 1 { 3 } else { channel }];
            for level in 0..frame.levels {
                for column in 0..frame.columns {
                    let count = frame.counts[(channel * frame.levels + level) * frame.columns + column];
                    let alpha = ((count as f32).ln_1p() / normal * gain).clamp(0.0, 1.0);
                    let [r, g, b, a] = tint.to_srgba_unmultiplied();
                    pixels[(frame.levels - 1 - level) * width + channel * frame.columns + column] =
                        Color32::from_rgba_unmultiplied(r, g, b, (alpha * f32::from(a)).round() as u8);
                }
            }
        }
    }
    ColorImage::new([width, frame.levels], pixels)
}

fn text(painter: &craft_ui::primitives::ContentPainterCx<'_>, bounds: Rect, at: Pos2, value: &str, size: f32, color: StyleColor, right: bool) {
    let runs = [DocRun::new(value, FontRef::proportional(), size, DataColor::new(color.egui()))];
    let mut document = DocText::new(&runs);
    document.align = HAlign::Center;
    let layout = painter.layout(&document);
    let offset = vec2(if right { layout.size().x } else { 0.0 }, layout.size().y / 2.0);
    let size = layout.size();
    if size.x <= bounds.width() && size.y <= bounds.height() {
        let at = at - offset;
        let at = pos2(within(at.x, bounds.left(), bounds.right() - size.x), within(at.y, bounds.top(), bounds.bottom() - size.y));
        painter.painter.galley(at, layout.galley.clone(), color.egui());
    }
}
