//! [`OffsetHandles`]: draggable offsets of a closed outline, as a canvas control.

use craft_behavior::Metrics;
use craft_behavior::kurbo::Point;
use craft_ui::contract::{Bind, Common, Component, Cx, EditResponse, Outcome, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, StyleCx};
use egui::Response;

/// The mark an offset handle is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OffsetMark {
    /// A circle.
    Circle,
    /// A diamond.
    Diamond,
}

/// Which side of the outline an offset handle's stem stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OffsetPlace {
    /// The top of the outline.
    Top,
    /// The bottom of the outline.
    Bottom,
}

/// One offset of a closed outline: a drag along the outward normal makes the value `value + rate × along`, clamped at
/// `min`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct OffsetHandle {
    /// The handle's key.
    pub key: u64,
    /// The handle's accessible name.
    pub name: Label,
    /// The offset's value.
    pub value: f64,
    /// The distance of the handle from the outline, in document units.
    pub distance: f64,
    /// How much the value changes per document unit along the normal; 1 by default.
    pub rate: f64,
    /// The least the value takes, if any.
    pub min: Option<f64>,
    /// The mark the handle is drawn with.
    pub mark: OffsetMark,
    /// The side its stem stands on.
    pub place: OffsetPlace,
}

impl OffsetHandle {
    /// A handle `key` named `name` with `value` at `distance` from the outline; `rate` 1 and no `min`.
    pub fn new(key: u64, name: impl Into<Label>, value: f64, distance: f64, mark: OffsetMark, place: OffsetPlace) -> Self {
        let _ = (key, name, value, distance, mark, place);
        todo!("ef.C36")
    }

    /// The change of the value per document unit along the normal.
    pub fn rate(self, rate: f64) -> Self {
        let _ = (self, rate);
        todo!("ef.C36")
    }

    /// The least the value takes.
    pub fn min(self, min: f64) -> Self {
        let _ = (self, min);
        todo!("ef.C36")
    }
}

/// The style of the offset handles.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct OffsetHandlesStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
}

/// What [`OffsetHandles`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct OffsetHandlesOutput {
    /// This pass's edit of the handles.
    pub edit: EditResponse<Vec<OffsetHandle>>,
    /// The handle a drag changed this pass, with its new value.
    pub changed: Option<(u64, f64)>,
}

impl Outcome for OffsetHandlesOutput {
    type Value = Vec<OffsetHandle>;

    fn response(&self) -> &Response {
        &self.edit.response
    }
}

/// Dashed contours and handles on stems over the outline of a closed path. A drag is one gesture with a readout; Escape
/// restores; each handle is one slider node.
#[allow(dead_code)] // P3(effects-w6): ef.C37
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct OffsetHandles<'a> {
    #[common]
    common: Common,
    outline: &'a [Point],
    handles: Bind<'a, Vec<OffsetHandle>>,
}

impl<'a> OffsetHandles<'a> {
    /// Handles named `label` over `outline`, editing `handles`.
    pub fn new(label: impl Into<Label>, outline: &'a [Point], handles: Bind<'a, Vec<OffsetHandle>>) -> Self {
        let _ = (label, outline, handles);
        todo!("ef.C37")
    }
}

impl Component for OffsetHandles<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = OffsetHandlesStyle;
    type Output = OffsetHandlesOutput;

    fn style(cx: &StyleCx<'_>, key: OffsetHandlesStyleKey) -> OffsetHandlesStyle {
        let _ = (cx, key);
        todo!("ef.C37")
    }

    fn finish(self, cx: Cx<'_, Self>) -> OffsetHandlesOutput {
        let _ = cx;
        todo!("ef.C37")
    }
}

/// The contour of `points` moved outward by `by`.
#[allow(dead_code)] // P3(effects-w6): ef.C37
pub(crate) fn offset_contour(points: &[Point], by: f64) -> Vec<Point> {
    let _ = (points, by);
    todo!("ef.C37")
}
