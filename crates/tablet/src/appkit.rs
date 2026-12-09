//! AppKit `NSEvent` tablet fields → [`Sample`](crate::Sample)s. Pure (no AppKit calls), so it is tested on
//! every platform; the `macos` module reads the fields (through `craft-appkit`) and feeds them here.
//! Moved from PhotoCraft (storytold/photocraft `crates/tablet/src/appkit.rs`).
//!
//! - Mouse down/up/dragged/moved events whose `subtype` is `NSEventSubtypeTabletPoint` come from
//!   a pen: `pressure` (0..1), `tilt` (-1..1 per axis), `rotation` (degrees) and `tangentialPressure` (-1..1, an
//!   airbrush pen's finger wheel) are valid.
//!   A mouse event with any other subtype is a mouse or trackpad: back to `None`. The pen's
//!   button-up reports pressure 0 and keeps the sample instead: it reaches the UI in the same
//!   frame as the stroke's last moves, which must keep the pressure they were drawn with.
//! - `NSEventTypeTabletPoint` events carry the same fields without a mouse event.
//! - `NSEventTypeTabletProximity` events (and mouse events with the proximity subtype) say a
//!   tool entered or left proximity and which one (`pointingDeviceType`: pen, eraser, cursor).
//!
//! Tilt: Apple's `NSEvent.tilt` page gives a negative y as a tilt "to the top" and a positive y as a tilt "to the
//! bottom" (<https://developer.apple.com/documentation/appkit/nsevent/tilt>), and W3C Pointer Events gives a positive
//! `tiltY` as "towards the user, in the direction of increasing Y values"
//! (<https://www.w3.org/TR/pointerevents/#dom-pointerevent-tilty>): the same sign, so y is kept as AppKit gives it.
//! Rotation: Apple's `NSEvent.rotation` page gives degrees but no direction; it is passed through as clockwise, as
//! W3C's `twist` is, until a pen on a Mac shows otherwise.

use crate::pen::Update;
use crate::w3c::Degrees;

/// `NSEventType` values (AppKit headers; stable since 10.0/10.4).
pub mod event_type {
    pub const LEFT_MOUSE_DOWN: usize = 1;
    pub const LEFT_MOUSE_UP: usize = 2;
    pub const RIGHT_MOUSE_DOWN: usize = 3;
    pub const RIGHT_MOUSE_UP: usize = 4;
    pub const MOUSE_MOVED: usize = 5;
    pub const LEFT_MOUSE_DRAGGED: usize = 6;
    pub const RIGHT_MOUSE_DRAGGED: usize = 7;
    pub const TABLET_POINT: usize = 23;
    pub const TABLET_PROXIMITY: usize = 24;
    pub const OTHER_MOUSE_DOWN: usize = 25;
    pub const OTHER_MOUSE_UP: usize = 26;
    pub const OTHER_MOUSE_DRAGGED: usize = 27;
}

/// `NSEventSubtype` values of mouse events.
pub mod subtype {
    pub const MOUSE: i16 = 0;
    pub const TABLET_POINT: i16 = 1;
    pub const TABLET_PROXIMITY: i16 = 2;
    pub const TOUCH: i16 = 3;
}

/// `NSPointingDeviceType` values.
pub mod device {
    pub const UNKNOWN: usize = 0;
    pub const PEN: usize = 1;
    pub const CURSOR: usize = 2;
    pub const ERASER: usize = 3;
}

/// AppKit reports tilt as -1..1 of the device's range. Wacom pens report about ±60° at the
/// extremes (Qt maps AppKit tilt the same way).
pub const TILT_DEGREES: f64 = 60.0;

/// The tablet-related fields of one `NSEvent`, read as plain values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct RawEvent {
    /// `NSEventType`.
    pub kind: usize,
    /// `subtype` (only meaningful for mouse events).
    pub subtype: i16,
    pub pressure: f32,
    /// `tilt` (x, y), each -1..1.
    pub tilt: (f64, f64),
    /// `rotation`, degrees.
    pub rotation: f32,
    /// `tangentialPressure`, -1..1.
    pub tangential: f32,
    /// `pointingDeviceType` (proximity events only).
    pub device: usize,
    /// `isEnteringProximity` (proximity events only).
    pub entering: bool,
}

