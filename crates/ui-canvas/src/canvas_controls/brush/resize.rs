//! Photoshop's on-canvas brush resize.

use super::{FalloffPreview, TipFalloff};
use crate::canvas::ToolContext;
use crate::canvas_controls::CanvasControlWords;
use crate::runtime::env::{Label, UnitKind, Units};
use crate::style::DataColor;
use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, GesturePhase, PointerButton};
use craft_keymap::Mods;
use egui::Pos2;

/// Screen points of vertical travel from level 0 to 1.
pub const RESIZE_TRAVEL: f32 = 200.0;
/// The smallest diameter a resize sets, in document units.
const MIN_DIAMETER: f64 = 1.0;
/// A level is reported in whole percents.
const PERCENT: f64 = 100.0;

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
}

/// The two values a resize sets: the diameter in document units and the level (0 to 1) its [`BrushLevel`] names.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct BrushDimensions {
    /// The new diameter, in document units.
    pub diameter: f64,
    /// The new level, 0 to 1, of the [`BrushLevel`] being resized.
    pub level: f64,
}

impl BrushDimensions {
    /// Dimensions with `diameter` and `level`.
    pub const fn new(diameter: f64, level: f64) -> Self {
        BrushDimensions { diameter, level }
    }
}

/// How a resize behaves, given by the app at the press.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct BrushResizeOptions {
    /// What up and down change.
    pub level: BrushLevel,
    /// The largest diameter the app accepts; the smallest is 1.
    pub max_diameter: f64,
    /// Screen points of vertical travel from level 0 to 1.
    pub travel: f32,
    /// The preview's tint: the user's Brush Preview colour. `None` uses the preview's themed tint.
    pub tint: Option<DataColor>,
    /// Whether a resize keeps the fraction its diameter computes at a zoom other than 100 %, or rounds it to whole
    /// document pixels. Off is today's behaviour: every app that has not asked for it keeps whole pixels.
    pub fractional: bool,
    /// Classify each pointer movement by its dominant axis and clamp the level after each movement.
    pub step_by_axis: bool,
}

impl BrushResizeOptions {
    /// Hardness, `max_diameter`, [`RESIZE_TRAVEL`], the themed tint, and whole-pixel diameters ([`fractional`](Self::fractional) off).
    pub fn new(max_diameter: f64) -> Self {
        BrushResizeOptions { level: BrushLevel::Hardness, max_diameter, travel: RESIZE_TRAVEL, tint: None, fractional: false, step_by_axis: false }
    }

    /// What up and down change.
    #[must_use]
    pub fn level(mut self, level: BrushLevel) -> Self {
        self.level = level;
        self
    }

    /// Screen points of vertical travel from level 0 to 1.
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

    /// Whether the diameter a resize reports keeps the fraction the zoom gives it (on) or is rounded to whole document
    /// pixels (off, today's behaviour and the default). Opt-in only: no in-framework brush host (the Fill tool's
    /// sampling brush, Liquify, Select Mask) asks for it, and an app that keeps fractional brush sizes - one that
    /// resizes at a zoom other than 100 % - sets it in its own repository. The readout shows whole pixels either way.
    #[must_use]
    pub const fn fractional(mut self, fractional: bool) -> Self {
        self.fractional = fractional;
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
    event: Option<AxisMovement>,
}

/// Keep fractional movement even when the readout still shows the same whole value.
#[derive(Clone, Copy, Debug)]
struct AxisMovement {
    previous: Pos2,
    unrounded: BrushDimensions,
}

impl ResizeRun {
    fn step(&self, phase: GesturePhase, dimensions: BrushDimensions) -> ResizeStep {
        ResizeStep { phase, dimensions, changed: dimensions != self.start }
    }
}

/// Photoshop's brush resize as a value the tool owns: with a chord ([`chord`](Self::chord)) a press on the canvas
/// resizes the brush instead of painting. Moving right makes the diameter bigger and down makes the level harder, in
/// screen directions however the view is turned or flipped and in every text direction. The circle stays where the
/// press was, tinted by the tip's falloff ([`preview`](Self::preview)); the tool hides the pointer while
/// [`active`](Self::active), and the readout ([`show_readout`](Self::show_readout)) sits beside the circle's centre,
/// so it stays put while the pointer sets the values.
///
/// The gesture reports [`ResizeStep`]s. It has no keyboard path (Photoshop has none): the bracket keys and the
/// Shift bracket keys are the app's size and hardness commands.
#[derive(Clone, Debug, Default)]
pub struct BrushResize {
    run: Option<ResizeRun>,
}

impl BrushResize {
    /// The values for the pointer at `at`: [`track`](Self::track)'s rule.
    fn values(run: &ResizeRun, view: &CanvasView, at: Pos2) -> BrushDimensions {
        let zoom = if view.zoom.is_finite() && view.zoom > 0.0 { view.zoom } else { 1.0 };
        let from = view.to_screen(run.anchor);
        let finite = |v: f32| if v.is_finite() { f64::from(v) } else { 0.0 };
        let (dx, dy) = (finite(at.x - from.x) / zoom, finite(at.y - from.y) / zoom);
        let max = run.options.max_diameter.max(MIN_DIAMETER);
        let computed = run.start.diameter + 2.0 * dx;
        let diameter = if run.options.fractional { computed } else { computed.round() }.clamp(MIN_DIAMETER, max);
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
            let computed = event.unrounded.diameter;
            let diameter = if run.options.fractional { computed } else { computed.round() };
            now.diameter = diameter.clamp(MIN_DIAMETER, run.options.max_diameter.max(MIN_DIAMETER));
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
        self.run = None;
        if !(at.x.is_finite() && at.y.is_finite() && view.zoom.is_finite() && view.zoom > 0.0) {
            return None;
        }
        let anchor = view.to_doc(at);
        if !(anchor.x.is_finite() && anchor.y.is_finite()) {
            return None;
        }
        let event = options.step_by_axis.then_some(AxisMovement { previous: at, unrounded: start });
        let run = ResizeRun { anchor, start, now: start, options: *options, event };
        let step = run.step(GesturePhase::Begin, start);
        self.run = Some(run);
        Some(step)
    }

