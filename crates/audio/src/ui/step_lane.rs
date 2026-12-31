//! A row of steps: toggles or bars, grouped in beats and bars.

use std::ops::RangeInclusive;
use std::sync::Arc;

use craft_behavior::nav::{LARGE_STEPS, NavShape, STEP_SHARE, StepResult, ValueAxes, ValueSteps, step_value};
use craft_behavior::{
    AccessAction, CancelReason, EditEvent, GestureId, Granularity, Metrics, Mixed, NavMove, PartKey, PartRef, PointerButton, PressPhase, Roving,
    Sense, lead_step,
};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::variant::Tone;
use craft_theme::{Flags, Opacity, over};
use craft_ui::contract::{
    Access, Common, Component, Cx, Focus as _, Input, MeasureCx, Name, NoValue, Numeric, Outcome, PaintUi, PartsCx, Pointer as _, Props,
    Remember as _, Role, SetPosition, WordSetCx as _,
};
use craft_ui::primitives::{PaintShape, StrokeWidth};
use craft_ui::runtime::edit::next_gesture_id;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{ActivateKeys, KeepKeys, KeyUse};
use craft_ui::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, UiTokens};
use egui::{CornerRadius, Pos2, Rect, Response, Vec2, pos2, vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// A step of the lane: `STEP.at(n)`, `n` from 0, so its automation key is `<key>.step<n>`.
const STEP: PartKey = PartKey::new("step");

/// The share of the value range one Up or Down moves a focused bar.
const KEY_STEPS: f64 = 10.0;

const RESET: Chord = Chord::new(Mods::NONE, Key::Delete);

struct BarControls<'a> {
    intervals: Option<usize>,
    rest: f64,
    reading: &'a dyn Fn(f64) -> String,
}

impl BarControls<'_> {
    fn steps(&self, value: f64, lo: f64, hi: f64) -> ValueSteps {
        if let Some(intervals) = self.intervals {
            let unit = (hi - lo) / intervals.max(1) as f64;
            ValueSteps::new(value, lo, hi, unit, unit).fine(unit)
        } else {
            let small = (hi - lo) * STEP_SHARE;
            ValueSteps::new(value, lo, hi, small, small * LARGE_STEPS)
        }
    }
}

craft_ui::words! {
    /// The words of the step lane.
    pub struct StepLaneWords {
        /// A step's place in the lane, after the lane's name: `{n}` counts from 1.
        step: template "stepLane.step" = "step {n}";
        /// A step's name in a lane without a name of its own, inside a group that names what the steps belong to:
        /// `{n}` counts from 1.
        step_alone: template "stepLane.stepAlone" = "Step {n}";
        /// The tooltip of a step of a toggle lane: what a press on it does.
        toggle_hint: "stepLane.toggleHint" = "Click or drag to turn steps on; right-click or right-drag to turn them off";
        /// The tooltip of a step of a bar lane: what a press on it does.
        bar_hint: "stepLane.barHint" = "Click or drag across the bars to set their values";
    }
}

/// The style of a step lane. The colours come from existing tokens: a step at rest is a control's fill, a lit step and a
/// bar the accent, and every second beat lays the striped-list shade over both.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct StepLaneStyle {
    /// The least size. The steps fill the whole rect: padding only makes the lane larger, and `gap` spaces them.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// A step's least width: a small icon's side.
    pub step_width: f32,
    /// The room between two steps.
    pub gap: f32,
    /// The lane's height where the host gives it no more: a control's.
    pub height: f32,
    /// A step at rest, and the ground of a bar.
    pub off: StyleColor,
    /// A lit step and a bar. The app's two lit shades, `STEP_A_ON` and `STEP_B_ON`, are this accent without and with
    /// `stripe`, so every theme gives them.
    pub on: StyleColor,
    /// A lit step of the inset face, and the cap of a bar in a graph's well: `accent.fill`.
    pub lit: StyleColor,
    /// The stroke across a lit step of the inset face, so its on state is not the colour alone: `text.on_accent_fill`.
    pub mark: StyleColor,
    /// The ground of an unlit inset step on alternate beats.
    pub alternate: StyleColor,
    /// The edge of a step of the inset face.
    pub inset_edge: StyleColor,
    /// Laid over the steps of every second beat of a bar.
    pub stripe: StyleColor,
    /// Laid over the step under the pointer.
    pub hover: StyleColor,
    /// Laid over the step a press is on.
    pub pressed: StyleColor,
    /// A step's edge, so a step at rest reads apart from the surface under the lane.
    pub edge: StyleColor,
    /// The centre line of a signed bar.
    pub centre: StyleColor,
    /// A step's corners.
    pub radius: CornerRadius,
}

