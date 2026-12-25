//! Windows Ink: the pen's samples (pressure, tilt, rotation, eraser end), its barrel button and which end of the pen is
//! in use, which windowing libraries drop or get wrong.
//!
//! winit 0.30 drops `POINTER_PEN_INFO::penFlags` (`PEN_FLAG_BARREL`, `PEN_FLAG_INVERTED`,
//! `PEN_FLAG_ERASER`) on Windows and turns pen inputs into `WindowEvent::Touch`, mapping them to
//! `PointerButton::Primary`. Its touch force is the pen's newest pressure for every frame the system coalesced into one
//! message, and none for a pen in contact that reports no pressure. Windows Ink also does not update
//! `GetAsyncKeyState(VK_RBUTTON)` for stylus barrel buttons. Thread-local hooks (`craft-win32`'s `pointer_hooks`)
//! inspect `WM_POINTER*` messages on the UI thread to read the pen and track the physical barrel button state and which
//! end of the pen is in use: `WH_GETMESSAGE` for the posted ones (`WM_POINTERDOWN`, `WM_POINTERUPDATE`, `WM_POINTERUP`)
//! and `WH_CALLWNDPROC` for `WM_POINTERENTER`, `WM_POINTERLEAVE` and `WM_POINTERCAPTURECHANGED`, which Windows
//! documents as sent to the window, so the queue hook alone may never see the pen arrive or leave.
//!
//! Each pen message gives one [`Sample`] per frame, oldest first, to `Monitor::install_with`'s callback: pressure,
//! tilt and rotation each only where its `PEN_MASK_*` bit says the pen reports it; full pressure for a pen in contact
//! that reports none, the reported value (0 included) for one that does, and 0 while hovering or once the system
//! cancels the contact. Another pointer's message, a pen out of range or leaving, and a real mouse's message (one
//! Windows did not make from a pen or a touch) give `None`. They leave the pen's end and barrel button as they were.
//!
//! The decoding and the state it keeps are pure and build on every platform; `Monitor` (Windows only) installs the
//! hooks that feed them. Moved from PhotoCraft (storytold/photocraft `crates/tablet/src/windows.rs`); the samples,
//! coalesced frames, mouse arbitration and barrel button latches follow storytold/photocraft#3838, #5897, #7616, #8517,
//! #11212, #2475 and #17981 and storytold/vectorcraft#10249.

use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::Sample;
use crate::w3c::Degrees;

/// `WM_POINTERENTER` (winuser.h).
pub const WM_POINTERENTER: u32 = 0x0249;
/// `WM_POINTERUPDATE` (winuser.h).
pub const WM_POINTERUPDATE: u32 = 0x0245;
/// `WM_POINTERDOWN` (winuser.h).
pub const WM_POINTERDOWN: u32 = 0x0246;
/// `WM_POINTERUP` (winuser.h).
pub const WM_POINTERUP: u32 = 0x0247;
/// `WM_POINTERLEAVE` (winuser.h).
pub const WM_POINTERLEAVE: u32 = 0x024A;
/// `WM_POINTERCAPTURECHANGED` (winuser.h): the window lost the pointer's capture.
pub const WM_POINTERCAPTURECHANGED: u32 = 0x024C;

/// `PEN_FLAG_BARREL` (winuser.h): the barrel button of the pen is pressed.
pub const PEN_FLAG_BARREL: u32 = 0x00000001;

/// `PEN_FLAG_INVERTED` (winuser.h): the pen is inverted (its eraser end is in use).
pub const PEN_FLAG_INVERTED: u32 = 0x00000002;

/// `PEN_FLAG_ERASER` (winuser.h): the eraser button of the pen is pressed.
pub const PEN_FLAG_ERASER: u32 = 0x00000004;

/// `POINTER_MESSAGE_FLAG_SECONDBUTTON` (winuser.h, the same value as `POINTER_FLAG_SECONDBUTTON`): the secondary
/// action button is pressed. A pointer message carries it in the high word of its `wParam`.
pub const POINTER_FLAG_SECONDBUTTON: u32 = 0x00000020;

/// `POINTER_FLAG_INRANGE`, `POINTER_FLAG_INCONTACT` and `POINTER_FLAG_CANCELED` (winuser.h), the same bits in a frame's
/// pointer flags and in the high word of a pointer message's `wParam`.
const POINTER_FLAG_INRANGE: u32 = 0x0002;
const POINTER_FLAG_INCONTACT: u32 = 0x0004;
const POINTER_FLAG_CANCELED: u32 = 0x8000;

/// `POINTER_CHANGE_SECONDBUTTON_DOWN` (`POINTER_BUTTON_CHANGE_TYPE`, winuser.h).
const POINTER_CHANGE_SECONDBUTTON_DOWN: i32 = 3;

/// `PEN_MASK_*` (winuser.h): which optional `POINTER_PEN_INFO` fields the pen reports.
const PEN_MASK_PRESSURE: u32 = 0x0001;
const PEN_MASK_ROTATION: u32 = 0x0002;
const PEN_MASK_TILT_X: u32 = 0x0004;
const PEN_MASK_TILT_Y: u32 = 0x0008;

/// `POINTER_PEN_INFO::pressure` full scale.
const PRESSURE_MAX: f32 = 1024.0;

