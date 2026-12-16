//! Stories of `ResponsePlot`: a parametric equaliser's plot, a graphic equaliser's and a transfer plot.

use super::{NODE, PlotAxis, PlotCurve, PlotInk, PlotKind, PlotNode, ResponsePlot};
use craft_behavior::Mixed;
use craft_keymap::Mods;
use craft_ui::contract::Show as _;
use craft_ui::testing::{Drive, Grip, StoryData, StoryOutput, story};
use egui::Ui;

/// The bands of the parametric plot: a name and a frequency and level.
const BANDS: [(&str, f64, f64); 9] = [
    ("High pass", 40.0, 0.0),
    ("Low shelf", 100.0, 4.0),
    ("Band 1", 250.0, -3.0),
    ("Band 2", 500.0, 6.0),
    ("Band 3", 1_000.0, -6.0),
    ("Band 4", 2_000.0, 3.0),
    ("Band 5", 4_000.0, -2.0),
    ("High shelf", 8_000.0, 5.0),
    ("Low pass", 16_000.0, 0.0),
];
/// The bands that are switched off.
const OFF: [usize; 2] = [3, 6];
/// The bands whose level is fixed: the two passes.
const FIXED: [usize; 2] = [0, 8];

/// The curve of the plots: a bump of a few decibels around 1 kHz, none below 25 Hz.
fn bump(frequency: f64) -> Option<f64> {
    (frequency > 25.0).then(|| 6.0 * (-(frequency / 1_000.0).ln().powi(2)).exp())
}

/// An effect editor's curve in the accent (`PlotInk::Accent`), as an equaliser draws the response the user shapes,
/// rather than a series ink.
#[story(ResponsePlot<'static>, covers = [], drive = Drive::Never, title = "Curve in the accent")]
fn response_accent_curve(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    ResponsePlot::new("Response", PlotAxis::LogFrequency, -12.0..=12.0).curve(PlotCurve::new(bump, 0)).ink(PlotInk::Accent).show(ui).into()
}

/// The nine nodes of a parametric equaliser, two of them off, on the editor's taller plot (`PlotKind::Editor`); a drag
/// of a node changes its value.
#[story(ResponsePlot<'static>, covers = [Default], drive = Drive::DragChild(Grip::new(NODE)))]
fn response_parametric_eq(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (values, at) = data.value_at("bands", BANDS.map(|(_, frequency, level)| Mixed::each([frequency, level])));
    let nodes = values
        .iter_mut()
        .zip(BANDS)
        .enumerate()
        .map(|(i, (value, (name, ..)))| {
            let node = PlotNode::new(format!("band{i}"), name, at.bind(value)).on(!OFF.contains(&i));
            if FIXED.contains(&i) { node.fixed_y() } else { node }
        })
        .collect();
    ResponsePlot::new("Parametric equaliser", PlotAxis::LogFrequency, -30.0..=30.0)
        .y_step(12.0)
        .kind(PlotKind::Editor)
        .curve(PlotCurve::new(bump, 0))
        .nodes(nodes)
        .show(ui)
        .into()
}

/// One equaliser band whose Shift+drag scrubs its width (its Q): with Shift held the ring stays put and a drag up
/// narrows the band, down widens it.
#[story(ResponsePlot<'static>, covers = [], drive = Drive::DragChild(Grip::new(NODE)))]
fn response_band_width(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (state, at) = data.value_at("band", (Mixed::each([1_000.0, 6.0]), 0.7_f64));
    let (point, q) = state;
    let node = PlotNode::new("band", "Band 1", at.bind(point)).width(at.bind(q), Mods::SHIFT);
    ResponsePlot::new("Band", PlotAxis::LogFrequency, -24.0..=24.0)
        .y_step(12.0)
        .kind(PlotKind::Editor)
        .curve(PlotCurve::new(bump, 0))
        .nodes(vec![node])
        .show(ui)
        .into()
}

/// The curve alone, over a plot of ±24 dB.
#[story(ResponsePlot<'static>, covers = [], drive = Drive::Never)]
fn response_graphic_eq(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    ResponsePlot::new("Graphic equaliser", PlotAxis::LogFrequency, -24.0..=24.0).y_step(12.0).curve(PlotCurve::new(bump, 0)).show(ui).into()
}

/// The transfer plot of a compressor: a square over −60 to 0 dB on both axes, with its diagonal and corner captions.
#[story(ResponsePlot<'static>, covers = [], drive = Drive::Never)]
fn response_transfer(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let range = -60.0..=0.0;
    let knee = |input: f64| Some(if input > -24.0 { -24.0 + (input + 24.0) / 3.0 } else { input });
    ResponsePlot::new("Transfer", PlotAxis::Linear(range.clone()), range)
        .y_step(12.0)
        .y_labels(false)
        .diagonal(true)
        .series(1)
        .corner_labels(("out".into(), "in".into()))
        .curve(PlotCurve::new(knee, 0))
        .show(ui)
        .into()
}

/// An output scope's trace (`PlotKind::Trace`): 256 samples of a decaying tone over their index, a control high with
/// no grid, labels or nodes; the curve reads linearly between the samples.
#[story(ResponsePlot<'static>, covers = [], drive = Drive::Never)]
fn response_plot_trace(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    const SAMPLES: usize = 256;
    let samples: Vec<f64> = (0..SAMPLES).map(|i| (i as f64 * 0.3).sin() * (-(i as f64) / 160.0).exp()).collect();
    let at = move |index: f64| {
        let low = index.floor().clamp(0.0, (SAMPLES - 1) as f64) as usize;
        let high = (low + 1).min(SAMPLES - 1);
        let along = index - low as f64;
        Some(samples[low] + (samples[high] - samples[low]) * along)
    };
    ResponsePlot::new("Output scope", PlotAxis::Linear(0.0..=(SAMPLES - 1) as f64), -1.0..=1.0)
        .kind(PlotKind::Trace)
        .curve(PlotCurve::new(at, 0))
        .show(ui)
        .into()
}