/// One row of steps, each beat a shaded group alternating within the bar, each bar restarting the shade. Each step is a
/// focusable part with automation key `<key>.step<n>` (`n` from 0) and access name `<label>, step <n + 1>`: a switch
/// for a `Toggles` lane, a slider for a `Values` lane. A lane with an empty label, inside a labelled group that names
/// what its steps belong to (a rack row, `Row::label`), names its steps `Step <n + 1>` alone.
///
/// - A press is one gesture: `Begin` on the press with the step under it, one `Update` per pass with the steps the
///   pointer's movement of that pass crossed and changed, `Commit` on the release, and `Cancel` (Escape, a lost window)
///   with the values the press began from. A primary press switches steps on, a secondary press switches them off; a
///   bar takes the primary press only, its value from where the pointer crossed the bar's centre. A pass that runs again
///   in a frame has no movement of its own and reports nothing.
/// - Space switches the focused toggle step; Up and Down move the focused bar by a tenth of the value range. Each key is
///   one `Set` of its own.
/// - The steps are members of the 2-D roving group of the body the lane is shown in, so Up and Down reach the same step
///   of the next lane; alone the lane is its own group. Ctrl+Left and Ctrl+Right (Cmd on macOS) move one beat.
/// - The lane keeps its steps in time order under a right-to-left interface.
/// - A long lane in a scroll area declares, describes and paints only the steps in view and, while it holds focus, the
///   focused step and the steps its keys move to (a step and a beat either way, the first and the last), as production
///   lays out only the cells in sight and the one with the keyboard. Keys and places stay by the step's own index.
#[must_use = "show the lane"]
#[derive(Component, Props)]
pub struct StepLane<'a> {
    #[common]
    common: Common,
    steps: StepCells<'a>,
    controls: Option<BarControls<'a>>,
    /// How the steps group into beats and bars.
    #[prop]
    beats: BeatGroups,
    /// How a step looks.
    #[prop]
    face: StepFace,
    /// Show a graph editor's tall recessed wells, with a bright cap on each bar.
    #[style_key]
    #[prop(flag)]
    graph_wells: bool,
    /// The range a bar step's value runs over.
    #[prop]
    value_range: RangeInclusive<f64>,
    /// The edit of this pass.
    edit: Option<EditEvent<StepEdit>>,
    /// The values a running press has given its steps, which the host shows from the next pass: paint shows them now.
    live: Vec<(usize, StepValue)>,
    /// The steps `parts` declared this pass, ascending: those in view and the focus's key targets. Access reads them.
    kept: Vec<usize>,
}

impl<'a> StepLane<'a> {
    /// Height of a graph editor in controls, for a host sizing a panel around the lane.
    pub const GRAPH_ROWS: f32 = 3.0;

    /// A lane named `label` of `steps`.
    pub fn new(label: impl Into<Label>, steps: StepCells<'a>) -> Self {
        StepLane {
            common: Common::new(),
            steps,
            beats: BeatGroups::new(4, 16),
            face: StepFace::default(),
            graph_wells: false,
            controls: None,
            value_range: 0.0..=1.0,
            edit: None,
            live: Vec::new(),
            kept: Vec::new(),
        }
        .label(label)
        .ltr_axis()
    }

    /// Give a short value lane a separate slider stop for each populated bar. Tab reaches every bar, even across
    /// gaps outside the scroll area, so this mode declares all its steps. Empty columns still take a pointer sweep.
    /// The arrows move by one of `intervals` divisions of the range, or by a percent for a continuous value (Shift
    /// for fine adjustment and Ctrl, Cmd on macOS, for coarse). Delete restores `rest`. The accessible value includes
    /// the host's units through `reading`. A toggle lane keeps its usual keys.
    pub fn bar_controls(mut self, intervals: Option<usize>, rest: f64, reading: &'a dyn Fn(f64) -> String) -> Self {
        if self.bars().is_some() {
            self.controls = Some(BarControls { intervals, rest, reading });
        }
        self
    }

    /// The number of steps.
    fn len(&self) -> usize {
        match self.steps {
            StepCells::Toggles(steps) => steps.len(),
            StepCells::Values(steps) => steps.len(),
        }
    }

    /// Whether the steps are bars, and then whether they stand on the centre line. A `Toggles` lane is lit steps
    /// whatever its face; a `Values` lane is bars, from the centre line with `StepFace::SignedBars`.
    fn bars(&self) -> Option<bool> {
        match self.steps {
            StepCells::Toggles(_) => None,
            StepCells::Values(_) => Some(self.face == StepFace::SignedBars),
        }
    }

    /// The value range, read as 0 to 1 when it is empty or not finite.
    fn range(&self) -> (f64, f64) {
        let (lo, hi) = (*self.value_range.start(), *self.value_range.end());
        if lo.is_finite() && hi.is_finite() && lo <= hi { (lo, hi) } else { (0.0, 1.0) }
    }

