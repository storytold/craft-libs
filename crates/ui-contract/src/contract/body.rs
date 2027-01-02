//! The body step (16.3): the regions of a container (header, body with its scroll region, footer), open and
//! gate state, scroll offset, move and resize, and the zoomed canvas body.

use super::ContainerProps;
use super::cx::BodyCx;
use super::overlay::PlacementChange;
use crate::runtime::memory::SaveKey;
use crate::runtime::motion::Presence;
use crate::runtime::overlay::CloseReason;
use crate::runtime::windows::ResizeEdge;
use craft_behavior::{ScrollPos, WheelRoom, WheelTaker};
use egui::{Id, Rect, Ui, Vec2};
use std::sync::Arc;

mod hooks;
mod inherit;
mod looks;
mod open;
mod pane;
mod placement;
mod presses;
mod regions;
mod reorder;

pub(crate) mod scroll;
mod size;
pub(crate) use size::EnvFacts;
mod view;
mod window;

use looks::SharedLooks;
pub(crate) use open::unshown;
pub(crate) use pane::holds_pane_grip;
pub(crate) use placement::{forget_drop, saved_layer_size, shown_placement};
#[doc(hidden)]
pub(crate) use regions::PartSlots;
pub use regions::pad_of;
#[doc(hidden)]
pub use reorder::REORDER_BAND;
pub use scroll::{STRIP_BACK, STRIP_FORWARD};
pub(crate) use window::MOVE_BAND;
use window::WindowMode;
pub use window::{WindowKeys, grip_band, keep_inside};

/// The scroll region's view in the last pass that showed it.
#[derive(Clone, Default)]
struct BodyView {
    view: Option<[f32; 4]>,
    /// The part of `view` the content scrolled through (`seen_view`), as the pass's input step found it.
    seen: Option<[f32; 4]>,
}

