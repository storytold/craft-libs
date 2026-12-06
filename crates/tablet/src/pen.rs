//! XInput2 tablet valuators → pen samples: pressure, tilt, barrel rotation, an airbrush's finger
//! wheel and the eraser end. Pure (no X calls), so it builds and tests on every platform; the
//! Linux reader queries the devices and feeds raw events here. [`crate::xi`] maps the pressure
//! alone.
//!
//! A pointer device with an "Abs Pressure" valuator is a pen (xf86-input-wacom,
//! xf86-input-libinput and Xwayland all label their axes with the standard atom names), unless its
//! XInput type is a touchpad's or a touchscreen's, or its type or name contains "cursor", "puck"
//! or "mouse". Its valuators map to a [`Sample`]:
//!
//! - "Abs Pressure", scaled from the valuator's range to 0..1;
//! - "Abs Tilt X" and "Abs Tilt Y" (a pen that has both), in degrees as they are when the range
//!   fits in ±90, otherwise scaled to ±[`TILT_DEGREES`];
//! - "Abs Rotary Z" (the barrel rotation of an Art Pen), scaled to a turn with the middle of the
//!   range at 0°;
//! - "Abs Wheel" or "Abs Throttle" (the finger wheel of an airbrush pen, as xf86-input-wacom and
//!   xf86-input-libinput label it), scaled from the valuator's range to 0..1. A tablet pad's wheel
//!   is on a device without a pressure axis, which is not read.
//!
//! Limits of what XInput tells apart:
//!
//! - Xwayland lists "Abs Wheel" for every pen and sends the sum of the barrel rotation and the
//!   finger wheel on it, and lists no rotation valuator, so a pen Xwayland lists reads neither a
//!   wheel nor a rotation (`wheel` is `None` and `rotation` 0).
//! - xf86-input-wacom sends both an Art Pen's barrel rotation and an airbrush's wheel on "Abs
//!   Wheel". Only a device whose type or name contains "airbrush" reads that axis as a wheel.
//!   "Abs Throttle" remains available as an airbrush slider.
//! - xf86-input-libinput 1.5.0 multiplies rotation in degrees by the advertised axis maximum,
//!   and the X server clips it. Devices whose names end in " (0x...)" with a nonempty hex tool
//!   serial keep no "Abs Rotary Z" axis and read rotation 0. This name suffix identifies libinput
//!   tools even when their XInput type is "ERASER" or unavailable; "TABLET" alone does not.
//! - Tilt is read from the unclipped raw value ([`State::handle_raw`]), since the X server clips
//!   values to the advertised range, which Xwayland sets narrower than a pen can tilt.
//!
//! The X server lists a pen's eraser end as a device of its own, whose name or XInput type contains
//! "eraser" (xf86-input-wacom's "… Pen eraser" of type `ERASER`, xf86-input-libinput's
//! "… Eraser (0x…)" of type `ERASER`, Xwayland's "xwayland-tablet eraser:N"). Its samples have
//! [`Sample::eraser`] set.
//!
//! Raw events only carry the valuators that changed, so the last value of each axis of each pen is
//! kept; an axis the pen has that no event has carried yet reads 0 (upright, unturned), and an axis
//! it lacks reads nothing. The wheel reads nothing until an event carries it.

use std::collections::{HashMap, HashSet};

use crate::xi::{MAX_AXES, MAX_DEVICES};

/// The tilt of a valuator whose range does not fit in ±90 (so does not give degrees), at the ends
/// of its range.
pub const TILT_DEGREES: f64 = 60.0;

/// The XInput types of finger devices (`XI_TOUCHPAD` and `XI_TOUCHSCREEN`): xf86-input-evdev labels
/// a touchpad's or a touchscreen's pressure axis "Abs Pressure" too, and they are not pens.
const FINGER_TYPES: &[&str] = &["TOUCHPAD", "TOUCHSCREEN"];

/// Parts of XInput type names (lowercase) that name a pen's tip, not its eraser end.
const TIP_TYPES: &[&str] = &["stylus", "airbrush"];

/// Parts of XInput type names or device names (lowercase) that name a tablet's puck or lens cursor:
/// xf86-input-libinput gives them a pressure axis that reads nothing, and they are not pens.
const PUCK_TYPES: &[&str] = &["cursor", "puck", "mouse"];