    /// Step `n`'s value as the host gives it; `None` past the end and for a step with no bar.
    fn given(&self, n: usize) -> Option<StepValue> {
        match self.steps {
            StepCells::Toggles(steps) => steps.get(n).map(|on| StepValue::On(*on)),
            StepCells::Values(steps) => steps.get(n).copied().flatten().map(StepValue::Value),
        }
    }

    /// Step `n`'s value as shown: what a running press gave it, else the host's.
    fn shown(&self, n: usize) -> Option<StepValue> {
        self.live.iter().find(|(step, _)| *step == n).map(|(_, value)| *value).or_else(|| self.given(n))
    }

    /// The value of a bar at height `y` of a step `rect`: the bottom is the range's start, the top its end.
    fn value_at(&self, rect: Rect, y: f32) -> f64 {
        let (lo, hi) = self.range();
        let share = if rect.height() > 0.0 { f64::from(((rect.bottom() - y) / rect.height()).clamp(0.0, 1.0)) } else { 0.0 };
        lo + share * (hi - lo)
    }

    /// The share of the range `value` stands at, 0 to 1.
    fn share_of(&self, value: f64) -> f32 {
        let (lo, hi) = self.range();
        if hi > lo { ((value.clamp(lo, hi) - lo) / (hi - lo)) as f32 } else { 0.0 }
    }

    /// The value a press of `erase` wants step `n` at, with the pointer at `y` on it; `None` for a step it leaves alone
    /// (a bar with no value, or no step).
    fn wanted(&self, n: usize, erase: bool, y: f32, layout: &Cells) -> Option<StepValue> {
        match self.given(n)? {
            StepValue::On(_) => Some(StepValue::On(!erase)),
            StepValue::Value(_) => Some(StepValue::Value(self.value_at(layout.rect(n), y))),
        }
    }

    /// The press's phases into the gesture: what the pointer did on the lane this pass.
    fn read_press(&mut self, cx: &mut Cx<'_, Self>, layout: &Cells) {
        let phase = cx.press().phase;
        let writable = cx.resolved.enabled && !cx.resolved.read_only;
        let label: Arc<str> = Arc::from(cx.resolved.label);
        let running = cx.press_slot::<Sweep>().clone();
        match (phase, running) {
            // `Down` is reported once per press, so a pass that runs again starts no second gesture.
            (PressPhase::Down { start, .. }, None) if writable => {
                let erase = match (start.button, self.bars()) {
                    (PointerButton::Primary, _) => false,
                    (PointerButton::Secondary, None) => true,
                    // A bar takes the primary press only; other buttons are no step's.
                    _ => return,
                };
                let id = next_gesture_id(&cx.response.ctx);
                let mut sweep = Sweep { id, erase, ..Sweep::default() };
                if let Some(n) = layout.at(start.origin.x) {
                    self.sweep_cell(&mut sweep, n, start.origin.y, layout);
                }
                self.edit = Some(EditEvent::begin(id, Mixed::Same(StepEdit { changed: sweep.before.clone() }), label, None));
                self.live = sweep.now.clone();
                *cx.press_slot::<Sweep>() = Some(sweep);
            }
            (PressPhase::DragStart { start, pos, .. }, Some(sweep)) => self.follow(cx, sweep, start.origin, pos, layout),
            // A pass that runs again within a frame reads no movement of its own: `delta` is zero and nothing changes.
            (PressPhase::Drag { pos, delta, .. }, Some(sweep)) if delta != Vec2::ZERO => self.follow(cx, sweep, pos - delta, pos, layout),
            (PressPhase::Drag { .. }, Some(sweep)) => self.live = sweep.now,
            (PressPhase::Release { .. }, Some(sweep)) => {
                *cx.press_slot::<Sweep>() = None;
                self.edit = Some(if sweep.now.is_empty() {
                    // The press changed no step: there is nothing to undo.
                    EditEvent::cancel(sweep.id, CancelReason::Unchanged, None)
                } else {
                    EditEvent::commit(sweep.id, Mixed::Same(StepEdit { changed: sweep.before }), StepEdit { changed: sweep.now.clone() })
                });
                self.live = sweep.now;
            }
            (PressPhase::Cancel { reason, .. }, Some(sweep)) => {
                *cx.press_slot::<Sweep>() = None;
                self.edit = Some(EditEvent::cancel(sweep.id, reason.into(), Some(Mixed::Same(StepEdit { changed: sweep.before }))));
            }
            (_, Some(sweep)) => self.live = sweep.now,
            _ => {}
        }
    }

