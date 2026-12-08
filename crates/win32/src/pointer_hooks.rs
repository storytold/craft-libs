//! Thread-local message hooks that see the UI thread's pointer messages before the window procedure does, and
//! `GetPointerPenInfo`, for `craft-tablet`'s Windows Ink reader. Windowing libraries such as winit 0.30 turn a pen into
//! touch events and drop its pen flags (barrel button, eraser end); these hooks let the reader see them.
//!
//! `WH_GETMESSAGE` sees the posted messages (`WM_POINTERDOWN`, `WM_POINTERUPDATE`, `WM_POINTERUP` and every other
//! message taken from the queue) and `WH_CALLWNDPROC` the sent ones, where Windows documents `WM_POINTERENTER` and
//! `WM_POINTERLEAVE`.
//!
//! [`pen_frames`] reads a pen's pressure, tilt, rotation, flags and the frames the system coalesced into one message;
//! [`message_extra_info`] tells a real mouse's message from one Windows made from a pen or a touch.
//!
//! Moved from PhotoCraft (storytold/photocraft `crates/tablet/src/windows.rs`).

use std::cell::Cell;

use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::Pointer::{GetPointerPenInfo, GetPointerPenInfoHistory, GetPointerType, POINTER_PEN_INFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CWPSTRUCT, CallNextHookEx, GetMessageExtraInfo, HHOOK, MSG, PT_PEN, SetWindowsHookExW, UnhookWindowsHookEx, WH_CALLWNDPROC, WH_GETMESSAGE,
};

/// Gets a message the thread takes from its queue: `(message, wparam, lparam)`.
pub type PostedHandler = fn(message: u32, wparam: usize, lparam: isize);

/// Gets a message sent to one of the thread's windows: `(message, wparam)`.
pub type SentHandler = fn(message: u32, wparam: usize);

thread_local! {
    /// The handlers of this thread's hooks. The hooks are thread-specific, so they only run on the thread that set
    /// these.
    static HANDLERS: Cell<Option<(PostedHandler, SentHandler)>> = const { Cell::new(None) };
    /// How many [`PointerHooks`] are live on this thread: the last one dropped clears [`HANDLERS`].
    static INSTALLS: Cell<usize> = const { Cell::new(0) };
}

/// Why [`PointerHooks::install`] did not install the hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookError;

impl std::fmt::Display for HookError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SetWindowsHookExW(WH_GETMESSAGE) returned null")
    }
}

impl std::error::Error for HookError {}

/// Keeps the hooks installed on the thread that installed them; dropping it removes them. Not `Send`.
#[derive(Debug)]
pub struct PointerHooks {
    /// `WH_GETMESSAGE`, then `WH_CALLWNDPROC` (null when it failed to install).
    hooks: [HHOOK; 2],
}

type HookProc = unsafe extern "system" fn(i32, usize, isize) -> isize;

impl PointerHooks {
    /// Installs both hooks on the calling thread. `posted` gets every message the thread takes from its queue and
    /// `sent` every message sent to its windows, on this thread, before the window procedure; neither may panic (a
    /// panic in a hook aborts the process). A second install on the same thread replaces the handlers until every
    /// install on the thread is dropped; a failed install leaves the previous handlers in place.
    ///
    /// Only a failed `WH_GETMESSAGE` hook is an error; without `WH_CALLWNDPROC` ([`PointerHooks::sees_sent`]) the
    /// sent messages are missed.
    pub fn install(posted: PostedHandler, sent: SentHandler) -> Result<Self, HookError> {
        // SAFETY: GetCurrentThreadId has no preconditions.
        let thread_id = unsafe { GetCurrentThreadId() };
        Self::install_with(posted, sent, |id_hook, proc_| {
            // SAFETY: installs a thread-specific hook on the calling thread (no module handle needed) with one of this
            // module's `extern "system"` callbacks.
            unsafe { SetWindowsHookExW(id_hook, Some(proc_), std::ptr::null_mut(), thread_id) }
        })
    }

    /// [`PointerHooks::install`] with the hook installer passed in, so tests can fail one hook.
    fn install_with(posted: PostedHandler, sent: SentHandler, mut set_hook: impl FnMut(i32, HookProc) -> HHOOK) -> Result<Self, HookError> {
        let previous = HANDLERS.replace(Some((posted, sent)));
        let get_msg = set_hook(WH_GETMESSAGE, get_msg_proc);
        if get_msg.is_null() {
            HANDLERS.set(previous);
            return Err(HookError);
        }
        INSTALLS.set(INSTALLS.get() + 1);
        Ok(Self { hooks: [get_msg, set_hook(WH_CALLWNDPROC, call_wnd_proc)] })
    }

