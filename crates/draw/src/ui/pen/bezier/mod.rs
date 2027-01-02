//! [`BezierOverlay`]: paths with their anchors and direction handles on a canvas, edited as PhotoCraft's Direct
//! Selection, Convert Point, Add and Delete Anchor Point and Curvature Pen tools edit them.

mod hit_test;
mod mark;
mod model;
mod ops;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod style;
mod tools;
mod words;

use std::sync::Arc;

use craft_behavior::geometry::{SelectionOperation, SnapKind, SnapKinds, axis_or_diagonal};
use craft_behavior::kurbo::{Affine, Point, Rect as DocRect, Vec2};
use craft_behavior::{
    Cursor, CursorPriority, EditCommand, GesturePhase, Granularity, HitLevel, HitPriority, HitShape, Intent, MoveMods, NavMove, NavShape, PartKey,
    PartRef, PointerButton, PressPhase, PressStart, Roving, Sense,
};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::Srgba;
use craft_ui::canvas::{CanvasSpace, GestureSnap, NUDGE, NUDGE_FAR, Snap, canvas_snap, canvas_space, context_click};
use craft_ui::canvas_controls::{Marquee, MarqueeLook, line_run};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _,
    Props as _, Remember as _, Role, Styled as _, WordSetCx as _,
};
use craft_ui::primitives::{DataWidth, FocusKind, FocusRing, PaintShape};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{EditSet, KeyUse};
use craft_ui::runtime::pointer;
use craft_ui::style::DataColor;
use craft_ui::style::{Flags, StyleCx};
use egui::{Pos2, Rect, Response};
use kurbo::ParamCurve as _;

use hit_test::{Shown, nearest_on_screen, other_handles, shown_handles};
pub use mark::{AnchorsShown, HitMark, SegmentMark};
use mark::{Fill, Halo, Mark, MarkLooks, segment_path};
pub(crate) use mark::{halo_side, paint_mark};
use model::SelectedAnchors;
#[cfg(all(test, feature = "screen-testing"))]
pub(crate) use model::reads;
pub use model::{AnchorDelete, EditPath, EditSubpath, HandleSide, Knot, KnotRef, PathEdit, PathSelection};
pub use style::BezierStyle;
pub use words::BezierWords;

use super::anchor_tool::cursor_of;
use super::{HandleStyle, PathOptionsSettings, PathTool};
use crate::ui::object_view::ObjectView;

/// Insert on a picked anchor adds one halfway along the segment leaving it.
const INSERT: Chord = Chord::plain(Key::Insert);

/// How far from a segment, in screen points, an Add Anchor press or hover still takes it: the reference application
/// adds an anchor 5 px from a segment at 100 % and none at 6 px. The other tools keep a line's reach
/// ([`LINE_REACH`](craft_behavior::hit::LINE_REACH)).
const ADD_ANCHOR_REACH: f32 = 5.0;

/// Above this many anchors in the paths shown, the overlay draws outlines only and declares no editable part (no anchor in
/// the AccessKit tree either) (VectorCraft's `OVERLAY_MAX_ANCHORS`).
pub const MAX_ANCHORS: usize = 100_000;

/// What a Direct Selection anchor drag and Convert Point's handle drags snap to: guides and the grid, not layers, the
/// document's bounds and centre or the selection.
fn guide_snap_kinds() -> SnapKinds {
    [SnapKind::Bounds, SnapKind::Center, SnapKind::LayerEdge, SnapKind::LayerCenter, SnapKind::Selection]
        .into_iter()
        .fold(SnapKinds::ALL, SnapKinds::without)
}

/// What the pointer does to the paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BezierTool {
    /// Direct Selection: select and move anchors, turn handles, bend segments, marquee. ⌥ on a segment selects its
    /// subpath, and a drag moves a copy of it ([`PathEdit::DuplicateSubpath`]; the subpath itself with ⌘, Ctrl or ⇧
    /// held too, or on a path that takes no copies, [`EditPath::copies`]). The ⌘⌥ of the path tools is
    /// [`BezierTool::DirectConvert`].
    #[default]
    Direct,
    /// Convert Point (also the Pen with ⌥): a click on an anchor makes a corner, a drag from it pulls out smooth
    /// handles; with ⌥ held at a press on a corner anchor a drag pulls out only the dragged handle and leaves the
    /// other where it is ([`PathEdit::Convert`] with `alone`, PhotoCraft #12740); a handle drag moves that handle
    /// alone; a drag on a straight segment bends it, or moves the whole path when every anchor is selected. With
    /// [`alt_takes_subpath`](BezierOverlay::alt_takes_subpath) on, ⌥ alone on any segment of a path that takes
    /// copies takes its subpath instead.
    Convert,
    /// Direct Selection whose anchors and handles are Convert Point's: what ⌘⌥ makes of the pen and anchor tools and of
    /// Direct Selection ([`PathMode::resolve`](super::PathMode::resolve)). A press on an anchor or a shown handle is
    /// [`BezierTool::Convert`]'s (a click on an anchor makes a corner, a drag from it pulls out smooth handles, a handle
    /// drag moves that handle alone), and the pointer over them shows Convert Point's cursor. Everywhere else it is
    /// [`BezierTool::Direct`] with ⌥ held: a click on a segment selects its subpath and a drag moves a copy of it
    /// ([`PathEdit::DuplicateSubpath`]; the subpath itself with Ctrl or ⇧ held too, or on a path that takes no copies,
    /// [`EditPath::copies`]), since the ⌘ held is the one that made the pointer Direct Selection; the marquee, the
    /// keys and the cursor off the parts are Direct's.
    DirectConvert,
    /// Anchors drawn, not edited (PhotoCraft's Path Selection and Pen tools). The overlay declares no part and no
    /// AccessKit object for its anchors and handles.
    Anchors,
    /// Add Anchor Point: a click on a segment, within 5 screen points of it, inserts an anchor at the hit's `t`
    /// ([`PathEdit::InsertAnchor`]); a drag inserts it and pulls out its handles as the Pen does
    /// ([`PathEdit::PullAnchor`]: ⇧ turns them to the nearest 45°, ⌥ during the drag breaks the pair); the new anchor is
    /// selected. Holding Space during that drag moves the anchor and both handles; releasing it resumes pulling. ⌥ held
    /// with Space breaks the pair once Space or the button is let go.
    /// A press on an anchor or a shown handle selects and drags it as [`BezierTool::Direct`] does (⇧ adds to
    /// the selection, ⌥ on a handle moves it alone), and a click on empty canvas deselects the anchors and keeps the
    /// path. With ⌥ held at the press a click on a segment selects its whole subpath and a drag moves a copy of it
    /// ([`PathEdit::DuplicateSubpath`]; the subpath itself on a path that takes no copies). With only ⌥ held a drag from
    /// an anchor moves a copy of its subpath too (nothing on a path that takes no copies, or when ⇧, Ctrl or ⌘ was held at the press, whatever is held later); a click on it
    /// does nothing.
    /// Hover: the segment mark with the anchor a click adds ([`HitMark`]) and the pen with "+"; over an anchor
    /// the arrow; with ⌥ no mark and the arrow with "+"; the crosshair under the canvas's precise cursor
    /// ([`CanvasSpace::precise`]).
    AddAnchor,
    /// Delete Anchor Point: a click on an anchor reports [`delete`](BezierOutput::delete) of that anchor; ⌥ makes it
    /// Add Anchor Point, except that a ⌥ click on an anchor selects its whole subpath, and with only ⌥ held a drag from
    /// it moves a copy of the subpath ([`PathEdit::DuplicateSubpath`]; nothing on a path that takes no copies, or when ⇧,
    /// Ctrl or ⌘ was held at the press). Hover: the anchor mark.
    DeleteAnchor,
    /// The Pen's Auto Add/Delete while no path is being drawn: Add on a segment, Delete on an anchor that is not an
    /// open subpath's end (the pen draft takes those), no ⌥ swap, no marquee. Presses on empty canvas are left to the
    /// pen draft.
    AutoAddDelete,
    /// The Curvature Pen on finished paths: an anchor drags with the curve reflowing ([`PathEdit::MoveCurvature`]);
    /// a segment gets a smooth anchor that drags the same way ([`PathEdit::InsertCurvature`]); a double-click on an
    /// anchor toggles smooth and corner ([`PathEdit::ToggleCurvature`]), and so does a click with ⌥ alone, whose drag
    /// moves the anchor as a corner. Empty canvas is left to the pen draft.
    /// Arrows move the selected anchors, Enter toggles the picked one.
    Curvature,
}

/// Whose direction handles the overlay shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HandlesShown {
    /// Both of each selected anchor, the facing handles of the segments next to it, and the two of a selected
    /// segment (Illustrator's Direct Selection).
    #[default]
    Selected,
    /// Every anchor's (DesignCraft).
    All,
    /// Handles only while one anchor is selected over all paths.
    OneAnchor,
}

/// A part of a path under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum BezierHit {
    /// A shown direction handle's end.
    #[non_exhaustive]
    Handle {
        /// The path's id.
        path: u64,
        /// The anchor the handle belongs to.
        knot: KnotRef,
        /// Which of the anchor's two handles.
        side: HandleSide,
    },
    /// An anchor.
    #[non_exhaustive]
    Anchor {
        /// The path's id.
        path: u64,
        /// The anchor.
        knot: KnotRef,
    },
    /// The segment leaving `segment`, at its parameter `t`.
    #[non_exhaustive]
    Segment {
        /// The path's id.
        path: u64,
        /// The anchor the segment leaves.
        segment: KnotRef,
        /// Position along the segment, 0..=1.
        t: f64,
    },
    /// The fill of a closed path, answered only on the Direct tool's marquee press while the overlay's body drag is on.
    #[non_exhaustive]
    Fill {
        /// The path's id.
        path: u64,
    },
}

impl BezierHit {
    /// The path the hit is on.
    pub fn path(&self) -> u64 {
        match *self {
            BezierHit::Handle { path, .. } | BezierHit::Anchor { path, .. } | BezierHit::Segment { path, .. } | BezierHit::Fill { path } => path,
        }
    }
}

/// The part of an anchor: `ANCHOR.at(index)` with `index` from [`index`].
const ANCHOR: PartKey = PartKey::new("anchor");
/// The part of a direction handle's end into an anchor.
const IN_HANDLE: PartKey = PartKey::new("in_handle");
/// The part of a direction handle's end out of an anchor.
const OUT_HANDLE: PartKey = PartKey::new("out_handle");
/// The part of a segment.
const SEGMENT: PartKey = PartKey::new("segment");
/// The part under the whole canvas that a Direct Selection marquee drags from.
const MARQUEE: PartKey = PartKey::new("marquee");
/// The part under the whole canvas that takes the presses off the paths under Add and Delete Anchor, whose canvas tool
/// takes no press: the overlay reports them ([`BezierOutput::pressed_empty`], and a secondary click
/// [`BezierOutput::context_empty`]).
const EMPTY: PartKey = PartKey::new("empty");

/// Bits of a part index that hold the knot, then the subpath; the path's index takes the rest.
const KNOT_BITS: u32 = 20;
const SUBPATH_BITS: u32 = 20;

/// The index of the part of knot `knot` of the path at `path`.
const fn index(path: usize, knot: KnotRef) -> u64 {
    ((path as u64) << (KNOT_BITS + SUBPATH_BITS)) | ((knot.subpath as u64) << KNOT_BITS) | knot.knot as u64
}

/// What a press can do on a part.
const PRESS: Sense = Sense::DRAG.union(Sense::CLICK).union(Sense::CONTEXT_CLICK).union(Sense::TAKE_FOCUS);

/// The sub-priority of an anchor and of a handle end: one for both, so the arena gives a press within reach of both to
/// the one whose centre is nearer (the anchor at equal distances, as `parts` declares the anchors last). Both win over
/// a segment. A handle end that won wherever it reached took every press on an anchor within the reach of a short
/// handle, its own or a neighbour's, which on a zoomed-out canvas is most of them.
const POINT_SUB: u8 = 1;

/// What a pass of the overlay reports besides the edit.
#[derive(Clone, Debug, Default)]
struct Report {
    change: Option<PathEdit>,
    select: Option<PathSelection>,
    insert: Option<(u64, KnotRef, f64)>,
    delete: Option<AnchorDelete>,
    pressed_empty: bool,
    clicked_empty: bool,
    context: Option<(BezierHit, Pos2)>,
    context_empty: Option<Pos2>,
    hover: Option<BezierHit>,
}

/// What a press drags, kept between passes.
#[derive(Clone, Debug, Default, PartialEq)]
enum Target {
    /// A press that moves nothing (⇧ on a selected anchor deselects it).
    #[default]
    Nothing,
    /// Anchors with their handles; `from` is the grabbed point.
    Anchors { path: u64, anchors: Vec<KnotRef>, from: Point },
    /// A command-only press moves exactly the subpath it began on.
    Subpath { path: u64, subpath: usize, from: Point },
    Handle {
        path: u64,
        knot: KnotRef,
        side: HandleSide,
        from: Point,
        /// The handle's anchor at the press: ⇧ turns the handle about it.
        anchor: Point,
    },
    /// A curved segment, grabbed at `t` where it passes `from`.
    Bend {
        path: u64,
        segment: KnotRef,
        t: f64,
        from: Point,
        /// The eligible mode at the press; later option changes cannot retarget this drag.
        constrain: bool,
    },
    Convert {
        path: u64,
        knot: KnotRef,
        /// ⌥ was held at a press on a corner anchor: the drag converts one handle and does not
        /// mirror the other (PhotoCraft #12740).
        alone: bool,
        /// Space moves the anchor with its handles, as in Add Anchor's drag.
        carried: Carried,
    },
    /// Convert Point's press on an anchor that is not drawn ([`BezierOverlay::hidden_anchor_move`]): a drag moves the
    /// anchor, grabbed at `from`, as Direct Selection does, and a click converts it.
    ConvertHidden { path: u64, knot: KnotRef, from: Point },
    /// The Curvature tool's drag of one anchor, grabbed at `from`.
    /// `corner`: ⌥ alone was held at the press, so a click toggles the anchor and a drag makes it a corner.
    CurvatureMove { path: u64, knot: KnotRef, from: Point, corner: bool },
    /// The Curvature tool's insert into `segment` at `t`, dragged from `from`, the point of the curve at `t`.
    CurvatureInsert { path: u64, segment: KnotRef, t: f64, from: Point },
    /// Add Anchor's insert (also Auto Add/Delete's) into `segment` at `t`, dragged from `from`, the point of the curve
    /// at `t`: the new anchor goes where the pointer takes it.
    Insert { path: u64, segment: KnotRef, t: f64, from: Point },
    /// Add Anchor's drag from a segment: `from` stays the original curve point, while Space moves the anchor with
    /// both handles (`carried`); `in_ctrl` is the in handle ⌥ left once it broke the pair.
    Pull { path: u64, segment: KnotRef, t: f64, from: Point, in_ctrl: Option<Point>, carried: Carried },
    /// An ⌥ drag on a segment, or on the anchor `grabbed` under Add Anchor and Delete Anchor: a copy of `subpath` dragged
    /// from `from`, the grabbed point. A click on `grabbed` under Delete Anchor is a [`Target::Pick`]'s.
    Duplicate { path: u64, subpath: usize, from: Point, grabbed: Option<KnotRef> },
    /// ⌥ with Delete Anchor on an anchor whose drag copies nothing (⇧, Ctrl or ⌘ held too, or a path that takes no
    /// copies): a click picks the anchor's whole subpath, a drag does nothing.
    /// Reported on the click's release, so a drag selects nothing.
    Pick { path: u64, knot: KnotRef },
    /// The second click of a double-click on an anchor, without ⌥ alone: a toggle on release, never a drag.
    Toggle { path: u64, knot: KnotRef },
    /// A press on the empty canvas under Direct Selection: a marquee.
    Marquee,
}

