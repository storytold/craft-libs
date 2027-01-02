//! The open-documents and quit Apple events, as messages for the UI thread.
//!
//! LaunchServices sends an open-documents event (`'aevt'`/`'odoc'`) when Finder opens a file, and a quit event
//! (`'aevt'`/`'quit'`) when the system asks the app to quit. The handlers are registered with
//! `NSAppleEventManager`, which leaves the application delegate that winit owns alone. They run on the main thread and
//! only queue what they hear; the caller drains the queue there.
//!
//! GetURL (`'GURL'`) is not registered. The system gives that event to the process's one handler, so taking it would
//! take every link of a scheme the app declares, and nothing here reads links.
//!
//! A bookmark (`'bmrk'`) item is resolved by Foundation without UI or volume mounting. When a recorded file is moved or
//! deleted and another file sits at its old path, Foundation can fall back to the replacement at that path and mark the
//! bookmark stale. The resolved path is therefore kept only when the resolved file passes an identity check against what
//! the bookmark recorded. The two cases are not equally strong:
//! - Explicit identifier (strict): if the bookmark recorded `NSURLFileResourceIdentifierKey`, the resolved file must carry
//!   the same identifier. Two different files do not share one.
//! - Standard Finder, Dock, and LaunchServices bookmarks omit `NSURLFileResourceIdentifierKey` and record volume UUID,
//!   creation date, and path instead. For these the check is a bounded metadata heuristic, not strict identity. The
//!   resolved path is kept only when both `NSURLVolumeUUIDStringKey` and `NSURLCreationDateKey` match the resolved file
//!   and, if Foundation marked the bookmark stale, resolution landed at a different path than the recorded path. Two
//!   different files on the same volume with equal creation dates are indistinguishable by this check. So a replacement
//!   that shares both values is accepted when the bookmark is not stale, whatever its path. A stale bookmark that resolves
//!   to the recorded path is refused, since that is the fallback to a replacement at the old name.
//! - A bookmark recording neither a file resource identifier nor both volume UUID and creation date is refused. Missing
//!   metadata is refused rather than inferred.
//!
//! The decision for standard bookmarks is in the `identity` module. It takes plain values and makes no Foundation calls.
//!
//! To inspect what a sender supplies, set `CRAFT_TRACE_APPLE_EVENTS=1` **at build time** for a debug build.
//! Each document descriptor then writes its type, stored-identifier presence, staleness, and acceptance to stderr.
//! No paths, identifier values or bookmark bytes are logged.
//!
//! Refusals are reported as follows. An open-documents event whose list is longer than [`MAX_ITEMS`] gets an error in its
//! reply (`-50`, paramErr, with a message). An event with no direct object, and a bookmark that fails the identity check
//! or cannot be resolved, are refused silently. The caller checks the resolved bookmark's path and decides which plain file
//! URLs to open. The reply has already gone when the caller drains the queue.
//!
//! [`DocumentEvents`] unregisters the two handlers when it is dropped, whether or not another handler has since replaced
//! them: NSAppleEventManager keeps no record of which handler is set, so nothing here can check. An app that sets its own
//! open-documents or quit handler must not rely on that handler surviving the listener's drop.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSArray, NSData, NSDictionary, NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol,
    NSString, NSURL, NSURLBookmarkResolutionOptions, NSURLCreationDateKey, NSURLFileResourceIdentifierKey, NSURLPathKey, NSURLVolumeUUIDStringKey,
    ns_string,
};

mod identity;

use identity::default_bookmark_accepted;

/// The most items an open-documents event may carry. A longer list is refused whole, so one event never queues more
/// than this many items.
pub const MAX_ITEMS: usize = 4096;

/// The error number that the reply of a refused open-documents event carries: `paramErr`.
const PARAM_ERROR: i32 = -50;

/// One item of an open-documents event.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OpenedItem {
    /// The path of the file the item names, as Foundation gives it. For a bookmark, the path Foundation resolved it to,
    /// kept only when it passes the identity check (see the module docs); `None` when nothing is kept, or the item is no
    /// file URL.
    pub path: Option<PathBuf>,
    /// Whether the item is a bookmark (`'bmrk'`) rather than a file URL.
    pub bookmark: bool,
}

/// An event the handlers heard.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AppleEvent {
    /// An open-documents event: its items in the order they were sent.
    Open(Vec<OpenedItem>),
    /// A quit event.
    Quit,
}

/// The events the handlers heard, waiting for the UI thread. It is not `Send`: it stays on the main thread.
#[derive(Clone, Default)]
pub struct Inbox(Rc<RefCell<Pending>>);