/// `WM_MOUSEFIRST` to `WM_MOUSELAST` (winuser.h).
const MOUSE_MESSAGES: std::ops::RangeInclusive<u32> = 0x0200..=0x020E;

/// `MI_WP_SIGNATURE` and its mask: the extra information of a mouse message Windows made from a pen or a touch.
#[cfg(any(windows, test))]
const MI_WP_SIGNATURE: u32 = 0xFF51_5700;
#[cfg(any(windows, test))]
const SIGNATURE_MASK: u32 = 0xFFFF_FF00;

/// Longest press of the barrel button, in milliseconds, that [`take_barrel`] reports as a click: a tablet driver's
/// Right Click is a short press and release that can both happen before the UI's next frame.
pub const CLICK_MS: u32 = 600;

/// Pure decode of which end of the pen is in use: `Some(true)` for the eraser end, `Some(false)`
/// for the tip, `None` when the pointer is not a pen (`GetPointerPenInfo` failed: mouse, touch).
///
/// Only `PEN_FLAG_INVERTED` means the pen is flipped: it is set the whole time the eraser end is
/// in range, and `PEN_FLAG_ERASER` joins it on contact. `PEN_FLAG_ERASER` alone is an eraser
/// *button*, which some pens put on the barrel; pressing that must not switch tools.
pub fn is_eraser_end(pen_flags: Option<u32>) -> Option<bool> {
    pen_flags.map(|pen| (pen & PEN_FLAG_INVERTED) != 0)
}

/// Pure decode of whether the stylus barrel button is pressed.
///
/// `pen_flags` is `GetPointerPenInfo`'s `penFlags` (`None`: not a pen) and `pointer_message_flags` the message's
/// `POINTER_MESSAGE_FLAG_*` bits. Plain tip contact sets `POINTER_MESSAGE_FLAG_INCONTACT` (`0x0004`) and optionally
/// `POINTER_MESSAGE_FLAG_FIRSTBUTTON` (`0x0010`), which must never be confused with the barrel button
/// (`POINTER_MESSAGE_FLAG_SECONDBUTTON`, `0x0020`).
pub fn is_barrel_pressed(pen_flags: Option<u32>, pointer_message_flags: u32) -> bool {
    let second_button = (pointer_message_flags & POINTER_FLAG_SECONDBUTTON) != 0;
    match pen_flags {
        Some(pen) => (pen & PEN_FLAG_BARREL) != 0 || second_button,
        None => second_button,
    }
}

/// One frame of a pen's `POINTER_PEN_INFO`, the fields the reader decodes (`craft-win32`'s `PenFrame` on Windows).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Frame {
    pub pointer_flags: u32,
    pub button_change_type: i32,
    /// Milliseconds; wraps.
    pub time: u32,
    pub pen_flags: u32,
    pub pen_mask: u32,
    pub pressure: u32,
    pub rotation: u32,
    pub tilt_x: i32,
    pub tilt_y: i32,
}

impl Frame {
    fn reading(&self) -> Option<crate::Reading> {
        self.sample().map(|sample| crate::Reading::new(sample, Some(self.pen_mask & PEN_MASK_ROTATION != 0)))
    }

    /// The frame as a sample, or `None` for a pen out of range.
    fn sample(&self) -> Option<Sample> {
        if self.pointer_flags & POINTER_FLAG_INRANGE == 0 {
            return None;
        }
        let has = |mask: u32| self.pen_mask & mask != 0;
        let contact = self.pointer_flags & POINTER_FLAG_INCONTACT != 0 && self.pointer_flags & POINTER_FLAG_CANCELED == 0;
        // A pen without a pressure sensor presses fully; one with a sensor can report 0 as its tip touches down and
        // lifts, which must not draw a full-pressure dab (storytold/vectorcraft#10231).
        let pressure = match (contact, has(PEN_MASK_PRESSURE)) {
            (false, _) => 0.0,
            (true, true) => self.pressure as f32 / PRESSURE_MAX,
            (true, false) => 1.0,
        };
        let axis = |mask: u32, v: f32| if has(mask) { v } else { 0.0 };
        let degrees = Degrees {
            pressure,
            tilt_x: axis(PEN_MASK_TILT_X, self.tilt_x as f32),
            tilt_y: axis(PEN_MASK_TILT_Y, self.tilt_y as f32),
            rotation: axis(PEN_MASK_ROTATION, self.rotation as f32),
            eraser: is_eraser_end(Some(self.pen_flags)) == Some(true),
        };
        Some(degrees.sample())
    }
}

/// What the hooks track between pointer messages.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PenState {
    /// The barrel button is pressed.
    pub barrel: bool,
    /// Which end of the pen is in use (`Some(true)` = eraser), `None` = no pen in range.
    pub end: Option<bool>,
    /// The pointer id of the pen last seen, so another pointer leaving does not forget it.
    pub pen_id: Option<u32>,
    /// The end of the last pen contact, kept when the pen leaves: the contact and its release
    /// can still be queued for the UI after the leave is handled, and must get that end's tool.
    pub contact: Option<bool>,
    /// When the barrel button went down (the pen frame's time, in milliseconds), while it is held.
    pub barrel_since: u32,
    /// The barrel button was clicked (pressed and released within [`CLICK_MS`]) since [`take_barrel`] last read it.
    pub barrel_clicked: bool,
    /// The barrel button was held when the pen last touched down, until [`take_barrel`] reads it.
    pub barrel_at_contact: bool,
}

