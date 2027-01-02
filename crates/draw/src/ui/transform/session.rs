//! [`TransformSession`]: the draft of a Free Transform while its box is open (PhotoCraft's
//! `TransformSession` and its `Steps`), headless and testable.
//!
//! The session is a plain value the app owns. Widgets ([`TransformOverlay`](super::TransformOverlay),
//! [`TransformBar`](super::TransformBar)) never change it: they report [`TransformEdit`]s, and
//! the app hands each to [`TransformSession::apply`] in the order they came. They also report
//! `apply` and `discard` (Enter, the bar's ✓ and ⊘): the app answers them after the edits with
//! [`commit`](TransformSession::commit) and [`discard`](TransformSession::discard). The session
//! keeps its own Undo and Redo ([`EditHistory`]); the app routes Edit › Undo and Redo to
//! [`undo`](TransformSession::undo) and [`redo`](TransformSession::redo) while it is open, and
//! cancels a running drag with `CancelReason::UndoDuringGesture` first (the box reports that
//! cancel as an edit). It never touches the document: a commit gives
//! the app a [`TransformResult`] to run as its own command.
//!
//! The warp of the Warp phase is the app's type `W` (decisions §2.1: the drawing library cannot
//! name the imaging library's mesh). The session only stores, clones and compares it, and asks
//! [`TransformWarp::is_identity`] whether there is anything to apply.
//!
//! ```
//! use craft_draw::ui::transform::{TransformEdit, TransformRequest, TransformSession};
//! use kurbo::Rect;
//!
//! // A session over a layer's bounds, without a warp type.
//! let session: TransformSession = TransformSession::new(Rect::new(0.0, 0.0, 200.0, 100.0));
//! assert!(!session.dragging());
//! # let _ = |s: &mut TransformSession, _now: f64| match s.commit() {
//! #     TransformRequest::Apply(_result) => {}
//! #     _ => {}
//! # };
//! ```

use std::sync::Arc;

use craft_behavior::Anchor9;
use craft_behavior::edit_history::{EditHistory, Step};
use craft_behavior::geometry::quad::{BoxAllow, BoxRules, BoxState, Homography, Parts, Reading, TransformMode};
use craft_behavior::kurbo::{Point, Rect};
use craft_behavior::{CancelReason, EditEvent, Mixed};
use craft_ui::contract::Entry;
use craft_ui::runtime::env::Label;

use super::TransformRow;
use super::transform_fields::FlatBox;

mod settings;

pub use settings::{Interpolation, TransformChoice, TransformMenuWords, TransformPreset, TransformSettings};

/// The app's warp as the session holds it in the Warp phase. The session clones and compares it
/// and asks whether it changes anything; the warp model itself stays the app's (PhotoCraft's
/// `Warp` in `photocraft-geom`).
pub trait TransformWarp: Clone + PartialEq + Send + Sync + 'static {
    /// Whether committing this warp would change nothing: the untouched default grid of the box.
    /// An app whose type layers commit an identity warp (a Warp Text set back to None) answers
    /// false for those.
    fn is_identity(&self) -> bool;

    /// The source frame the warp is made on, when it is not the session's: a stored smart warp is edited over the
    /// unwarped source, whose frame differs from the bounds of its warped render the session opened on. The session
    /// takes it as its frame, with the box on its corners, in the step that enters the warp, and gives the frame and
    /// box back when the warp is left. `None` (the default): the warp follows the session's own frame and box.
    fn frame(&self) -> Option<Rect> {
        None
    }
}

/// No warp: a session that never enters the Warp phase (VectorCraft's Free Transform, Content-Aware
/// Scale).
impl TransformWarp for () {
    fn is_identity(&self) -> bool {
        true
    }
}

/// Which part of Free Transform is open: the box, or the warp mesh over it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransformPhase {
    /// The box with its handles ([`TransformBox`](super::TransformBox)).
    #[default]
    Box,
    /// The app's warp over the box (imaging's `WarpGrid`); the box itself does not draw.
    Warp,
}

/// Something a widget or a menu reports to the open session. The app applies each with
/// [`TransformSession::apply`], in order, in the pass it came in.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TransformEdit<W> {
    /// The overlay's drags and arrow keys on the box: a gesture (Begin, Update, Commit, Cancel)
    /// or a Set (a nudge). Cancel restores the box the gesture began on.
    Box(EditEvent<BoxState>),
    /// The bar's X, Y, W, H, angle and skew fields: the box and the V skew it reads with
    /// (`TransformFields`). Each report is built from the box at the run's start.
    Fields(Box<EditEvent<TransformRow>>),
    /// The right-click menu's or Edit › Transform's mode.
    Mode(TransformMode),
    /// Rotate 180°, Rotate 90° Clockwise or Counter Clockwise, Flip Horizontal or Vertical: turns
    /// the open box about the reference point without committing it (Photoshop; PhotoCraft
    /// `intercept`).
    Preset(TransformPreset),
    /// The bar's interpolation select. Session state, not an undo step (PhotoCraft's steps hold
    /// the box and the warp only).
    Interpolation(Interpolation),
    /// The bar's Show Reference Point check. View state, not an undo step.
    ReferencePoint(bool),
    /// The reference point picker beside the fields: the pivot moves to that point of the box.
    Pivot(Anchor9),
    /// The bar's Free Transform / Warp switch, or Warp in the menu, from the Box phase. The
    /// session answers [`TransformRequest::NeedWarp`]; the app builds its warp and reports
    /// [`Warp`](Self::Warp).
    WarpRequested,
    /// The app's new or edited warp. From the Box phase it enters the Warp phase; the box and the
    /// warp are one undo step.
    Warp(W),
    /// The switch from the Warp phase: drops the warp; the box stays as it was (PhotoCraft
    /// `leave_warp`).
    LeaveWarp,
}

