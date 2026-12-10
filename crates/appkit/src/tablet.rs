//! A local `NSEvent` monitor that reads the tablet fields of the app's mouse and tablet events, for `craft-tablet`'s
//! macOS reader. Three AppKit calls here need `unsafe` (each block says why it is sound); the mapping from the fields
//! to a pen sample is pure and lives in `craft-tablet`.
//!
//! A *local* monitor sees this app's events only, on the main thread, inside `-[NSApplication sendEvent:]` before the
//! event reaches the windowing library's view, so a sample is current when the UI handles the matching pointer event.
//! The monitor passes every event through unchanged. While one is installed, AppKit's mouse event coalescing is off, so
//! each pen report of a fast stroke arrives as an event of its own instead of being merged into the next drag.
//!
//! Moved from PhotoCraft (storytold/photocraft `crates/tablet/src/macos.rs`).

use std::cell::Cell;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventSubtype, NSEventType};

/// The tablet-related fields of one `NSEvent`, read as plain values. AppKit gives 0 for the fields an event doesn't
/// carry; the subtype and proximity fields are read only from the event types that define them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TabletFields {
    /// `type` (`NSEventType`).
    pub kind: usize,
    /// `subtype`, read from mouse events only (0 otherwise).
    pub subtype: i16,
    /// `pressure`, 0..=1, read from tablet points only.
    pub pressure: f32,
    /// `tilt` (x, y), each -1..=1 of the device's range, read from tablet points only.
    pub tilt: (f64, f64),
    /// `rotation` in degrees, read from tablet points only.
    pub rotation: f32,
    /// `tangentialPressure`, -1..=1 (an airbrush pen's finger wheel; 0 for a pen without one), read from tablet points
    /// only.
    pub tangential: f32,
    /// `pointingDeviceType`, read from proximity events only.
    pub device: usize,
    /// `isEnteringProximity`, read from proximity events only.
    pub entering: bool,
    /// `deviceID`, read from tablet points and proximity events only: the same for a tool's proximity and point events
    /// during one visit.
    pub device_id: usize,
}

/// Why [`TabletMonitor::install`] did not install the monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MonitorError {
    /// It was called off the main thread.
    NotMainThread,
    /// `addLocalMonitorForEventsMatchingMask:handler:` returned nil.
    NotInstalled,
}

impl std::fmt::Display for MonitorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotMainThread => "the tablet event monitor must be installed on the main thread",
            Self::NotInstalled => "addLocalMonitorForEventsMatchingMask returned nil",
        })
    }
}

impl std::error::Error for MonitorError {}

thread_local! {
    /// The monitors installed on this (the main) thread, and AppKit's mouse coalescing setting from before the first:
    /// the setting belongs to the app, so it is restored only when the last monitor drops, in any drop order.
    static COALESCING: Cell<(usize, bool)> = const { Cell::new((0, true)) };
}

/// Keeps the monitor installed and mouse coalescing off; dropping it removes the monitor. Main-thread only (not `Send`).
pub struct TabletMonitor {
    token: Retained<AnyObject>,
    _handler: RcBlock<dyn Fn(NonNull<NSEvent>) -> *mut NSEvent>,
}

impl std::fmt::Debug for TabletMonitor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TabletMonitor").finish_non_exhaustive()
    }
}

impl TabletMonitor {
    /// Installs a local monitor for the event types in `mask` (`NSEventMask` bits, `1 << type`). `on_event` gets the
    /// tablet fields of each such event, on the main thread, before the event is dispatched. Call on the main thread,
    /// before or after the event loop starts.
    ///
    /// Nothing catches a panic in `on_event`, and an unwind out of the Objective-C block aborts the process or silently
    /// stops input: it must not panic. A caller that cannot promise that wraps its own work in `catch_unwind`.
    pub fn install(mask: u64, on_event: impl Fn(&TabletFields) + 'static) -> Result<Self, MonitorError> {
        if MainThreadMarker::new().is_none() {
            return Err(MonitorError::NotMainThread);
        }
        let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit calls a local monitor's handler with the event it is about to dispatch, a valid `NSEvent`
            // that it keeps alive for the duration of the call; it is only borrowed within the call.
            let e: &NSEvent = unsafe { event.as_ref() };
            on_event(&read(e));
            // Pass the event on unchanged.
            event.as_ptr()
        });
        // SAFETY: the handler returns the (non-null, valid) event it was given, as the API requires ("block's return
        // must be a valid pointer or null"). The block is kept alive in the monitor as well, although AppKit copies it.
        let token = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask(mask), &handler) };
        let token = token.ok_or(MonitorError::NotInstalled)?;
        COALESCING.with(|c| {
            let (monitors, before) = c.get();
            let before = if monitors == 0 { NSEvent::isMouseCoalescingEnabled() } else { before };
            NSEvent::setMouseCoalescingEnabled(false);
            c.set((monitors + 1, before));
        });
        Ok(Self { token, _handler: handler })
    }
}

impl Drop for TabletMonitor {
    fn drop(&mut self) {
        // SAFETY: `token` is exactly the object `addLocalMonitorForEventsMatchingMask:handler:` returned, removed once
        // (here). The monitor is not `Send`, so this runs on the main thread.
        unsafe { NSEvent::removeMonitor(&self.token) };
        COALESCING.with(|c| {
            let (monitors, before) = c.get();
            if monitors <= 1 {
                NSEvent::setMouseCoalescingEnabled(before);
            }
            c.set((monitors.saturating_sub(1), before));
        });
    }
}

