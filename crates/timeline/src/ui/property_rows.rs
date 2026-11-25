//! [`PropertyRows`]: a scrolling collection of property rows (groups, properties, plain and detail rows) over a shared
//! time axis, with a keyframe lane in each property row.

use std::ops::Deref;
use std::sync::Arc;

use craft_behavior::{EditEvent, Selection, SelectionChange};
use craft_ui::contract::{Bind, CollectionResponse};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Label;
use egui::Ui;

use super::keyframes::{KeyframeId, KeyframeMark};
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::TimeFormat;

/// A row's stable key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct RowKey(pub u64);

impl RowKey {
    /// The key `key`.
    pub const fn new(key: u64) -> Self {
        RowKey(key)
    }
}

/// What the keyframe navigator of a property row can do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct NavigatorState {
    /// A key lies before the playhead.
    pub has_previous: bool,
    /// A key lies after the playhead.
    pub has_next: bool,
    /// A key lies at the playhead.
    pub at_key: bool,
}

impl NavigatorState {
    /// The navigator's state.
    pub const fn new(has_previous: bool, has_next: bool, at_key: bool) -> Self {
        NavigatorState { has_previous, has_next, at_key }
    }
}

/// What a row is.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum RowKind<'a> {
    /// A group of rows with a twirl, an optional gate and an optional icon.
    #[non_exhaustive]
    Group {
        /// Whether the group is open.
        open: bool,
        /// The gate's state, if the group has one.
        gate: Option<bool>,
        /// The group's icon, if it has one.
        icon: Option<IconSpec<'a>>,
        /// Whether the group has a reset button.
        reset: bool,
    },
    /// A property with its value cell and keyframe lane.
    #[non_exhaustive]
    Property {
        /// The stopwatch's state, if the property animates.
        animation: Option<bool>,
        /// Whether the inline graph is open, if the property has one.
        graphs: Option<bool>,
        /// The keyframe navigator, if the property has one.
        navigator: Option<NavigatorState>,
        /// Whether the property has a reset button.
        reset: bool,
    },
    /// A row with only a name and content.
    Plain,
    /// A row with a detail list and lane.
    Detail,
}

impl<'a> RowKind<'a> {
    /// A group row.
    pub fn group(open: bool, gate: Option<bool>, icon: Option<IconSpec<'a>>, reset: bool) -> Self {
        let _ = (open, gate, icon, reset);
        todo!("ef.C12")
    }

    /// A property row.
    pub fn property(animation: Option<bool>, graphs: Option<bool>, navigator: Option<NavigatorState>, reset: bool) -> Self {
        let _ = (animation, graphs, navigator, reset);
        todo!("ef.C12")
    }
}

/// One row, with the parts keyed `<key>.twirl`, `.gate`, `.graphs`, `.stopwatch`, `.name`, `.value`, `.prevKeyframe`,
/// `.addKeyframe`, `.nextKeyframe`, `.reset`, `.separator` and `.keyframe.<ticks>`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PropertyRowInfo<'a> {
    /// The row's key.
    pub key: RowKey,
    /// What the row is.
    pub kind: RowKind<'a>,
    /// The row's name.
    pub label: Label,
    /// The row's depth.
    pub depth: u8,
    /// Whether the row is enabled.
    pub enabled: bool,
    /// Whether the row is selected.
    pub selected: bool,
    /// Whether a separator stands above the row.
    pub separator_above: bool,
    /// The row's keys.
    pub keys: &'a [KeyframeMark],
    /// The range the row's keys may be dragged in.
    pub bounds: Option<TimeRange>,
    /// The row's automation key.
    pub automation_key: Option<Arc<str>>,
}

impl<'a> PropertyRowInfo<'a> {
    /// A row `key` of `kind` named `label`.
    pub fn new(key: RowKey, kind: RowKind<'a>, label: impl Into<Label>) -> Self {
        let _ = (key, kind, label);
        todo!("ef.C13")
    }

    /// The row's depth.
    pub fn depth(self, depth: u8) -> Self {
        let _ = (self, depth);
        todo!("ef.C13")
    }

    /// Whether the row is enabled.
    pub fn enabled(self, enabled: bool) -> Self {
        let _ = (self, enabled);
        todo!("ef.C13")
    }

    /// Whether the row is selected.
    pub fn selected(self, selected: bool) -> Self {
        let _ = (self, selected);
        todo!("ef.C13")
    }

    /// Whether a separator stands above the row.
    pub fn separator_above(self, separator: bool) -> Self {
        let _ = (self, separator);
        todo!("ef.C13")
    }

    /// The row's keys.
    pub fn keys(self, keys: &'a [KeyframeMark]) -> Self {
        let _ = (self, keys);
        todo!("ef.C13")
    }