impl Target {
    /// ⌥ breaks the pair of handles that Add Anchor's drag pulls out: the in handle stays where it is, and the anchor is
    /// a corner. A pair already broken and every other target stay as they are.
    fn break_pair(&mut self) {
        if let Target::Pull { from, in_ctrl, carried, .. } = self
            && in_ctrl.is_none()
        {
            let anchor = *from + carried.by;
            *in_ctrl = Some(anchor - (carried.out - anchor));
        }
    }
}

/// The anchor of a drag that pulls its handles out, which Space moves together with them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Carried {
    /// How far Space moved the anchor.
    by: Vec2,
    /// The last out handle.
    out: Point,
    /// Where the pointer was in the last pass.
    last: Pos2,
    /// A translated handle stays put until the pointer or its constraints change.
    translated_mods: Option<Mods>,
}

impl Carried {
    /// A press at `origin`, before the handles are pulled out: the out handle is still at `out`.
    fn new(out: Point, origin: Pos2) -> Self {
        Self { by: Vec2::ZERO, out, last: origin, translated_mods: None }
    }

    /// Space held: the anchor and its out handle travel with the pointer. Returns the travel since the last pass.
    fn carry(&mut self, view: &ObjectView, pos: Pos2, mods: Mods) -> Vec2 {
        let delta = view.to_object(pos) - view.to_object(self.last);
        self.by += delta;
        self.out += delta;
        self.last = pos;
        self.translated_mods = Some(mods);
        delta
    }

    /// Whether Space's geometry still stands. Space moves by raw travel, including off the snap targets, and
    /// releasing it is not a pointer move: every stationary pass keeps it, until a modifier changes the constraints.
    fn rests(&mut self, pos: Pos2, mods: Mods) -> bool {
        if self.last == pos && self.translated_mods == Some(mods) {
            return true;
        }
        self.translated_mods = None;
        self.last = pos;
        false
    }
}

/// A press the overlay owns: where it began, what it drags and the paths it began on.
#[derive(Clone, Debug, Default)]
struct Held {
    origin: Pos2,
    target: Target,
    /// The paths the press began on: every pass of the press declares and handles its parts from them, whatever the
    /// host binds meanwhile, and its edits apply to them.
    start: Vec<EditPath>,
    /// Past the click slop: the gesture began.
    began: bool,
    /// The tool the press began under: the overlay's parts and handling stay that tool's until the press ends,
    /// whatever the host's tool becomes.
    tool: BezierTool,
}

/// The origin of an open press that took nothing at its `Down` (a click tool's press that acted at once, or Add Anchor's
/// on an anchor with keys that copy nothing): it stays so for the whole press, whatever keys are held when the drag starts.
#[derive(Clone, Debug, Default)]
struct Refused(Pos2);

/// The cursors of an open press on a part, chosen at the press: the keys pressed and released during the drag do not
/// change what it does, so they do not change its cursor either. `None` where the overlay shows none of its own.
#[derive(Clone, Debug, Default)]
struct PressCursor {
    usual: Option<Cursor>,
    /// With precise cursors on, which can change while the press runs.
    precise: Option<Cursor>,
}

/// Where a press is in a pass: the view and snap it maps through, the press, the pointer and the modifiers held.
#[derive(Clone, Copy)]
struct Pointing<'a> {
    view: &'a ObjectView,
    snap: Option<&'a Snap>,
    start: PressStart,
    pos: Pos2,
    mods: Mods,
    space: bool,
}

/// The kind of a part of the overlay.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Anchor,
    Handle(HandleSide),
    Segment,
}

/// A part the overlay declares in a pass.
#[derive(Clone, Debug)]
struct Item {
    kind: Kind,
    /// The index in the paths.
    path: usize,
    key: u64,
    /// The anchor, or the anchor a handle belongs to, or the knot a segment leaves.
    knot: KnotRef,
    /// An anchor's or handle end's screen position.
    at: Pos2,
    shape: HitShape,
    /// An anchor that is not the first or last of an open subpath.
    interior: bool,
    /// A segment with both handles retracted.
    straight: bool,
    /// A segment of a path that takes copies of its subpaths.
    copies: bool,
    /// An anchor or handle the selection shows ([`PathSelection::shows`]). A hidden anchor is not drawn and not in
    /// the keyboard order, and still takes a press (a Delete Anchor click on it shows its subpath).
    shown: bool,
    /// An anchor's place among the path's anchors, from 1, and their number.
    ordinal: (usize, usize),
    /// The anchor's, or the handle's anchor's, place among the anchors of every path shown, from 0: the index of its
    /// automation key.
    anchor: usize,
}

impl Item {
    fn part(&self) -> PartRef {
        let at = index(self.path, self.knot);
        match self.kind {
            Kind::Anchor => ANCHOR.at(at),
            Kind::Handle(HandleSide::In) => IN_HANDLE.at(at),
            Kind::Handle(HandleSide::Out) => OUT_HANDLE.at(at),
            Kind::Segment => SEGMENT.at(at),
        }
    }

    fn priority(&self) -> HitPriority {
        match self.kind {
            Kind::Anchor if !self.shown => HitPriority::new(HitLevel::Handle, POINT_SUB - 1),
            Kind::Handle(_) | Kind::Anchor => HitPriority::new(HitLevel::Handle, POINT_SUB),
            Kind::Segment => HitPriority::new(HitLevel::Edge, 0),
        }
    }

    /// The hit this part stands for with the segment parameter 0.
    fn proxy(&self) -> BezierHit {
        match self.kind {
            Kind::Anchor => BezierHit::Anchor { path: self.key, knot: self.knot },
            Kind::Handle(side) => BezierHit::Handle { path: self.key, knot: self.knot, side },
            Kind::Segment => BezierHit::Segment { path: self.key, segment: self.knot, t: 0.0 },
        }
    }

    /// The hit a press or the pointer at the screen point `at` makes on this part.
    fn hit(&self, paths: &[EditPath], view: &ObjectView, at: Pos2) -> BezierHit {
        match (self.kind, self.proxy()) {
            (Kind::Segment, BezierHit::Segment { path, segment, .. }) => {
                let curve = paths.get(self.path).and_then(|p| p.subpaths.get(segment.subpath)).and_then(|s| s.segment(segment.knot));
                let t = curve.map_or(0.0, |curve| nearest_on_screen(view, curve, at).0);
                BezierHit::Segment { path, segment, t }
            }
            (_, hit) => hit,
        }
    }
}

/// The parts a pass declares.
struct Scene {
    items: Vec<Item>,
    /// Over [`MAX_ANCHORS`] or hidden: outlines only.
    limited: bool,
    /// The anchors the selection selects (none when `limited`).
    selected: SelectedAnchors,
}

/// A scene and what it was laid out from, kept on the overlay so that the later steps of the same pass reuse it.
struct Laid {
    scene: Arc<Scene>,
    /// The paths it was laid out from; empty when `revision` names them.
    paths: Vec<EditPath>,
    /// The host's revision of the paths it was laid out from, when the step could rely on it.
    revision: Option<u64>,
    view: ObjectView,
    rect: Rect,
    reach: f32,
    tool: BezierTool,
}

impl Laid {
    /// Whether the scene is the one of `paths` (or of the paths of `revision`) with these view, rect, reach and tool: a
    /// step that sees other paths (an edit, a reset or the end of a press changed them) lays out its own.
    fn matches(&self, paths: &[EditPath], revision: Option<u64>, view: &ObjectView, rect: Rect, reach: f32, tool: BezierTool) -> bool {
        let same_paths = match (self.revision, revision) {
            (Some(laid), Some(asked)) => laid == asked,
            (None, None) => self.paths == paths,
            _ => false,
        };
        self.view == *view && self.rect == rect && self.reach.to_bits() == reach.to_bits() && self.tool == tool && same_paths
    }
}

/// What a kept scene and its outlines were made for besides the paths, which the revision stands for.
struct KeptKey {
    revision: u64,
    view: ObjectView,
    rect: Rect,
    reach: f32,
    /// The anchors' reach ([`BezierOverlay::anchor_reach`]), which the display scale changes under a Convert pixel reach.
    anchor_reach: f32,
    /// How far outside `rect` the kept handles of other paths were looked for.
    handle_reach: f32,
    tool: BezierTool,
    anchors: AnchorsShown,
    handles: HandlesShown,
    selection: PathSelection,
}

/// The scene, the outlines and the other paths' handles of one revision of the paths, kept in control memory from
/// pass to pass while the revision, the view, the rect, the reach, the tool, the look and the selection stay.
struct KeptShapes {
    key: KeptKey,
    scene: Arc<Scene>,
    /// Each path's outline on the screen, one shape per run of its subpaths.
    outlines: Vec<Vec<PaintShape>>,
    /// The handles of anchors selected in paths the overlay does not edit.
    others: Vec<Shown>,
}

/// The control memory of an overlay given a [`revision`](BezierOverlay::revision).
#[derive(Clone, Default)]
struct Kept(Option<Arc<KeptShapes>>);

/// Test-only observations of the overlay's layout, outlines, and handle marks on this thread.
#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod laid {
    use std::cell::Cell;

    thread_local! {
        static LAID: Cell<usize> = const { Cell::new(0) };
        static FLATTENED: Cell<usize> = const { Cell::new(0) };
        static OTHER_MARKS: Cell<Option<usize>> = const { Cell::new(None) };
    }

    /// Counts one scene laid out.
    pub(crate) fn add() {
        LAID.with(|laid| laid.set(laid.get() + 1));
    }

    /// The scenes laid out since the last call, and starts the count again.
    pub(crate) fn take() -> usize {
        LAID.with(|laid| laid.replace(0))
    }

    /// Counts one subpath flattened for its outline.
    pub(crate) fn add_flattened() {
        FLATTENED.with(|flattened| flattened.set(flattened.get() + 1));
    }

    /// The subpaths flattened since the last call, and starts the count again.
    pub(crate) fn take_flattened() -> usize {
        FLATTENED.with(|flattened| flattened.replace(0))
    }

    /// Records how many handles of other paths actually reached the mark painter.
    pub(super) fn record_other_marks(count: usize) {
        OTHER_MARKS.set(Some(count));
    }

    /// The last paint's other-path handle count, if the overlay painted at all.
    pub(crate) fn take_other_marks() -> Option<usize> {
        OTHER_MARKS.take()
    }
}

