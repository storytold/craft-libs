//! [`AngleGrid`]: one letterboxed picture split into press cells with captions, for a multi-camera monitor.

use craft_behavior::Metrics;
use craft_ui::contract::{Bind, Common, Component, Cx, Outcome, Pattern, Props, Role};
use craft_ui::patterns::form_dialogs::PagerStep;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, StyleCx};
use egui::{Response, TextureId, Ui, Vec2};
use std::sync::Arc;

/// One cell of an [`AngleGrid`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AngleCell {
    /// The cell's caption.
    pub caption: Label,
    /// The cell's tooltip.
    pub tooltip: Option<Label>,
}

impl AngleCell {
    /// A cell captioned `caption`, with no tooltip.
    pub fn new(caption: impl Into<Label>) -> Self {
        let _ = caption;
        todo!("mn.M11")
    }

    /// The cell's tooltip.
    #[must_use]
    pub fn tooltip(self, tooltip: impl Into<Label>) -> Self {
        let _ = (self, tooltip);
        todo!("mn.M11")
    }
}

craft_ui::words! {
    /// The words of the angle grid: the Record chip's texts and its name.
    #[non_exhaustive]
    pub struct AngleWords {
        record: "angles.record" = "Record";
        recording: "angles.recording" = "REC";
        record_toggle: "angles.recordToggle" = "Multi-Camera Record On/Off";
    }
}

/// The style of an angle grid.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct AngleGridStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
}

/// What [`AngleGrid`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct AngleGridOutput {
    /// The grid's response.
    pub response: Response,
    /// The cell pressed, by its place in the cells, with the modifiers held.
    pub pressed: Option<(usize, craft_keymap::Mods)>,
    /// The pager's step.
    pub page: Option<PagerStep>,
}

impl Outcome for AngleGridOutput {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// One letterboxed picture split into press cells with captions; the active cell is outlined warn (bad while recording),
/// arrows rove the cells, and Enter presses the focused one.
#[must_use = "show the grid with `show`"]
#[allow(dead_code)] // P3(monitors-w6): mn.M11
#[derive(Pattern, Props)]
pub struct AngleGrid<'a> {
    label: Label,
    cells: &'a [AngleCell],
    cols: usize,
    rows: usize,
    /// The picture the cells split.
    #[prop]
    picture: Option<(TextureId, Vec2)>,
    /// The active cell.
    #[prop]
    active: Option<usize>,
    /// Whether the grid is recording.
    #[prop]
    recording: bool,
    /// The page shown and the page count, when there is more than one.
    #[prop]
    pager: Option<(usize, usize)>,
    /// The armed flag of the Record chip; without it no chip shows.
    #[prop]
    record: Option<Bind<'a, bool>>,
    automation_key: Option<Arc<str>>,
}

impl<'a> AngleGrid<'a> {
    /// A grid named `label` of `cells` in `cols` columns and `rows` rows.
    pub fn new(label: impl Into<Label>, cells: &'a [AngleCell], cols: usize, rows: usize) -> Self {
        let _ = (label, cells, cols, rows);
        todo!("mn.M11")
    }

    /// The grid's script name; its cells are keyed under it.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// Shows the grid.
    pub fn show(self, ui: &mut Ui) -> AngleGridOutput {
        let _ = (self, ui);
        todo!("mn.M11")
    }
}

/// The painted cells of an [`AngleGrid`].
#[allow(dead_code)] // P3(monitors-w6): mn.M11
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
struct AngleCells<'a> {
    #[common]
    common: Common,
    cells: &'a [AngleCell],
    cols: usize,
    rows: usize,
}

impl Component for AngleCells<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = AngleGridStyle;
    type Output = AngleGridOutput;

    fn style(cx: &StyleCx<'_>, key: AngleCellsStyleKey) -> AngleGridStyle {
        let _ = (cx, key);
        todo!("mn.M11")
    }

    fn finish(self, cx: Cx<'_, Self>) -> AngleGridOutput {
        let _ = cx;
        todo!("mn.M11")
    }
}
