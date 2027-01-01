//! `Lazy`: a child of a scroll area that runs only while it is in view, and the runner a memoized view shares with it
//! (`runtime::lazy`).

use crate::layout::{GivesWay, flow_region, room_moved, take_cell, take_in_flow};
use crate::runtime::egui::alloc;
use crate::runtime::env::{Env, Flow, Shrink};
use crate::runtime::focus;
use crate::runtime::layout_memory;
use crate::runtime::lazy::{self, Call, Decision, Key, Place};
#[cfg(feature = "testing")]
use crate::runtime::measure::{MemoRun, count_memo_run};
use crate::runtime::replay;
use craft_behavior::Axis;
use egui::{Pos2, Rect, Ui, UiBuilder, Vec2};
use std::hash::Hash;

/// A child of a scroll area that runs only while it is in view. Out of view its content does not run: it takes the
/// extent it had in the last pass that showed it, at any room, and its stops from that pass keep their place in Tab
/// order. A child no pass showed yet takes its estimate: that long along the axes the area scrolls and nothing across
/// them, as a collection places the rows it never built by its item layout's estimate. It runs when that extent
/// meets the view, and while one of the stops of its last run holds keyboard focus or is the target of a focus
/// request. Content that was never shown has no stops to find: Tab reaches it once it was shown, and an app brings
/// it into view with `reveal`. A spatial roving move reaches past it all the same: from a stop of a child that ran,
/// it weighs the members of that child moved to the place of a neighbour that did not run, and when it picks one the
/// neighbour runs and its stop at that member's place takes the focus. Outside a scroll area it always runs.
///
/// It is a child in flow of its body. In a `Grid` or spread `Row` body it holds one cell: its content is the one child
/// in flow that takes the cell, and out of view it takes the cell at its remembered extent, so the cell's row counts
/// it.
///
/// The key names the child among every `Lazy` of its scroll area, nested containers included. The idiom is
/// `Lazy::new(key, estimate).show(ui, |ui| ..)` around each large child (a card, a section of a panel) in the scroll
/// body.
///
/// A memoized view (`MemoView`) is a `Lazy` child keyed by its props: it also keeps what its last run painted and
/// registered, and while its key and the framework inputs it read are unchanged it adds that again in place of running,
/// in view or not.
#[must_use]
pub struct Lazy {
    key: u64,
    /// The extent before the first run; `None` takes one section header's height (`Lazy::measured`).
    estimate: Option<f32>,
    reveal: bool,
    /// Out of view in a scroll area it takes its remembered extent in place of running; a memoized view shown out of
    /// view ([`MemoView::shown_out_of_view`](super::MemoView::shown_out_of_view)) does not.
    pub(super) culls: bool,
}

impl Lazy {
    /// The child keyed `key` in its scroll area. `estimate` is how long it is along the axes the area scrolls, an
    /// app's guess from what it knows without running the child; the child's real extent replaces it once it ran.
    pub fn new(key: impl Hash, estimate: f32) -> Lazy {
        Lazy { key: lazy::lazy_key(key), estimate: Some(estimate), reveal: false, culls: true }
    }

    /// The child keyed `key` in its scroll area, with no guess from the app: it takes its last measured extent, and
    /// before its first run one panel header's height (`size.panel_header`), the least a section of a panel shows.
    pub fn measured(key: impl Hash) -> Lazy {
        Lazy { key: lazy::lazy_key(key), estimate: None, reveal: false, culls: true }
    }

    /// When `reveal` holds, the scroll area glides until the child starts at the view's start (as far as the
    /// content lets it), whether or not the child ran yet: a request of the pass that sets it, as an app's jump to
    /// an item is. A wheel, drag or other move of the area ends the glide.
    pub fn reveal(mut self, reveal: bool) -> Lazy {
        self.reveal = reveal;
        self
    }

