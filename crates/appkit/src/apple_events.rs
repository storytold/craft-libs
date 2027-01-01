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
//! A bookmark (`'bmrk'`) item is resolved by Foundation alone. Its recorded path is not read, so a bookmark that
//! Foundation cannot resolve yields no path, and nothing can be opened in its place.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol, ns_string};

/// The most items an open-documents event may carry. A longer list is refused whole, so one event never queues more
/// than this many items.
pub const MAX_ITEMS: usize = 4096;

/// One item of an open-documents event.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OpenedItem {
    /// The path of the file the item names, as Foundation gives it. For a bookmark, the path Foundation resolved it to;
    /// `None` when Foundation resolved nothing, or the item is no file URL.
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
    unsafe impl NSObjectProtocol for Handler {}
    impl Handler {
        #[unsafe(method(installHandlers:))]
        fn will_finish(&self, _notification: &NSNotification) {
            self.register();
        }

        // SAFETY: Apple-event selectors take two NSAppleEventDescriptor objects and return void.
        #[unsafe(method(openDocuments:withReplyEvent:))]
        fn open(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            // SAFETY: keyDirectObject ('----') is an AEKeyword, a u32; Cocoa returns a nullable descriptor.
            let direct: Option<Retained<NSAppleEventDescriptor>> = unsafe {
                msg_send![event, paramDescriptorForKeyword: u32::from_be_bytes(*b"----")]
            };
            let Some(direct) = direct else {
                return;
            };
            if let Some(items) = items(&direct) {
                self.ivars().push(AppleEvent::Open(items));
            }
        }

        // SAFETY: Apple-event selectors take two NSAppleEventDescriptor objects and return void.
        #[unsafe(method(quitApplication:withReplyEvent:))]
        fn quit(&self, _event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            // A synchronous file chooser runs a nested AppKit loop. End it so the queued normal-exit request can
            // reach the UI loop.
            let app = NSApplication::sharedApplication(self.mtm());
            if app.modalWindow().is_some() {
                app.abortModal();
            }
            self.ivars().push(AppleEvent::Quit);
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
/// them.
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
        // SAFETY: unregisters the exact observer and our own two handlers before the handler is released.
        // Four-character codes are u32.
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

/// One item: the path of its file URL, when it has one, and whether it is a bookmark. The bookmark's data is not read.
fn item(descriptor: &NSAppleEventDescriptor) -> OpenedItem {
    let path = descriptor.fileURLValue().filter(|url| url.isFileURL()).and_then(|url| url.path()).map(|path| PathBuf::from(path.to_string()));
    // SAFETY: descriptorType returns a DescType, a four-character code with a u32 ABI.
    let descriptor_type: u32 = unsafe { msg_send![descriptor, descriptorType] };
    OpenedItem { path, bookmark: descriptor_type == u32::from_be_bytes(*b"bmrk") }
}

/// An item the descriptor system gave no descriptor for.
fn nothing() -> OpenedItem {
    OpenedItem { path: None, bookmark: false }
}

#[cfg(test)]
mod tests;
