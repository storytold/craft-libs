//! [`VideoScopes`]: the video scopes of a monitor, one framed cell each, in a grid nearest 4:3.

use craft_behavior::{Metrics, Proposal, Sense};
use craft_theme::variant::Tone;
use craft_ui::contract::{Common, Component, Cx, Input, MeasureCx, Pad, PaintUi, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Stack;
use craft_ui::primitives::{PaintShape, StrokePlace, StrokeWidth, TextRun};
use craft_ui::runtime::access::part_key;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::{ComponentStyle, StyleColor, StyleCx, SurfaceKind, TypeRole};
use egui::{CornerRadius, Rect, Response, TextureId};

use super::levels::{LevelFrame, LevelPlot, LevelScale, LevelTextureKind};
use super::panel::{COLORS_CHANNEL, HistogramSet};
use super::plot::{plot_data, resolve_channel};
use super::vectorscope::{VectorscopeFrame, VectorscopePlot};
use super::words::ScopeWords;
use crate::ui::histogram::{Histogram, HistogramAxis, HistogramScale};

/// How a [`VideoScopes`] cell stands its plot, app-wide. An app sets it once at its root (`RootEnv::values`); the cells
/// read it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ScopeCells {
    /// Each cell a framed card, its name above the plot.
    #[default]
    Framed,
    /// Each plot fills its cell edge to edge, its name a faint caption over the plot's top start corner, as an
    /// editor's scopes panel shows them (FilmCraft's). The cells stand in one dark field, set apart by a hairline in the
    /// border ink. The histogram stands on the level graticule as the waveform and parade do, its numbers at both
    /// sides.
    Plot,
}

/// A scope a [`VideoScopes`] cell shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum VideoScope {
    /// The luma waveform.
    Waveform,
    /// The RGB or YUV parade.
    Parade,
    /// The histogram, levels bottom to top.
    Histogram,
    /// The YUV vectorscope.
    VectorscopeYuv,
    /// The HLS vectorscope.
    VectorscopeHls,
}

/// What every cell of a [`VideoScopes`] shows for one pass.
#[non_exhaustive]
pub struct VideoScopeFrame<'a> {
    /// The waveform's counts.
    pub levels: Option<LevelFrame<'a>>,
    /// The parade's counts.
    pub parade: Option<LevelFrame<'a>>,
    /// The histogram's channels.
    pub histogram: Option<&'a HistogramSet<'a>>,
    /// The YUV vectorscope's counts and targets.
    pub yuv: Option<&'a VectorscopeFrame<'a>>,
    /// The HLS vectorscope's counts and targets.
    pub hls: Option<&'a VectorscopeFrame<'a>>,
    /// The scale the level cells' graticules are drawn in.
    pub scale: LevelScale,
    /// A multiplier of every cell's ink; 1 by default.
    pub gain: f32,
    /// Names that take the place of a cell's own, for a scope whose name says its mode ("Waveform (RGB)").
    pub names: Vec<(VideoScope, Label)>,
    waveform_texture: Option<TextureId>,
    parade_texture: Option<(TextureId, u8)>,
    histogram_texture: Option<TextureId>,
}

impl<'a> VideoScopeFrame<'a> {
    /// A frame with no cells counted, graticules in `scale` and `gain` 1.
    pub fn new(scale: LevelScale) -> Self {
        Self {
            levels: None,
            parade: None,
            histogram: None,
            yuv: None,
            hls: None,
            scale,
            gain: 1.0,
            names: Vec::new(),
            waveform_texture: None,
            parade_texture: None,
            histogram_texture: None,
        }
    }

    /// The waveform's counts.
    pub fn levels(mut self, levels: LevelFrame<'a>) -> Self {
        self.levels = Some(levels);
        self
    }

    /// The parade's counts.
    pub fn parade(mut self, parade: LevelFrame<'a>) -> Self {
        self.parade = Some(parade);
        self
    }

    /// The histogram's channels.
    pub fn histogram(mut self, histogram: &'a HistogramSet<'a>) -> Self {
        self.histogram = Some(histogram);
        self
    }

    /// Draw a waveform from a texture in place of its counts. The caller registers the
    /// premultiplied, display-encoded trace with egui and keeps it alive through painting.
    /// The image fills the data area, with the highest level at the top and the lowest at the
    /// bottom, covering the frame's level scale (PQ code space for nits). Bake gain into the trace.
    pub fn waveform_texture(mut self, texture: TextureId) -> Self {
        self.waveform_texture = Some(texture);
        self
    }