#[derive(Default)]
struct Pending {
    events: Vec<AppleEvent>,
    wake: Option<Rc<dyn Fn()>>,
}

impl Inbox {
    /// Takes the queued events, in the order they arrived.
    pub fn drain(&self) -> Vec<AppleEvent> {
        std::mem::take(&mut self.0.borrow_mut().events)
    }

    /// Sets the call that runs after each event is queued. It runs on the main thread with no borrow of the inbox held.
    pub fn set_wake(&self, wake: impl Fn() + 'static) {
        self.0.borrow_mut().wake = Some(Rc::new(wake));
    }

    fn push(&self, event: AppleEvent) {
        let wake = {
            let mut pending = self.0.borrow_mut();
            pending.events.push(event);
            pending.wake.clone()
        };
        if let Some(wake) = wake {
            wake();
        }
    }
}

define_class!(
    // SAFETY: NSObject has no subclass invariants; callbacks and ivars stay on the main thread.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Inbox]
    struct Handler;
    // SAFETY: NSObjectProtocol is the root protocol that NSObject implements, and Handler is an NSObject subclass; the
    // protocol adds no method that Handler must implement, so conforming is sound.
    unsafe impl NSObjectProtocol for Handler {}
    impl Handler {
        #[unsafe(method(installHandlers:))]
        fn will_finish(&self, _notification: &NSNotification) {
            self.register();
        }

        // SAFETY: Apple-event selectors take two NSAppleEventDescriptor objects and return void.
        #[unsafe(method(openDocuments:withReplyEvent:))]
        fn open(&self, event: &NSAppleEventDescriptor, reply: &NSAppleEventDescriptor) {
            // SAFETY: keyDirectObject ('----') is an AEKeyword, a u32; Cocoa returns a nullable descriptor.
            let direct: Option<Retained<NSAppleEventDescriptor>> = unsafe {
                msg_send![event, paramDescriptorForKeyword: u32::from_be_bytes(*b"----")]
            };
            let Some(direct) = direct else {
                return;
            };
            match items(&direct) {
                Some(items) => self.ivars().push(AppleEvent::Open(items)),
                None => refuse(reply, PARAM_ERROR, "too many items in one open request"),
            }
        }

        // SAFETY: Apple-event selectors take two NSAppleEventDescriptor objects and return void.
        #[unsafe(method(quitApplication:withReplyEvent:))]
        fn quit(&self, _event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            // Queue first so delivery does not depend on returning from the file chooser's nested loop.
            self.ivars().push(AppleEvent::Quit);
            let app = NSApplication::sharedApplication(self.mtm());
            if app.modalWindow().is_some() {
                app.abortModal();
            }
        }
    }
);

impl Handler {
    fn register(&self) {
        let manager = NSAppleEventManager::sharedAppleEventManager();
        // SAFETY: both selectors above have Apple's two-descriptor signature. The owner keeps the handler until the
        // registration is dropped, which removes these handlers first; four-character codes are u32.
        unsafe {
            let _: () = msg_send![&*manager, setEventHandler: self,
                andSelector: sel!(openDocuments:withReplyEvent:),
                forEventClass: u32::from_be_bytes(*b"aevt"), andEventID: u32::from_be_bytes(*b"odoc")];
            let _: () = msg_send![&*manager, setEventHandler: self,
                andSelector: sel!(quitApplication:withReplyEvent:),
                forEventClass: u32::from_be_bytes(*b"aevt"), andEventID: u32::from_be_bytes(*b"quit")];
        }
    }
}

/// Whether the handlers are registered in this process. They are registered once: a second registration would replace
/// the first, and dropping either would then remove the other's handlers.
static REGISTERED: AtomicBool = AtomicBool::new(false);

/// Keeps the open-documents and quit handlers registered. Hold it until the event loop returns; dropping it unregisters
/// them, and also the handlers of any other code that has since set the same two events, because the system records
/// no owner of a handler that could be checked first (see the module docs).
pub struct DocumentEvents(Retained<Handler>);

impl DocumentEvents {
    /// Registers the handlers and returns them with the inbox they fill. Call on the main thread before the event loop
    /// starts, so the event that launched the app is caught too.
    ///
    /// `None` when the call is not on the main thread, or the handlers are already registered in this process.
    pub fn install() -> Option<(Self, Inbox)> {
        let mtm = MainThreadMarker::new()?;
        if REGISTERED.swap(true, Ordering::AcqRel) {
            return None;
        }
        let inbox = Inbox::default();
        let allocated = Handler::alloc(mtm).set_ivars(inbox.clone());
        // SAFETY: NSObject's init completes the allocated subclass; it is called once, on the main thread.
        let handler: Retained<Handler> = unsafe { msg_send![super(allocated), init] };
        // Register at will-finish-launching, after AppKit's setup but before Finder's launch event. The notification
        // name is a static string, and the observer is the handler the registration keeps.
        // SAFETY: the observer is the retained handler, which lives as long as this registration.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &handler,
                sel!(installHandlers:),
                Some(ns_string!("NSApplicationWillFinishLaunchingNotification")),
                None,
            );
        }
        handler.register();
        Some((Self(handler), inbox))
    }
}

