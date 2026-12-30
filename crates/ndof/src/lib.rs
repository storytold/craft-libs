//! 3D mouse navigation for flat or spatial views and scrollable windows. Input never becomes
//! a system event. The host chooses the destination, consumes buttons and moves its view.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::time::{Duration, Instant};

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod client;
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub mod hid;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod report;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub use client::{Client, Report};

// Normalize desktop reader samples to the same full cap deflection
const FULL_SCALE: f64 = 350.0;

/// What a continuous navigation device can move. Changing owners ends the previous gesture.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum NavigationTarget {
    /// The active document view's runtime id.
    Canvas(u64),
    /// A Craft UI panel or dialog that consumes complete wheel turns from raw events.
    Scroll {
        /// The window that receives the scroll.
        viewport: egui::ViewportId,
        /// The panel column or overlay that owns the gesture.
        owner: egui::Id,
        /// Pointer movement within these bounds can continue the gesture until the next hit test.
        bounds: egui::Rect,
    },
    /// An egui scroll area that consumes fine point movements from the pan threshold.
    EguiScroll {
        /// The window that receives the scroll.
        viewport: egui::ViewportId,
        /// Stable panel or dialog identity across child widgets.
        owner: egui::Id,
        /// Keep queued movement inside the original panel.
        bounds: egui::Rect,
    },
}

/// Integrate the cap's velocities between reports as well as between frames. A short movement
/// that ends between frames still reaches the canvas. Bound the last step after a stalled frame
/// and stop if a wireless device never sends its release.
#[derive(Default)]
pub struct Input {
    velocity: [f64; 6],
    motion: [f64; 6],
    active_seconds: [f64; 6],
    last_report: Option<Instant>,
    last_step: Option<Instant>,
    held: u32,
    pressed: u32,
}

// The first few counts around the cap's resting position can be sensor noise.
const TRANSLATION_REST: f64 = 0.01;

impl Input {
    fn advance(&mut self, now: Instant) {
        // Expire a missing release. An explicit stop already finished integrating the
        // gesture, so keep its motion and active time until the next frame drains them.
        if self.velocity != [0.0; 6] && self.last_report.is_none_or(|t| now.duration_since(t) > Duration::from_millis(125)) {
            self.velocity = [0.0; 6];
            self.motion = [0.0; 6];
            self.active_seconds = [0.0; 6];
        }
        if let Some(before) = self.last_step.replace(now) {
            let dt = now.duration_since(before).as_secs_f64().min(0.05);
            // Pan is one vector. Keep its direction when the cap changes direction during
            // a stall. Other axes can start and stop independently between redraws.
            let panning = self.velocity[0] != 0.0 || self.velocity[1] != 0.0;
            for (i, rate) in self.velocity.iter().copied().enumerate() {
                if rate != 0.0 || (i < 2 && panning) {
                    self.active_seconds[i] += dt;
                }
                self.motion[i] += rate * dt;
            }
        }
    }

    /// Feed a six-axis report when navigating a view.
    pub fn axes(&mut self, now: Instant, [x, y, z, _, _, twist]: [i16; 6]) {
        self.advance(now);
        self.last_report = Some(now);
        // The driver has applied its sensitivity and inversions. Give twist a wider rest zone
        // so that a small incidental turn while zooming leaves a level drawing level.
        let axis = |value: i16, rest: f64| {
            let t = f64::from(value) / FULL_SCALE;
            t.signum() * ((t.abs() - rest) / (1.0 - rest)).clamp(0.0, 1.0)
        };
        // Object navigation: slide right and press down to move the art right and down.
        // Pulling toward the user brings the art closer. Tilting never moves a 2D view.
        let (right, down) = (axis(x, TRANSLATION_REST), axis(z, TRANSLATION_REST));
        let length = right.hypot(down).max(1.0);
        self.velocity = [right / length, down / length, axis(y, TRANSLATION_REST), axis(twist, 0.15), 0.0, 0.0];
    }

