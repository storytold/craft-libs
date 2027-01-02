//! [`PropertyRows`]: a scrolling collection of property rows (groups, properties, plain and detail rows) over a shared
//! time axis, with a keyframe lane in each property row.

use std::borrow::Cow;
use std::ops::Deref;
use std::sync::Arc;

use craft_behavior::{
    ColumnKey, ColumnWidth, DisplayOrder, EditEvent, GestureId, IconId, ItemSource, MarqueeSelect, Metrics, Mixed, PartKey, PressCancel, PressPhase,
    Proposal, Selection, SelectionChange, Sense, SizeHint, SpanLayout,
};
use craft_theme::ControlSize;
use craft_ui::buttons::{ActiveLook, IconButton, ToggleButton};
use craft_ui::contract::{
    Access, Bind, BodyCx, Collection, CollectionEvent, CollectionProps, CollectionResponse, ColumnEvent, ColumnSpec, Common, Component,
    ContainerProps, Cx, ItemKeys, ItemOutput, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props, Role, Scroll, SelectMode,
    Show as _, ShowCollection as _, ShowContainer as _, Sizing, Styled as _, clicked,
};
use craft_ui::controls::disclosure::Disclosure;
use craft_ui::layout_components::Stack;
use craft_ui::primitives::{IconSpec, Mirror, PaintShape, RectSide, RuleKind, TextRun};
use craft_ui::runtime::env::{Env, Label, with_env};
use craft_ui::style::{ComponentStyle, Stateful, StyleColor, StyleCx, TextLook, TypeRole, UiTokens};
use egui::{CornerRadius, Rect, Response, Ui, Vec2, pos2, vec2};

use super::keyframes::{KeyGroup, KeyframeId, KeyframeLane, KeyframeLaneOutput, KeyframeMark, KeyframeWords};
use super::stack::set_event;
use super::view::{Overlay, TimelineView};
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::TimeFormat;

/// The list column: the twirls, names and value cells of the rows. Resizable and frozen.
pub const LIST: ColumnKey = ColumnKey::new("list");
/// The lane column: each property row's keyframe lane, and a detail row's lane cell.
pub const LANE: ColumnKey = ColumnKey::new("lane");

const NAME: PartKey = PartKey::new("name");
const SEPARATOR: PartKey = PartKey::new("separator");
/// The glyph of a group row's effect switch, app-wide. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum GateGlyph {
    /// The suite's `fx` icon.
    #[default]
    Standard,
    /// `fx` filling the icon's live area at a lighter stroke (`fx_large`), FilmCraft's.
    Large,
}

impl GateGlyph {
    /// The icon the switch shows while the effect is on; off, it is the struck-out `fx` in either look.
    pub fn on_icon(self) -> IconId {
        match self {
            GateGlyph::Large => IconId::new("fx_large"),
            GateGlyph::Standard => IconId::new("fx"),
        }
    }
}

/// The role the row names paint in.
const NAME_ROLE: TypeRole = TypeRole::Label;
/// The face of a heading row's name.
const HEADING_ROLE: TypeRole = TypeRole::BodyStrong;
/// A row's value cell is at least this many button sides wide: a row whose parts leave less starts its value
/// before the value column.
const LEAST_VALUE_SIDES: f32 = 3.0;
/// The value column stands at least this many button sides from the list's leading edge, so a narrow list keeps its
/// names whole, as long as the values keep their least width after it.
const LEAST_COLUMN_SIDES: f32 = 6.0;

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
    /// A heading over the rows that follow (a clip's Video or Audio rows): its name in the strong body face at the
    /// list's edge, whatever its depth, and its content cell, one button wide, at the row's end.
    Heading,
    /// A row with a detail list and lane.
    Detail,
}

impl<'a> RowKind<'a> {
    /// A group row.
    pub fn group(open: bool, gate: Option<bool>, icon: Option<IconSpec<'a>>, reset: bool) -> Self {
        Self::Group { open, gate, icon, reset }
    }

    /// A property row.
    pub fn property(animation: Option<bool>, graphs: Option<bool>, navigator: Option<NavigatorState>, reset: bool) -> Self {
        Self::Property { animation, graphs, navigator, reset }
    }
}

/// One row, with the parts keyed `<key>.twirl`, `.gate`, `.graphs`, `.stopwatch`, `.name`, `.prevKeyframe`,
/// `.addKeyframe`, `.nextKeyframe`, `.reset`, `.separator`, `.lane` and `.keyframe.<tail>` (each key's tail, which
/// [`KeyframeMark::key`] names). A property row's key itself names
/// the value widget the host shows in its value cell, keyed with the row's key: the row's own node gives the key away.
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
        Self {
            key,
            kind,
            label: label.into(),
            depth: 0,
            enabled: true,
            selected: false,
            separator_above: false,
            keys: &[],
            bounds: None,
            automation_key: None,
        }
    }

    /// The row's depth.
    pub fn depth(mut self, depth: u8) -> Self {
        self.depth = depth;
        self
    }

    /// Whether the row is enabled.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Whether the row is selected.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Whether a separator stands above the row.
    pub fn separator_above(mut self, separator: bool) -> Self {
        self.separator_above = separator;
        self
    }

    /// The row's keys.
    pub fn keys(mut self, keys: &'a [KeyframeMark]) -> Self {
        self.keys = keys;
        self
    }

    /// The range the row's keys may be dragged in.
    pub fn bounds(mut self, bounds: TimeRange) -> Self {
        self.bounds = Some(bounds);
        self
    }

    /// The row's automation key.
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }
}

