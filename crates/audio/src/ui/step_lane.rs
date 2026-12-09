//! A row of steps: toggles or bars, grouped in beats and bars.

use std::ops::RangeInclusive;

use craft_behavior::{EditEvent, Metrics, Sense};
use craft_ui::contract::{Common, Component, Cx, MeasureCx, NoValue, Outcome, PaintUi, Props, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Rect, Response, Vec2};

/// The style of a step lane.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct StepLaneStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// One row of steps, each beat a shaded group alternating within the bar, each bar restarting the shade. Each step is a
/// focusable part with automation key `<key>.step<n>` (`n` from 0) and access name `<label>, step <n + 1>`.
#[must_use = "show the lane"]
#[derive(Component, Props)]
pub struct StepLane<'a> {
    #[common]
    common: Common,
    #[allow(dead_code)] // P3(rack-mixer-w1): rm.R1
    steps: StepCells<'a>,
    /// How the steps group into beats and bars.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w1): rm.R1
    beats: BeatGroups,
    /// How a step looks.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w1): rm.R1
    face: StepFace,
    /// The range a bar step's value runs over.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w1): rm.R1
    value_range: RangeInclusive<f64>,
}

impl<'a> StepLane<'a> {
    /// A lane named `label` of `steps`.
    pub fn new(label: impl Into<Label>, steps: StepCells<'a>) -> Self {
        let _ = (label.into(), steps);
        todo!("rm.R1")
    }
}

/// The steps of a lane.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum StepCells<'a> {
    /// On or off steps.
    Toggles(&'a [bool]),
    /// Steps with a value; `None` is a step with no bar and takes no edit.
    Values(&'a [Option<f64>]),
}

/// How a lane's steps group into beats and bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BeatGroups {
    /// The steps in a beat.
    pub per_beat: usize,
    /// The steps in a bar.
    pub per_bar: usize,
}

impl BeatGroups {
    /// Groups of `per_beat` steps in bars of `per_bar`; zero reads as 1.
    pub fn new(per_beat: usize, per_bar: usize) -> Self {
        let _ = (per_beat, per_bar);
        todo!("rm.R3")
    }
}

/// How a lane's steps look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StepFace {
    /// Lit when on.
    #[default]
    Toggles,
    /// Bars filled from the bottom.
    Bars,
    /// Bars filled from the centre line.
    SignedBars,
}

/// The change one press made to a lane.
#[derive(Clone, Debug, PartialEq)]
pub struct StepEdit {
    /// The changed steps and their new values.
    pub changed: Vec<(usize, StepValue)>,
}

/// A step's new value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StepValue {
    /// A toggle step on or off.
    On(bool),
    /// A bar step's value.
    Value(f64),
}

/// What a step lane reported this pass.
#[non_exhaustive]
pub struct StepLaneOutput {
    /// The lane's response.
    pub response: Response,
    /// The gesture's edit: one press is one gesture.
    pub edit: Option<EditEvent<StepEdit>>,
    /// The rects of the shown steps, by index.
    pub places: Vec<(usize, Rect)>,
}

impl Outcome for StepLaneOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl Component for StepLane<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = StepLaneStyle;
    type Output = StepLaneOutput;

    fn style(_cx: &StyleCx<'_>, _: StepLaneStyleKey) -> StepLaneStyle {
        todo!("rm.R1")
    }

    fn measure(&mut self, _cx: &MeasureCx<'_, Self>) -> Vec2 {
        todo!("rm.R1")
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, _ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>) {
        todo!("rm.R1")
    }

    fn finish(self, _cx: Cx<'_, Self>) -> StepLaneOutput {
        todo!("rm.R5")
    }
}
