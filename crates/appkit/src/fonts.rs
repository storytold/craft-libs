//! CoreText's list of available font files, and its notice that the fonts registered for the login session changed.
//! A font manager registers a font from a folder of its own without installing it, which changes no font folder.

use std::path::PathBuf;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_core_foundation::{CFArray, CFRetained, CFURL};
use objc2_core_text::{CTFontManagerCopyAvailableFontURLs, kCTFontManagerRegisteredFontsChangedNotification};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSString};

/// The files of every font CoreText lists as available: the installed fonts, and the fonts registered for the login
/// session or for this process. A font turned off in Font Book is not among them. It takes about 7 ms with 800 fonts
/// and 70 ms with 3,800.
pub fn available_font_files() -> Vec<PathBuf> {
    // SAFETY: the call takes no arguments and returns an array this process owns.
    let array = unsafe { CTFontManagerCopyAvailableFontURLs() };
    // SAFETY: CoreText documents the array's elements as `CFURL`s.
    let urls: CFRetained<CFArray<CFURL>> = unsafe { CFRetained::cast_unchecked(array) };
    urls.iter().filter_map(|url| url.to_file_path()).collect()
}

/// Calls a function when the registered fonts change, until it is dropped ([`observe_font_changes`]).
#[must_use = "dropping a FontObserver stops it"]
pub struct FontObserver {
    token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl std::fmt::Debug for FontObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontObserver").finish_non_exhaustive()
    }
}

/// Calls `on_change` each time a program registers or unregisters fonts for the login session, from the thread that
/// posts the notice. macOS posts it on the main thread while that thread runs its run loop, as it does in an app with a
/// window; a process without one hears nothing. Any thread can call this.
///
/// The observer is on the process's own notification center. CoreText's header names the distributed center for the
/// session's fonts, but on macOS 27.3 that one delivers nothing when another program registers a font for the session,
/// and the process's own center delivers each change.
pub fn observe_font_changes(on_change: impl Fn() + Send + Sync + 'static) -> FontObserver {
    // macOS sends the notice only to a process that has asked for the fonts.
    drop(available_font_files());
    let block = RcBlock::new(move |_: NonNull<NSNotification>| on_change());
    let name = notice_name();
    // SAFETY: the block takes the notification by pointer without reading it, and what it captured is `Send` and `Sync`,
    // so it can run on any thread. The center copies the block.
    let token = unsafe { NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(Some(&name), None, None, &block) };
    FontObserver { token }
}

/// `kCTFontManagerRegisteredFontsChangedNotification`.
fn notice_name() -> Retained<NSString> {
    // SAFETY: CoreText initializes this immutable string before any code of the app runs.
    let name = unsafe { kCTFontManagerRegisteredFontsChangedNotification };
    NSString::from_str(&name.to_string())
}

impl Drop for FontObserver {
    fn drop(&mut self) {
        // SAFETY: `token` is the object `addObserverForName:object:queue:usingBlock:` returned, removed once (here). The
        // notification center can be used from any thread.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(self.token.as_ref()) };
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// Posts the notice as CoreText does. The center calls the observers before this returns.
    fn post() {
        // SAFETY: a notification without an object, which observers get as none.
        unsafe { NSNotificationCenter::defaultCenter().postNotificationName_object(&notice_name(), None) };
    }

    #[test]
    fn a_notice_reaches_the_observer_until_it_is_dropped() {
        let (tx, rx) = mpsc::channel();
        let observer = observe_font_changes(move || {
            let _ = tx.send(());
        });
        post();
        assert!(rx.try_recv().is_ok(), "the observer hears the notice");
        drop(observer);
        post();
        assert!(rx.try_recv().is_err(), "a dropped observer hears nothing");
    }

    #[test]
    fn the_available_fonts_are_files_with_full_paths() {
        let files = available_font_files();
        assert!(files.iter().any(|file| file.is_file()));
        assert!(files.iter().all(|file| file.is_absolute()));
    }
}