/// Which cell of a row the host's cell closure fills. The closure ends its match with a `_` arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Cell {
    /// The value cell.
    Value,
    /// A group row's value (a mask's mode), in the value column; a group that shows nothing there takes no room.
    Trailing,
    /// The content of a plain row: in the value column after its name, or across the row when it has no name.
    Content,
    /// The list of a detail row.
    DetailList,
    /// The lane of a detail row.
    DetailLane,
}

/// A scrolling collection of [`PropertyRowInfo`] rows in its own [`TimelineView`]: the `LIST`
/// column resizable and frozen, the `LANE` column filling on the lane surface ([`TimelineView::lanes`]), with no zoom
/// bar (the host fits the view); every property row's lane joins one [`KeyGroup`] and the marquee is resolved after the
/// rows.
#[derive(craft_ui::contract::Pattern)]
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
    divider_key: Option<&'static str>,
    lanes: bool,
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
        Self {
            label: label.into(),
            rows,
            selection,
            key_drag,
            view,
            format,
            end,
            playhead: Tick::ZERO,
            list_width: 260.0,
            divider_key: None,
            lanes: true,
        }
    }

    /// The playhead time, for the navigators.
    #[must_use]
    pub fn playhead(mut self, playhead: Tick) -> Self {
        self.playhead = playhead;
        self
    }

    /// The width of the list column: the host's stored width, the one source of the list's width.
    #[must_use]
    pub fn list_width(mut self, width: f32) -> Self {
        self.list_width = width;
        self
    }

    /// The full automation key of the divider between the list and the lanes, the list column's resize grip: an
    /// app's own key for it.
    #[must_use]
    pub fn divider_key(mut self, key: &'static str) -> Self {
        self.divider_key = Some(key);
        self
    }

    /// Whether the lanes show beside the list; on by default. Without them the list fills the width, whatever
    /// [`list_width`](Self::list_width) says, and has no divider; a detail row's [`Cell::DetailLane`] is not shown.
    #[must_use]
    pub fn lanes(mut self, lanes: bool) -> Self {
        self.lanes = lanes;
        self
    }

    /// Shows the rows; `cell` fills each row's cells of the kinds the row has.
    ///
    /// Every pass applies only its own input: the lanes' gestures live in their press slots, the rows' parts report
    /// from this pass's presses, and `key_drag` is written from the events of the lanes shown in the pass, so a second
    /// pass in a frame repeats the same writes. The marquee resolves over the lanes that showed and reported
    /// glyph places; a row scrolled out of view has no glyph, while its keys still count for the group's clamp and
    /// snap.
    pub fn show(self, ui: &mut Ui, mut cell: impl FnMut(&mut Ui, RowKey, Cell)) -> PropertyRowsOutput {
        let PropertyRows { label, rows, selection, mut key_drag, view, format, end, playhead, list_width, divider_key, lanes } = self;
        let list_width = if lanes { list_width } else { ui.available_width() };
        let env = Env::of(ui);
        let sizes = RowSizes::of(&env.tokens);
        let sizes = sizes.column(sizes.value_column(list_width));
        let words = env.words::<PropertyRowsWords>();
        let key_words = env.words::<KeyframeWords>();
        // A detail row is as tall as the taller of its two cells measures; a heading a control tall, without the gap
        // that stands the fields of neighbouring property rows apart.
        let heading = StyleCx::of_env(ui.ctx(), &env).control().height;
        let heights: Vec<Option<f32>> = rows
            .iter()
            .enumerate()
            .map(|(at, row)| match row.kind {
                RowKind::Detail => {
                    let mut measure = |part: Cell| {
                        let stack = Stack::new().id_salt(("propertyRows.detail", at, part as u8));
                        stack.with_changes(ui).measure_in(ui, Proposal::Ideal, |ui, _| cell(ui, row.key, part)).y
                    };
                    let list = measure(Cell::DetailList);
                    let lane = if lanes { measure(Cell::DetailLane) } else { 0.0 };
                    Some(list.max(lane).max(sizes.side))
                }
                RowKind::Heading => Some(heading),
                _ => None,
            })
            .collect();
        // What each row's value takes at its least: a value cell keeps at least that much, so a value is not cut.
        let needs: Vec<f32> = rows
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let part = match row.kind {
                    RowKind::Property { .. } => Cell::Value,
                    RowKind::Group { .. } => Cell::Trailing,
                    RowKind::Plain => Cell::Content,
                    _ => return 0.0,
                };
                let stack = Stack::new().id_salt(("propertyRows.value", at));
                stack.with_changes(ui).measure_in(ui, Proposal::Min, |ui, _| cell(ui, row.key, part)).x
            })
            .collect();

        let drag_memo = ui.scope_id().with(("property-rows-drag", label.as_str()));
        let dragged = key_drag.value().copied().unwrap_or(Tick::ZERO);
        let mut group = KeyGroup::new(selection, playhead);
        for row in rows.iter().filter(|row| row.enabled && matches!(row.kind, RowKind::Property { .. })) {
            group.lane(row.keys, row.bounds);
        }
        let group = group.shown(dragged);

        let overlay = Overlay::keyed(None);
        // The lanes stand on the view's lane surface down to the foot and show the host's view of the clip: no zoom
        // bar. The playhead's line runs down the lanes; the host's view stays where it is.
        let area = TimelineView::new(label.clone(), view, format, end)
            .lanes()
            .follow(crate::clock::FollowMode::None, false, playhead)
            .header_extent(list_width)
            .overlay(&overlay);
        type Shown = (CollectionResponse<RowKey, RowEvent>, KeyEvents, Option<(KeyframeId, Response)>, Option<EditEvent<f32>>);
        let mut shown: Option<Shown> = None;
        let body = |ui: &mut Ui, _: &mut BodyCx<'_>| {
            let mut response = show_rows(ui, rows, &label, (list_width, divider_key, lanes), (&heights, &needs), sizes);
            let mut gathered = Gathered::default();
            let mut added: Vec<(RowKey, RowEvent)> = Vec::new();
            let clip = response.response.rect;
            let mut lane_left = None;
            // The controls and lanes are shown over the rows' cells, clipped to the collection.
            let previous_clip = ui.clip_rect();
            ui.set_clip_rect(previous_clip.intersect(clip));
            for at in &response.shown {
                let Some(index) = rows.iter().position(|row| row.key == at.key) else { continue };
                let row = &rows[index];
                let cell_of = |column: &ColumnKey| at.cells.iter().find(|(key, _)| key == column).map(|(_, rect)| *rect);
                let (Some(list), lane) = (cell_of(&LIST), cell_of(&LANE)) else { continue };
                lane_left = lane_left.or(lane.map(|lane| lane.left()));
                let places = Places::of(list, row, &sizes, needs[index], Env::of(ui).view().direction().is_rtl());
                show_controls(ui, row, &places, &words, &key_words, &mut |event| added.push((row.key, event)));
                for (part, rect) in places.host_cells(row, list, lane) {
                    Stack::new().enabled(row.enabled).show_at(ui, rect, |ui, _| cell(ui, row.key, part));
                }
                if let (RowKind::Property { .. }, Some(lane)) = (&row.kind, lane) {
                    // The lane is `<row key>.lane`; its keys sit under the row, `<row key>.keyframe.<tail>`.
                    let lane_view = KeyframeLane::new(row.label.clone(), row.keys, selection).group(&group).enabled(row.enabled);
                    let lane_view = match &row.automation_key {
                        Some(key) => lane_view.automation_key(format!("{key}.lane")).parts_key(Arc::clone(key)),
                        None => lane_view,
                    };
                    let mut out = lane_view.show_at(ui, lane);
                    if row.enabled {
                        if let Some(event) = &out.delta {
                            write_drag(&mut key_drag, event, row.label.as_str());
                        }
                        gathered.take(out);
                    } else if let Some(close) = out.delta.take().and_then(closed_off) {
                        // A row turned off mid-drag edits nothing, but the drag it began still ends: as cancelled, with
                        // its preview gone.
                        write_drag(&mut key_drag, &close, row.label.as_str());
                        gathered.keys.delta = gathered.keys.delta.take().or(Some(close));
                    }
                }
            }
            ui.set_clip_rect(previous_clip);
            // A lane's drag lives in its press slot, which goes with the lane: lanes hidden mid-drag still end the
            // drag, as cancelled, with its preview gone. So the drag the lanes run is remembered with the frame it
            // ended in, so every pass of that frame reports the same end; lanes that come back while the pointer
            // is still held report nothing more of a drag that already ended.
            let frame = ui.ctx().cumulative_frame_nr();
            let memo = ui.data(|data| data.get_temp::<(GestureId, Option<u64>)>(drag_memo));
            let forget = |ui: &mut egui::Ui| {
                ui.data_mut(|data| {
                    data.remove::<(GestureId, Option<u64>)>(drag_memo);
                });
            };
            if lanes {
                let delta = &gathered.keys.delta;
                if let Some((id, Some(_))) = memo
                    && delta.as_ref().and_then(EditEvent::id) == Some(id)
                {
                    let ends = matches!(delta, Some(EditEvent::Commit { .. } | EditEvent::Cancel { .. }));
                    gathered.keys.delta = None;
                    write_drag(&mut key_drag, &EditEvent::cancel(id, PressCancel::Removed.into(), None), label.as_str());
                    if ends {
                        forget(ui);
                    }
                } else {
                    match delta {
                        Some(EditEvent::Begin { id, .. }) => {
                            ui.data_mut(|data| data.insert_temp(drag_memo, (*id, None::<u64>)));
                        }
                        Some(EditEvent::Commit { .. } | EditEvent::Cancel { .. }) => forget(ui),
                        _ => {}
                    }
                }
            } else if let Some((id, ended)) = memo
                && ended.is_none_or(|at| at == frame)
            {
                let close = EditEvent::cancel(id, PressCancel::Removed.into(), Some(Mixed::Same(Tick::ZERO)));
                write_drag(&mut key_drag, &close, label.as_str());
                gathered.keys.delta = Some(close);
                ui.data_mut(|data| data.insert_temp(drag_memo, (id, Some(frame))));
            }
            if let Some(marquee) = gathered.marquee.take() {
                let resolved = group.resolve(&marquee, std::mem::take(&mut gathered.places));
                let lane_select = gathered.keys.select.take();
                gathered.keys.select = resolved.or(lane_select);
                overlay.marquee((!gathered.ended).then(|| marquee.rect()));
            } else {
                overlay.marquee(None);
            }
            overlay.snapped(gathered.snapped);
            if let Some(left) = lane_left {
                overlay.panes(clip, left);
            }
            response.events.extend(added.into_iter().map(|(key, event)| CollectionEvent::Item(key, event)));
            let resized = response.events.iter().rev().find_map(|event| match event {
                CollectionEvent::Column(ColumnEvent::Resized { key, width, .. }) if *key == LIST => Some(*width),
                _ => None,
            });
            let list = resized.map(|width| set_event(list_width, width, label.as_str()));
            shown = Some((response, gathered.keys, gathered.context_opener, list));
        };
        let area = area.show(ui, body);
        let (items, keys, context_opener, list_width) = match shown {
            Some(done) => done,
            // The view ran no body (a measuring run of the body it fills only counts it): nor do the rows.
            None => (CollectionResponse::unshown(area.output.response().clone()), KeyEvents::default(), None, None),
        };
        PropertyRowsOutput { items, keys, context_opener, list_width }
    }
}