    /// Draw a parade trace as in [`Self::waveform_texture`], with `channels` equal-width parts.
    /// Three and four channels are supported. Other values clear the texture override.
    pub fn parade_texture(mut self, texture: TextureId, channels: u8) -> Self {
        self.parade_texture = matches!(channels, 3 | 4).then_some((texture, channels));
        self
    }

    /// Draw a histogram trace on the same plot as its counts under [`ScopeCells::Plot`].
    /// Register the texture and bake in gain as for [`Self::waveform_texture`]. As with counts,
    /// bins ascend from the bottom to the top of the data area, with widths extending from the
    /// left. Framed cells use the counts.
    pub fn histogram_texture(mut self, texture: TextureId) -> Self {
        self.histogram_texture = Some(texture);
        self
    }

    fn texture_for(&self, kind: VideoScope, look: ScopeCells) -> Option<(TextureId, LevelTextureKind)> {
        match kind {
            VideoScope::Waveform => self.waveform_texture.map(|id| (id, LevelTextureKind::Waveform)),
            VideoScope::Parade => self.parade_texture.map(|(id, channels)| (id, LevelTextureKind::Parade(channels))),
            VideoScope::Histogram if look == ScopeCells::Plot => self.histogram_texture.map(|id| (id, LevelTextureKind::Histogram)),
            _ => None,
        }
    }

    /// The YUV vectorscope's frame.
    pub fn yuv(mut self, yuv: &'a VectorscopeFrame<'a>) -> Self {
        self.yuv = Some(yuv);
        self
    }

    /// The HLS vectorscope's frame.
    pub fn hls(mut self, hls: &'a VectorscopeFrame<'a>) -> Self {
        self.hls = Some(hls);
        self
    }

    /// A multiplier of every cell's ink.
    pub fn gain(mut self, gain: f32) -> Self {
        self.gain = gain;
        self
    }

    /// Names the `scope`'s cell `name` in place of its own: a waveform or parade whose name says its mode.
    pub fn name(mut self, scope: VideoScope, name: impl Into<Label>) -> Self {
        self.names.retain(|(kind, _)| *kind != scope);
        self.names.push((scope, name.into()));
        self
    }
}

// Production penalizes grids with unfilled cells by this amount.
const EMPTY_CELL_PENALTY: f32 = 0.15;

/// The cells of `n` scopes in `area`: the grid whose cells are nearest 4:3.
pub fn video_scope_cells(area: Rect, n: usize) -> Vec<Rect> {
    cells_with_inset(area, n, 0.0)
}

fn cells_with_inset(area: Rect, n: usize, inset: f32) -> Vec<Rect> {
    if n == 0 {
        return Vec::new();
    }
    let cols = (1..=n)
        .min_by(|&a, &b| {
            let score = |cols: usize| {
                let rows = n.div_ceil(cols);
                let aspect = (area.width() / cols as f32) / (area.height() / rows as f32).max(1.0);
                (aspect / (4.0 / 3.0)).ln().abs() + if cols * rows > n { EMPTY_CELL_PENALTY } else { 0.0 }
            };
            score(a).total_cmp(&score(b))
        })
        .unwrap_or(1);
    let rows = n.div_ceil(cols);
    let size = egui::vec2(area.width() / cols as f32, area.height() / rows as f32);
    (0..n)
        .map(|i| {
            Rect::from_min_size(area.min + egui::vec2((i % cols) as f32 * size.x, (i / cols) as f32 * size.y), size)
                .shrink(inset.min(size.x.min(size.y) / 2.0))
        })
        .collect()
}

/// The scopes in `shown` order, each a framed cell: a level plot, the histogram or a vectorscope.
#[must_use = "show the scopes with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct VideoScopes<'a> {
    label: Label,
    shown: &'a [VideoScope],
    frame: &'a VideoScopeFrame<'a>,
    /// The scopes' script name; each cell's frame is `<key>.view.<kind>`.
    #[prop(into)]
    automation_key: Option<std::sync::Arc<str>>,
    /// With a tone, strokes the scopes' whole area just inside its edge at a hairline in the quiet focus line
    /// (`line.focus_weak`), as a ganged monitor's view outline does.
    #[prop]
    outline: Option<Tone>,
    /// With a status, the scopes have nothing to scope (no sequence is open): the cells give way to this one line,
    /// centred in the area in the no-data line's ink, as an editor's empty scopes panel shows it.
    #[prop(into)]
    status: Option<Label>,
}