    /// The range the row's keys may be dragged in.
    pub fn bounds(self, bounds: TimeRange) -> Self {
        let _ = (self, bounds);
        todo!("ef.C13")
    }

    /// The row's automation key.
    pub fn automation_key(self, key: impl Into<Arc<str>>) -> Self {
        let _ = (self, key);
        todo!("ef.C13")
    }
}

/// Which cell of a row the host's cell closure fills. The closure ends its match with a `_` arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Cell {
    /// The value cell.
    Value,
    /// The trailing cell.
    Trailing,
    /// The content of a plain row.
    Content,
    /// The list of a detail row.
    DetailList,
    /// The lane of a detail row.
    DetailLane,
}

/// A scrolling collection of [`PropertyRowInfo`] rows in its own [`TimelineView`](super::TimelineView): the `LIST`
/// column resizable and frozen, the `LANE` column filling; every property row's lane joins one [`KeyGroup`]
/// (super::KeyGroup) and the marquee is resolved after the rows.
#[allow(dead_code)] // P3(effects-w2): ef.C15
pub struct PropertyRows<'a> {
    label: Label,
    rows: &'a [PropertyRowInfo<'a>],
    selection: &'a Selection<KeyframeId>,
    key_drag: Bind<'a, Tick>,
    view: Bind<'a, TimeView>,
    format: TimeFormat,
    end: Tick,
    playhead: Tick,
    list_width: f32,
}

impl<'a> PropertyRows<'a> {
    /// Rows named `label`, over the host's key `selection` and `key_drag` delta, with the time `view` shared by their
    /// lanes.
    pub fn new(
        label: impl Into<Label>,
        rows: &'a [PropertyRowInfo<'a>],
        selection: &'a Selection<KeyframeId>,
        key_drag: Bind<'a, Tick>,
        view: Bind<'a, TimeView>,
        format: TimeFormat,
        end: Tick,
    ) -> Self {
        let _ = (label, rows, selection, key_drag, view, format, end);
        todo!("ef.C15")
    }

    /// The playhead time, for the navigators.
    #[must_use]
    pub fn playhead(self, playhead: Tick) -> Self {
        let _ = (self, playhead);
        todo!("ef.C15")
    }

    /// The width of the list column: the host's stored width, the one source of the list's width.
    #[must_use]
    pub fn list_width(self, width: f32) -> Self {
        let _ = (self, width);
        todo!("ef.C15")
    }

    /// Shows the rows; `cell` fills each row's cells of the kinds the row has.
    pub fn show(self, ui: &mut Ui, cell: impl FnMut(&mut Ui, RowKey, Cell)) -> PropertyRowsOutput {
        let _ = (self, ui, cell);
        todo!("ef.C15")
    }
}

/// A row's report on the collection's response; a context request is the collection's `menu` event.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum RowEvent {
    /// The twirl opened or closed the group.
    Open(bool),
    /// The gate was set.
    Gate(bool),
    /// The stopwatch was set.
    Animate(bool),
    /// The inline graph was opened or closed.
    Graphs(bool),
    /// The navigator's Previous.
    Previous,
    /// The navigator's Next.
    Next,
    /// The navigator's Add or Remove at the playhead.
    ToggleKey,
    /// The reset button.
    Reset,
    /// The row was pressed.
    Pressed,
    /// The row's label was double-clicked.
    LabelDoubleClicked,
}

/// The lanes' outputs merged.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct KeyEvents {
    /// The delta the dragged keys move by.
    pub delta: Option<EditEvent<Tick>>,
    /// The selection a click or the marquee gave.
    pub select: Option<SelectionChange<KeyframeId>>,
    /// A press and release on a key.
    pub clicked: Option<KeyframeId>,
    /// A double click on a key.
    pub double_clicked: Option<KeyframeId>,
    /// A secondary click on a key.
    pub context: Option<KeyframeId>,
    /// Delete with keys selected.
    pub delete: bool,
}

/// What [`PropertyRows`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct PropertyRowsOutput {
    /// The collection's response with the rows' events.
    pub items: CollectionResponse<RowKey, RowEvent>,
    /// The lanes' events.
    pub keys: KeyEvents,
    /// The `LIST` column's resize, for the host to clamp and store.
    pub list_width: Option<EditEvent<f32>>,
}

impl Deref for PropertyRowsOutput {
    type Target = CollectionResponse<RowKey, RowEvent>;

    fn deref(&self) -> &Self::Target {
        &self.items
    }
}

craft_ui::words! {
    /// The words of the property rows: the accessible names of the gate, graphs and reset parts.
    #[non_exhaustive]
    pub struct PropertyRowsWords {
        gate: "propertyRows.gate" = "Gate";
        graphs: "propertyRows.graphs" = "Graphs";
        reset: "propertyRows.reset" = "Reset";
    }
}
