//! Where the label and its control sit: the beside, above and after placements and the gap.

use super::leaf::{LabelLeaf, colon, reset_slot};
use super::props::{
    CaptionAlign, CaptionColumn, FieldLayout, FormLabelColumn, InspectorLabelColumn, LabelGap, LabelKind, LabelScheme, UncaptionedRows,
};
use super::step::LabelIn;
use crate::contract::{ColumnLead, Show};
use crate::runtime::access::scope::{self};
use crate::runtime::egui::{alloc, child};
use crate::runtime::env::Env;
use crate::runtime::memory::sub;
use craft_behavior::layout_memory::measure_tolerance;
use craft_behavior::{ColumnKey, ColumnWidth, Flow, LabelColumn};
use egui::{Align, Rect, Ui, UiBuilder, Vec2};

/// Where the label step put the label and the control.
pub(crate) struct Placed {
    /// The label's rect; `Rect::NOTHING` for a hidden label.
    pub label: Rect,
    /// The rect left for the control.
    pub control: Rect,
    /// The rect of the content shown inside the label after its text; `Rect::NOTHING` without one.
    pub trailing: Rect,
    /// The width a caption above its control takes whole (its own width, at most its cell's); the field is never
    /// narrower, so the caption shows whole. 0 for a label beside or after its control.
    pub caption: f32,
    /// The group's label column the control starts past and the width it read, for a control placed after the
    /// column (beside its label, under a hidden label, or a row after its control indented past the column).
    pub column: Option<(ColumnKey, f32)>,
}

/// `room` as the label step compares it with what a row needs: half a physical pixel wider. A row placed at the width it
/// measured can come out a rounding narrower, since egui rounds placed rects to its layout grid.
pub(crate) fn with_tolerance(ctx: &egui::Context, room: f32) -> f32 {
    room + measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx))
}

pub(super) fn label_room(ctx: &egui::Context) -> Option<f32> {
    crate::layout::ambient_label_room(ctx).filter(|room| room.is_finite() && *room > 0.0)
}

/// The `After` placement: the control's cell first, then the gap, then the label. A leaf control (a box, circle or
/// track has no text baseline) and its label are centred on each other across the row. For a field's control, as in
/// `LabelColumn::place`, the one with the lower baseline moves down so the two baselines line up, using the baseline
/// `record_control_baseline` stored last pass (`control_baseline`).
fn place_after(ctx: &egui::Context, input: &LabelIn<'_>, flow: Flow, gap: f32, label: Vec2, label_baseline: f32, first_line: f32) -> Placed {
    let rtl = flow.is_rtl();
    let (control_cell, rest) = flow.take_start(input.control_min.min(flow.rect().width()));
    let (_, rest) = rest.take_start(gap);
    // A label the room holds within the tolerance keeps its whole width, so its text lays out as it measured.
    let room = rest.rect().width();
    let label_width = if label.x <= with_tolerance(ctx, room) { label.x } else { room };
    if input.leaf {
        // The control and the label's first line are centred on each other; a wrapped label runs on below.
        let line = control_cell.height().max(first_line);
        let label_drop = (line - first_line) / 2.0;
        let label = Flow::new(rest.rect(), rtl).align(Vec2::new(label_width, label.y), Align::Min, Align::Min).translate(Vec2::new(0.0, label_drop));
        let control = control_cell.translate(Vec2::new(0.0, (line - control_cell.height()) / 2.0));
        return Placed { label, control, trailing: Rect::NOTHING, caption: 0.0, column: None };
    }
    let control_baseline = crate::layout::control_baseline(ctx, input.scope, input.size, label, label_baseline);
    let drop = control_baseline.map_or(0.0, |control| control - label_baseline);
    let (label_drop, control_drop) = (drop.max(0.0), (-drop).max(0.0));
    let label_size = Vec2::new(label_width, label.y);
    let label = Flow::new(rest.rect(), rtl).align(label_size, Align::Min, Align::Min).translate(Vec2::new(0.0, label_drop));
    let control = Rect::from_min_max(egui::pos2(control_cell.left(), control_cell.top() + control_drop), control_cell.max);
    Placed { label, control, trailing: Rect::NOTHING, caption: 0.0, column: None }
}