/// Which pen axis a valuator carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisKind {
    Pressure,
    TiltX,
    TiltY,
    Rotation,
    Wheel,
}

impl AxisKind {
    /// The kind of the valuator labeled `label`, if it is one of a pen's.
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "Abs Pressure" => Some(Self::Pressure),
            "Abs Tilt X" => Some(Self::TiltX),
            "Abs Tilt Y" => Some(Self::TiltY),
            "Abs Rotary Z" => Some(Self::Rotation),
            // xf86-input-libinput labels an airbrush's slider "Abs Throttle".
            "Abs Wheel" | "Abs Throttle" => Some(Self::Wheel),
            _ => None,
        }
    }

    /// Where [`State`] keeps the last value of this axis.
    fn slot(self) -> usize {
        match self {
            Self::Pressure => 0,
            Self::TiltX => 1,
            Self::TiltY => 2,
            Self::Rotation => 3,
            Self::Wheel => 4,
        }
    }
}

/// A valuator of a pen: what it carries, its number in a raw event's valuator mask, and its range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub kind: AxisKind,
    /// Index into a raw event's valuator mask.
    pub number: u16,
    pub min: f64,
    pub max: f64,
}

impl Axis {
    /// A raw value of this valuator as a pressure of 0..1, a tilt in degrees (−90..90), a rotation
    /// in degrees (−180..180, the middle of the range at 0) or a wheel of 0..1. A value that is not
    /// a number is a mouse's pressure, 1, a tilt or rotation of 0, or a wheel half way.
    pub fn map(&self, v: f64) -> f32 {
        if !v.is_finite() {
            return match self.kind {
                AxisKind::Pressure => 1.0,
                AxisKind::Wheel => 0.5,
                _ => 0.0,
            };
        }
        let span = self.max - self.min;
        let unit = if span.is_finite() && span > 0.0 { (v - self.min) / span } else { v };
        let unit = unit.clamp(0.0, 1.0);
        match self.kind {
            AxisKind::Pressure | AxisKind::Wheel => unit as f32,
            AxisKind::TiltX | AxisKind::TiltY if self.min >= -90.0 && self.max <= 90.0 && span > 0.0 => v.clamp(-90.0, 90.0) as f32,
            AxisKind::TiltX | AxisKind::TiltY => ((unit * 2.0 - 1.0) * TILT_DEGREES) as f32,
            AxisKind::Rotation => ((unit - 0.5) * 360.0) as f32,
        }
    }
}

/// A slave pointer device the X server lists.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: u16,
    /// The name the X server lists, so that another device under the same id compares unequal.
    pub name: String,
    /// The pen's valuators: a pen has a pressure valuator; a mouse, a touchpad or a touchscreen
    /// has none (and keeps none).
    pub axes: Vec<Axis>,
    /// The eraser end of a pen: its name or its XInput type contains "eraser", in any case.
    pub eraser: bool,
}

impl Device {
    /// From what the X server lists for the device: its name and each valuator's (number, label,
    /// min, max) (`XIQueryDevice`), and its XInput type name (`ListInputDevices`), if known.
    pub fn new(id: u16, name: &str, kind: Option<&str>, valuators: impl IntoIterator<Item = (u16, String, f64, f64)>) -> Self {
        let finger = kind.is_some_and(|k| FINGER_TYPES.contains(&k));
        let names = || [Some(name), kind].into_iter().flatten().map(str::to_ascii_lowercase);
        let puck = names().any(|s| PUCK_TYPES.iter().any(|t| s.contains(t)));
        let airbrush = names().any(|s| s.contains("airbrush"));
        let libinput = name
            .strip_suffix(')')
            .and_then(|s| s.rsplit_once(" (0x"))
            .is_some_and(|(_, serial)| !serial.is_empty() && serial.bytes().all(|b| b.is_ascii_hexdigit()));
        // Xwayland's "Abs Wheel" mixes the barrel rotation into the wheel.
        let xwayland = names().any(|s| s.starts_with("xwayland-"));
        let mut axes: Vec<Axis> = Vec::new();
        for (number, label, min, max) in valuators.into_iter().take(MAX_AXES) {
            // The first valuator of each kind.
            if let Some(kind) = AxisKind::from_label(&label)
                && usize::from(number) < MAX_AXES
                && !(xwayland && kind == AxisKind::Wheel)
                && !(libinput && kind == AxisKind::Rotation)
                && (label != "Abs Wheel" || airbrush)
                && !axes.iter().any(|a| a.kind == kind)
            {
                axes.push(Axis { kind, number, min, max });
            }
        }
        if finger || puck || !axes.iter().any(|a| a.kind == AxisKind::Pressure) {
            axes.clear();
        }
        // A type that names the end decides; the name decides only for a type that doesn't.
        let kind_lower = kind.map(str::to_ascii_lowercase);
        let eraser = match kind_lower.as_deref() {
            Some(k) if k.contains("eraser") => true,
            Some(k) if TIP_TYPES.iter().any(|t| k.contains(t)) => false,
            _ => name.to_ascii_lowercase().contains("eraser"),
        };
        Self { id, name: name.to_string(), axes, eraser }
    }