/// Where the overlay's paths come from.
enum Paths<'a> {
    /// The host's binding: the overlay edits it.
    Bound(Bind<'a, Vec<EditPath>>),
    /// Borrowed paths an overlay only displays ([`BezierOverlay::display`]).
    Shown(&'a [EditPath]),
}

/// Each path's outline on the screen under `view`: one shape per run of its subpaths.
fn outlines(paths: &[EditPath], view: &ObjectView) -> Vec<Vec<PaintShape>> {
    paths
        .iter()
        .map(|path| {
            let mut shapes = Vec::new();
            for sub in &path.subpaths {
                #[cfg(all(test, feature = "screen-testing"))]
                laid::add_flattened();
                shapes.extend(
                    view.runs(&sub.bez_path())
                        .into_iter()
                        .map(|(points, closed)| line_run(points, closed))
                        .map(|(points, closed)| if closed { PaintShape::Polygon(points) } else { PaintShape::Path(points) }),
                );
            }
            shapes
        })
        .collect()
}

/// Paths with anchors and direction handles over a canvas, edited by the pointer and the keyboard as PhotoCraft's
/// Direct Selection and Convert Point tools edit them. The value is the paths: a drag proposes them with the gesture's
/// edit applied and Escape restores the start; [`BezierOutput::change`] carries the gesture's [`PathEdit`] from its
/// start, for a host with a path type of its own. Selection is the host's: it passes it and applies
/// [`BezierOutput::select`].
///
/// - Look: outlines in the path's colour, flattened on the screen; a selected segment in the segment width; anchors
///   hollow squares, selected ones filled; direction handles a line and a dot, for the anchors
///   [`handles`](Self::handles) names, never retracted ones. Above [`MAX_ANCHORS`] anchors, outlines only.
/// - Pointer: the nearest of the shown handle ends and anchors, an anchor when it is no farther than the handle end,
///   then segments; of equal distances within a kind the path drawn last. A press on a part stays with the overlay;
///   one elsewhere reaches the host's tool, except under Direct Selection (and [`BezierTool::DirectConvert`]), which
///   takes it for a marquee. [`BezierTool`] says what a press does. Past the click slop a press drags; Escape cancels
///   the drag. A secondary click on a part reports [`context`](BezierOutput::context), and one on empty canvas under
///   Direct Selection, Add Anchor or Delete Anchor [`context_empty`](BezierOutput::context_empty).
/// - Keyboard: one Tab stop. Page Down and Page Up pick the next and previous part (anchors in path order, each
///   followed by its shown handles, in then out), Home and End the first and last; picking an anchor selects it alone.
///   ⇧ Page Down and ⇧ Page Up add the next and previous anchor; ⌘A selects every anchor of the path. The arrows move
///   the selected anchors or the picked handle (⌥ alone); Delete and Backspace report
///   [`delete`](BezierOutput::delete) under the tools that delete anchors (Direct, DirectConvert, Convert, Curvature,
///   Add Anchor, Delete Anchor), Insert [`insert`](BezierOutput::insert) halfway along the segment leaving the picked
///   anchor; Escape leaves the selection and goes to the window.
/// - The anchor tools ([`BezierTool::AddAnchor`], [`BezierTool::DeleteAnchor`], [`BezierTool::AutoAddDelete`]) and
///   [`BezierTool::Curvature`] take only a press that hits what they edit, and draw the [`HitMark`] of what a press
///   would take under the pointer. [`segment_mark`](Self::segment_mark), [`anchors`](Self::anchors) and
///   [`path_options`](Self::path_options) change the look; [`hit_test`](Self::hit_test) answers the press priority
///   without a pass.
/// - The units and the zero point of the AccessKit values come from the canvas, and snapping of a dragged point is
///   the canvas's [`Snap`]. Under [`BezierTool::Anchors`] the anchors and handles have no parts and no AccessKit
///   objects.
/// - A pass lays out its anchors, handles and segments once and its steps share them; a step that sees other paths
///   (after an edit or a reset) lays them out again. With a [`revision`](Self::revision) the layout, the flattened
///   outlines and the other paths' handles are kept from pass to pass while no press is held and the revision, the
///   view, the rect, the tool, the look and the selection stay the same.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct BezierOverlay<'a> {
    #[common]
    common: Common,
    paths: Paths<'a>,
    selection: &'a PathSelection,
    /// What the pointer does.
    #[prop]
    tool: BezierTool,
    /// The selected tool before modifier resolution, when it differs from `tool`. With Delete Anchor selected
    /// and command held, `PathMode::resolve` selects Direct for editing, or DirectConvert with ⌥ too; this retains
    /// Delete Anchor's black arrow (or the precise crosshair) over Direct's parts, and over those DirectConvert does not
    /// convert. With the Pen or the Curvature Pen selected and command held alone, off the paths it is Direct
    /// Selection's hollow arrow (or the crosshair) while no pen draft is open ([`drawing`](Self::drawing)).
    /// It changes no presses, selection or edits. Unset by default; all other source/effective-tool combinations keep
    /// their existing cursors.
    #[prop]
    cursor_tool: Option<PathTool>,
    /// Whether a pen draft is open: the `drawing` the host gives [`PathMode::resolve`](super::PathMode::resolve). Only
    /// the hollow arrow of [`cursor_tool`](Self::cursor_tool) reads it. Unset by default, when any path that takes no
    /// copies ([`EditPath::copies`] off) counts as an open draft; a host that shows other such paths (PhotoCraft's Type
    /// Paths) sets it to get the hollow arrow while they show.
    #[prop]
    drawing: Option<bool>,
    /// Whose direction handles show.
    #[prop]
    handles: HandlesShown,
    /// Whether anchors and handles show.
    #[prop]
    anchors: AnchorsShown,
    /// How a clicked segment shows.
    #[prop]
    segment_mark: SegmentMark,
    /// The user's Path Options: a colour replaces the overlay line colour for paths without a colour of their own, a
    /// thickness replaces the line width (and the selected segment grows by the same amount).
    #[prop]
    path_options: Option<&'a PathOptionsSettings>,
    /// Direct tool only: a press in a closed path's fill moves every anchor of it as one gesture; off, the press starts
    /// the marquee.
    #[prop]
    body_drag: bool,
    /// The tooltip an anchor shows under the pointer: the gestures it takes, in the host's words (a mask vertex's drag,
    /// Alt-click and Ctrl-click). None by default.
    #[prop]
    anchor_tip: Option<Label>,
    /// The paths are in an object's own coordinates (a clip's), which `transform` maps to the document: the overlay
    /// draws and hits them through it, and its edits, values and proposals come back in the object's coordinates.
    /// Snapping stays the canvas's, in the document; the AccessKit values are document positions.
    #[prop(name = "object_transform")]
    object: Affine,
    /// Direct Selection's unmodified segment drag keeps the two facing handles on their own lines and changes only their
    /// lengths. Off by default and latched at the press. Modifier presses and passes keep the ordinary bend; handles,
    /// other tools and straight segments are unchanged.
    #[prop]
    constrain_path_dragging: bool,
    /// Convert Point only: a press without modifiers on an anchor the selection does not
    /// [show](PathSelection::shows) drags that anchor instead of pulling its handles out, and draws the path's anchors
    /// (photocraft#12743). The press chooses, so a key pressed during the drag does not turn it into a conversion. A
    /// click still converts, and so does a drag from either end of an open subpath. A click on empty canvas hides the
    /// anchors of the selection's path; the host sees both in [`BezierOutput::select`]. Off by default.
    #[prop]
    hidden_anchor_move: bool,
    /// The host's revision of the paths: the host changes it whenever a path changes, the overlay's own edits included.
    /// While it and everything else the drawing depends on stay the same, the overlay keeps its layout and the paths'
    /// flattened outlines from pass to pass instead of building them again. Without it they are built every pass.
    #[prop]
    revision: Option<u64>,
    /// Under [`BezierTool::Convert`], how far from an anchor in device pixels a press still converts it, so the reach
    /// is the same on every display scale (PhotoCraft's Convert Point measures 5 px: storytold/photocraft#12748,
    /// #13174). A press on the anchor's part farther than that converts nothing and is taken all the same, so the
    /// segment or path behind does not get it. Shown handles and segments keep the theme's reach. `None` to start.
    #[prop(quantity = "device pixels")]
    anchor_reach_px: Option<f32>,
    /// Under [`BezierTool::Convert`], a click on a segment, straight or curved, with only ⌥ held selects its subpath and
    /// shows only that subpath's anchors, and a drag moves a copy of it ([`PathEdit::DuplicateSubpath`]), which is then
    /// the one selected and shown. A path that takes no copies ([`EditPath::copies`] off) keeps ⌥ on a segment doing
    /// nothing. Off by default; a host sets it for its Convert Point tool and not for the Pen, whose ⌥ gives the same
    /// overlay tool.
    #[prop]
    alt_takes_subpath: bool,
    /// Whether ⌥ on a segment takes its subpath in this pass ([`alt_takes_subpath`](Self::alt_takes_subpath)), set
    /// where a step begins.
    subpath_pass: bool,
    /// The display scale of this pass, set where a step begins.
    pixels_per_point: f32,
    report: Report,
    marquee: Option<DocRect>,
    hover_mark: Option<BezierHit>,
    /// The scene the latest step of this pass laid out.
    laid: Option<Laid>,
    /// The shapes kept for this pass's revision, when `update` could rely on it.
    kept: Option<Arc<KeptShapes>>,
}

/// The modifiers a press of this pass went down with, else the held ones: a key can change in the pass of the press.
fn press_mods(ctx: &egui::Context) -> Mods {
    let frame = pointer::frame(ctx);
    frame.press_mods.unwrap_or(frame.mods)
}

impl<'a> BezierOverlay<'a> {
    /// An overlay named `label` over the host's `paths` (drawn in order, the last on top) and `selection`.
    pub fn new(label: impl Into<Label>, paths: Bind<'a, Vec<EditPath>>, selection: &'a PathSelection) -> Self {
        Self::over(label, Paths::Bound(paths), selection, BezierTool::default())
    }

    /// An overlay named `label` that only displays `paths` (drawn in order, the last on top) and `selection`. It
    /// borrows the paths instead of binding a copy, has no value and edits nothing: its tool is always
    /// [`BezierTool::Anchors`].
    pub fn display(label: impl Into<Label>, paths: &'a [EditPath], selection: &'a PathSelection) -> Self {
        Self::over(label, Paths::Shown(paths), selection, BezierTool::Anchors)
    }

    fn over(label: impl Into<Label>, paths: Paths<'a>, selection: &'a PathSelection, tool: BezierTool) -> Self {
        BezierOverlay {
            common: Common::new(),
            paths,
            selection,
            tool,
            cursor_tool: None,
            drawing: None,
            handles: HandlesShown::default(),
            anchors: AnchorsShown::default(),
            segment_mark: SegmentMark::default(),
            path_options: None,
            body_drag: false,
            anchor_tip: None,
            object: Affine::IDENTITY,
            constrain_path_dragging: false,
            hidden_anchor_move: false,
            revision: None,
            anchor_reach_px: None,
            alt_takes_subpath: false,
            subpath_pass: false,
            pixels_per_point: 1.0,
            report: Report::default(),
            marquee: None,
            hover_mark: None,
            laid: None,
            kept: None,
        }
        .label(label)
    }

    /// The canvas view the paths are seen through.
    fn view_of(&self, space: &CanvasSpace) -> ObjectView {
        ObjectView::new(space.view, self.object)
    }