    /// Keep tilt and roll as well as twist for a host with an orbit camera.
    /// As in a flat view, slide and lift move the object and pulling magnifies it.
    pub fn spatial(&mut self, now: Instant, axes: [i16; 6]) {
        self.axes(now, axes);
        for (dst, src) in self.velocity[3..].iter_mut().zip([axes[5], axes[3], axes[4]]) {
            let rate = f64::from(src) / FULL_SCALE;
            *dst = rate.signum() * ((rate.abs() - 0.04) / 0.96).clamp(0.0, 1.0);
        }
    }

    /// Give lists some room at rest so incidental pressure during a twist or push
    /// does not scroll them.
    pub fn scroll(&mut self, now: Instant, axes: [i16; 6]) {
        self.scroll_with_rest(now, axes, 0.045);
    }

    /// Start scrolling at the same light pressure as a canvas pan. Preserve
    /// fractional movement between rows and the normal full-deflection speed.
    pub fn fine_scroll(&mut self, now: Instant, axes: [i16; 6]) {
        self.scroll_with_rest(now, axes, TRANSLATION_REST);
    }

    fn scroll_with_rest(&mut self, now: Instant, [x, _, z, ..]: [i16; 6], rest: f64) {
        self.advance(now);
        self.last_report = Some(now);
        let axis = |value: i16| {
            let t = f64::from(value) / FULL_SCALE;
            let amount = ((t.abs() - rest) / (1.0 - rest)).clamp(0.0, 1.0);
            t.signum() * amount * amount.sqrt()
        };
        self.velocity = [axis(x), axis(z), 0.0, 0.0, 0.0, 0.0];
    }

    /// Record rising edges, including presses between two frames.
    pub fn buttons(&mut self, buttons: u32) {
        self.pressed |= buttons & !self.held;
        self.held = buttons;
    }

    /// Drain integrated motion and button presses once per frame.
    pub fn take(&mut self, now: Instant) -> Step {
        self.advance(now);
        // Apply at most one 30 Hz frame of each active velocity. A brief gesture
        // keeps its full travel even when another axis was held throughout a stall.
        let mut motion = std::mem::take(&mut self.motion);
        for (delta, seconds) in motion.iter_mut().zip(std::mem::take(&mut self.active_seconds)) {
            *delta /= (seconds * 30.0).max(1.0);
        }
        let [right, down, pull, twist, tilt, roll] = motion;
        Step {
            motion: [right, down, pull, twist],
            tilt_roll: [tilt, roll],
            pressed: std::mem::take(&mut self.pressed),
            moving: self.velocity != [0.0; 6],
        }
    }
}

/// The integrated input since the preceding frame.
#[derive(Default, Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Step {
    /// Right, down, pull, twist in full-deflection seconds.
    pub motion: [f64; 4],
    /// Rotations around the physical X and Y axes in full-deflection seconds, zero for a flat view.
    pub tilt_roll: [f64; 2],
    /// Button edges since the previous frame.
    pub pressed: u32,
    /// The device is still in motion and needs another frame.
    pub moving: bool,
}

/// A change about the center of a two-dimensional view.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ViewMotion {
    /// Movement of the artwork in logical screen points.
    pub pan: egui::Vec2,
    /// Multiplicative zoom factor.
    pub zoom: f64,
    /// Clockwise rotation in degrees.
    pub degrees: f64,
}

/// The host's focused editable control in this viewport, if any.
pub type FocusedField = fn(&egui::Context) -> Option<egui::Rect>;

impl Step {
    /// Convert a step to 2D object navigation at independent percentages of normal speed.
    /// Button presses are handled separately by the host.
    pub fn view(self, pan_percent: f64, zoom_percent: f64, rotate: bool) -> Option<ViewMotion> {
        let [x, down, pull, turn] = self.motion;
        let twist = if rotate { turn } else { 0.0 };
        if [x, down, pull, twist] == [0.0; 4] {
            return None;
        }
        let sensitivity = |percent: f64| percent.clamp(10.0, 250.0) / 100.0;
        let pan_speed = 4335.9375 * sensitivity(pan_percent);
        let zoom_speed = 2.925 * sensitivity(zoom_percent);
        Some(ViewMotion {
            pan: egui::vec2((x * pan_speed) as f32, (down * pan_speed) as f32),
            zoom: (pull * zoom_speed).exp(),
            degrees: twist * 120.0,
        })
    }