/// What the app does after an edit, a commit or a discard.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TransformRequest<W> {
    /// [`TransformSession::commit`] with something to apply: the app runs its transform command with the result and
    /// closes the session.
    Apply(TransformResult<W>),
    /// [`TransformSession::commit`] of an untouched session: the app closes it without a document step. What the
    /// session began with (a ⌥⌘T copy, a placed file) stays (PhotoCraft `commit.rs:71`).
    CloseUntouched,
    /// [`TransformSession::discard`]: the app closes the session and takes back what it made for it.
    Discard,
    /// [`TransformEdit::WarpRequested`]: the app builds its warp from the box (`rect` mapped onto
    /// `state`, a smart object's own warp first) and answers [`TransformEdit::Warp`].
    #[non_exhaustive]
    NeedWarp {
        /// The source frame.
        rect: Rect,
        /// The box the warp starts from.
        state: BoxState,
    },
}

/// What a commit applies: the source frame, the box it was moved to, the interpolation, and the
/// warp when the Warp phase was open.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TransformResult<W> {
    /// The source frame the session began on (the layer's bounds).
    pub rect: Rect,
    /// The box: `rect`'s corners moved, and the reference point. In the Warp phase the
    /// [`warp`](Self::warp) already holds the box (PhotoCraft builds it from the box when the
    /// phase opens), so the app applies the warp and ignores this box.
    pub state: BoxState,
    /// How the app resamples the pixels.
    pub interpolation: Interpolation,
    /// The app's warp, when the session ended in the Warp phase.
    pub warp: Option<W>,
}

/// What one undo step of the session holds: everything Undo restores together (PhotoCraft's
/// `Step`: the box, and the warp). View-like state (the mode, the interpolation, the reference
/// point's visibility, the picked part, the zoom) stays outside it, so Undo never moves the view
/// and changing one of them is no undo step of its own.
#[derive(Clone, Debug, PartialEq)]
struct TransformDraft<W> {
    /// The source frame: the session's own, or a stored warp's ([`TransformWarp::frame`]) while it is open.
    frame: Rect,
    /// The frame, box and reading the session had before a warp with its own frame replaced them, for `LeaveWarp`.
    unwarped: Option<(Rect, BoxState, Reading)>,
    state: BoxState,
    skew_v: f64,
    /// Consecutive same-direction quarter turns, modulo a full turn; restored by session undo.
    quarter_turns: i8,
    half_turn_scales: bool,
    /// Whether a typed angle or skew set the reading ([`Reading::typed`]).
    typed_reading: bool,
    /// The open box behind the row the fields left with a flat side. The draft keeps it during gestures and while a warp
    /// is open. At rest outside Warp, it keeps the open box only if `state` still matches the flat box, including after a
    /// move, a turn or a scale. Undo and redo restore the open box saved with each step.
    flat: Option<FlatBox>,
    warp: Option<W>,
}

impl<W> TransformDraft<W> {
    /// Builds the fields' row with the draft's stored reading and open box.
    fn row(&self) -> TransformRow {
        TransformRow { state: self.state, skew_v: self.skew_v, half_turn_scales: self.half_turn_scales, typed: self.typed_reading, flat: self.flat }
    }

    fn reading(&self) -> Reading {
        Reading::new(self.skew_v, self.half_turn_scales).as_typed(self.typed_reading)
    }

    fn set_reading(&mut self, reading: Reading) {
        (self.skew_v, self.half_turn_scales, self.typed_reading) = (reading.skew_v, reading.half_turn, reading.typed);
    }

    /// Reads a leaned or distorted box from its corners.
    fn read_corners(&mut self) {
        if !self.state.is_square_cornered() {
            self.set_reading(self.state.corner_reading(self.frame));
        }
    }

    /// The box turned or flipped by `preset` about its reference point; `None` while a warp is open.
    fn preset_state(&self, preset: TransformPreset) -> Option<BoxState> {
        if self.warp.is_some() {
            return None;
        }
        let (kx, ky, angle) = preset.scale_and_turn();
        Some(self.state.scaled_about_pivot(kx, ky).turned_about_pivot(angle))
    }

    /// Turns or flips the box by `preset`, and notes how it reads. `paired` is the session's
    /// [paired readout](TransformSession::paired_quarter_turn_readout).
    fn apply_preset(&mut self, preset: TransformPreset, paired: bool) {
        if let Some(state) = self.preset_state(preset) {
            let (before, held) = (self.state, self.reading());
            self.state = state;
            self.note_preset_readout(preset, &before, held, paired);
        }
    }

    /// Tracks a run of same-direction quarter turns for the
    /// [paired readout](TransformSession::paired_quarter_turn_readout), on with `paired`, after `preset` changed
    /// the box from `before`, read as `held`. A leaned or distorted box is read as after a drag; one that keeps a
    /// typed reading then goes on to the pair check like a rectangle.
    fn note_preset_readout(&mut self, preset: TransformPreset, before: &BoxState, held: Reading, paired: bool) {
        let direction = match preset {
            TransformPreset::Rotate90Clockwise => 1,
            TransformPreset::Rotate90CounterClockwise => -1,
            _ => 0,
        };
        self.quarter_turns = if !paired || direction == 0 {
            0
        } else if self.quarter_turns.signum() == direction {
            (self.quarter_turns + direction) % 4
        } else {
            direction
        };
        if !self.state.is_square_cornered() {
            let reading = self.state.reading_after(before, held, self.frame);
            self.set_reading(reading);
            // A reading from the corners is final; a typed one goes on to the pair check below.
            if !reading.typed {
                return;
            }
        }
        let parts = self.state.parts(self.frame, self.skew_v);
        self.half_turn_scales = paired
            && self.quarter_turns.abs() == 2
            && parts.w > 0.0
            && parts.h > 0.0
            // Only the half turn, allowing floating-point noise from the two rotations.
            && (parts.angle.abs() - 180.0).abs() <= 32.0 * f64::EPSILON * 180.0;
    }
}

fn same_preset_box(state: &BoxState, rested: &BoxState) -> bool {
    if state.pivot != rested.pivot {
        return false;
    }
    // Rotation and the projective scale operate in document coordinates. Allow roundoff at that
    // magnitude, capped relative to the shortest edge so a far-away narrow box can still change.
    // The edges a straight line lacks do not cap it.
    let magnitude = rested.quad.iter().chain([&rested.pivot]).map(|p| p.x.abs().max(p.y.abs())).fold(0.0, f64::max);
    let shortest_edge =
        (0..4).map(|i| rested.quad[i].distance(rested.quad[(i + 1) % 4])).filter(|length| *length > 0.0).fold(f64::INFINITY, f64::min);
    let tolerance = (16.0 * f64::EPSILON * magnitude).min(1e-8 * shortest_edge);
    tolerance.is_finite()
        && state
            .quad
            .iter()
            .zip(rested.quad)
            .all(|(corner, rested)| (corner.x - rested.x).abs() <= tolerance && (corner.y - rested.y).abs() <= tolerance)
}