/// Reads the tablet fields of an event. Every getter used is safe for every event type it is asked of: `subtype`
/// raises an exception for event types without one, so only mouse events are asked, and the tablet getters
/// (`deviceID` among them) are asked only of tablet points and proximity events.
pub fn read(e: &NSEvent) -> TabletFields {
    let kind = e.r#type();
    let tabletish = kind == NSEventType::TabletPoint || kind == NSEventType::TabletProximity;
    let mouse = !tabletish && is_mouse(kind);
    let subtype = if mouse { e.subtype().0 } else { 0 };
    let proximity = kind == NSEventType::TabletProximity || (mouse && subtype == NSEventSubtype::TabletProximity.0);
    let point = kind == NSEventType::TabletPoint || (mouse && subtype == NSEventSubtype::TabletPoint.0);
    let (pressure, tilt, rotation, tangential) = if point {
        let t = e.tilt();
        (e.pressure(), (t.x, t.y), e.rotation(), e.tangentialPressure())
    } else {
        (0.0, (0.0, 0.0), 0.0, 0.0)
    };
    let (device, entering) = if proximity { (e.pointingDeviceType().0, e.isEnteringProximity()) } else { (0, false) };
    let device_id = if point || proximity { e.deviceID() } else { 0 };
    TabletFields { kind: kind.0, subtype, pressure, tilt, rotation, tangential, device, entering, device_id }
}

fn is_mouse(kind: NSEventType) -> bool {
    [
        NSEventType::LeftMouseDown,
        NSEventType::LeftMouseUp,
        NSEventType::RightMouseDown,
        NSEventType::RightMouseUp,
        NSEventType::MouseMoved,
        NSEventType::LeftMouseDragged,
        NSEventType::RightMouseDragged,
        NSEventType::OtherMouseDown,
        NSEventType::OtherMouseUp,
        NSEventType::OtherMouseDragged,
    ]
    .contains(&kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_graphics::{CGEvent, CGEventField, CGEventMouseSubtype, CGEventType, CGMouseButton};
    use objc2_foundation::NSPoint;

    #[test]
    fn install_off_the_main_thread_is_an_error() {
        // `cargo test` runs tests on worker threads, never on the main thread.
        let r = std::thread::spawn(|| TabletMonitor::install(0, |_| {}).err()).join().unwrap();
        assert_eq!(r, Some(MonitorError::NotMainThread));
    }

    /// A real `NSEvent` built from a Quartz event, as the tablet driver posts them.
    fn event(kind: CGEventType, set: impl Fn(&CGEvent)) -> Retained<NSEvent> {
        // Quartz builds mouse events only; other types start blank and get their type set.
        let cg = CGEvent::new_mouse_event(None, kind, NSPoint::new(10.0, 10.0), CGMouseButton::Left)
            .or_else(|| {
                let e = CGEvent::new(None)?;
                CGEvent::set_type(Some(&e), kind);
                Some(e)
            })
            .expect("CGEvent");
        set(&cg);
        NSEvent::eventWithCGEvent(&cg).expect("NSEvent")
    }

    fn int(e: &CGEvent, f: CGEventField, v: i64) {
        CGEvent::set_integer_value_field(Some(e), f, v);
    }

    fn dbl(e: &CGEvent, f: CGEventField, v: f64) {
        CGEvent::set_double_value_field(Some(e), f, v);
    }

    /// Tablet mouse events read back through the same path as live ones.
    #[test]
    fn tablet_events_read_through_the_monitor_path() {
        let drag = event(CGEventType::LeftMouseDragged, |e| {
            int(e, CGEventField::MouseEventSubtype, i64::from(CGEventMouseSubtype::TabletPoint.0));
            dbl(e, CGEventField::MouseEventPressure, 0.25);
            dbl(e, CGEventField::TabletEventPointPressure, 0.25);
            dbl(e, CGEventField::TabletEventTiltX, 0.5);
            dbl(e, CGEventField::TabletEventTiltY, -0.5);
            dbl(e, CGEventField::TabletEventRotation, 45.0);
            dbl(e, CGEventField::TabletEventTangentialPressure, 0.5);
            int(e, CGEventField::TabletEventDeviceID, 7);
        });
        let raw = read(&drag);
        assert_eq!((raw.kind, raw.subtype), (6, 1));
        assert!((raw.pressure - 0.25).abs() < 0.01, "{raw:?}"); // Quartz keeps 8 bits of mouse pressure.
        assert!((raw.tilt.0 - 0.5).abs() < 0.01 && (raw.tilt.1 + 0.5).abs() < 0.01, "{raw:?}");
        assert!((raw.rotation - 45.0).abs() < 0.1, "{raw:?}");
        assert!((raw.tangential - 0.5).abs() < 0.01, "{raw:?}");
        assert_eq!(raw.device_id, 7, "{raw:?}");

        // The eraser end entering proximity.
        let prox = event(CGEventType::TabletProximity, |e| {
            int(e, CGEventField::TabletProximityEventPointerType, 3);
            int(e, CGEventField::TabletProximityEventEnterProximity, 1);
            int(e, CGEventField::TabletProximityEventDeviceID, 7);
        });
        let raw = read(&prox);
        assert_eq!((raw.kind, raw.device, raw.entering, raw.device_id), (24, 3, true, 7));

        // A plain mouse event (subtype 0) carries no tablet fields, whatever its pressure.
        let mouse = event(CGEventType::LeftMouseDown, |e| dbl(e, CGEventField::MouseEventPressure, 0.7));
        let raw = read(&mouse);
        assert_eq!((raw.kind, raw.subtype, raw.pressure), (1, 0, 0.0));
    }
}
