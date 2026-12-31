//! The reopen Apple event: a click on the Dock icon, or the app opened again from Finder, while it runs.
//!
//! AppKit sends a running app `kAEReopenApplication` ('rapp') for these. winit owns no handler for it, so an app
//! with no window open does nothing, where a Mac app opens a window. The handler is registered with
//! `NSAppleEventManager`, which leaves winit's application delegate alone.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class, msg_send, sel};
use objc2_foundation::{NSObject, NSObjectProtocol};

const CLASS: u32 = u32::from_be_bytes(*b"aevt");
const REOPEN: u32 = u32::from_be_bytes(*b"rapp");

/// The closure a [`Reopen`] calls.
pub struct Ivars {
    on_reopen: Box<dyn Fn()>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class implements no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    #[name = "CraftReopenHandler"]
    /// The handler of the reopen Apple event; see [`on_reopen`].
    pub struct Reopen;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for Reopen {}

    impl Reopen {
        // SAFETY: NSAppleEventManager sends the event and the reply descriptors, the signature registered below.
        #[unsafe(method(handleReopen:withReplyEvent:))]
        fn handle(&self, _event: &AnyObject, _reply: &AnyObject) {
            (self.ivars().on_reopen)();
        }
    }
);

thread_local! {
    static HANDLERS: std::cell::RefCell<Vec<Retained<Reopen>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Keeps the reopen handler registered. Dropping the active guard restores the previous live registration.
pub struct ReopenHandler {
    handler: Retained<Reopen>,
}

impl Drop for ReopenHandler {
    fn drop(&mut self) {
        HANDLERS.with_borrow_mut(|handlers| {
            let own = |entry: &Retained<Reopen>| std::ptr::eq(&**entry, &*self.handler);
            let current = handlers.last().is_some_and(own);
            handlers.retain(|entry| !own(entry));
            if current {
                register(handlers.last().map(std::ops::Deref::deref));
            }
        });
    }
}

fn register(handler: Option<&Reopen>) {
    // SAFETY: The manager takes two event codes. The guards keep the target of its two-descriptor selector alive.
    unsafe {
        let manager: Retained<AnyObject> = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        if let Some(handler) = handler {
            let _: () = msg_send![&*manager, setEventHandler: handler, andSelector: sel!(handleReopen:withReplyEvent:),
                forEventClass: CLASS, andEventID: REOPEN];
        } else {
            let _: () = msg_send![&*manager, removeEventHandlerForEventClass: CLASS, andEventID: REOPEN];
        }
    }
}

/// Calls `on_reopen`, on the main thread, each time the user clicks the app's Dock icon or opens the app again while
/// it runs. It must return quickly: wake the app's loop (`egui::Context::request_repaint`) and let the next pass open
/// the window. Hold the returned guard for as long as the app runs. `None` off the main thread.
pub fn on_reopen(on_reopen: impl Fn() + 'static) -> Option<ReopenHandler> {
    let mtm = MainThreadMarker::new()?;
    let this = Reopen::alloc(mtm).set_ivars(Ivars { on_reopen: Box::new(on_reopen) });
    // SAFETY: NSObject's designated initializer, called once on the allocated subclass.
    let handler: Retained<Reopen> = unsafe { msg_send![super(this), init] };
    HANDLERS.with_borrow_mut(|handlers| handlers.push(handler.clone()));
    register(Some(&handler));
    Some(ReopenHandler { handler })
}