    /// Whether the `WH_CALLWNDPROC` hook installed, so sent messages (`WM_POINTERENTER`, `WM_POINTERLEAVE`) are seen.
    pub fn sees_sent(&self) -> bool {
        !self.hooks[1].is_null()
    }
}

impl Drop for PointerHooks {
    fn drop(&mut self) {
        for hook in self.hooks {
            if !hook.is_null() {
                // SAFETY: `hook` is a non-null handle returned by `SetWindowsHookExW`, unhooked exactly once here on
                // the thread that created it (the type is not `Send`).
                unsafe {
                    UnhookWindowsHookEx(hook);
                }
            }
        }
        // Another live install on this thread still needs the handlers.
        let installs = INSTALLS.get().saturating_sub(1);
        INSTALLS.set(installs);
        if installs == 0 {
            HANDLERS.set(None);
        }
    }
}

/// `GetPointerPenInfo`'s pen flags (`PEN_FLAG_*`) for a pointer id from a `WM_POINTER*` message, or `None` when the
/// pointer is not a pen (a mouse, a finger) or the id is unknown.
pub fn pen_flags(pointer_id: u32) -> Option<u32> {
    let mut info = POINTER_PEN_INFO::default();
    // SAFETY: `info` is a zero-initialized stack buffer that outlives the call; an unknown id makes the call fail,
    // not write out of bounds.
    let ok = unsafe { GetPointerPenInfo(pointer_id, &mut info) } != 0;
    ok.then_some(info.penFlags)
}

/// Most frames [`pen_frames`] reads for one message. Windows keeps a bounded history itself; this caps the buffer a
/// broken `historyCount` could ask for.
pub const HISTORY_CAP: u32 = 256;

/// One frame of a pen's `POINTER_PEN_INFO`, as Windows reports it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PenFrame {
    /// `pointerInfo.pointerFlags` (`POINTER_FLAG_*`).
    pub pointer_flags: u32,
    /// `pointerInfo.ButtonChangeType` (`POINTER_CHANGE_*`).
    pub button_change_type: i32,
    /// `pointerInfo.dwTime`, in milliseconds (wraps).
    pub time: u32,
    /// `penFlags` (`PEN_FLAG_*`).
    pub pen_flags: u32,
    /// `penMask` (`PEN_MASK_*`): which of the fields below the pen reports.
    pub pen_mask: u32,
    /// 0..=1024.
    pub pressure: u32,
    /// Degrees clockwise, 0..=359.
    pub rotation: u32,
    /// Degrees, -90..=90, positive to the right.
    pub tilt_x: i32,
    /// Degrees, -90..=90, positive towards the user.
    pub tilt_y: i32,
}

impl From<&POINTER_PEN_INFO> for PenFrame {
    fn from(p: &POINTER_PEN_INFO) -> Self {
        Self {
            pointer_flags: p.pointerInfo.pointerFlags,
            button_change_type: p.pointerInfo.ButtonChangeType,
            time: p.pointerInfo.dwTime,
            pen_flags: p.penFlags,
            pen_mask: p.penMask,
            pressure: p.pressure,
            rotation: p.rotation,
            tilt_x: p.tiltX,
            tilt_y: p.tiltY,
        }
    }
}

/// The frames of a pen's current pointer message, newest first: the message's own and those the system coalesced
/// into it (`GetPointerPenInfoHistory`), at most [`HISTORY_CAP`]. Empty when the pointer is not a pen
/// (`GetPointerType` is not `PT_PEN`: a mouse, a finger) or is gone.
pub fn pen_frames(pointer_id: u32) -> Vec<PenFrame> {
    let mut kind = 0;
    // SAFETY: `kind` is a stack `POINTER_INPUT_TYPE` that outlives the call; an unknown id makes the call fail.
    if unsafe { GetPointerType(pointer_id, &mut kind) } == 0 || kind != PT_PEN {
        return Vec::new();
    }
    let mut info = POINTER_PEN_INFO::default();
    // SAFETY: as in `pen_flags`.
    if unsafe { GetPointerPenInfo(pointer_id, &mut info) } == 0 {
        return Vec::new();
    }
    let mut count = info.pointerInfo.historyCount.clamp(1, HISTORY_CAP);
    if count > 1 {
        let mut history = vec![POINTER_PEN_INFO::default(); count as usize];
        // SAFETY: `history` holds `count` entries and `count` says so; the call writes at most that many and stores
        // in `count` how many the history has, which can be more than it wrote.
        if unsafe { GetPointerPenInfoHistory(pointer_id, &mut count, history.as_mut_ptr()) } != 0 {
            history.truncate(count as usize);
            if !history.is_empty() {
                return history.iter().map(PenFrame::from).collect();
            }
        }
    }
    vec![PenFrame::from(&info)]
}