/// The lanes' outputs of one pass, merged: the first `Some` of each field, since at most one lane holds a press.
#[derive(Default)]
struct Gathered {
    keys: KeyEvents,
    context_opener: Option<(KeyframeId, Response)>,
    marquee: Option<MarqueeSelect<KeyframeId>>,
    ended: bool,
    places: Vec<(KeyframeId, Rect)>,
    snapped: Option<Tick>,
}

impl Gathered {
    /// Merges one lane's output.
    fn take(&mut self, out: KeyframeLaneOutput) {
        let KeyframeLaneOutput {
            response,
            delta,
            select,
            double_clicked,
            context,
            context_held,
            delete,
            clicked,
            marquee,
            marquee_ended,
            snapped_at,
            places,
            ..
        } = out;
        if self.context_opener.is_none() {
            self.context_opener = context_held.map(|key| (key, response));
        }
        self.keys.delta = self.keys.delta.take().or(delta);
        self.keys.select = self.keys.select.take().or(select);
        self.keys.clicked = self.keys.clicked.or(clicked);
        self.keys.double_clicked = self.keys.double_clicked.or(double_clicked);
        self.keys.context = self.keys.context.or(context);
        self.keys.delete |= delete;
        self.marquee = self.marquee.take().or(marquee);
        self.ended |= marquee_ended;
        self.snapped = self.snapped.or(snapped_at);
        self.places.extend(places);
    }
}

