//! Hears that the fonts of the running Windows session changed.
//!
//! One thread waits for two notices. `WM_FONTCHANGE` is what a program broadcasts to the top-level
//! windows after it loads or unloads a font (`AddFontResourceW`), with or without a registry entry;
//! the thread has a hidden top-level window of its own for it, so a process without a window hears
//! it too. A message-only window gets no broadcasts. `RegNotifyChangeKeyValue` reports a font added
//! to or removed from the registry's font lists, also by a program that broadcasts nothing. A font
//! loaded by a program that neither broadcasts nor registers it is not heard.
//!
//! The window, registry and wait calls exist only as unsafe functions, so each function that makes
//! them allows `unsafe_code`.

use std::cell::Cell;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, RegCloseKey,
    RegNotifyChangeKeyValue, RegOpenKeyExW,
};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    RegisterClassExW, UnregisterClassW, WM_FONTCHANGE, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

use super::FONTS_KEY;

/// Which notice the thread heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heard {
    /// `WM_FONTCHANGE`.
    Broadcast,
    /// A change of a registry key.
    Registry,
}

/// Calls a function when the session's fonts change, until it is dropped ([`watch_font_changes`]).
#[must_use = "dropping a FontChanges stops it"]
pub struct FontChanges {
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for FontChanges {
    fn drop(&mut self) {
        self.stop.set();
        // Not when `on_change` itself drops it: the thread would wait for its own end.
        if let Some(thread) = self.thread.take().filter(|thread| thread.thread().id() != std::thread::current().id()) {
            let _ = thread.join();
        }
    }
}

/// Calls `on_change` on a thread of its own each time a program tells the windows that the fonts
/// changed (`WM_FONTCHANGE`), or changes the registry's font list of the computer or the user. It
/// returns once the thread listens. `on_change` must return soon: until it does, the program that
/// broadcasts waits for this process. Dropping the result waits for a running `on_change`, except
/// from `on_change` itself.
///
/// # Errors
///
/// When the thread, its window or an event can't be made.
pub fn watch_font_changes(on_change: impl Fn() + Send + 'static) -> io::Result<FontChanges> {
    watch(vec![(Root::Machine, FONTS_KEY.to_owned()), (Root::User, FONTS_KEY.to_owned())], move |_| on_change())
}

/// Where a registry key is.
#[derive(Clone, Copy)]
enum Root {
    Machine,
    User,
}

fn watch(keys: Vec<(Root, String)>, on_change: impl Fn(Heard) + Send + 'static) -> io::Result<FontChanges> {
    let stop = Arc::new(Event::new()?);
    let stopped = Arc::clone(&stop);
    let (ready, listening) = mpsc::channel();
    let thread = std::thread::Builder::new().name("font-changes".into()).spawn(move || {
        let made = Window::new().and_then(|window| {
            let keys: io::Result<Vec<_>> = keys.iter().map(|(root, path)| WatchedKey::new(*root, path)).collect();
            Ok((window, keys?))
        });
        match made {
            Ok((_window, mut keys)) => {
                let _ = ready.send(Ok(()));
                listen(&stopped, &mut keys, on_change);
            }
            Err(error) => {
                let _ = ready.send(Err(error));
            }
        }
    })?;
    let changes = FontChanges { stop, thread: Some(thread) };
    listening.recv().unwrap_or_else(|_| Err(io::Error::other("the font change thread ended")))?;
    Ok(changes)
}

/// Waits for the notices until `stop` is set.
fn listen(stop: &Event, keys: &mut [WatchedKey], on_change: impl Fn(Heard)) {
    let handles: Vec<HANDLE> = std::iter::once(stop.raw()).chain(keys.iter().map(|key| key.event.raw())).collect();
    loop {
        let woken = wait(&handles);
        // Also when an event woke the thread, so a program that broadcasts never waits for the next one.
        let broadcast = dispatch_messages();
        let key = match woken {
            Some(0) | None => return,
            Some(at) => keys.get_mut(at - 1),
        };
        let registry = key.is_some();
        // Asked for again before the change is told, so a change made meanwhile is heard.
        if let Some(key) = key {
            key.listen_again();
        }
        if broadcast || registry {
            // A key that was missing can be there now.
            keys.iter_mut().filter(|key| key.key.is_none()).for_each(WatchedKey::listen_again);
        }
        let heard = [registry.then_some(Heard::Registry), broadcast.then_some(Heard::Broadcast)];
        if !tell(stop, heard.into_iter().flatten(), &on_change) {
            return;
        }
    }
}

/// Calls `on_change` for each notice until `stop` is set, which `on_change` can do by dropping the watch. Whether it is
/// not set.
fn tell(stop: &Event, heard: impl IntoIterator<Item = Heard>, on_change: impl Fn(Heard)) -> bool {
    for notice in heard {
        if stop.take() {
            return false;
        }
        on_change(notice);
    }
    true
}

/// Waits until one of `handles` is signaled or a message arrives: the position of the handle, or the number of handles
/// for a message. `None` when waiting failed.
#[allow(unsafe_code)]
fn wait(handles: &[HANDLE]) -> Option<usize> {
    let count = u32::try_from(handles.len()).ok()?;
    // SAFETY: the pointer and the count are those of `handles`, whose events are open while the caller holds them.
    let woken = unsafe { MsgWaitForMultipleObjects(count, handles.as_ptr(), 0, INFINITE, QS_ALLINPUT) };
    // `WAIT_OBJECT_0` is 0.
    usize::try_from(woken).ok().filter(|at| *at <= handles.len())
}

thread_local! {
    /// The window of this thread got `WM_FONTCHANGE`.
    static BROADCAST: Cell<bool> = const { Cell::new(false) };
}

/// Hands this thread's waiting messages to its window. Whether `WM_FONTCHANGE` was among them.
#[allow(unsafe_code)]
fn dispatch_messages() -> bool {
    let mut message = MSG::default();
    // SAFETY: `message` outlives both calls, which write it and read it. A null window takes the messages of every window
    // of this thread.
    unsafe {
        while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&message);
        }
    }
    BROADCAST.take()
}

