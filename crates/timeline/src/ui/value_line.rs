//! [`ValueLine`]: a 0 to 1 position line over a clip or a track, with keys, run by the [`ClipLane`](super::ClipLane)
//! that hosts it. A host-driven helper with the `parts`, `update` and `paint` shape of the lane's, not a component.

use craft_behavior::EditEvent;
use craft_ui::contract::{Component, ContentPainter, Cx, PaintUi, PartsCx};
use craft_ui::style::StyleCx;
use egui::{Pos2, Rect};

use super::clips::LineOwner;
use super::view::TimeAxis;
use crate::model::ValueLineInfo;
use crate::time::Tick;

/// What a drag of a value line or its keys reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ValueLineEdit {
    /// The line's level moved, between two keys or over the whole line.
    #[non_exhaustive]
    Level {
        /// The keys the level moved between; `None` moves the whole line.
        between: Option<(Tick, Tick)>,
        /// The new position, 0 to 1.
        position: f32,
    },
    /// A key moved in time and position.
    #[non_exhaustive]
    MoveKey {
        /// Where the key was.
        from: Tick,
        /// Where it is now.
        to: Tick,
        /// Its new position.
        position: f32,
    },
    /// A key was added.
    #[non_exhaustive]
    AddKey {
        /// The key's time.
        at: Tick,
        /// The key's position.
        position: f32,
    },
    /// A key was deleted.
    #[non_exhaustive]
    DeleteKey {
        /// The key's time.
        at: Tick,
    },
}

/// What a [`ValueLine`] reports in a pass.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ValueLineEvents {
    /// The drag, as one gesture.
    pub edit: Option<EditEvent<ValueLineEdit>>,
    /// A key asked for its menu: its time, a rect at the place to open it and the pointer's position.
    pub context: Option<(Tick, Rect, Option<Pos2>)>,
}

/// The colours of a value line, built in the style hook of the row that hosts the lane.
#[derive(Clone, Debug, PartialEq)]
pub struct ValueLineLook {
    _private: (),
}

impl ValueLineLook {
    /// The look the tokens give: the line in `color.overlay.line` over a `surface.canvas` shadow, keys in
    /// `text.on_strong`, a hovered key in `accent.solid`.
    pub fn of(cx: &StyleCx<'_>) -> Self {
        let _ = cx;
        todo!("tl.T30")
    }
}

/// One value line: a click with `adding` adds a frame-snapped key, a line drag moves the level, a key drag moves it in
/// time and value, Delete removes the focused key and Escape cancels.
#[allow(dead_code)] // P3(timeline-w6): tl.T28
pub struct ValueLine<'a> {
    owner: LineOwner,
    info: ValueLineInfo<'a>,
    band: Rect,
}

impl<'a> ValueLine<'a> {
    /// The line `info` of `owner`, in `band`.
    pub fn new(owner: LineOwner, info: ValueLineInfo<'a>, band: Rect) -> Self {
        let _ = (owner, info, band);
        todo!("tl.T28")
    }

    /// Registers the line's parts: the line and each key.
    pub fn parts<C: Component>(&self, axis: &TimeAxis, look: &ValueLineLook, adding: bool, cx: &mut PartsCx<'_, C>) {
        let _ = (axis, look, adding, cx);
        todo!("tl.T28")
    }

    /// Turns the pass's presses on the line into the edit.
    pub fn update<C: Component>(&mut self, axis: &TimeAxis, look: &ValueLineLook, adding: bool, cx: &mut Cx<'_, C>) -> ValueLineEvents {
        let _ = (axis, look, adding, cx);
        todo!("tl.T28")
    }

    /// Paints the line and its keys.
    pub fn paint<C: ContentPainter>(&self, ui: &mut PaintUi<'_>, axis: &TimeAxis, look: &ValueLineLook, cx: &Cx<'_, C>) {
        let _ = (ui, axis, look, cx);
        todo!("tl.T28")
    }
}