/// The close of a drag on a row that is off: its commit or cancel, as a cancel; `None` for any other step.
fn closed_off(event: EditEvent<Tick>) -> Option<EditEvent<Tick>> {
    match event {
        EditEvent::Commit { id, before, .. } => Some(EditEvent::cancel(id, PressCancel::Disabled.into(), Some(before))),
        EditEvent::Cancel { .. } => Some(event),
        _ => None,
    }
}

/// Writes the lane's drag into the host's `key_drag`: its proposals while the drag runs, zero where it ends or is
/// cancelled. A one-step `Set` (a keyboard nudge) leaves it alone: the host applies that one.
fn write_drag(key_drag: &mut Bind<'_, Tick>, event: &EditEvent<Tick>, label: &str) {
    let next = match event {
        EditEvent::Update { value, .. } => *value,
        EditEvent::Commit { .. } | EditEvent::Cancel { .. } => Tick::ZERO,
        _ => return,
    };
    let before = key_drag.value().copied().unwrap_or(Tick::ZERO);
    let _ = key_drag.reborrow().apply(&EditEvent::set(Mixed::Same(before), next, Arc::from(label), None));
}

/// The sizes of a row's parts, from the tokens.
#[derive(Clone, Copy, Debug)]
struct RowSizes {
    /// The side of a button or twirl.
    side: f32,
    /// The pad at the cell's edges, and the indent of one depth level.
    pad: f32,
    /// The gap between neighbouring parts.
    gap: f32,
    /// The least width of a row's value cell.
    least_value: f32,
    /// The least distance of the value column from the list's leading edge.
    least_column: f32,
    /// Where the property values start, from the list cell's leading edge: the value column.
    column: f32,
}

impl RowSizes {
    fn of(tokens: &UiTokens) -> Self {
        let side = tokens.size.control.sm;
        let pad = tokens.space.pad.regular;
        let md = tokens.size.control.md;
        RowSizes { side, pad, gap: pad / 2.0, least_value: md * LEAST_VALUE_SIDES, least_column: md * LEAST_COLUMN_SIDES, column: 0.0 }
    }

    /// The sizes with the value column at `column`.
    fn column(self, column: f32) -> Self {
        RowSizes { column, ..self }
    }

    /// The value column of a list `list_width` wide: half the list, and no nearer its leading edge than the least
    /// column while a value keeps its least width (and a row's reset its place) after it. It depends on the list alone,
    /// so the values stay in one column whatever rows are open or in view; a name longer than its room is elided.
    fn value_column(&self, list_width: f32) -> f32 {
        let least = self.least_column.min(list_width - self.least_value - self.side - 2.0 * self.pad);
        (list_width / 2.0).max(least)
    }
}

/// Where the parts of one row sit in its list cell: the one layout the row's painting and the controls shown over it
/// share.
#[derive(Default)]
struct Places {
    twirl: Option<Rect>,
    gate: Option<Rect>,
    icon: Option<Rect>,
    stopwatch: Option<Rect>,
    name: Option<Rect>,
    value: Option<Rect>,
    trailing: Option<Rect>,
    reset: Option<Rect>,
    graphs: Option<Rect>,
    previous: Option<Rect>,
    add: Option<Rect>,
    next: Option<Rect>,
}

/// Parts handed out from the two ends of a cell inward.
struct Cursor {
    left: f32,
    right: f32,
    mid: f32,
    side: f32,
    gap: f32,
}

impl Cursor {
    fn lead(&mut self, width: f32) -> Rect {
        let rect = Rect::from_min_size(pos2(self.left, self.mid - self.side / 2.0), vec2(width, self.side));
        self.left += width + self.gap;
        rect
    }