/// An edit that the app makes to the box while a gesture runs, which outlasts the gesture's own changes.
#[derive(Clone, Copy, Debug)]
enum KeptEdit {
    Preset(TransformPreset),
    Pivot(Anchor9),
}

impl KeptEdit {
    /// Makes the edit to `draft`. `paired` is the session's
    /// [paired readout](TransformSession::paired_quarter_turn_readout).
    fn apply<W>(self, draft: &mut TransformDraft<W>, paired: bool) {
        match self {
            Self::Preset(preset) => draft.apply_preset(preset, paired),
            Self::Pivot(anchor) => {
                if draft.warp.is_none()
                    && let Some(row) = draft.row().flat_at_reference(anchor, draft.frame)
                {
                    (draft.state, draft.flat) = (row.state, row.flat);
                } else {
                    draft.state.pivot = draft.state.point_at(anchor);
                }
            }
        }
    }
}

/// The edits that the app made during the running gesture, and the drafts without them.
#[derive(Clone, Debug)]
struct KeptEdits<W> {
    /// The draft when the gesture began.
    start: TransformDraft<W>,
    /// The draft with the gesture's latest value alone.
    gesture: TransformDraft<W>,
    /// The edits, in the order they were made.
    edits: Vec<KeptEdit>,
}

#[derive(Clone, Copy, Debug)]
enum PresetRun {
    Rotations(u8),
    IncludesFlip,
}

impl PresetRun {
    fn with(self, preset: TransformPreset) -> Self {
        let Self::Rotations(turns) = self else { return self };
        let quarter_turns = match preset {
            TransformPreset::Rotate90Clockwise => 1,
            TransformPreset::Rotate180 => 2,
            TransformPreset::Rotate90CounterClockwise => 3,
            TransformPreset::FlipHorizontal | TransformPreset::FlipVertical => return Self::IncludesFlip,
        };
        Self::Rotations((turns + quarter_turns) % 4)
    }
}

/// The draft of one Free Transform: the source frame, the box and its V skew, the app's warp in
/// the Warp phase, the mode and interpolation, and the session's undo steps.
///
/// - Changes through [`apply`](Self::apply) and [`apply_grouped_preset`](Self::apply_grouped_preset).
///   [`settle`](Self::settle), once per pass, records a step when a drag, typing run or run of
///   arrow nudges within the [nudge pause](Self::nudge_pause) comes to rest.
/// - [`undo`](Self::undo) and [`redo`](Self::redo) are the app's Edit commands while the session is
///   open; both are refused while a drag runs, so the app cancels the drag first (`UndoDuringGesture`).
///   The session binds no key.
/// - No serde (LC7): the app builds its own record from the getters.
#[derive(Clone, Debug)]
pub struct TransformSession<W = ()> {
    /// What the content allows (type refuses distort and perspective).
    allow: BoxAllow,
    draft: TransformDraft<W>,
    /// The current mode (view-like state: not an undo step).
    mode: TransformMode,
    /// The interpolation (view-like state: not an undo step).
    interpolation: Interpolation,
    history: EditHistory<TransformDraft<W>>,
    /// The draft as of the latest undo step.
    rested: TransformDraft<W>,
    /// Whether the draft changed since the latest undo step.
    changed: bool,
    /// The draft when the running gesture began, with the presets and reference points applied since: a Cancel
    /// restores it.
    before: Option<TransformDraft<W>>,
    /// The presets and reference points applied since the running gesture began; `None` when there are none.
    kept: Option<KeptEdits<W>>,
    /// Show Reference Point (view state).
    reference_point: bool,
    /// The app's Nudge Bundle Pause in seconds; `None` never folds nudges.
    nudge_pause: Option<f64>,
    /// When the latest arrow nudge was applied (the `now` of [`apply`](Self::apply)).
    last_nudge: Option<f64>,
    /// The pending rest is a run of opt-in presets, which can span quiet passes.
    grouped_presets: Option<PresetRun>,
    /// See [`revision`](Self::revision).
    revision: u64,
    /// See [`placement_menu`](Self::placement_menu).
    placement_menu: bool,
    /// Opt-in command-origin readouts; never stored in a document or transform result.
    paired_quarter_turn_readout: bool,
}

impl<W: TransformWarp> TransformSession<W> {
    /// A session on the source frame `rect`, its box on the frame's corners and its reference
    /// point at the centre, in [`TransformMode::Free`] with bicubic interpolation.
    pub fn new(rect: Rect) -> Self {
        Self::with_state(rect, BoxState::from_rect(rect))
    }

    /// A session on `rect` whose box starts at `state`: Content-Aware Move's placed box, a box
    /// reopened after a failed commit.
    pub fn with_state(rect: Rect, state: BoxState) -> Self {
        let mut draft = TransformDraft {
            frame: rect,
            unwarped: None,
            state,
            skew_v: 0.0,
            quarter_turns: 0,
            half_turn_scales: false,
            typed_reading: false,
            flat: None,
            warp: None,
        };
        draft.read_corners();
        Self {
            allow: BoxAllow::default(),
            history: EditHistory::new(&draft),
            rested: draft.clone(),
            changed: false,
            draft,
            mode: TransformMode::Free,
            interpolation: Interpolation::default(),
            before: None,
            kept: None,
            reference_point: false,
            nudge_pause: None,
            last_nudge: None,
            grouped_presets: None,
            revision: 0,
            placement_menu: false,
            paired_quarter_turn_readout: false,
        }
    }