#[allow(unsafe_code)]
extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_FONTCHANGE {
        BROADCAST.set(true);
        return 0;
    }
    // SAFETY: the arguments Windows gave this function, passed on unchanged.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// A hidden top-level window of this thread, which gets broadcasts. It has a window class of its own.
struct Window {
    window: HWND,
    class: Vec<u16>,
    module: HINSTANCE,
}

impl Window {
    #[allow(unsafe_code)]
    fn new() -> io::Result<Self> {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let class = wide(&format!("craft-font-changes-{}", MADE.fetch_add(1, Ordering::Relaxed)));
        // SAFETY: a null name asks for the module of the running program, which stays loaded.
        let module = unsafe { GetModuleHandleW(null()) };
        let described = WNDCLASSEXW {
            cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).map_err(io::Error::other)?,
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        // SAFETY: `described` has its own size, a window procedure of this module and a NUL-terminated name, and outlives
        // the call, which copies it.
        if unsafe { RegisterClassExW(&described) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the class name is NUL-terminated and was just registered for `module`; the other pointers may be null.
        let window = unsafe {
            CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class.as_ptr(), null(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), module, null())
        };
        let error = io::Error::last_os_error();
        let made = Self { window, class, module };
        if window.is_null() { Err(error) } else { Ok(made) }
    }
}

impl Drop for Window {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the window, when it was made, and its class are this value's own, and it is dropped on the thread that
        // made them: it is not `Send`.
        unsafe {
            if !self.window.is_null() {
                DestroyWindow(self.window);
            }
            UnregisterClassW(self.class.as_ptr(), self.module);
        }
    }
}

/// An event that one wait resets.
struct Event(OwnedHandle);