impl PenState {
    /// The pen left range or the window: it is forgotten with its button, but not its last contact's end or the button
    /// news [`take_barrel`] has not read.
    fn left(self) -> Self {
        Self { contact: self.contact, barrel_clicked: self.barrel_clicked, barrel_at_contact: self.barrel_at_contact, ..Self::default() }
    }

    /// One message of the pen in range, whose newest frame is `f`. `flags` is the message's pointer flags.
    fn pen_message(self, message: u32, pointer_id: u32, flags: u32, f: &Frame) -> Self {
        let flags = flags | f.pointer_flags;
        let canceled = flags & POINTER_FLAG_CANCELED != 0;
        // Wacom's driver reports its Right Click as the second button changing, not always with the barrel flag.
        let held = !canceled && (is_barrel_pressed(Some(f.pen_flags), flags) || f.button_change_type == POINTER_CHANGE_SECONDBUTTON_DOWN);
        let click = self.barrel && !held && !canceled && f.time.wrapping_sub(self.barrel_since) <= CLICK_MS;
        let end = is_eraser_end(Some(f.pen_flags));
        let down = message == WM_POINTERDOWN;
        Self {
            barrel: held,
            end,
            pen_id: Some(pointer_id),
            contact: if down { end } else { self.contact },
            barrel_since: if held && !self.barrel { f.time } else { self.barrel_since },
            barrel_clicked: self.barrel_clicked || click,
            barrel_at_contact: if down { held } else { self.barrel_at_contact },
        }
    }
}

/// Whether a mouse message with this extra information (`GetMessageExtraInfo`) comes from a mouse, not from a pen or a
/// touch.
#[cfg(any(windows, test))]
pub(crate) fn is_mouse(extra_info: isize) -> bool {
    extra_info as u32 & SIGNATURE_MASK != MI_WP_SIGNATURE
}

/// Pure transition for one message, with the samples it gives, oldest first. `frames` is the pointer's pen frames,
/// newest first as Windows returns them (empty: not a pen); `from_mouse` says a mouse message came from a real mouse.
#[cfg(test)]
pub(crate) fn step(prev: PenState, message: u32, w_param: usize, frames: &[Frame], from_mouse: bool) -> (PenState, Vec<Option<Sample>>) {
    let (next, readings) = step_readings(prev, message, w_param, frames, from_mouse);
    (next, readings.into_iter().map(|reading| reading.map(|reading| reading.sample)).collect())
}

fn step_readings(prev: PenState, message: u32, w_param: usize, frames: &[Frame], from_mouse: bool) -> (PenState, Vec<Option<crate::Reading>>) {
    let pointer_id = (w_param & 0xFFFF) as u32;
    let flags = ((w_param >> 16) & 0xFFFF) as u32;
    match message {
        // A pen entering range while hovering may stay still: its first update can come late.
        WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERENTER => match frames.first() {
            // A mouse or a finger is the pointer now, but the pen's end and barrel button stay as they were.
            None => (prev, vec![None]),
            Some(_) if flags & POINTER_FLAG_INRANGE == 0 => (prev.left(), vec![None]),
            // Every frame, oldest first, so a barrel click the system coalesced into one message is still seen. The
            // message's own flags are the newest frame's.
            Some(_) => {
                let newest = frames.len() - 1;
                let next = frames
                    .iter()
                    .rev()
                    .enumerate()
                    .fold(prev, |s, (i, f)| s.pen_message(message, pointer_id, if i == newest { flags } else { 0 }, f));
                (next, frames.iter().rev().map(Frame::reading).collect())
            }
        },
        // A finger or a palm leaving while the pen stays in range (pen and touch screens).
        WM_POINTERLEAVE if prev.pen_id.is_some_and(|id| id != pointer_id) => (prev, vec![None]),
        WM_POINTERLEAVE => (prev.left(), vec![None]),
        WM_POINTERCAPTURECHANGED if prev.pen_id.is_none_or(|id| id == pointer_id) => (PenState { barrel: false, ..prev }, Vec::new()),
        m if MOUSE_MESSAGES.contains(&m) && from_mouse => (prev, vec![None]),
        _ => (prev, Vec::new()),
    }
}

/// Pure transition of [`PenState`] for one pointer message. `w_param` is the message's (pointer
/// id in the low word, pointer flags in the high word); `pen_flags` reads `GetPointerPenInfo`'s
/// `penFlags` for a pointer id (`None`: not a pen), and only down, update, up and enter read it. The hooks read the
/// whole pen info instead.
///
/// The pen flags carry no range and no time, so a pen's message counts as in range, and a barrel release is never a
/// click ([`Barrel::clicked`] comes from the hooks only).
pub fn next_state(prev: PenState, message: u32, w_param: usize, pen_flags: impl FnOnce(u32) -> Option<u32>) -> PenState {
    let reads = matches!(message, WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERENTER);
    let frames: Vec<Frame> = if reads {
        pen_flags((w_param & 0xFFFF) as u32).map(|pen_flags| Frame { pen_flags, ..Frame::default() }).into_iter().collect()
    } else {
        Vec::new()
    };
    let w_param = if frames.is_empty() { w_param } else { w_param | (POINTER_FLAG_INRANGE as usize) << 16 };
    PenState { barrel_clicked: prev.barrel_clicked, ..step_readings(prev, message, w_param, &frames, false).0 }
}