    /// Runs `add` in a child `Ui` placed in flow in `ui`, or takes the remembered extent there; `None` when it did not
    /// run.
    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let ctx = ui.ctx().clone();
        crate::runtime::pass_state::in_tree(&ctx, || {
            let env = Env::of(ui);
            match self.run_keyed((ui, env), "Lazy", Key::None, |ui, _| add(ui)) {
                Shown::Ran(out) => Some(out),
                Shown::Replayed(..) | Shown::OutOfView => None,
            }
        })
    }

    /// Marks where the next child in the flow of `ui` starts as this child, without showing one: it takes no room and
    /// no gap, and `reveal` glides the scroll area there. It is for a jump to content that always runs, shown by the
    /// caller after the mark. The estimate is not used, and outside a scroll area it does nothing.
    pub fn mark(self, ui: &mut Ui) {
        let env = Env::of(ui);
        let Some(view) = env.view().lazy_view() else { return };
        let ctx = ui.ctx().clone();
        let id = self.id(ui, &env);
        if self.reveal {
            crate::contract::queue_child_reveal(&ctx, view.owner, id);
        }
        // Only a real run places the children of its scroll area.
        if !ui.is_sizing_pass() && !crate::runtime::measure::active(&ctx) {
            let start = at_start(flow_region(ui, &env), ui.layout().prefer_right_to_left(), Vec2::ZERO);
            let at = Rect::from_min_size(start, Vec2::ZERO);
            lazy::place(&ctx, &view, id, (at, at), lazy::Took::Mark);
        }
    }

    /// The id of the child in `ui`, whose children are placed under `env`: under its scroll area, or under `ui`'s scope
    /// outside every scroll area.
    pub(super) fn id(&self, ui: &Ui, env: &Env) -> egui::Id {
        lazy::lazy_child(env.view().lazy_view().map_or_else(|| ui.scope_id(), |view| view.owner), self.key)
    }

    fn grid_run(&self, ctx: &egui::Context, env: &Env, (sizing, real): (bool, bool), view: Option<lazy::View>) -> Option<lazy::GridRun> {
        let grid = env.grid.filter(|_| self.culls && view.is_some())?;
        if real {
            Some(lazy::GridRun::Layout(grid))
        } else if sizing {
            crate::layout::body::grid_width_track(ctx, env).map(|track| lazy::GridRun::Width { track, least: env.least })
        } else {
            None
        }
    }

    /// The one runner of a `Lazy` child and a memoized view (`MemoView`), named `name` in the count trials: runs `add`,
    /// replays the kept run of a memoized view keyed `key`, or takes the extent of a child out of view. `env` is the
    /// env installed for `ui`.
    pub(super) fn run_keyed<R>(self, (ui, env): (&mut Ui, Env), name: &'static str, key: Key, add: impl FnOnce(&mut Ui, &mut Run) -> R) -> Shown<R> {
        let ctx = ui.ctx().clone();
        let view = env.view().lazy_view();
        let id = self.id(ui, &env);
        let memo = matches!(key, Key::Memo(..));
        let sizing = ui.is_sizing_pass();
        let keyed_reads = if memo && !sizing { lazy::app_value_reads(&ctx, id) } else { Default::default() };
        // The child is not part of its body's transcript: in a real run it counts there by its extent, whether it
        // runs or not, so what scrolls into reach does not change the body's content.
        let real = !sizing && !crate::runtime::measure::active(&ctx);
        // A memoized view whose content filled the axis the body around it shares is one of the children that fill
        // that body: a real run shows it in its share, its content's weight times the share of one, as the body gives a
        // child that fills it directly.
        let pre_fills = env.shares().filter(|_| memo && real).and_then(|axis| lazy::fills(&ctx, id, sizing).filter(|(along, _)| *along == axis));
        let share = pre_fills.and_then(|(axis, weight)| crate::layout::fill_share(&env, axis).map(|share| (axis, share * weight)));
        // A memoized view is one unit of the shrinking row around it. A row that narrows it gives it at most the width
        // its measuring run settled on, the room its place then holds, so a new width runs it. A view the row does not
        // narrow shows as in no room, in the row's flow region: its room does not follow its own content's width, so a
        // new content runs it once and the discard pass its new size asks for replays that run. A view that fills the
        // row takes no part in its shrink step, as a body that fills it does not.
        let shrink = env.shrink.filter(|_| memo);
        let available = room_of(ui, &env, (id, memo), narrowed_width(&ctx, shrink.filter(|_| share.is_none()), id));
        let wrap_offset = (real && memo)
            .then(|| lazy::last_extent(&ctx, id))
            .flatten()
            .map_or(Vec2::ZERO, |size| crate::layout::body::view_wrap_offset(ui, &env, size.x));
        let content_room = room_moved(available, wrap_offset);
        // A memoized view's direct children take the height of the wrapping row's line it goes on, which its place
        // holds, so a line of another height runs it.
        let cell = memo.then(|| crate::layout::view_cell(ui, &env, id)).flatten();
        let row = cell.and_then(|cell| cell.row).or_else(|| memo.then(|| centered_grid_row(ui, &env)).flatten());
        let grid_fill = cell.is_some_and(|cell| cell.fill);
        let wrap_line = memo.then(|| crate::layout::view_line(ui, &env, id)).flatten();
        let owner = view.map(|view| view.owner);
        let grid = self.grid_run(&ctx, &env, (sizing, real), view);
        // A run around this one that is replayed later keeps the child's entry.
        replay::journal(&ctx, || (owner, id), |ctx, &(owner, id)| lazy::keep(ctx, owner, id));
        let mut planned_wrap = None;
        if let Some(view) = view.filter(|_| self.culls) {
            // A run around this child decides it by the scroll view: it replays only while the view is the same.
            replay::note_input(&ctx, crate::runtime::inputs::Input::Scroll);
            let settled_top_row = real && memo && env.grid_top && crate::layout::next_grid_row(&ctx, &env).is_some();
            let at = visibility_rect(ui, &env, (id, key), content_room);
            let estimate = view.estimate(self.estimate.unwrap_or(env.tokens.size.panel_header));
            if self.reveal {
                crate::contract::queue_child_reveal(&ctx, view.owner, id);
            }
            // A later sibling's measure can bring an earlier, skipped view into reach on the
            // line it wraps to. The real run knows that line's height after the sizing sweep.
            let wrapping_line_visible = |measured: Option<(f32, lazy::CenteredChildren)>| {
                real && wrap_line.and_then(|line| line.height).zip(measured).is_some_and(|(height, (width, centered))| {
                    let rect = view_rect(ui, &env, available, Vec2::new(width, centered.height)).translate(wrap_offset);
                    let x = egui::Rangef::new(rect.left() + centered.x.min, rect.left() + centered.x.max);
                    let bounds = Rect::from_x_y_ranges(x, rect.y_range());
                    let clip = Rect::from_x_y_ranges(ui.clip_rect().x_range(), view.rect.y_range());
                    down_by(ui, bounds, (height - centered.height) / 2.0).intersects(view.rect.intersect(clip))
                })
            };
            let decision = lazy::decide(&ctx, id, &view, at, (sizing, settled_top_row), estimate, wrapping_line_visible);
            match grid_probe_decision(&ctx, (id, key), grid, decision) {
                Decision::Run(planned) => planned_wrap = planned,
                Decision::Skip(size) => {
                    ask_pre_fill_share(&ctx, &env, share, pre_fills);
                    skip_child_id(ui);
                    let (slot, reported) = skipped_slot(&ctx, id, size, wrap_line.and_then(|line| line.height).filter(|_| real));
                    let took = place_skipped(ui, &env, (id, memo), view_rect(ui, &env, available, slot), (size, reported.y));
                    if real {
                        layout_memory::backstop(&ctx, id, reported);
                        lazy::replay(&ctx, id);
                        let placed = scroll_rects(took.translate(wrap_offset), row, grid_fill);
                        lazy::place(&ctx, &view, id, placed, lazy::Took::Skipped);
                    }
                    #[cfg(feature = "testing")]
                    count_memo_run(&ctx, name, id, MemoRun::OutOfView, real);
                    return Shown::OutOfView;
                }
            }
        }
        let verify_wrap = |extent| {
            if let Some(planned) = planned_wrap
                && layout_memory::wrapping_footprint_changed(&ctx, id, planned, extent)
            {
                lazy::remeasure_wrap(&ctx, id);
            }
        };
        let place = build_place(&ctx, ui, &env, (id, memo, real), content_room, wrap_line);
        if real && memo {
            crate::runtime::memory::claim_id(&ctx, id, "two memoized views share an id in one pass");
            #[cfg(feature = "testing")]
            lazy::show_handed(&ctx, id, content_room.width());
        }
        let call = if real { Call::Real(place) } else { Call::Measuring { room: sizing.then_some(available), flow: place.flow } };
        // Scroll owners with queued moves wake the settled regions holding them, as routed intents do.
        let settled = if memo && (real || !children_on_line(&ctx, &env, id, sizing)) {
            let moving = crate::contract::steps::scroll_owner::move_targets(&ctx);
            lazy::settled(&ctx, owner, id, call, view, (key, &env), &moving)
        } else {
            None
        };
        // The replay audit runs a view that would replay for real in place of the replay, and compares the two.
        let audited = settled.as_ref().filter(|_| audits(&ctx, real)).map(|replay| replay.shift);
        if let Some(lazy::Replay { size, fills, content_fills, content_facts, handed, rect: ran_at, shift }) = settled
            && audited.is_none()
        {
            ask_pre_fill_share(&ctx, &env, share, pre_fills);
            skip_child_id(ui);
            // A real replay is where the run's content went, moved with the room.
            // A measuring replay selects its line with the extent it returns, which can differ from the last run's.
            let rect = if real { ran_at } else { view_rect(ui, &env, available, size) };
            verify_wrap(content_facts.line_extent(size));
            forward_fills(&ctx, &env, id, fills);
            crate::layout::count_content_fill(&ctx, &env, content_fills);
            let fills = fills.filter(|_| !real);
            let took =
                place_unit(ui, &env, (shrink, fills, false), id, rect.translate(-wrap_offset), (content_facts.line_extent(size).y, content_facts));
            let (actual, bounds) = scroll_rects(took.translate(wrap_offset), row, grid_fill);
            let placed = view.as_ref().map(|view| (view, actual, bounds));
            let kept = replay_kept_run(&ctx, (id, real), content_facts.line_extent(size), &shift, &handed, placed);
            #[cfg(feature = "testing")]
            count_memo_run(&ctx, name, id, MemoRun::Replayed, real);
            return Shown::Replayed(kept, shift);
        }
        let mark = focus::mark(&ctx);
        let mut run = Run {
            recording: memo && real,
            output: None,
            #[cfg(feature = "testing")]
            same_output: None,
        };
        let edits = if run.recording { lazy::edits(&ctx) } else { 0 };
        let seen = if run.recording { crate::runtime::inputs::seen(&ctx) } else { Default::default() };
        // The audited run takes the place of a replay, so its content and its room are the ones its last sizing run
        // served, which may be of an earlier pass.
        #[cfg(feature = "testing")]
        let recalled = if run.recording && audited.is_some() { lazy::recall_handed(&ctx, id, (key, &env), content_room.width()) } else { Vec::new() };
        if run.recording {
            open_record(&ctx, audited.is_some());
        }
        if memo {
            crate::layout::open_view_fill(&ctx, id);
            crate::layout::open_view_children(&ctx, id);
        }
        let mut child = alloc::child(ui, UiBuilder::new().max_rect(content_room).layout(place.layout).scope_id(id));
        // Its extent in the body around it comes from its content's measure, so a change inside reaches that body. The
        // content runs in the env of `ui`, as the direct children of the body around it: a plain `Lazy` keeps their
        // line, cells and shrink step, and a memoized view starts its own room on top of it.
        let content = || layout_memory::boundary(&ctx, false, || Env::run_in(&mut child, env.clone(), |child| add(child, &mut run)));
        // A memoized view's sizing run keeps what it handed forward with its measure, for the sizing runs that take it.
        let (out, handed) = if memo && sizing { layout_memory::handing_forward(&ctx, content) } else { (content(), Default::default()) };
        #[cfg(feature = "testing")]
        layout_memory::forget_recalled(&ctx, &recalled);
        let content_rect = child.min_rect();
        // The child `Ui` writes its widget rect when it drops: the record holds it as written.
        drop(child);
        let rect = measured_rect(ui, &env, available, content_rect, (memo, real));
        let (fills, content_facts) = if memo {
            let stretched = wrap_line.and_then(|line| line.height).is_some();
            let placed_height = (wrap_line.is_some() || cell.is_some()).then(|| rect.height());
            (crate::layout::take_view_fill(&ctx, id), crate::layout::close_view_children(&ctx, id, content_rect, placed_height, stretched))
        } else {
            (None, lazy::ContentFacts::default())
        };
        // The extent the run reports to the layout memory (`lazy::ContentFacts::line_extent`).
        let line_extent = content_facts.line_extent(rect.size());
        verify_wrap(line_extent);
        forward_fills(&ctx, &env, id, fills);
        let content_fills = crate::layout::take_view_content_fill(&ctx, &env, id, memo);
        let record = run.recording.then(|| replay::close(&ctx, place.layer));
        if let Some(shift) = audited {
            let scroll = scroll_rects(rect, row, grid_fill);
            return place_audit_run(
                ui,
                &env,
                Audited {
                    name,
                    id,
                    view,
                    rect,
                    flow_rect: rect.translate(-wrap_offset),
                    line_extent,
                    content_facts,
                    scroll,
                    record: record.as_ref(),
                    shift,
                },
                out,
                &run,
            );
        }
        #[cfg(feature = "testing")]
        if let Some(record) = &record
            && crate::runtime::audit::on(&ctx)
        {
            crate::runtime::audit::name_callback(&ctx, name, record);
        }
        if real {
            layout_memory::backstop(&ctx, id, line_extent);
            if env.grid.is_some() && cell.is_some_and(|cell| cell.fill != content_facts.single_grid_fill) {
                // The child's painted bounds changed even if its measured height did not.
                use crate::runtime::egui::sizing::{Rerun, request_discard};
                request_discard(&ctx, Rerun::Layout);
            }
        }
        if memo {
            place_unit(ui, &env, (shrink, fills.filter(|_| !real), true), id, rect.translate(-wrap_offset), (line_extent.y, content_facts));
        } else {
            crate::layout::close_flow_start(&ctx, &env);
            alloc::advance_past(ui, rect);
        }
        // Complete geometry from the run's discovered reads while keeping the props key taken before
        // the run. Each sizing measure keeps only its own reads; the real key also follows retained measures.
        let stored_key = match key {
            Key::Memo(inputs, _) => {
                let mut reads = keyed_reads;
                layout_memory::extend_app_value_reads(&mut reads, &handed.app_values);
                if let Some(record) = &record {
                    layout_memory::extend_app_value_reads(&mut reads, &record.facts.app_values);
                }
                Key::Memo(inputs, lazy::geometry_key(&ctx, &env, &reads))
            }
            Key::None => Key::None,
        };
        if view.is_some() || memo {
            let registered = real.then(|| record.as_ref().map_or_else(|| focus::transcript(&ctx, mark), |record| record.focus.clone()));
            let measured =
                lazy::Measured { size: rect.size(), key: stored_key, room: content_room, flow: place.flow, fills, content_fills, content_facts };
            lazy::shown(&ctx, owner, id, sizing, (measured, handed), registered, grid);
        }
        if let Some(view) = view
            && real
        {
            lazy::place(&ctx, &view, id, scroll_rects(rect, row, grid_fill), lazy::Took::Ran);
        }
        if let Some(record) = record {
            // The props key from before the run: a run that wrote through its props moved the key, so the view runs once more,
            // from the written value, before it replays.
            lazy::ran(&ctx, id, record, place, rect, lazy::Ran { key: stored_key, edits, seen, view, output: run.output.take(), content_facts });
        }
        #[cfg(feature = "testing")]
        if memo {
            count_memo_run(&ctx, name, id, MemoRun::Ran, real);
        }
        // The name is read by the count trials only.
        let _ = name;
        Shown::Ran(out)
    }
}