    /// The paths of an overlay that only displays them.
    fn shown(&self) -> Option<&'a [EditPath]> {
        match self.paths {
            Paths::Shown(paths) => Some(paths),
            Paths::Bound(_) => None,
        }
    }

    /// An open press keeps the tool it began under: the parts and the handling of every pass of the press follow it.
    /// An overlay that only displays its paths stays under [`BezierTool::Anchors`]. A Convert press that took a subpath
    /// keeps it when ⌥ is let go.
    fn press_tool(&mut self, held: Option<&Held>, mods: Mods) {
        if self.shown().is_some() {
            self.tool = BezierTool::Anchors;
        } else if let Some(held) = held {
            self.tool = held.tool;
        }
        self.subpath_pass =
            self.tool == BezierTool::Convert && held.map_or_else(|| self.alt_alone(mods), |held| matches!(held.target, Target::Duplicate { .. }));
    }

    /// Whether `mods` are the ⌥ alone that takes a segment's subpath under Convert.
    fn alt_alone(&self, mods: Mods) -> bool {
        self.alt_takes_subpath && mods.alt && !mods.shift && !mods.cmd && !mods.ctrl
    }

    /// Whether `kept` was made for this pass's paths of `revision` under `view`, `rect`, `reach` and `handle_reach`.
    fn kept_for(&self, kept: &KeptShapes, revision: u64, view: &ObjectView, rect: Rect, reach: f32, handle_reach: f32) -> bool {
        let key = &kept.key;
        key.revision == revision
            && key.view == *view
            && key.rect == rect
            && key.reach.to_bits() == reach.to_bits()
            && key.anchor_reach.to_bits() == self.anchor_reach(reach, self.pixels_per_point).to_bits()
            && key.handle_reach.to_bits() == handle_reach.to_bits()
            && key.tool == self.tool
            && key.anchors == self.anchors
            && key.handles == self.handles
            && key.selection == *self.selection
    }

    /// The revision the later steps of this pass may rely on: the one `update` kept shapes for, while no edit of this
    /// pass changed the paths.
    fn kept_revision(&self) -> Option<u64> {
        self.kept.as_ref().filter(|_| self.report.change.is_none()).map(|kept| kept.key.revision)
    }

    /// How far from an anchor a press takes it, in points: `reach`, or under [`BezierTool::Convert`] the
    /// [`anchor_reach_px`](Self::anchor_reach_px) at `pixels_per_point` where that is the wider.
    fn anchor_reach(&self, reach: f32, pixels_per_point: f32) -> f32 {
        match self.anchor_reach_px {
            Some(px) if self.tool == BezierTool::Convert => reach.max(px / pixels_per_point.max(0.01)),
            _ => reach,
        }
    }

    /// The parts a pass declares for `paths`: the anchors and shown handles inside `rect` grown by `reach` (the hit
    /// reach; handles outside it that still paint into `rect` are added by [`others`](Self::others)), and the segments
    /// that tool takes and that cross it. A Convert anchor's part covers [`anchor_reach`](Self::anchor_reach) at
    /// `pixels_per_point`.
    fn scene(&self, paths: &[EditPath], view: &ObjectView, rect: Rect, reach: f32, pixels_per_point: f32) -> Scene {
        let limited = self.anchors == AnchorsShown::Hidden || paths.iter().map(EditPath::anchor_count).sum::<usize>() > MAX_ANCHORS;
        let mut items = Vec::new();
        if limited {
            return Scene { items, limited, selected: SelectedAnchors::default() };
        }
        #[cfg(all(test, feature = "screen-testing"))]
        laid::add();
        let selected = SelectedAnchors::of(self.selection);
        let anchor_reach = self.anchor_reach(reach, pixels_per_point);
        let anchor_near = rect.expand(anchor_reach);
        let near = rect.expand(reach);
        let shown =
            if self.anchors == AnchorsShown::Curvature { Vec::new() } else { shown_handles(paths, self.selection, &selected, self.handles, view) };
        let mut handles = shown.iter().peekable();
        let mut before = 0;
        for (at, path) in paths.iter().enumerate() {
            let count = path.anchor_count();
            let first = before;
            before += count;
            for (n, knot_ref) in path.knot_refs().enumerate() {
                let Some(knot) = path.knot(knot_ref) else { continue };
                let anchor = view.to_screen(knot.anchor);
                let sub = &path.subpaths[knot_ref.subpath];
                let interior = Self::interior(sub, knot_ref);
                let anchor_shown = self.selection.shows(path.key, knot_ref.subpath);
                if anchor_near.contains(anchor) {
                    items.push(Item {
                        kind: Kind::Anchor,
                        path: at,
                        key: path.key,
                        knot: knot_ref,
                        at: anchor,
                        shape: HitShape::circle(anchor, anchor_reach),
                        interior,
                        straight: false,
                        copies: false,
                        shown: anchor_shown,
                        ordinal: (n + 1, count),
                        anchor: first + n,
                    });
                }
                while let Some(&Shown { side, at: end, .. }) = handles.next_if(|s| s.path == at && s.knot == knot_ref) {
                    if near.contains(end) {
                        items.push(Item {
                            kind: Kind::Handle(side),
                            path: at,
                            key: path.key,
                            knot: knot_ref,
                            at: end,
                            shape: HitShape::circle(end, reach),
                            interior,
                            straight: false,
                            copies: false,
                            shown: anchor_shown,
                            ordinal: (n + 1, count),
                            anchor: first + n,
                        });
                    }
                }
            }
        }
        if self.tool.takes(&BezierHit::Segment { path: 0, segment: KnotRef::new(0, 0), t: 0.0 }, true, true) {
            for (at, path) in paths.iter().enumerate() {
                for (s, sub) in path.subpaths.iter().enumerate() {
                    for i in 0..sub.segment_count() {
                        let Some(curve) = sub.segment(i) else { continue };
                        let corners = [curve.p0, curve.p1, curve.p2, curve.p3].map(|p| view.to_screen(p));
                        if !Rect::from_points(&corners).intersects(near) {
                            continue;
                        }
                        let Some((points, _)) = view.runs(&segment_path(curve)).into_iter().next() else { continue };
                        // The pen draft owns the ends of an open subpath: a press within reach of one is not a segment's.
                        let ends = self.tool == BezierTool::AutoAddDelete && !sub.closed;
                        let start = if ends && i == 0 { reach } else { 0.0 };
                        let end = if ends && i + 1 == sub.segment_count() { reach } else { 0.0 };
                        let Some(points) = trim_polyline(points, start, end) else { continue };
                        let shape = if self.tool == BezierTool::AddAnchor {
                            HitShape::polyline_within(points, false, ADD_ANCHOR_REACH)
                        } else {
                            HitShape::polyline(points, false)
                        };
                        items.push(Item {
                            kind: Kind::Segment,
                            path: at,
                            key: path.key,
                            knot: KnotRef::new(s, i),
                            at: corners[0],
                            shape,
                            interior: true,
                            straight: sub.is_straight(i),
                            copies: path.copies,
                            shown: true,
                            ordinal: (0, 0),
                            anchor: 0,
                        });
                    }
                }
            }
        }
        Scene { items, limited, selected }
    }

    /// The scene of `paths`, which are the host's paths of `revision` when it is given: the one an earlier step of this
    /// pass laid out from the same paths with the same view, rect, reach and tool, else a new one, kept for the later
    /// steps.
    fn scene_of(&mut self, paths: &[EditPath], revision: Option<u64>, view: &ObjectView, rect: Rect, reach: f32) -> Arc<Scene> {
        if let Some(laid) = self.laid.as_ref().filter(|laid| laid.matches(paths, revision, view, rect, reach, self.tool)) {
            return Arc::clone(&laid.scene);
        }
        let scene = Arc::new(self.scene(paths, view, rect, reach, self.pixels_per_point));
        let kept_paths = if revision.is_some() { Vec::new() } else { paths.to_vec() };
        self.laid = Some(Laid { scene: Arc::clone(&scene), paths: kept_paths, revision, view: *view, rect, reach, tool: self.tool });
        scene
    }

    /// Takes `kept` as the scene of this pass's paths of `revision`.
    fn reuse(&mut self, kept: &KeptShapes, view: &ObjectView, rect: Rect, reach: f32) {
        let revision = Some(kept.key.revision);
        self.laid = Some(Laid { scene: Arc::clone(&kept.scene), paths: Vec::new(), revision, view: *view, rect, reach, tool: self.tool });
    }

    /// The handles drawn without parts under `view`: [`shown_handles`] whose ends lie outside `hit_near` (so [`scene`](Self::scene)
    /// left them out) and the handles of anchors selected in paths the overlay does not edit, when their ends lie in
    /// `draw_near` or their lines from the anchor may cross it.
    fn others(&self, paths: &[EditPath], selected: &SelectedAnchors, view: &ObjectView, hit_near: Rect, draw_near: Rect) -> Vec<Shown> {
        if self.anchors == AnchorsShown::Curvature {
            return Vec::new();
        }
        let reaches = |shown: &Shown| {
            draw_near.contains(shown.at)
                || paths[shown.path]
                    .knot(shown.knot)
                    .is_some_and(|knot| Rect::from_two_pos(view.to_screen(knot.anchor), shown.at).intersects(draw_near))
        };
        let mut out: Vec<Shown> = shown_handles(paths, self.selection, selected, self.handles, view)
            .into_iter()
            .filter(|shown| !hit_near.contains(shown.at) && reaches(shown))
            .chain((0..paths.len()).flat_map(|at| other_handles(paths, at, self.selection, selected, self.handles, view)).filter(reaches))
            .collect();
        out.sort_by_key(|shown| shown.path);
        out
    }

    /// What a press on `item` that hit `hit` takes: [`press_target`](Self::press_target), or nothing for a press on an
    /// anchor past the Convert reach ([`anchor_reach_px`](Self::anchor_reach_px)).
    fn item_press_target(&mut self, item: &Item, hit: BezierHit, start: PressStart, mods: Mods, paths: &[EditPath]) -> Target {
        let beyond = match self.anchor_reach_px {
            Some(px) if self.tool == BezierTool::Convert && item.kind == Kind::Anchor => {
                item.at.distance(start.origin) > px / self.pixels_per_point.max(0.01)
            }
            _ => false,
        };
        if beyond { Target::Nothing } else { self.press_target(hit, start, mods, paths) }
    }

    /// Whether the press on `item` is the tool's.
    fn takes(&self, item: &Item) -> bool {
        let subpath = self.subpath_pass && item.kind == Kind::Segment && item.copies;
        subpath || self.tool.takes(&item.proxy(), item.interior, item.straight)
    }

    /// Whether `item` is a segment that Convert takes only with ⌥ alone held (a curved one).
    fn only_alt_takes(&self, item: &Item) -> bool {
        self.alt_takes_subpath
            && self.tool == BezierTool::Convert
            && item.kind == Kind::Segment
            && item.copies
            && !self.tool.takes(&item.proxy(), item.interior, item.straight)
    }

    fn path(paths: &[EditPath], key: u64) -> Option<&EditPath> {
        paths.iter().find(|p| p.key == key)
    }

    /// Whether `knot` is an interior anchor of `sub`, the `interior` of [`BezierTool::takes`]: in a closed subpath, or
    /// with an anchor on each side. Neither end of an open subpath is interior: those are the pen draft's.
    fn interior(sub: &EditSubpath, knot: KnotRef) -> bool {
        sub.closed || (knot.knot != 0 && knot.knot + 1 != sub.knots.len())
    }

    fn subpath_anchors(paths: &[EditPath], key: u64, subpath: usize) -> Vec<KnotRef> {
        Self::path(paths, key)
            .and_then(|p| p.subpaths.get(subpath))
            .map_or_else(Vec::new, |s| (0..s.knots.len()).map(|k| KnotRef::new(subpath, k)).collect())
    }

    /// The point of `path`'s segment leaving `segment` at `t`.
    fn segment_point(paths: &[EditPath], path: u64, segment: KnotRef, t: f64) -> Point {
        Self::path(paths, path).and_then(|p| p.subpaths.get(segment.subpath)).and_then(|s| s.segment(segment.knot)).map_or(Point::ZERO, |c| c.eval(t))
    }

    /// The selection that has only the anchor a segment insert adds.
    fn inserted(&self, path: u64, segment: KnotRef) -> PathSelection {
        self.selecting(path, vec![KnotRef::new(segment.subpath, segment.knot + 1)], None)
    }

    /// The selection of every anchor of the copy a [`PathEdit::DuplicateSubpath`] of `subpath` adds to `path` of
    /// `start`, the paths before the copy.
    fn copied(&self, start: &[EditPath], path: u64, subpath: usize) -> PathSelection {
        let copy = Self::path(start, path).map_or(0, |p| p.subpaths.len());
        let count = Self::path(start, path).and_then(|p| p.subpaths.get(subpath)).map_or(0, |s| s.knots.len());
        let copied = self.selecting(path, (0..count).map(|knot| KnotRef::new(copy, knot)).collect(), None);
        if self.tool == BezierTool::Convert { copied.shown(Some(vec![copy])) } else { copied }
    }

    /// The selection of `anchors` and `segment` of `path`. On the selection's path it keeps the subpaths shown and
    /// adds those of the selected anchors and segment, so a selected anchor always shows.
    fn selecting(&self, path: u64, anchors: Vec<KnotRef>, segment: Option<KnotRef>) -> PathSelection {
        Self::selecting_after(self.selection, path, anchors, segment)
    }

    /// [`selecting`](Self::selecting) with `before` as the selection it follows.
    fn selecting_after(before: &PathSelection, path: u64, anchors: Vec<KnotRef>, segment: Option<KnotRef>) -> PathSelection {
        let shown = before.shown.as_ref().filter(|_| before.path == Some(path)).map(|shown| {
            let mut shown = shown.clone();
            for subpath in anchors.iter().chain(&segment).map(|k| k.subpath) {
                if !shown.contains(&subpath) {
                    shown.push(subpath);
                }
            }
            shown
        });
        PathSelection::new(Some(path), anchors, segment).shown(shown)
    }

    /// The target a press drags: for the tools that act on the press ([`BezierTool::clicks`]) an insert into a
    /// segment they add to, a segment Delete Anchor drags, an anchor or handle Add Anchor edits, the ⌥ copy of an
    /// anchor's subpath or the ⌥ pick of it, else nothing; for the others [`target`](Self::target).
    fn press_target(&mut self, hit: BezierHit, start: PressStart, mods: Mods, paths: &[EditPath]) -> Target {
        if !self.tool.clicks() {
            return self.target(hit, start, mods, paths);
        }
        match hit {
            // Add Anchor with ⌥ takes the whole subpath as Direct's ⌥ does (PhotoCraft #12709).
            BezierHit::Segment { .. } if self.tool.takes_subpath(mods) => self.target(hit, start, mods, paths),
            // Add Anchor's drag pulls out the new anchor's handles (PhotoCraft #12707); Auto Add/Delete's, and Delete
            // Anchor's with ⌥, moves it.
            BezierHit::Segment { path, segment, t } if self.tool == BezierTool::AddAnchor && self.tool.adds(mods) => {
                let from = Self::segment_point(paths, path, segment, t);
                Target::Pull { path, segment, t, from, in_ctrl: None, carried: Carried::new(from, start.origin) }
            }
            BezierHit::Segment { path, segment, t } if self.tool.adds(mods) => {
                Target::Insert { path, segment, t, from: Self::segment_point(paths, path, segment, t) }
            }
            // Delete Anchor drags a segment as Direct does; only a press on an anchor is its click.
            BezierHit::Segment { .. } if self.tool == BezierTool::DeleteAnchor => self.target(hit, start, mods, paths),
            // Add Anchor selects and edits the anchors and handles a path has, as Direct does (PhotoCraft #12708).
            BezierHit::Handle { .. } if self.tool == BezierTool::AddAnchor => self.target(hit, start, mods, paths),
            BezierHit::Anchor { .. } if self.tool == BezierTool::AddAnchor && !mods.alt => self.target(hit, start, mods, paths),
            // With only ⌥ a drag from an anchor copies its subpath (PhotoCraft #33085, #33470). The press selects nothing. A
            // click on the anchor picks its subpath under Delete Anchor; under Add Anchor it was not measured and does
            // nothing (PhotoCraft #12709). A drag with ⌘, Ctrl or ⇧ held too was not measured and does nothing.
            BezierHit::Anchor { path, knot }
                if (self.tool.takes_subpath(mods) || self.tool.picks_subpath(mods))
                    && !mods.cmd
                    && !mods.ctrl
                    && !mods.shift
                    && Self::path(paths, path).is_some_and(|p| p.copies) =>
            {
                let from = Self::path(paths, path).and_then(|p| p.knot(knot)).map_or(Point::ZERO, |k| k.anchor);
                Target::Duplicate { path, subpath: knot.subpath, from, grabbed: Some(knot) }
            }
            BezierHit::Anchor { path, knot } if self.tool.picks_subpath(mods) => Target::Pick { path, knot },
            _ => Target::Nothing,
        }
    }

    /// The target a press `start` on `hit` with `mods` drags, and the selection it makes.
    fn target(&mut self, hit: BezierHit, start: PressStart, mods: Mods, paths: &[EditPath]) -> Target {
        let knot_at = |path: u64, knot: KnotRef| Self::path(paths, path).and_then(|p| p.knot(knot));
        if self.tool == BezierTool::Direct && mods.cmd && !mods.ctrl && !mods.alt && !mods.shift {
            let target = match hit {
                BezierHit::Anchor { path, knot } => Some((path, knot.subpath, knot_at(path, knot).map_or(Point::ZERO, |k| k.anchor))),
                BezierHit::Segment { path, segment, t } => Some((path, segment.subpath, Self::segment_point(paths, path, segment, t))),
                _ => None,
            };
            if let Some((path, subpath, from)) = target
                && Self::path(paths, path).is_some_and(|p| p.command_selects_subpath)
            {
                let anchors = Self::subpath_anchors(paths, path, subpath);
                self.report.select = Some(self.selecting(path, anchors, None));
                return Target::Subpath { path, subpath, from };
            }
        }
        match (self.tool, hit) {
            (_, BezierHit::Handle { path, knot, side }) if self.tool != BezierTool::Curvature => {
                let at = knot_at(path, knot);
                Target::Handle { path, knot, side, from: at.map_or(Point::ZERO, |k| k.handle(side)), anchor: at.map_or(Point::ZERO, |k| k.anchor) }
            }
            (BezierTool::Curvature, BezierHit::Anchor { path, knot }) => {
                self.report.select = Some(self.selecting(path, vec![knot], None));
                let corner = mods == Mods::ALT;
                if start.clicks == 2 && !corner {
                    Target::Toggle { path, knot }
                } else {
                    Target::CurvatureMove { path, knot, from: knot_at(path, knot).map_or(Point::ZERO, |k| k.anchor), corner }
                }
            }
            (BezierTool::Curvature, BezierHit::Segment { path, segment, t }) => {
                let t = tools::curvature_t(t);
                Target::CurvatureInsert { path, segment, t, from: Self::segment_point(paths, path, segment, t) }
            }
            // A straight segment: with nothing of the path selected a drag bends it, with every anchor selected it
            // moves the path; ⇧, ⌥ or a partial selection do nothing. ⌥ alone may take the subpath instead, below.
            (BezierTool::Convert, BezierHit::Segment { path, segment, t })
                if !(self.alt_alone(mods) && Self::path(paths, path).is_some_and(|p| p.copies)) =>
            {
                let Some(shown) = Self::path(paths, path) else { return Target::Nothing };
                if mods.alt || mods.shift {
                    return Target::Nothing;
                }
                let from = Self::segment_point(paths, path, segment, t);
                let chosen: &[KnotRef] = if self.selection.path == Some(path) { &self.selection.anchors } else { &[] };
                let all: Vec<KnotRef> = shown.knot_refs().collect();
                if chosen.is_empty() {
                    self.report.select = Some(self.selecting(path, Vec::new(), Some(segment)));
                    Target::Bend { path, segment, t, from, constrain: false }
                } else if all.iter().all(|k| chosen.contains(k)) {
                    Target::Anchors { path, anchors: all, from }
                } else {
                    Target::Nothing
                }
            }
            (BezierTool::Convert | BezierTool::DirectConvert, BezierHit::Anchor { path, knot }) => {
                let interior = Self::path(paths, path).and_then(|p| p.subpaths.get(knot.subpath)).is_some_and(|s| Self::interior(s, knot));
                let selection = self.selecting(path, vec![knot], None);
                if self.moves_hidden_anchors() && mods == Mods::default() && interior && !self.selection.shows(path, knot.subpath) {
                    self.report.select = Some(selection.shown(None));
                    return Target::ConvertHidden { path, knot, from: knot_at(path, knot).map_or(Point::ZERO, |k| k.anchor) };
                }
                self.report.select = Some(selection);
                // ⌥ held at a press on a corner anchor: the drag pulls out one handle and the other
                // stays where it is (PhotoCraft #12740, measured on a closed corner square). The
                // presses the issue lists as not measured keep today's mirrored pair: a smooth
                // anchor, ⇧ held with ⌥, and either end anchor of an open subpath. Under DirectConvert
                // the ⌥ is the one of ⌘⌥ that made the tool Convert Point, so its drag pulls the pair.
                let pressed = knot_at(path, knot);
                let corner = pressed.is_some_and(|k| !k.smooth);
                let alt_is_convert_own = self.tool == BezierTool::Convert && mods.alt;
                let carried = Carried::new(pressed.map_or(Point::ZERO, |k| k.out_ctrl), start.origin);
                Target::Convert { path, knot, alone: alt_is_convert_own && !mods.shift && corner && interior, carried }
            }
            (_, BezierHit::Anchor { path, knot }) => {
                let from = knot_at(path, knot).map_or(Point::ZERO, |k| k.anchor);
                let selected = self.selection.has_anchor(path, knot);
                let anchors = if mods.alt {
                    Self::subpath_anchors(paths, path, knot.subpath)
                } else if mods.shift && selected {
                    let rest: Vec<KnotRef> = self.selection.anchors.iter().copied().filter(|&k| k != knot).collect();
                    self.report.select = Some(self.selecting(path, rest, None));
                    return Target::Nothing;
                } else if mods.shift && self.selection.path == Some(path) {
                    self.selection.anchors.iter().copied().chain([knot]).collect()
                } else if selected {
                    self.selection.anchors.clone()
                } else {
                    vec![knot]
                };
                if !selected || mods.alt || mods.shift {
                    self.report.select = Some(self.selecting(path, anchors.clone(), None));
                }
                Target::Anchors { path, anchors, from }
            }
            (_, BezierHit::Segment { path, segment, t }) => {
                let from = Self::segment_point(paths, path, segment, t);
                if mods.alt || self.tool == BezierTool::DirectConvert {
                    let anchors = Self::subpath_anchors(paths, path, segment.subpath);
                    let picked = self.selecting(path, anchors.clone(), None);
                    // Convert Point then shows the anchors of that subpath only (PhotoCraft #12742).
                    let picked = if self.tool == BezierTool::Convert { picked.shown(Some(vec![segment.subpath])) } else { picked };
                    self.report.select = Some(picked);
                    // pc: crates/ui-egui/src/tools/direct_select.rs `alt_duplicates` (#13211): Photoshop was not
                    // measured with ⌘, Ctrl or ⇧ held too; those move the subpath. Under DirectConvert the ⌘ is the
                    // one that made the pointer Direct Selection, and Photoshop's shortcut tables have ⌘⌥ drags of the
                    // Pen, Path Selection and Direct Selection on a path copy it.
                    let copies = matches!(self.tool, BezierTool::Direct | BezierTool::AddAnchor | BezierTool::DirectConvert | BezierTool::Convert)
                        && (!mods.cmd || self.tool == BezierTool::DirectConvert)
                        && !mods.ctrl
                        && !mods.shift
                        && Self::path(paths, path).is_some_and(|p| p.copies);
                    if copies {
                        Target::Duplicate { path, subpath: segment.subpath, from, grabbed: None }
                    } else {
                        Target::Anchors { path, anchors, from }
                    }
                } else {
                    self.report.select = Some(self.selecting(path, Vec::new(), Some(segment)));
                    Target::Bend {
                        path,
                        segment,
                        t,
                        from,
                        constrain: self.constrain_path_dragging
                            && self.tool == BezierTool::Direct
                            && !mods.cmd
                            && !mods.ctrl
                            && !mods.alt
                            && !mods.shift,
                    }
                }
            }
            (_, BezierHit::Handle { .. }) => Target::Nothing,
            (_, BezierHit::Fill { .. }) => Target::Nothing,
        }
    }

    fn marquee_target(&self, paths: &[EditPath], view: &ObjectView, origin: Pos2, reach: f32) -> Target {
        let shown = shown_handles(paths, self.selection, &SelectedAnchors::of(self.selection), self.handles, view);
        let anchors = paths.iter().map(EditPath::anchor_count).sum::<usize>() <= MAX_ANCHORS;
        if let Some(BezierHit::Fill { path }) =
            hit_test::hit_in(paths, &shown, anchors.then_some(self.selection), self.body_drag, view, origin, reach)
            && let Some(entry) = Self::path(paths, path)
        {
            return Target::Anchors { path, anchors: entry.knot_refs().collect(), from: view.to_object(origin) };
        }
        Target::Marquee
    }

    /// The edit of a press at `origin` dragged to `pointer`: the whole move from the press.
    fn edit(view: &ObjectView, snap: Option<&Snap>, tool: BezierTool, target: &Target, origin: Pos2, pointer: Pos2, mods: Mods) -> Option<PathEdit> {
        let delta = view.to_object(pointer) - view.to_object(origin);
        // ⇧ keeps an anchor or segment move on the axis within the axis band and on the diagonal past it, as the Line tool does.
        let locked = |delta: Vec2| if mods.shift { axis_or_diagonal(Point::ZERO, Point::ZERO + delta).to_vec2() } else { delta };
        // The handles Convert Point pulls out or drags snap to guides only (photocraft#33382), as Direct Selection's anchor
        // drag does; Direct Selection's handles and the other tools snap to every kind.
        let kinds = match target {
            Target::Convert { .. } => guide_snap_kinds(),
            Target::Handle { .. } if tool.converts_handles() => guide_snap_kinds(),
            _ => SnapKinds::ALL,
        };
        let snapped = |p: Point| view.snapped(snap, p, mods, kinds);
        // Direct Selection's anchor drag snaps to guides only (photocraft#19821), not to layers, the document's bounds or
        // the selection; the grid was not measured and stays. The point snaps in the document and comes back in the
        // object's coordinates, as `snapped` does.
        let anchor_snapped = |p: Point| match snap {
            Some(snap) if tool.direct() => {
                view.document_to_object(snap.point(view.to_document(p), mods, GestureSnap::default().kinds(guide_snap_kinds())).0)
            }
            _ => snapped(p),
        };
        Some(match target {
            Target::Anchors { path, anchors, from } => {
                PathEdit::MoveAnchors { path: *path, anchors: anchors.clone(), by: anchor_snapped(*from + locked(delta)) - *from }
            }
            &Target::ConvertHidden { path, knot, from } => {
                PathEdit::MoveAnchors { path, anchors: vec![knot], by: anchor_snapped(from + locked(delta)) - from }
            }
            &Target::Subpath { path, subpath, from } => PathEdit::MoveSubpath { path, subpath, by: snapped(from + locked(delta)) - from },
            &Target::Handle { path, knot, side, from, anchor } => {
                // ⇧ turns the handle to the nearest 45° about its anchor, as the Pen's pull does.
                let to = if mods.shift { handle_45(anchor, from + delta) } else { snapped(from + delta) };
                PathEdit::MoveHandle { path, knot, side, to, alone: tool.converts_handles() || mods.alt }
            }
            &Target::Bend { path, segment, t, from, constrain } => PathEdit::BendSegment {
                path,
                segment,
                t,
                by: snapped(from + locked(delta)) - from,
                constrain: constrain && !mods.cmd && !mods.ctrl && !mods.alt && !mods.shift,
            },
            &Target::Convert { path, knot, alone, carried } => {
                PathEdit::Convert { path, knot, by: carried.by, out: Some(snapped(view.to_object(pointer))), alone }
            }
            &Target::CurvatureMove { path, knot, from, corner } => {
                PathEdit::MoveCurvature { path, anchors: vec![knot], by: snapped(from + locked(delta)) - from, corner }
            }
            &Target::CurvatureInsert { path, segment, t, from } => {
                PathEdit::InsertCurvature { path, segment, t, by: snapped(from + locked(delta)) - from }
            }
            &Target::Insert { path, segment, t, from } => PathEdit::InsertAnchor { path, segment, t, by: snapped(from + locked(delta)) - from },
            &Target::Pull { path, segment, t, from, in_ctrl, carried: Carried { by, .. } } => {
                let to = from + delta;
                let out = if mods.shift { handle_45(from + by, to) } else { snapped(to) };
                PathEdit::PullAnchor { path, segment, t, by, out, in_ctrl }
            }
            &Target::Duplicate { path, subpath, from, grabbed } => {
                PathEdit::DuplicateSubpath { path, subpath, by: snapped(from + locked(delta)) - from, grabbed }
            }
            Target::Nothing | Target::Toggle { .. } | Target::Pick { .. } | Target::Marquee => return None,
        })
    }

    /// Keeps the anchor and handles of Add Anchor's and Convert Point's drags together while Space is held; otherwise
    /// pulls the handles. Under Add Anchor ⌥ leaves the previous in handle in place until Space moves the whole knot
    /// again.
    fn edit_pulled(tool: BezierTool, target: &mut Target, at: Pointing<'_>) -> Option<PathEdit> {
        let Pointing { view, snap, start, pos, mods, space } = at;
        // Space keeps translation priority; on release, Alt can break the pair without moving its geometry.
        if mods.alt && !space {
            target.break_pair();
        }
        let stands = match target {
            Target::Pull { in_ctrl, carried, .. } => {
                if space {
                    let delta = carried.carry(view, pos, mods);
                    if let Some(incoming) = in_ctrl {
                        *incoming += delta;
                    }
                    true
                } else {
                    carried.rests(pos, mods)
                }
            }
            Target::Convert { carried, .. } => {
                if space {
                    carried.carry(view, pos, mods);
                    true
                } else {
                    // No modifier constrains this drag (⌥ latched at the press), so only the pointer ends the rest.
                    carried.rests(pos, carried.translated_mods.unwrap_or(mods))
                }
            }
            _ => false,
        };
        if stands {
            return match *target {
                Target::Pull { path, segment, t, in_ctrl, carried: Carried { by, out, .. }, .. } => {
                    Some(PathEdit::PullAnchor { path, segment, t, by, out, in_ctrl })
                }
                Target::Convert { path, knot, alone, carried: Carried { by, out, .. } } => {
                    Some(PathEdit::Convert { path, knot, by, out: Some(out), alone })
                }
                _ => None,
            };
        }
        let edit = Self::edit(view, snap, tool, target, start.origin, pos, mods);
        if let (
            Target::Pull { carried, .. } | Target::Convert { carried, .. },
            Some(PathEdit::PullAnchor { out, .. } | PathEdit::Convert { out: Some(out), .. }),
        ) = (target, &edit)
        {
            carried.out = *out;
        }
        edit
    }

    /// Proposes `paths` with `edit` applied to the paths the press began on.
    fn propose(&mut self, cx: &mut Cx<'_, Self>, start: &[EditPath], edit: PathEdit) {
        let mut next = start.to_vec();
        edit.apply_all(&mut next);
        cx.propose(next);
        self.report.change = Some(edit);
    }

    /// A one-shot `edit` of `paths`, when it changes them.
    fn set(&mut self, cx: &mut Cx<'_, Self>, paths: &[EditPath], edit: PathEdit) {
        let mut next = paths.to_vec();
        if edit.apply_all(&mut next) {
            cx.set(next);
            self.report.change = Some(edit);
        }
    }

    /// Whether the tool is a Convert Point whose host opted into [`hidden_anchor_move`](Self::hidden_anchor_move).
    fn moves_hidden_anchors(&self) -> bool {
        self.tool == BezierTool::Convert && self.hidden_anchor_move
    }

    /// The selection with no anchor or segment selected: the path stays the one being edited.
    fn deselected(&self) -> PathSelection {
        match self.selection.path {
            Some(path) => self.selecting(path, Vec::new(), None),
            None => PathSelection::default(),
        }
    }

    /// A one-shot `edit` of `paths` that is reported even when it changes nothing: a Convert Point click on an anchor
    /// that already is a corner is still the click's edit, and the host decides what it makes of it (a live shape
    /// becomes a path, the click is a History step).
    fn set_always(&mut self, cx: &mut Cx<'_, Self>, paths: &[EditPath], edit: PathEdit) {
        let mut next = paths.to_vec();
        edit.apply_all(&mut next);
        cx.set(next);
        self.report.change = Some(edit);
    }

    /// The selection a marquee over `rect` makes with `mods`: the anchors inside it on the frontmost path that has
    /// any, combined with the selection as ⇧, ⌥ and ⇧⌥ say (Photoshop's add, subtract and intersect).
    fn marquee_selection(&self, paths: &[EditPath], rect: DocRect, mods: Mods) -> Option<PathSelection> {
        let inside = paths.iter().rev().find_map(|path| {
            let knots: Vec<KnotRef> = path.knot_refs().filter(|&k| path.knot(k).is_some_and(|k| contains(rect, k.anchor))).collect();
            (!knots.is_empty()).then_some((path.key, knots))
        });
        let operation = SelectionOperation::from_mods(mods);
        let Some((path, knots)) = inside else {
            return (operation == SelectionOperation::New).then(|| self.deselected());
        };
        let current: Vec<KnotRef> = if self.selection.path == Some(path) { self.selection.anchors.clone() } else { Vec::new() };
        let anchors = match operation {
            SelectionOperation::Add => current.iter().copied().chain(knots.iter().copied().filter(|k| !current.contains(k))).collect(),
            SelectionOperation::Subtract => current.into_iter().filter(|k| !knots.contains(k)).collect(),
            SelectionOperation::Intersect => current.into_iter().filter(|k| knots.contains(k)).collect(),
            _ => knots,
        };
        Some(self.selecting(path, anchors, None))
    }

    /// The pointer on the canvas background under Add Anchor, Delete Anchor and a Convert Point that moves hidden
    /// anchors: their cursor, and a press or click off the paths, and a secondary click there.
    fn run_empty(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, has_paths: bool) {
        let tool = match self.tool {
            BezierTool::AddAnchor => PathTool::AddAnchor,
            BezierTool::DeleteAnchor => PathTool::DeleteAnchor,
            BezierTool::Convert if self.hidden_anchor_move => PathTool::ConvertPoint,
            _ => return,
        };
        let Some(result) = cx.part_if_declared(EMPTY) else { return };
        let (press, hover) = (result.press, cx.hover_pos(EMPTY));
        // The part covers the canvas background, so it owns the cursor the host tool shows off the paths too.
        if hover.is_some() {
            cx.cursor(Cursor::Painted(cursor_of(tool, press.mods, space.precise(), has_paths)), CursorPriority::Part);
        }
        if let Some(at) = context_click(&press) {
            self.report.context_empty = Some(at);
        }
        if matches!(press.phase, PressPhase::Down { start, .. } if start.button == PointerButton::Primary) {
            self.report.pressed_empty = true;
            // Add Anchor's click off the paths deselects the anchors; the path stays the one being edited.
            if self.tool == BezierTool::AddAnchor && (!self.selection.anchors.is_empty() || self.selection.segment.is_some()) {
                self.report.select = Some(self.deselected());
            }
        }
        if matches!(press.phase, PressPhase::Release { start, click: true, .. } if start.button == PointerButton::Primary) {
            self.report.clicked_empty = true;
            if self.moves_hidden_anchors() && press.mods == Mods::default() {
                self.report.select = Some(self.deselected().shown(Some(Vec::new())));
            }
        }
    }

    /// The pointer on the parts: selection, drags, clicks, the hover mark and the context request.
    fn run_pointer(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, scene: &Scene, paths: &[EditPath]) {
        let snap = canvas_snap(&cx.env);
        let view = &self.view_of(space);
        let space_held = space.space_held();
        let mut hovered: Option<(u8, BezierHit, Mods)> = None;
        let mut pressed = false;
        let mut open = false;
        for item in &scene.items {
            if !self.takes(item) {
                continue;
            }
            let Some(result) = cx.part_if_declared(item.part()) else { continue };
            let (press, hover) = (result.press, cx.hover_pos(item.part()));
            pressed |= press.phase.is_press();
            if let Some(at) = hover {
                let rank = match item.kind {
                    Kind::Handle(_) => 2,
                    Kind::Anchor => 1,
                    Kind::Segment => 0,
                };
                if hovered.is_none_or(|(best, ..)| rank > best) {
                    hovered = Some((rank, item.hit(paths, view, at), press.mods));
                }
            }
            if let Some(at) = context_click(&press) {
                self.report.context = Some((item.hit(paths, view, at), at));
            }
            if let Some(start) = tools::open_press(&press.phase) {
                open = true;
                // The press's own `Down` writes the slot afresh, so a cursor left by an earlier press (one that ended on
                // passes that returned before this ran) is never reused; later phases only fill an empty slot.
                if matches!(press.phase, PressPhase::Down { .. }) || cx.press_slot::<PressCursor>().is_none() {
                    let hit = item.hit(paths, view, start.origin);
                    let tool = tools::cursor_tool(self.tool, self.cursor_tool, Some(&hit), press.mods);
                    let cursor = |precise| tools::hover_cursor(tool, hit, press.mods, precise, self.selection);
                    *cx.press_slot::<PressCursor>() = Some(PressCursor { usual: cursor(false), precise: cursor(true) });
                }
            }
            match press.phase {
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                    let hit = item.hit(paths, view, start.origin);
                    let target = self.item_press_target(item, hit, start, press.mods, paths);
                    if target == Target::Nothing && self.tool.clicks() {
                        // Delete Anchor and Auto Add/Delete act on an anchor at the press.
                        tools::anchor_click(self.tool, hit, press.mods, self.selection, &mut self.report);
                        *cx.press_slot::<Held>() = None;
                        *cx.press_slot::<Refused>() = Some(Refused(start.origin));
                    } else {
                        *cx.press_slot::<Refused>() = None;
                        *cx.press_slot::<Held>() = Some(Held { origin: start.origin, target, start: paths.to_vec(), began: false, tool: self.tool });
                    }
                }
                PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } if start.button == PointerButton::Primary => {
                    let first = matches!(press.phase, PressPhase::DragStart { .. });
                    self.drag(cx, Pointing { view, snap: snap.as_ref(), start, pos, mods: press.mods, space: space_held }, Some(item), paths, first);
                }
                PressPhase::Release { start, pos, click, .. } if start.button == PointerButton::Primary => {
                    self.release(cx, Pointing { view, snap: snap.as_ref(), start, pos, mods: press.mods, space: space_held }, click, paths);
                }
                PressPhase::Cancel { .. } => *cx.press_slot::<Held>() = None,
                _ => {}
            }
        }
        if self.tool.direct()
            && let Some(result) = cx.part_if_declared(MARQUEE)
        {
            let press = result.press;
            if cx.hover_pos(MARQUEE).is_some()
                && let Some(cursor) = tools::marquee_cursor(self.tool, self.cursor_tool, self.drawing, press.mods, space.precise(), paths)
            {
                cx.cursor(Cursor::Painted(cursor), CursorPriority::Part);
            }
            pressed |= press.phase.is_press();
            // The marquee part senses a drag, so it captures a secondary press too: its release is the host's menu.
            if let Some(at) = context_click(&press) {
                self.report.context_empty = Some(at);
            }
            match press.phase {
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                    let target = self.marquee_target(paths, view, start.origin, cx.style.reach);
                    self.report.pressed_empty = target == Target::Marquee;
                    *cx.press_slot::<Held>() = Some(Held { origin: start.origin, target, start: paths.to_vec(), began: false, tool: self.tool });
                }
                PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } if start.button == PointerButton::Primary => {
                    let first = matches!(press.phase, PressPhase::DragStart { .. });
                    self.drag(cx, Pointing { view, snap: snap.as_ref(), start, pos, mods: press.mods, space: space_held }, None, paths, first);
                }
                PressPhase::Release { start, pos, click, .. } if start.button == PointerButton::Primary => {
                    self.release(cx, Pointing { view, snap: snap.as_ref(), start, pos, mods: press.mods, space: space_held }, click, paths);
                }
                PressPhase::Cancel { .. } => *cx.press_slot::<Held>() = None,
                _ => {}
            }
        }
        self.run_empty(cx, space, !paths.is_empty());
        // A press none of the parts carries any more (its part went with the paths) is over for the overlay.
        if !pressed && cx.press_slot::<Held>().is_some() {
            *cx.press_slot::<Held>() = None;
        }
        // After the release the cursor follows the keys again.
        if !open {
            Self::forget_press(cx);
        }
        if let Some((_, hit, mods)) = hovered {
            self.report.hover = Some(hit);
            self.hover_mark = tools::hover_mark(self.tool, hit, mods, self.selection);
            let cursor = match cx.press_slot::<PressCursor>().clone() {
                Some(kept) => {
                    if space.precise() {
                        kept.precise
                    } else {
                        kept.usual
                    }
                }
                None => {
                    tools::hover_cursor(tools::cursor_tool(self.tool, self.cursor_tool, Some(&hit), mods), hit, mods, space.precise(), self.selection)
                }
            };
            if let Some(cursor) = cursor {
                cx.cursor(cursor, CursorPriority::Part);
            }
        }
    }

    /// Drops what a press left once it is over: its cursors and its refusal.
    fn forget_press(cx: &mut Cx<'_, Self>) {
        if cx.press_slot::<PressCursor>().is_some() {
            *cx.press_slot::<PressCursor>() = None;
        }
        if cx.press_slot::<Refused>().is_some() {
            *cx.press_slot::<Refused>() = None;
        }
    }

    /// One pass of a press dragged to `pos`; `first` on the pass the drag begins.
    fn drag(&mut self, cx: &mut Cx<'_, Self>, at: Pointing<'_>, item: Option<&Item>, paths: &[EditPath], first: bool) {
        let Pointing { view, start, pos, mods, .. } = at;
        let kept = cx.press_slot::<Held>().take().filter(|held| held.origin == start.origin);
        let mut held = match (kept, item) {
            (Some(held), _) => held,
            (None, Some(item)) => {
                // A press refused at its `Down` stays a no-op: the keys held now do not give it a target.
                let refused = cx.press_slot::<Refused>().as_ref().is_some_and(|refused| refused.0 == start.origin);
                let target =
                    if refused { Target::Nothing } else { self.item_press_target(item, item.hit(paths, view, start.origin), start, mods, paths) };
                Held { origin: start.origin, target, start: paths.to_vec(), began: false, tool: self.tool }
            }
            (None, None) => Held {
                origin: start.origin,
                target: self.marquee_target(paths, view, start.origin, cx.style.reach),
                start: paths.to_vec(),
                began: false,
                tool: self.tool,
            },
        };
        let moves = !matches!(held.target, Target::Nothing | Target::Toggle { .. } | Target::Pick { .. });
        if first && moves {
            held.began = true;
            if let Target::CurvatureInsert { path, segment, .. } | Target::Insert { path, segment, .. } | Target::Pull { path, segment, .. } =
                held.target
            {
                self.report.select = Some(self.inserted(path, segment));
            }
            cx.begin();
        }
        if held.began {
            match held.target {
                // A marquee is a gesture like the other drags: Escape cancels it and the cancelled one selects nothing.
                Target::Marquee => {
                    if matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update)) {
                        // The marquee is drawn on the canvas, in the document.
                        self.marquee = Some(DocRect::from_points(view.view.to_doc(start.origin), view.view.to_doc(pos)));
                    }
                }
                _ => {
                    if let Some(edit) = Self::edit_pulled(self.tool, &mut held.target, at) {
                        self.propose(cx, &held.start, edit);
                    }
                }
            }
        }
        *cx.press_slot::<Held>() = Some(held);
    }

    /// The release of a press at `pos`: a drag commits, a click does what its tool's click does.
    fn release(&mut self, cx: &mut Cx<'_, Self>, at: Pointing<'_>, click: bool, paths: &[EditPath]) {
        let Pointing { view, start, pos, mods, .. } = at;
        // A press reports its Down, and its drag start, before its release, and the overlay holds the press from
        // either: a release with nothing held is of a press the overlay let go (a cancelled one), and does nothing.
        let Some(held) = cx.press_slot::<Held>().take().filter(|held| held.origin == start.origin) else { return };
        if held.target == Target::Marquee {
            if held.began {
                if matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update)) {
                    let rect = DocRect::from_points(view.to_object(start.origin), view.to_object(pos));
                    self.report.select = self.marquee_selection(paths, rect, mods);
                    cx.commit();
                }
            } else {
                self.report.clicked_empty = click;
                if !self.selection.anchors.is_empty() || self.selection.segment.is_some() {
                    self.report.select = Some(self.deselected());
                }
            }
            return;
        }
        if held.began {
            let mut target = held.target.clone();
            // The button's release ends the drag, so ⌥ breaks the pair here as it does when Space is let go.
            if at.space && mods.alt {
                target.break_pair();
            }
            if let Some(edit) = Self::edit_pulled(self.tool, &mut target, at) {
                self.propose(cx, &held.start, edit);
            }
            // The copy is what was dragged: it ends up selected, not the source. Escape during the drag made no copy.
            if let Target::Duplicate { path, subpath, .. } = held.target
                && matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update))
            {
                self.report.select = Some(self.copied(&held.start, path, subpath));
            }
            cx.commit();
            return;
        }
        match held.target {
            // The flag means nothing for the click: `None` is a corner either way, today's click.
            Target::Convert { path, knot, .. } | Target::ConvertHidden { path, knot, .. } => {
                self.set_always(cx, &held.start, PathEdit::convert(path, knot, None, false))
            }
            Target::Toggle { path, knot } => self.set(cx, &held.start, PathEdit::ToggleCurvature { path, knot }),
            // A press past the slop is no click, also when its release came before its drag could start.
            Target::CurvatureMove { path, knot, corner: true, .. } if click => {
                self.set(cx, &held.start, PathEdit::ToggleCurvature { path, knot });
            }
            Target::CurvatureInsert { path, segment, t, .. } => {
                self.set(cx, &held.start, PathEdit::InsertCurvature { path, segment, t, by: Vec2::ZERO });
                self.report.select = Some(self.inserted(path, segment));
            }
            Target::Insert { path, segment, t, .. } | Target::Pull { path, segment, t, .. } => {
                self.set(cx, &held.start, PathEdit::InsertAnchor { path, segment, t, by: Vec2::ZERO });
                self.report.select = Some(self.inserted(path, segment));
            }
            // A click without a drag (a press past the slop is no click) picks the anchor's whole subpath.
            Target::Pick { path, knot } if click => self.pick_subpath(paths, path, knot),
            Target::Duplicate { path, grabbed: Some(knot), .. } if click && held.tool == BezierTool::DeleteAnchor => {
                self.pick_subpath(paths, path, knot);
            }
            _ => {}
        }
    }

    /// Selects every anchor of the subpath of `knot`.
    fn pick_subpath(&mut self, paths: &[EditPath], path: u64, knot: KnotRef) {
        let anchors = Self::subpath_anchors(paths, path, knot.subpath);
        self.report.select = Some(self.selecting(path, anchors, None));
    }

    /// Runs the keys that pick a part or select anchors, in the order they were pressed, each from the focused part and
    /// the selection the ones before it left; the parts to pick from are those the pass began with. Returns the focused
    /// part and the selection an arrow of the same pass acts on: what the keys before it left, not what a later one
    /// picks. No selection stands for the one the pass began with.
    fn run_picks<'i>(
        &mut self,
        cx: &mut Cx<'_, Self>,
        paths: &[EditPath],
        keyboard: &[&'i Item],
        current: Option<&'i Item>,
    ) -> (Option<&'i Item>, Option<PathSelection>) {
        let keyed = self.tool.keyed();
        // Focus arriving at an anchor (Tab) selects it alone, as picking it does. A press holds the pointer's own
        // selection (Shift on a selected anchor takes it out, and the focus the press took must not put it back),
        // so an arrival with the anchor pressed selects nothing.
        if keyed
            && self.report.select.is_none()
            && let Some(arrived) = cx.focus_arrived_by_key()
            && let Some(item) = keyboard.iter().copied().find(|item| item.part() == arrived)
            && item.kind == Kind::Anchor
            && !self.selection.has_anchor(item.key, item.knot)
        {
            self.report.select = Some(self.selecting(item.key, vec![item.knot], None));
        }
        // With Cmd (Ctrl) a page key is the canvas's: it scrolls sideways and picks no part.
        let steps = |mv: NavMove, mods: MoveMods| !(matches!(mv, NavMove::PageDown | NavMove::PageUp) && mods.lead);
        let arrow = cx.intents().nudge_place();
        let picks = |intent: &Intent| match intent {
            Intent::Move(mv, mods) => steps(*mv, *mods),
            Intent::Edit(_) => true,
            _ => false,
        };
        let (mut focused, mut selection): (Option<&Item>, Option<PathSelection>) = (current, None);
        let mut at_arrow = None;
        while let Some((intent, place)) = cx.intents().take_where_placed(picks) {
            if at_arrow.is_none() && arrow.is_some() && place > arrow {
                at_arrow = Some((focused, selection.clone()));
            }
            let base = selection.as_ref().unwrap_or(self.selection);
            let (mv, mods) = match intent {
                Intent::Move(mv, mods) => (mv, mods),
                Intent::Edit(EditCommand::SelectAll) if keyed => {
                    if let Some(path) = Self::focused_path(base.path, paths, focused) {
                        selection = Some(Self::selecting_after(base, path.key, path.knot_refs().collect(), None));
                        self.report.select.clone_from(&selection);
                    }
                    continue;
                }
                _ => continue,
            };
            let here = focused.and_then(|c| keyboard.iter().position(|item| item.part() == c.part()));
            let picked: Option<&Item> = match mv {
                NavMove::PageDown | NavMove::PageUp if mods.extend => {
                    let anchors: Vec<&Item> = keyboard.iter().copied().filter(|item| item.kind == Kind::Anchor).collect();
                    let at = focused.and_then(|c| anchors.iter().position(|a| a.path == c.path && a.knot == c.knot));
                    step(anchors.len(), at, mv == NavMove::PageDown).and_then(|i| anchors.get(i).copied())
                }
                NavMove::PageDown | NavMove::PageUp => step(keyboard.len(), here, mv == NavMove::PageDown).and_then(|i| keyboard.get(i).copied()),
                NavMove::Start => keyboard.first().copied(),
                NavMove::End => keyboard.last().copied(),
                _ => None,
            };
            let Some(item) = picked else { continue };
            cx.focus_part(item.part());
            focused = Some(item);
            if item.kind == Kind::Anchor {
                let mut anchors = if mods.extend && base.path == Some(item.key) { base.anchors.clone() } else { Vec::new() };
                if !anchors.contains(&item.knot) {
                    anchors.push(item.knot);
                }
                selection = Some(Self::selecting_after(base, item.key, anchors, None));
                self.report.select.clone_from(&selection);
            }
        }
        at_arrow.unwrap_or((focused, selection))
    }

    /// The keys of the focused overlay: picking parts, select all, nudges, Insert, Delete, Enter and Escape.
    fn run_keys(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, scene: &Scene, paths: &[EditPath]) {
        let keyboard: Vec<&Item> = scene.items.iter().filter(|item| item.kind != Kind::Segment && item.shown).collect();
        let active = cx.active_part();
        let current: Option<&Item> = active.and_then(|part| keyboard.iter().copied().find(|item| item.part() == part));
        let (focused, selection) = self.run_picks(cx, paths, &keyboard, current);
        if self.tool.keyed()
            && let Some((direction, mods)) = cx.intents().take_nudge()
        {
            let distance = if mods.shift { NUDGE_FAR } else { NUDGE };
            let by = nudge_vector(&self.view_of(space), direction, distance);
            match focused {
                Some(Item { kind: Kind::Handle(side), key, knot, .. }) => {
                    if self.tool != BezierTool::Curvature
                        && let Some(k) = Self::path(paths, *key).and_then(|p| p.knot(*knot))
                    {
                        let edit = PathEdit::MoveHandle { path: *key, knot: *knot, side: *side, to: k.handle(*side) + by, alone: mods.alt };
                        self.set(cx, paths, edit);
                    }
                }
                _ => {
                    let selection = selection.as_ref().unwrap_or(self.selection);
                    if let Some(path) = selection.path
                        && !selection.anchors.is_empty()
                    {
                        let anchors = selection.anchors.clone();
                        let edit = if self.tool == BezierTool::Curvature {
                            PathEdit::MoveCurvature { path, anchors, by, corner: false }
                        } else {
                            PathEdit::MoveAnchors { path, anchors, by }
                        };
                        self.set(cx, paths, edit);
                    }
                }
            }
        }
        if self.tool == BezierTool::Curvature
            && cx.intents().take(Intent::Submit)
            && let Some(Item { kind: Kind::Anchor, key, knot, .. }) = current
        {
            self.set(cx, paths, PathEdit::ToggleCurvature { path: *key, knot: *knot });
        }
        if cx.take_claimed(INSERT)
            && let Some(Item { kind: Kind::Anchor, key, knot, .. }) = current
            && Self::path(paths, *key).and_then(|path| path.subpaths.get(knot.subpath)).is_some_and(|sp| sp.segment_ends(knot.knot).is_some())
        {
            self.report.insert = Some((*key, *knot, 0.5));
        }
        // Delete is the overlay's only under the tools that delete anchors, and only with anchors selected: under
        // Anchors and Auto Add/Delete it is left for the pen draft.
        if self.tool.deletes()
            && let Some(path) = self.selection.path
            && !self.selection.anchors.is_empty()
        {
            let forward = cx.intents().take_exact(&Intent::delete(true, Granularity::Unit));
            let backward = cx.intents().take_exact(&Intent::delete(false, Granularity::Unit));
            if forward || backward {
                self.report.delete = Some(AnchorDelete::new(path, self.selection.anchors.clone(), true));
            }
        }
    }

    /// The path ⌘A selects: the selection's, else the picked part's, else the only one.
    fn focused_path<'p>(selected: Option<u64>, paths: &'p [EditPath], part: Option<&Item>) -> Option<&'p EditPath> {
        selected
            .and_then(|key| Self::path(paths, key))
            .or_else(|| part.and_then(|item| paths.get(item.path)))
            .or_else(|| if paths.len() == 1 { paths.first() } else { None })
    }
}

