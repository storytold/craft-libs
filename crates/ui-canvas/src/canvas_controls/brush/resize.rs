//! Photoshop's on-canvas brush resize.

use super::{FalloffPreview, TipFalloff};
use crate::canvas_controls::CanvasControlWords;
use crate::runtime::env::{Label, UnitKind, Units};
use crate::style::DataColor;
use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, GesturePhase, PointerButton};
use craft_keymap::Mods;
use egui::{Pos2, Vec2};

/// Screen points of vertical travel from level 0 to 1.
pub const RESIZE_TRAVEL: f32 = 200.0;
/// The smallest diameter a resize sets, in document units.
const MIN_DIAMETER: f64 = 1.0;
/// A level is reported in whole percents.
const PERCENT: f64 = 100.0;
/// Screen points of vertical travel for one full turn of the angle: half a degree per point.
const ANGLE_TRAVEL: f64 = 720.0;
/// The share of the pointer's travel a [`ResizeChords::CommandDrag`] resize counts while Shift is held.
const FINE_FACTOR: f32 = 0.1;
/// Degrees in a full turn.
const FULL_TURN: f64 = 360.0;

/// What the vertical travel of a resize changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BrushLevel {
    /// The tip's hardness (Photoshop's default, "Vary Round Brush Hardness on HUD" on).
    #[default]
    Hardness,
    /// The brush opacity ("Vary Round Brush Hardness on HUD" off).
    Opacity,
    /// The brush density (Liquify).
    Density,
    /// The brush flow.
    Flow,
}

/// The chord set that starts a resize: which button and modifiers a press needs, and which [`ResizeAxes`] it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResizeChords {
    /// Alt with the secondary button without Shift (Photoshop on Windows and Linux), or Control and Alt with the
    /// primary button (Control and Option on a Mac): both resize [`ResizeAxes::DiameterLevel`]. Alt with the primary
    /// button alone is not a resize (the painting tools' eyedropper), nor is Shift+Alt with the secondary button (the
    /// HUD colour picker's chord).
    #[default]
    AltDrag,
    /// Command (Control off macOS) without Alt: with the secondary button, with or without Shift, it resizes
    /// [`ResizeAxes::DiameterLevel`]; with the primary button and without Shift it turns
    /// [`ResizeAxes::LevelAngle`] (Command + Shift + primary stays the straight line's). Shift held during the drag
    /// counts a tenth of the travel, for fine steps.
    CommandDrag,
}

impl ResizeChords {
    /// The axes a press of `button` with `mods` resizes under this chord set; `None` when the press is not a resize.
    pub fn axes(self, button: PointerButton, mods: Mods) -> Option<ResizeAxes> {
        match self {
            ResizeChords::AltDrag => {
                let alt_secondary = button == PointerButton::Secondary && mods.alt && !mods.shift;
                let control_alt_primary = button == PointerButton::Primary && mods.alt && mods.ctrl;
                (alt_secondary || control_alt_primary).then_some(ResizeAxes::DiameterLevel)
            }
            ResizeChords::CommandDrag => {
                if !mods.cmd || mods.alt {
                    return None;
                }
                match button {
                    PointerButton::Secondary => Some(ResizeAxes::DiameterLevel),
                    PointerButton::Primary if !mods.shift => Some(ResizeAxes::LevelAngle),
                    _ => None,
                }
            }
        }
    }

    /// Whether a brush tool takes a press of `button` with `mods` under this chord set: the primary button always,
    /// the secondary only when it starts a resize ([`axes`](Self::axes)), so a plain right click stays the canvas
    /// menu's. A tool passes it to `CanvasTool::takes`.
    pub fn takes(self, button: PointerButton, mods: Mods) -> bool {
        button == PointerButton::Primary || (button == PointerButton::Secondary && self.axes(button, mods).is_some())
    }
}

/// The pair of values a resize's travel changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResizeAxes {
    /// Horizontal travel sets the diameter, vertical travel the level.
    #[default]
    DiameterLevel,
    /// Horizontal travel sets the level, vertical travel the angle.
    LevelAngle,
}

/// The values a resize sets: the diameter in document units, the level (0 to 1) its [`BrushLevel`] names and the
/// angle in degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct BrushDimensions {
    /// The new diameter, in document units.
    pub diameter: f64,
    /// The new level, 0 to 1, of the [`BrushLevel`] being resized.
    pub level: f64,
    /// The new angle, in degrees, -180 up to 180.
    pub angle: f64,
}