/// Takes the auto id of `ui` that the child's own `Ui` takes in a run, for a pass that replays or skips the child: what
/// `ui` shows after the child has the same ids in every pass.
fn skip_child_id(ui: &mut Ui) {
    ui.skip_ahead_auto_ids(1);
}

/// Asks the enclosing body for a fill share when a skipped or replayed memoized view fills its shared axis.
fn ask_pre_fill_share(ctx: &egui::Context, env: &Env, share: Option<(Axis, f32)>, pre_fills: Option<(Axis, f32)>) {
    if share.is_none()
        && let Some((axis, weight)) = pre_fills
    {
        crate::layout::ask_fill_share(ctx, env, axis, weight);
    }
}

/// Captures the placement and rendering environment for a memoized view run.
fn build_place(
    ctx: &egui::Context,
    ui: &Ui,
    env: &Env,
    (id, memo, real): (egui::Id, bool, bool),
    room: Rect,
    wrap_line: Option<crate::runtime::env::ViewLine>,
) -> Place {
    let access = crate::runtime::egui::access::builds_nodes(ctx);
    let layer = ui.layer_id();
    Place {
        room,
        clip: ui.clip_rect(),
        layer,
        parent: ui.unique_id(),
        layout: *ui.layout(),
        pixels_per_point: ctx.pixels_per_point(),
        atlas: ctx.fonts(|fonts| fonts.atlas_generation()),
        access,
        access_map: access.then(|| crate::runtime::egui::areas::to_parent(ctx, layer)).flatten(),
        opacity: ui.opacity(),
        fades_disabled: crate::runtime::egui::style::fades_disabled(ui),
        overlay_exiting: real && memo && crate::runtime::overlay::drawing_exiting(ctx),
        env: env.key,
        flow: flow_around(ui, env, memo, id, ui.is_sizing_pass(), real.then_some(room.top())).on_wrap_line(wrap_line),
    }
}