/// The rect a hidden label leaves for its control. In a body whose labelled rows share a label column the label
/// still takes the column, so the control starts in the control column, unless the app starts a form's such rows at
/// the row's start ([`UncaptionedRows::Start`]; an inspector's stay in its value column); elsewhere, or where the row
/// is too narrow for the column, the control takes the row. With the column it starts past.
pub(super) fn hidden_control(ctx: &egui::Context, env: &Env, input: &LabelIn<'_>, flow: Flow, gap: f32) -> (Rect, Option<f32>) {
    let starts = env.values.get::<UncaptionedRows>() == UncaptionedRows::Start && env.values.get::<LabelScheme>() == LabelScheme::Form;
    if input.side.layout != FieldLayout::Beside || starts {
        return (input.row, None);
    }
    let room = with_tolerance(ctx, input.room);
    match shared_labels(ctx, input, gap, 0.0).filter(|column| *column > 0.0) {
        Some(column) if room >= column + gap + input.control_min => {
            crate::layout::note_beside(ctx, &crate::layout::LABELS, room - gap - input.control_min);
            // The help line under the control wraps in the control column, so its measure holds only at the column read.
            if input.help.is_some() {
                crate::layout::note_beside(ctx, &crate::layout::LABELS, column);
            }
            let (_, rest) = widened(flow, column + gap + input.control_min, Grows::End).take_start(column);
            (rest.take_start(gap).1.rect(), Some(column))
        }
        Some(_) => (input.row, None),
        None => {
            // No row has reported the column yet: the control takes the row only until one does.
            if input.help.is_some() {
                crate::layout::note_beside(ctx, &crate::layout::LABELS, 0.0);
            }
            (input.row, None)
        }
    }
}

/// The label column a control with its label after it (a check box row: a labelled check box, or a field whose label
/// follows its control) starts past. Under a form whose labelled rows share a label column, a row of the column's flow
/// starts past the column and the gap, so its control lines up with theirs, when the row has room for the column, the
/// gap, the control, a second gap and the label `label` wide (natural width), or at least as wide as the column, so
/// the label is never squeezed narrower than the column it skips: that column, or 0 while the form has none. `None`
/// where the row stays at its start whatever the column: an inspector's check rows, a row outside the column's flow,
/// a row too narrow for the column and its label, and every row under [`UncaptionedRows::Start`].
fn after_column(ctx: &egui::Context, env: &Env, input: &LabelIn<'_>, gap: f32, label: f32) -> Option<f32> {
    if input.side.layout != FieldLayout::After
        || !input.in_column
        || env.values.get::<LabelScheme>() != LabelScheme::Form
        || env.values.get::<UncaptionedRows>() == UncaptionedRows::Start
    {
        return None;
    }
    // What the column and the label share: the row less the control and both gaps.
    let shared = with_tolerance(ctx, input.room) - gap - input.control_min - gap;
    match shared_labels(ctx, input, gap, 0.0).filter(|column| *column > 0.0) {
        Some(column) if shared >= column + label.min(column) => {
            // The widest column that still leaves the label its room: half the shared room while the label is wider
            // than the column, else the shared room less the label.
            crate::layout::note_beside(ctx, &crate::layout::LABELS, (shared / 2.0).max(shared - label));
            Some(column)
        }
        Some(_) => None,
        None => Some(0.0),
    }
}

/// The shared label column, capped against the room and the widest least control in the group.
fn shared_labels(ctx: &egui::Context, input: &LabelIn<'_>, gap: f32, own: f32) -> Option<f32> {
    let row = ColumnRow {
        control_min: input.control_min,
        reports: input.reports_control_min,
        bounded: !input.egui_cell && !input.content_row,
        leaf: input.leaf,
        cells: ColumnLead::new(0.0),
        caption: None,
    };
    shared_column(ctx, gap, own, row)
}

/// What the shared label column reads of the row that reports to it.
#[derive(Clone, Copy)]
pub(super) struct ColumnRow {
    /// The control's least width.
    pub control_min: f32,
    /// Whether both runs can report `control_min` to the group. A minimum known only in paint caps the row's own label.
    pub reports: bool,
    /// The row's width is the group's room, not its content's (no egui grid cell, no content-sized row).
    pub bounded: bool,
    /// The control is a leaf child, not a field's body.
    pub leaf: bool,
    /// The cells a composite shows its labels in; the whole row for any other label.
    pub cells: ColumnLead,
    /// The width a composite's label needs in the column, its lead included; `None` for any other label. A cell that
    /// cannot hold it beside the control starts its label outside the column, so its control does not cap the column.
    pub caption: Option<f32>,
}

