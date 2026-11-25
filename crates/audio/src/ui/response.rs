//! The response plot: a curve over a frequency or linear grid, with draggable nodes.

use std::ops::RangeInclusive;
use std::sync::Arc;

use craft_behavior::Mixed;
use craft_ui::contract::{Bind, Common, EditResponse, Props};
use craft_ui::runtime::env::Label;
use egui::{Response, Ui};

/// The curve of a plot: the y value at an x value, or `None` where it has none.
#[allow(dead_code)] // P3(audio-w4): au.C21
pub struct PlotCurve<'a>(Box<dyn Fn(f64) -> Option<f64> + 'a>);

impl<'a> PlotCurve<'a> {
    /// The curve that samples `curve`.
    pub fn new(curve: impl Fn(f64) -> Option<f64> + 'a) -> Self {
        PlotCurve(Box::new(curve))
    }
}

/// A plot on the sunken surface with a log-frequency or linear grid, its curve sampled per device column into
/// `data.series[series]` (`series` 0 to 7), an optional diagonal and optional corner captions. Each [`PlotNode`] is a
/// child leaf component shown with its own `Bind`. Frequency and level are physical axes, so the plot does not mirror
/// in RTL.
// P3(audio-w4): au.C21: the `Component` derive and impl are written with the body.
#[must_use = "show the plot with `show`"]
#[allow(dead_code)] // P3(audio-w4): au.C21
#[derive(Props)]
pub struct ResponsePlot<'a> {
    common: Common,
    x: PlotAxis,
    y: RangeInclusive<f64>,
    /// The distance between horizontal grid lines.
    #[prop]
    y_step: f64,
    /// Whether the y axis shows labels.
    #[prop]
    y_labels: bool,
    /// The curve, sampled per device column.
    #[prop(func = "Fn(f64) -> Option<f64>")]
    curve: Option<PlotCurve<'a>>,
    /// The `data.series` entry (0 to 7) the curve paints with.
    #[prop]
    series: u8,
    /// Whether the diagonal shows.
    #[prop]
    diagonal: bool,
    /// The captions of the two corners.
    #[prop]
    corner_labels: Option<(Label, Label)>,
    nodes: Vec<PlotNode<'a>>,
}

impl<'a> ResponsePlot<'a> {
    /// A plot named `label` with the x axis `x` and the y range `y`.
    pub fn new(label: impl Into<Label>, x: PlotAxis, y: RangeInclusive<f64>) -> Self {
        let _ = (label.into(), x, y);
        todo!("au.C21")
    }

    /// Sets the draggable nodes.
    pub fn nodes(self, nodes: Vec<PlotNode<'a>>) -> Self {
        let _ = nodes;
        todo!("au.C21")
    }

    /// Draws the plot and reports each node's gestures.
    pub fn show(self, ui: &mut Ui) -> ResponsePlotOutput {
        let _ = ui;
        todo!("au.C21")
    }
}

/// The x axis of a plot.
#[derive(Clone, Debug, PartialEq)]
pub enum PlotAxis {
    /// A logarithmic frequency axis.
    LogFrequency,
    /// A linear axis over this range.
    Linear(RangeInclusive<f64>),
}

/// A ring with its label on a plot. A drag moves it (only along x with `fixed_y`) as one gesture, and Escape cancels; its
/// key is `<plot key>.<key>`.
#[allow(dead_code)] // P3(audio-w4): au.C22
pub struct PlotNode<'a> {
    key: Arc<str>,
    label: Label,
    value: Bind<'a, [Mixed<f64>; 2]>,
    on: bool,
    fixed_y: bool,
}

impl<'a> PlotNode<'a> {
    /// A node with `key` and `label` editing `value`.
    pub fn new(key: impl Into<Arc<str>>, label: impl Into<Label>, value: Bind<'a, [Mixed<f64>; 2]>) -> Self {
        let _ = (key.into(), label.into(), value);
        todo!("au.C22")
    }

    /// Whether the node is on.
    pub fn on(self, on: bool) -> Self {
        let _ = on;
        todo!("au.C22")
    }

    /// Keeps the node's y value: a drag moves it along x only.
    pub fn fixed_y(self) -> Self {
        todo!("au.C22")
    }
}

/// What [`ResponsePlot::show`] returns.
#[non_exhaustive]
pub struct ResponsePlotOutput {
    /// The plot's response.
    pub response: Response,
    /// One output per node, in the order given.
    pub nodes: Vec<NodeOutput>,
}

/// What one node did this pass.
#[non_exhaustive]
pub struct NodeOutput {
    /// The drag's edit.
    pub edit: EditResponse<[Mixed<f64>; 2]>,
    /// The wheel notches over the node.
    pub wheel: i32,
    /// Whether the node was double-clicked.
    pub toggled: bool,
}