/// Replays the kept run of a settled view: notes the reads its kept run made, then, in a real run, backstops its
/// `line_extent`, replays its record moved by `shift` and places it at `placed`; in a measuring run, hands `handed`
/// forward again. Returns the kept run's output.
fn replay_kept_run(
    ctx: &egui::Context,
    (id, real): (egui::Id, bool),
    line_extent: Vec2,
    shift: &egui::RecordShift,
    handed: &layout_memory::Handed,
    placed: Option<(&lazy::View, Rect, Rect)>,
) -> Option<lazy::Output> {
    if let Some((reads, sensed)) = lazy::kept_reads(ctx, id) {
        layout_memory::note_replayed(ctx, &reads, sensed);
    }
    if real {
        layout_memory::backstop(ctx, id, line_extent);
        let kept = lazy::replay_settled(ctx, id, shift);
        if let Some((view, took, bounds)) = placed {
            lazy::place(ctx, view, id, (took, bounds), lazy::Took::Ran);
        }
        kept
    } else {
        layout_memory::hand_forward_again(ctx, handed);
        // The kept real run's output, laid out in that run's room and flow: a caller that measures sizes from
        // the extent this call takes, never from rects in it.
        lazy::kept_output(ctx, id)
    }
}

/// A skipped cell contributes its remembered minimum in an intrinsic Grid track. A least probe refreshes an
/// obsolete minimum instead of dropping the constraint. Other layouts keep the child's ordinary extent.
/// A skipped cell needs no separate width request because the least probe leaves a `GridMinimum` that widens the cell
/// in the ordinary sweep.
fn grid_probe_decision(ctx: &egui::Context, (id, key): (egui::Id, Key), grid: Option<lazy::GridRun>, decision: Decision) -> Decision {
    let (Some(lazy::GridRun::Width { track, least }), Decision::Skip(size)) = (grid, decision) else { return decision };
    let width = match lazy::grid_width(ctx, id, key, track, least) {
        lazy::GridWidth::Unknown => {
            if least {
                0.0
            } else {
                size.x
            }
        }
        lazy::GridWidth::Remembered(width) => {
            if least {
                width
            } else {
                size.x.max(width)
            }
        }
        lazy::GridWidth::Refresh => return Decision::Run(None),
    };
    Decision::Skip(Vec2::new(width, size.y))
}

