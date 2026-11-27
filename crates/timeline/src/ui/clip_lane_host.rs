//! A standalone component hosting the shared clip-lane interaction.

use craft_behavior::{Axis, Metrics, Sense};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, Outcome, PaintUi, PartsCx, Props as _, Role,
};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Rect, Response, Vec2};

use super::{ClipLane, ClipLaneEvents, ClipLook, time_axis};
use crate::clips::ClipEdit;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// Style of a standalone clip lane.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ClipLaneHostStyle {
    #[style(metrics)]
    metrics: Metrics,
    clip: ClipLook,
    height: f32,
}

/// A clip lane hosted outside a track stack, inside a `TimelineView`.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct ClipLaneHost<'a> {
    #[common]
    common: Common,
    lane: ClipLane<'a>,
    edit: Bind<'a, ClipEdit>,
    events: ClipLaneEvents,
}

impl<'a> ClipLaneHost<'a> {
    /// Hosts `lane`, reporting edits through `edit`.
    pub fn new(label: impl Into<Label>, lane: ClipLane<'a>, edit: Bind<'a, ClipEdit>) -> Self {
        Self { common: Common::new(), lane, edit, events: ClipLaneEvents::default() }.label(label)
    }
}

/// A standalone lane's edit and other interaction events.
#[derive(Debug)]
#[non_exhaustive]
pub struct ClipLaneHostOutput {
    /// The lane's edit gesture.
    pub edit: EditResponse<ClipEdit>,
    /// Its selection, context and other events.
    pub events: ClipLaneEvents,
}

impl Outcome for ClipLaneHostOutput {
    type Value = ClipEdit;
    fn response(&self) -> &Response {
        &self.edit.response
    }
}

impl Component for ClipLaneHost<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = ClipLaneHostStyle;
    type Output = ClipLaneHostOutput;

    fn style(cx: &StyleCx<'_>, _: ClipLaneHostStyleKey) -> Self::Style {
        ClipLaneHostStyle { metrics: Metrics::new(), clip: ClipLook::of(cx), height: cx.control().height }
    }
    fn sense(&self) -> Sense {
        Sense::empty()
    }
    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(0.0, cx.style.height)
    }
    fn bind(&mut self) -> Option<BindMut<'_, ClipEdit>> {
        Some(self.edit.reborrow())
    }
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        if let Some(axis) = time_axis(&cx.env) {
            self.lane.parts(rect, &axis, &cx.style.clip, cx);
        }
    }
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(axis) = time_axis(&cx.env) {
            let look = cx.style.clip.clone();
            self.events = self.lane.update(cx.rect, &axis, &look, cx);
        }
    }
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(axis) = time_axis(&cx.env) {
            self.lane.access(access, cx.rect, &axis, &cx.style.clip);
        }
    }
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some(axis) = time_axis(&cx.env) {
            self.lane.paint(ui, cx.rect, &axis, &cx.style.clip, cx);
        }
    }
    fn finish(self, cx: Cx<'_, Self>) -> Self::Output {
        ClipLaneHostOutput { edit: cx.edit_response(), events: self.events }
    }
}