/// The mask of event types [`State::handle`] maps (`NSEventMask` bits are `1 << type`).
pub fn event_mask() -> u64 {
    use event_type::{
        LEFT_MOUSE_DOWN, LEFT_MOUSE_DRAGGED, LEFT_MOUSE_UP, MOUSE_MOVED, OTHER_MOUSE_DOWN, OTHER_MOUSE_DRAGGED, OTHER_MOUSE_UP, RIGHT_MOUSE_DOWN,
        RIGHT_MOUSE_DRAGGED, RIGHT_MOUSE_UP, TABLET_POINT, TABLET_PROXIMITY,
    };
    [
        LEFT_MOUSE_DOWN,
        LEFT_MOUSE_UP,
        RIGHT_MOUSE_DOWN,
        RIGHT_MOUSE_UP,
        MOUSE_MOVED,
        LEFT_MOUSE_DRAGGED,
        RIGHT_MOUSE_DRAGGED,
        TABLET_POINT,
        TABLET_PROXIMITY,
        OTHER_MOUSE_DOWN,
        OTHER_MOUSE_UP,
        OTHER_MOUSE_DRAGGED,
    ]
    .iter()
    .fold(0u64, |m, t| m | 1u64.checked_shl(*t as u32).unwrap_or(0))
}

/// Pen state across events: which end is in proximity, and whether it has a finger wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct State {
    /// The tool in proximity is the eraser end.
    pub eraser: bool,
    /// The tool has reported a `tangentialPressure` other than 0 since it came near. AppKit gives 0 both for a pen
    /// without a wheel and for a wheel half way, so until then the sample has no wheel.
    pub wheels: bool,
}

impl State {
    /// Map one event.
    pub fn handle(&mut self, e: &RawEvent) -> Update {
        use event_type::{
            LEFT_MOUSE_DOWN, LEFT_MOUSE_DRAGGED, LEFT_MOUSE_UP, MOUSE_MOVED, OTHER_MOUSE_DOWN, OTHER_MOUSE_DRAGGED, OTHER_MOUSE_UP, RIGHT_MOUSE_DOWN,
            RIGHT_MOUSE_DRAGGED, RIGHT_MOUSE_UP, TABLET_POINT, TABLET_PROXIMITY,
        };
        let mouse = matches!(
            e.kind,
            LEFT_MOUSE_DOWN
                | LEFT_MOUSE_UP
                | RIGHT_MOUSE_DOWN
                | RIGHT_MOUSE_UP
                | MOUSE_MOVED
                | LEFT_MOUSE_DRAGGED
                | RIGHT_MOUSE_DRAGGED
                | OTHER_MOUSE_DOWN
                | OTHER_MOUSE_UP
                | OTHER_MOUSE_DRAGGED
        );
        if e.kind == TABLET_PROXIMITY || (mouse && e.subtype == subtype::TABLET_PROXIMITY) {
            return self.proximity(e);
        }
        if e.kind == TABLET_POINT || (mouse && e.subtype == subtype::TABLET_POINT) {
            // Lifting the tip reports pressure 0 (the next hover move says so too).
            if matches!(e.kind, LEFT_MOUSE_UP | RIGHT_MOUSE_UP | OTHER_MOUSE_UP) {
                return Update::Keep;
            }
            self.wheels |= e.tangential.is_finite() && e.tangential != 0.0;
            let mut sample = self.sample(e).sample();
            // -1..1 → 0..1; a value that is not a number is half way.
            sample.wheel = self.wheels.then(|| if e.tangential.is_finite() { (e.tangential.clamp(-1.0, 1.0) + 1.0) / 2.0 } else { 0.5 });
            return Update::Set(Some(sample));
        }
        if mouse { Update::Set(None) } else { Update::Keep }
    }

    fn proximity(&mut self, e: &RawEvent) -> Update {
        self.wheels = false;
        if !e.entering {
            self.eraser = false;
            return Update::Set(None);
        }
        // A puck (cursor) is a mouse as far as painting goes.
        if e.device == device::CURSOR {
            self.eraser = false;
            return Update::Set(None);
        }
        self.eraser = e.device == device::ERASER;
        // Hovering: no pressure yet, but the end in use is known (the eraser switch happens now).
        Update::Set(Some(Degrees { pressure: 0.0, tilt_x: 0.0, tilt_y: 0.0, rotation: 0.0, eraser: self.eraser }.sample()))
    }