impl BrushDimensions {
    /// Dimensions with `diameter` and `level`, and angle 0.
    pub const fn new(diameter: f64, level: f64) -> Self {
        BrushDimensions { diameter, level, angle: 0.0 }
    }

    /// These dimensions with `angle`, in degrees.
    #[must_use]
    pub const fn with_angle(mut self, angle: f64) -> Self {
        self.angle = angle;
        self
    }
}

/// How a resize behaves, given by the app at the press.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct BrushResizeOptions {
    /// What the level axis changes.
    pub level: BrushLevel,
    /// The largest diameter the app accepts; the smallest is 1.
    pub max_diameter: f64,
    /// Screen points of travel from level 0 to 1.
    pub travel: f32,
    /// The preview's tint: the user's Brush Preview colour. `None` uses the preview's themed tint.
    pub tint: Option<DataColor>,
<<<<<<< HEAD
    /// The chord set that starts a resize; [`ResizeChords::CommandDrag`] also gives Shift its fine steps.
    pub chords: ResizeChords,
=======
    /// Classify each pointer movement by its dominant axis and clamp the level after each movement.
    pub step_by_axis: bool,
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
}

impl BrushResizeOptions {
    /// Hardness, `max_diameter`, [`RESIZE_TRAVEL`], the themed tint and [`ResizeChords::AltDrag`].
    pub fn new(max_diameter: f64) -> Self {
<<<<<<< HEAD
        BrushResizeOptions { level: BrushLevel::Hardness, max_diameter, travel: RESIZE_TRAVEL, tint: None, chords: ResizeChords::AltDrag }
=======
        BrushResizeOptions { level: BrushLevel::Hardness, max_diameter, travel: RESIZE_TRAVEL, tint: None, step_by_axis: false }
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
    }

    /// The chord set that starts a resize.
    #[must_use]
    pub fn chords(mut self, chords: ResizeChords) -> Self {
        self.chords = chords;
        self
    }

    /// What the level axis changes.
    #[must_use]
    pub fn level(mut self, level: BrushLevel) -> Self {
        self.level = level;
        self
    }

    /// Screen points of travel from level 0 to 1.
    #[must_use]
    pub fn travel(mut self, travel: f32) -> Self {
        self.travel = travel;
        self
    }

    /// Use per-movement axes instead of measuring both values from the original press.
    #[must_use]
    pub const fn step_by_axis(mut self, on: bool) -> Self {
        self.step_by_axis = on;
        self
    }

    /// The preview's tint (the user's Brush Preview colour).
    #[must_use]
    pub fn tint(mut self, tint: DataColor) -> Self {
        self.tint = Some(tint);
        self
    }
}

/// One step of a resize: where the gesture stands and the values it holds.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ResizeStep {
    /// `Begin` at the press, `Update` when a value changed, `Commit` at the release, `Cancel` when it ended without
    /// one.
    pub phase: GesturePhase,
    /// The values to set. At `Cancel` they are the values the resize started from, for the app to put back.
    pub dimensions: BrushDimensions,
    /// Whether `dimensions` differ from the start; false for a click without a change.
    pub changed: bool,
}

/// A resize in progress.
#[derive(Clone, Copy, Debug)]
struct ResizeRun {
    /// Where the press was, in document units: the circle stays there.
    anchor: Point,
    start: BrushDimensions,
    now: BrushDimensions,
    options: BrushResizeOptions,
<<<<<<< HEAD
    axes: ResizeAxes,
    /// The screen point of the latest call, from which the next call's travel is measured.
    last: Pos2,
    /// The screen points travelled since the press, each call's share already scaled by its fine factor, so Shift
    /// pressed or released mid-drag changes the rate from there on without a jump.
    travel: Vec2,
=======
    event: Option<AxisMovement>,
}

/// Keep fractional movement even when the readout still shows the same whole value.
#[derive(Clone, Copy, Debug)]
struct AxisMovement {
    previous: Pos2,
    unrounded: BrushDimensions,
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
}

impl ResizeRun {
    fn step(&self, phase: GesturePhase, dimensions: BrushDimensions) -> ResizeStep {
        ResizeStep { phase, dimensions, changed: dimensions != self.start }
    }

    /// Adds the travel from the latest point to `at`, scaled while Shift asks for fine steps. A non-finite point
    /// adds nothing and is not kept.
    fn advance(&mut self, at: Pos2, mods: Mods) {
        if !(at.x.is_finite() && at.y.is_finite()) {
            return;
        }
        let fine = self.options.chords == ResizeChords::CommandDrag && mods.shift;
        let factor = if fine { FINE_FACTOR } else { 1.0 };
        self.travel += (at - self.last) * factor;
        self.last = at;
    }