impl Drop for DocumentEvents {
    fn drop(&mut self) {
        // Unregisters the process's open-documents and quit handlers without checking that they are still ours: the
        // manager has no query for the current handler, so a handler another caller set since registration is removed
        // too. This is the limitation the module docs and `DocumentEvents` state.
        // SAFETY: unregisters the exact observer and the two event handlers before the handler is released, which
        // leaves no registration that calls into it. Four-character codes are u32.
        unsafe {
            NSNotificationCenter::defaultCenter().removeObserver(&self.0);
            let manager = NSAppleEventManager::sharedAppleEventManager();
            for (class, id) in [(*b"aevt", *b"odoc"), (*b"aevt", *b"quit")] {
                let _: () = msg_send![&*manager, removeEventHandlerForEventClass: u32::from_be_bytes(class),
                    andEventID: u32::from_be_bytes(id)];
            }
        }
        REGISTERED.store(false, Ordering::Release);
    }
}

/// The items of an open-documents event's direct object. A descriptor that is no list counts no items and is one item
/// itself: a single file. A list gives its items in order. `None` when the list holds more than [`MAX_ITEMS`] items, or
/// a negative count.
fn items(direct: &NSAppleEventDescriptor) -> Option<Vec<OpenedItem>> {
    let count = direct.numberOfItems();
    if count == 0 {
        return Some(vec![item(direct)]);
    }
    if !(1..=MAX_ITEMS as isize).contains(&count) {
        return None;
    }
    Some((1..=count).map(|index| direct.descriptorAtIndex(index).as_deref().map_or_else(nothing, item)).collect())
}

/// One item: the path of its file URL, when it has one, and whether it is a bookmark. A bookmark's path is kept only when
/// it passes the identity check (see [`resolve_bookmark`]).
fn item(descriptor: &NSAppleEventDescriptor) -> OpenedItem {
    // SAFETY: descriptorType returns a DescType, a four-character code with a u32 ABI.
    let descriptor_type: u32 = unsafe { msg_send![descriptor, descriptorType] };
    let bookmark = descriptor_type == u32::from_be_bytes(*b"bmrk");
    let (path, trace_info) = if bookmark {
        resolve_bookmark(&descriptor.data())
    } else {
        let path = descriptor.fileURLValue().filter(|url| url.isFileURL()).and_then(|url| url.path()).map(|path| PathBuf::from(path.to_string()));
        (path, BookmarkTrace { stored_file_id: "n/a", stale: "n/a" })
    };
    #[cfg(debug_assertions)]
    if option_env!("CRAFT_TRACE_APPLE_EVENTS") == Some("1") {
        use std::io::Write as _;

        let accepted = if path.is_some() { "yes" } else { "no" };
        let _ = writeln!(
            std::io::stderr().lock(),
            "odoc type={descriptor_type:08x} stored_file_id={} stale={} accepted={accepted}",
            trace_info.stored_file_id,
            trace_info.stale,
        );
    }
    let _ = trace_info;
    OpenedItem { path, bookmark }
}

struct BookmarkTrace {
    stored_file_id: &'static str,
    stale: &'static str,
}