    /// The valuator of `kind`, if the device is a pen that has one.
    pub fn axis(&self, kind: AxisKind) -> Option<&Axis> {
        self.axes.iter().find(|a| a.kind == kind)
    }

    /// A pen: a device with a pressure valuator.
    pub fn is_pen(&self) -> bool {
        !self.axes.is_empty()
    }
}

/// One reading of a pen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    /// 0..=1.
    pub pressure: f32,
    /// Tilt toward +x and +y in radians (0 for a pen without both tilt valuators).
    pub tilt: [f32; 2],
    /// Barrel rotation in radians, −π..π (0 for a pen without a rotation valuator).
    pub rotation: f32,
    /// The eraser end of the pen.
    pub eraser: bool,
    /// An airbrush pen's finger wheel, 0..=1, once an event has carried it.
    pub wheel: Option<f32>,
}

/// What a raw event means for the pen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Update {
    /// An event from a device this module doesn't know (a master, or one added since).
    Keep,
    /// `Some(sample)` for a pen, `None` for another pointer.
    Set(Option<Sample>),
}

/// The pointer devices and the last values of each pen's axes.
#[derive(Debug, Default)]
pub struct State {
    devices: HashMap<u16, Device>,
    last: HashMap<u16, [Option<f32>; 5]>,
    /// The pens an event has come from since they were listed.
    heard: HashSet<u16>,
}

impl State {
    /// Replaces the device list (on start and on hierarchy or device changes). A device keeps its
    /// last values only while it is listed unchanged: another device under the same id, or a
    /// changed range, starts without them.
    pub fn set_devices(&mut self, devices: impl IntoIterator<Item = Device>) {
        let devices: HashMap<u16, Device> = devices.into_iter().take(MAX_DEVICES).map(|d| (d.id, d)).collect();
        let unchanged = |id: &u16| devices.get(id).is_some_and(|d| self.devices.get(id) == Some(d));
        self.last.retain(|id, _| unchanged(id));
        self.heard.retain(|id| unchanged(id));
        self.devices = devices;
    }

    /// The names of the pens listed, by device id, for an app's log.
    pub fn pen_names(&self) -> Vec<&str> {
        let mut pens: Vec<&Device> = self.devices.values().filter(|d| d.is_pen()).collect();
        pens.sort_by_key(|d| d.id);
        pens.into_iter().map(|d| d.name.as_str()).collect()
    }

    /// The name of pen `id` when this is the first event from it since it was listed, for an app's
    /// log: it tells whether the pen's events reach the app at all.
    pub fn first_event(&mut self, id: u16) -> Option<&str> {
        let device = self.devices.get(&id).filter(|d| d.is_pen())?;
        self.heard.insert(id).then_some(device.name.as_str())
    }

    /// A raw motion or button event from slave device `id` with its changed valuators.
    pub fn handle(&mut self, id: u16, valuators: impl IntoIterator<Item = (u16, f64)>) -> Update {
        self.handle_raw(id, valuators.into_iter().map(|(n, v)| (n, v, v)))
    }