impl<'a> VideoScopes<'a> {
    /// The scopes `shown`, named `label`, drawn from `frame`.
    pub fn new(label: impl Into<Label>, shown: &'a [VideoScope], frame: &'a VideoScopeFrame<'a>) -> Self {
        Self { label: label.into(), shown, frame, automation_key: None, outline: None, status: None }
    }

    /// Shows the scopes.
    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let outline = self.outline;
        let response = self.show_cells(ui);
        if outline.is_some() {
            let _ = ScopesOutline { common: Common::new(), tone: outline }.show_at(ui, response.rect);
        }
        response
    }

    fn show_cells(self, ui: &mut egui::Ui) -> Response {
        let words = Env::of(ui).words::<ScopeWords>();
        Stack::new()
            .label(self.label)
            .fill()
            .show(ui, |ui, cx| {
                let look = Env::of(ui).get::<ScopeCells>();
                let cells = cells_with_inset(cx.rect, self.shown.len(), Env::of(ui).tokens.space.gap.tight);
                let mut hdr = matches!(self.frame.scale, LevelScale::Nits { .. });
                if let Some(status) = &self.status {
                    // One field with the status, no cells and no captions.
                    if look == ScopeCells::Plot {
                        let _ = ScopeWell { common: Common::new(), edges: Vec::new() }.show_at(ui, cx.rect);
                    }
                    no_data(ui, look, status, cx.rect);
                    return;
                }
                if self.shown.is_empty() {
                    Text::new(words.no_scopes.clone()).show(ui);
                }
                // Under `Plot` the whole area is one dark field: the gaps between the cells read as part of it, and a
                // hairline sets each cell apart.
                if look == ScopeCells::Plot && !self.shown.is_empty() {
                    let _ = ScopeWell { common: Common::new(), edges: Vec::new() }.show_at(ui, cx.rect);
                }
                for (&kind, rect) in self.shown.iter().zip(cells.iter().copied()) {
                    let (name, key, level) = match kind {
                        VideoScope::Waveform => (words.waveform.clone(), "waveform", true),
                        VideoScope::Parade => (words.parade.clone(), "parade", true),
                        VideoScope::Histogram => (words.histogram.clone(), "histogram", true),
                        VideoScope::VectorscopeYuv => (words.vectorscope_yuv.clone(), "vectorscopeYuv", false),
                        VideoScope::VectorscopeHls => (words.vectorscope_hls.clone(), "vectorscopeHls", false),
                    };
                    let name = self.frame.names.iter().find(|(scope, _)| *scope == kind).map_or(name, |(_, own)| own.clone());
                    let plot_key = if hdr && level {
                        hdr = false;
                        self.automation_key.as_deref().map(|k| part_key(k, "hdrWaveform"))
                    } else {
                        None
                    };
                    let mut cell = Stack::new().label(name.clone()).fill().pad(Pad::Control);
                    if self.shown.len() > 1 && look == ScopeCells::Framed {
                        cell = cell.surface(SurfaceKind::Frame);
                    }
                    if let Some(owner) = self.automation_key.as_deref() {
                        cell = cell.automation_key(part_key(owner, &format!("view.{key}")));
                    }
                    cell.show_at(ui, rect, |ui, cx| {
                        let plot_rect = match look {
                            ScopeCells::Framed => {
                                let title = Text::new(name.clone()).role(TypeRole::Caption).show(ui);
                                let mut plot_rect = cx.rect;
                                plot_rect.min.y = title.rect.bottom().min(plot_rect.bottom());
                                plot_rect
                            }
                            // The plot spans the whole cell, under the caption the cell's padding insets.
                            ScopeCells::Plot => rect,
                        };
                        if let Some((id, kind)) = self.frame.texture_for(kind, look) {
                            let mut plot = LevelPlot::texture(name.clone(), id, kind, self.frame.scale);
                            if let Some(key) = &plot_key {
                                plot = plot.automation_key(key.clone());
                            }
                            if look == ScopeCells::Plot {
                                plot = plot.caption(name.clone());
                            }
                            plot.show_at(ui, plot_rect);
                            return;
                        }
                        // A level plot names itself inside its plot, after its scale's numbers.
                        let mut captioned = false;
                        match kind {
                            VideoScope::Waveform | VideoScope::Parade => {
                                let data = if kind == VideoScope::Waveform { self.frame.levels } else { self.frame.parade };
                                if let Some(data) = data {
                                    let mut plot = LevelPlot::new(name.clone(), data, self.frame.scale).gain(self.frame.gain);
                                    if let Some(key) = &plot_key {
                                        plot = plot.automation_key(key.clone());
                                    }
                                    if look == ScopeCells::Plot {
                                        plot = plot.caption(name.clone());
                                        captioned = true;
                                    }
                                    plot.show_at(ui, plot_rect);
                                } else {
                                    no_data(ui, look, &words.no_data, plot_rect);
                                }
                            }
                            VideoScope::Histogram => {
                                if let Some((set, shown)) =
                                    self.frame.histogram.and_then(|set| resolve_channel(set, COLORS_CHANNEL).map(|shown| (set, shown)))
                                {
                                    let data = plot_data(set, shown, true, words.colors.as_str()).data.scale(HistogramScale::Sqrt);
                                    if look == ScopeCells::Plot {
                                        // An editor's histogram stands on the level cells' graticule, its numbers at
                                        // both sides, so the cells read on one scale.
                                        let mut plot =
                                            LevelPlot::histogram(name.clone(), &data, self.frame.scale).gain(self.frame.gain).caption(name.clone());
                                        if let Some(key) = &plot_key {
                                            plot = plot.automation_key(key.clone());
                                        }
                                        captioned = true;
                                        plot.show_at(ui, plot_rect);
                                    } else {
                                        let mut plot = Histogram::new(name.clone(), &data).axis(HistogramAxis::LevelsUp).gain(self.frame.gain);
                                        if let Some(key) = &plot_key {
                                            plot = plot.automation_key(key.clone());
                                        }
                                        plot.show_at(ui, plot_rect);
                                    }
                                } else {
                                    no_data(ui, look, &words.no_data, plot_rect);
                                }
                            }
                            VideoScope::VectorscopeYuv | VideoScope::VectorscopeHls => {
                                let frame = if kind == VideoScope::VectorscopeYuv { self.frame.yuv } else { self.frame.hls };
                                if let Some(frame) = frame {
                                    let side = plot_rect.width().min(plot_rect.height());
                                    let square = Rect::from_center_size(plot_rect.center(), egui::vec2(side, side));
                                    VectorscopePlot::new(name.clone(), frame).gain(self.frame.gain).show_at(ui, square);
                                } else {
                                    no_data(ui, look, &words.no_data, plot_rect);
                                }
                            }
                        }
                        if look == ScopeCells::Plot && !captioned {
                            // Small and dim over the plot's top start corner, as the level plots name themselves.
                            let _ = ScopeName { common: Common::new(), name: name.clone() }.show_at(ui, cx.rect);
                        }
                    });
                }
                // Over the plots, which fill their cells: each cell's edge.
                if look == ScopeCells::Plot && self.shown.len() > 1 {
                    let _ = ScopeWell { common: Common::new(), edges: cells.clone() }.show_at(ui, cx.rect);
                }
            })
            .output
    }
}

