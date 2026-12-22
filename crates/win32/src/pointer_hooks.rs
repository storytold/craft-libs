//! Thread-local message hooks that see the UI thread's pointer messages before the window procedure does, and
//! `GetPointerPenInfo`, for `craft-tablet`'s Windows Ink reader. Windowing libraries such as winit 0.30 turn a pen into
//! touch events and drop its pen flags (barrel button, eraser end); these hooks let the reader see them.
//!
//! `WH_GETMESSAGE` sees the posted messages (`WM_POINTERDOWN`, `WM_POINTERUPDATE`, `WM_POINTERUP` and every other
//! message taken from the queue) and `WH_CALLWNDPROC` the sent ones, where Windows documents `WM_POINTERENTER` and
//! `WM_POINTERLEAVE`.
//!
//! [`pen_frames`] reads a pen's pressure, tilt, rotation, flags and the frames the system coalesced into one message;
//! [`message_extra_info`] tells a real mouse's message from one Windows made from a pen or a touch;
//! [`taken_point`] says where on the screen the posted message being handled was made, and for which window.
//!
//! Moved from PhotoCraft (storytold/photocraft `crates/tablet/src/windows.rs`).

use std::cell::Cell;

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::Pointer::{GetPointerPenInfo, GetPointerPenInfoHistory, GetPointerType, POINTER_PEN_INFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CWPSTRUCT, CallNextHookEx, GetMessageExtraInfo, HHOOK, MSG, PM_REMOVE, PT_PEN, SetWindowsHookExW, UnhookWindowsHookEx, WH_CALLWNDPROC,
    WH_GETMESSAGE,
};

/// Gets a message the thread takes from its queue: `(message, wparam, lparam)`.
pub type PostedHandler = fn(message: u32, wparam: usize, lparam: isize);

/// Gets a message sent to one of the thread's windows: `(message, wparam)`.
pub type SentHandler = fn(message: u32, wparam: usize);

thread_local! {
    /// The handlers of this thread's live [`PointerHooks`], `None` when it has none. The hooks are thread-specific,
    /// so they only run on the thread that set these. Only that one guard sets and clears them.
    static HANDLERS: Cell<Option<(PostedHandler, SentHandler)>> = const { Cell::new(None) };
    /// Where the message a [`PostedHandler`] is running for was made, for [`taken_point`].
    static TAKEN: Cell<Option<TakenPoint>> = const { Cell::new(None) };
}

/// Why [`PointerHooks::install`] did not install the hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HookError {
    /// The thread already has a live [`PointerHooks`]; it keeps its hooks and handlers.
    AlreadyInstalled,
    /// `SetWindowsHookExW(WH_GETMESSAGE)` returned null, with the thread's `GetLastError` code.
    SetHookFailed(u32),
}

impl std::fmt::Display for HookError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyInstalled => f.write_str("the pointer hooks are already installed on this thread"),
            Self::SetHookFailed(code) => write!(f, "SetWindowsHookExW(WH_GETMESSAGE) failed with Windows error {code}"),
        }
    }
}

impl std::error::Error for HookError {}

/// Keeps the hooks installed on the thread that installed them; dropping it removes them. Not `Send`. A thread has at
/// most one at a time.
#[derive(Debug)]
pub struct PointerHooks {
    /// `WH_GETMESSAGE`, then `WH_CALLWNDPROC` (null when it failed to install).
    hooks: [HHOOK; 2],
}

type HookProc = unsafe extern "system" fn(i32, usize, isize) -> isize;

impl PointerHooks {
    /// Installs both hooks on the calling thread. `posted` gets every message the thread takes from its queue and
    /// `sent` every message sent to its windows, on this thread, before the window procedure; neither may panic (a
    /// panic in a hook aborts the process).
    ///
    /// A thread has one live `PointerHooks` at a time: while one is live, a second install on the same thread
    /// returns [`HookError::AlreadyInstalled`] and changes nothing, so the first keeps its hooks and handlers. Once it
    /// is dropped the thread can install again.
    ///
    /// A failed `WH_GETMESSAGE` hook is [`HookError::SetHookFailed`]; without `WH_CALLWNDPROC`
    /// ([`PointerHooks::sees_sent`]) the sent messages are missed.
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
        if HANDLERS.with(Cell::get).is_some() {
            return Err(HookError::AlreadyInstalled);
        }
        HANDLERS.with(|h| h.set(Some((posted, sent))));
        let get_msg = set_hook(WH_GETMESSAGE, get_msg_proc);
        if get_msg.is_null() {
            // SAFETY: GetLastError has no preconditions; it reads the failed call's code on this thread.
            let code = unsafe { GetLastError() };
            HANDLERS.with(|h| h.set(None));
            return Err(HookError::SetHookFailed(code));
        }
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
        HANDLERS.with(|h| h.set(None));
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

/// Where the cursor was, in screen pixels, as a posted message was made, and the window it was posted to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TakenPoint {
    /// The window the message was posted to (`HWND`); 0 for a message posted to the thread.
    pub window: isize,
    /// From the left of the primary display; negative to its left.
    pub x: i32,
    /// From the top of the primary display; negative above it.
    pub y: i32,
}