/// The extent a child out of view takes: `size`, or, in a real run on a wrapping row's line of `line_height`, the
/// extent the sizing skip planned with, grown to the line's height. With it, the extent it reports to the layout memory:
/// the one before it grew, as a run whose content took the line's height reports its content's own height
/// (`lazy::ContentFacts::line_extent`).
fn skipped_slot(ctx: &egui::Context, id: egui::Id, size: Vec2, line_height: Option<f32>) -> (Vec2, Vec2) {
    let Some(height) = line_height else {
        return (size, size);
    };
    let planned = lazy::sizing_extent(ctx, id).unwrap_or(size);
    (Vec2::new(planned.x, planned.y.max(height)), planned)
}

/// Places a child out of view at `rect`, the extent `size` it keeps, and returns where it went. A memoized view, and
/// any child of a shrinking row, takes its place as a view does; on a row counting its shrink step, the kept extent is
/// one fixed unit, as it neither grows nor narrows until it runs. Any other child takes `size` in the flow.
fn place_skipped(ui: &mut Ui, env: &Env, (id, memo): (egui::Id, bool), rect: Rect, (size, own): (Vec2, f32)) -> Rect {
    if !memo && env.shrink.is_none() {
        return take_in_flow(ui, env, size).0;
    }
    let mut content_facts = lazy::content_facts(ui.ctx(), id, ui.is_sizing_pass());
    // The remembered minimum stands for the requested width, and for the content of a view that fills its column.
    content_facts.asked_width = lazy::AskedWidth::default();
    content_facts.fills_cell = content_facts.fills_cell.map(|_| rect.width());
    // A skipped view keeps its collection markers and leaves out its measured widths.
    content_facts.held_widths = content_facts
        .held_widths
        .map(|widths| if widths.min == f32::NEG_INFINITY { egui::Rangef::new(f32::NEG_INFINITY, f32::NEG_INFINITY) } else { egui::Rangef::NOTHING });
    let took = place_view(ui, env, id, rect, (own, content_facts));
    if let Some(Shrink::Count(row)) = env.shrink {
        let width = rect.width();
        crate::layout::report_shrink(ui.ctx(), row, id, width, width, Some((width, width)), (GivesWay::Last, None));
        if let Some(view) = env.view().lazy_view().filter(|view| view.axes.0) {
            crate::layout::report_past_view(ui.ctx(), row, view.past_end(rect));
        }
    }
    took
}

/// Places the audit run of a view that would have replayed, as a replay places it, and compares the run with the kept
/// run replayed at the place `shift` names (`runtime::audit`). It keeps the kept run: every later pass compares with
/// what a replay adds.
fn place_audit_run<R>(ui: &mut Ui, env: &Env, audited: Audited<'_>, out: R, run: &Run) -> Shown<R> {
    let Audited { name, id, view, rect, flow_rect, line_extent, content_facts, scroll, record, shift } = audited;
    let ctx = ui.ctx().clone();
    layout_memory::backstop(&ctx, id, line_extent);
    place_view(ui, env, id, flow_rect, (line_extent.y, content_facts));
    if let Some(view) = view {
        lazy::place(&ctx, &view, id, scroll, lazy::Took::Ran);
    }
    #[cfg(feature = "testing")]
    {
        if let Some(record) = record {
            lazy::audit(&ctx, name, id, crate::runtime::audit::Shown { record, rect, output: run.output.as_ref() }, run.same_output, &shift);
        }
        count_memo_run(&ctx, name, id, MemoRun::Replayed, true);
    }
    let _ = (name, rect, record, run, shift);
    Shown::Ran(out)
}

/// What the runner hands its audit step.
struct Audited<'a> {
    name: &'static str,
    id: egui::Id,
    view: Option<lazy::View>,
    rect: Rect,
    /// The slot the view occupies before line alignment.
    flow_rect: Rect,
    /// The extent it reports to the layout memory (`lazy::ContentFacts::line_extent`).
    line_extent: Vec2,
    content_facts: lazy::ContentFacts,
    /// The painted rect and the bounds used for scroll anchoring.
    scroll: (Rect, Rect),
    record: Option<&'a replay::Record>,
    /// Where the replay would have added the kept run.
    shift: egui::RecordShift,
}

/// Whether the replay audit runs a child that would replay in a pass whose runs are `real` (test builds only). A pass
/// egui will discard paints nothing, so a run there is no shown run to compare with: the child replays.
fn audits(ctx: &egui::Context, real: bool) -> bool {
    #[cfg(feature = "testing")]
    return real && !ctx.will_discard() && crate::runtime::audit::runs(ctx);
    #[cfg(not(feature = "testing"))]
    {
        let _ = (ctx, real);
        false
    }
}

/// Opens the record around a recording run, an audit run's when `audited`.
fn open_record(ctx: &egui::Context, audited: bool) {
    #[cfg(feature = "testing")]
    if audited {
        replay::open_audit(ctx);
        return;
    }
    let _ = audited;
    replay::open(ctx);
}

/// The flow facts of the body around a child shown under `env` (`Place::flow`). A memoized view's also hold where it
/// stands in that body's flow, which its content goes on with (`layout::open_view_flow`), the width of the `Grid` cell
/// it takes, which its content's direct children take (`layout::view_cell`), and the row line its children
/// take their slots on (`children_on_line`) of the view `id` in a run of this kind (`sizing`), and the share of the body
/// its filling children take, when its content filled the axis that body shares.
fn flow_around(ui: &Ui, env: &Env, memo: bool, id: egui::Id, sizing: bool, room_top: Option<f32>) -> Flow {
    if !memo {
        return env.flow();
    }
    let ctx = ui.ctx();
    let line = env.row_line.filter(|_| children_on_line(ctx, env, id, sizing));
    // Only a view whose content filled the axis the body shares takes the body's share into its place.
    let share = env
        .shares()
        .and_then(|axis| lazy::fills(ctx, id, sizing).filter(|(along, _)| *along == axis).and_then(|_| crate::layout::fill_share(env, axis)));
    let cell = crate::layout::view_cell(ui, env, id);
    env.flow()
        .in_flow(crate::layout::flow_start(ctx, env), env.flow_gap(), cell)
        .with_share(share)
        .on_line(line)
        .on_grid_row(room_top.zip(cell.and_then(|cell| cell.row)))
}