/// A cell's no-data line: at the cell's start in a framed card, centred in the plot's room where the plot fills its
/// cell, as an editor's empty scope shows it.
fn no_data(ui: &mut egui::Ui, look: ScopeCells, text: &Label, room: Rect) {
    let mut line = Text::new(text.clone());
    if look == ScopeCells::Plot {
        // A placeholder in the dark field, in the muted ink the cell's name takes.
        line = line.shade(Shade::Muted);
        let size = line.measure_in(ui, Proposal::Ideal).min(room.size());
        line.show_at(ui, Rect::from_center_size(room.center(), size));
    } else {
        line.show(ui);
    }
}

/// The scopes' well under [`ScopeCells::Plot`]: the area filled square with the scopes' data well colour, or, with
/// `edges`, those cells' edges stroked at a hairline in the border ink. Not interactive, and no node of its own.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(sample = ScopeWell::sample)]
struct ScopeWell {
    #[common]
    common: Common,
    /// The cells whose edges it strokes in place of the fill.
    edges: Vec<Rect>,
}

impl ScopeWell {
    /// A cell's well.
    fn sample() -> Self {
        ScopeWell { common: Common::new(), edges: Vec::new() }
    }
}

/// The fill and edge of a [`ScopeWell`].
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct ScopeWellStyle {
    #[style(metrics)]
    metrics: Metrics,
    well: StyleColor,
    edge: StyleColor,
}

