//! Waveform and parade plots of level counts.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::words::ScopeWords;
use craft_behavior::{Metrics, Sense};
use craft_ui::contract::{Access, Common, Component, Cx, DisabledLook, MeasureCx, PaintUi, Props as _, Role, WordSetCx as _};
use craft_ui::fonts::FontRef;
use craft_ui::primitives::{DocRun, DocText, HAlign, PaintShape, Revision, StrokeWidth, TextureState, TextureStore, TextureStoreOptions};
use craft_ui::runtime::access::Name;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, DataColor, StyleColor, StyleCx, SurfaceKind};
use egui::{Color32, ColorImage, CornerRadius, Pos2, Rect, Response, Vec2, pos2, vec2};

// Match the vectorscope's graticule and default height range.
const RING_ALPHA: f32 = 0.45;
const MIN_ROWS: f32 = 3.6;
const MAX_ROWS: f32 = 7.8;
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
    /// One waveform channel, or three or four parade channels.
    pub channels: usize,
    /// Producer revision, advanced whenever the counts change.
    pub revision: u64,
}

impl<'a> LevelFrame<'a> {
    /// A frame of level counts with a revision advanced whenever the counts change.
    pub const fn new(counts: &'a [u32], columns: usize, levels: usize, channels: usize, revision: u64) -> Self {
        Self { counts, columns, levels, channels, revision }
    }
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
    #[style(metrics)]
    metrics: Metrics,
    well: StyleColor,
    ring: StyleColor,
    warn: StyleColor,
    tints: [StyleColor; 4],
    radius: CornerRadius,
    font: f32,
    height: [f32; 2],
    inset: Vec2,
    gap: f32,
}

/// A waveform or parade image with a level graticule.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct LevelPlot<'a> {
    #[common]
    common: Common,
    frame: LevelFrame<'a>,
    scale: LevelScale,
    /// Multiplier of the counts' intensity, defaulting to one.
    #[prop(quantity = "gain")]
    gain: f32,
}

impl<'a> LevelPlot<'a> {
    /// A level plot for `frame` and `scale`.
    pub fn new(label: impl Into<Label>, frame: LevelFrame<'a>, scale: LevelScale) -> Self {
        Self { common: Common::new(), frame, scale, gain: 1.0 }.label(label)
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
            warn: cx.color(colors.status.warn.fg),
            tints: [cx.color(colors.data.red), cx.color(colors.data.green), cx.color(colors.data.blue), cx.color(colors.data.luma)],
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
        let name = if self.frame.channels == 1 { &words.waveform } else { &words.parade };
        access.name(Name::Text(name.as_str().to_owned()));
        if matches!(self.scale, LevelScale::Nits { .. }) {
            access.description(words.nits_axis.as_str().to_owned());
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let frame = self.frame;
        if !matches!(frame.channels, 1 | 3 | 4) || frame.columns == 0 || frame.levels == 0 {
            return;
        }
        let Some(width) = frame.columns.checked_mul(frame.channels) else { return };
        let Some(len) = width.checked_mul(frame.levels) else { return };
        if frame.counts.len() != len {
            return;
        }
        let style = cx.style;
        let rect = cx.rect;
        let plot = Rect::from_min_max(rect.min + style.inset, rect.max - style.inset);
        if !plot.is_positive() {
            return;
        }
        let draw = ui.draw();
        draw.fill(&PaintShape::Rect(rect, style.radius), style.well);

        let colours = style.tints.map(|color| color.egui());
        let key = Revision::of(&(frame.revision, frame.columns, frame.levels, frame.channels, self.gain.to_bits(), colours));
        let store = TextureStore::<()>::in_context(&cx.ctx, (cx.id, "levels"), TextureStoreOptions::frames());
        let state = store.state(&cx.ctx, &(), key);
        let texture =
            if let TextureState::Ready(texture) = state { texture } else { store.put(&cx.ctx, (), key, level_image(frame, self.gain, colours)) };
        let painter = ui.content_painter(cx);
        painter.picture(texture.id, plot, texture.uv(), 0.0);

        for channel in 1..frame.channels {
            let x = plot.left() + plot.width() * channel as f32 / frame.channels as f32;
            draw.stroke(&PaintShape::Path(vec![pos2(x, plot.top()), pos2(x, plot.bottom())]), StrokeWidth::Hairline, style.ring);
        }
        let line = |value: f32, range: (f32, f32), label: String, right: Option<String>, color: StyleColor| {
            if !range.0.is_finite() || !range.1.is_finite() || range.1 <= range.0 {
                return;
            }
            let fraction = (value - range.0) / (range.1 - range.0);
            if !(0.0..=1.0).contains(&fraction) {
                return;
            }
            let y = plot.bottom() - fraction * plot.height();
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
                    pos2(plot.right() + style.gap, plot.top()),
                    cx.words::<ScopeWords>().nits_unit.as_str(),
                    style.font,
                    style.ring,
                    false,
                );
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

fn level_image(frame: LevelFrame<'_>, gain: f32, colours: [Color32; 4]) -> ColorImage {
    let width = frame.columns * frame.channels;
    let mut pixels = vec![Color32::TRANSPARENT; width * frame.levels];
    let peak = frame.counts.iter().copied().max().unwrap_or(0) as f32;
    let normal = peak.ln_1p();
    if normal > 0.0 {
        for channel in 0..frame.channels {
            let tint = colours[if frame.channels == 1 { 3 } else { channel }];
            for level in 0..frame.levels {
                for column in 0..frame.columns {
                    let count = frame.counts[(channel * frame.levels + level) * frame.columns + column];
                    let alpha = ((count as f32).ln_1p() / normal * gain).clamp(0.0, 1.0);
                    let [r, g, b, _] = tint.to_array();
                    pixels[(frame.levels - 1 - level) * width + channel * frame.columns + column] =
                        Color32::from_rgba_unmultiplied(r, g, b, (alpha * 255.0).round() as u8);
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
        let at = pos2(at.x.clamp(bounds.left(), bounds.right() - size.x), at.y.clamp(bounds.top(), bounds.bottom() - size.y));
        painter.painter.galley(at, layout.galley.clone(), color.egui());
    }
}