/// The shared label column a row reporting `own` reads, capped against the room and the widest least control in the
/// group as every labelled row of the group reads it.
pub(super) fn shared_column(ctx: &egui::Context, gap: f32, own: f32, row: ColumnRow) -> Option<f32> {
    let width = crate::layout::ambient_width(ctx, &crate::layout::LABELS, own)?;
    let Some(room) = label_room(ctx).filter(|_| row.bounded) else { return Some(width) };
    let (own_room, half) = (room, room * 0.5);
    let room = with_tolerance(ctx, room);
    // A row reports its control's least width whatever the rows before it reported: a row that reported only once
    // another had would report in the real run what its measuring run, which came first, did not, and the group would
    // measure again in every frame. The gap is part of the report, since rows of one group can have different gaps. A
    // control whose least is not known yet reports nothing: its row decides again once it is. A control in a composite's
    // cell ends where the cell does, so the room past the cell is part of the report.
    let past = gap + row.control_min + row.cells.outside_cell(own_room);
    let holds = row.caption.is_none_or(|caption| caption + past <= room);
    let known = row.reports && row.control_min > 0.0 && holds;
    let least = crate::layout::ambient_width(ctx, &crate::layout::LABEL_CONTROL, if known { past } else { 0.0 })?;
    let least = if holds { least.max(past) } else { least };
    // A field that cannot fit its control beside the natural column stacks under its label. The column then keeps its
    // natural width rather than shrink for that field, and every other row decides from its own control's least.
    let stacks = !row.leaf && width + past > room;
    let stack = crate::layout::ambient_width(ctx, &crate::layout::LABEL_STACK, if stacks && known { past } else { 0.0 })?;
    // A row after this one can widen the column past what the control fits beside: the group then measures again.
    if !row.leaf && known && !stacks {
        crate::layout::note_beside(ctx, &crate::layout::LABELS, room - past);
    }
    if stack > 0.0 && width + stack > room {
        return Some(width);
    }
    // A column wider than the cap by no more than the tolerance keeps its width; a capped one stays inside the room.
    let limit = half.min(own_room - least);
    let capped = limit > 0.0 && width > with_tolerance(ctx, limit);
    let column = if capped { limit } else { width };
    // The cap changes when a row after this one needs more past the column, and goes when such a row stacks. A cap that
    // holds already moves with the smallest change.
    if capped {
        crate::layout::note_beside(ctx, &crate::layout::LABEL_CONTROL, least.max(own_room - column));
        crate::layout::note_beside(ctx, &crate::layout::LABEL_STACK, 0.0);
    } else {
        crate::layout::note_beside(ctx, &crate::layout::LABEL_CONTROL, room - column);
    }
    Some(column)
}

/// The column a beside label takes: its width, whether it read the group's column, whether it shares one, and its
/// natural size, measured again at the column's width when its name wraps there.
struct Beside {
    width: f32,
    read: bool,
    grouped: bool,
    natural: Vec2,
}

/// The least width a beside label's column keeps: an inspector's the width the env asks for
/// ([`InspectorLabelColumn`]), a form's the width its own value asks for ([`FormLabelColumn`]); a glyph's none.
pub(super) fn column_floor(env: &Env, glyph: bool) -> f32 {
    match env.values.get::<LabelScheme>() {
        _ if glyph => 0.0,
        LabelScheme::Inspector => env.values.get::<InspectorLabelColumn>().least(),
        LabelScheme::Form => env.values.get::<FormLabelColumn>().least(),
        _ => 0.0,
    }
}