/// Where content of `size` starts in `region`: at its start edge, the right one in a right-to-left layout.
fn at_start(region: Rect, rtl: bool, size: Vec2) -> Pos2 {
    Pos2::new(if rtl { region.max.x - size.x } else { region.min.x }, region.min.y)
}

/// The width that the shrinking row of `shrink` narrows its unit `id` to, when its shrink step does.
fn narrowed_width(ctx: &egui::Context, shrink: Option<Shrink>, id: egui::Id) -> Option<f32> {
    let Some(Shrink::Apply(row)) = shrink else { return None };
    crate::layout::shrink_cap(ctx, row, id).filter(|cap| cap.narrowed).map(|cap| cap.width)
}

/// The room of the child `id` in `ui`, a memoized view's when `memo`: the flow region at most `cap` wide. A memoized
/// view's region in a wrapping row is the next line when the extent its last run took does not fit the rest of the line,
/// as a child the row allocates goes there (`layout::wrapped_region`), and its room then moves to its row's line
/// (`on_row_line`) or its cell's middle (`in_grid_cell`).
fn room_of(ui: &Ui, env: &Env, (id, memo): (egui::Id, bool), cap: Option<f32>) -> Rect {
    let rtl = ui.layout().prefer_right_to_left();
    let wrapped = lazy::last_extent(ui.ctx(), id).filter(|_| memo).and_then(|size| crate::layout::wrapped_region(ui, env, size.x));
    let mut region = wrapped.unwrap_or_else(|| flow_region(ui, env));
    // A wrapping row measures each unit at the full line width before deciding which line takes it. A row that scrolls
    // along its line has no finite measuring width, and the room keeps its region's bounds.
    if let Some(width) = memo.then(|| wrapping_width(ui, env)).flatten() {
        if rtl {
            region.min.x = region.max.x - width;
        } else {
            region.max.x = region.min.x + width;
        }
    }
    let room = cap.map_or(region, |cap| at_most(region, rtl, cap));
    if memo { in_grid_cell(ui, env, id, on_row_line(ui, env, id, room)) } else { room }
}

/// Whether `ui` places children under `env` in a wrapping row outside a grid cell.
fn in_wrapping_row(ui: &Ui, env: &Env) -> bool {
    env.grid.is_none() && env.flow_body.is_some() && ui.layout().main_wrap && ui.layout().is_horizontal()
}

/// The line width of the wrapping row that places children in `ui` under `env`: the room it offers each child, which
/// a container that sets a paragraph line length bounds already. `None` outside a wrapping row, and in a row that
/// scrolls along its line, which does not wrap.
fn wrapping_width(ui: &Ui, env: &Env) -> Option<f32> {
    let width = crate::layout::flow_room(ui, env).x;
    (in_wrapping_row(ui, env) && width.is_finite()).then_some(width)
}

/// The bounds the out-of-view decision measures the child `id` by, a memoized view's when `memo`, for an extent of
/// `size` in its room `available`. A memoized view in a wrapping row can take the current or next line after its
/// content changes, so each possible placement is tested: each placement on the current line down to the next line's
/// top; and, where the row can wrap the view, the whole width of the next line, which new content can take. The facts
/// are read here, before the decision, which calls the returned closure.
fn visibility_rect(ui: &Ui, env: &Env, (id, key): (egui::Id, Key), available: Rect) -> impl Fn(Vec2) -> [Option<Rect>; 3] {
    let memo = matches!(key, Key::Memo(..));
    let (width, row) = if memo { decided_extent(ui, env, id, key, available) } else { (None, None) };
    let cull_offset = Vec2::new(0.0, crate::layout::body::grid_cull_offset(ui, env));
    let rtl = ui.layout().prefer_right_to_left();
    let line = (memo && in_wrapping_row(ui, env)).then(|| (flow_region(ui, env), ui.min_rect().bottom() + ui.spacing().item_spacing.y));
    // The next line as the row wraps a child there: in a row of finite line width, once its current line has begun.
    let next = line.filter(|_| wrapping_width(ui, env).is_some()).and_then(|_| crate::layout::wrapped_region(ui, env, f32::INFINITY));
    move |size: Vec2| {
        let size = Vec2::new(width.map_or(size.x, |width| width.max(size.x)), size.y);
        let rect = row_bounds(Rect::from_min_size(at_start(available, rtl, size), size), row).translate(cull_offset);
        let current = |mut rect: Rect| {
            if let Some((_, next_top)) = line {
                rect.max.y = rect.max.y.max(next_top);
            }
            rect
        };
        [
            Some(current(rect)),
            line.map(|(line, _)| current(Rect::from_min_size(at_start(line, rtl, size), size))),
            next.map(|next| Rect::from_min_size(next.min, Vec2::new(next.width(), size.y))),
        ]
    }
}

/// The width and vertical span the out-of-view decision measures the memoized view `id` by in its room `available`,
/// where they differ from the extent it took: in a `Grid` cell, at least the cell's width, which its content's direct
/// children take; and, in a cell of a grid that sets its cells in the middle of their row, the whole of its row
/// (`layout::next_grid_row`), or the room's height in a row no pass measured yet. A view whose content changes moves
/// within its row, so it runs whenever its row is in view.
fn decided_extent(ui: &Ui, env: &Env, id: egui::Id, key: Key, available: Rect) -> (Option<f32>, Option<egui::Rangef>) {
    let ctx = ui.ctx();
    let cell = crate::layout::view_cell(ui, env, id);
    let row = cell.and_then(|cell| cell.row).or_else(|| {
        if env.grid_top {
            // Changed props may introduce a Fill child. The settled row bounds decide when they are known.
            // Before the row is measured, using the whole remaining grid room would run distant cells.
            let row = crate::layout::next_grid_row(ctx, env)?;
            let may_fill = cell.is_some_and(|cell| cell.fill) || !lazy::measured_at_width(ctx, id, key, available.width());
            may_fill.then_some(row)
        } else {
            crate::layout::next_grid_cell(ctx, env, Vec2::ZERO).map(|_| crate::layout::next_grid_row(ctx, env).unwrap_or(available.y_range()))
        }
    });
    (cell.map(|cell| cell.width), row)
}