    /// The pointer moved to `at` (screen). With `d` the screen offset from the anchor's screen point over the zoom:
    /// `diameter = start + 2 d.x`, clamped to 1 through `max_diameter` and, unless [`fractional`](BrushResizeOptions::fractional)
    /// is on, rounded to whole document pixels; `level = start + d.y * zoom / travel`, clamped to 0 through 1 and
    /// rounded to a whole percent. Non-finite offsets count as 0, a non-finite or non-positive zoom as 1. With
    /// `step_by_axis`, each movement affects only the diameter if it is at least twice as horizontal as vertical, or
    /// only the level if more than three times as vertical as horizontal. A diagonal in between changes neither, and
    /// excess travel past either level limit is discarded. Returns `Update` when either value changed since the last
    /// report, else `None`.
    pub fn track(&mut self, view: &CanvasView, at: Pos2) -> Option<ResizeStep> {
        let run = self.run.as_mut()?;
        let now = Self::pointer_values(run, view, at);
        if now == run.now {
            return None;
        }
        run.now = now;
        Some(run.step(GesturePhase::Update, now))
    }

    /// The release at `at`: [`track`](Self::track)'s values, then `Commit`, with `changed` false when they equal the
    /// start. `None` when no resize runs.
    pub fn finish(&mut self, view: &CanvasView, at: Pos2) -> Option<ResizeStep> {
        let mut run = self.run.take()?;
        run.now = Self::pointer_values(&mut run, view, at);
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

    /// The rows of the readout: the diameter in whole pixels and the level (hardness, opacity or density) in whole
    /// percents. No rows when no resize runs. The tool hands them to [`show_readout`](Self::show_readout).
    pub fn readout_rows(&self, units: &Units, words: &CanvasControlWords) -> Vec<(Label, String)> {
        let Some(run) = &self.run else { return Vec::new() };
        let label = match run.options.level {
            BrushLevel::Hardness => &words.hardness,
            BrushLevel::Opacity => &words.opacity,
            BrushLevel::Density => &words.density,
        };
        let pixels = units.pixels(run.now.diameter.round().max(0.0));
        let level = units.text(UnitKind::Percent, run.now.level * PERCENT, 0..=0);
        vec![(words.diameter.clone(), pixels), (label.clone(), level)]
    }

    /// Asks `cx` for `rows` as a hud beside the press point, the circle's centre, so the readout stays put while the
    /// pointer moves away from it to set the values. Beside the pointer when the canvas has no view or the press point
    /// does not map to the screen. Nothing when no resize runs or `rows` is empty.
    pub fn show_readout(&self, cx: &mut ToolContext<'_>, rows: Vec<(Label, String)>) {
        let Some(run) = &self.run else { return };
        if rows.is_empty() {
            return;
        }
        let at = cx.space().map(|space| space.view.to_screen(run.anchor)).filter(|at| at.x.is_finite() && at.y.is_finite());
        match at {
            Some(at) => cx.hud_at(at, rows),
            None => cx.hud(rows),
        }
    }
}