    /// The pointer moved from `from` to `to` with the press `sweep` running: every step the movement crossed takes the
    /// press's value, and the steps that changed are this pass's `Update`.
    fn follow(&mut self, cx: &mut Cx<'_, Self>, mut sweep: Sweep, from: Pos2, to: Pos2, layout: &Cells) {
        for n in 0..self.len() {
            let rect = layout.rect(n);
            let y = match self.bars() {
                None => Rect::from_two_pos(from, to).intersects(rect).then_some(to.y),
                Some(_) => crossing(from, to, rect),
            };
            if let Some(y) = y {
                self.sweep_cell(&mut sweep, n, y, layout);
            }
        }
        let owed = std::mem::take(&mut sweep.owed);
        if !owed.is_empty() {
            self.edit = Some(EditEvent::update(sweep.id, StepEdit { changed: owed }));
        }
        self.live = sweep.now.clone();
        *cx.press_slot::<Sweep>() = Some(sweep);
    }

    /// Gives step `n` the value `sweep` wants for it at `y`, when that changes it.
    fn sweep_cell(&self, sweep: &mut Sweep, n: usize, y: f32, layout: &Cells) {
        let Some(wanted) = self.wanted(n, sweep.erase, y, layout) else { return };
        let current = sweep.now.iter().find(|(step, _)| *step == n).map(|(_, value)| *value).or_else(|| self.given(n));
        if current.is_some_and(|current| same(current, wanted)) {
            return;
        }
        if let Some(before) = self.given(n).filter(|_| !sweep.before.iter().any(|(step, _)| *step == n)) {
            sweep.before.push((n, before));
        }
        set(&mut sweep.now, n, wanted);
        set(&mut sweep.owed, n, wanted);
    }

    /// The steps to declare, ascending: those whose rect meets `view`, and with focus on step `n` the steps its keys
    /// move to: `n` itself, a step and a beat either way, the first and the last. A Flat group moves along its
    /// declared members, so each of those must be one for its key to land where the lane's order says.
    fn in_reach(&self, layout: &Cells, view: Rect, focus: Option<PartRef>) -> Vec<usize> {
        let len = self.len();
        let mut kept = Vec::new();
        let pitch = layout.width + layout.gap;
        if len > 0 && pitch > 0.0 && view.intersects(layout.rect) {
            // The steps meeting the view run from the one at its left edge to the one at its right.
            let first = ((view.min.x - layout.rect.left()) / pitch).floor().max(0.0) as usize;
            let last = (((view.max.x - layout.rect.left()) / pitch).floor().max(0.0) as usize).min(len - 1);
            kept.extend((first..=last).filter(|n| layout.rect(*n).intersects(view)));
        }
        if let Some(n) = focus.filter(|part| part.key == STEP).and_then(|part| part.index).map(|n| n as usize).filter(|n| *n < len) {
            let beat = self.beats.per_beat.max(1);
            kept.extend([0, n.saturating_sub(beat), n.saturating_sub(1), n, n + 1, n + beat, len - 1].into_iter().filter(|m| *m < len));
            kept.sort_unstable();
            kept.dedup();
        }
        kept
    }

    /// A slider's accessibility actions can name a different bar than the keyboard's. Apply them to that bar
    /// before reading keyboard moves, which also consume untaken increment and decrement requests.
    fn read_controls(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(controls) = &self.controls else { return };
        let (lo, hi) = self.range();
        let mut before = Vec::new();
        let mut changed = Vec::new();
        let mut set_bar = |n: usize, next: f64| {
            let Some(StepValue::Value(value)) = self.given(n) else { return };
            if !next.is_finite() || next.clamp(lo, hi) == value {
                return;
            }
            set(&mut before, n, StepValue::Value(value));
            set(&mut changed, n, StepValue::Value(next.clamp(lo, hi)));
        };
        while let Some(request) = cx.intents().take_access_where(|request| {
            matches!(request.action, AccessAction::Increment | AccessAction::Decrement) && request.target.is_some_and(|part| part.key == STEP)
        }) {
            if let Some(n) = request.target.and_then(|part| part.index).map(|index| index as usize)
                && let Some(StepValue::Value(value)) = self.given(n)
            {
                let by = controls.steps(value, lo, hi).small;
                set_bar(n, if request.action == AccessAction::Increment { value + by } else { value - by });
            }
        }
        for &n in &self.kept {
            if let Some(value) = cx.intents().take_set_value_at(STEP.at(n as u64)) {
                set_bar(n, value);
            }
        }
        if let Some(n) = cx.active_part().filter(|part| part.key == STEP).and_then(|part| part.index).map(|index| index as usize)
            && let Some(StepValue::Value(value)) = self.given(n)
        {
            let mut next = value;
            while let Some((mut mv, mut mods)) = cx.intents().take_move() {
                // macOS routes Command+arrow as the start or end of a line or document.
                if cx.env.os().is_mac() && mods.lead {
                    mv = match (mv, mods.by) {
                        (NavMove::Start, Granularity::Line) => NavMove::Back,
                        (NavMove::End, Granularity::Line) => NavMove::Forward,
                        (NavMove::Start, Granularity::Document) => NavMove::Up,
                        (NavMove::End, Granularity::Document) => NavMove::Down,
                        _ => mv,
                    };
                }
                mods.fine |= mods.extend;
                mods.extend = mods.lead && !mods.fine;
                if let StepResult::Set(to) = step_value(&controls.steps(next, lo, hi), ValueAxes::Both, mv, mods) {
                    next = to;
                }
            }
            if cx.take_claimed(RESET) {
                next = controls.rest;
            }
            set_bar(n, next);
        }
        if cx.resolved.enabled && !cx.resolved.read_only && !changed.is_empty() {
            self.edit = Some(EditEvent::set(Mixed::Same(StepEdit { changed: before }), StepEdit { changed }, Arc::from(cx.resolved.label), None));
        }
    }