/// The vertical span of the row of the next cell under `env`, when that cell is in a `Grid` that sets its cells in the
/// middle of their row (`in_grid_cell`) and a pass measured the row; `None` elsewhere and on a row's line.
fn centered_grid_row(ui: &Ui, env: &Env) -> Option<egui::Rangef> {
    if env.grid_top || env.row_line.is_some_and(|line| line.places) { None } else { crate::layout::next_grid_row(ui.ctx(), env) }
}

/// `rect` stretched across the vertical span `row`, and below it when `rect` is taller: the bounds a memoized view in a
/// centered `Grid` cell is decided out of view by and the scroll anchor it reports (`lazy::place`). The anchor stays at
/// the row's top when the view's extent changes and it moves within the row, so the scroll view does not move.
fn row_bounds(rect: Rect, row: Option<egui::Rangef>) -> Rect {
    row.map_or(rect, |row| Rect::from_x_y_ranges(rect.x_range(), egui::Rangef::new(row.min, row.max.max(row.min + rect.height()))))
}

fn scroll_rects(rect: Rect, row: Option<egui::Rangef>, grid_fill: bool) -> (Rect, Rect) {
    let bounds = row_bounds(rect, row);
    let actual = if grid_fill { bounds } else { rect };
    (actual, bounds)
}

/// Where a memoized view of extent `size` stands in `ui`, from its room `available`: on the next line of a wrapping
/// `Row` when it does not fit the rest of the line (`layout::wrapped_region`). Measuring runs and views skipped out of
/// view select their line from the extent they take.
fn view_rect(ui: &Ui, env: &Env, available: Rect, size: Vec2) -> Rect {
    let room = crate::layout::wrapped_region(ui, env, size.x).unwrap_or(available);
    Rect::from_min_size(at_start(room, ui.layout().prefer_right_to_left(), size), size)
}

/// A measuring run places a memoized view's measured extent as a unit before the wrapping row counts its line.
/// Real runs keep their content's rect, where their output and records were produced.
fn measured_rect(ui: &Ui, env: &Env, available: Rect, rect: Rect, (memo, real): (bool, bool)) -> Rect {
    if memo && !real { view_rect(ui, env, available, rect.size()) } else { rect }
}

/// `region` cut to `width` at most, from its start edge.
fn at_most(region: Rect, rtl: bool, width: f32) -> Rect {
    let size = Vec2::new(width.min(region.width()), region.height());
    Rect::from_min_size(at_start(region, rtl, size), size)
}

/// Places the extent `rect` of the memoized view `id` in flow in `ui` (`place_view`) as one unit of the body around it,
/// and returns the rect it took. `fills` is the axis the body shares which the view's content filled in a measuring
/// run, with the sum of the weights of the children that filled it: those children are children that fill the body, as
/// shown there directly, and the view takes what its content took with them. In the first sweep of the body's
/// measuring run (`counting_fills`), outside the least measure, a content that ran counted its filling children and
/// took nothing for them; a replay (`ran` false) counts them with that weight. In a shrinking row it is a unit that
/// does not narrow below what it takes, as a body that fills the row is.
///
/// Any other view reports its extent to the shrinking row around it: what it takes, in the row's counting sweep, and
/// its least, in the sweep that asks the row's body units for theirs. Like a body unit, it narrows from what it takes
/// in no room down to what it takes with every leaf at its least.
fn place_unit(
    ui: &mut Ui,
    env: &Env,
    (shrink, fills, ran): (Option<Shrink>, Option<(Axis, f32)>, bool),
    id: egui::Id,
    rect: Rect,
    content: (f32, lazy::ContentFacts),
) -> Rect {
    let ctx = ui.ctx().clone();
    let Some((axis, weight)) = fills.filter(|(axis, _)| env.shares() == Some(*axis)) else {
        let took = place_view(ui, env, id, rect, content);
        match shrink {
            Some(Shrink::Count(row)) => crate::layout::report_shrink(&ctx, row, id, rect.width(), rect.width(), None, (GivesWay::Last, None)),
            Some(Shrink::Least(row)) => crate::layout::report_least(&ctx, row, id, rect.width()),
            _ => {}
        }
        return took;
    };
    if !ran && crate::layout::counting_fills(&ctx, env, axis) && !env.least {
        crate::layout::count_fill_view(&ctx, env, weight);
    }
    let took = place_view(ui, env, id, rect, content);
    if let (Axis::X, Some(Shrink::Count(row))) = (axis, shrink) {
        crate::layout::report_shrink_floor(&ctx, row, id, rect.width(), rect.width(), None);
    }
    took
}