    fn trail(&mut self, width: f32) -> Rect {
        let rect = Rect::from_min_size(pos2(self.right - width, self.mid - self.side / 2.0), vec2(width, self.side));
        self.right -= width + self.gap;
        rect
    }

    fn rest(&self) -> Rect {
        Rect::from_min_max(pos2(self.left, self.mid - self.side / 2.0), pos2(self.right.max(self.left), self.mid + self.side / 2.0))
    }

    /// The rest of the row split into the name and the value: the value starts at the value column, or earlier where
    /// the row's parts leave the value less than it needs. A value that measured its need keeps that; the least value
    /// width stands in for one that did not.
    fn value_column(&self, list: Rect, sizes: &RowSizes, need: f32) -> (Rect, Rect) {
        let least = if need > 0.0 { need } else { sizes.least_value };
        let column = (list.left() + sizes.column).min(self.right - least).max(self.left);
        let rest = self.rest();
        let name = Rect::from_min_max(rest.min, pos2((column - sizes.gap).max(rest.left()), rest.bottom()));
        (name, Rect::from_min_max(pos2(column, rest.top()), rest.max))
    }
}

impl Places {
    /// The parts of `row` in its list cell `list`, its value `need` wide at least.
    fn of(list: Rect, row: &PropertyRowInfo<'_>, sizes: &RowSizes, need: f32, rtl: bool) -> Places {
        let mut places = Places::default();
        let mut cursor = Cursor {
            left: list.left() + sizes.pad * (1.0 + f32::from(row.depth)),
            right: list.right() - sizes.pad,
            mid: list.center().y,
            side: sizes.side,
            gap: sizes.gap,
        };
        match &row.kind {
            RowKind::Group { gate, icon, reset, .. } => {
                places.twirl = Some(cursor.lead(sizes.side));
                places.gate = gate.map(|_| cursor.lead(sizes.side));
                places.icon = icon.as_ref().map(|_| cursor.lead(sizes.side));
                places.reset = reset.then(|| cursor.trail(sizes.side));
                // A group that carries a value (a mask's mode) shows it in the value column, as a property does.
                if need > 0.0 {
                    let (name, value) = cursor.value_column(list, sizes, need);
                    places.trailing = Some(value);
                    places.name = Some(name);
                } else {
                    places.name = Some(cursor.rest());
                }
            }
            RowKind::Property { animation, graphs, navigator, reset } => {
                places.graphs = graphs.map(|_| cursor.lead(sizes.side));
                // A property that cannot animate keeps the stopwatch's place, so the names of a group line up.
                let stopwatch = cursor.lead(sizes.side);
                places.stopwatch = animation.map(|_| stopwatch);
                places.reset = reset.then(|| cursor.trail(sizes.side));
                if navigator.is_some() {
                    places.next = Some(cursor.trail(sizes.side));
                    places.add = Some(cursor.trail(sizes.side));
                    places.previous = Some(cursor.trail(sizes.side));
                }
                let (name, value) = cursor.value_column(list, sizes, need);
                places.value = Some(value);
                places.name = Some(name);
            }
            RowKind::Plain => {
                // A plain row keeps the stopwatch's place too, so its name lines up with the properties' names. Its
                // content stands in the value column after the name; a row without a name gives it the whole row.
                cursor.lead(sizes.side);
                if row.label.as_str().is_empty() {
                    places.value = Some(cursor.rest());
                } else {
                    let (name, value) = cursor.value_column(list, sizes, need);
                    places.value = Some(value);
                    places.name = Some(name);
                }
            }
            RowKind::Heading => {
                cursor.left = list.left() + sizes.pad;
                places.value = Some(cursor.trail(sizes.side));
                places.name = Some(cursor.rest());
            }
            _ => {}
        }
        if rtl {
            for rect in [
                &mut places.twirl,
                &mut places.gate,
                &mut places.icon,
                &mut places.stopwatch,
                &mut places.name,
                &mut places.value,
                &mut places.trailing,
                &mut places.reset,
                &mut places.graphs,
                &mut places.previous,
                &mut places.add,
                &mut places.next,
            ]
            .into_iter()
            .flatten()
            {
                *rect = Rect::from_min_max(
                    pos2(list.left() + list.right() - rect.right(), rect.top()),
                    pos2(list.left() + list.right() - rect.left(), rect.bottom()),
                );
            }
        }
        places
    }

    /// The cells the host fills in `row`, each with its rect; a detail row's two cells are its two columns.
    fn host_cells(&self, row: &PropertyRowInfo<'_>, list: Rect, lane: Option<Rect>) -> Vec<(Cell, Rect)> {
        let mut cells = Vec::new();
        match &row.kind {
            RowKind::Group { .. } => cells.extend(self.trailing.map(|rect| (Cell::Trailing, rect))),
            RowKind::Property { .. } => cells.extend(self.value.map(|rect| (Cell::Value, rect))),
            RowKind::Plain | RowKind::Heading => cells.extend(self.value.map(|rect| (Cell::Content, rect))),
            _ => {
                cells.push((Cell::DetailList, list));
                cells.extend(lane.map(|rect| (Cell::DetailLane, rect)));
            }
        }
        cells
    }
}

/// `component` keyed `<row key>.<part>` when the row has an automation key.
fn keyed<C: Props>(component: C, row: &PropertyRowInfo<'_>, part: &str) -> C {
    match &row.automation_key {
        Some(key) => component.automation_key(format!("{key}.{part}")),
        None => component,
    }
}