    /// Read a half turn produced by two same-direction quarter-turn presets as both scales
    /// negative at zero degrees. This is for rectangles, which otherwise keep the normal geometric decomposition.
    /// A leaned or distorted box reads its corners with or without it ([`BoxState::corner_reading`]),
    /// except one that keeps a typed skew: that box is read as typed and the pair of quarter turns
    /// reads as for a rectangle.
    /// The hint follows session undo/redo; document geometry and commit results are unchanged.
    pub fn paired_quarter_turn_readout(mut self) -> Self {
        self.paired_quarter_turn_readout = true;
        self
    }

    /// How the box without the running gesture's preview is read ([`applied_state`](Self::applied_state)).
    pub(super) fn reading_at_rest(&self) -> Reading {
        self.before.as_ref().unwrap_or(&self.draft).reading()
    }

    /// How the fields and [`parts`](Self::parts) read the draft: a rectangle's half turn only with the
    /// [paired readout](Self::paired_quarter_turn_readout); a leaned or distorted box reads its corners either way.
    fn shown_reading(&self) -> Reading {
        let mut reading = self.draft.reading();
        reading.half_turn &= self.paired_quarter_turn_readout || !self.draft.state.is_square_cornered();
        reading
    }

    /// The row the bar's fields show and edit.
    pub(super) fn row(&self) -> TransformRow {
        TransformRow { half_turn_scales: self.shown_reading().half_turn, ..self.draft.row() }
    }

    /// The mode the session opens in (Edit › Transform › Rotate opens in Rotate).
    pub fn mode(mut self, mode: TransformMode) -> Self {
        self.mode = mode;
        self
    }

    /// The placement menu in place of the box's mode menu (PhotoCraft opens it for Free Transform on an embedded
    /// placed layer): [`menu`](Self::menu) lists Place and Cancel first and the warp rows, and the
    /// [`TransformOverlay`](super::TransformOverlay) opens it upward from the pointer. Off by default.
    #[must_use]
    pub fn placement_menu(mut self, on: bool) -> Self {
        self.placement_menu = on;
        self
    }

    /// Whether the session shows the [placement menu](Self::placement_menu).
    pub fn has_placement_menu(&self) -> bool {
        self.placement_menu
    }

    /// What the content allows; everything by default.
    pub fn allow(mut self, allow: BoxAllow) -> Self {
        self.allow = allow;
        self
    }

    /// The persisted section the session opens with: its interpolation and whether the reference
    /// point shows.
    pub fn settings(mut self, settings: &TransformSettings, default_interpolation: Interpolation) -> Self {
        self.interpolation = settings.interpolation.unwrap_or(default_interpolation);
        self.reference_point = settings.show_reference_point;
        self
    }

    /// The app's Nudge Bundle Pause, in seconds: arrow nudges each within this of the one before
    /// are one undo step (PhotoCraft `commit.rs:270`, `input/nudge_bundle.rs`). `None` (the
    /// default) makes every nudge its own step. The library reads no preference (LC6).
    pub fn nudge_pause(mut self, seconds: Option<f64>) -> Self {
        self.nudge_pause = seconds;
        self
    }

    /// The source frame: the one the session opened on, or the open warp's own ([`TransformWarp::frame`]).
    pub fn rect(&self) -> Rect {
        self.draft.frame
    }

    /// The box.
    pub fn state(&self) -> &BoxState {
        &self.draft.state
    }

    /// The box without the running gesture's preview. During a drag or field edit it stays
    /// where that gesture began. Otherwise it is the current draft box.
    pub fn applied_state(&self) -> &BoxState {
        &self.before.as_ref().unwrap_or(&self.draft).state
    }

    /// The box's corners, clockwise from the source frame's top left.
    pub fn quad(&self) -> [Point; 4] {
        self.draft.state.quad
    }

    /// The reference point, in document units.
    pub fn pivot(&self) -> Point {
        self.draft.state.pivot
    }

    /// The V skew the fields read the box with, in degrees.
    pub fn skew_v(&self) -> f64 {
        self.draft.skew_v
    }

    /// What the W, H, angle and skew fields read: factors and degrees. A leaned or distorted box reads from its corners
    /// after a drag ([`BoxState::reading_after`]), else as the fields were typed. A box left at a W or H of 0 keeps the
    /// signs and the angle of the open box behind it, also after a move, a turn or a scale.
    pub fn parts(&self) -> Parts {
        self.row().parts(self.draft.frame)
    }

    /// The current mode.
    pub fn current_mode(&self) -> TransformMode {
        self.mode
    }

    /// What the content allows.
    pub fn allows(&self) -> BoxAllow {
        self.allow
    }

    /// The resampling method chosen for the commit.
    pub fn interpolation(&self) -> Interpolation {
        self.interpolation
    }

    /// Whether the reference point shows (Show Reference Point).
    pub fn reference_point(&self) -> bool {
        self.reference_point
    }

    /// [`TransformPhase::Warp`] while the session holds a warp.
    pub fn phase(&self) -> TransformPhase {
        if self.draft.warp.is_some() { TransformPhase::Warp } else { TransformPhase::Box }
    }

    /// The app's warp in the Warp phase.
    pub fn warp(&self) -> Option<&W> {
        self.draft.warp.as_ref()
    }

    /// Whether a gesture (a box drag, a field scrub or typing run) is running: between its Begin
    /// and its Commit or Cancel.
    pub fn dragging(&self) -> bool {
        self.before.is_some()
    }

    /// The map from the source frame to the box: the source frame's corners to the unit square,
    /// then [`Homography::unit_to_quad`] of the box. Carried content (marching ants, S7-select's
    /// `SelectionOverlay::mapped`) follows the box through it. `None` for a degenerate box (three
    /// corners on a line, or the frame empty).
    pub fn homography(&self) -> Option<Homography> {
        // pc: crates/ui-egui/src/tools/transform_tool/draw.rs:113 (`Homography::rect_to_quad` of
        // the unit square, then the box).
        let (w, h) = (self.draft.frame.width(), self.draft.frame.height());
        if !(w.abs() > 1e-9 && h.abs() > 1e-9) {
            return None;
        }
        let unit = Homography::unit_to_quad(self.draft.state.quad)?;
        // The box's map after the frame's affine map onto the unit square.
        let (x0, y0) = (self.draft.frame.x0, self.draft.frame.y0);
        let row = |i: usize| {
            let r = unit.row(i);
            [r[0] / w, r[1] / h, r[2] - r[0] * x0 / w - r[1] * y0 / h]
        };
        let rows = [row(0), row(1), row(2)];
        rows.iter().flatten().all(|v| v.is_finite()).then(|| Homography::from_rows(rows))
    }

