//! [`TrimMonitor`]: the two pictures of a trim, with the moving side outlined, the counters and the buttons.

use craft_behavior::Metrics;
use craft_ui::contract::{Common, Component, Cx, Outcome, Pattern, Props, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, StyleCx};
use egui::{Response, TextureId, Ui, Vec2};
use std::sync::Arc;

use super::DragEvent;
use crate::clips::TrimKind;

/// The side of the cut a trim drag grabbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrimSide {
    /// The outgoing picture.
    Outgoing,
    /// The incoming picture.
    Incoming,
    /// The roll band between them.
    Both,
}

/// One picture of a [`TrimMonitor`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TrimPicture {
    /// The picture's texture and size in pixels.
    pub frame: Option<(TextureId, Vec2)>,
    /// The picture's header.
    pub header: Label,
    /// The text shown with no frame.
    pub placeholder: Option<Label>,
}

impl TrimPicture {
    /// A picture under `header`, with no placeholder.
    pub fn new(frame: Option<(TextureId, Vec2)>, header: impl Into<Label>) -> Self {
        let _ = (frame, header);
        todo!("mn.M12")
    }

    /// The text shown with no frame.
    #[must_use]
    pub fn placeholder(self, placeholder: impl Into<Label>) -> Self {
        let _ = (self, placeholder);
        todo!("mn.M12")
    }
}

/// A button of the trim monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrimButton {
    /// Play around the cut.
    PlayAround,
    /// Trim back by this many frames.
    Back(i64),
    /// Trim forward by this many frames.
    Forward(i64),
    /// Apply the default transitions.
    DefaultTransitions,
    /// Leave trim mode.
    Exit,
}

craft_ui::words! {
    /// The words of the trim monitor.
    #[non_exhaustive]
    pub struct TrimWords {
        outgoing: "trim.outgoing" = "Outgoing";
        incoming: "trim.incoming" = "Incoming";
        roll: "trim.roll" = "Roll";
        exit: "trim.exit" = "Exit Trim Mode";
    }
}

/// The style of a trim monitor.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TrimMonitorStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
}

/// What [`TrimMonitor`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct TrimMonitorOutput {
    /// The monitor's response.
    pub response: Response,
    /// A horizontal drag in whole frames, with the part it began on.
    pub shift: Option<(TrimSide, DragEvent<i64>)>,
    /// The button pressed.
    pub button: Option<TrimButton>,
}

impl Outcome for TrimMonitorOutput {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Two pictures with headers, the moving side outlined in the tone of the trim (bad for ripple, warn for every other
/// kind), the counters and the buttons. A horizontal drag reports whole frames with the part it began on.
#[must_use = "show the monitor with `show`"]
#[allow(dead_code)] // P3(monitors-w7): mn.M12
#[derive(Pattern, Props)]
pub struct TrimMonitor<'a> {
    label: Label,
    outgoing: TrimPicture,
    incoming: TrimPicture,
    side: TrimSide,
    kind: TrimKind,
    /// The counters' texts: outgoing, cut and incoming.
    #[prop]
    counters: (Label, Label, Label),
    /// The frames a step button moves.
    #[prop]
    step: i64,
    /// The dynamic-trim label, shown while `Some`.
    #[prop]
    dynamic: Option<Label>,
    /// Whether Play Around is playing.
    #[prop]
    playing_around: bool,
    automation_key: Option<Arc<str>>,
    _lifetime: std::marker::PhantomData<&'a ()>,
}

impl<'a> TrimMonitor<'a> {
    /// A monitor named `label` of the `outgoing` and `incoming` pictures, with `side` moving by `kind`.
    pub fn new(label: impl Into<Label>, outgoing: TrimPicture, incoming: TrimPicture, side: TrimSide, kind: TrimKind) -> Self {
        let _ = (label, outgoing, incoming, side, kind);
        todo!("mn.M12")
    }

    /// The monitor's script name; each child is keyed `<key>.<part>`.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// Shows the monitor.
    pub fn show(self, ui: &mut Ui) -> TrimMonitorOutput {
        let _ = (self, ui);
        todo!("mn.M12")
    }
}

/// The drag leaf of a [`TrimMonitor`]: the pictures' parts a horizontal drag begins on.
#[allow(dead_code)] // P3(monitors-w7): mn.M12
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
struct TrimDrag {
    #[common]
    common: Common,
}

impl Component for TrimDrag {
    const ROLE: Role = Role::GROUP;
    type Style = TrimMonitorStyle;
    type Output = TrimMonitorOutput;

    fn style(cx: &StyleCx<'_>, key: TrimDragStyleKey) -> TrimMonitorStyle {
        let _ = (cx, key);
        todo!("mn.M12")
    }

    fn finish(self, cx: Cx<'_, Self>) -> TrimMonitorOutput {
        let _ = cx;
        todo!("mn.M12")
    }
}
