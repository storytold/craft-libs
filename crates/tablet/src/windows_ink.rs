//! Windows Ink: the pen barrel button and which end of the pen is in use, which windowing libraries drop.
//!
//! winit 0.30 drops `POINTER_PEN_INFO::penFlags` (`PEN_FLAG_BARREL`, `PEN_FLAG_INVERTED`,
//! `PEN_FLAG_ERASER`) on Windows and turns pen inputs into `WindowEvent::Touch`, which carries the
//! pen's pressure as its force and nothing else of the pen. Windows Ink also does not update `GetAsyncKeyState(VK_RBUTTON)` for
//! stylus barrel buttons. Thread-local hooks (`craft-win32`'s `pointer_hooks`) inspect `WM_POINTER*`
//! messages on the UI thread to track the physical barrel button state and which end of the pen is
//! in use: `WH_GETMESSAGE` for the posted ones (`WM_POINTERDOWN`, `WM_POINTERUPDATE`, `WM_POINTERUP`)
//! and `WH_CALLWNDPROC` for `WM_POINTERENTER` and `WM_POINTERLEAVE`, which Windows documents as sent
//! to the window, so the queue hook alone may never see the pen arrive or leave.
//!
//! The decoding and the state it keeps are pure and build on every platform; `Monitor` (Windows only) installs the
//! hooks that feed them. Moved from PhotoCraft (storytold/photocraft `crates/tablet/src/windows.rs`).

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

static BARREL_DOWN: AtomicBool = AtomicBool::new(false);

/// The pointer id of the pen last seen, or [`NO_PEN`]. Ids come from a 16-bit field, so
/// `u32::MAX` is never one.
static PEN_ID: AtomicU32 = AtomicU32::new(NO_PEN);
const NO_PEN: u32 = u32::MAX;

/// The pen end last reported, as [`encode_end`] stores it.
static PEN_END: AtomicU8 = AtomicU8::new(0);

/// The pen end of the last contact [`take_pen_end`] has not read yet, as [`encode_end`] stores it.
static CONTACT_END: AtomicU8 = AtomicU8::new(0);

fn encode_end(end: Option<bool>) -> u8 {
    match end {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    }
}

fn decode_end(v: u8) -> Option<bool> {
    match v {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}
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

/// `PEN_FLAG_BARREL` (winuser.h): the barrel button of the pen is pressed.
pub const PEN_FLAG_BARREL: u32 = 0x00000001;

/// `PEN_FLAG_INVERTED` (winuser.h): the pen is inverted (its eraser end is in use).
pub const PEN_FLAG_INVERTED: u32 = 0x00000002;

/// `PEN_FLAG_ERASER` (winuser.h): the eraser button of the pen is pressed.
pub const PEN_FLAG_ERASER: u32 = 0x00000004;

/// `POINTER_MESSAGE_FLAG_SECONDBUTTON` (winuser.h, the same value as `POINTER_FLAG_SECONDBUTTON`): the secondary
/// action button is pressed. A pointer message carries it in the high word of its `wParam`.
pub const POINTER_FLAG_SECONDBUTTON: u32 = 0x00000020;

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

/// What the hooks track between pointer messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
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
}

/// Pure transition of [`PenState`] for one pointer message. `w_param` is the message's (pointer
/// id in the low word, pointer flags in the high word); `pen_flags` reads `GetPointerPenInfo`'s
/// `penFlags` for a pointer id (`None`: not a pen), and only down, update and enter read it.
pub fn next_state(prev: PenState, message: u32, w_param: usize, pen_flags: impl FnOnce(u32) -> Option<u32>) -> PenState {
    let pointer_id = (w_param & 0xFFFF) as u32;
    match message {
        // A pen entering range while hovering may stay still: its first update can come late.
        WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERENTER => {
            let pointer_message_flags = ((w_param >> 16) & 0xFFFF) as u32;
            let pen_flags = pen_flags(pointer_id);
            let end = is_eraser_end(pen_flags);
            // A mouse or a finger in between leaves the pen's end as it was.
            PenState {
                barrel: is_barrel_pressed(pen_flags, pointer_message_flags),
                end: end.or(prev.end),
                pen_id: if pen_flags.is_some() { Some(pointer_id) } else { prev.pen_id },
                contact: if message == WM_POINTERDOWN { end.or(prev.contact) } else { prev.contact },
            }
        }
        WM_POINTERUP => PenState { barrel: false, ..prev },
        // A finger or a palm leaving while the pen stays in range (pen and touch screens).
        WM_POINTERLEAVE if prev.pen_id.is_some_and(|id| id != pointer_id) => prev,
        WM_POINTERLEAVE => PenState { contact: prev.contact, ..PenState::default() },
        _ => prev,
    }
}