    /// The box rules for the current mode and what the content allows, with the settings' scaling
    /// rule and aspect link and the library's rotate step (15° with ⇧, LC3). The overlay uses them
    /// unless the app passes its own.
    pub fn box_rules(&self, settings: &TransformSettings) -> BoxRules {
        // new: one place maps the session and the settings to `BoxRules` (the PhotoCraft port maps
        // its preferences in its own `transform_tool/pointer.rs`).
        BoxRules::in_mode(self.mode).with_scale(settings.scale_rule()).with_aspect_linked(settings.aspect_linked).with_allow(self.allow)
    }

    /// Whether committing now would change nothing. In the Box phase: the box on the frame's
    /// corners. In the Warp phase the warp holds the box, so the warp alone decides: an
    /// [identity](TransformWarp::is_identity) warp changes nothing wherever the box was moved
    /// before. Mode and interpolation alone change nothing.
    pub fn is_untouched(&self) -> bool {
        // pc: crates/ui-egui/src/tools/transform_tool/commit.rs:65 (warp identity), :70 (box on
        // the frame's corners).
        match &self.draft.warp {
            Some(warp) => warp.is_identity(),
            None => self.draft.state.quad == BoxState::from_rect(self.draft.frame).quad,
        }
    }

    /// What a commit applies; `None` when [untouched](Self::is_untouched).
    pub fn result(&self) -> Option<TransformResult<W>> {
        // pc: crates/ui-egui/src/tools/transform_tool/commit.rs:63.
        if self.is_untouched() {
            return None;
        }
        Some(TransformResult { rect: self.draft.frame, state: self.draft.state, interpolation: self.interpolation, warp: self.draft.warp.clone() })
    }

    /// Applies one edit; `now` is the pass's input time in seconds (the nudge pause reads it).
    ///
    /// - `Box` and `Fields`: Begin takes the draft as `before`, Update and Commit set the box (and
    ///   the V skew from a field row), Cancel puts `before` back. A Set is an arrow nudge or a
    ///   typed field: it sets the box and, for a nudge, notes `now` as the latest nudge.
    /// - `Mode`, `Interpolation`: set them; `ReferencePoint` sets the view state; `Pivot` moves the
    ///   reference point to [`BoxState::point_at`].
    /// - `Preset`: [`TransformPreset::scale_and_turn`] about the reference point
    ///   ([`BoxState::scaled_about_pivot`], [`BoxState::turned_about_pivot`]); refused in the Warp
    ///   phase, as PhotoCraft refuses it ("Commit or cancel the transform first").
    /// - `WarpRequested` in the Box phase answers [`TransformRequest::NeedWarp`] with the current
    ///   box; `Warp(w)` stores the warp (entering the Warp phase); `LeaveWarp` drops it.
    /// - While a gesture runs, `Preset`, `Pivot` and a reference point picked in the fields are kept: a later Update or
    ///   Commit sets the gesture's value under them, and the Cancel takes back only what the gesture did. `Warp(w)` ends
    ///   the gesture and keeps the box as it is.
    ///
    /// Ending the session is [`commit`](Self::commit) or [`discard`](Self::discard), which the app
    /// calls after the pass's edits when a widget reported `apply` or `discard`.
    pub fn apply(&mut self, edit: TransformEdit<W>, now: f64) -> Option<TransformRequest<W>> {
        // pc: crates/ui-egui/src/tools/transform_tool/commit.rs:352 (`intercept`: presets, warp
        // refusal), :13 (`commit`); begin.rs:736 (`leave_warp`).
        if self.grouped_presets.take().is_some() {
            self.record_rest();
        }
        let nudge = matches!(&edit, TransformEdit::Box(EditEvent::Set { .. }));
        self.changed |= !matches!(
            edit,
            TransformEdit::Mode(_) | TransformEdit::Interpolation(_) | TransformEdit::ReferencePoint(_) | TransformEdit::WarpRequested
        );
        if !nudge {
            // Whatever comes after a run of nudges ends the run: the nudges are their own step.
            self.end_nudges();
        }
        match edit {
            TransformEdit::Box(event) => {
                // Read against the box the drag began on, so the fields do not depend on the way the pointer took.
                // The value of a drag is without the edits kept since; a nudge starts from the box that has them.
                let start = self.kept.as_ref().filter(|_| !nudge).map(|kept| &kept.start);
                let from = start.or(self.before.as_ref()).unwrap_or(&self.draft);
                let (before, held) = (from.state, from.reading());
                self.gesture(event, now, nudge, |draft, state| {
                    draft.state = *state;
                    draft.quarter_turns = 0;
                    draft.set_reading(state.reading_after(&before, held, draft.frame));
                });
            }
            TransformEdit::Fields(event) => self.apply_fields(*event, now),
            TransformEdit::Mode(mode) => self.mode = mode,
            TransformEdit::Preset(preset) => self.apply_kept(KeptEdit::Preset(preset)),
            TransformEdit::Interpolation(interpolation) => self.interpolation = interpolation,
            TransformEdit::ReferencePoint(show) => self.reference_point = show,
            TransformEdit::Pivot(anchor) => self.apply_kept(KeptEdit::Pivot(anchor)),
            TransformEdit::WarpRequested => {
                if self.allow.warp && self.draft.warp.is_none() {
                    return Some(TransformRequest::NeedWarp { rect: self.draft.frame, state: self.draft.state });
                }
            }
            TransformEdit::Warp(warp) => {
                self.draft.quarter_turns = 0;
                // The fields read the box again once the warp is left; a rectangle's half turn does not outlast it.
                self.draft.half_turn_scales &= !self.draft.state.is_square_cornered();
                self.revision += u64::from(self.draft.warp.is_none());
                // The warp lies on the box as it is now, so a gesture on the box ends here and its cancel takes nothing back.
                self.before = None;
                self.kept = None;
                if self.draft.warp.is_none()
                    && let Some(frame) = warp.frame()
                {
                    self.draft.unwarped = Some((self.draft.frame, self.draft.state, self.draft.reading()));
                    self.draft.frame = frame;
                    self.draft.state = BoxState::from_rect(frame);
                    self.draft.set_reading(Reading::default());
                }
                self.draft.warp = Some(warp);
            }
            TransformEdit::LeaveWarp => {
                self.draft.quarter_turns = 0;
                self.revision += u64::from(self.draft.warp.is_some());
                if let Some((frame, state, reading)) = self.draft.unwarped.take() {
                    self.draft.frame = frame;
                    self.draft.state = state;
                    self.draft.set_reading(reading);
                }
                self.draft.warp = None;
            }
        }
        None
    }