/// Places a memoized view's extent `rect` in flow in `ui`, as its run and its replay both do, and returns `rect`: in the
/// `Grid` or spread `Row` body that encloses `ui` directly the view takes the next cell at its extent, as its content
/// starts a layout room of its own and takes none; elsewhere the flow moves past `rect`, and in a wrapping `Row` the view
/// counts on its line (`layout::take_view_in_flow`), where a memoized view whose content holds it counts it `own` tall.
/// The view reports its children's requested widths and the widths their collections measure at. A view whose
/// children all fill a content column fills its cell. Overflow leaves the column width alone. In an unwrapped `Row` a
/// view as tall as its one-line children counts on the row's line (`layout::report_view_line`), unless its children took
/// their slots there and counted themselves (`children_on_line`).
fn place_view(ui: &mut Ui, env: &Env, id: egui::Id, rect: Rect, (own, content): (f32, lazy::ContentFacts)) -> Rect {
    if let Some(centered) = content.centered.filter(|_| !children_on_line(ui.ctx(), env, id, ui.is_sizing_pass())) {
        crate::layout::report_view_line(ui.ctx(), env, rect.height(), centered.height);
    }
    let mut cell = rect.size();
    if let Some(widths) = content.held_widths {
        crate::layout::report_view_held_cell(ui.ctx(), env, widths);
    }
    if let Some(width) = content.fills_cell {
        crate::layout::fills_next_cell(ui.ctx(), env, width);
        let real = !ui.is_sizing_pass() && !crate::runtime::measure::active(ui.ctx());
        if real && crate::layout::in_grid_content_column(ui.ctx(), env) {
            let column = crate::layout::flow_fill_room(ui, env).x;
            if column > 0.0 {
                cell.x = cell.x.min(column);
            }
        }
    }
    if take_cell(ui, env, cell).is_none() {
        crate::layout::take_view_in_flow(ui, env, rect, own, content.centered);
    } else if cell.x < rect.width() && !crate::layout::report_overhang(ui.ctx(), env, rect) {
        ui.expand_to_include_x(if ui.layout().prefer_right_to_left() { rect.min.x } else { rect.max.x });
    }
    crate::layout::report_asked_width(ui.ctx(), env, content.asked_width);
    rect
}

/// The room of the memoized view `id` in the flow region `room` of `ui`. Its content starts a layout room of its own
/// (`Env::start_room`), so it would sit at the top of the unwrapped `Row` around it; as a child placed in flow
/// (`place_in_cell`), a view of one line sits with its centre on the row's line instead: its room moves down by the
/// whole pixels that put the centre of the extent it took (in this pass's measuring run, else its last real run) there.
/// A view taller than that reaches, and a view no run measured yet, stays at the row's top. The room keeps its size, so a
/// kept run replays moved with it. Only a direct child of the row moves (`RowLine::places`): a view nested in another
/// view's content stands in the room the outer view already moved. A view whose children take their slots on the line
/// (`children_on_line`) does not move: its room stays unmoved, and its children, which are the row's own children that
/// fill it, sit on the line themselves.
fn on_row_line(ui: &Ui, env: &Env, id: egui::Id, room: Rect) -> Rect {
    if children_on_line(ui.ctx(), env, id, ui.is_sizing_pass()) {
        return room;
    }
    let Some(centre) = env.row_line.filter(|line| line.places).and_then(|line| line.centre) else {
        return room;
    };
    let Some(size) = lazy::last_extent(ui.ctx(), id) else {
        return room;
    };
    down_by(ui, room, centre - size.y / 2.0)
}

/// The room of the memoized view `id` in the flow region `room` of `ui`, when the view is a cell of a `Grid` that sets
/// its cells in the middle of their row (`CellAlign::Center`). Its content starts a layout room of its own, so it would
/// sit at the top of its cell; as a child placed in flow (`place_in_cell`), a view sits at the vertical middle of its
/// cell instead: its room moves down by the whole pixels that put the center of the extent it took (in this pass's
/// measuring run, else its last real run) at the middle of the cell. A view as tall as its row, a view no run measured
/// yet and a view on a row's line (`on_row_line`) stay where they are. The room keeps its size, so a kept run replays
/// moved with it.
fn in_grid_cell(ui: &Ui, env: &Env, id: egui::Id, room: Rect) -> Rect {
    if env.grid_top || env.row_line.is_some_and(|line| line.places) {
        return room;
    }
    let Some(size) = lazy::last_extent(ui.ctx(), id) else {
        return room;
    };
    let Some(cell) = crate::layout::next_grid_cell(ui.ctx(), env, size) else {
        return room;
    };
    down_by(ui, room, (cell.height() - size.y) / 2.0)
}

/// `room` moved down by `above` rounded to whole pixels of `ui`, when that is more than nothing.
fn down_by(ui: &Ui, room: Rect, above: f32) -> Rect {
    let pixels_per_point = ui.ctx().pixels_per_point();
    let above = (above * pixels_per_point).round() / pixels_per_point;
    if above.is_finite() && above > 0.0 { room_moved(room, Vec2::new(0.0, above)) } else { room }
}

/// Whether the direct children of the memoized view `id` shown under `env` take their own slots on the line of the row
/// around it: in a row that shares its width, once the view's content filled that width (in its last run of this kind,
/// `sizing`), they are the row's children that fill it (`Scoped::start_view_room`). The view then does not move to the
/// line, and a measuring run runs it, so its children report their lines to the row.
pub(super) fn children_on_line(ctx: &egui::Context, env: &Env, id: egui::Id, sizing: bool) -> bool {
    env.row_line.is_some_and(|line| line.places)
        && env.shares() == Some(Axis::X)
        && lazy::fills(ctx, id, sizing).is_some_and(|(axis, _)| axis == Axis::X)
}

/// Notes the axis and the weight the memoized view `id` filled with (`fills`) for a memoized view whose content holds
/// it (`layout::note_view_fill`), so that view counts them when it replays.
fn forward_fills(ctx: &egui::Context, env: &Env, id: egui::Id, fills: Option<(Axis, f32)>) {
    if let Some((axis, weight)) = fills {
        crate::layout::note_view_fill(ctx, env, id, axis, weight);
    }
}

/// What a child came to in a pass.
pub(super) enum Shown<R> {
    /// It ran and returned this.
    Ran(R),
    /// It took the extent of its kept run, and added that run again in a real run; with what a memoized view's run
    /// returned, as the run left it, and the shift the replay moved the run by (none in a measuring run).
    Replayed(Option<lazy::Output>, egui::RecordShift),
    /// It is out of view in its scroll area.
    OutOfView,
}

/// The run of a child: whether it records what it adds for a replay.
pub(super) struct Run {
    recording: bool,
    /// What a memoized view's run returned, which its replays return.
    pub(super) output: Option<lazy::Output>,
    /// Whether two outputs of a memoized view are equal, for the replay audit.
    #[cfg(feature = "testing")]
    pub(super) same_output: Option<crate::runtime::audit::SameOutput>,
}