/// `GetMessageExtraInfo`: the extra information of the message the thread last took from its queue. A mouse message
/// Windows made from a pen or a touch carries `MI_WP_SIGNATURE` in it.
pub fn message_extra_info() -> isize {
    // SAFETY: GetMessageExtraInfo has no preconditions.
    unsafe { GetMessageExtraInfo() }
}

/// `WH_GETMESSAGE`: the posted messages, as the thread takes them from its queue.
unsafe extern "system" fn get_msg_proc(code: i32, w_param: usize, l_param: isize) -> isize {
    if code >= 0 && l_param != 0 {
        // SAFETY: for code >= 0 Windows passes in l_param a valid MSG taken from this thread's queue.
        let msg = unsafe { &*(l_param as *const MSG) };
        if let Some((posted, _)) = HANDLERS.with(Cell::get) {
            posted(msg.message, msg.wParam, msg.lParam);
        }
    }
    // SAFETY: passes the parameters down the hook chain; the first parameter is ignored and may be null.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, w_param, l_param) }
}

/// `WH_CALLWNDPROC`: the messages sent to the thread's windows.
unsafe extern "system" fn call_wnd_proc(code: i32, w_param: usize, l_param: isize) -> isize {
    if code >= 0 && l_param != 0 {
        // SAFETY: for code >= 0 (HC_ACTION) Windows passes in l_param a valid CWPSTRUCT for the message being sent.
        let msg = unsafe { &*(l_param as *const CWPSTRUCT) };
        if let Some((_, sent)) = HANDLERS.with(Cell::get) {
            sent(msg.message, msg.wParam);
        }
    }
    // SAFETY: as in `get_msg_proc`.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, w_param, l_param) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_sent_hook_keeps_the_posted_hook() {
        let mut installed = Vec::new();
        let hooks = PointerHooks::install_with(posted_a, sent, |id_hook, proc_| {
            installed.push(id_hook);
            if id_hook == WH_CALLWNDPROC {
                return std::ptr::null_mut();
            }
            // SAFETY: a real thread-specific hook on this test thread; dropping `hooks` unhooks it.
            unsafe { SetWindowsHookExW(id_hook, Some(proc_), std::ptr::null_mut(), GetCurrentThreadId()) }
        })
        .expect("the posted hook alone is enough");
        assert_eq!(installed, [WH_GETMESSAGE, WH_CALLWNDPROC]);
        assert!(!hooks.hooks[0].is_null());
        assert!(!hooks.sees_sent());
    }

    #[test]
    fn a_failed_posted_hook_is_an_error() {
        let mut installed = Vec::new();
        let r = PointerHooks::install_with(posted_a, sent, |id_hook, _| {
            installed.push(id_hook);
            std::ptr::null_mut()
        });
        assert_eq!(r.err(), Some(HookError));
        assert_eq!(installed, [WH_GETMESSAGE], "no sent hook without the posted hook");
    }

    #[test]
    fn an_unknown_pointer_is_not_a_pen() {
        assert_eq!(pen_flags(0xFFFF), None);
        assert!(pen_frames(0xFFFF).is_empty());
    }

    thread_local! {
        static CALLED: Cell<char> = const { Cell::new(' ') };
    }

    fn posted_a(_: u32, _: usize, _: isize) {
        CALLED.set('a');
    }
    fn posted_b(_: u32, _: usize, _: isize) {
        CALLED.set('b');
    }
    fn sent(_: u32, _: usize) {}

    /// Which posted handler the thread's hooks call now, if any.
    fn handlers() -> Option<char> {
        CALLED.set(' ');
        HANDLERS.get().map(|(posted, _)| posted(0, 0, 0)).map(|()| CALLED.get())
    }

    /// Dropping one of two installs on a thread keeps the hooks of the other working (#6783 review).
    #[test]
    fn the_handlers_outlive_all_but_the_last_install() {
        let a = PointerHooks::install(posted_a, sent).expect("hooks install on a test thread");
        let b = PointerHooks::install(posted_b, sent).expect("a second install");
        drop(a);
        assert_eq!(handlers(), Some('b'), "b is still installed");
        drop(b);
        assert_eq!(handlers(), None);
    }

    #[test]
    fn a_failed_install_keeps_the_live_handlers() {
        let a = PointerHooks::install(posted_a, sent).expect("hooks install on a test thread");
        assert!(PointerHooks::install_with(posted_b, sent, |_, _| std::ptr::null_mut()).is_err());
        assert_eq!(handlers(), Some('a'));
        drop(a);
        assert_eq!(handlers(), None);
    }
}
