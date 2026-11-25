//! [`SlipMonitor`]: the four pictures of a slip: the new In and Out large, the neighbours half size over the outer
//! corners, and the offset bar.

use craft_behavior::Metrics;
use craft_ui::contract::{Common, Component, Cx, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, StyleCx};
use egui::{Response, TextureId, Vec2};

/// One frame of a [`SlipMonitor`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SlipFrame {
    /// The frame's texture and size in pixels; none shows the placeholder or the gap word.
    pub frame: Option<(TextureId, Vec2)>,
    /// The frame's timecode.
    pub timecode: Label,
    /// The frame's clip name.
    pub name: Label,
    /// The text shown with no frame, such as a sound-only clip's name.
    pub placeholder: Option<Label>,
}

impl SlipFrame {
    /// A frame with its timecode and clip name, and no placeholder.
    pub fn new(frame: Option<(TextureId, Vec2)>, timecode: impl Into<Label>, name: impl Into<Label>) -> Self {
        let _ = (frame, timecode, name);
        todo!("mn.M13")
    }

    /// The text shown with no frame.
    #[must_use]
    pub fn placeholder(self, placeholder: impl Into<Label>) -> Self {
        let _ = (self, placeholder);
        todo!("mn.M13")
    }
}

craft_ui::words! {
    /// The words of the slip monitor.
    #[non_exhaustive]
    pub struct SlipWords {
        gap: "slip.gap" = "Gap";
        at_limit: "slip.atLimit" = "at limit";
    }
}

/// The style of a slip monitor.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SlipMonitorStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
}

/// Display only: the new In and Out large, the neighbours half size over the outer corners, and an offset bar in warn
/// and bad tones.
#[allow(dead_code)] // P3(monitors-w5): mn.M13
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct SlipMonitor<'a> {
    #[common]
    common: Common,
    frames: [SlipFrame; 4],
    /// The offset bar's label and its frames.
    #[prop]
    offset: (Label, i64),
    /// Whether the slip is at its limit.
    #[prop]
    at_limit: bool,
    #[allow(clippy::type_complexity)]
    _lifetime: std::marker::PhantomData<&'a ()>,
}

impl<'a> SlipMonitor<'a> {
    /// A monitor named `label` of the neighbour before, the new In, the new Out and the neighbour after.
    pub fn new(label: impl Into<Label>, before: SlipFrame, new_in: SlipFrame, new_out: SlipFrame, after: SlipFrame) -> Self {
        let _ = (label, before, new_in, new_out, after);
        todo!("mn.M13")
    }
}

impl Component for SlipMonitor<'_> {
    const ROLE: Role = Role::IMAGE;
    type Style = SlipMonitorStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: SlipMonitorStyleKey) -> SlipMonitorStyle {
        let _ = (cx, key);
        todo!("mn.M13")
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        let _ = cx;
        todo!("mn.M13")
    }
}