    /// Applies a typed or scrubbed number or a reference point pick from the fields.
    /// A reference point pick uses the current box if its corners differ from the field row's corners.
    fn apply_fields(&mut self, event: EditEvent<TransformRow>, now: f64) {
        if let EditEvent::Set { after, .. } = &event
            && let Some(anchor) = self.picked_reference(&event)
        {
            if after.state.quad != self.draft.state.quad {
                self.apply_kept(KeptEdit::Pivot(anchor));
                return;
            }
            self.keep(KeptEdit::Pivot(anchor));
        }
        self.gesture(event, now, false, |draft, row| {
            if draft.state != row.state || draft.skew_v != row.skew_v {
                draft.quarter_turns = 0;
            }
            draft.state = row.state;
            draft.set_reading(Reading::new(row.skew_v, row.half_turn_scales).as_typed(row.typed));
            draft.flat = row.flat;
        });
    }

    /// Returns the anchor picked by a Set that keeps the corners of its starting row and changes its reference anchor.
    /// The current row supplies the starting row when the event has a mixed value.
    /// While a warp is open, the fields cannot pick a reference anchor.
    fn picked_reference(&self, event: &EditEvent<TransformRow>) -> Option<Anchor9> {
        if self.draft.warp.is_none()
            && let EditEvent::Set { before, after, .. } = event
        {
            let start = before.same().copied().unwrap_or_else(|| self.row());
            if after.state.quad == start.state.quad {
                return after.reference().filter(|&anchor| Some(anchor) != start.reference());
            }
        }
        None
    }

    /// Applies a rotate or flip preset as part of one undo step for consecutive calls, even across
    /// idle passes. An ordinary [`apply`](Self::apply), Undo or Redo ends the run. The pending
    /// change is immediately available to Undo. Use ordinary `TransformEdit::Preset` for presets
    /// that should settle into their own steps. Ignored during a gesture or in the Warp phase.
    pub fn apply_grouped_preset(&mut self, preset: TransformPreset) {
        if self.dragging() {
            return;
        }
        let Some(state) = self.draft.preset_state(preset).filter(|state| *state != self.draft.state) else { return };
        if self.grouped_presets.is_none() {
            self.last_nudge = None;
            self.record_rest();
        }
        let run = self.grouped_presets.unwrap_or(PresetRun::Rotations(0)).with(preset);
        self.grouped_presets = Some(run);
        let (before, held) = (self.draft.state, self.draft.reading());
        // A full turn restores the exact resting box without comparing rounded corners.
        // Runs with a flip keep their existing roundoff allowance.
        self.draft.state = match run {
            PresetRun::Rotations(0) => self.rested.state,
            PresetRun::IncludesFlip if same_preset_box(&state, &self.rested.state) => self.rested.state,
            _ => state,
        };
        if matches!(run, PresetRun::Rotations(0)) {
            // Back at the resting box: its readout too, so the run leaves no change behind.
            self.draft.quarter_turns = self.rested.quarter_turns;
            self.draft.set_reading(self.rested.reading());
        } else {
            self.draft.note_preset_readout(preset, &before, held, self.paired_quarter_turn_readout);
            if self.draft.state == self.rested.state {
                // Two flips: rounding in the reading is no change either.
                self.draft.set_reading(self.rested.reading());
            }
        }
        self.changed = self.draft != self.rested;
        self.revision += 1;
    }

    /// Makes `edit` to the draft, and keeps it while a gesture runs ([`keep`](Self::keep)).
    fn apply_kept(&mut self, edit: KeptEdit) {
        self.keep(edit);
        edit.apply(&mut self.draft, self.paired_quarter_turn_readout);
    }

    /// While a gesture runs, makes `edit` to the draft that its cancel puts back and records it for the gesture's later
    /// values ([`set_gesture_value`](Self::set_gesture_value)). The draft itself stays as it is.
    fn keep(&mut self, edit: KeptEdit) {
        if let Some(before) = &mut self.before {
            let kept = self.kept.get_or_insert_with(|| KeptEdits { start: before.clone(), gesture: self.draft.clone(), edits: Vec::new() });
            kept.edits.push(edit);
            edit.apply(before, self.paired_quarter_turn_readout);
        }
    }

    /// Sets a value of the running gesture. It is made from the box that the gesture began on, so the edits kept since
    /// are made to it again.
    fn set_gesture_value<T>(&mut self, value: &T, set: impl Fn(&mut TransformDraft<W>, &T)) {
        let paired = self.paired_quarter_turn_readout;
        if let Some(kept) = &mut self.kept {
            set(&mut kept.gesture, value);
            self.draft = kept.gesture.clone();
            for edit in &kept.edits {
                edit.apply(&mut self.draft, paired);
            }
        } else {
            set(&mut self.draft, value);
        }
    }

    /// Enter, a click outside, a double click inside or the bar's ✓: ends any running gesture and
    /// answers [`TransformRequest::Apply`] with [`result`](Self::result), or
    /// [`TransformRequest::CloseUntouched`] when the session is [untouched](Self::is_untouched).
    /// The app closes the session.
    pub fn commit(&mut self) -> TransformRequest<W> {
        // pc: crates/ui-egui/src/tools/transform_tool/commit.rs:13 (`commit`).
        self.before = None;
        self.kept = None;
        self.result().map_or(TransformRequest::CloseUntouched, TransformRequest::Apply)
    }

    /// Esc with no drag running or the bar's ⊘: puts back the draft a running gesture began on and
    /// answers [`TransformRequest::Discard`]. The app closes the session.
    pub fn discard(&mut self) -> TransformRequest<W> {
        self.kept = None;
        if let Some(before) = self.before.take() {
            self.draft = before;
        }
        TransformRequest::Discard
    }