    /// Return canvas input to the app. Consume panel input here, including at list ends.
    pub fn route(self, ctx: &egui::Context, target: NavigationTarget, focused: FocusedField) -> Option<Self> {
        use egui::{MouseWheelSource, TouchPhase};
        // Craft UI reads the raw delta as a complete turn. egui discards the
        // delta on End, and point wheel movements avoid a second smoothing pass.
        let (viewport, bounds, phase, source) = match target {
            NavigationTarget::Canvas(_) => return Some(self),
            NavigationTarget::Scroll { viewport, bounds, .. } => (viewport, bounds, TouchPhase::End, MouseWheelSource::Trackpad),
            NavigationTarget::EguiScroll { viewport, bounds, .. } => (viewport, bounds, TouchPhase::Move, MouseWheelSource::Wheel),
        };
        let [x, down, ..] = self.motion;
        if x != 0.0 || down != 0.0 {
            let delta = egui::vec2(x as f32, down as f32) * (1800.0 / ctx.zoom_factor());
            let plugin = ctx.plugin_or_default::<PanelScroll>();
            let mut scroll = plugin.lock();
            scroll.focused = Some(focused);
            let event = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, modifiers: egui::Modifiers::NONE, phase, source };
            scroll.pending = Some((viewport, bounds, event));
            drop(scroll);
            ctx.request_repaint_of(viewport);
        }
        None
    }
}

/// True while the application or a non-minimized child window holds focus.
pub fn focused(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        (i.focused && i.viewport().minimized != Some(true))
            || i.raw.viewports.iter().any(|(id, v)| *id != egui::ViewportId::ROOT && v.focused == Some(true) && v.minimized != Some(true))
    })
}

/// The framework splits point scrolls between nested views at the start of the UI pass.
/// Hand it one step on the next pass of the hovered window, including native palettes.
/// Never inject OS events or move the pointer.
#[derive(Default)]
struct PanelScroll {
    pending: Option<(egui::ViewportId, egui::Rect, egui::Event)>,
    focused: Option<FocusedField>,
    editing: Option<(egui::ViewportId, egui::Rect)>,
}

impl egui::plugin::Plugin for PanelScroll {
    fn debug_name(&self) -> &'static str {
        "3D mouse panel scroll"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        // A focused value field can take the wheel to edit the document. Capture its bounds
        // here, since the input hook of a native child still sees the parent's focus.
        let ctx = ui.ctx();
        if ctx.input(|i| i.focused) {
            self.editing = self.focused.and_then(|get| get(ctx)).map(|rect| (ctx.viewport_id(), rect));
        }
    }

    fn input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let Some((viewport, bounds, event)) = self.pending.take_if(|p| p.0 == raw.viewport_id) else { return };
        // The cap was sampled before this window received its pointer events. Follow the
        // mouse within the same panel or dialog, but never send a queued wheel step to the
        // canvas. Clicks, keys and physical scrolling always win.
        if !raw.focused && !raw.viewports.values().any(|v| v.focused == Some(true)) {
            return;
        }
        let Some(mut at) = ctx.input_for(viewport, |i| if i.pointer.any_down() { None } else { i.pointer.hover_pos() }) else { return };
        for event in &raw.events {
            match event {
                egui::Event::PointerMoved(pos) => at = *pos,
                egui::Event::MouseMoved(_) => {}
                _ => return,
            }
        }
        if !bounds.contains(at) || self.editing.is_some_and(|(owner, rect)| owner == viewport && rect.contains(at)) {
            return;
        }
        raw.events.push(event);
    }
}

#[cfg(test)]
mod tests;
