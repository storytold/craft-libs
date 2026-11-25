//! Level meters: one bar over a dBFS range, and the bridge of several beside a dB scale.

use std::ops::RangeInclusive;

use craft_behavior::Axis;
use craft_ui::contract::{Common, Props};
use craft_ui::runtime::env::Label;

/// A bar over a dBFS range (default −60…0) filled from its start, each stretch in its zone's tone, with a peak line and an
/// optional clip light at the bar's end. Thickness and well come from `craft_ui::display::bar_track`, so this crate does no
/// token arithmetic; nothing carries between passes; the AccessKit role is `Role::METER`.
// P3(widgets-w3): wd.C11: the `Component` derive and impl are written with the body.
#[must_use = "show the meter"]
#[allow(dead_code)] // P3(widgets-w3): wd.C11
#[derive(Props)]
pub struct LevelMeter {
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
}

impl LevelMeter {
    /// A meter named `label` at `level` dBFS.
    pub fn new(label: impl Into<Label>, level: f32) -> Self {
        let _ = (label.into(), level);
        todo!("wd.C11")
    }

    /// Sets the peak line, in dBFS.
    pub fn peak(self, peak: f32) -> Self {
        let _ = peak;
        todo!("wd.C11")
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
        let _ = (warn, bad);
        todo!("wd.C12")
    }
}

impl Default for MeterZones {
    /// −12 dB and −3 dB.
    fn default() -> Self {
        todo!("wd.C12")
    }
}

/// Meters side by side with a dB scale (a step: the first of `steps` whose labels do not overlap), the names under them
/// when tall enough and an optional M/S/I/TP readout box. One `arrange(room, cx)`; nothing overlaps. Keys are
/// `<key>.channel.<name>`, `<key>.scale` and `<key>.loudness`.
// P3(widgets-w3): au.C17: the `Component` derive and impl are written with the body.
#[must_use = "show the bridge"]
#[allow(dead_code)] // P3(widgets-w3): au.C17
#[derive(Props)]
pub struct MeterBridge<'a> {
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

impl<'a> MeterBridge<'a> {
    /// A bridge over `channels`.
    pub fn new(channels: &'a [ChannelLevel]) -> Self {
        let _ = channels;
        todo!("au.C17")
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
