//! [`LevelPlot`]: a waveform or parade of counted levels on the scope, with its level graticule.

use craft_behavior::Metrics;
use craft_ui::contract::{Common, Component, Cx, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, StyleCx};
use egui::Response;

/// The counted levels of a waveform or parade for one pass: `columns × levels` counts per channel panel.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LevelFrame<'a> {
    /// The counts, `channels` panels of `columns × levels` each.
    pub counts: &'a [u32],
    /// Columns across the plot.
    pub columns: usize,
    /// Level rows up the plot.
    pub levels: usize,
    /// 1 for a waveform; 3 for an RGB or YUV parade; 4 for an RGB parade with white.
    pub channels: usize,
    /// The producer's revision of the counts: the plot re-uploads its texture when it moves.
    pub revision: u64,
}

impl<'a> LevelFrame<'a> {
    /// The counts of `columns × levels` cells for each of `channels` panels, at revision 0.
    pub const fn new(counts: &'a [u32], columns: usize, levels: usize, channels: usize) -> Self {
        LevelFrame { counts, columns, levels, channels, revision: 0 }
    }

    /// The producer's revision of the counts.
    #[must_use]
    pub const fn revision(mut self, revision: u64) -> Self {
        self.revision = revision;
        self
    }
}

/// What the code labels beside a percent graticule show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LevelCodes {
    /// No code labels.
    None,
    /// 8-bit code values.
    Bits8,
    /// Floating-point code values.
    Float,
}

/// The scale a level plot's graticule is drawn in.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum LevelScale {
    /// Lines at 0 to 100 percent over `range`, with code labels.
    #[non_exhaustive]
    Percent {
        /// The levels the plot's edges stand for.
        range: (f32, f32),
        /// The code labels shown.
        codes: LevelCodes,
    },
    /// Lines in cd/m² on the PQ axis.
    #[non_exhaustive]
    Nits {
        /// The brightest level the plot shows, in cd/m².
        peak: f32,
    },
}

impl LevelScale {
    /// A percent graticule over `range` with `codes`.
    pub const fn percent(range: (f32, f32), codes: LevelCodes) -> Self {
        LevelScale::Percent { range, codes }
    }

    /// A graticule in cd/m² up to `peak`.
    pub const fn nits(peak: f32) -> Self {
        LevelScale::Nits { peak }
    }
}

/// The style of a level plot.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LevelPlotStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
}

/// The waveform or parade intensity on `data.scope`, counts scaled by `gain`, over a graticule in the frame's scale; a
/// parade splits the plot into one panel per channel.
#[allow(dead_code)] // P3(monitors-w9): mn.M16
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct LevelPlot<'a> {
    #[common]
    common: Common,
    frame: LevelFrame<'a>,
    scale: LevelScale,
    /// A multiplier of the counts' ink; 1 by default.
    #[prop]
    gain: f32,
}

impl<'a> LevelPlot<'a> {
    /// A plot of `frame` named `label`, graticule in `scale`.
    pub fn new(label: impl Into<Label>, frame: LevelFrame<'a>, scale: LevelScale) -> Self {
        let _ = (label, frame, scale);
        todo!("mn.M16")
    }
}

impl Component for LevelPlot<'_> {
    const ROLE: Role = Role::IMAGE;
    type Style = LevelPlotStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: LevelPlotStyleKey) -> LevelPlotStyle {
        let _ = (cx, key);
        todo!("mn.M16")
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        let _ = cx;
        todo!("mn.M16")
    }
}