impl Event {
    #[allow(unsafe_code)]
    fn new() -> io::Result<Self> {
        // SAFETY: null attributes and a null name ask for the defaults and an event without a name.
        let handle = unsafe { CreateEventW(null(), 0, 0, null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a new handle that nothing else owns.
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle) }))
    }

    fn raw(&self) -> HANDLE {
        self.0.as_raw_handle()
    }

    #[allow(unsafe_code)]
    fn set(&self) {
        // SAFETY: the event is open while `self` is.
        unsafe { SetEvent(self.raw()) };
    }

    /// Whether it was set, which this resets.
    #[allow(unsafe_code)]
    fn take(&self) -> bool {
        // SAFETY: the event is open while `self` is, and a timeout of 0 returns at once.
        unsafe { WaitForSingleObject(self.raw(), 0) == WAIT_OBJECT_0 }
    }
}

/// A registry key whose changes set an event. While the key doesn't exist, the making of a key beside it does.
struct WatchedKey {
    root: HKEY,
    path: Vec<u16>,
    /// The key that holds it.
    parent: Vec<u16>,
    event: Event,
    /// The key itself, or its parent; `None` while neither can be watched.
    key: Option<HKEY>,
    /// `key` is the key itself.
    found: bool,
}

impl WatchedKey {
    fn new(root: Root, path: &str) -> io::Result<Self> {
        let root = match root {
            Root::Machine => HKEY_LOCAL_MACHINE,
            Root::User => HKEY_CURRENT_USER,
        };
        let parent = wide(path.rsplit_once('\\').map_or("", |(parent, _)| parent));
        let mut key = Self { root, path: wide(path), parent, event: Event::new()?, key: None, found: false };
        key.listen_again();
        Ok(key)
    }

    /// Asks for the next change: Windows reports one for each time it is asked.
    fn listen_again(&mut self) {
        // A key that was deleted can't be asked.
        if self.found && !self.ask() {
            self.close();
        }
        if self.found || self.find() {
            return;
        }
        // The parent stays open while the key is missing: closing it would set the event again.
        if self.key.is_none() {
            self.key = self.open(&self.parent);
        }
        if !self.ask() {
            self.close();
        }
        // The key can have been made before its parent was asked.
        self.find();
    }

    /// Opens the key itself and asks for its next change, when it exists.
    fn find(&mut self) -> bool {
        let Some(key) = self.open(&self.path) else { return false };
        self.close();
        (self.key, self.found) = (Some(key), true);
        if !self.ask() {
            self.close();
        }
        self.found
    }

    #[allow(unsafe_code)]
    fn open(&self, path: &[u16]) -> Option<HKEY> {
        let mut key = null_mut();
        // SAFETY: the root is a key that is always open, `path` is one of this value's NUL-terminated paths, and `key`
        // outlives the call, which writes it.
        let opened = unsafe { RegOpenKeyExW(self.root, path.as_ptr(), 0, KEY_NOTIFY, &mut key) };
        (opened == ERROR_SUCCESS).then_some(key)
    }

    /// Asks for the next change of the open key: of its values and the keys in it, or of a parent only the keys in it.
    #[allow(unsafe_code)]
    fn ask(&self) -> bool {
        let Some(key) = self.key else { return false };
        let changes = if self.found { REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET } else { REG_NOTIFY_CHANGE_NAME };
        // SAFETY: the key was opened with `KEY_NOTIFY`, and the event stays open until after the key is closed.
        unsafe { RegNotifyChangeKeyValue(key, 0, changes, self.event.raw(), 1) == ERROR_SUCCESS }
    }

    #[allow(unsafe_code)]
    fn close(&mut self) {
        self.found = false;
        if let Some(key) = self.key.take() {
            // SAFETY: the key was opened by `open` and is closed once: it was just taken out.
            unsafe { RegCloseKey(key) };
        }
    }
}

impl Drop for WatchedKey {
    fn drop(&mut self) {
        self.close();
    }
}