/// Decides the column of a beside label of natural size `natural`, which holds the child `inset` it starts past: the
/// group's column, or the label's own width.
fn beside_column(
    ctx: &egui::Context,
    env: &Env,
    input: &LabelIn<'_>,
    (kids, leaf): (&Ui, &mut LabelLeaf),
    (gap, glyph, inset): (f32, bool, f32),
    mut natural: Vec2,
) -> Beside {
    let own = natural.x.max(column_floor(env, glyph));
    // An inline form shares no label column unless it asks for one ([`CaptionColumn`]): each caption is as wide as its
    // own text.
    let shared = env.values.get::<LabelScheme>() != LabelScheme::Inline || env.values.get::<CaptionColumn>().shared();
    let column = if glyph {
        crate::layout::ambient_width(ctx, &crate::layout::GLYPHS, own)
    } else if shared {
        shared_labels(ctx, input, gap, own)
    } else {
        None
    };
    let width = column.filter(|width| shared && *width > 0.0).unwrap_or(own);
    let read = column.is_some_and(|width| shared && width > 0.0);
    if !glyph && shared && column.is_some() && natural.x > width {
        leaf.wrap_name = true;
        // The text wraps in the column past the inset.
        natural = leaf.measure_in(kids, craft_behavior::Proposal::Width((width - inset).max(0.0)));
        natural.x += inset;
    }
    Beside { width, read, grouped: shared, natural }
}