/// Resolves a bookmark without UI or volume mounting and checks the resolved file against what the bookmark recorded,
/// returning the path only when the check passes. An explicit `NSURLFileResourceIdentifierKey` is compared strictly. A
/// standard bookmark without one goes through [`verify_default_bookmark`], which is a metadata heuristic.
fn resolve_bookmark(bookmark: &NSData) -> (Option<PathBuf>, BookmarkTrace) {
    // SAFETY: NSURL*Key constants are immutable NSString statics initialized by Foundation before app code runs.
    let (file_id_key, volume_uuid_key, creation_date_key, path_key) =
        unsafe { (NSURLFileResourceIdentifierKey, NSURLVolumeUUIDStringKey, NSURLCreationDateKey, NSURLPathKey) };
    let keys = NSArray::from_slice(&[file_id_key, volume_uuid_key, creation_date_key, path_key]);
    let recorded = NSURL::resourceValuesForKeys_fromBookmarkData(&keys, bookmark);
    let recorded_id = recorded.as_ref().and_then(|values| values.objectForKey(file_id_key));
    let stored_file_id = if recorded_id.is_some() { "present" } else { "missing" };

    let mut is_stale = Bool::NO;
    let options = NSURLBookmarkResolutionOptions::WithoutUI | NSURLBookmarkResolutionOptions::WithoutMounting;
    // SAFETY: `bookmark` is a valid NSData reference, `relative_url` is None, and `&mut is_stale` is a valid
    // stack-allocated out-pointer for the duration of the call.
    let Ok(url) =
        (unsafe { NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(bookmark, options, None, &mut is_stale) })
    else {
        return (None, BookmarkTrace { stored_file_id, stale: "unresolved" });
    };
    let stale_flag = is_stale.as_bool();
    let trace = BookmarkTrace { stored_file_id, stale: if stale_flag { "yes" } else { "no" } };
    if !url.isFileURL() {
        return (None, trace);
    }
    let Some(path) = url.path().map(|path| PathBuf::from(path.to_string())) else {
        return (None, trace);
    };

    let accepted = if let Some(recorded_id) = recorded_id {
        resource_value_matches(&url, file_id_key, &recorded_id)
    } else if let Some(values) = recorded.as_ref() {
        verify_default_bookmark(&url, &path, values, volume_uuid_key, creation_date_key, path_key, stale_flag)
    } else {
        false
    };

    (accepted.then_some(path), trace)
}

/// Checks a standard macOS bookmark that omits `NSURLFileResourceIdentifierKey` (the form Finder, Dock, and
/// LaunchServices send). It reads the recorded volume UUID, creation date, and path from the bookmark and the matching
/// values from the resolved file, and passes them with Foundation's staleness flag to [`default_bookmark_accepted`].
///
/// This is a bounded metadata heuristic, not strict identity: two different files on one volume with equal creation
/// dates are indistinguishable, so a replacement that shares both is accepted when the bookmark is not stale.
fn verify_default_bookmark(
    url: &NSURL,
    resolved_path: &Path,
    recorded: &NSDictionary<NSString, AnyObject>,
    volume_uuid_key: &NSString,
    creation_date_key: &NSString,
    path_key: &NSString,
    is_stale: bool,
) -> bool {
    let volume = recorded.objectForKey(volume_uuid_key).map(|value| resource_value_matches(url, volume_uuid_key, &value));
    let created = recorded.objectForKey(creation_date_key).map(|value| resource_value_matches(url, creation_date_key, &value));
    let recorded_path =
        recorded.objectForKey(path_key).and_then(|value| value.downcast_ref::<NSString>().map(|path| PathBuf::from(path.to_string())));
    default_bookmark_accepted(volume, created, is_stale, recorded_path.as_deref(), resolved_path)
}

/// Compares a live URL resource value against a value recorded in the bookmark.
fn resource_value_matches(url: &NSURL, key: &NSString, recorded: &AnyObject) -> bool {
    let mut current: Option<Retained<AnyObject>> = None;
    // SAFETY: getResourceValue:forKey:error: takes an id out-pointer, an NSString key and a nullable NSError** out-pointer.
    // It writes the value (or nil) to `current`, and the error it may return is dropped, so it is not read.
    if unsafe { url.getResourceValue_forKey_error(&mut current, key) }.is_err() {
        return false;
    }
    let Some(current) = current else {
        return false;
    };
    // SAFETY: isEqual: takes one object and returns a BOOL, which objc2's `Bool` reads; both receiver and argument are
    // live objects held by this function.
    let equal: Bool = unsafe { msg_send![recorded, isEqual: &*current] };
    equal.as_bool()
}

/// Sets the error number and message in the reply of an open-documents event, so the sender is told it was refused.
fn refuse(reply: &NSAppleEventDescriptor, number: i32, message: &str) {
    let message = NSString::from_str(message);
    let number = NSAppleEventDescriptor::descriptorWithInt32(number);
    let text = NSAppleEventDescriptor::descriptorWithString(&message);
    // SAFETY: setParamDescriptor:forKeyword: takes an NSAppleEventDescriptor and an AEKeyword, a four-character code
    // with a u32 ABI. 'errn' and 'errs' are the keywords of an Apple event's error number and error string; the reply
    // is the one the manager passed to the handler, which is live for the handler's call.
    unsafe {
        let _: () = msg_send![reply, setParamDescriptor: &*number, forKeyword: u32::from_be_bytes(*b"errn")];
        let _: () = msg_send![reply, setParamDescriptor: &*text, forKeyword: u32::from_be_bytes(*b"errs")];
    }
}

/// An item the descriptor system gave no descriptor for.
fn nothing() -> OpenedItem {
    OpenedItem { path: None, bookmark: false }
}

#[cfg(test)]
mod tests;
