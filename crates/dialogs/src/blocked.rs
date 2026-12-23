//! The windows a native dialog blocks beside its parent, on Windows.
//!
//! A native dialog disables only the window it is opened for. Another window with the same owner (a floating document or
//! palette of the main window) would still take a click, which brings it in front of the dialog.
//!
//! No `unsafe` here: craft-win32 and winsafe wrap the calls.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winsafe::{self as w, co};

/// How far a chain of owners is followed.
const MOST_OWNERS: usize = 16;

/// Windows that take no input until this is dropped.
#[derive(Debug, Default)]
pub(crate) struct Blocked(Vec<isize>);

impl Blocked {
    /// Blocks the windows of this thread that belong together with `parent` through their owners. Not `parent` itself,
    /// which the dialog disables and enables, and not a window that is disabled already. Call it before the dialog shows.
    pub(crate) fn beside(parent: &impl HasWindowHandle) -> Self {
        let raw = match parent.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
            _ => return Blocked::default(),
        };
        Self::beside_raw(raw)
    }

    fn beside_raw(parent: isize) -> Self {
        // `GetAncestor(GA_ROOTOWNER)` stops at an owned window that is not a pop-up, as a document window is.
        let root = |window: isize| {
            let owner = |window: &isize| craft_win32::handle(*window).GetWindow(co::GW::OWNER).ok().map(|owner| craft_win32::raw(&owner));
            std::iter::successors(Some(window), owner).take(MOST_OWNERS).last()
        };
        let family = root(parent);
        let mut blocked = Blocked::default();
        // An error leaves the windows found so far, which are blocked and unblocked all the same.
        let _ = w::EnumThreadWindows(w::GetCurrentThreadId(), |window: w::HWND| {
            let raw = craft_win32::raw(&window);
            if raw != parent && root(raw) == family && window.IsWindowEnabled() {
                window.EnableWindow(false);
                blocked.0.push(raw);
            }
            true
        });
        blocked
    }
}

impl Drop for Blocked {
    fn drop(&mut self) {
        for raw in &self.0 {
            // A window that closed meanwhile ignores this.
            craft_win32::handle(*raw).EnableWindow(true);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::Blocked;
    use craft_ui::testing::trial;
    use std::cell::Cell;
    use std::rc::Rc;
    use winsafe::{co, gui, prelude::*};

    /// A window owned by the dialog's parent takes no input while the dialog is open, so a click cannot bring it in front
    /// of the dialog, and takes it again after. The parent is left to the dialog.
    #[trial]
    fn windows_beside_the_parent_take_no_input_while_a_dialog_is_open() {
        let main = gui::WindowMain::new(gui::WindowMainOpts { title: "main", ..Default::default() });
        let document = gui::WindowModeless::new(&main, gui::WindowModelessOpts { title: "document", ..Default::default() });
        let checked = Rc::new(Cell::new(None));
        let (window, floating, seen) = (main.clone(), document.clone(), checked.clone());
        main.on().wm_timer(1, move || {
            let enabled = || (window.hwnd().IsWindowEnabled(), floating.hwnd().IsWindowEnabled());
            let before = enabled();
            let blocked = Blocked::beside_raw(craft_win32::raw(window.hwnd()));
            let during = enabled();
            drop(blocked);
            seen.set(Some([before, during, enabled()]));
            window.close();
            Ok(())
        });
        let window = main.clone();
        main.on().wm_create(move |_| {
            window.hwnd().SetTimer(1, 10, None)?;
            Ok(0)
        });
        assert!(main.run_main(Some(co::SW::HIDE)).is_ok(), "the windows open");
        let expected = Some([(true, true), (true, false), (true, true)]);
        assert_eq!(checked.get(), expected, "the document is blocked during the dialog only, the main window not at all");
    }
}