/// `points` without the first `start` and the last `end` screen points of its length; `None` when nothing is left.
fn trim_polyline(points: Vec<Pos2>, start: f32, end: f32) -> Option<Vec<Pos2>> {
    if start <= 0.0 && end <= 0.0 {
        return Some(points);
    }
    let total: f32 = points.windows(2).map(|pair| (pair[1] - pair[0]).length()).sum();
    let (low, high) = (start, total - end);
    let mut kept: Vec<Pos2> = Vec::new();
    let mut before = 0.0;
    for pair in points.windows(2) {
        let length = (pair[1] - pair[0]).length();
        let after = before + length;
        if length > 0.0 && after > low && before < high {
            let from = ((low - before) / length).clamp(0.0, 1.0);
            let to = ((high - before) / length).clamp(0.0, 1.0);
            if kept.is_empty() {
                kept.push(pair[0].lerp(pair[1], from));
            }
            kept.push(pair[0].lerp(pair[1], to));
        }
        before = after;
    }
    (kept.len() >= 2).then_some(kept)
}

/// The index `forward` or back of `at` among `len` parts, stopping at the ends.
fn step(len: usize, at: Option<usize>, forward: bool) -> Option<usize> {
    match (at, forward) {
        (Some(i), true) => Some((i + 1).min(len.saturating_sub(1))),
        (Some(i), false) => Some(i.saturating_sub(1)),
        (None, true) => (len > 0).then_some(0),
        (None, false) => len.checked_sub(1),
    }
}

