//! [`VideoScopes`]: the video scopes of a monitor, one framed cell each, in a grid nearest 4:3.

use craft_behavior::Metrics;
use craft_ui::contract::{Common, Component, Cx, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, StyleCx};
use egui::{Rect, Response};

use super::levels::{LevelFrame, LevelScale};
use super::panel::HistogramSet;
use super::vectorscope::VectorscopeFrame;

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
}

impl<'a> VideoScopeFrame<'a> {
    /// A frame with no cells counted, graticules in `scale` and `gain` 1.
    pub fn new(scale: LevelScale) -> Self {
        let _ = scale;
        todo!("mn.M15")
    }

    /// The waveform's counts.
    pub fn levels(self, levels: LevelFrame<'a>) -> Self {
        let _ = (self, levels);
        todo!("mn.M15")
    }

    /// The parade's counts.
    pub fn parade(self, parade: LevelFrame<'a>) -> Self {
        let _ = (self, parade);
        todo!("mn.M15")
    }

    /// The histogram's channels.
    pub fn histogram(self, histogram: &'a HistogramSet<'a>) -> Self {
        let _ = (self, histogram);
        todo!("mn.M15")
    }

    /// The YUV vectorscope's frame.
    pub fn yuv(self, yuv: &'a VectorscopeFrame<'a>) -> Self {
        let _ = (self, yuv);
        todo!("mn.M15")
    }

    /// The HLS vectorscope's frame.
    pub fn hls(self, hls: &'a VectorscopeFrame<'a>) -> Self {
        let _ = (self, hls);
        todo!("mn.M15")
    }

    /// A multiplier of every cell's ink.
    pub fn gain(self, gain: f32) -> Self {
        let _ = (self, gain);
        todo!("mn.M15")
    }
}

/// The cells of `n` scopes in `area`: the grid whose cells are nearest 4:3.
pub fn video_scope_cells(area: Rect, n: usize) -> Vec<Rect> {
    let _ = (area, n);
    todo!("mn.M15")
}

/// The style of the video scopes.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct VideoScopesStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
}

/// The scopes in `shown` order, each a framed cell: a level plot, the histogram or a vectorscope.
#[must_use = "show the scopes with `show`"]
#[allow(dead_code)] // P3(monitors-w8): mn.M15
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct VideoScopes<'a> {
    label: Label,
    shown: &'a [VideoScope],
    frame: &'a VideoScopeFrame<'a>,
    automation_key: Option<std::sync::Arc<str>>,
}

impl<'a> VideoScopes<'a> {
    /// The scopes `shown`, named `label`, drawn from `frame`.
    pub fn new(label: impl Into<Label>, shown: &'a [VideoScope], frame: &'a VideoScopeFrame<'a>) -> Self {
        let _ = (label, shown, frame);
        todo!("mn.M15")
    }

    /// The scopes' script name; each cell's frame is `<key>.view.<kind>`.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// Shows the scopes.
    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let _ = (self, ui);
        todo!("mn.M15")
    }
}

/// The painted cells of [`VideoScopes`].
#[allow(dead_code)] // P3(monitors-w8): mn.M15
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
struct VideoScopeCells {
    #[common]
    common: Common,
}

impl Component for VideoScopeCells {
    const ROLE: Role = Role::GROUP;
    type Style = VideoScopesStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: VideoScopeCellsStyleKey) -> VideoScopesStyle {
        let _ = (cx, key);
        todo!("mn.M15")
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        let _ = cx;
        todo!("mn.M15")
    }
}