    fn sample(&self, e: &RawEvent) -> Degrees {
        let tilt = |v: f64| if v.is_finite() { (v.clamp(-1.0, 1.0) * TILT_DEGREES) as f32 } else { 0.0 };
        Degrees {
            pressure: e.pressure,
            tilt_x: tilt(e.tilt.0),
            // AppKit's +y tilts to the bottom, towards the user, as W3C's does (module docs).
            tilt_y: tilt(e.tilt.1),
            rotation: e.rotation,
            eraser: self.eraser,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::w3c::tests::{close, degrees};

    fn pen(kind: usize, pressure: f32, tilt: (f64, f64), rotation: f32) -> RawEvent {
        RawEvent { kind, subtype: subtype::TABLET_POINT, pressure, tilt, rotation, ..Default::default() }
    }

    /// The sample an update sets, in degrees.
    fn set(u: Update) -> Option<Degrees> {
        match u {
            Update::Set(s) => s.map(degrees),
            Update::Keep => panic!("expected Set, got Keep"),
        }
    }

    fn d(pressure: f32, tilt_x: f32, tilt_y: f32, rotation: f32, eraser: bool) -> Degrees {
        Degrees { pressure, tilt_x, tilt_y, rotation, eraser }
    }

    #[test]
    fn tablet_mouse_events_carry_pressure_tilt_and_rotation() {
        let mut st = State::default();
        let s = set(st.handle(&pen(event_type::LEFT_MOUSE_DRAGGED, 0.5, (0.5, -0.25), 30.0))).unwrap();
        assert!(close(s, d(0.5, 30.0, -15.0, 30.0, false)), "{s:?}");
        let s = set(st.handle(&pen(event_type::TABLET_POINT, 0.8, (-1.0, 1.0), 0.0))).unwrap();
        assert!(close(s, d(0.8, -60.0, 60.0, 0.0, false)), "{s:?}");
    }

    /// The UI paints a frame's moves at the sample current when it runs, after AppKit dispatched
    /// all of the frame's events: a lift's pressure 0 must not thin the stroke's last moves.
    #[test]
    fn lifting_the_pen_keeps_the_strokes_pressure() {
        let mut st = State::default();
        assert!(set(st.handle(&pen(event_type::LEFT_MOUSE_DRAGGED, 0.7, (0.0, 0.0), 0.0))).is_some());
        for kind in [event_type::LEFT_MOUSE_UP, event_type::RIGHT_MOUSE_UP, event_type::OTHER_MOUSE_UP] {
            assert_eq!(st.handle(&pen(kind, 0.0, (0.0, 0.0), 0.0)), Update::Keep, "type {kind}");
        }
        // Hovering afterwards reports the pen with no pressure.
        let s = set(st.handle(&pen(event_type::MOUSE_MOVED, 0.0, (0.0, 0.0), 0.0))).unwrap();
        assert_eq!(s.pressure, 0.0);
        // A mouse's button-up is still a mouse.
        let e = RawEvent { kind: event_type::LEFT_MOUSE_UP, subtype: subtype::MOUSE, ..Default::default() };
        assert_eq!(st.handle(&e), Update::Set(None));
    }

    #[test]
    fn mouse_events_are_full_pressure_mice() {
        let mut st = State::default();
        for sub in [subtype::MOUSE, subtype::TOUCH, 99] {
            let e = RawEvent { kind: event_type::LEFT_MOUSE_DOWN, subtype: sub, pressure: 1.0, ..Default::default() };
            assert_eq!(st.handle(&e), Update::Set(None), "subtype {sub}");
        }
        // Unrelated event types (keys, scroll, pressure-trackpad) don't touch the sample.
        for kind in [0, 10, 22, 29, 34, usize::MAX] {
            assert_eq!(st.handle(&RawEvent { kind, ..Default::default() }), Update::Keep, "type {kind}");
        }
    }

    #[test]
    fn proximity_tracks_the_eraser_end() {
        let mut st = State::default();
        let prox = |device, entering| RawEvent { kind: event_type::TABLET_PROXIMITY, device, entering, ..Default::default() };
        let s = set(st.handle(&prox(device::ERASER, true))).unwrap();
        assert!(s.eraser && s.pressure == 0.0);
        assert!(set(st.handle(&pen(event_type::LEFT_MOUSE_DOWN, 0.4, (0.0, 0.0), 0.0))).unwrap().eraser);
        assert_eq!(st.handle(&prox(device::ERASER, false)), Update::Set(None));
        assert!(!st.eraser);
        assert!(!set(st.handle(&prox(device::PEN, true))).unwrap().eraser);
        assert!(!set(st.handle(&pen(event_type::LEFT_MOUSE_DRAGGED, 0.4, (0.0, 0.0), 0.0))).unwrap().eraser);
        // A puck is a mouse; unknown devices paint as a pen tip.
        assert_eq!(st.handle(&prox(device::CURSOR, true)), Update::Set(None));
        assert!(!set(st.handle(&prox(device::UNKNOWN, true))).unwrap().eraser);
        // Proximity as a mouse-event subtype works the same.
        let e = RawEvent {
            kind: event_type::MOUSE_MOVED,
            subtype: subtype::TABLET_PROXIMITY,
            device: device::ERASER,
            entering: true,
            ..Default::default()
        };
        assert!(set(st.handle(&e)).unwrap().eraser);
    }

    #[test]
    fn malformed_values_are_clamped_not_trusted() {
        let mut st = State::default();
        let s = set(st.handle(&pen(event_type::LEFT_MOUSE_DRAGGED, f32::NAN, (f64::NAN, f64::INFINITY), f32::NAN))).unwrap();
        assert!(close(s, d(1.0, 0.0, 0.0, 0.0, false)), "{s:?}");
        let s = set(st.handle(&pen(event_type::LEFT_MOUSE_DRAGGED, 4.0, (7.0, -9.0), -30.0))).unwrap();
        assert!(close(s, d(1.0, 60.0, -60.0, 330.0, false)), "{s:?}");
        let s = set(st.handle(&pen(event_type::LEFT_MOUSE_DRAGGED, -1.0, (f64::MAX, f64::MIN), f32::MAX))).unwrap();
        assert!(s.pressure == 0.0 && (s.tilt_x - 60.0).abs() < 1e-3 && (s.tilt_y + 60.0).abs() < 1e-3, "{s:?}");
        assert!((0.0..360.0).contains(&s.rotation), "{s:?}");
    }

    /// Apple: a positive `tilt.y` leans the pen to the bottom of the tablet, towards the user, which is W3C's +y.
    #[test]
    fn a_pen_leaning_towards_the_user_tilts_towards_plus_y() {
        let mut st = State::default();
        let s = set(st.handle(&pen(event_type::LEFT_MOUSE_DRAGGED, 0.5, (0.0, 0.5), 0.0))).unwrap();
        assert!(s.tilt_y > 0.0, "{s:?}");
    }

    /// An airbrush's finger wheel (`tangentialPressure`, -1..1) is the sample's wheel, 0..1, once the pen has
    /// reported a value other than 0 since it came near.
    #[test]
    fn an_airbrush_wheel_reads_once_reported() {
        let wheel = |st: &mut State, e: RawEvent| match st.handle(&e) {
            Update::Set(Some(s)) => s.wheel,
            u => panic!("a pen event is a sample: {u:?}"),
        };
        let drag = |tangential| RawEvent { tangential, ..pen(event_type::LEFT_MOUSE_DRAGGED, 0.5, (0.0, 0.0), 0.0) };
        let mut st = State::default();
        assert_eq!(wheel(&mut st, drag(0.0)), None, "no wheel reported yet");
        let low = wheel(&mut st, drag(-0.5)).unwrap();
        let mid = wheel(&mut st, drag(0.0)).unwrap();
        let high = wheel(&mut st, drag(0.5)).unwrap();
        assert!(0.0 < low && low < mid && mid < high && high < 1.0, "{low} {mid} {high}");
        let ends = [-3.0, 3.0, f32::NAN].map(|t| wheel(&mut st, drag(t)));
        assert_eq!(ends, [Some(0.0), Some(1.0), Some(mid)], "clamped");
        let prox = RawEvent { kind: event_type::TABLET_PROXIMITY, device: device::PEN, entering: true, ..Default::default() };
        assert_eq!(wheel(&mut st, prox), None);
        assert_eq!(wheel(&mut st, drag(0.0)), None, "not reported since the pen came near");
    }

    #[test]
    fn mask_covers_the_mapped_types() {
        let m = event_mask();
        for t in [1, 2, 3, 4, 5, 6, 7, 23, 24, 25, 26, 27] {
            assert!(m & (1 << t) != 0, "{t}");
        }
        assert_eq!(m & (1 << 10), 0, "key down is not monitored");
    }
}