    /// Records an undo step when the draft has come to rest changed. Call once per pass after the
    /// edits, with `busy` true while the app has a pointer button down, a text field focused or a
    /// warp drag running (PhotoCraft `commit.rs:258`). The session adds its own gesture and the
    /// nudge pause: within [`nudge_pause`](Self::nudge_pause) seconds of the latest nudge it is
    /// still busy, so a run of nudges is one step. A grouped preset run stays open during quiet
    /// passes until an ordinary edit, Undo or Redo ends it.
    pub fn settle(&mut self, now: f64, busy: bool) {
        // pc: crates/ui-egui/src/tools/transform_tool/commit.rs:258 (`track_steps`), :270
        // (`nudge`).
        let nudging = match (self.last_nudge, self.nudge_pause) {
            (Some(at), Some(pause)) => now - at < pause,
            _ => false,
        };
        if !nudging {
            self.last_nudge = None;
        }
        if !(busy || self.dragging() || nudging || self.grouped_presets.is_some()) {
            self.record_rest();
        }
    }

    /// Edit › Undo while the session is open (the app routes it here; the session reads no undo
    /// key): steps back one undo step: the box, the V skew and the warp together. The mode, the
    /// interpolation and the reference point stay. False while a gesture runs (the app cancels it
    /// with `UndoDuringGesture` before it routes Undo) or with nothing to undo.
    pub fn undo(&mut self) -> bool {
        // pc: crates/ui-egui/src/tools/transform_tool/commit.rs:376 (`step`).
        self.step(Step::Undo)
    }

    /// Steps forward one undone step; false while a gesture runs or with nothing to redo.
    pub fn redo(&mut self) -> bool {
        // pc: crates/ui-egui/src/tools/transform_tool/commit.rs:376.
        self.step(Step::Redo)
    }

    /// Moves whenever what [`can_undo`](Self::can_undo), [`can_redo`](Self::can_redo) or whether a
    /// [`warp`](Self::warp) is open report may change: an undo step recorded or taken, a grouped
    /// preset applied, the Warp phase opened or closed. A new session starts at 0, where nothing can
    /// be undone or redone and no warp is open, so an app keys what it shows of those on this number.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether [`undo`](Self::undo) has a step to take back.
    pub fn can_undo(&self) -> bool {
        (self.grouped_presets.is_some() && self.changed) || self.history.can_undo()
    }

    /// Whether [`redo`](Self::redo) has a step to replay.
    pub fn can_redo(&self) -> bool {
        !(self.grouped_presets.is_some() && self.changed) && self.history.can_redo()
    }

    /// The box's right-click menu, as measured in the reference application (photocraft#16728), a separator between
    /// the groups: Free Transform / Scale, Rotate, Skew, Distort, Perspective / Warp, Split Warp Horizontally, Split
    /// Warp Vertically, Split Warp Crosswise, Remove Warp Split / Convert Warp Anchor Point / Toggle Guides / Rotate
    /// Object / Rotate 180°, Rotate 90° Clockwise, Rotate 90° Counter Clockwise / Flip Horizontal, Flip Vertical. No row
    /// is ever checked. Modes the content refuses (Distort, Perspective under `allow.distort == false`), Warp when the
    /// content refuses it (`allow.warp == false`) and every preset in the Warp phase are disabled; the warp rows follow
    /// `warp_rows`, and Rotate Object is always disabled. Puppet Warp and Content-Aware Scale rows
    /// are the app's to add, in their own group before Rotate Object, with
    /// [`TransformOverlay::menu_rows`](super::TransformOverlay::menu_rows).
    ///
    /// With the [placement menu](Self::placement_menu) on, the list follows the placement order instead: Place and
    /// Cancel first, no Free Transform row.
    pub fn menu(&self, words: &TransformMenuWords) -> Vec<Entry<TransformChoice>> {
        if self.placement_menu {
            return self.placement_entries(words);
        }
        let allow = self.allow;
        let mode = |label: &Label, mode: TransformMode, allowed: bool| Entry::new(TransformChoice::Mode(mode), label.clone()).enabled(allowed);
        let mut entries = vec![
            mode(&words.free_transform, TransformMode::Free, true),
            Entry::separator(),
            mode(&words.scale, TransformMode::Scale, true),
            mode(&words.rotate, TransformMode::Rotate, allow.rotate),
            mode(&words.skew, TransformMode::Skew, allow.skew),
            mode(&words.distort, TransformMode::Distort, allow.distort),
            mode(&words.perspective, TransformMode::Perspective, allow.distort),
            Entry::separator(),
        ];
        entries.extend(self.warp_rows(words));
        entries.push(Entry::separator());
        entries.push(Self::rotate_object(words));
        let [rotate_180, rotate_cw, rotate_ccw, flip_h, flip_v] = self.preset_rows(words);
        entries.extend([Entry::separator(), rotate_180, rotate_cw, rotate_ccw, Entry::separator(), flip_h, flip_v]);
        entries
    }

    /// The placement menu, separators between the groups: Place, Cancel / Scale, Rotate, Skew, Perspective, Distort /
    /// Rotate Object / the three rotations / Warp, the three warp splits, Remove Warp Split / Convert Warp Anchor Point /
    /// Toggle Guides / the two flips. No Free Transform row and, as in [`menu`](Self::menu), no checked row. Place and
    /// Cancel are always enabled; the modes, Warp, the warp rows and the presets follow [`menu`](Self::menu)'s rules.
    fn placement_entries(&self, words: &TransformMenuWords) -> Vec<Entry<TransformChoice>> {
        let allow = self.allow;
        let mode = |label: &Label, mode: TransformMode, allowed: bool| Entry::new(TransformChoice::Mode(mode), label.clone()).enabled(allowed);
        let row = |label: &Label, choice: TransformChoice| Entry::new(choice, label.clone());
        let [rotate_180, rotate_cw, rotate_ccw, flip_h, flip_v] = self.preset_rows(words);
        let mut entries = vec![
            row(&words.place, TransformChoice::Place),
            row(&words.cancel, TransformChoice::Cancel),
            Entry::separator(),
            mode(&words.scale, TransformMode::Scale, true),
            mode(&words.rotate, TransformMode::Rotate, allow.rotate),
            mode(&words.skew, TransformMode::Skew, allow.skew),
            mode(&words.perspective, TransformMode::Perspective, allow.distort),
            mode(&words.distort, TransformMode::Distort, allow.distort),
            Entry::separator(),
            Self::rotate_object(words),
            Entry::separator(),
            rotate_180,
            rotate_cw,
            rotate_ccw,
            Entry::separator(),
        ];
        entries.extend(self.warp_rows(words));
        entries.extend([Entry::separator(), flip_h, flip_v]);
        entries
    }