    /// The keys on the focused step: Space switches a toggle step, Up and Down move a bar, Ctrl+Left and Ctrl+Right move
    /// the focus one beat.
    fn read_keys(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(n) = cx.active_part().filter(|part| part.key == STEP).and_then(|part| part.index).map(|n| n as usize).filter(|n| *n < self.len())
        else {
            return;
        };
        let per_beat = self.beats.per_beat.max(1);
        while let Some((mv, mods)) = cx.intents().take_move_where(|mv, mods| lead_step(mv, mods).is_some()) {
            let to = match lead_step(mv, mods) {
                Some(NavMove::Back) => n.saturating_sub(per_beat),
                _ => (n + per_beat).min(self.len() - 1),
            };
            if to != n {
                cx.focus_part(STEP.at(to as u64));
            }
        }
        let writable = cx.resolved.enabled && !cx.resolved.read_only;
        let label: Arc<str> = Arc::from(cx.resolved.label);
        match self.given(n) {
            Some(StepValue::On(on)) => {
                if writable && cx.activation().is_some_and(|activation| activation.by_key) {
                    let before = StepEdit { changed: vec![(n, StepValue::On(on))] };
                    self.edit = Some(EditEvent::set(Mixed::Same(before), StepEdit { changed: vec![(n, StepValue::On(!on))] }, label, None));
                }
            }
            Some(StepValue::Value(value)) => {
                let (lo, hi) = self.range();
                let by = (hi - lo) / KEY_STEPS;
                let mut after = value;
                while let Some((mv, _)) = cx.intents().take_move_where(|mv, mods| matches!(mv, NavMove::Up | NavMove::Down) && !mods.lead) {
                    let moved = if mv == NavMove::Up { after + by } else { after - by };
                    after = moved.clamp(lo, hi);
                }
                if writable && after != value {
                    let before = StepEdit { changed: vec![(n, StepValue::Value(value))] };
                    self.edit = Some(EditEvent::set(Mixed::Same(before), StepEdit { changed: vec![(n, StepValue::Value(after))] }, label, None));
                }
            }
            // A bar with no value takes no edit; its Up and Down still stay the step's, as `VerticalArrows` keeps them.
            None => while cx.intents().take_move_where(|mv, mods| matches!(mv, NavMove::Up | NavMove::Down) && !mods.lead).is_some() {},
        }
    }
}

/// The steps of a lane.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum StepCells<'a> {
    /// On or off steps.
    Toggles(&'a [bool]),
    /// Steps with a value; `None` is a step with no bar and takes no edit.
    Values(&'a [Option<f64>]),
}

/// How a lane's steps group into beats and bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BeatGroups {
    /// The steps in a beat.
    pub per_beat: usize,
    /// The steps in a bar.
    pub per_bar: usize,
}

impl BeatGroups {
    /// Groups of `per_beat` steps in bars of `per_bar`; zero reads as 1.
    pub fn new(per_beat: usize, per_bar: usize) -> Self {
        BeatGroups { per_beat: per_beat.max(1), per_bar: per_bar.max(1) }
    }

    /// Whether `step` is in the second shade: the beats of a bar alternate and every bar starts on the first. In 3/4
    /// of four steps to the beat, steps 0 to 3 are plain, 4 to 7 shaded, 8 to 11 plain, and step 12 starts the next
    /// bar plain. The fields are public, so a zero set after `new` still reads as 1.
    fn shaded(self, step: usize) -> bool {
        step % self.per_bar.max(1) / self.per_beat.max(1) % 2 == 1
    }
}

/// How a lane's steps look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StepFace {
    /// Lit when on.
    #[default]
    Toggles,
    /// Inset toggle faces with alternating beat groups and a mark on each lit step. The whole step takes a press.
    InsetToggles,
    /// Bars filled from the bottom.
    Bars,
    /// Bars filled from the centre line.
    SignedBars,
}

/// The change one press made to a lane.
#[derive(Clone, Debug, PartialEq)]
pub struct StepEdit {
    /// The changed steps and their new values.
    pub changed: Vec<(usize, StepValue)>,
}

/// A step's new value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StepValue {
    /// A toggle step on or off.
    On(bool),
    /// A bar step's value.
    Value(f64),
}