/// Apply one pointer message to the state [`is_barrel_button_down`], [`pen_end`] and
/// [`take_pen_end`] read. The hooks call this; tests call it with a fake `pen_flags` reader.
pub fn handle_pointer_message(message: u32, w_param: usize, pen_flags: impl FnOnce(u32) -> Option<u32>) {
    let prev = PenState {
        barrel: BARREL_DOWN.load(Ordering::Relaxed),
        end: decode_end(PEN_END.load(Ordering::Relaxed)),
        pen_id: Some(PEN_ID.load(Ordering::Relaxed)).filter(|&id| id != NO_PEN),
        contact: decode_end(CONTACT_END.load(Ordering::Relaxed)),
    };
    let next = next_state(prev, message, w_param, pen_flags);
    BARREL_DOWN.store(next.barrel, Ordering::Relaxed);
    PEN_END.store(encode_end(next.end), Ordering::Relaxed);
    PEN_ID.store(next.pen_id.unwrap_or(NO_PEN), Ordering::Relaxed);
    CONTACT_END.store(encode_end(next.contact), Ordering::Relaxed);
}

/// Keeps the thread-local pointer message hooks installed; dropping it removes them and forgets the pen.
/// The hooks see only the thread that installed them, so the monitor stays on that thread (not `Send`).
/// Keep the one monitor for as long as the window takes pen input: [`Monitor::install`] declines a
/// second one on the same thread.
#[cfg(windows)]
#[derive(Debug)]
pub struct Monitor {
    hooks: craft_win32::pointer_hooks::PointerHooks,
}

#[cfg(windows)]
impl Monitor {
    /// Installs the thread-local pointer message hooks on the UI thread. Without
    /// `WH_CALLWNDPROC` the pen may not be seen leaving (see [`Monitor::tracks_leave`]).
    ///
    /// A thread has one live monitor at a time. [`crate::Error::Unavailable`] when the thread
    /// already has one, which is left as it is and keeps reporting, or when the `WH_GETMESSAGE`
    /// hook, which carries the barrel button and the pen end, did not install. Once the monitor is
    /// dropped the thread can install another.
    pub fn install() -> Result<Self, crate::Error> {
        craft_win32::pointer_hooks::PointerHooks::install(posted, sent)
            .map(|hooks| Self { hooks })
            .map_err(|e| crate::Error::Unavailable(e.to_string()))
    }

    /// Whether the `WH_CALLWNDPROC` hook installed. Without it the pen leaving range may be
    /// missed (the last pen end and barrel state stay until the pen's next pointer message), and
    /// the WinTab reader does not see the driver closing or changing its context.
    pub fn tracks_leave(&self) -> bool {
        self.hooks.sees_sent()
    }
}

#[cfg(windows)]
impl Drop for Monitor {
    fn drop(&mut self) {
        BARREL_DOWN.store(false, Ordering::Relaxed);
        PEN_END.store(encode_end(None), Ordering::Relaxed);
        PEN_ID.store(NO_PEN, Ordering::Relaxed);
        CONTACT_END.store(encode_end(None), Ordering::Relaxed);
    }
}

/// `WH_GETMESSAGE`: the posted pointer messages, as the UI thread takes them from its queue.
#[cfg(windows)]
fn posted(message: u32, w_param: usize, l_param: isize) {
    // The WinTab reader shares this thread hook: it decodes the driver's proximity
    // messages (and ignores everything else) to clear a pen that left the tablet.
    #[cfg(feature = "wintab")]
    crate::wintab::on_message(message, w_param, l_param);
    #[cfg(not(feature = "wintab"))]
    let _ = l_param;
    handle_pointer_message(message, w_param, craft_win32::pointer_hooks::pen_flags);
}