static STATE: Mutex<PenState> =
    Mutex::new(PenState { barrel: false, end: None, pen_id: None, contact: None, barrel_since: 0, barrel_clicked: false, barrel_at_contact: false });

fn state() -> MutexGuard<'static, PenState> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Apply one message to the state the readers ([`is_barrel_button_down`], [`pen_end`], …) read, and return its
/// samples.
#[cfg(any(windows, test))]
fn apply(message: u32, w_param: usize, frames: &[Frame], from_mouse: bool) -> Vec<Option<crate::Reading>> {
    let mut state = state();
    let (next, samples) = step_readings(*state, message, w_param, frames, from_mouse);
    *state = next;
    samples
}

/// Apply one pointer message to the state [`is_barrel_button_down`], [`pen_end`] and
/// [`take_pen_end`] read. Tests call it with a fake `pen_flags` reader.
pub fn handle_pointer_message(message: u32, w_param: usize, pen_flags: impl FnOnce(u32) -> Option<u32>) {
    let mut state = state();
    *state = next_state(*state, message, w_param, pen_flags);
}

#[cfg(windows)]
pub use monitor::Monitor;

#[cfg(windows)]
mod monitor {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use craft_win32::pointer_hooks::{self, PenFrame, PointerHooks};

    use super::{
        Frame, MOUSE_MESSAGES, PenState, Sample, WM_POINTERCAPTURECHANGED, WM_POINTERDOWN, WM_POINTERENTER, WM_POINTERLEAVE, WM_POINTERUP,
        WM_POINTERUPDATE, apply, is_mouse, state,
    };

    type Callback = Rc<dyn Fn(Option<crate::Reading>)>;

    thread_local! {
        /// Where the hooks deliver samples: the callback of this thread's one live [`Monitor`].
        static SINK: RefCell<Option<Callback>> = const { RefCell::new(None) };
        /// The last sample delivered was a pen's, so a `None` is news.
        static PEN_DELIVERED: Cell<bool> = const { Cell::new(false) };
    }

    /// Keeps the thread-local pointer message hooks installed; dropping it removes them and forgets the pen.
    /// The hooks see only the thread that installed them, so the monitor stays on that thread (not `Send`).
    /// Keep the one monitor for as long as the window takes pen input: [`Monitor::install`] declines a
    /// second one on the same thread.
    pub struct Monitor {
        hooks: PointerHooks,
    }

    impl std::fmt::Debug for Monitor {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Monitor").field("hooks", &self.hooks).finish_non_exhaustive()
        }
    }

    impl Monitor {
        /// Installs the thread-local pointer message hooks on the UI thread. Without
        /// `WH_CALLWNDPROC` the pen may not be seen leaving (see [`Monitor::tracks_leave`]).
        ///
        /// A thread has one live monitor at a time. [`crate::Error::Unavailable`] when the thread
        /// already has one, which is left as it is and keeps reporting, or when the `WH_GETMESSAGE`
        /// hook, which carries the barrel button and the pen end, did not install. Once the monitor is
        /// dropped the thread can install another.
        pub fn install() -> Result<Self, crate::Error> {
            Self::install_with(|_| {})
        }

        /// [`Monitor::install`], and `on_sample` gets the pen's samples on this thread, before the window procedure
        /// sees each message: one per frame of a pen message, oldest first, and `None` once another pointer, a real
        /// mouse or the pen leaving takes over (see the module docs). A panic in it is caught.
        pub fn install_with(on_sample: impl Fn(Option<Sample>) + 'static) -> Result<Self, crate::Error> {
            Self::install_readings(move |reading| on_sample(reading.map(|reading| reading.sample)))
        }

        /// [`Monitor::install_with`] with the rotation mask paired to each coalesced frame.
        pub fn install_readings(on_sample: impl Fn(Option<crate::Reading>) + 'static) -> Result<Self, crate::Error> {
            // A declined install leaves the live monitor's sink alone.
            let hooks = PointerHooks::install(posted, sent).map_err(|e| crate::Error::Unavailable(e.to_string()))?;
            SINK.set(Some(Rc::new(on_sample)));
            PEN_DELIVERED.set(false);
            Ok(Self { hooks })
        }

        /// Whether the `WH_CALLWNDPROC` hook installed. Without it the pen leaving range may be
        /// missed: the last pen end and barrel state stay until the next pointer message.
        pub fn tracks_leave(&self) -> bool {
            self.hooks.sees_sent()
        }
    }

    impl Drop for Monitor {
        fn drop(&mut self) {
            *state() = PenState::default();
            SINK.set(None);
            PEN_DELIVERED.set(false);
        }
    }

    fn frame(f: &PenFrame) -> Frame {
        Frame {
            pointer_flags: f.pointer_flags,
            button_change_type: f.button_change_type,
            time: f.time,
            pen_flags: f.pen_flags,
            pen_mask: f.pen_mask,
            pressure: f.pressure,
            rotation: f.rotation,
            tilt_x: f.tilt_x,
            tilt_y: f.tilt_y,
        }
    }

    /// Applies one message read from the hooks and hands its samples to the sink.
    fn handle(message: u32, w_param: usize, from_mouse: bool) {
        let reads = matches!(message, WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERENTER);
        let frames: Vec<Frame> = if reads { pointer_hooks::pen_frames((w_param & 0xFFFF) as u32).iter().map(frame).collect() } else { Vec::new() };
        let samples = apply(message, w_param, &frames, from_mouse);
        let Some(sink) = SINK.with_borrow(Clone::clone) else { return };
        for sample in samples {
            // Every mouse move would otherwise repeat the `None`.
            if sample.is_none() && !PEN_DELIVERED.replace(false) {
                continue;
            }
            PEN_DELIVERED.set(sample.is_some());
            crate::w3c::deliver(&*sink, sample);
        }
    }

    /// `WH_GETMESSAGE`: the posted pointer and mouse messages, as the UI thread takes them from its queue.
    fn posted(message: u32, w_param: usize, l_param: isize) {
        // The WinTab reader shares this thread hook: it decodes the driver's proximity
        // messages (and ignores everything else) to clear a pen that left the tablet.
        #[cfg(feature = "wintab")]
        crate::wintab::on_message(message, w_param, l_param);
        #[cfg(not(feature = "wintab"))]
        let _ = l_param;
        let mouse = MOUSE_MESSAGES.contains(&message);
        if mouse || matches!(message, WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERCAPTURECHANGED) {
            handle(message, w_param, mouse && is_mouse(pointer_hooks::message_extra_info()));
        }
    }

    /// `WH_CALLWNDPROC`: messages sent to the thread's windows. Only `WM_POINTERENTER`, `WM_POINTERLEAVE` and
    /// `WM_POINTERCAPTURECHANGED` matter here; down, update and up are posted and reach [`posted`].
    fn sent(message: u32, w_param: usize) {
        // The WinTab reader takes the driver's context notices, which are sent, from here.
        #[cfg(feature = "wintab")]
        crate::wintab::on_sent(message, w_param);
        if matches!(message, WM_POINTERENTER | WM_POINTERLEAVE | WM_POINTERCAPTURECHANGED) {
            handle(message, w_param, false);
        }
    }
}