impl Component for ScopeWell {
    const ROLE: Role = Role::None;
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ScopeWellStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: ScopeWellStyleKey) -> ScopeWellStyle {
        ScopeWellStyle { metrics: Metrics::new(), well: cx.color(cx.tokens.color.data.scope), edge: cx.color(cx.tokens.color.line.border) }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
        egui::Vec2::ZERO
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if self.edges.is_empty() {
            ui.draw().fill(&PaintShape::Rect(cx.rect, CornerRadius::ZERO), cx.style.well);
        }
        for cell in &self.edges {
            ui.draw().stroke_placed(&PaintShape::Rect(*cell, CornerRadius::ZERO), StrokePlace::Inside, StrokeWidth::Hairline, cx.style.edge);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A scope's name under [`ScopeCells::Plot`], over the top start corner of `rect`: the caption at a smaller size in the
/// faint ink faded, as production's dim 9 px names. Not interactive, and no node of its own: the cell is named.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(sample = ScopeName::sample)]
struct ScopeName {
    #[common]
    common: Common,
    name: Label,
}

impl ScopeName {
    /// A vectorscope's name.
    fn sample() -> Self {
        ScopeName { common: Common::new(), name: "Vectorscope YUV".into() }
    }
}

/// The ink and size of a [`ScopeName`].
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct ScopeNameStyle {
    #[style(metrics)]
    metrics: Metrics,
    ink: StyleColor,
    size: f32,
}

impl Component for ScopeName {
    const ROLE: Role = Role::None;
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ScopeNameStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: ScopeNameStyleKey) -> ScopeNameStyle {
        ScopeNameStyle {
            metrics: Metrics::new(),
            ink: cx.color(cx.tokens.color.text.faint.faded(super::levels::NAME_ALPHA)),
            size: super::levels::NAME_SIZE,
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
        egui::Vec2::ZERO
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let name = cx.env.resolve(&self.name).as_str().to_owned();
        // Not cut with an ellipsis: the cell, named by it, holds the whole name for assistive technology; a cell too
        // narrow shows what fits.
        let run = TextRun::new(name).role(TypeRole::Caption).size_scale(cx.style.size).color(cx.style.ink);
        let draw = ui.draw();
        // One line at the rect's top: the run's own height, so the name stands in the corner, not the middle.
        let height = draw.layout(&run, cx.rect.width()).size().y.min(cx.rect.height());
        draw.text(egui::Rect::from_min_size(cx.rect.min, egui::vec2(cx.rect.width(), height)), &run);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The scopes' outline: the area's edge stroked inside in the quiet focus line. Not interactive, and no node of its own.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(sample = ScopesOutline::sample)]
struct ScopesOutline {
    #[common]
    common: Common,
    #[style_key]
    tone: Option<Tone>,
}

impl ScopesOutline {
    /// The outline of a ganged monitor's scopes.
    fn sample() -> Self {
        ScopesOutline { common: Common::new(), tone: Some(Tone::Accent) }
    }
}

/// The ink of a [`ScopesOutline`].
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct ScopesOutlineStyle {
    #[style(metrics)]
    metrics: Metrics,
    ink: Option<StyleColor>,
}

impl Component for ScopesOutline {
    const ROLE: Role = Role::None;
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ScopesOutlineStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: ScopesOutlineStyleKey) -> ScopesOutlineStyle {
        // The mark of a view that follows another, as FramePreview's view outline: the quiet focus line whatever the tone.
        ScopesOutlineStyle { metrics: Metrics::new(), ink: key.tone.map(|_| cx.color(cx.tokens.color.line.focus_weak)) }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
        egui::Vec2::ZERO
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some(ink) = cx.style.ink {
            // Inside the area: the outline paints within its own rect, as a ganged monitor's picture view's does.
            ui.draw().stroke_placed(&PaintShape::Rect(cx.rect, CornerRadius::ZERO), StrokePlace::Inside, StrokeWidth::Hairline, ink);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