pub(super) struct BodyHooks<'b> {
    pub(super) body: &'b mut dyn FnMut(&mut Ui, &mut BodyCx<'_>),
    /// The container's props, cloned once for the run: every hook and the measuring run read this copy.
    props: Arc<ContainerProps>,
    /// The container's axis keeps its left-to-right order (`Props::ltr_axis`), read before step 1 takes its `Common`.
    ltr_axis: bool,
    /// The container's header, body and end region stand right to left (`BodyHooks::read_direction`).
    frame_rtl: bool,
    /// The body's size from this pass's measuring run; `None` inside the measuring run itself.
    measured_body: Option<Vec2>,
    /// The header's size from this pass's measuring run; `None` without a header or inside the measuring run.
    measured_header: Option<Vec2>,
    measured_footer: Vec2,
    /// The height of the band under the body that the container's own parts take this run
    /// (`Container::footer_parts`); zero without one.
    footer_band: f32,
    /// The end region's size from this pass's measuring run; `None` without one or inside the measuring run.
    measured_end: Option<Vec2>,
    /// The trailing controls box as the measuring run found it; `None` in the measuring run and without a record this pass.
    measured_controls: Option<Vec2>,
    /// A closed layer still uses its full body extent while the overlay fades out.
    shown_closed: bool,
    /// A record of this pass may serve instead of a measuring run: in a real pass's step 5 and in a sizing pass, not
    /// in `measure_in`, which measures the content it is given.
    reuse: bool,
    /// `open` and `presence` were read by the real pass's stage and stand for the measuring run: the run's own peek
    /// stage cannot see a slot the real stage holds.
    open_given: bool,
    /// The gap between an inline header and the body, and between a header and its trailing region.
    region_gap: f32,
    /// The gap between the body and the end region (`EndRegion::gap`).
    end_gap: f32,
    /// The space between a stacked header and the body (`HeaderRegion::gap`), zero without one.
    header_gap: f32,
    /// Where a ruled stacked header stands against the padding (`HeaderRoom`), nothing for any other.
    header_room: regions::HeaderPlace,
    /// The room a header that gave up part of its room (`HeaderPlace::short`) freed for a body that scrolls, beyond the
    /// view the body measured: zero for any other (`BodyHooks::fit_header_room`).
    header_freed: f32,
    /// The shortened header released more room than the body can use: cap its real scroll view at the body line.
    header_view_capped: bool,
    /// The bands the rules between the regions take.
    rules: regions::RuleBands,
    /// The scroll bars and edge marks, and the rules, bands and spacing of the regions, from step 2 (`ShapeHooks::shared_looks`).
    looks: Option<SharedLooks>,
    /// The least width of the content, from `ContainerProps::least_width`.
    least_width: f32,
    /// The most width of the content, from `ContainerProps::most_width`; unbounded without one.
    most_width: f32,
    /// How far the widest region wants to exceed the width the room allows, from this pass's measure.
    overflow: f32,
    /// `overflow`, with what the children that fill the body asked for past their own room (`note_asked`).
    asked_past: f32,
    /// The width this run's own measuring run recorded for `asked_past`, zero without one: a probe
    /// (`layout_memory::probing`) reads no record of it.
    asked_here: f32,
    /// The room the mount offers, in which a content-sized body runs.
    room: Vec2,
    /// A footer placed in the end region lays its buttons out in a row this pass: the end region's column with the
    /// footer in it is taller than the room, so its last buttons would lie outside it (`BodyHooks::decide_squeezed`).
    squeezed: bool,
    /// What the view of a scroll area around the container shows along x from the container's start
    /// (`layout::view_room`), where that view scrolls along x and leaves the container's width unbounded: the rows of
    /// its body shrink to it.
    view_room: Option<f32>,
    open: bool,
    open_at_read: bool,
    open_bound: bool,
    gate: Option<bool>,
    gate_at_read: Option<bool>,
    close: bool,
    /// Why the container closes this pass, the first reason given.
    reason: Option<CloseReason>,
    /// The close `overlay::end_popups` queued: nothing of the container shows in this run, which writes the close.
    ended: Option<CloseReason>,
    /// The container is closed and its layer is fading out: the body shows as it was and nothing is written.
    exiting: bool,
    offset: ScrollPos,
    offset_at_read: ScrollPos,
    /// The offset this pass shows, as step 4 left it: what decides which out-of-view children run, in a measuring
    /// run (which lays the content out from offset zero) as in the real run.
    view_offset: ScrollPos,
    /// The scroll position named by content, kept with an offset the framework holds (`ScrollState`).
    anchor: Option<crate::runtime::lazy::Anchor>,
    anchor_at_read: Option<crate::runtime::lazy::Anchor>,
    /// The glide to a revealed `Lazy` child, kept with the offset (`ScrollState`).
    glide: Option<scroll::Glide>,
    glide_at_read: Option<scroll::Glide>,
    scroll_bound: bool,
    moved: bool,
    last: BodyView,
    /// This pass's `BodyView::seen`.
    seen: Option<[f32; 4]>,
    /// The content's extent. Step 4 reads the last pass's, kept with the offset it bounds (`ScrollState`): the moves
    /// it applies act on the content that pass showed. A measuring run lays the content out for the extent it sets
    /// (`measure_run`); from step 5 the real run takes what this pass's measuring run found.
    last_extent: (f32, f32),
    /// The height of a scroll strip (`ScrollIndicator::Strips`).
    strip: f32,
    /// The thickness of a scroll bar and of the lane it takes.
    bar: f32,
    /// The height of a control: the row a strip scrolls by.
    row: f32,
    /// This pass's sizes, recorded at step 17.
    body_size: Option<Vec2>,
    header_size: Option<Vec2>,
    footer_size: Option<Vec2>,
    end_size: Option<Vec2>,
    controls_size: Option<Vec2>,
    /// How far below the container's top the centre of its first line lies, as its measuring run found it: the first
    /// line of its header, else of its body. `None` for a container whose first child has no line of its own.
    first_line: Option<f32>,
    /// How far the rows of a content-sized `Through` body reached past the group's columns in this measuring run, and
    /// whether the body is a row, for the container to hand on once its measure is known.
    reached: Option<(crate::layout::Reached, bool)>,
    /// The widths the body's own label group opens at in a repeated sweep of its measuring run
    /// (`layout::settle_columns`), and the widths a sweep found it has to run again at (`ColumnGroup::scope_measured`).
    settle: Option<crate::layout::Columns>,
    unsettled: Option<crate::layout::Columns>,
    /// How far the ranked units of an end region that joins the body's fit (`EndRegion::fit`) give way in the
    /// measuring run's second sweep, and the body's shortfall a first sweep found.
    end_fit: Option<f32>,
    end_unfit: Option<f32>,
    extent: Option<Vec2>,
    /// Where the keyed children started in this run, when it laid the scrolled content out; recorded with `extent`.
    child_starts: Option<scroll::ChildStarts>,
    /// The content extent a measuring run found that leaves another view than the one the run laid the content out
    /// for: the run lays it out again at that view.
    view_moves: Option<(f32, f32)>,
    /// The content extent a measuring run found when it laid the content out beside the vertical bar's lane and the
    /// content overflowed the view by less than the view's height: the run tries the content once more at the full
    /// width, where content whose height follows its width (wrapped text) may fit without the bar.
    lane_overflows: Option<(f32, f32)>,
    view: Option<Rect>,
    /// Where the body ends in the container's own height, unbounded before the parts step finds it. A container that
    /// hugs its height offers its body more room than that.
    body_end: f32,
    /// Whether a footer follows the body (`Regions::footed`), from the parts step.
    footed: bool,
    /// The scroll taker and reset room from the parts step, registered after sensing settles the clip.
    scroll_wheel: Option<(WheelTaker<Id>, WheelRoom)>,
    /// The viewport that read this body's scroll position in the real pass.
    scroll_reader: Option<egui::ViewportId>,
    save: Option<SaveKey>,
    layer: bool,
    /// How open the body is: 0 to 1, animating when the container's `Collapse` does.
    presence: Presence,
    /// The distance one arrow press moves or resizes a window in its keyboard mode.
    nudge: f32,
    /// The window mode the container is in, and what Escape restores.
    mode: WindowMode,
    /// The edge an edge pane's grip sits on this pass, with the least extent it gives; none for other mounts.
    pane_grip: Option<(ResizeEdge, f32)>,
    /// The placement changes of this pass, delivered to `Container::placement_changed` at the end of the update.
    reports: Vec<PlacementChange>,
    /// The host gives the container a rect of its own size: a full window, an OS viewport or a layer the user sized.
    fixed: bool,
    /// The container shows in an OS window of its own that takes its size from the container's content
    /// (`mount::window_sized_by_content`). In the window it fills the window (`fixed`); its measuring runs size it from
    /// its content in the room its fallback layer would have, so the size they find never follows the window's.
    window_from_content: bool,
    /// The axes (horizontal, vertical) the container is given: it fills them, and its own container was given them
    /// too or it is shown at a rect. Along the others it sizes from its content.
    given: (bool, bool),
    /// The container is given both axes in a finite room and is not a share of a scrolling view
    /// (`measure_open_room`): it takes its room whatever its content takes. A real pass takes it from its measuring run.
    takes_room: bool,
    /// What an adjustment of the container's padding changes for the body, as this run measures it.
    adjusted_pad: size::AdjustedPad,
    /// `pass_extent` took the `fixed_extent` shortcut without running `measured_extent` in this pass.
    fixed_shortcut: bool,
    /// The container is in a flow that leaves at least one axis unbounded, so its size there follows its content.
    flow_unbounded: bool,
    /// The height follows content up to a cap. A settled row line is a minimum, so it does not fix the height.
    content_capped: bool,
    /// The body's last measuring run counted a child that fills the axis the body shares: the real run gives that child
    /// the share the record holds.
    fills_share: bool,
    /// The height the container is given is a fixed extent (`fixed_height`): a rect it is shown at, a pane's, or the
    /// row line it fills.
    fixed_height: bool,
    /// The container's regions see their room height as a y-scrolling view's share (`passes_scroll_room`,
    /// `Scoped::room_from_scroll_y`).
    scroll_room: bool,
    /// A content-sized container that passes the width its column gives it on to its own body (`passes`): it is not
    /// given the width, but its body is laid out as if it were.
    passes: bool,
    /// A content-sized container shown inline at a rect its parent laid out (`framed`): its body spans that rect, as
    /// a frame over a split does, instead of its content's width.
    framed: bool,
    /// A fill-width container held in the content-sized column it sits in (`held`): it shows across the width the
    /// column settles on, so its body is offered the room.
    held: bool,
    /// A held fill-width container (`held`) whose content column measured its held children across its width
    /// (`ColumnSweep::Column`): in the column's second sweep and in the real run after one. Its body is laid out
    /// across that width as if it were given it. It is set with `held` for a container across a grid column (`cell`).
    across: bool,
    /// The width of the `Grid` column that the container lays its body out across (`BodyHooks::fills_cell`), in the
    /// grid's sweep at its settled widths and in the real run after one.
    cell: Option<f32>,
    /// The container is a row of a vertical flow, not a member of a row's line (`label::in_column`), as its parent
    /// flow showed it this run: its own measuring run shows its content in a flow of its own.
    in_column: bool,
    /// The container is shown in a cell of an `egui::Grid` (`LabelIn::egui_cell`), as its parent flow showed it this
    /// run: its label is decided at its own width.
    egui_cell: bool,
    /// The line just before the container in its flow is a rule (`layout::flow_start`), as its parent flow showed it
    /// this run: a rule above its header is not drawn, so two rules never follow each other.
    after_rule: bool,
    /// A bottom-anchored region is following the end of its content.
    follows_end: bool,
}