/// The move of an arrow nudge, in the paths' coordinates: `distance` document units along the screen direction
/// `direction`.
fn nudge_vector(view: &ObjectView, direction: egui::Vec2, distance: f64) -> Vec2 {
    let doc = view.view.unmap_vec(direction);
    let length = doc.hypot();
    if length > 0.0 { view.document_to_object(Point::ZERO + doc / length * distance) - view.document_to_object(Point::ZERO) } else { Vec2::ZERO }
}

/// ⇧ on a handle pulled out of the anchor at `anchor` to `to`, as the reference application turns it: the nearest of
/// the eight 45° directions, an axis keeping the drag's offset along it and a diagonal the shorter of the two offsets
/// on both axes. `to` itself for a zero or non-finite offset.
fn handle_45(anchor: Point, to: Point) -> Point {
    let d = to - anchor;
    if !d.x.is_finite() || !d.y.is_finite() || d == Vec2::ZERO {
        return to;
    }
    let (ax, ay) = (d.x.abs(), d.y.abs());
    // tan 22.5°: nearer the axis than the diagonal.
    let tan = std::f64::consts::FRAC_PI_8.tan();
    if ay <= ax * tan {
        Point::new(to.x, anchor.y)
    } else if ax <= ay * tan {
        Point::new(anchor.x, to.y)
    } else {
        let shorter = ax.min(ay);
        anchor + Vec2::new(shorter.copysign(d.x), shorter.copysign(d.y))
    }
}