/// An icon-only toggle named `name`, with its keyed part.
fn toggle<'a>(row: &PropertyRowInfo<'_>, part: &str, name: &Label, on: bool, off_icon: IconId, on_icon: IconId) -> ToggleButton<'a> {
    let button = ToggleButton::new(name.clone(), Bind::given(on))
        .icon(IconSpec::svg(off_icon))
        .on_icon(IconSpec::svg(on_icon))
        .icon_only()
        .size(ControlSize::Sm)
        .enabled(row.enabled);
    keyed(button, row, part)
}

/// An icon button named `name`, with its keyed part.
fn step<'a>(row: &PropertyRowInfo<'_>, part: &str, name: &Label, icon: IconSpec<'a>, enabled: bool) -> IconButton<'a> {
    keyed(IconButton::new(icon).label(name.clone()).size(ControlSize::Sm).enabled(enabled && row.enabled), row, part)
}

/// Shows the row's controls at their places and reports what they did.
fn show_controls(
    ui: &mut Ui,
    row: &PropertyRowInfo<'_>,
    places: &Places,
    words: &PropertyRowsWords,
    keys: &KeyframeWords,
    report: &mut dyn FnMut(RowEvent),
) {
    match &row.kind {
        RowKind::Group { open, gate, reset, icon: _ } => {
            if let Some(rect) = places.twirl {
                let twirl = keyed(Disclosure::new(Bind::given(*open)).label(row.label.clone()).enabled(row.enabled), row, "twirl");
                if let Some(open) = twirl.show_at(ui, rect).value() {
                    report(RowEvent::Open(*open));
                }
            }
            if let (Some(on), Some(rect)) = (gate, places.gate) {
                // The switch is its glyph, `fx` or the struck-out `fx`, with no plate.
                let gate = toggle(row, "gate", &words.gate, *on, IconId::new("fx_off"), Env::of(ui).get::<GateGlyph>().on_icon());
                let gate = with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(ActiveLook::Bare);
                    },
                    |ui| gate.show_at(ui, rect),
                );
                if let Some(on) = gate.value() {
                    report(RowEvent::Gate(*on));
                }
            }
            if let (true, Some(rect)) = (*reset, places.reset) {
                let icon = IconSpec::svg(IconId::new("reset"));
                if clicked(&step(row, "reset", &words.reset, icon, true).show_at(ui, rect)) {
                    report(RowEvent::Reset);
                }
            }
        }
        RowKind::Property { animation, graphs, navigator, reset } => {
            if let (Some(on), Some(rect)) = (animation, places.stopwatch) {
                // The stopwatch is its glyph with no plate, in the accent while the property animates.
                let watch = toggle(row, "stopwatch", &keys.toggle_animation, *on, IconId::new("clock"), IconId::new("clock"));
                let watch = with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(ActiveLook::Ink);
                    },
                    |ui| watch.show_at(ui, rect),
                );
                if let Some(on) = watch.value() {
                    report(RowEvent::Animate(*on));
                }
            }
            if let Some(state) = navigator {
                // Without animation only the diamond shows: it turns animation on.
                let animated = *animation != Some(false);
                // filled triangles either side of the diamond, as FilmCraft's navigator and `KeyframeNavigator`
                let left = IconSpec::svg(IconId::new("key_previous")).mirror(Mirror::Never);
                let right = IconSpec::svg(IconId::new("key_next")).mirror(Mirror::Never);
                // A key at the playhead reads as the accent readout the values read in, as `KeyframeNavigator`'s.
                let diamond = if state.at_key {
                    IconSpec::svg(IconId::new("key_linear_filled")).ink(craft_ui::style::Ink::Accent)
                } else {
                    IconSpec::svg(IconId::new("diamond"))
                };
                if let (true, Some(rect)) = (animated, places.previous)
                    && clicked(&step(row, "prevKeyframe", &keys.previous, left, state.has_previous).show_at(ui, rect))
                {
                    report(RowEvent::Previous);
                }
                if let Some(rect) = places.add
                    && clicked(&step(row, "addKeyframe", &keys.add_remove, diamond, true).show_at(ui, rect))
                {
                    report(RowEvent::ToggleKey);
                }
                if let (true, Some(rect)) = (animated, places.next)
                    && clicked(&step(row, "nextKeyframe", &keys.next, right, state.has_next).show_at(ui, rect))
                {
                    report(RowEvent::Next);
                }
            }
            if let (Some(open), Some(rect)) = (graphs, places.graphs) {
                let twirl = keyed(Disclosure::new(Bind::given(*open)).label(words.graphs.clone()).enabled(row.enabled), row, "graphs");
                if let Some(open) = twirl.show_at(ui, rect).value() {
                    report(RowEvent::Graphs(*open));
                }
            }
            if let (true, Some(rect)) = (*reset, places.reset) {
                let icon = IconSpec::svg(IconId::new("reset"));
                if clicked(&step(row, "reset", &words.reset, icon, true).show_at(ui, rect)) {
                    report(RowEvent::Reset);
                }
            }
        }
        _ => {}
    }
}