    /// Both menus' warp groups: Warp, the three warp splits, Remove Warp Split / Convert Warp Anchor Point / Toggle
    /// Guides, with separators between them. Warp is disabled when the content refuses it. The warp splits and Toggle
    /// Guides are enabled only in the Warp phase, where the app handles their picks; Remove Warp Split and Convert Warp
    /// Anchor Point are always disabled.
    fn warp_rows(&self, words: &TransformMenuWords) -> [Entry<TransformChoice>; 9] {
        let warping = self.phase() == TransformPhase::Warp;
        let row = |label: &Label, choice: TransformChoice, enabled: bool| Entry::new(choice, label.clone()).enabled(enabled);
        [
            row(&words.warp, TransformChoice::Warp, self.allow.warp),
            row(&words.split_warp_horizontally, TransformChoice::SplitWarpHorizontally, warping),
            row(&words.split_warp_vertically, TransformChoice::SplitWarpVertically, warping),
            row(&words.split_warp_crosswise, TransformChoice::SplitWarpCrosswise, warping),
            row(&words.remove_warp_split, TransformChoice::RemoveWarpSplit, false),
            Entry::separator(),
            row(&words.convert_warp_anchor_point, TransformChoice::ConvertWarpAnchorPoint, false),
            Entry::separator(),
            row(&words.toggle_guides, TransformChoice::ToggleGuides, warping),
        ]
    }

    /// Rotate Object, always disabled: the reference application greyed it in every state measured.
    fn rotate_object(words: &TransformMenuWords) -> Entry<TransformChoice> {
        Entry::new(TransformChoice::RotateObject, words.rotate_object.clone()).enabled(false)
    }

    /// Rotate 180°, Rotate 90° Clockwise, Rotate 90° Counter Clockwise, Flip Horizontal, Flip Vertical, each disabled
    /// in the Warp phase.
    fn preset_rows(&self, words: &TransformMenuWords) -> [Entry<TransformChoice>; 5] {
        let warping = self.phase() == TransformPhase::Warp;
        let preset = |label: &Label, preset: TransformPreset| Entry::new(TransformChoice::Preset(preset), label.clone()).enabled(!warping);
        [
            preset(&words.rotate_180, TransformPreset::Rotate180),
            preset(&words.rotate_90_clockwise, TransformPreset::Rotate90Clockwise),
            preset(&words.rotate_90_counter_clockwise, TransformPreset::Rotate90CounterClockwise),
            preset(&words.flip_horizontal, TransformPreset::FlipHorizontal),
            preset(&words.flip_vertical, TransformPreset::FlipVertical),
        ]
    }

    /// Ends a run of nudges: records them as their own step before the next edit.
    fn end_nudges(&mut self) {
        if self.last_nudge.take().is_some() && !self.dragging() {
            self.record_rest();
        }
    }

    /// Records an undo step when the draft has come to rest changed.
    fn record_rest(&mut self) {
        if !std::mem::take(&mut self.changed) {
            return;
        }
        if self.draft.warp.is_none() {
            // As the fields report it, so that an edit of theirs that changes nothing leaves the draft as it is.
            self.draft.flat = self.row().carried_flat_box(self.draft.frame);
        }
        let step = EditEvent::set(Mixed::Same(self.rested.clone()), self.draft.clone(), Arc::from(""), None);
        self.history.record(&step);
        self.rested = self.draft.clone();
        self.revision += 1;
    }

    /// One box or field event. A Begin takes the draft as `before`; a Set outside a gesture is a
    /// typed field or, with `nudge`, an arrow nudge. Edits to the box are ignored in the Warp
    /// phase, where the mesh is the box (PhotoCraft refuses nudges there).
    fn gesture<T>(&mut self, event: EditEvent<T>, now: f64, nudge: bool, set: impl Fn(&mut TransformDraft<W>, &T)) {
        if self.draft.warp.is_some() {
            return;
        }
        match event {
            EditEvent::Begin { .. } => {
                self.before = Some(self.draft.clone());
                self.kept = None;
            }
            EditEvent::Update { value, .. } => self.set_gesture_value(&value, set),
            EditEvent::Commit { after, .. } => {
                self.set_gesture_value(&after, set);
                self.before = None;
                self.kept = None;
            }
            EditEvent::Cancel { before, reason, .. } => {
                self.kept = None;
                // A draft that the app changed during the gesture stays as it is. An Undo or a Redo steps the draft only
                // after the cancel, so it starts from the draft before the gesture.
                let moved = before.is_none() && reason == CancelReason::HostChanged;
                if let Some(before) = self.before.take().filter(|_| !moved) {
                    self.draft = before;
                }
            }
            EditEvent::Set { after, .. } => {
                set(&mut self.draft, &after);
                if nudge {
                    self.last_nudge = Some(now);
                }
            }
            _ => {}
        }
    }

    /// Undo or redo one step; refused while a gesture runs. A change not yet at rest (a run of nudges inside the
    /// nudge pause) becomes its own step first, so Undo takes it back and Redo finds nothing after it.
    fn step(&mut self, step: Step) -> bool {
        // pc: crates/ui-egui/src/tools/transform_tool/commit.rs:441 (`step` settles before it pops).
        if self.dragging() {
            return false;
        }
        self.grouped_presets = None;
        self.last_nudge = None;
        self.record_rest();
        let moved = self.history.step(&mut self.draft, step);
        self.rested = self.draft.clone();
        self.changed = false;
        self.revision += u64::from(moved);
        moved
    }
}