/// Returns true if the stylus barrel button is physically pressed.
pub fn is_barrel_button_down() -> bool {
    state().barrel
}

/// What the barrel button did, from [`take_barrel`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Barrel {
    /// The button is held now ([`is_barrel_button_down`]).
    pub held: bool,
    /// It was held when the pen last touched down, since the last read: that contact's press is a barrel press even
    /// when the button and the tip are up again before the UI's frame.
    pub at_contact: bool,
    /// It was clicked (pressed and released within [`CLICK_MS`]) since the last read: a tablet driver's Right Click,
    /// which may bring no press of its own to the window.
    pub clicked: bool,
}

/// The barrel button for the UI's once-per-frame read: held now, and what happened since the last read, once.
pub fn take_barrel() -> Barrel {
    let mut state = state();
    let barrel = Barrel { held: state.barrel, at_contact: state.barrel_at_contact, clicked: state.barrel_clicked };
    state.barrel_at_contact = false;
    state.barrel_clicked = false;
    barrel
}

/// Which end of the pen is in use: `Some(true)` for the eraser end, `Some(false)` for the tip,
/// `None` when no pen is in range of the window.
pub fn pen_end() -> Option<bool> {
    state().end
}

/// [`pen_end`] for the UI's once-per-frame read: the end of a contact not read yet comes first,
/// once, even when the pen has left since, so a click still queued for the UI gets that end's
/// tool.
pub fn take_pen_end() -> Option<bool> {
    let mut state = state();
    state.contact.take().or(state.end)
}