/// Decides where the label and the control of `input` sit, from `input.control_min`, `input.room` and the group's
/// label column. Shows nothing. It reports the row's own width to that column, the same each time it is asked in a pass.
pub(super) fn decide(ctx: &egui::Context, env: &Env, input: &LabelIn<'_>, kids: &Ui, leaf: &mut LabelLeaf, glyph: bool, flow: Flow) -> Placed {
    let rtl = env.direction.is_rtl();
    let gap = label_gap(env);
    // The hue inks a name or a glyph; the info mark leads a named text label only, and counts in its measure below.
    leaf.hue = input.side.hue;
    leaf.info = input.side.info.clone().filter(|_| !glyph && leaf.named);
    let mut natural = leaf.measure_in(kids, craft_behavior::Proposal::Ideal);
    // A child row steps in: a label after its control moves the control in with it; any other label starts the inset
    // in, and a shared column grows to hold it.
    let inset = super::props::child_inset(&env.tokens, input.side.level);
    let after_column = after_column(ctx, env, input, gap, natural.x);
    let indent = after_column.filter(|column| *column > 0.0).map_or(0.0, |column| column + gap) + inset;
    if input.side.layout == FieldLayout::After && !input.egui_cell {
        // The label takes the room the control and the gap leave, and its detail wraps there.
        let room = (input.row.width() - indent - input.control_min - gap).max(0.0);
        let wraps = natural.x > with_tolerance(ctx, room);
        // A wider label column leaves the label less room: the row's measure holds while the group's column stays
        // within the column it read, or for a label on one line, within the widest column that keeps it there. A help
        // line under the control wraps in the control column, so with one the measure holds only at the column read.
        if let Some(column) = after_column {
            let one_line = with_tolerance(ctx, input.row.width()) - input.control_min - gap - natural.x - gap;
            let holds = if wraps || input.help.is_some() { column } else { one_line };
            crate::layout::note_beside(ctx, &crate::layout::LABELS, holds);
        }
        if wraps {
            natural = leaf.measure_in(kids, craft_behavior::Proposal::Width(room));
        }
    }
    // An egui grid's cell is decided at what it needs from its left edge in any direction (`LabelIn::egui_cell`); a
    // row grows at its end edge.
    let grows = if input.egui_cell { Grows::Cell } else { Grows::End };
    if input.side.layout == FieldLayout::Line {
        let metrics = env.control(input.size);
        let number = metrics.number;
        let flow = if input.egui_cell { widened(flow, natural.x + gap + number, grows) } else { flow };
        let (cell, rest) = flow.take_end(number);
        let width = natural.x.min((rest.rect().width() - gap).max(0.0));
        // The label is centered on the control's line at the top of the cell, which in a row is as tall as the row's
        // room.
        let drop = (metrics.height.min(cell.height()) - natural.y).max(0.0) / 2.0;
        let label = Flow::new(rest.rect(), rtl).align(Vec2::new(width, natural.y), Align::Min, Align::Min).translate(Vec2::new(0.0, drop));
        return Placed { label, control: cell, trailing: Rect::NOTHING, caption: 0.0, column: None };
    }
    let key = if glyph { crate::layout::GLYPHS } else { crate::layout::LABELS };
    let mut read = false;
    // A label before its control takes its inset as part of its width, so the column holds it.
    let label_natural = natural;
    if input.side.layout != FieldLayout::After {
        natural.x += inset;
    }
    // The beside label takes the group's column, not its own width.
    let mut grouped = false;
    let (column, stack_below) = match input.side.layout {
        FieldLayout::Beside => {
            let beside = beside_column(ctx, env, input, (kids, leaf), (gap, glyph, inset), natural);
            (read, grouped, natural) = (beside.read, beside.grouped, beside.natural);
            (beside.width, beside.width + gap + input.control_min)
        }
        FieldLayout::Above => (natural.x, f32::INFINITY),
        // `Line` returned above; an `Inside` label shows no leaf, so it is never decided.
        FieldLayout::After | FieldLayout::Line | FieldLayout::Inside => (natural.x, 0.0),
        FieldLayout::Caption(cell) => {
            let width = match cell {
                ColumnWidth::Fixed(width) => width.min(natural.x),
                _ => natural.x,
            };
            (width, f32::INFINITY)
        }
    };
    let baseline = leaf.baseline.get();
    let caption = if matches!(input.side.layout, FieldLayout::Above | FieldLayout::Caption(_)) { column } else { 0.0 };
    // The room decides; a beside label gets the width it needs even where last frame's content was narrower. A label
    // that never sits beside stacks in an unbounded room as well.
    let pinned = (input.content_row || input.egui_cell) && input.side.layout == FieldLayout::Beside;
    let room = with_tolerance(ctx, input.room);
    let stacks = (room < stack_below || stack_below == f32::INFINITY) && !pinned;
    // A label that sits beside the group's column measured so far stacks once the column passes this.
    if read && !stacks && !pinned {
        crate::layout::note_beside(ctx, &key, room - gap - input.control_min);
        // The help line under the control wraps in the control column, so its measure holds only at the column read.
        if input.help.is_some() {
            crate::layout::note_beside(ctx, &key, column);
        }
    }
    // A row as wide as its content is as wide as the column it read: its measure holds only at that column, so a group
    // whose column ends wider runs the row again there rather than show its control past the row's end.
    if grouped && input.content_width && !stacks {
        crate::layout::note_beside(ctx, &key, column);
    }
    // A stacked label has the row's width at most, where its name elides; in an egui grid's cell it keeps its own.
    let column = if stacks && !input.egui_cell { column.min(input.row.width()) } else { column };
    // A beside label that does not stack takes its column, the gap and the control's least, past the row's end where
    // the row is narrower. An egui grid's cell is as wide as its label and control need, whatever the layout.
    let need = match input.side.layout {
        FieldLayout::After if input.egui_cell => indent + input.control_min + gap + natural.x,
        _ if input.egui_cell && stacks => column.max(input.control_min),
        _ if stacks => 0.0,
        _ => stack_below,
    };
    let flow = widened(flow, need, grows);

    if input.side.layout == FieldLayout::After {
        let flow = if indent > 0.0 { flow.take_start(indent).1 } else { flow };
        let read = after_column.filter(|column| *column > 0.0).map(|column| (key, column));
        Placed { column: read, ..place_after(ctx, input, flow, gap, label_natural, baseline, leaf.first_line.get()) }
    } else {
        let placed = crate::layout::place_label(
            kids,
            input.scope,
            input.size,
            &LabelColumn::new(column, if stacks { f32::INFINITY } else { 0.0 }, gap),
            flow,
            natural.min(Vec2::new(column, natural.y)),
            baseline,
        );
        let mut label = placed.label;
        // The scheme decides where a beside label sits in its column: against the control in a form, at the row's
        // start in an inspector.
        if !placed.stacked && env.values.get::<LabelScheme>() == LabelScheme::Form {
            let spare = (column - label.width()).max(0.0);
            let shift = match env.values.get::<CaptionAlign>() {
                CaptionAlign::End => spare,
                CaptionAlign::Centre => spare / 2.0,
                CaptionAlign::Start => 0.0,
            };
            label = label.translate(Vec2::new(if rtl { -shift } else { shift }, 0.0));
        }
        // The text starts past the child inset its width held.
        let step = inset.min(label.width());
        if rtl {
            label.max.x -= step;
        } else {
            label.min.x += step;
        }
        let read = (read && !stacks && !pinned).then_some((key, column));
        Placed { label, control: placed.control, trailing: Rect::NOTHING, caption, column: read }
    }
}