    /// The values the accumulated travel gives: [`BrushResize::track`]'s rule.
    fn values(&self, view: &CanvasView) -> BrushDimensions {
        let zoom = if view.zoom.is_finite() && view.zoom > 0.0 { view.zoom } else { 1.0 };
        let (tx, ty) = (f64::from(self.travel.x), f64::from(self.travel.y));
        let travel = f64::from(self.options.travel);
        let level_by = |points: f64| {
            let shift = if travel.is_finite() && travel > 0.0 { points / travel } else { 0.0 };
            ((self.start.level + shift).clamp(0.0, 1.0) * PERCENT).round() / PERCENT
        };
        match self.axes {
            ResizeAxes::DiameterLevel => {
                let max = self.options.max_diameter.max(MIN_DIAMETER);
                let diameter = (self.start.diameter + 2.0 * tx / zoom).round().clamp(MIN_DIAMETER, max);
                BrushDimensions { diameter, level: level_by(ty), angle: self.start.angle }
            }
            ResizeAxes::LevelAngle => {
                let angle = wrap_degrees(self.start.angle - ty * FULL_TURN / ANGLE_TRAVEL);
                BrushDimensions { diameter: self.start.diameter, level: level_by(tx), angle }
            }
        }
    }
}

/// `degrees` turned into -180 up to (not including) 180.
fn wrap_degrees(degrees: f64) -> f64 {
    let half = FULL_TURN / 2.0;
    (degrees + half).rem_euclid(FULL_TURN) - half
}

/// Photoshop's brush resize as a value the tool owns: a press the tool's [`ResizeChords`] name
/// ([`ResizeChords::axes`]) resizes the brush instead of painting. The pointer's travel from the press, in screen
/// directions however the view is turned or flipped and in every text direction, moves one pair of
/// [`ResizeAxes`]: for [`ResizeAxes::DiameterLevel`] right makes the diameter bigger and down the level higher; for
/// [`ResizeAxes::LevelAngle`] right makes the level higher and up turns the angle anticlockwise. The circle stays
/// where the press was, tinted by the tip's falloff ([`preview`](Self::preview)); the tool hides the pointer while
/// [`active`](Self::active), and the readout ([`readout_rows`](Self::readout_rows)) follows the pointer.
///
/// The gesture reports [`ResizeStep`]s. It has no keyboard path (Photoshop has none): the bracket keys and the
/// Shift bracket keys are the app's size and hardness commands.
#[derive(Clone, Debug, Default)]
pub struct BrushResize {
    run: Option<ResizeRun>,
}