/// The pointer id of the pen in range (the `id` of the touch events winit makes from it), so an app can tell the pen's
/// touches from a resting hand's; `None` when no pen is in range.
pub fn pen_pointer_id() -> Option<u32> {
    state().pen_id
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINTER_FLAG_FIRSTBUTTON: u32 = 0x0010;

    #[test]
    fn plain_pen_contact_is_not_treated_as_barrel() {
        // Plain tip touch on digitizer: INCONTACT is set, first button may be set, no barrel flag.
        assert!(!is_barrel_pressed(Some(0), POINTER_FLAG_INCONTACT));
        assert!(!is_barrel_pressed(Some(0), POINTER_FLAG_INCONTACT | POINTER_FLAG_FIRSTBUTTON));
        assert!(!is_barrel_pressed(None, POINTER_FLAG_INCONTACT));
    }

    #[test]
    fn pen_barrel_flag_is_detected() {
        assert!(is_barrel_pressed(Some(PEN_FLAG_BARREL), 0));
        assert!(is_barrel_pressed(Some(PEN_FLAG_BARREL), POINTER_FLAG_INCONTACT));
    }

    #[test]
    fn pointer_message_second_button_is_detected() {
        assert!(is_barrel_pressed(None, POINTER_FLAG_SECONDBUTTON));
        assert!(is_barrel_pressed(Some(0), POINTER_FLAG_SECONDBUTTON));
        assert!(is_barrel_pressed(Some(0), POINTER_FLAG_INCONTACT | POINTER_FLAG_SECONDBUTTON));
    }

    #[test]
    fn eraser_end_is_the_inverted_pen() {
        assert_eq!(is_eraser_end(Some(PEN_FLAG_INVERTED)), Some(true), "hovering eraser end");
        assert_eq!(is_eraser_end(Some(PEN_FLAG_INVERTED | PEN_FLAG_ERASER)), Some(true), "eraser end on the tablet");
        assert_eq!(is_eraser_end(Some(PEN_FLAG_ERASER)), Some(false), "an eraser button on the barrel is not the eraser end");
        assert_eq!(is_eraser_end(Some(0)), Some(false), "the tip");
        assert_eq!(is_eraser_end(Some(PEN_FLAG_BARREL)), Some(false), "the barrel button is not the eraser");
        assert_eq!(is_eraser_end(None), None, "not a pen");
    }

    /// `w_param` of a pointer message: pointer id 7, in range, with these pointer flags.
    fn wp(flags: u32) -> usize {
        7 | (((flags | POINTER_FLAG_INRANGE) as usize) << 16)
    }

    #[test]
    fn pen_state_follows_pointer_messages() {
        let pen = |flags: u32| move |id: u32| (id == 7).then_some(flags);
        let s = next_state(PenState::default(), WM_POINTERUPDATE, wp(0), pen(0));
        assert_eq!(s, PenState { end: Some(false), pen_id: Some(7), ..PenState::default() }, "the tip hovers");
        let s = next_state(s, WM_POINTERUPDATE, wp(0), pen(PEN_FLAG_INVERTED));
        assert_eq!(s.end, Some(true), "the eraser end hovers");
        let s = next_state(s, WM_POINTERDOWN, wp(POINTER_FLAG_INCONTACT), pen(PEN_FLAG_INVERTED | PEN_FLAG_ERASER));
        assert_eq!(s, PenState { end: Some(true), pen_id: Some(7), contact: Some(true), ..PenState::default() });
        let s = next_state(s, WM_POINTERUPDATE, wp(0), |_| None);
        assert_eq!((s.end, s.pen_id), (Some(true), Some(7)), "a mouse in between keeps the pen");
        let s = next_state(s, WM_POINTERUPDATE, wp(0), pen(PEN_FLAG_BARREL));
        assert_eq!((s.barrel, s.end, s.contact), (true, Some(false), Some(true)), "only a contact sets it");
        let s = next_state(s, WM_POINTERUP, wp(0), pen(PEN_FLAG_BARREL));
        assert_eq!((s.barrel, s.end), (true, Some(false)), "lifting the tip keeps a held barrel button and the end");
        let s = next_state(s, WM_POINTERLEAVE, wp(0), |_| panic!("leave does not read the pen"));
        assert_eq!(s, PenState { contact: Some(true), ..PenState::default() }, "leaving range forgets the pen, not its contact");
        let mouse_move = 0x0200;
        assert_eq!(next_state(s, mouse_move, wp(0), pen(PEN_FLAG_INVERTED)), s, "other messages change nothing");
    }

    #[test]
    fn another_pointer_leaving_keeps_the_pen() {
        let held = PenState { barrel: true, end: Some(true), pen_id: Some(7), ..PenState::default() };
        let finger_leaves = 2 | ((POINTER_FLAG_INCONTACT as usize) << 16);
        assert_eq!(next_state(held, WM_POINTERLEAVE, finger_leaves, |_| panic!("leave does not read the pen")), held);
        assert_eq!(next_state(held, WM_POINTERLEAVE, wp(0), |_| None), PenState::default(), "the pen itself leaving");
        let unknown = PenState { barrel: true, ..PenState::default() };
        assert_eq!(next_state(unknown, WM_POINTERLEAVE, finger_leaves, |_| None), PenState::default(), "no pen seen yet");
    }

    /// A pen entering range with its eraser end is known before it moves (`WM_POINTERENTER` can
    /// come well before the first hover update).
    #[test]
    fn entering_range_reads_the_pen_end() {
        let s = next_state(PenState::default(), WM_POINTERENTER, wp(0), |id| (id == 7).then_some(PEN_FLAG_INVERTED));
        assert_eq!(s, PenState { end: Some(true), pen_id: Some(7), ..PenState::default() });
        let s = next_state(s, WM_POINTERENTER, 9, |_| None);
        assert_eq!((s.end, s.pen_id), (Some(true), Some(7)), "a mouse or finger entering keeps the pen");
    }

    /// A pen frame in range with these pointer flags.
    fn frame(pointer_flags: u32) -> Frame {
        Frame { pointer_flags: pointer_flags | POINTER_FLAG_INRANGE, ..Frame::default() }
    }

    fn contact(pressure: u32) -> Frame {
        Frame { pen_mask: PEN_MASK_PRESSURE, pressure, ..frame(POINTER_FLAG_INCONTACT) }
    }

    fn pressures(samples: &[Option<Sample>]) -> Vec<Option<f32>> {
        samples.iter().map(|s| s.map(|s| s.pressure)).collect()
    }

    /// The pressure, tilt and rotation of a frame count only where the pen's mask says it reports them.
    #[test]
    fn a_frames_axes_come_only_where_the_pen_reports_them() {
        let all = PEN_MASK_PRESSURE | PEN_MASK_ROTATION | PEN_MASK_TILT_X | PEN_MASK_TILT_Y;
        let f = Frame { pen_mask: all, pressure: 512, rotation: 90, tilt_x: 30, tilt_y: -45, ..frame(POINTER_FLAG_INCONTACT) };
        let s = f.sample().expect("in range");
        assert!(s.pressure > 0.0 && s.pressure < 1.0, "{s:?}");
        assert!(s.tilt[0] > 0.0 && s.tilt[1] < 0.0 && s.rotation > 0.0, "{s:?}");
        let unreported = Frame { pen_mask: 0, ..f }.sample().expect("in range");
        assert_eq!((unreported.tilt, unreported.rotation), ([0.0, 0.0], 0.0), "garbage in fields the pen does not report");
        assert_eq!(unreported.pressure, 1.0, "a pen in contact without a pressure sensor presses fully");
    }

    /// storytold/vectorcraft#10231: a pen that reports pressure can report 0 as its tip touches down; that is no
    /// full-pressure dab.
    #[test]
    fn a_reported_zero_in_contact_stays_zero_and_hover_and_cancel_are_zero() {
        assert_eq!(contact(0).sample().map(|s| s.pressure), Some(0.0));
        let hover = Frame { pen_mask: PEN_MASK_PRESSURE, pressure: 700, ..frame(0) };
        assert_eq!(hover.sample().map(|s| s.pressure), Some(0.0), "hovering");
        let canceled = Frame { pointer_flags: contact(900).pointer_flags | POINTER_FLAG_CANCELED, ..contact(900) };
        assert_eq!(canceled.sample().map(|s| s.pressure), Some(0.0), "a canceled contact is a lift");
        assert_eq!(Frame { pointer_flags: POINTER_FLAG_INCONTACT, ..contact(900) }.sample(), None, "out of range");
        assert!(Frame { pen_flags: PEN_FLAG_INVERTED, ..contact(100) }.sample().is_some_and(|s| s.eraser));
        assert!(!Frame { pen_flags: PEN_FLAG_ERASER, ..contact(100) }.sample().is_some_and(|s| s.eraser), "an eraser button is not the eraser end");
    }

    /// storytold/photocraft#5897: every frame coalesced into one message keeps its own pressure, in time order, so a
    /// lifting pen's last frames fall off instead of all reading the newest pressure.
    #[test]
    fn coalesced_frames_come_oldest_first() {
        let newest_first = [contact(100), contact(300), contact(500)];
        let (_, samples) = step(PenState::default(), WM_POINTERUPDATE, wp(POINTER_FLAG_INCONTACT), &newest_first, false);
        let p = pressures(&samples);
        assert_eq!(p.len(), 3);
        assert!(p[0] > p[1] && p[1] > p[2], "{p:?}");
    }

    /// storytold/vectorcraft dbc446329f: a real mouse, another pointer, the pen out of range or leaving end the pen's
    /// samples; a mouse message Windows made from the pen does not. The pen's end and barrel button stay (#6783 review).
    #[test]
    fn another_pointer_or_a_mouse_ends_the_samples_but_not_the_pens_buttons() {
        let barrel = Frame { pen_flags: PEN_FLAG_BARREL | PEN_FLAG_INVERTED, ..frame(0) };
        let (held, samples) = step(PenState::default(), WM_POINTERUPDATE, wp(0), &[barrel], false);
        assert!(held.barrel && samples == [barrel.sample()]);
        let mouse_move = 0x0200;
        assert_eq!(step(held, mouse_move, 0, &[], true), (held, vec![None]), "a real mouse");
        assert_eq!(step(held, mouse_move, 0, &[], false), (held, Vec::new()), "a mouse message made from the pen");
        let finger = 9 | ((POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT) as usize) << 16;
        for m in [WM_POINTERDOWN, WM_POINTERUPDATE, WM_POINTERUP] {
            assert_eq!(step(held, m, finger, &[], false), (held, vec![None]), "a finger: {m:#x}");
        }
        let (gone, samples) = step(held, WM_POINTERUPDATE, 7, &[barrel], false);
        assert_eq!((gone.end, gone.barrel, samples), (None, false, vec![None]), "the pen out of range");
        assert!(is_mouse(0) && !is_mouse(0xFF51_5701) && !is_mouse(0xFF51_5780_u32 as isize));
    }

    /// The barrel button as the hooks see it across a driver's Right Click, a tap with it held, a cancel and a lost
    /// capture.
    #[test]
    fn the_barrel_button_is_latched_until_read() {
        let at = |time: u32, flags: u32, pen_flags: u32| Frame { time, pen_flags, ..frame(flags) };
        // A quick press and release, both before the UI's frame: a click.
        let s = step(PenState::default(), WM_POINTERUPDATE, wp(0), &[at(1000, 0, PEN_FLAG_BARREL)], false).0;
        let s = step(s, WM_POINTERUPDATE, wp(0), &[at(1100, 0, 0)], false).0;
        assert!(!s.barrel && s.barrel_clicked, "a quick press and release is a click");
        let s = step(PenState::default(), WM_POINTERUPDATE, wp(0), &[at(1000, 0, PEN_FLAG_BARREL)], false).0;
        assert!(!step(s, WM_POINTERUPDATE, wp(0), &[at(1000 + CLICK_MS + 1, 0, 0)], false).0.barrel_clicked, "a long hold");
        // The second button changing to down is the button, without the barrel flag.
        let wacom = Frame { button_change_type: POINTER_CHANGE_SECONDBUTTON_DOWN, ..at(0, POINTER_FLAG_INCONTACT, 0) };
        let s = step(PenState::default(), WM_POINTERDOWN, wp(POINTER_FLAG_INCONTACT), &[wacom], false).0;
        assert!(s.barrel && s.barrel_at_contact, "Right Click");
        // A finger's touch-down does not take the pen's.
        let finger = 9 | ((POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT) as usize) << 16;
        let s = step(s, WM_POINTERDOWN, finger, &[], false).0;
        assert!(s.barrel_at_contact && s.barrel);
        let s = step(s, WM_POINTERUP, wp(0), &[at(10, 0, PEN_FLAG_BARREL)], false).0;
        assert!(s.barrel, "the lift reads the button, which is still held");
        let canceled = step(s, WM_POINTERUPDATE, wp(POINTER_FLAG_CANCELED), &[at(20, 0, PEN_FLAG_BARREL)], false).0;
        assert!(!canceled.barrel && !canceled.barrel_clicked, "a canceled contact lets go, without a click");
        assert!(!step(s, WM_POINTERCAPTURECHANGED, wp(0), &[], false).0.barrel, "the window lost the pen");
        let other = 9 | ((POINTER_FLAG_INRANGE as usize) << 16);
        assert!(step(s, WM_POINTERCAPTURECHANGED, other, &[], false).0.barrel, "another pointer's capture");
    }

    /// A press and a release that Windows coalesced into one message are still a click (#7020 review).
    #[test]
    fn a_coalesced_barrel_click_is_seen() {
        let at = |time: u32, pen_flags: u32| Frame { time, pen_flags, ..frame(0) };
        let newest_first = [at(1100, 0), at(1000, PEN_FLAG_BARREL)];
        let s = step(PenState::default(), WM_POINTERUPDATE, wp(0), &newest_first, false).0;
        assert!(!s.barrel && s.barrel_clicked);
    }

    /// The pure path has no range in its pen flags: a pen message without the in-range bit is still the pen, as callers
    /// (PhotoCraft's tests) pass it.
    #[test]
    fn the_pure_path_takes_a_pen_message_as_in_range() {
        let s = next_state(PenState::default(), WM_POINTERUPDATE, 7, |_| Some(PEN_FLAG_INVERTED));
        assert_eq!((s.end, s.pen_id), (Some(true), Some(7)));
    }

    /// Serialises the tests that touch the global state the hooks write (tests run in parallel).
    static GLOBALS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn handled_messages_reach_the_readers() {
        let _globals = GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        handle_pointer_message(WM_POINTERUPDATE, wp(0), |_| Some(PEN_FLAG_INVERTED | PEN_FLAG_BARREL));
        assert_eq!((pen_end(), is_barrel_button_down(), pen_pointer_id()), (Some(true), true, Some(7)));
        handle_pointer_message(WM_POINTERUP, wp(0), |_| Some(0));
        assert_eq!((pen_end(), is_barrel_button_down()), (Some(false), false));
        assert_eq!(take_barrel(), Barrel::default(), "no frame times here, so a release is no click (#7020 review)");
        handle_pointer_message(WM_POINTERUPDATE, wp(0), |_| Some(0));
        assert_eq!(pen_end(), Some(false));
        handle_pointer_message(WM_POINTERLEAVE, 2, |_| None);
        assert_eq!(pen_end(), Some(false), "a finger leaving keeps the pen");
        handle_pointer_message(WM_POINTERLEAVE, wp(0), |_| None);
        assert_eq!((pen_end(), is_barrel_button_down(), pen_pointer_id()), (None, false, None));
        assert_eq!(take_pen_end(), None, "no contact to report");
        assert_eq!(apply(WM_POINTERUPDATE, wp(0), &[frame(0)], false).len(), 1, "the hooks' samples");
        handle_pointer_message(WM_POINTERLEAVE, wp(0), |_| None);
    }

    /// An eraser-end tap and the pen leaving range, all handled before the UI's next frame: the
    /// frame still reads the eraser end once, so the queued click erases.
    #[test]
    fn a_contact_queued_past_the_leave_keeps_its_end() {
        let _globals = GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        handle_pointer_message(WM_POINTERLEAVE, wp(0), |_| None);
        let _ = take_pen_end();
        handle_pointer_message(WM_POINTERDOWN, wp(POINTER_FLAG_INCONTACT), |_| Some(PEN_FLAG_INVERTED | PEN_FLAG_ERASER));
        handle_pointer_message(WM_POINTERUP, wp(0), |_| Some(PEN_FLAG_INVERTED));
        handle_pointer_message(WM_POINTERLEAVE, wp(0), |_| None);
        assert_eq!(pen_end(), None, "the pen is out of range");
        assert_eq!(take_pen_end(), Some(true), "the queued contact was the eraser end");
        assert_eq!(take_pen_end(), None, "reported once");
        handle_pointer_message(WM_POINTERDOWN, wp(POINTER_FLAG_INCONTACT), |_| Some(PEN_FLAG_INVERTED));
        handle_pointer_message(WM_POINTERUP, wp(0), |_| Some(PEN_FLAG_INVERTED));
        handle_pointer_message(WM_POINTERUPDATE, wp(0), |_| Some(0));
        assert_eq!(take_pen_end(), Some(true), "the unread contact comes before the tip hovering since");
        assert_eq!(take_pen_end(), Some(false), "then the end in range");
        handle_pointer_message(WM_POINTERLEAVE, wp(0), |_| None);
    }
}

#[cfg(test)]
#[path = "windows_ink/reading_tests.rs"]
mod reading_tests;