fn contains(r: DocRect, p: Point) -> bool {
    (r.x0..=r.x1).contains(&p.x) && (r.y0..=r.y1).contains(&p.y)
}

/// What the overlay reports: the edit of the paths and what the overlay asks the host to do.
#[derive(Debug)]
#[must_use = "apply the selection and the anchor edits to the host's paths"]
#[non_exhaustive]
pub struct BezierOutput {
    /// The edit of the paths: a drag is one `Begin` to `Commit`, each value the paths with the move from the press
    /// applied; a key is a `Set`.
    pub edit: EditResponse<Vec<EditPath>>,
    /// The edit the gesture makes, from its start, for a host that applies it to a path type of its own.
    pub change: Option<PathEdit>,
    /// The selection the overlay asks for.
    pub select: Option<PathSelection>,
    /// Add an anchor to the segment leaving a knot of a path, at `t` (PhotoCraft's Add Anchor Point): Insert on a
    /// picked anchor (`t` 0.5). A click or drag of an anchor tool on a segment is the [`change`](Self::change)
    /// [`PathEdit::InsertAnchor`] instead ([`PathEdit::PullAnchor`] for Add Anchor's drag).
    pub insert: Option<(u64, KnotRef, f64)>,
    /// Delete or Backspace with anchors selected under a tool that deletes (Direct, Convert, Curvature, Add Anchor,
    /// Delete Anchor): remove these anchors of a path (Delete Anchor Point), `segments` true; a Delete Anchor click
    /// on an anchor reports that one anchor with `segments` false.
    pub delete: Option<AnchorDelete>,
    /// A press landed on empty canvas, outside every path, under Direct Selection (the press of its marquee), Add
    /// Anchor (which also deselects the anchors, [`select`](Self::select)) or Delete Anchor. Under the other tools the
    /// canvas's tool takes such a press.
    pub pressed_empty: bool,
    /// A primary click on empty canvas ended: a press reported as [`pressed_empty`](Self::pressed_empty) released
    /// within the click slop, so no marquee was dragged. A host deselects its object on it.
    pub clicked_empty: bool,
    /// A secondary click on a part of a path, with its screen position, for the host's path menu.
    pub context: Option<(BezierHit, Pos2)>,
    /// A secondary click on empty canvas, outside every path, with its screen position, under Direct Selection, Add
    /// Anchor or Delete Anchor, whose parts cover the canvas: the host's path menu without a point entry. Under the
    /// other tools, and when the overlay draws outlines only ([`MAX_ANCHORS`], [`AnchorsShown::Hidden`]), the canvas's
    /// tool takes such a click.
    pub context_empty: Option<Pos2>,
    /// The part under the pointer.
    pub hover: Option<BezierHit>,
}

impl Outcome for BezierOutput {
    type Value = Vec<EditPath>;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

impl Component for BezierOverlay<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::CANVAS
        .with_moves()
        .with_deletes()
        .with_submits()
        .with_session()
        .with_chrome_key(false)
        .with_edits(EditSet::NONE.with(EditCommand::SelectAll))
        .with_claims(&[INSERT]);
    type Style = BezierStyle;
    type Output = BezierOutput;

    fn style(cx: &StyleCx<'_>, _: BezierOverlayStyleKey) -> BezierStyle {
        BezierStyle::of(cx)
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
        egui::Vec2::ZERO
    }