impl<'b> BodyHooks<'b> {
    /// The hooks of `comp`'s run, over its props as they are now. They live on the heap: the run holds them while its
    /// children run.
    pub(super) fn of<C: super::Container>(comp: &C, body: &'b mut dyn FnMut(&mut Ui, &mut BodyCx<'_>)) -> Box<Self> {
        let ltr_axis = comp.common(super::Internal::new()).ltr_axis;
        Box::new(Self::new(body, Arc::new(comp.props(super::Internal::new()).clone()), ltr_axis))
    }

    pub(super) fn new(body: &'b mut dyn FnMut(&mut Ui, &mut BodyCx<'_>), props: Arc<ContainerProps>, ltr_axis: bool) -> Self {
        BodyHooks {
            body,
            props,
            ltr_axis,
            frame_rtl: false,
            measured_body: None,
            measured_header: None,
            measured_footer: Vec2::ZERO,
            footer_band: 0.0,
            measured_end: None,
            measured_controls: None,
            shown_closed: false,
            reuse: false,
            open_given: false,
            region_gap: 0.0,
            end_gap: 0.0,
            header_gap: 0.0,
            header_room: regions::HeaderPlace::default(),
            header_freed: 0.0,
            header_view_capped: false,
            rules: regions::RuleBands::default(),
            looks: None,
            least_width: 0.0,
            most_width: f32::INFINITY,
            overflow: 0.0,
            asked_past: 0.0,
            asked_here: 0.0,
            room: Vec2::ZERO,
            squeezed: false,
            view_room: None,
            open: true,
            open_at_read: true,
            open_bound: false,
            gate: None,
            gate_at_read: None,
            close: false,
            reason: None,
            ended: None,
            exiting: false,
            offset: ScrollPos::default(),
            offset_at_read: ScrollPos::default(),
            view_offset: ScrollPos::default(),
            anchor: None,
            anchor_at_read: None,
            glide: None,
            glide_at_read: None,
            scroll_bound: false,
            moved: false,
            last: BodyView::default(),
            seen: None,
            last_extent: (0.0, 0.0),
            strip: 0.0,
            bar: 0.0,
            row: 0.0,
            body_size: None,
            header_size: None,
            footer_size: None,
            end_size: None,
            controls_size: None,
            first_line: None,
            reached: None,
            settle: None,
            unsettled: None,
            end_fit: None,
            end_unfit: None,
            extent: None,
            child_starts: None,
            view_moves: None,
            lane_overflows: None,
            view: None,
            body_end: f32::INFINITY,
            footed: false,
            scroll_wheel: None,
            scroll_reader: None,
            save: None,
            layer: false,
            presence: Presence { t: 1.0, visible: true, exiting: false },
            nudge: 0.0,
            mode: WindowMode::default(),
            pane_grip: None,
            reports: Vec::new(),
            fixed: false,
            window_from_content: false,
            given: (false, false),
            takes_room: false,
            adjusted_pad: size::AdjustedPad::default(),
            fixed_shortcut: false,
            flow_unbounded: false,
            content_capped: false,
            fills_share: false,
            fixed_height: false,
            scroll_room: false,
            passes: false,
            framed: false,
            held: false,
            across: false,
            cell: None,
            in_column: true,
            egui_cell: false,
            after_rule: false,
            follows_end: false,
        }
    }
}