/// How a flow takes the width its label and control need (`widened`).
#[derive(Clone, Copy)]
enum Grows {
    /// A flow that is too narrow grows at its end edge: the left one under RTL.
    End,
    /// An egui grid's cell: exactly as wide as they need from its left edge, in either direction, narrowed as well as
    /// widened. egui offers a grid's last column the rest of the room, where the control would sit at its far edge
    /// under RTL.
    Cell,
}

/// `flow` widened to `need` as `grows` says.
fn widened(flow: Flow, need: f32, grows: Grows) -> Flow {
    let mut wide = flow.rect();
    match grows {
        Grows::Cell => wide.max.x = wide.min.x + need,
        Grows::End if wide.width() >= need => return flow,
        Grows::End if flow.is_rtl() => wide.min.x = wide.max.x - need,
        Grows::End => wide.max.x = wide.min.x + need,
    }
    Flow::new(wide, flow.is_rtl())
}

/// The gap between a label and its control: `space.gap.item` inside a bar, else the scope's [`LabelGap`].
pub(crate) fn label_gap(env: &Env) -> f32 {
    let gaps = &env.tokens.space.gap;
    if env.values.get::<crate::contract::container::InBar>().0 {
        return gaps.item;
    }
    match env.values.get::<LabelGap>() {
        LabelGap::Inline => gaps.inline,
        LabelGap::Section => gaps.section,
    }
}

/// Where the control sits once `input.control_min` is known: the decision `run` takes, without showing the label. A
/// measuring run calls it after the body ran, with the control minimum that run recorded.
pub(crate) fn control_after(ui: &mut Ui, env: &Env, input: &LabelIn<'_>) -> Placed {
    let ctx = ui.ctx().clone();
    control_in(&ctx, env, input, |builder| alloc::child(ui, builder.scope_id(sub(input.scope, "label_ui"))))
}

/// Where `run` puts the control, asked in `ui` before the body step runs it. The label is measured apart from `ui`, and
/// no transcript around keeps the question: the label step reads the same facts again.
pub(crate) fn control_ahead(ui: &Ui, env: &Env, input: &LabelIn<'_>) -> Placed {
    let ctx = ui.ctx().clone();
    crate::runtime::layout_memory::boundary(&ctx, true, || {
        control_in(&ctx, env, input, |builder| {
            let builder = builder.layer_id(ui.layer_id()).sizing_pass().invisible();
            Ui::new(ctx.clone(), sub(input.scope, "label_ahead"), builder)
        })
    })
}

/// The label step's decision without the label: `open` opens the `Ui` the label is measured in, for a label that shows
/// a leaf.
fn control_in(ctx: &egui::Context, env: &Env, input: &LabelIn<'_>, open: impl FnOnce(UiBuilder) -> Ui) -> Placed {
    let flow = Flow::new(input.row, env.direction.is_rtl());
    let content = input.trailing.x > 0.0;
    if input.side.shows_no_leaf(content) {
        let (control, column) = hidden_control(ctx, env, input, flow, label_gap(env));
        return Placed {
            label: Rect::NOTHING,
            control,
            column: column.map(|column| (crate::layout::LABELS, column)),
            trailing: Rect::NOTHING,
            caption: 0.0,
        };
    }
    let reset = scope::last_reset(ctx, input.scope);
    let slot = reset_slot(env, input.side, reset.is_some());
    let mut leaf = crate::contract::changed(LabelLeaf::new(input.side.kind.shown(input.text).clone(), slot), env);
    leaf.resettable = reset.is_some();
    leaf.after = input.side.layout == FieldLayout::After;
    leaf.trailing = input.trailing;
    leaf.named = !input.side.content_only(content);
    leaf.colon = colon(env, input.side, input.text).filter(|_| leaf.named);
    match &input.side.kind {
        LabelKind::Glyph(glyph) => leaf.glyph = Some(glyph.resolved(env.view())),
        _ => {
            leaf.icon = input.side.icon.clone();
            leaf.detail = input.side.detail.as_ref().map(|detail| env.view().resolve(detail));
        }
    }
    let glyph = leaf.glyph.is_some();
    let kids = open(UiBuilder::new().max_rect(input.row).layout(child::pinned_layout()));
    let installed = Env::install_for(&kids, crate::contract::cx::child_env(env, &crate::contract::cx::Under::new(input.enabled, input.size)));
    let placed = decide(ctx, env, input, &kids, &mut leaf, glyph, flow);
    Env::restore(ctx, installed);
    placed
}