/// Where the cursor was as the message the running [`PostedHandler`] was called for was made; `None` outside a
/// handler. A handler that takes another message from the queue gets its own point back when that message's handler
/// returns.
pub fn taken_point() -> Option<TakenPoint> {
    TAKEN.with(Cell::get)
}

/// `GetMessageExtraInfo`: the extra information of the message the thread last took from its queue. A mouse message
/// Windows made from a pen or a touch carries `MI_WP_SIGNATURE` in it.
pub fn message_extra_info() -> isize {
    // SAFETY: GetMessageExtraInfo has no preconditions.
    unsafe { GetMessageExtraInfo() }
}

/// `WH_GETMESSAGE`: the posted messages, as the thread takes them from its queue. A peek that leaves the message
/// queued (`PM_NOREMOVE` in `w_param`) is skipped, so a message reaches `posted` once, when it is removed.
unsafe extern "system" fn get_msg_proc(code: i32, w_param: usize, l_param: isize) -> isize {
    if code >= 0 && l_param != 0 && takes_message(w_param) {
        // SAFETY: for code >= 0 Windows passes in l_param a valid MSG taken from this thread's queue.
        let msg = unsafe { &*(l_param as *const MSG) };
        if let Some((posted, _)) = HANDLERS.with(Cell::get) {
            let point = TakenPoint { window: msg.hwnd as isize, x: msg.pt.x, y: msg.pt.y };
            let outer = TAKEN.with(|t| t.replace(Some(point)));
            posted(msg.message, msg.wParam, msg.lParam);
            TAKEN.with(|t| t.set(outer));
        }
    }
    // SAFETY: passes the parameters down the hook chain; the first parameter is ignored and may be null.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, w_param, l_param) }
}

/// Whether a `WH_GETMESSAGE` call's `w_param` says the message leaves the queue (`PM_REMOVE`), not a peek.
fn takes_message(w_param: usize) -> bool {
    w_param & PM_REMOVE as usize != 0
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

    thread_local! {
        /// Which test listener ran last: 1 for [`first_posted`], 2 for [`second_posted`].
        static SEEN: Cell<u32> = const { Cell::new(0) };
    }

    fn first_posted(_: u32, _: usize, _: isize) {
        SEEN.with(|s| s.set(1));
    }

    fn second_posted(_: u32, _: usize, _: isize) {
        SEEN.with(|s| s.set(2));
    }

    fn ignore_sent(_: u32, _: usize) {}

    /// The listener the hooks would call now on this thread, by running its posted handler once.
    fn live_listener() -> Option<u32> {
        SEEN.with(|s| s.set(0));
        let (posted, _) = HANDLERS.with(Cell::get)?;
        posted(0, 0, 0);
        Some(SEEN.with(Cell::get))
    }

    #[test]
    fn a_failed_sent_hook_keeps_the_posted_hook() {
        let mut installed = Vec::new();
        let hooks = PointerHooks::install_with(first_posted, ignore_sent, |id_hook, proc_| {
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
        let r = PointerHooks::install_with(first_posted, ignore_sent, |id_hook, _| {
            installed.push(id_hook);
            std::ptr::null_mut()
        });
        assert!(matches!(r.err(), Some(HookError::SetHookFailed(_))));
        assert_eq!(installed, [WH_GETMESSAGE], "no sent hook without the posted hook");
        assert_eq!(live_listener(), None, "a failed install leaves no listener behind");
    }

    /// The app's sequence: one install at startup that stays live. Another install on the thread, while it lives, is
    /// declined without touching it; once it is dropped the thread can install again.
    #[test]
    fn a_second_install_is_declined_and_keeps_the_first() {
        let first = PointerHooks::install(first_posted, ignore_sent).expect("the app's install");
        assert_eq!(live_listener(), Some(1));

        let mut set_hooks = 0;
        let declined = PointerHooks::install_with(second_posted, ignore_sent, |_, _| {
            set_hooks += 1;
            std::ptr::null_mut()
        });
        assert_eq!(declined.err(), Some(HookError::AlreadyInstalled));
        assert_eq!(set_hooks, 0, "a declined install sets no hook");
        assert_eq!(live_listener(), Some(1), "a declined install keeps the first listener");

        assert_eq!(PointerHooks::install(second_posted, ignore_sent).err(), Some(HookError::AlreadyInstalled));
        assert_eq!(live_listener(), Some(1), "the first listener survives the declined install's drop");

        drop(first);
        assert_eq!(live_listener(), None, "dropping the live guard removes its listener");
        let again = PointerHooks::install(second_posted, ignore_sent).expect("a new install once the first is gone");
        assert_eq!(live_listener(), Some(2));
        drop(again);
    }

    #[test]
    fn an_unknown_pointer_is_not_a_pen() {
        assert_eq!(pen_flags(0xFFFF), None);
        assert!(pen_frames(0xFFFF).is_empty());
    }

    /// A message peeked with `PM_NOREMOVE` and later removed reaches the handler once, on its removal.
    #[test]
    fn a_peek_is_not_a_take() {
        use windows_sys::Win32::UI::WindowsAndMessaging::PM_NOREMOVE;
        assert!(!takes_message(PM_NOREMOVE as usize));
        assert!(takes_message(PM_REMOVE as usize));
    }
}