impl BrushResize {
<<<<<<< HEAD
    /// Starts a resize of `axes` at the screen point `at` from the brush's `start` values. A resize whose release
    /// was lost is dropped first without a step. Returns `Begin`, or `None` when `view` cannot map `at` (a
    /// non-finite point or zoom): the press is then not a resize.
    pub fn begin(
        &mut self,
        view: &CanvasView,
        at: Pos2,
        axes: ResizeAxes,
        start: BrushDimensions,
        options: &BrushResizeOptions,
    ) -> Option<ResizeStep> {
=======
    /// The values for the pointer at `at`: [`track`](Self::track)'s rule.
    fn values(run: &ResizeRun, view: &CanvasView, at: Pos2) -> BrushDimensions {
        let zoom = if view.zoom.is_finite() && view.zoom > 0.0 { view.zoom } else { 1.0 };
        let from = view.to_screen(run.anchor);
        let finite = |v: f32| if v.is_finite() { f64::from(v) } else { 0.0 };
        let (dx, dy) = (finite(at.x - from.x) / zoom, finite(at.y - from.y) / zoom);
        let max = run.options.max_diameter.max(MIN_DIAMETER);
        let diameter = (run.start.diameter + 2.0 * dx).round().clamp(MIN_DIAMETER, max);
        let travel = f64::from(run.options.travel);
        let shift = if travel.is_finite() && travel > 0.0 { dy * zoom / travel } else { 0.0 };
        let level = ((run.start.level + shift).clamp(0.0, 1.0) * PERCENT).round() / PERCENT;
        BrushDimensions::new(diameter, level)
    }

    fn pointer_values(run: &mut ResizeRun, view: &CanvasView, at: Pos2) -> BrushDimensions {
        let Some(event) = &mut run.event else { return Self::values(run, view, at) };
        // A non-finite offset counts as 0, as in the default mode; the finite one still moves. The previous point takes
        // each finite coordinate as reported (adding the offset back can miss it by a rounding step, which would move
        // the next offset across a boundary) and keeps the last finite one on the other axis.
        let delta = at - event.previous;
        let (dx, dy) = (if delta.x.is_finite() { delta.x } else { 0.0 }, if delta.y.is_finite() { delta.y } else { 0.0 });
        if dx == 0.0 && dy == 0.0 {
            return run.now;
        }
        if delta.x.is_finite() {
            event.previous.x = at.x;
        }
        if delta.y.is_finite() {
            event.previous.y = at.y;
        }
        let (dx, dy) = (f64::from(dx), f64::from(dy));
        let mut now = run.now;
        if dx.abs() >= 2.0 * dy.abs() {
            let zoom = if view.zoom.is_finite() && view.zoom > 0.0 { view.zoom } else { 1.0 };
            event.unrounded.diameter += 2.0 * dx / zoom;
            now.diameter = event.unrounded.diameter.round().clamp(MIN_DIAMETER, run.options.max_diameter.max(MIN_DIAMETER));
        } else if dy.abs() > 3.0 * dx.abs() {
            let travel = f64::from(run.options.travel);
            if travel.is_finite() && travel > 0.0 {
                event.unrounded.level = (event.unrounded.level + dy / travel).clamp(0.0, 1.0);
                now.level = (event.unrounded.level * PERCENT).round() / PERCENT;
            }
        }
        now
    }

    /// Whether a press of `button` with `mods` is a resize: Alt with the secondary button (Photoshop on Windows and
    /// Linux), or Control and Alt with the primary button (Control and Option on a Mac). Alt with the primary button
    /// alone is not (the painting tools' eyedropper), and Shift+Alt with the secondary button is not (the HUD colour
    /// picker's chord). [`takes`](Self::takes) lets the secondary button through.
    pub fn chord(button: PointerButton, mods: Mods) -> bool {
        let alt_secondary = button == PointerButton::Secondary && mods.alt && !mods.shift;
        let control_alt_primary = button == PointerButton::Primary && mods.alt && mods.ctrl;
        alt_secondary || control_alt_primary
    }

    /// Whether a brush tool takes a press of `button` with `mods`: the primary button always, the secondary only with
    /// Alt and without Shift (Photoshop's Alt + right-drag resize), so a plain right click stays the canvas menu's and
    /// Shift+Alt + right click the HUD colour picker's. Pass it to `CanvasTool::takes` beside [`chord`](Self::chord).
    pub fn takes(button: PointerButton, mods: Mods) -> bool {
        button == PointerButton::Primary || (button == PointerButton::Secondary && mods.alt && !mods.shift)
    }

    /// Starts a resize at the screen point `at` from the brush's `start` values. A resize whose release was lost is
    /// dropped first without a step. Returns `Begin`, or `None` when `view` cannot map `at` (a non-finite point or
    /// zoom): the press is then not a resize.
    pub fn begin(&mut self, view: &CanvasView, at: Pos2, start: BrushDimensions, options: &BrushResizeOptions) -> Option<ResizeStep> {
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
        self.run = None;
        if !(at.x.is_finite() && at.y.is_finite() && view.zoom.is_finite() && view.zoom > 0.0) {
            return None;
        }
        let anchor = view.to_doc(at);
        if !(anchor.x.is_finite() && anchor.y.is_finite()) {
            return None;
        }
<<<<<<< HEAD
        let run = ResizeRun { anchor, start, now: start, options: *options, axes, last: at, travel: Vec2::ZERO };
=======
        let event = options.step_by_axis.then_some(AxisMovement { previous: at, unrounded: start });
        let run = ResizeRun { anchor, start, now: start, options: *options, event };
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
        let step = run.step(GesturePhase::Begin, start);
        self.run = Some(run);
        Some(step)
    }

<<<<<<< HEAD
    /// The pointer moved to `at` (screen) with `mods` held. Each call adds the screen travel since the previous one
    /// (a tenth of it while Shift is held under [`ResizeChords::CommandDrag`]). With `t` the travel so far:
    /// - [`ResizeAxes::DiameterLevel`]: `diameter = start + 2 t.x / zoom`, rounded, clamped to 1 through
    ///   `max_diameter`; `level = start + t.y / travel`.
    /// - [`ResizeAxes::LevelAngle`]: `level = start + t.x / travel`; `angle = start - t.y` at half a degree per
    ///   point, wrapped into -180 up to 180; the diameter stays.
    ///
    /// The level is clamped to 0 through 1 and rounded to a whole percent. A non-finite point adds no travel, a
    /// non-finite or non-positive zoom counts as 1. Returns `Update` when a value changed, else `None`.
    pub fn track(&mut self, view: &CanvasView, at: Pos2, mods: Mods) -> Option<ResizeStep> {
        let run = self.run.as_mut()?;
        run.advance(at, mods);
        let now = run.values(view);
=======
    /// The pointer moved to `at` (screen). With `d` the screen offset from the anchor's screen point over the zoom:
    /// `diameter = start + 2 d.x`, rounded, clamped to 1 through `max_diameter`; `level = start + d.y * zoom /
    /// travel`, clamped to 0 through 1 and rounded to a whole percent. Non-finite offsets count as 0, a non-finite or
    /// non-positive zoom as 1. With `step_by_axis`, each movement affects only the diameter if it is at least twice
    /// as horizontal as vertical, or only the level if more than three times as vertical as horizontal. A diagonal
    /// in between changes neither, and excess travel past either level limit is discarded.
    /// Returns `Update` when either value changed since the last report, else `None`.
    pub fn track(&mut self, view: &CanvasView, at: Pos2) -> Option<ResizeStep> {
        let run = self.run.as_mut()?;
        let now = Self::pointer_values(run, view, at);
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
        if now == run.now {
            return None;
        }
        run.now = now;
        Some(run.step(GesturePhase::Update, now))
    }

    /// The release at `at` with `mods` held: [`track`](Self::track)'s values, then `Commit`, with `changed` false
    /// when they equal the start (a click without a drag changes nothing). `None` when no resize runs.
    pub fn finish(&mut self, view: &CanvasView, at: Pos2, mods: Mods) -> Option<ResizeStep> {
        let mut run = self.run.take()?;
<<<<<<< HEAD
        run.advance(at, mods);
        run.now = run.values(view);
=======
        run.now = Self::pointer_values(&mut run, view, at);
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
        Some(run.step(GesturePhase::Commit, run.now))
    }

    /// Escape, a lost pointer or a disabled host: `Cancel` carrying the start values, for the app to put back.
    /// `None` when no resize runs. Photoshop's resize has no cancel; the host's Escape still ends it.
    pub fn cancel(&mut self) -> Option<ResizeStep> {
        let run = self.run.take()?;
        Some(run.step(GesturePhase::Cancel, run.start))
    }

    /// Whether a resize runs.
    pub fn active(&self) -> bool {
        self.run.is_some()
    }

    /// The values of the resize in progress.
    pub fn dimensions(&self) -> Option<BrushDimensions> {
        self.run.map(|run| run.now)
    }

    /// The preview of the resize in progress, for the tool to show at the canvas rect: `falloff` (the tip at the
    /// current values) centred where the press was, in the options' tint, with the circle of the current diameter.
    /// `None` when no resize runs.
    pub fn preview<'a>(&self, falloff: &'a TipFalloff) -> Option<FalloffPreview<'a>> {
        let run = self.run.as_ref()?;
        let preview = FalloffPreview::new(falloff, run.anchor, run.now.diameter / 2.0);
        Some(match run.options.tint {
            Some(tint) => preview.tint(tint),
            None => preview,
        })
    }

    /// The rows of the readout beside the pointer, for the axes the resize moves: the diameter in whole pixels and
    /// the level, or the level and the angle in whole degrees. The level (hardness, opacity, density or flow) is in
    /// whole percents. No rows when no resize runs. The tool hands them to `ToolContext::readout`.
    pub fn readout_rows(&self, units: &Units, words: &CanvasControlWords) -> Vec<(Label, String)> {
        let Some(run) = &self.run else { return Vec::new() };
        let label = match run.options.level {
            BrushLevel::Hardness => &words.hardness,
            BrushLevel::Opacity => &words.opacity,
            BrushLevel::Density => &words.density,
            BrushLevel::Flow => &words.flow,
        };
        let level = (label.clone(), units.text(UnitKind::Percent, run.now.level * PERCENT, 0..=0));
        match run.axes {
            ResizeAxes::DiameterLevel => {
                let pixels = units.pixels(run.now.diameter.round().max(0.0));
                vec![(words.diameter.clone(), pixels), level]
            }
            ResizeAxes::LevelAngle => {
                let angle = units.text(UnitKind::Degrees, run.now.angle, 0..=0);
                vec![level, (words.angle.clone(), angle)]
            }
        }
    }
}
