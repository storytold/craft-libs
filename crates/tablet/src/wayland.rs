//! Wayland tablet v2 tool events → pen events. Pure (no Wayland calls), so it builds and tests on every platform; the
//! Linux reader feeds each tool's events to its own [`Tool`] and reports what [`Tool::frame`] returns.
//!
//! The protocol groups a tool's events into frames, so a [`Tool`] collects events and reports once per
//! `zwp_tablet_tool_v2.frame`:
//!
//! - `pressure`, normalized by the protocol to 0..=65535, scaled to 0..=1. A tool without the pressure capability (a
//!   puck or a lens cursor) reads 1, as a mouse does.
//! - `tilt`, in degrees toward +x and +y, as [`Sample::tilt`] in radians.
//! - `rotation`, in degrees clockwise from the tool's neutral position, as [`Sample::rotation`] in radians, −π..π.
//! - `slider` (an airbrush's finger wheel), −65535..=65535 with 0 in the middle, as [`Sample::wheel`] 0..=1 with the
//!   middle at 0.5. The wheel reads nothing until a slider event has carried it.
//! - A tool of type eraser sets [`Sample::eraser`].
//! - `motion` (surface-local logical coordinates), `down` and `up`, and the stylus buttons go into [`PenEvent`]: once a
//!   client binds the tablet protocol, compositors stop moving its pointer with the tool, so the app takes the pen's
//!   position, contact and buttons from these events.
//!
//! A tool reports nothing until it comes into proximity of one of the app's surfaces, and its last values carry over
//! from frame to frame while it stays there. Compositors send the app's other windows and client-side decorations
//! tablet events too, so a frame over another surface is reported with [`PenEvent::on_window`] unset and the surface's
//! id in [`PenEvent::surface`]. Leaving proximity reports `None` once.

use crate::pen::Sample;

pub mod pointer;

/// The largest pressure the protocol sends.
pub const PRESSURE_MAX: u32 = 65_535;

/// The largest slider position the protocol sends either way from the middle.
pub const SLIDER_MAX: i32 = 65_535;

/// [`PenEvent::buttons`]: the first stylus button (`BTN_STYLUS`).
pub const BUTTON_STYLUS: u8 = 1;
/// [`PenEvent::buttons`]: the second stylus button (`BTN_STYLUS2`).
pub const BUTTON_STYLUS2: u8 = 2;
/// [`PenEvent::buttons`]: the third stylus button (`BTN_STYLUS3`).
pub const BUTTON_STYLUS3: u8 = 4;

/// The Linux input event code of `BTN_STYLUS`.
const BTN_STYLUS: u32 = 0x14b;
/// The Linux input event code of `BTN_STYLUS2`.
const BTN_STYLUS2: u32 = 0x14c;
/// The Linux input event code of `BTN_STYLUS3`.
const BTN_STYLUS3: u32 = 0x149;

/// One frame of a tool over one of the app's surfaces.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PenEvent {
    /// Pressure, tilt, rotation, wheel and eraser end.
    pub sample: Sample,
    /// The tool is over the surface of the window the reader was started for.
    pub on_window: bool,
    /// The protocol id of the surface the tool is over (craft-wayland's `surface_id` gives a window's).
    pub surface: u32,
    /// Where the tool is, in the surface's logical coordinates, once a motion event has carried it.
    pub position: Option<[f64; 2]>,
    /// The tool is in logical contact with the tablet.
    pub down: bool,
    /// The stylus buttons held: [`BUTTON_STYLUS`], [`BUTTON_STYLUS2`] and [`BUTTON_STYLUS3`].
    pub buttons: u8,
}

/// The kind of a tool, from its `zwp_tablet_tool_v2.type`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolKind {
    /// A pen tip, brush, pencil, airbrush or finger.
    #[default]
    Tip,
    /// A pen's eraser end.
    Eraser,
}

/// The axes a tool can report, from its `zwp_tablet_tool_v2.capability` events. Only pressure changes what is read:
/// a tool without it reads pressure 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolAxis {
    Pressure,
    Tilt,
    Rotation,
    Slider,
}

/// The state of one tablet tool.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tool {
    kind: ToolKind,
    has_pressure: bool,
    /// In proximity of one of the app's surfaces.
    near: bool,
    /// Left proximity in this frame.
    leaving: bool,
    on_window: bool,
    surface: u32,
    pressure: f32,
    /// Degrees.
    tilt: [f32; 2],
    /// Degrees, −180..180.
    rotation: f32,
    wheel: Option<f32>,
    position: Option<[f64; 2]>,
    down: bool,
    buttons: u8,
}

impl Tool {
    /// Sets the tool's kind (`zwp_tablet_tool_v2.type`).
    pub fn set_kind(&mut self, kind: ToolKind) {
        self.kind = kind;
    }

    /// Records an axis the tool has (`zwp_tablet_tool_v2.capability`).
    pub fn add_axis(&mut self, axis: ToolAxis) {
        if axis == ToolAxis::Pressure {
            self.has_pressure = true;
        }
    }