/// What a step lane reported this pass.
#[non_exhaustive]
pub struct StepLaneOutput {
    /// The lane's response.
    pub response: Response,
    /// The gesture's edit: one press is one gesture.
    pub edit: Option<EditEvent<StepEdit>>,
    /// The rects of the shown steps, by index.
    pub places: Vec<(usize, Rect)>,
}

impl Outcome for StepLaneOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A press under way, held in the lane's press slot from its `Down` to its release or cancel.
#[derive(Clone, Debug, Default)]
struct Sweep {
    id: GestureId,
    /// A secondary press: it switches steps off.
    erase: bool,
    /// The value each step the press changed had before it: a cancel restores them.
    before: Vec<(usize, StepValue)>,
    /// The value each step the press changed has now: the commit's.
    now: Vec<(usize, StepValue)>,
    /// The changes not yet reported: the press's own step until the first movement, then each pass's.
    owed: Vec<(usize, StepValue)>,
}

/// Sets `n` to `value` in `list`, adding it when it is not there.
fn set(list: &mut Vec<(usize, StepValue)>, n: usize, value: StepValue) {
    match list.iter_mut().find(|(step, _)| *step == n) {
        Some(entry) => entry.1 = value,
        None => list.push((n, value)),
    }
}

/// Whether two step values are the same.
fn same(a: StepValue, b: StepValue) -> bool {
    match (a, b) {
        (StepValue::On(a), StepValue::On(b)) => a == b,
        (StepValue::Value(a), StepValue::Value(b)) => (a - b).abs() <= f64::EPSILON * a.abs().max(b.abs()).max(1.0),
        _ => false,
    }
}

/// The height at which the pointer moving from `from` to `to` meets the bar `rect`: where it ends when it ends over the
/// bar's column, else where it crossed the column's centre. `None` when it neither ends over nor crosses the column.
fn crossing(from: Pos2, to: Pos2, rect: Rect) -> Option<f32> {
    if rect.x_range().contains(to.x) {
        return Some(to.y);
    }
    let across = to.x - from.x;
    if across == 0.0 {
        return None;
    }
    let along = (rect.center().x - from.x) / across;
    (0.0..1.0).contains(&along).then_some(from.y + (to.y - from.y) * along)
}

/// Where the steps stand in the lane's rect: `count` steps `width` wide with `gap` between them, from the left edge (the
/// lane keeps time order under a right-to-left interface), each the lane's height. The one placement rule: the parts,
/// the press, the paint and `places` all read it.
#[derive(Clone, Copy, Debug)]
struct Cells {
    rect: Rect,
    count: usize,
    width: f32,
    gap: f32,
}

impl Cells {
    /// The rect of step `n`. With a 16 point step and a 4 point gap, step 2 runs from 40 to 56 points past the left edge.
    fn rect(&self, n: usize) -> Rect {
        let left = self.rect.left() + n as f32 * (self.width + self.gap);
        Rect::from_min_size(pos2(left, self.rect.top()), vec2(self.width, self.rect.height()))
    }

    /// The step whose column holds `x`; `None` in a gap or past either end. With a 16 point step and a 4 point gap, 45
    /// points past the left edge is step 2 (5 into it), 58 points is the gap after it.
    fn at(&self, x: f32) -> Option<usize> {
        let pitch = self.width + self.gap;
        let offset = x - self.rect.left();
        if offset < 0.0 || pitch <= 0.0 {
            return None;
        }
        let n = (offset / pitch).floor() as usize;
        (n < self.count && offset - n as f32 * pitch <= self.width).then_some(n)
    }
}