/// Shows the rows' collection: the list and lane columns, each row a [`RowItem`].
fn show_rows(
    ui: &mut Ui,
    rows: &[PropertyRowInfo<'_>],
    label: &Label,
    (list_width, divider_key, lanes): (f32, Option<&'static str>, bool),
    (heights, needs): (&[Option<f32>], &[f32]),
    sizes: RowSizes,
) -> CollectionResponse<RowKey, RowEvent> {
    let list = ColumnSpec::new(LIST, "", ColumnWidth::Fixed(list_width));
    let columns = if lanes {
        let list = list.resizable().frozen();
        let list = match divider_key {
            Some(key) => list.automation_part(key),
            None => list,
        };
        vec![list, ColumnSpec::new(LANE, "", ColumnWidth::fill(1.0))]
    } else {
        vec![list]
    };
    let collection = RowsCollection::new(label.clone(), columns, heights.to_vec());
    let rtl = Env::of(ui).view().direction().is_rtl();
    collection.show_items(ui, &RowSource { rows }, &mut |_, icx| {
        let row = &rows[icx.at];
        let item = RowItem::new(row, icx.cells().to_vec(), sizes, (needs[icx.at], rtl));
        match &row.automation_key {
            Some(key) => item.automation_key(key.clone()),
            None => item,
        }
    })
}

/// The rows as a collection source: keyed by row.
struct RowSource<'a> {
    rows: &'a [PropertyRowInfo<'a>],
}

impl DisplayOrder<RowKey> for RowSource<'_> {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn key(&self, at: usize) -> RowKey {
        self.rows[at].key
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.rows[at].label.as_str()))
    }
}

impl ItemSource<RowKey> for RowSource<'_> {}

/// The rows' source with the heights of the rows.
struct Heights<'s> {
    source: &'s dyn ItemSource<RowKey>,
    heights: Vec<f32>,
}

impl DisplayOrder<RowKey> for Heights<'_> {
    fn len(&self) -> usize {
        self.source.len()
    }

    fn key(&self, at: usize) -> RowKey {
        self.source.key(at)
    }
}

impl ItemSource<RowKey> for Heights<'_> {
    fn size_hint(&self, at: usize) -> SizeHint {
        self.heights.get(at).map_or(SizeHint::Auto, |height| SizeHint::Height(*height))
    }
}

/// The collection under [`PropertyRows`]: the rows with the list and lane columns, scrolling vertically.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(collection)]
pub struct RowsCollection {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    /// The height of each row that is not a control and the tight gap tall: a detail row's and a heading's.
    heights: Vec<Option<f32>>,
}

impl RowsCollection {
    fn new(label: Label, columns: Vec<ColumnSpec>, heights: Vec<Option<f32>>) -> Self {
        RowsCollection {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical()),
            items: CollectionProps::new().select(SelectMode::None).columns(columns).header(false).item_keys(ItemKeys::Owner),
            heights,
        }
        .label(label)
    }
}

/// The rows' collection has no look of its own: its rows draw everything.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
#[style(closed = "it draws nothing, and its lanes line up with the time axis around it, which doesn't read it")]
pub struct RowsCollectionStyle {
    #[style(metrics)]
    metrics: Metrics,
}

impl Component for RowsCollection {
    const ROLE: Role = Role::GRID;
    const OVERLAYS: bool = false;
    type Style = RowsCollectionStyle;
    type Output = CollectionResponse<RowKey, RowEvent>;

    fn style(_: &StyleCx<'_>, _: RowsCollectionStyleKey) -> RowsCollectionStyle {
        RowsCollectionStyle { metrics: Metrics::new() }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for RowsCollection {
    type Key = RowKey;
    type ItemLayout = SpanLayout;
    type Selection = Selection<RowKey>;
    type Item<'r> = RowItem<'r>;
    type ItemEvent = RowEvent;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    /// The column widths come from the specs; a row is a control and the tight gap tall, so the fields of neighbouring
    /// rows stand apart, unless it is a detail row.
    fn item_layout(&self, source: &dyn ItemSource<RowKey>, width: f32, cx: &StyleCx<'_>) -> SpanLayout {
        let own = cx.control().height + cx.tokens.space.gap.tight;
        let heights = self.heights.iter().map(|height| height.unwrap_or(own)).collect();
        SpanLayout::sized(&Heights { source, heights }, width, own)
    }
}

/// The style of a property row: the fills and inks its painting uses. A row has no surface of its own: its list cell
/// stands on the surface under the rows and its lane on the view's lane surface.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct RowItemStyle {
    #[style(metrics)]
    #[style(closed = "the rows and the controls over them are placed from the tokens before a row's style is read; a `TokenAdjust` changes both")]
    metrics: Metrics,
    /// The row's name. A heading takes it in a role of its own.
    #[style(text)]
    pub name: TextLook,
    /// A group's icon (a mask's shape), in the accent ink as the shape is drawn over the picture.
    pub icon: StyleColor,
    /// The side of a group's icon, centred in its button-sized place: a larger one reaches into the gaps beside it.
    pub icon_side: f32,
    /// A selected row's fill.
    pub selected: StyleColor,
    /// The rule above a row that starts a section.
    pub accent: StyleColor,
    /// The accent rule's thickness.
    pub rule: f32,
}

/// One row: the name, the selection fill and the rules in its cells. Its controls and lane are shown over it by
/// [`PropertyRows`].
#[derive(craft_ui::contract::Component)]
#[component(content_painter, unregistered)]
pub struct RowItem<'r> {
    #[common]
    common: Common,
    info: &'r PropertyRowInfo<'r>,
    cells: Vec<(ColumnKey, Rect)>,
    sizes: RowSizes,
    /// The width the row's value takes.
    need: f32,
    rtl: bool,
    event: Option<RowEvent>,
}

impl<'r> RowItem<'r> {
    fn new(info: &'r PropertyRowInfo<'r>, cells: Vec<(ColumnKey, Rect)>, sizes: RowSizes, (need, rtl): (f32, bool)) -> Self {
        RowItem { common: Common::new(), info, cells, sizes, need, rtl, event: None }.label(info.label.clone()).enabled(info.enabled)
    }