    /// The host's binding; none for an overlay that only displays its paths.
    fn bind(&mut self) -> Option<BindMut<'_, Vec<EditPath>>> {
        match &mut self.paths {
            Paths::Bound(paths) => Some(paths.reborrow()),
            Paths::Shown(_) => None,
        }
    }

    /// Under Direct Selection one part below them all for the marquee, then the shown handles and the segments the tool
    /// takes, then the anchors in view, declared last so that they win ties with handle ends. The anchors and handles
    /// are one roving group in the scene's keyboard order: one Tab stop, arriving at the selection's first anchor when
    /// it is in view and shown, or else at the first part in that order. The Page keys, Home and End are the overlay's own moves. Anchors
    /// declares none.
    fn parts(&mut self, rect: egui::Rect, cx: &mut PartsCx<'_, Self>) {
        self.pixels_per_point = cx.env.scale().0;
        let held = cx.press_slot::<Held>();
        self.press_tool(held.as_ref(), press_mods(cx.ui.ctx()));
        // Anchors draws the anchors and handles without parts: nothing of them takes a press or the keyboard.
        if self.tool == BezierTool::Anchors {
            return;
        }
        let Some(space) = canvas_space(&cx.env) else { return };
        let reach = cx.style.reach;
        let view = self.view_of(&space);
        let handle_reach = cx.style.handle_reach(cx.feather_reach());
        let scene = match &held {
            Some(held) => self.scene_of(&held.start, None, &view, rect, reach),
            None => {
                let Some(paths) = self.shown().or_else(|| cx.value().map(Vec::as_slice)) else { return };
                let kept = self
                    .revision
                    .and_then(|revision| cx.recall::<Kept>().0.filter(|kept| self.kept_for(kept, revision, &view, rect, reach, handle_reach)));
                match kept {
                    Some(kept) => {
                        self.reuse(&kept, &view, rect, reach);
                        Arc::clone(&kept.scene)
                    }
                    None => self.scene_of(paths, self.revision, &view, rect, reach),
                }
            }
        };
        if self.tool.direct() && !scene.limited {
            cx.part(MARQUEE, HitShape::Rect(rect))
                .sense(Sense::DRAG.union(Sense::CLICK).union(Sense::CONTEXT_CLICK).union(Sense::TAKE_FOCUS))
                .priority(HitPriority::new(HitLevel::Background, 0))
                .pointer_only("⌘A selects every anchor and the arrows move the selected anchors");
        }
        let takes_empty = matches!(self.tool, BezierTool::AddAnchor | BezierTool::DeleteAnchor) || self.moves_hidden_anchors();
        if takes_empty && (!scene.limited || self.tool == BezierTool::DeleteAnchor) {
            // Hidden or limited anchors still identify an editable target for its cursor, without taking clicks.
            // `CONTEXT_CLICK`: the part covers the canvas, so a secondary press it did not capture would reach no one.
            let sense = if scene.limited { Sense::HOVER } else { Sense::CLICK.union(Sense::CONTEXT_CLICK) };
            let by_key = match self.tool {
                BezierTool::Convert => "Escape deselects, as a click off the paths does",
                _ => "Escape leaves the paths, as a press off them does",
            };
            cx.part(EMPTY, HitShape::Rect(rect)).sense(sense).priority(HitPriority::new(HitLevel::Background, 0)).pointer_only(by_key);
        }
        let arrival = self.selection.path.zip(self.selection.anchors.first().copied());
        let arrives = |item: &Item| item.kind == Kind::Anchor && item.shown && arrival == Some((item.key, item.knot));
        // Without the selection's anchor in view and shown, Tab lands on the first part in keyboard order.
        let first_stop =
            if scene.items.iter().any(arrives) { None } else { scene.items.iter().position(|item| item.kind != Kind::Segment && item.shown) };
        // The anchors are declared after every handle end: of the same priority and distance, the part declared last
        // takes the press, so an anchor takes it from a handle end no nearer, as it is drawn over the handle ends. The
        // Page keys, Home and End follow the scene's order.
        let declared = scene.items.iter().enumerate().filter(|(_, item)| item.kind != Kind::Anchor);
        for (n, item) in declared.chain(scene.items.iter().enumerate().filter(|(_, item)| item.kind == Kind::Anchor)) {
            let alt = self.only_alt_takes(item);
            let press = alt || self.takes(item);
            let keyboard = item.kind != Kind::Segment && item.shown;
            let selected = item.kind == Kind::Anchor && scene.selected.has_anchor(item.key, item.knot);
            let part = cx.part(item.part(), item.shape.clone()).priority(item.priority());
            // A click on a handle's end changes nothing and a drag moves it by the pointer's travel, so a long hold may
            // start the drag; a click on an anchor or a segment selects or edits it.
            let hold = if matches!(item.kind, Kind::Handle(_)) { Sense::HOLD_DRAGS } else { Sense::empty() };
            let part = if press { part.sense(PRESS | hold) } else { part };
            // A press goes to the parts of the pass before it, so this one is declared before ⌥ is down: ⌥ and the button
            // can arrive in one pass. The open press on it goes on when ⌥ is let go.
            let part = if alt && !(held.is_some() && self.subpath_pass) { part.primary_modifiers(Mods::ALT) } else { part };
            let part = if keyboard {
                part.focusable().deletes()
            } else if press {
                part.pointer_only("Page Down and Page Up pick the anchors, the arrows move them and Delete removes them")
            } else {
                part
            };
            let part = if selected { part.flags(Flags::SELECTED) } else { part };
            let part = match &self.anchor_tip {
                Some(tip) if item.kind == Kind::Anchor && item.shown => part.tooltip(tip.clone()),
                _ => part,
            };
            if arrives(item) || first_stop == Some(n) {
                part.selected();
            }
        }
        if scene.items.iter().any(|item| item.kind != Kind::Segment && item.shown) {
            cx.roving(Roving::new(NavShape::Flat).home_end(false));
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.pixels_per_point = cx.env.scale().0;
        let Some(space) = canvas_space(&cx.env) else { return };
        // An open press keeps the paths it began on, as `parts` declared them.
        let held = cx.press_slot::<Held>().clone();
        self.press_tool(held.as_ref(), press_mods(&cx.response.ctx));
        let bound;
        let paths: &[EditPath] = match (&held, self.shown()) {
            (Some(held), _) => &held.start,
            (None, Some(shown)) => shown,
            (None, None) => {
                bound = cx.value().cloned();
                let Some(paths) = &bound else { return };
                paths
            }
        };
        let (view, rect, reach, handle_reach) = (self.view_of(&space), cx.rect, cx.style.reach, cx.style.handle_reach(cx.feather_reach()));
        // Without a press, and before any edit of this pass (a reset of the binding makes one before this step), the
        // paths are the host's, which the revision names.
        self.kept = None;
        let unedited = held.is_none() && cx.edit_response().events.is_empty();
        if let Some(revision) = self.revision.filter(|_| unedited) {
            let kept = cx.memory::<Kept>().0.clone().filter(|kept| self.kept_for(kept, revision, &view, rect, reach, handle_reach));
            let kept = match kept {
                Some(kept) => kept,
                None => {
                    let scene = self.scene_of(paths, Some(revision), &view, rect, reach);
                    let others = if scene.limited {
                        Vec::new()
                    } else {
                        self.others(paths, &scene.selected, &view, rect.expand(reach), rect.expand(handle_reach))
                    };
                    let key = KeptKey {
                        revision,
                        view,
                        rect,
                        reach,
                        anchor_reach: self.anchor_reach(reach, self.pixels_per_point),
                        handle_reach,
                        tool: self.tool,
                        anchors: self.anchors,
                        handles: self.handles,
                        selection: self.selection.clone(),
                    };
                    let kept = Arc::new(KeptShapes { key, scene, outlines: outlines(paths, &view), others });
                    cx.memory::<Kept>().0 = Some(Arc::clone(&kept));
                    kept
                }
            };
            self.reuse(&kept, &view, rect, reach);
            self.kept = Some(kept);
        }
        let scene = self.scene_of(paths, self.kept_revision(), &view, rect, reach);
        self.run_pointer(cx, &space, &scene, paths);
        self.run_keys(cx, &space, &scene, paths);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        self.pixels_per_point = cx.env.scale().0;
        let (Some(space), Some(paths)) = (canvas_space(&cx.env), self.shown().or_else(|| cx.value().map(Vec::as_slice))) else { return };
        let (view, style) = (self.view_of(&space), &cx.style);
        let revision = self.kept_revision();
        let scene = self.scene_of(paths, revision, &view, cx.rect, style.reach);
        let kept = self.kept.clone().filter(|_| revision.is_some());
        let options = self.path_options;
        let thickness = options.and_then(|options| options.thickness);
        let option_color =
            options.and_then(|options| options.color).map(|[r, g, b]| Srgba::rgb(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0));
        let painter = ui.content_painter(cx);
        let draw = ui.draw();
        let handle_style = options.map_or(HandleStyle::Solid, |options| options.handles);
        let (mut anchor_look, mut control_look) = (style.anchor.clone(), style.control.clone());
        if let Some(side) = options.and_then(|options| options.anchor_size) {
            (anchor_look.side, control_look.side) = (side, side);
        }
        // A large handle end is a dot as wide as the anchor under the pointer.
        if handle_style == HandleStyle::Large {
            control_look.side = style.close.side;
        }
        // A hollow end is filled as an unselected anchor and outlined; a solid or large one is a dot in the path's
        // colour with no outline, and takes the anchor's hover and pressed fills.
        let hollow = handle_style == HandleStyle::Hollow;
        let handle_fill = &style.control.fill;
        let circles = self.anchors == AnchorsShown::Curvature;
        // A direction handle: its line from the anchor and its end dot.
        let handle_mark = |path: &EditPath, knot: KnotRef, end: Pos2, fill: Fill| Mark {
            at: end,
            from: path.knot(knot).map(|knot| view.to_screen(knot.anchor)),
            handle: true,
            fill,
            color: path.color,
        };
        // The path's thickness is a document width; without one the lines take the style's widths. A path with a
        // thickness and no colour of its own keeps that width in the theme's line colour.
        let line = |shape: &PaintShape, segment: bool, color: Option<Srgba>| {
            let named = DataWidth::points(if segment { style.segment_width } else { style.line_width });
            match (color, thickness) {
                (color, Some(thickness)) => {
                    let ink = color.map_or(DataColor::new(style.line.egui()), |color| DataColor::new(color.into()));
                    draw.stroke(shape, DataWidth::points(thickness), ink);
                    if segment {
                        draw.stroke(shape, named, ink);
                    }
                }
                (Some(color), None) => draw.stroke(shape, named, DataColor::new(color.into())),
                (None, None) => draw.stroke(shape, named, style.line),
            }
        };
        let built;
        let all_outlines = match &kept {
            Some(kept) => &kept.outlines,
            None => {
                built = outlines(paths, &view);
                &built
            }
        };
        for (path, path_outlines) in paths.iter().zip(all_outlines) {
            let color = path.color.or(option_color);
            for shape in path_outlines {
                line(shape, false, color);
            }
            if self.segment_mark == SegmentMark::Line
                && let Some(s) = self.selection.segment.filter(|_| self.selection.path == Some(path.key))
                && let Some(curve) = path.subpaths.get(s.subpath).and_then(|sub| sub.segment(s.knot))
            {
                for (points, closed) in view.runs(&segment_path(curve)) {
                    let (points, closed) = line_run(points, closed);
                    let shape = if closed { PaintShape::Polygon(points) } else { PaintShape::Path(points) };
                    line(&shape, true, color);
                }
            }
        }
        if scene.limited {
            return;
        }
        // The anchors and handles as one mesh the context keeps while they look the same; `paint_marks` paints every
        // handle line, then the handle ends, then the anchors, in path order.
        let built;
        let others = match &kept {
            Some(kept) => &kept.others,
            None => {
                built =
                    self.others(paths, &scene.selected, &view, cx.rect.expand(style.reach), cx.rect.expand(style.handle_reach(cx.feather_reach())));
                &built
            }
        };
        #[cfg(all(test, feature = "screen-testing"))]
        laid::record_other_marks(others.len());
        let other_fill = if hollow { Fill::Style(cx.resolve(handle_fill)) } else { Fill::Path(style.line) };
        let mut marks = Vec::with_capacity(scene.items.len() + others.len());
        let mut items = scene.items.iter().filter(|item| item.kind != Kind::Segment).peekable();
        let mut extra = others.iter().peekable();
        for (at, path) in paths.iter().enumerate() {
            while let Some(item) = items.next_if(|item| item.path == at) {
                match item.kind {
                    Kind::Handle(_) => {
                        let resolved = if cx.part_if_declared(item.part()).is_some() {
                            cx.resolve_part(item.part(), handle_fill)
                        } else {
                            cx.resolve(handle_fill)
                        };
                        // A solid end at rest is the path's colour; under the pointer or pressed the fill moves off its rest value.
                        let fill = if !hollow && resolved == handle_fill.off.rest { Fill::Path(style.line) } else { Fill::Style(resolved) };
                        marks.push(handle_mark(path, item.knot, item.at, fill));
                    }
                    Kind::Anchor if item.shown => {
                        let fill = if scene.selected.draws_selected(path.key, item.knot) {
                            Fill::Path(style.line)
                        } else {
                            Fill::Style(if cx.part_if_declared(item.part()).is_some() {
                                cx.resolve_part(item.part(), &style.anchor.fill)
                            } else {
                                cx.resolve(&style.anchor.fill)
                            })
                        };
                        marks.push(Mark { at: item.at, from: None, handle: false, fill, color: path.color });
                    }
                    Kind::Anchor | Kind::Segment => {}
                }
            }
            while let Some(shown) = extra.next_if(|shown| shown.path == at) {
                marks.push(handle_mark(path, shown.knot, shown.at, other_fill));
            }
        }
        let looks = MarkLooks {
            anchor: anchor_look.clone(),
            control: control_look.clone(),
            line: style.line,
            halo: Halo::of(style),
            circles,
            solid_ends: !hollow,
        };
        let key = (looks, marks);
        draw.kept_mesh(cx.id.with("marks"), &key, |shapes| {
            let (looks, marks) = &key;
            mark::paint_marks(marks, &mut *shapes, looks);
        });
        if let Some(hit) = self.hover_mark
            && let Some(path) = Self::path(paths, hit.path())
        {
            paint_mark(&draw, &view, HitMark::new(path, hit), style);
        }
        if cx.focus_visible()
            && let Some(part) = cx.active_part()
            && let Some(item) = scene.items.iter().find(|item| item.part() == part)
        {
            let side = if item.kind == Kind::Anchor { anchor_look.side } else { control_look.side };
            let ring = mark::square(item.at, side);
            painter.painter.extend(FocusRing::shapes(&style.focus, FocusKind::Halo, &ring, painter.pixels_per_point()));
        }
        if let Some(rect) = self.marquee {
            let name = cx.words::<BezierWords>().marquee.as_str().to_owned();
            ui.child("marquee", cx.rect, Marquee::rect(Label::from(name), rect).look(MarqueeLook::Ants));
        }
    }

    /// A graphics object per anchor and shown handle, named "Anchor 3 of 12", "In handle" and "Out handle" and valued
    /// in the canvas's units. None above [`MAX_ANCHORS`] or under [`BezierTool::Anchors`]. Under the overlay's
    /// automation key an anchor is `<key>.vertex.<i>` and its handles `<key>.in.<i>` and `<key>.out.<i>`, `i` the
    /// anchor's place from 0 among the anchors of every path shown, in path order.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if self.tool == BezierTool::Anchors {
            return;
        }
        let (Some(space), Some(paths)) = (canvas_space(&cx.env), self.shown().or_else(|| cx.value().map(Vec::as_slice))) else { return };
        let view = self.view_of(&space);
        let (rect, reach) = (cx.rect, cx.style.reach);
        let built;
        let scene = match self.laid.as_ref().filter(|laid| laid.matches(paths, self.kept_revision(), &view, rect, reach, self.tool)) {
            Some(laid) => &*laid.scene,
            None => {
                built = self.scene(paths, &view, rect, reach, cx.env.scale().0);
                &built
            }
        };
        let (words, units, rulers) = (cx.words::<BezierWords>(), cx.env.units(), space.rulers());
        for item in scene.items.iter().filter(|item| item.kind != Kind::Segment && item.shown) {
            let Some(knot) = paths[item.path].knot(item.knot) else { continue };
            let (point, name, key) = match item.kind {
                Kind::Handle(HandleSide::In) => (knot.in_ctrl, words.in_handle.as_str().to_owned(), "in"),
                Kind::Handle(HandleSide::Out) => (knot.out_ctrl, words.out_handle.as_str().to_owned(), "out"),
                _ => (knot.anchor, words.anchor.fill(&[("i", &item.ordinal.0.to_string()), ("n", &item.ordinal.1.to_string())]), "vertex"),
            };
            let point = view.to_document(point);
            let value =
                format!("{}, {}", rulers.x.format_value(&units, point.x, rulers.zero.x), rulers.y.format_value(&units, point.y, rulers.zero.y));
            let node = access.node(item.part(), Role::GRAPHICS_OBJECT);
            node.name = Name::Text(name);
            node.value(value);
            node.automation_key(&format!("{key}.{}", item.anchor));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> BezierOutput {
        let Report { change, select, insert, delete, pressed_empty, clicked_empty, context, context_empty, hover } = self.report;
        BezierOutput { edit: cx.edit_response(), change, select, insert, delete, pressed_empty, clicked_empty, context, context_empty, hover }
    }
}