/// `text` as a NUL-terminated UTF-16 string.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use windows_registry::CURRENT_USER;

    use super::*;

    /// Waits for the notice `heard`; other programs' notices can come before it.
    fn wait_for(notices: &mpsc::Receiver<Heard>, heard: Heard) {
        while notices.recv_timeout(Duration::from_secs(30)).expect("the notice arrives") != heard {}
    }

    #[test]
    fn a_font_change_broadcast_is_heard_without_a_window_of_the_app() {
        let (tx, rx) = mpsc::channel();
        let _changes = watch(Vec::new(), move |heard| {
            let _ = tx.send(heard);
        })
        .unwrap();
        crate::broadcast_font_change();
        wait_for(&rx, Heard::Broadcast);
    }

    #[test]
    fn each_change_of_a_registry_key_is_heard() {
        let path = format!(r"Software\craft-font-os-windows-test-{}", std::process::id());
        let key = CURRENT_USER.create(&path).unwrap();
        let (tx, rx) = mpsc::channel();
        let changes = watch(vec![(Root::User, path.clone())], move |heard| {
            let _ = tx.send(heard);
        })
        .unwrap();
        key.set_string("Test Sans (TrueType)", r"C:\Elsewhere\Test.ttf").unwrap();
        wait_for(&rx, Heard::Registry);
        key.remove_value("Test Sans (TrueType)").unwrap();
        wait_for(&rx, Heard::Registry);
        drop(changes);
        CURRENT_USER.remove_tree(&path).unwrap();
    }

    /// One wake can bring both notices.
    #[test]
    fn a_watch_stopped_by_the_first_notice_does_not_tell_the_second() {
        let stop = Event::new().unwrap();
        let calls = Cell::new(0);
        let both = [Heard::Registry, Heard::Broadcast];
        assert!(tell(&stop, both, |_| calls.set(calls.get() + 1)));
        assert_eq!(calls.replace(0), 2);
        let stopped = |_| {
            calls.set(calls.get() + 1);
            stop.set();
        };
        assert!(!tell(&stop, both, stopped));
        assert_eq!(calls.get(), 1);
    }

    /// Dropping it there doesn't wait for the thread that is dropping it.
    #[test]
    fn a_watch_dropped_by_its_own_function_ends() {
        let path = format!(r"Software\craft-font-os-windows-test-drop-{}", std::process::id());
        let key = CURRENT_USER.create(&path).unwrap();
        let held = Arc::new(std::sync::Mutex::new(None));
        let (tx, rx) = mpsc::channel();
        let own = Arc::clone(&held);
        let changes = watch(vec![(Root::User, path.clone())], move |_| {
            drop(own.lock().unwrap().take());
            let _ = tx.send(());
        });
        *held.lock().unwrap() = Some(changes.unwrap());
        key.set_string("Test Sans (TrueType)", r"C:\Elsewhere\Test.ttf").unwrap();
        rx.recv_timeout(Duration::from_secs(60)).unwrap();
        // The thread's end drops the function and its sender.
        while rx.recv().is_ok() {}
        assert!(held.lock().unwrap().is_none());
        CURRENT_USER.remove_tree(&path).unwrap();
    }

    /// The user's font key is missing until the first font is installed for the user alone.
    #[test]
    fn a_registry_key_made_or_deleted_later_is_heard() {
        let path = format!(r"Software\craft-font-os-windows-test-later-{}", std::process::id());
        let root = Root::User;
        let mut watched = WatchedKey::new(root, &path).unwrap();
        assert!(watched.key.is_some() && !watched.found, "the key that would hold it is watched");
        let key = CURRENT_USER.create(&path).unwrap();
        assert_eq!(wait(&[watched.event.raw()]), Some(0));
        watched.listen_again();
        assert!(watched.found);
        key.set_string("Test Sans (TrueType)", r"C:\Elsewhere\Test.ttf").unwrap();
        assert_eq!(wait(&[watched.event.raw()]), Some(0));
        watched.listen_again();
        drop(key);
        CURRENT_USER.remove_tree(&path).unwrap();
        // Emptying the key and deleting it can be two changes.
        while watched.found {
            assert_eq!(wait(&[watched.event.raw()]), Some(0));
            watched.listen_again();
        }
        assert!(watched.key.is_some(), "its parent is watched again");
    }

    /// Dropping it ends its thread, which drops the function.
    #[test]
    fn a_dropped_watch_has_ended() {
        let (tx, rx) = mpsc::channel();
        let changes = watch_font_changes(move || {
            let _ = tx.send(());
        })
        .unwrap();
        drop(changes);
        while rx.try_recv().is_ok() {}
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }
}
