//! The open-document events macOS hands an application, behind a safe API: the paths of the files
//! that Finder, Open With, the Dock and `open` deliver, at launch and while the application runs.
//!
//! macOS does not pass a file opened this way as a command-line argument: it sends an
//! open-document event (`application:openURLs:`), both to an application it launches for the
//! file and to one that is already running. The windowing library registers no application
//! delegate (the pinned winit documents the pattern in its `platform/macos.rs`), so this
//! crate's delegate can take the role. [`observe_file_open`] installs it; the paths arrive
//! through its callback on the main thread. Only file URLs reach the callback; each path is
//! as `NSURL`'s `path` reports it, percent-decoding included.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::mutability::MainThreadOnly;
use objc2::{ClassType, MainThreadMarker, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSApplicationDelegate};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSString, NSURL};

/// The callback of an installed [`observe_file_open`]. It holds the `Arc` the install call
/// received, until the process ends.
static ON_OPEN: Mutex<Option<Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>>> = Mutex::new(None);

/// The paths of the file URLs in `urls`, as `NSURL`'s `path` reports them. Non-file URLs are
/// left out. Pure, so a test can cover the mapping.
fn paths(urls: &NSArray<NSURL>) -> Vec<PathBuf> {
    urls.iter()
        .filter(|url| url.isFileURL())
        .filter_map(|url| url.path().map(|path| PathBuf::from(path.to_string())))
        .collect()
}

/// A copy of the installed callback, if there is one.
fn on_open() -> Option<Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>> {
    ON_OPEN.lock().ok().and_then(|on_open| on_open.clone())
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class implements no `Drop`.
    #[unsafe(super(NSObject))]
    // SAFETY: AppKit calls an application delegate's methods on the main thread only, which
    // the thread kind marks; NSApplicationDelegate is declared MainThreadOnly.
    #[thread_kind = MainThreadOnly]
    struct FileOpenDelegate;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for FileOpenDelegate {}

    // SAFETY: `application:openURLs:` is an optional method of NSApplicationDelegate with the
    // selector's signature: the application that was told to open, and the URLs to open. The
    // method only reads the URLs as paths and calls the installed callback.
    unsafe impl NSApplicationDelegate for FileOpenDelegate {
        #[unsafe(method(application:openURLs:))]
        fn application_openURLs(&self, _application: &NSApplication, urls: &NSArray<NSURL>) {
            if let Some(on_open) = on_open() {
                on_open(paths(urls));
            }
        }
    }
);

/// Calls `on_open` with the paths of the files that macOS opens the application with — files
/// Finder, Open With, the Dock or `open` chose, at launch and while the application runs — from
/// the main thread, each time macOS hands the application files. The first call installs the
/// delegate for the process; a later call replaces nothing and does nothing. Install after the
/// event loop is created (macOS needs the shared application then) and before it runs.
pub fn observe_file_open(mtm: MainThreadMarker, on_open: Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>) {
    static OBSERVE: Once = Once::new();
    OBSERVE.call_once(|| {
        if let Ok(mut installed) = ON_OPEN.lock() {
            *installed = Some(on_open);
        }
        let this = FileOpenDelegate::alloc(mtm);
        // SAFETY: NSObject's designated initializer, called once on the allocated subclass.
        let delegate: Retained<FileOpenDelegate> = unsafe { msg_send![super(this), init] };
        let application = NSApplication::sharedApplication(mtm);
        // SAFETY: the delegate is kept alive for the rest of the process (it is forgotten below,
        // because AppKit keeps the delegate unretained), so the reference stays valid, and the
        // class is only used on the main thread AppKit calls its methods on.
        unsafe { application.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        // SAFETY: the application keeps using the delegate for the rest of the process; keeping
        // the reference alive for just as long is the point of the leak.
        std::mem::forget(delegate);
    });
}

#[cfg(test)]
mod tests {
    use super::paths;
    use objc2::rc::Retained;
    use objc2::{ClassType, msg_send};
    use objc2_foundation::{NSArray, NSString, NSURL};

    /// A file URL with the given path.
    fn file_url(path: &str) -> Retained<NSURL> {
        // SAFETY: `fileURLWithPath:` is a class method that takes the path as its one object
        // argument and returns an autoreleased URL, typed as `Retained`.
        unsafe { msg_send![NSURL::class(), fileURLWithPath: &*NSString::from_str(path)] }
    }

    /// The URL of the given address string, which may be percent-encoded.
    fn url(address: &str) -> Retained<NSURL> {
        // SAFETY: `URLWithString:` is a class method that takes the address as its one object
        // argument and returns an autoreleased URL, or nil for a malformed string. The test
        // only passes well-formed addresses, so the nil case is unreachable.
        let url: Option<Retained<NSURL>> =
            unsafe { msg_send![NSURL::class(), URLWithString: &*NSString::from_str(address)] };
        url.expect("the test addresses are well-formed")
    }

    #[test]
    fn the_paths_of_only_the_file_urls() {
        let urls = NSArray::from_retained_slice(&[
            file_url("/tmp/photo.dng"),
            url("https://example.com/photo.dng"),
            file_url("/tmp/with space.dng"),
            url("file:///tmp/with%20space.dng"),
        ]);
        assert_eq!(
            paths(&urls),
            [
                "/tmp/photo.dng",
                "/tmp/with space.dng",
                "/tmp/with space.dng",
            ]
            .map(std::path::PathBuf::from)
        );
    }
}
