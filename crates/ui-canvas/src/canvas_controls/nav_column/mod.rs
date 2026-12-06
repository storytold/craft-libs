//! `NavColumn`: a column of press-and-drag buttons beside the canvas, a canvas control.

use crate::contract::{Common, Component, Cx, MeasureCx, NoValue, Outcome, Props as _, Role};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, StyleCx};
use craft_behavior::{GesturePhase, IconId, Input, Metrics};
use egui::{Response, Vec2};
use std::borrow::Cow;

/// One button of a [`NavColumn`]: an icon and the name it carries.
#[derive(Clone, Debug)]
pub struct NavColumnButton {
    #[allow(dead_code)] // P3(viewport-w3): vp.C6
    icon: IconId,
    #[allow(dead_code)] // P3(viewport-w3): vp.C6
    label: Label,
}

impl NavColumnButton {
    /// A button showing `icon`, named `label`.
    pub fn new(icon: IconId, label: impl Into<Label>) -> Self {
        NavColumnButton { icon, label: label.into() }
    }
}

/// A drag on one button of a [`NavColumn`] in a pass.
#[derive(Clone, Copy, Debug)]
pub struct NavDrag {
    /// The index of the pressed button.
    pub button: usize,
    /// `Begin` at the press, `Update` with the pass delta, `Commit` at the release, `Cancel` on Escape, blur or removal.
    pub phase: GesturePhase,
    /// How far the pointer moved in this pass, in screen points.
    pub delta: Vec2,
}

/// What a navigation column reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct NavColumnOutput {
    /// The column's response.
    pub response: Response,
    /// The drag on a button in this pass; `None` while no button is pressed.
    pub drag: Option<NavDrag>,
}

impl Outcome for NavColumnOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The style of a navigation column.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct NavColumnStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// A token-sized column of press-and-drag buttons: Begin at the press, Update with the pass delta, Commit at the
/// release, and Cancel on Escape, blur or removal. The pressed button takes the accent plate. The buttons are a `Cow`
/// because the furniture builds translated buttons each pass and hands the column to `Placed`, which boxes its child:
/// a borrow of a local would not outlive it, so the host passes an owned `Vec`. The output comes back through
/// `Placed::with_output`.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct NavColumn<'a> {
    #[common]
    common: Common,
    #[allow(dead_code)] // P3(viewport-w3): vp.C6
    buttons: Cow<'a, [NavColumnButton]>,
}

impl<'a> NavColumn<'a> {
    /// A column named `label` of `buttons`, top to bottom.
    pub fn new(label: impl Into<Label>, buttons: impl Into<Cow<'a, [NavColumnButton]>>) -> Self {
        NavColumn { common: Common::new(), buttons: buttons.into() }.label(label)
    }
}

impl Component for NavColumn<'_> {
    const ROLE: Role = Role::GROUP;
    const INPUT: Input = Input::Pointer;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = NavColumnStyle;
    type Output = NavColumnOutput;

    fn style(_: &StyleCx<'_>, _: NavColumnStyleKey) -> NavColumnStyle {
        NavColumnStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn finish(self, _: Cx<'_, Self>) -> NavColumnOutput {
        todo!("vp.C6")
    }
}