    /// The tool came into proximity of the surface with protocol id `surface`: `on_window` when it is the window's own.
    /// Each visit starts with no pressure, no tilt or rotation, no wheel, no position, no contact and no buttons; the
    /// protocol sends the current values in the same frame.
    pub fn proximity_in(&mut self, surface: u32, on_window: bool) {
        let (kind, has_pressure) = (self.kind, self.has_pressure);
        *self = Self { kind, has_pressure, near: true, on_window, surface, ..Self::default() };
    }

    /// The tool left proximity or the surface.
    pub fn proximity_out(&mut self) {
        if self.near {
            self.near = false;
            self.leaving = true;
        }
    }

    /// The tool made logical contact.
    pub fn down(&mut self) {
        self.down = true;
    }

    /// The tool stopped making contact.
    pub fn up(&mut self) {
        self.down = false;
    }

    /// The tool moved to `x`, `y` in surface-local logical coordinates.
    pub fn motion(&mut self, x: f64, y: f64) {
        if x.is_finite() && y.is_finite() {
            self.position = Some([x, y]);
        }
    }

    /// Pressure, 0..=[`PRESSURE_MAX`].
    pub fn pressure(&mut self, value: u32) {
        self.pressure = (f64::from(value.min(PRESSURE_MAX)) / f64::from(PRESSURE_MAX)) as f32;
    }

    /// Tilt in degrees toward +x and +y.
    pub fn tilt(&mut self, x: f64, y: f64) {
        let degrees = |v: f64| if v.is_finite() { v.clamp(-90.0, 90.0) as f32 } else { 0.0 };
        self.tilt = [degrees(x), degrees(y)];
    }

    /// Rotation in degrees clockwise from the tool's neutral position.
    pub fn rotation(&mut self, degrees: f64) {
        let turned = if degrees.is_finite() { degrees.rem_euclid(360.0) } else { 0.0 };
        self.rotation = (if turned > 180.0 { turned - 360.0 } else { turned }) as f32;
    }

    /// The slider position, −[`SLIDER_MAX`]..=[`SLIDER_MAX`].
    pub fn slider(&mut self, position: i32) {
        let max = f64::from(SLIDER_MAX);
        self.wheel = Some(((f64::from(position) + max) / (2.0 * max)).clamp(0.0, 1.0) as f32);
    }