impl Component for StepLane<'_> {
    const ROLE: Role = Role::GROUP;
    const ALT_ROLES: &'static [Role] = &[Role::PASS_THROUGH];
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_moves();
    type Style = StepLaneStyle;
    type Output = StepLaneOutput;

    /// A bar lane keeps Up and Down for the focused bar's value, so the grid around it moves along the lane only; a
    /// toggle lane leaves them to the grid.
    fn keys(&self) -> KeyUse {
        match self.bars() {
            Some(_) if self.controls.is_some() => {
                Self::KEYS.with_keep(KeepKeys::BlockArrows).with_value(true).with_activate(ActivateKeys::Neither).with_claims(&[RESET])
            }
            Some(_) => Self::KEYS.with_keep(KeepKeys::VerticalArrows).with_value(true).with_activate(ActivateKeys::Neither),
            None => Self::KEYS,
        }
    }

    fn style(cx: &StyleCx<'_>, key: StepLaneStyleKey) -> StepLaneStyle {
        let tokens = cx.tokens;
        let colors = &tokens.color;
        let (height, off, on, edge) = if key.graph_wells {
            let well = colors.surface.sunken;
            let bar = over(colors.accent.fill.faded(Opacity::SPAN), well);
            (Self::GRAPH_ROWS * cx.control().height, well, cx.color(bar), colors.line.border)
        } else {
            (cx.control().height, colors.surface.control, cx.tone(Tone::Accent), colors.line.control_edge)
        };
        StepLaneStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            step_width: tokens.size.icon.sm,
            gap: tokens.space.gap.tight,
            height,
            off: cx.color(off),
            on,
            lit: cx.color(colors.accent.fill),
            mark: cx.color(colors.text.on_accent_fill),
            alternate: cx.color(over(colors.accent.soft.faded(Opacity::SPAN), colors.surface.control)),
            stripe: cx.color(colors.state.stripe),
            hover: cx.color(colors.state.hover),
            pressed: cx.color(colors.state.pressed),
            inset_edge: cx.color(if cx.contrast() == craft_theme::Contrast::High { colors.line.mark } else { colors.line.control_edge }),
            edge: cx.color(edge),
            centre: cx.color(colors.text.muted),
            radius: UiTokens::corner(tokens.shape.radius.sm),
        }
    }

    /// `n` steps and `n - 1` gaps wide, a control high or a graph's height. The steps take any extra height.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let count = self.len() as f32;
        let style = cx.style;
        vec2(count * style.step_width + (count - 1.0).max(0.0) * style.gap, style.height)
    }

    /// The press is the lane's, so one press sweeps every step it crosses; the steps carry focus, keys and access only.
    /// A toggle lane also takes the secondary press, which erases (the press machine gives a secondary press only to a
    /// target that senses `CONTEXT_CLICK`, `craft_behavior::press`); a bar lane leaves it to the context target under it.
    /// A press on a bar sets its value; one on a toggle is a click on that step, so a slow click never sweeps on.
    fn sense(&self) -> Sense {
        match self.bars() {
            Some(_) => Sense::CLICK | Sense::DRAG | Sense::SETS_ON_PRESS,
            None => Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK,
        }
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let layout = Cells { rect, count: self.len(), width: cx.style.step_width, gap: cx.style.gap };
        self.kept =
            if self.controls.is_some() { (0..self.len()).collect() } else { self.in_reach(&layout, cx.clip.expand(layout.gap), cx.active_part()) };
        // Each step says what a press on it does (L-196): the lane's press, the same over every step. A tooltip the host
        // gives the lane replaces the default.
        let words = cx.words::<StepLaneWords>();
        let default = if self.bars().is_some() { words.bar_hint.clone() } else { words.toggle_hint.clone() };
        let hint = cx.resolved.tooltip_text(&cx.env).map_or(default, Label::from);
        for &n in &self.kept {
            let part = cx.part(STEP.at(n as u64), layout.rect(n)).sense(Sense::HOVER).tooltip(hint.clone());
            if self.controls.is_some() && self.given(n).is_none() {
                continue;
            }
            let part = part.focusable();
            if self.given(n) == Some(StepValue::On(true)) {
                part.flags(Flags::CHECKED);
            }
        }
        // A Flat group of the lane's own: inside a body with a 2-D roving group (the rack's) the steps are members of
        // that group instead (`Cx::join_roving` in `update`), so Up and Down reach the next lane.
        if self.controls.is_none() {
            cx.roving(Roving::new(NavShape::Flat).keeps_lead_moves());
        }
    }

    /// A step that is on or off, as opposed to a bar's value.
    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<PartRef>) -> bool {
        part.is_some_and(|part| part.key == STEP) && matches!(self.steps, StepCells::Toggles(_))
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.controls.is_none() {
            cx.join_roving();
        }
        let layout = Cells { rect: cx.rect, count: self.len(), width: cx.style.step_width, gap: cx.style.gap };
        self.read_press(cx, &layout);
        // Keys wait while a press runs: the press is the one edit.
        if cx.press_slot::<Sweep>().is_none() && self.edit.is_none() {
            if self.controls.is_some() {
                self.read_controls(cx);
            } else {
                self.read_keys(cx);
            }
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<StepLaneWords>();
        // An unlabelled lane is no group of its own: its steps sit in the group that names them.
        if cx.resolved.label.is_empty() {
            access.role(Role::PASS_THROUGH);
        }
        // The press acts on the step under the pointer, so a click on the whole lane would act on none: each toggle
        // step offers the click that switches it, as Space on it does.
        access.no_click();
        let toggles = self.controls.is_none() && self.bars().is_none() && !cx.resolved.read_only;
        let (lo, hi) = self.range();
        let role = if self.bars().is_some() { Role::SLIDER } else { Role::SWITCH };
        for &n in &self.kept {
            let place = (n + 1).to_string();
            let number = [("n", place.as_str())];
            let empty = self.controls.is_some() && self.given(n).is_none();
            let node = access.node(STEP.at(n as u64), if empty { Role::LABEL } else { role });
            node.name = if cx.resolved.label.is_empty() {
                Name::Text(words.step_alone.fill(&number))
            } else {
                Name::Joined(vec![cx.resolved.label.to_owned(), words.step.fill(&number)])
            };
            node.automation_key(&format!("step{n}"));
            node.position = Some(SetPosition::new(n).of(self.len()));
            if toggles {
                node.click();
            }
            if let Some(controls) = &self.controls {
                if let Some(StepValue::Value(value)) = self.shown(n) {
                    let value = value.clamp(lo, hi);
                    node.numeric = Some(Numeric::new(value, lo..=hi).step(controls.steps(value, lo, hi).small).text((controls.reading)(value)));
                }
            } else if self.bars().is_some() {
                node.numeric = Some(
                    match self.shown(n) {
                        Some(StepValue::Value(value)) => Numeric::new(value.clamp(lo, hi), lo..=hi),
                        _ => Numeric::empty(lo..=hi),
                    }
                    .settable(false),
                );
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let draw = ui.draw();
        let layout = Cells { rect: cx.rect, count: self.len(), width: style.step_width, gap: style.gap };
        let clip = draw.clip_rect();
        let pressing = cx.press().phase.button_down();
        for n in 0..self.len() {
            let rect = layout.rect(n);
            // A long lane in a scroll area paints the steps in view only.
            if !rect.intersects(clip) {
                continue;
            }
            let value = self.shown(n);
            let inset = self.face == StepFace::InsetToggles && self.bars().is_none();
            let lit = value == Some(StepValue::On(true));
            // Only the paint is inset. Sensing, keyboard focus and the accessibility tree keep the full cell.
            let pad = if inset { rect.shrink2(vec2(0.0, style.gap.min(rect.height() / 4.0))) } else { rect };
            let face = PaintShape::Rect(pad, style.radius);
            let fill = match (inset, lit) {
                (true, true) => style.lit,
                (true, false) if self.beats.shaded(n) => style.alternate,
                (false, true) => style.on,
                _ => style.off,
            };
            draw.fill(&face, fill);
            let mut well_cap = None;
            if let (Some(signed), Some(StepValue::Value(value))) = (self.bars(), value) {
                let y = rect.bottom() - self.share_of(value) * rect.height();
                let base = if signed { rect.center().y } else { rect.bottom() };
                draw.fill(&PaintShape::Rect(Rect::from_two_pos(pos2(rect.left(), base), pos2(rect.right(), y)), CornerRadius::ZERO), style.on);
                if self.graph_wells {
                    well_cap = Some(y);
                } else {
                    draw.stroke_path(vec![pos2(rect.left(), y), pos2(rect.right(), y)], StrokeWidth::Medium, style.on);
                }
            }
            if self.bars() == Some(true) {
                draw.stroke(&PaintShape::Path(vec![rect.left_center(), rect.right_center()]), StrokeWidth::Thin, style.centre);
            }
            // A zero-height bar still has a value. Keep its cap above the centre rule and clear
            // of the well's inside stroke, without changing the fill or the pointer's value range.
            if let Some(y) = well_cap {
                let margin = draw.width(StrokeWidth::Thin) + draw.width(StrokeWidth::Medium) / 2.0;
                let inner = rect.shrink2(vec2(margin.min(rect.width() / 4.0), margin.min(rect.height() / 4.0)));
                let y = y.max(inner.top()).min(inner.bottom());
                draw.stroke_path(vec![pos2(inner.left(), y), pos2(inner.right(), y)], StrokeWidth::Medium, style.lit);
            }
            if !inset && !self.graph_wells && self.beats.shaded(n) {
                draw.fill(&face, style.stripe);
            }
            if cx.resolved.enabled && cx.part_if_declared(STEP.at(n as u64)).is_some_and(|part| part.hovered) {
                let feedback = if pressing { style.pressed } else { style.hover };
                // Opaque hover fills can hide the last step of a sweep or a graph bar.
                if inset || self.graph_wells {
                    draw.faded(Opacity::SPAN, |draw| draw.fill(&face, feedback));
                } else {
                    draw.fill(&face, feedback);
                }
            }
            if inset && lit {
                let line = pad.shrink2(vec2(style.gap.min(pad.width() / 4.0), 0.0));
                draw.stroke(&PaintShape::Path(vec![line.left_center(), line.right_center()]), StrokeWidth::Thin, style.mark);
            } else {
                draw.stroke(&face, StrokeWidth::Thin, if inset { style.inset_edge } else { style.edge });
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> StepLaneOutput {
        let layout = Cells { rect: cx.rect, count: self.len(), width: cx.style.step_width, gap: cx.style.gap };
        let places = (0..self.len()).map(|n| (n, layout.rect(n))).collect();
        StepLaneOutput { response: cx.response.clone(), edit: self.edit, places }
    }
}