    fn cell(&self, column: &ColumnKey) -> Option<Rect> {
        self.cells.iter().find(|(key, _)| key == column).map(|(_, rect)| *rect)
    }

    fn row(&self) -> Rect {
        self.cells.iter().fold(Rect::NOTHING, |all, (_, rect)| all.union(*rect))
    }

    fn places(&self) -> Option<Places> {
        self.cell(&LIST).map(|list| Places::of(list, self.info, &self.sizes, self.need, self.rtl))
    }

    /// The thin band over the top of the row's list cell where its separator rule stands; the lane runs on unbroken.
    fn separator(&self, thickness: f32) -> Rect {
        let list = self.cell(&LIST).unwrap_or_else(|| self.row());
        Rect::from_min_size(list.min, vec2(list.width(), thickness))
    }
}

impl Component for RowItem<'_> {
    const ROLE: Role = Role::ROW;
    const OVERLAYS: bool = false;
    type Style = RowItemStyle;
    type Output = RowOut;

    fn style(cx: &StyleCx<'_>, _: RowItemStyleKey) -> RowItemStyle {
        let color = &cx.tokens.color;
        RowItemStyle {
            metrics: Metrics::new(),
            name: TextLook::new(NAME_ROLE, Stateful::new(cx.ink(cx.surface_ink))),
            icon: cx.color(color.accent.indicator),
            icon_side: cx.tokens.size.icon.sm,
            selected: cx.color(color.accent.soft),
            accent: cx.color(color.accent.indicator),
            rule: cx.tokens.stroke.thin,
        }
    }

    /// A press on the row off its parts reports `Pressed`.
    fn sense(&self) -> Sense {
        Sense::CLICK
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        self.row().size().max(Vec2::ZERO)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        if let Some(name) = self.places().and_then(|places| places.name) {
            cx.part(NAME, name).sense(Sense::CLICK).pointer_only("the collection's Enter activates the row; the host's rename command renames it");
        }
        if self.info.separator_above {
            let _ = cx.part(SEPARATOR, self.separator(cx.style.rule));
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        if let RowKind::Group { open, .. } = &self.info.kind {
            access.expanded(*open);
        }
        // A property row's key names the value widget the host shows in its value cell; the row's parts still compose
        // from it.
        if matches!(self.info.kind, RowKind::Property { .. }) && self.places().is_some_and(|places| places.value.is_some()) {
            access.key_moved();
        }
        if self.places().is_some_and(|places| places.name.is_some()) {
            let node = access.node(NAME, Role::LABEL);
            node.name = Name::Text(self.info.label.as_str().to_owned());
            node.automation_key("name");
        }
        if self.info.separator_above {
            let node = access.node(SEPARATOR, Role::SPLITTER);
            node.name = Name::Text(self.info.label.as_str().to_owned());
            node.automation_key("separator");
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let name = cx.part_if_declared(NAME).map(|result| result.press.phase);
        let double = matches!(name, Some(PressPhase::Release { start, click: true, .. }) if start.clicks == 2);
        let named = matches!(name, Some(PressPhase::Release { click: true, .. }))
            || matches!(cx.part_activated(NAME), Some(craft_ui::runtime::commands::FireSource::Access));
        self.event = if double {
            Some(RowEvent::LabelDoubleClicked)
        } else if named || cx.activation().is_some() {
            Some(RowEvent::Pressed)
        } else {
            None
        };
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let draw = ui.draw();
        let row = self.row();
        // A selected row fills its list cell; the lane beside it keeps its keys' own marks, as the separator does.
        if self.info.selected {
            draw.fill(&PaintShape::Rect(self.cell(&LIST).unwrap_or(row), CornerRadius::ZERO), style.selected);
        }
        if self.info.separator_above {
            draw.fill(&PaintShape::Rect(self.separator(style.rule), CornerRadius::ZERO), style.accent);
        }
        draw.edge_rule(RuleKind::Divider, row, RectSide::Bottom);
        let Some(places) = self.places() else { return };
        if let (RowKind::Group { icon: Some(icon), .. }, Some(rect)) = (&self.info.kind, places.icon) {
            draw.icon(Rect::from_center_size(rect.center(), Vec2::splat(style.icon_side)), &icon.clone().color(style.icon));
        }
        if let Some(name) = places.name {
            let heading = matches!(self.info.kind, RowKind::Heading).then(|| style.name.in_role(HEADING_ROLE));
            let look = heading.as_ref().unwrap_or(&style.name);
            draw.text(name, &TextRun::new(self.info.label.as_str()).look(look).color(cx.resolve(&look.color)).elide());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), event: self.event }
    }
}

/// What a row returns.
#[non_exhaustive]
pub struct RowOut {
    /// The row's response.
    pub response: Response,
    /// What the row reported this pass.
    pub event: Option<RowEvent>,
}

impl Outcome for RowOut {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ItemOutput<RowEvent> for RowOut {
    fn into_event(self) -> Option<RowEvent> {
        self.event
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
    /// The key whose context menu is open and the response its menu hangs from (`Menu::context`): in the pass
    /// [`KeyEvents::context`] asks, then every pass until that menu closes.
    pub context_opener: Option<(KeyframeId, Response)>,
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
        gate: "propertyRows.gate" = "Toggle effect";
        graphs: "propertyRows.graphs" = "Show graphs";
        reset: "propertyRows.reset" = "Reset Parameter";
    }
}

#[cfg(feature = "suite")]
pub(crate) mod stories;