    /// A button with Linux input event code `button` was pressed or released. Buttons other than the three stylus
    /// buttons are not kept.
    pub fn button(&mut self, button: u32, pressed: bool) {
        let bit = match button {
            BTN_STYLUS => BUTTON_STYLUS,
            BTN_STYLUS2 => BUTTON_STYLUS2,
            BTN_STYLUS3 => BUTTON_STYLUS3,
            _ => return,
        };
        if pressed {
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
    }

    /// The end of a frame: `Some(Some(event))` while the tool is in proximity of any of the app's surfaces, with
    /// [`PenEvent::on_window`] set when that surface is the reader's window; `Some(None)` once when it has left
    /// proximity; and `None` when it is not near any of the app's surfaces and there is nothing to report.
    pub fn frame(&mut self) -> Option<Option<PenEvent>> {
        if self.leaving {
            self.leaving = false;
            self.down = false;
            self.buttons = 0;
            return Some(None);
        }
        if !self.near {
            return None;
        }
        let sample = Sample {
            pressure: if self.has_pressure { self.pressure } else { 1.0 },
            tilt: self.tilt.map(f32::to_radians),
            rotation: self.rotation.to_radians(),
            eraser: self.kind == ToolKind::Eraser,
            wheel: self.wheel,
        };
        Some(Some(PenEvent {
            sample,
            on_window: self.on_window,
            surface: self.surface,
            position: self.position,
            down: self.down,
            buttons: self.buttons,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol id of the window's surface in these tests.
    const WINDOW: u32 = 3;

    /// A pen tip with pressure, tilt and rotation, in proximity of the window.
    fn pen() -> Tool {
        let mut tool = Tool::default();
        tool.set_kind(ToolKind::Tip);
        for axis in [ToolAxis::Pressure, ToolAxis::Tilt, ToolAxis::Rotation] {
            tool.add_axis(axis);
        }
        tool.proximity_in(WINDOW, true);
        tool
    }

    fn event(tool: &mut Tool) -> PenEvent {
        match tool.frame() {
            Some(Some(event)) => event,
            other => panic!("expected a pen event, got {other:?}"),
        }
    }

    #[test]
    fn pressure_is_scaled_from_the_protocol_range() {
        let mut tool = pen();
        tool.pressure(0);
        assert_eq!(event(&mut tool).sample.pressure, 0.0);
        tool.pressure(32_768);
        assert!((event(&mut tool).sample.pressure - 0.5).abs() < 1e-4);
        tool.pressure(PRESSURE_MAX);
        assert_eq!(event(&mut tool).sample.pressure, 1.0);
    }

    #[test]
    fn a_frame_without_pressure_keeps_the_last_pressure() {
        let mut tool = pen();
        tool.pressure(PRESSURE_MAX / 4);
        let first = event(&mut tool).sample.pressure;
        tool.motion(10.0, 20.0);
        let next = event(&mut tool);
        assert_eq!(next.sample.pressure, first);
        assert_eq!(next.position, Some([10.0, 20.0]));
    }

    #[test]
    fn tilt_degrees_become_radians_toward_x_and_y() {
        let mut tool = pen();
        tool.tilt(-30.0, 45.0);
        assert_eq!(event(&mut tool).sample.tilt, [(-30.0f32).to_radians(), 45.0f32.to_radians()]);
        tool.tilt(120.0, f64::NAN);
        assert_eq!(event(&mut tool).sample.tilt, [90.0f32.to_radians(), 0.0], "past 90 is 90; not a number is upright");
    }

    #[test]
    fn rotation_is_read_clockwise_around_the_neutral_position() {
        let mut tool = pen();
        tool.rotation(90.0);
        assert_eq!(event(&mut tool).sample.rotation, 90.0f32.to_radians());
        tool.rotation(270.0);
        assert_eq!(event(&mut tool).sample.rotation, (-90.0f32).to_radians(), "past half a turn reads the other way");
        tool.rotation(-450.0);
        assert_eq!(event(&mut tool).sample.rotation, (-90.0f32).to_radians());
    }

    #[test]
    fn the_slider_is_the_wheel() {
        let mut tool = pen();
        tool.add_axis(ToolAxis::Slider);
        assert_eq!(event(&mut tool).sample.wheel, None, "no wheel until a slider event");
        tool.slider(-SLIDER_MAX);
        assert_eq!(event(&mut tool).sample.wheel, Some(0.0));
        tool.slider(0);
        assert_eq!(event(&mut tool).sample.wheel, Some(0.5));
        tool.slider(SLIDER_MAX);
        assert_eq!(event(&mut tool).sample.wheel, Some(1.0));
    }

    #[test]
    fn an_eraser_tool_sets_the_eraser_end() {
        let mut eraser = Tool::default();
        eraser.set_kind(ToolKind::Eraser);
        eraser.add_axis(ToolAxis::Pressure);
        eraser.proximity_in(WINDOW, true);
        eraser.pressure(PRESSURE_MAX);
        let sample = event(&mut eraser).sample;
        assert!(sample.eraser);
        assert_eq!(sample.pressure, 1.0);
        assert!(!event(&mut pen()).sample.eraser, "the tip is not the eraser");
    }

    #[test]
    fn a_tool_without_pressure_reads_full_pressure() {
        let mut puck = Tool::default();
        puck.proximity_in(WINDOW, true);
        puck.pressure(0);
        assert_eq!(event(&mut puck).sample.pressure, 1.0);
    }

    #[test]
    fn leaving_proximity_ends_the_pen_once() {
        let mut tool = pen();
        tool.down();
        tool.button(BTN_STYLUS, true);
        let pressed = event(&mut tool);
        assert_eq!((pressed.down, pressed.buttons), (true, BUTTON_STYLUS));
        tool.up();
        tool.proximity_out();
        assert_eq!(tool.frame(), Some(None));
        assert_eq!(tool.frame(), None, "nothing more until it comes back");
        tool.proximity_in(WINDOW, true);
        let back = event(&mut tool);
        assert_eq!((back.down, back.buttons, back.position, back.sample.pressure), (false, 0, None, 0.0), "a new visit starts clear");
    }

    #[test]
    fn a_tool_over_another_surface_is_reported_off_the_window() {
        let mut tool = pen();
        tool.pressure(PRESSURE_MAX);
        let over = event(&mut tool);
        assert_eq!((over.on_window, over.surface), (true, WINDOW));
        tool.proximity_in(WINDOW + 1, false);
        tool.motion(1.0, 2.0);
        let elsewhere = event(&mut tool);
        assert_eq!((elsewhere.on_window, elsewhere.surface, elsewhere.position), (false, WINDOW + 1, Some([1.0, 2.0])));
        assert_eq!(elsewhere.sample.pressure, 0.0, "the other surface starts its own visit");
    }

    #[test]
    fn events_before_proximity_in_are_ignored() {
        let mut tool = Tool::default();
        tool.add_axis(ToolAxis::Pressure);
        tool.pressure(PRESSURE_MAX);
        tool.tilt(30.0, 30.0);
        tool.motion(5.0, 5.0);
        tool.down();
        tool.button(BTN_STYLUS2, true);
        tool.slider(SLIDER_MAX);
        assert_eq!(tool.frame(), None);
        tool.proximity_in(WINDOW, true);
        assert_eq!(event(&mut tool), PenEvent { on_window: true, surface: WINDOW, ..PenEvent::default() });
    }

    #[test]
    fn stylus_buttons_are_kept_and_other_buttons_are_not() {
        let mut tool = pen();
        tool.button(BTN_STYLUS2, true);
        tool.button(BTN_STYLUS3, true);
        tool.button(0x110, true);
        assert_eq!(event(&mut tool).buttons, BUTTON_STYLUS2 | BUTTON_STYLUS3);
        tool.button(BTN_STYLUS2, false);
        assert_eq!(event(&mut tool).buttons, BUTTON_STYLUS3);
    }
}