/// `WH_CALLWNDPROC`: messages sent to the thread's windows. `WM_POINTERENTER` and `WM_POINTERLEAVE`
/// matter here, and, with the `wintab` feature, the WinTab driver's `WT_CTXCLOSE` and `WT_INFOCHANGE`;
/// down, update and up are posted and reach [`posted`].
#[cfg(windows)]
fn sent(message: u32, w_param: usize) {
    // The WinTab reader takes the driver's context notices, which are sent, from here.
    #[cfg(feature = "wintab")]
    crate::wintab::on_sent(message, w_param);
    match message {
        WM_POINTERENTER => handle_pointer_message(message, w_param, craft_win32::pointer_hooks::pen_flags),
        WM_POINTERLEAVE => handle_pointer_message(message, w_param, |_| None),
        _ => {}
    }
}

/// Returns true if the stylus barrel button is physically pressed.
pub fn is_barrel_button_down() -> bool {
    BARREL_DOWN.load(Ordering::Relaxed)
}

/// Which end of the pen is in use: `Some(true)` for the eraser end, `Some(false)` for the tip,
/// `None` when no pen is in range of the window.
pub fn pen_end() -> Option<bool> {
    decode_end(PEN_END.load(Ordering::Relaxed))
}

/// [`pen_end`] for the UI's once-per-frame read: the end of a contact not read yet comes first,
/// once, even when the pen has left since, so a click still queued for the UI gets that end's
/// tool.
pub fn take_pen_end() -> Option<bool> {
    decode_end(CONTACT_END.swap(encode_end(None), Ordering::Relaxed)).or_else(pen_end)
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINTER_FLAG_INCONTACT: u32 = 0x0004;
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

    /// `w_param` of a pointer message: pointer id 7 with these pointer flags.
    fn wp(flags: u32) -> usize {
        7 | ((flags as usize) << 16)
    }

    #[test]
    fn pen_state_follows_pointer_messages() {
        let pen = |flags: u32| move |id: u32| (id == 7).then_some(flags);
        let s = next_state(PenState::default(), WM_POINTERUPDATE, wp(0), pen(0));
        assert_eq!(s, PenState { barrel: false, end: Some(false), pen_id: Some(7), contact: None }, "the tip hovers");
        let s = next_state(s, WM_POINTERUPDATE, wp(0), pen(PEN_FLAG_INVERTED));
        assert_eq!(s.end, Some(true), "the eraser end hovers");
        let s = next_state(s, WM_POINTERDOWN, wp(POINTER_FLAG_INCONTACT), pen(PEN_FLAG_INVERTED | PEN_FLAG_ERASER));
        assert_eq!(s, PenState { barrel: false, end: Some(true), pen_id: Some(7), contact: Some(true) });
        let s = next_state(s, WM_POINTERUPDATE, wp(0), |_| None);
        assert_eq!((s.end, s.pen_id), (Some(true), Some(7)), "a mouse in between keeps the pen");
        let s = next_state(s, WM_POINTERUPDATE, wp(0), pen(PEN_FLAG_BARREL));
        assert_eq!(s, PenState { barrel: true, end: Some(false), pen_id: Some(7), contact: Some(true) }, "only a contact sets it");
        let s = next_state(s, WM_POINTERUP, wp(0), |_| panic!("up does not read the pen"));
        assert_eq!(s, PenState { barrel: false, end: Some(false), pen_id: Some(7), contact: Some(true) }, "lifting keeps the end");
        let s = next_state(s, WM_POINTERLEAVE, wp(0), |_| panic!("leave does not read the pen"));
        assert_eq!(s, PenState { contact: Some(true), ..PenState::default() }, "leaving range forgets the pen, not its contact");
        let mouse_move = 0x0200;
        assert_eq!(next_state(s, mouse_move, wp(0), pen(PEN_FLAG_INVERTED)), s, "other messages change nothing");
    }

    #[test]
    fn another_pointer_leaving_keeps_the_pen() {
        let held = PenState { barrel: true, end: Some(true), pen_id: Some(7), contact: None };
        let finger_leaves = 2 | ((POINTER_FLAG_INCONTACT as usize) << 16);
        assert_eq!(next_state(held, WM_POINTERLEAVE, finger_leaves, |_| panic!("leave does not read the pen")), held);
        assert_eq!(next_state(held, WM_POINTERLEAVE, wp(0), |_| None), PenState::default(), "the pen itself leaving");
        let unknown = PenState { barrel: true, end: None, pen_id: None, contact: None };
        assert_eq!(next_state(unknown, WM_POINTERLEAVE, finger_leaves, |_| None), PenState::default(), "no pen seen yet");
    }

    /// A pen entering range with its eraser end is known before it moves (`WM_POINTERENTER` can
    /// come well before the first hover update).
    #[test]
    fn entering_range_reads_the_pen_end() {
        let s = next_state(PenState::default(), WM_POINTERENTER, wp(0), |id| (id == 7).then_some(PEN_FLAG_INVERTED));
        assert_eq!(s, PenState { barrel: false, end: Some(true), pen_id: Some(7), contact: None });
        let s = next_state(s, WM_POINTERENTER, 9, |_| None);
        assert_eq!((s.end, s.pen_id), (Some(true), Some(7)), "a mouse or finger entering keeps the pen");
    }

    /// Serialises the tests that touch the global state the hooks write (tests run in parallel).
    static GLOBALS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn handled_messages_reach_the_readers() {
        let _globals = GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        handle_pointer_message(WM_POINTERUPDATE, wp(0), |_| Some(PEN_FLAG_INVERTED | PEN_FLAG_BARREL));
        assert_eq!((pen_end(), is_barrel_button_down()), (Some(true), true));
        handle_pointer_message(WM_POINTERUP, wp(0), |_| None);
        assert_eq!((pen_end(), is_barrel_button_down()), (Some(true), false));
        handle_pointer_message(WM_POINTERUPDATE, wp(0), |_| Some(0));
        assert_eq!(pen_end(), Some(false));
        handle_pointer_message(WM_POINTERLEAVE, 2, |_| None);
        assert_eq!(pen_end(), Some(false), "a finger leaving keeps the pen");
        handle_pointer_message(WM_POINTERLEAVE, wp(0), |_| None);
        assert_eq!((pen_end(), is_barrel_button_down()), (None, false));
        assert_eq!(take_pen_end(), None, "no contact to report");
    }

    /// An eraser-end tap and the pen leaving range, all handled before the UI's next frame: the
    /// frame still reads the eraser end once, so the queued click erases.
    #[test]
    fn a_contact_queued_past_the_leave_keeps_its_end() {
        let _globals = GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        handle_pointer_message(WM_POINTERLEAVE, wp(0), |_| None);
        let _ = take_pen_end();
        handle_pointer_message(WM_POINTERDOWN, wp(POINTER_FLAG_INCONTACT), |_| Some(PEN_FLAG_INVERTED | PEN_FLAG_ERASER));
        handle_pointer_message(WM_POINTERUP, wp(0), |_| None);
        handle_pointer_message(WM_POINTERLEAVE, wp(0), |_| None);
        assert_eq!(pen_end(), None, "the pen is out of range");
        assert_eq!(take_pen_end(), Some(true), "the queued contact was the eraser end");
        assert_eq!(take_pen_end(), None, "reported once");
        handle_pointer_message(WM_POINTERDOWN, wp(POINTER_FLAG_INCONTACT), |_| Some(PEN_FLAG_INVERTED));
        handle_pointer_message(WM_POINTERUP, wp(0), |_| None);
        handle_pointer_message(WM_POINTERUPDATE, wp(0), |_| Some(0));
        assert_eq!(take_pen_end(), Some(true), "the unread contact comes before the tip hovering since");
        assert_eq!(take_pen_end(), Some(false), "then the end in range");
        handle_pointer_message(WM_POINTERLEAVE, wp(0), |_| None);
    }
}