    /// Like [`State::handle`], with each valuator's value as the event's `axisvalues` and
    /// `axisvalues_raw` give it: (number, value, raw value). Tilt is read from the raw value, which
    /// the X server has not clipped to the valuator's advertised range.
    pub fn handle_raw(&mut self, id: u16, valuators: impl IntoIterator<Item = (u16, f64, f64)>) -> Update {
        let Some(device) = self.devices.get(&id) else { return Update::Keep };
        if !device.is_pen() {
            return Update::Set(None);
        }
        let last = self.last.entry(id).or_default();
        for (number, v, raw) in valuators {
            for axis in device.axes.iter().filter(|a| a.number == number) {
                let v = if matches!(axis.kind, AxisKind::TiltX | AxisKind::TiltY) && raw.is_finite() { raw } else { v };
                if let Some(slot) = last.get_mut(axis.kind.slot()) {
                    *slot = Some(axis.map(v));
                }
            }
        }
        // An axis the pen has reads 0 until an event carries it; one it lacks reads nothing. The
        // wheel reads nothing until an event carries it.
        let value = |kind: AxisKind| device.axis(kind).map(|_| last.get(kind.slot()).copied().flatten().unwrap_or(0.0));
        // The valuators give degrees; samples are in radians.
        let tilt = value(AxisKind::TiltX).zip(value(AxisKind::TiltY)).map_or([0.0, 0.0], |(x, y)| [x.to_radians(), y.to_radians()]);
        Update::Set(Some(Sample {
            pressure: value(AxisKind::Pressure).unwrap_or(0.0),
            tilt,
            rotation: value(AxisKind::Rotation).map_or(0.0, f32::to_radians),
            eraser: device.eraser,
            wheel: device.axis(AxisKind::Wheel).and_then(|_| last.get(AxisKind::Wheel.slot()).copied().flatten()),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xi::valuators;

    /// The valuators of a Wacom pen as the X server lists them: x and y, pressure from 0 to
    /// 65,535, tilt in degrees, and an Art Pen's barrel rotation.
    fn pen_valuators() -> Vec<(u16, String, f64, f64)> {
        vec![
            (0, "Abs X".to_string(), 0.0, 44704.0),
            (1, "Abs Y".to_string(), 0.0, 27940.0),
            (2, "Abs Pressure".to_string(), 0.0, 65535.0),
            (3, "Abs Tilt X".to_string(), -64.0, 63.0),
            (4, "Abs Tilt Y".to_string(), -64.0, 63.0),
            (5, "Abs Rotary Z".to_string(), -900.0, 899.0),
        ]
    }

    fn pen(id: u16) -> Device {
        Device::new(id, "Wacom Intuos Pro M Pen stylus", Some("STYLUS"), pen_valuators())
    }

    fn mouse(id: u16) -> Device {
        Device::new(id, "Logitech USB Optical Mouse", Some("MOUSE"), [(0, "Rel X".to_string(), -1.0, -1.0), (1, "Rel Y".to_string(), -1.0, -1.0)])
    }

    fn reading(pressure: f32, eraser: bool, tilt: [f32; 2], rotation: f32, wheel: Option<f32>) -> Sample {
        Sample { pressure, tilt, rotation, eraser, wheel }
    }

    fn sample(update: Update) -> Sample {
        match update {
            Update::Set(Some(s)) => s,
            other => panic!("expected a pen, got {other:?}"),
        }
    }

    #[test]
    fn pens_report_samples_and_other_pointers_mean_a_mouse() {
        let mut st = State::default();
        st.set_devices([pen(9), mouse(12)]);
        assert_eq!(sample(st.handle(9, [(0, 100.0), (2, 32767.5)])).pressure, 0.5);
        assert_eq!(sample(st.handle(9, [(0, 200.0)])).pressure, 0.5, "a move without pressure keeps it");
        assert_eq!(st.handle(12, [(0, 3.0)]), Update::Set(None));
        assert_eq!(st.handle(2, [(2, 3.0)]), Update::Keep, "an unknown device changes nothing");
        st.set_devices([pen(9), pen(10)]);
        assert_eq!(sample(st.handle(10, [(0, 5.0)])).pressure, 0.0, "a pen whose first event carries no pressure is hovering");
    }

    #[test]
    fn a_device_with_an_abs_pressure_valuator_is_a_pen() {
        assert_eq!(pen(9).axis(AxisKind::Pressure), Some(&Axis { kind: AxisKind::Pressure, number: 2, min: 0.0, max: 65535.0 }));
        assert_eq!(pen(9).axes.len(), 4, "pressure, tilt and rotation");
        assert!(!mouse(12).is_pen());
        let pad = Device::new(13, "Wacom Intuos Pro M Pad pad", Some("PAD"), [(5, "Abs Wheel".to_string(), 0.0, 71.0)]);
        assert!(!pad.is_pen() && pad.axes.is_empty(), "a tablet's pad is no pen");
        let far = Device::new(14, "", Some("STYLUS"), [(MAX_AXES as u16, "Abs Pressure".to_string(), 0.0, 1.0)]);
        assert!(!far.is_pen(), "valuator numbers past the limit are ignored");
        let tilt_only = Device::new(14, "", Some("STYLUS"), [(3, "Abs Tilt X".to_string(), -64.0, 63.0), (4, "Abs Tilt Y".to_string(), -64.0, 63.0)]);
        assert!(!tilt_only.is_pen() && tilt_only.axes.is_empty(), "no pressure, no pen");
        // The types libinput and Xwayland give pens, and a device whose type wasn't listed.
        for kind in [Some("TABLET"), Some("ERASER"), Some("xwayland-tablet stylus"), None] {
            assert!(Device::new(15, "", kind, pen_valuators()).is_pen(), "{kind:?}");
        }
        // xf86-input-evdev labels a touchpad's and a touchscreen's finger pressure "Abs Pressure".
        for kind in ["TOUCHPAD", "TOUCHSCREEN"] {
            assert!(Device::new(16, "", Some(kind), pen_valuators()).axes.is_empty(), "{kind}");
        }
    }

    #[test]
    fn an_eraser_device_is_named_so() {
        let erasers = [
            ("Wacom Intuos Pro M Pen eraser", Some("ERASER")),
            ("HUION Kamvas Pen Eraser (0x1)", Some("ERASER")),
            ("xwayland-tablet eraser:16", Some("xwayland-tablet eraser")),
            ("Wacom Intuos Pro M Pen eraser", None),
            ("Tablet Pen (0x2)", Some("ERASER")),
        ];
        for (name, kind) in erasers {
            let d = Device::new(10, name, kind, pen_valuators());
            assert!(d.eraser && d.is_pen(), "{name} ({kind:?})");
        }
        let tips = [
            ("Wacom Intuos Pro M Pen stylus", Some("STYLUS")),
            ("HUION Kamvas Pen Pen (0x1)", Some("STYLUS")),
            ("xwayland-tablet stylus:16", Some("xwayland-tablet stylus")),
            ("Logitech USB Optical Mouse", Some("MOUSE")),
            ("", None),
        ];
        for (name, kind) in tips {
            assert!(!Device::new(9, name, kind, pen_valuators()).eraser, "{name} ({kind:?})");
        }
        // A type that names the tip outweighs a name with "eraser" in it.
        assert!(!Device::new(9, "Eraser-shaped pen", Some("STYLUS"), pen_valuators()).eraser);
    }

    #[test]
    fn tilt_is_read_from_the_unclipped_raw_value() {
        let mut st = State::default();
        st.set_devices([pen(9)]);
        // The X server clipped 70° to the advertised 63°; the raw value keeps 70°.
        let s = sample(st.handle_raw(9, [(2, 32767.5, 32767.5), (3, 63.0, 70.0), (4, -64.0, f64::NAN)]));
        assert_eq!(s.tilt, [70.0f32.to_radians(), (-64.0f32).to_radians()]);
        assert_eq!(s.pressure, 0.5, "pressure is read from the clipped value");
    }

    #[test]
    fn the_eraser_device_sets_the_eraser_end() {
        let mut st = State::default();
        st.set_devices([pen(9), Device::new(10, "Wacom Intuos Pro M Pen eraser", Some("ERASER"), pen_valuators()), mouse(12)]);
        assert_eq!(st.handle(9, [(2, 32767.5)]), Update::Set(Some(reading(0.5, false, [0.0, 0.0], 0.0, None))));
        // Turned over, the pen hovers with its eraser end: the eraser device's first event, with
        // no pressure yet.
        assert_eq!(st.handle(10, [(0, 100.0)]), Update::Set(Some(reading(0.0, true, [0.0, 0.0], 0.0, None))));
        let end = sample(st.handle(10, [(2, 65535.0)]));
        assert_eq!((end.eraser, end.pressure), (true, 1.0));
        // Back to the tip, with the tip's own last pressure.
        let tip = sample(st.handle(9, [(0, 200.0)]));
        assert_eq!((tip.eraser, tip.pressure), (false, 0.5));
        assert_eq!(st.handle(12, [(0, 3.0)]), Update::Set(None));
    }

    #[test]
    fn a_pens_tilt_and_rotation_go_into_the_sample() {
        let mut st = State::default();
        let pressure_only = Device::new(10, "", Some("STYLUS"), pen_valuators().into_iter().take(3));
        let one_tilt = Device::new(11, "", Some("STYLUS"), pen_valuators().into_iter().take(4));
        st.set_devices([pen(9), pressure_only, one_tilt]);
        let s = sample(st.handle(9, valuators(&[0b11_1100], &[32767.5, -30.0, 45.0, 0.0])));
        assert_eq!((s.pressure, s.tilt), (0.5, [(-30.0f32).to_radians(), 45.0f32.to_radians()]));
        assert!(s.rotation < 0.2f32.to_radians(), "{s:?}");
        // A quarter of the range back is a quarter turn back; the tilt stays as it was.
        let s = sample(st.handle(9, [(5, -450.0)]));
        assert_eq!(s.tilt, [(-30.0f32).to_radians(), 45.0f32.to_radians()]);
        assert!((s.rotation - (-90.0f32).to_radians()).abs() < 0.2f32.to_radians(), "{s:?}");
        // A pen with no tilt or rotation valuators, or with one tilt valuator only, reads none.
        assert_eq!(st.handle(10, [(2, 65535.0)]), Update::Set(Some(reading(1.0, false, [0.0, 0.0], 0.0, None))));
        assert_eq!(sample(st.handle(11, [(2, 65535.0), (3, 20.0)])).tilt, [0.0, 0.0]);
        // A pen whose tilt and rotation no event has carried yet is upright and unturned.
        let mut fresh = State::default();
        fresh.set_devices([pen(9)]);
        assert_eq!(fresh.handle(9, [(2, 0.0)]), Update::Set(Some(reading(0.0, false, [0.0, 0.0], 0.0, None))));
    }

    #[test]
    fn tilt_ranges_that_are_not_degrees_are_scaled() {
        let d = Device::new(
            1,
            "",
            None,
            [(2, "Abs Pressure".into(), 0.0, 1023.0), (3, "Abs Tilt X".into(), 0.0, 127.0), (4, "Abs Tilt Y".into(), -1000.0, 1000.0)],
        );
        let mut st = State::default();
        st.set_devices([d]);
        assert_eq!(sample(st.handle(1, [(3, 127.0), (4, -1000.0)])).tilt, [60.0f32.to_radians(), (-60.0f32).to_radians()]);
    }

    #[test]
    fn libinput_tool_serials_disable_the_clipped_rotation_axis() {
        for (name, kind) in [
            ("Wacom Art Pen (0x1)", Some("TABLET")),
            ("Wacom Art Pen Eraser (0xAb12)", Some("ERASER")),
            ("Tablet Pen (0x0)", None),
            ("Tablet Pen (0xdeadBEEF)", Some("STYLUS")),
        ] {
            let d = Device::new(9, name, kind, pen_valuators());
            assert!(d.is_pen(), "{name}");
            assert!(d.axis(AxisKind::Rotation).is_none(), "{name}");
            let mut st = State::default();
            st.set_devices([d]);
            for angle in [15.0, 45.0, 90.0] {
                let s = sample(st.handle_raw(9, [(2, 32767.5, 32767.5), (5, 899.0, angle * 899.0)]));
                assert_eq!(s.rotation, 0.0, "{name}: {angle}");
                assert_eq!(s.pressure, 0.5);
            }
        }
        for name in ["Tablet Pen", "Tablet Pen (0x)", "Tablet Pen (0xxyz)", "Tablet Pen (0x1) stylus"] {
            let d = Device::new(9, name, Some("TABLET"), pen_valuators());
            assert!(d.axis(AxisKind::Rotation).is_some(), "{name}");
        }
    }

    #[test]
    fn tablet_pucks_with_dummy_pressure_are_not_pens() {
        for (name, kind) in [
            ("Tablet Tool (0x1)", Some("CURSOR")),
            ("Tablet Tool", Some("PUCK")),
            ("Tablet Tool", Some("MOUSE")),
            ("xwayland-tablet cursor:16", Some("xwayland-tablet cursor")),
            ("xwayland-tablet cursor:16", None),
            ("Tablet Lens Cursor (0x1)", Some("TABLET")),
            ("Tablet Puck", None),
            ("Tablet Mouse (0x2)", Some("TABLET")),
        ] {
            let d = Device::new(9, name, kind, pen_valuators());
            assert!(!d.is_pen(), "{name} ({kind:?})");
            assert!(d.axes.is_empty(), "{name} ({kind:?})");
            let mut st = State::default();
            st.set_devices([pen(10), d]);
            assert!(matches!(st.handle(10, [(2, 32767.5)]), Update::Set(Some(_))));
            assert_eq!(st.handle(9, [(2, 32767.5)]), Update::Set(None), "{name} ({kind:?})");
        }
    }

    #[test]
    fn only_airbrush_devices_read_abs_wheel() {
        let mut v = pen_valuators();
        v.push((6, "Abs Wheel".to_string(), 0.0, 1023.0));
        for (name, kind, wheel) in [
            ("Wacom Tool", Some("AIRBRUSH"), Some(0.25)),
            ("Wacom airbrush", None, Some(0.25)),
            ("Wacom AIRBRUSH", Some("STYLUS"), Some(0.25)),
            ("Wacom Art Pen", Some("STYLUS"), None),
            ("Wacom Tool", None, None),
            ("xwayland-tablet airbrush:16", Some("AIRBRUSH"), None),
        ] {
            let d = Device::new(9, name, kind, v.clone());
            assert_eq!(d.axis(AxisKind::Wheel).is_some(), wheel.is_some(), "{name} ({kind:?})");
            let mut st = State::default();
            st.set_devices([d]);
            assert_eq!(sample(st.handle(9, [(6, 255.75)])).wheel, wheel, "{name} ({kind:?})");
        }
        let mut v = pen_valuators();
        v.push((6, "Abs Wheel".to_string(), 0.0, 1023.0));
        v.push((7, "Abs Throttle".to_string(), 0.0, 1023.0));
        let mut st = State::default();
        st.set_devices([Device::new(9, "Tablet Pen (0x1)", Some("TABLET"), v)]);
        assert_eq!(sample(st.handle(9, [(6, 1023.0)])).wheel, None);
        assert_eq!(sample(st.handle(9, [(7, 255.75)])).wheel, Some(0.25));
    }

    #[test]
    fn an_airbrush_wheel_goes_into_the_sample() {
        let mut v = pen_valuators();
        v.push((6, "Abs Wheel".to_string(), 0.0, 1023.0));
        let airbrush = Device::new(9, "Wacom Intuos Pro M Airbrush", Some("AIRBRUSH"), v.clone());
        let stylus = Device::new(11, "Wacom Intuos Pro M Pen stylus", Some("STYLUS"), v.clone());
        let pad = Device::new(13, "Wacom Intuos Pro M Pad pad", Some("PAD"), [(6, "Abs Wheel".to_string(), 0.0, 71.0)]);
        let xwayland = Device::new(14, "xwayland-tablet stylus:16", Some("xwayland-tablet stylus"), v);
        let mut st = State::default();
        assert!(stylus.axis(AxisKind::Wheel).is_none());
        st.set_devices([airbrush, pad, pen(10), stylus, xwayland]);
        assert_eq!(sample(st.handle(9, [(2, 32767.5)])).wheel, None, "no event has carried the wheel yet");
        assert_eq!(sample(st.handle(9, [(6, 255.75)])).wheel, Some(0.25));
        assert_eq!(sample(st.handle(9, [(6, 5000.0)])).wheel, Some(1.0), "clamped to the range");
        assert_eq!(sample(st.handle(9, [(2, 100.0)])).wheel, Some(1.0), "kept while other valuators move");
        assert_eq!(st.handle(13, [(6, 30.0)]), Update::Set(None), "the pad is not a pen");
        assert_eq!(sample(st.handle(10, [(6, 512.0)])).wheel, None, "a pen without the valuator");
        assert_eq!(sample(st.handle(11, [(6, 512.0)])).wheel, None, "a stylus wheel may be barrel rotation");
        assert_eq!(sample(st.handle(14, [(6, 512.0)])).wheel, None, "Xwayland mixes the barrel rotation into the wheel");
        // xf86-input-libinput's airbrush slider.
        let mut v = pen_valuators();
        v.push((6, "Abs Throttle".to_string(), 0.0, 1023.0));
        st.set_devices([Device::new(15, "Wacom Airbrush (0x1)", Some("TABLET"), v)]);
        assert_eq!(sample(st.handle(15, [(6, 255.75)])).wheel, Some(0.25));
    }

    #[test]
    fn a_device_replaced_under_the_same_id_starts_without_the_old_pose() {
        let mut st = State::default();
        st.set_devices([pen(9)]);
        let _ = st.handle(9, [(3, -30.0), (4, 45.0), (5, -450.0)]);
        st.set_devices([pen(9)]);
        assert_eq!(sample(st.handle(9, [(2, 0.0)])).tilt, [(-30.0f32).to_radians(), 45.0f32.to_radians()]);
        st.set_devices([Device::new(9, "HUION Kamvas Pen Pen (0x1)", Some("STYLUS"), pen_valuators())]);
        assert_eq!(st.handle(9, [(2, 0.0)]), Update::Set(Some(reading(0.0, false, [0.0, 0.0], 0.0, None))));
    }

    #[test]
    fn hostile_device_data_gives_samples_within_range() {
        let ranges = [(5.0, 5.0), (1.0, -1.0), (f64::NEG_INFINITY, f64::INFINITY), (f64::NAN, f64::NAN), (90.0, -90.0)];
        for (min, max) in ranges {
            let mut st = State::default();
            let labels = ["Abs Pressure", "Abs Tilt X", "Abs Tilt Y", "Abs Rotary Z"];
            st.set_devices([Device::new(1, "", None, (2..).zip(labels).map(|(n, l)| (n, l.to_string(), min, max)))]);
            for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::MIN, -0.0, 1e300, 0.5] {
                let s = sample(st.handle(1, (2..6).map(|n| (n, v))));
                assert!((0.0..=1.0).contains(&s.pressure), "{min}..{max}: {v} gave {s:?}");
                let quarter = std::f32::consts::FRAC_PI_2 + 1e-6;
                assert!(s.tilt.iter().all(|t| t.abs() <= quarter), "{min}..{max}: {v} gave {s:?}");
                assert!(s.rotation.abs() <= std::f32::consts::PI + 1e-6, "{min}..{max}: {v} gave {s:?}");
            }
        }
        let mut st = State::default();
        st.set_devices((0..2000u16).map(|i| Device::new(i, "", None, [])));
        assert!(st.devices.len() <= MAX_DEVICES);
        // Values for valuators the pen doesn't have are ignored.
        st.set_devices([pen(3)]);
        let s = sample(st.handle(3, valuators(&[u32::MAX; 2048], &[0.5; 4096]).collect::<Vec<_>>()));
        assert!(s.pressure < 0.001, "{}", s.pressure);
    }

    #[test]
    fn the_pens_listed_and_the_first_event_from_each_are_named() {
        let stylus = Device::new(11, "xwayland-tablet stylus:16", Some("xwayland-tablet stylus"), pen_valuators());
        let eraser = Device::new(12, "xwayland-tablet eraser:16", Some("xwayland-tablet eraser"), pen_valuators());
        let mut st = State::default();
        assert!(st.pen_names().is_empty());
        st.set_devices([eraser.clone(), mouse(4), stylus.clone()]);
        assert_eq!(st.pen_names(), ["xwayland-tablet stylus:16", "xwayland-tablet eraser:16"]);
        assert_eq!(st.first_event(11), Some("xwayland-tablet stylus:16"));
        assert_eq!(st.first_event(11), None, "once");
        assert_eq!(st.first_event(4), None, "a mouse");
        assert_eq!(st.first_event(99), None, "a device not listed");
        // Listed again unchanged: still heard. Another device under the same id: heard anew.
        st.set_devices([eraser.clone(), mouse(4), stylus]);
        assert_eq!(st.first_event(11), None);
        st.set_devices([eraser, mouse(4), pen(11)]);
        assert_eq!(st.first_event(11), Some("Wacom Intuos Pro M Pen stylus"));
    }
}
