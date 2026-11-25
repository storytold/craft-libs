//! [`WaveformStrip`]: a monitor's min/max waveform inside a [`TimelineView`](super::TimelineView).

use craft_behavior::Metrics;
use craft_ui::contract::{Bind, Common, Component, Cx, EditResponse, Outcome, Role};
use craft_ui::runtime::drag::DragPreview;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, StyleCx};
use egui::Response;

use crate::time::Tick;

/// The waveform a [`WaveformStrip`] draws.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum WaveData<'a> {
    /// Still being computed.
    Pending,
    /// No sound.
    Silent,
    /// Min and max per bucket.
    #[non_exhaustive]
    Buckets {
        /// The `(min, max)` of each bucket.
        pairs: &'a [(f32, f32)],
        /// The seconds a bucket covers.
        bucket: f64,
        /// The time of the first bucket.
        start: Tick,
    },
}

impl<'a> WaveData<'a> {
    /// Buckets of `pairs`, each `bucket` seconds from `start`.
    pub fn buckets(pairs: &'a [(f32, f32)], bucket: f64, start: Tick) -> Self {
        let _ = (pairs, bucket, start);
        todo!("mn.M10")
    }
}

craft_ui::words! {
    /// The words of the waveform strip.
    #[non_exhaustive]
    pub struct WaveformWords {
        pending: "waveform.pending" = "Waveform pending";
        silent: "waveform.silent" = "No sound";
    }
}

/// The style of a waveform strip.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct WaveformStripStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
}

/// What [`WaveformStrip`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct WaveformStripOutput {
    /// The strip's response; `response.drag_started()` says the drag source began.
    pub response: Response,
    /// The playhead a press or horizontal drag scrubbed.
    pub playhead: EditResponse<Tick>,
}

impl Outcome for WaveformStripOutput {
    type Value = Tick;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Min and max columns per device column, with the In/Out shade and the playhead. A press or horizontal drag scrubs; a
/// vertical drag past the slop starts the drag source once.
#[allow(dead_code)] // P3(monitors-w5): mn.M10
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct WaveformStrip<'a> {
    #[common]
    common: Common,
    data: WaveData<'a>,
    /// The In and Out marks.
    #[prop]
    in_out: (Option<Tick>, Option<Tick>),
    /// The playhead the strip scrubs.
    #[prop]
    playhead: Bind<'a, Tick>,
}

impl<'a> WaveformStrip<'a> {
    /// A strip named `label` of `data`.
    pub fn new(label: impl Into<Label>, data: WaveData<'a>) -> Self {
        let _ = (label, data);
        todo!("mn.M10")
    }

    /// The drag a vertical drag starts: `payload` shown as `preview`.
    #[must_use]
    pub fn drag_source<P: Clone + Send + Sync + 'static>(self, payload: P, preview: DragPreview) -> Self {
        let _ = (self, payload, preview);
        todo!("mn.M10")
    }
}

impl Component for WaveformStrip<'_> {
    const ROLE: Role = Role::IMAGE;
    type Style = WaveformStripStyle;
    type Output = WaveformStripOutput;

    fn style(cx: &StyleCx<'_>, key: WaveformStripStyleKey) -> WaveformStripStyle {
        let _ = (cx, key);
        todo!("mn.M10")
    }

    fn finish(self, cx: Cx<'_, Self>) -> WaveformStripOutput {
        let _ = cx;
        todo!("mn.M10")
    }
}
