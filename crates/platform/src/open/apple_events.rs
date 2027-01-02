//! macOS open-documents and quit Apple events, fed into a [`FileIntake`](super::FileIntake).
//!
//! Finder double-clicks, Open With, drops on the Dock icon and `open -a App file` don't pass paths on the command line:
//! LaunchServices sends the running (or just-launched) app a `kAEOpenDocuments` ('odoc') Apple event. The handlers are
//! registered by `craft_appkit::apple_events`, which holds the unsafe Objective-C calls behind a safe API. This file
//! decides what the events open, with `documents`.

use craft_appkit::apple_events::{AppleEvent, DocumentEvents, Inbox};

use super::documents::{DocumentItem, open_paths};
use super::{DrainRegistration, IntakeSender};

/// Keeps the Apple-event handlers registered; hold it until the event loop returns.
pub struct AppleEvents {
    _listening: Option<Listening>,
}

/// What a registration holds. Dropped in this field order: the handlers first, then the inbox, then the drain.
struct Listening {
    _events: DocumentEvents,
    // The inbox is not `Send`, so it stays here and in the drain registered on this thread.
    _inbox: Inbox,
    _drain: DrainRegistration,
}

/// Registers the open-documents and quit handlers and routes their events into `sender`: the files an open event
/// names become [`IntakeSender::open`] (an event that names no openable file queues nothing), a quit event
/// [`IntakeSender::quit`], when the app next takes its intake.
///
/// The inbox calls its wake after it has released its borrow, so the wake only asks the UI to repaint; the events are
/// drained on the main thread by `FileIntake::take`.
///
/// Call on the main thread before the event loop starts, so the event that launched the app (a Finder double-click) is
/// caught too. Only one listener is registered per process. A second call returns a listener that hears nothing, and it
/// reports no error: the first listener keeps receiving events. Dropping the first listener removes the open-documents
/// and quit handlers for the process, even if another handler has since replaced them, because the system offers no way
/// to check. Hold the listener until the event loop returns.
///
/// GetURL is not taken. The system gives that event to the process's one handler, so a listener that takes it would
/// discard the links of every scheme the app declares. An app with its own URL schemes needs a handler for its links.
///
/// An open request that names more than 4096 items is refused with an error in its reply. A bookmark is silently
/// refused if it fails craft-appkit's identity check or cannot be resolved, including when the target is missing or a
/// directory. An explicit file identifier is matched strictly; a standard Finder bookmark is checked by its volume,
/// creation date and stale-path rule, which is a bounded metadata heuristic and not strict identity.
/// Plain file URLs pass their paths to the app even when the path is missing or names something other than a file.
pub fn install(sender: IntakeSender) -> AppleEvents {
    let Some((events, inbox)) = DocumentEvents::install() else {
        return AppleEvents { _listening: None };
    };
    let woken = sender.clone();
    inbox.set_wake(move || woken.wake_ui());
    let source = inbox.clone();
    let drain = sender.register_drain(move |sender| forward(&source, sender));
    // An event queued before the wake was set has no wake to run it.
    sender.wake_ui();
    AppleEvents { _listening: Some(Listening { _events: events, _inbox: inbox, _drain: drain }) }
}

fn forward(inbox: &Inbox, sender: &IntakeSender) {
    for event in inbox.drain() {
        match event {
            AppleEvent::Open(items) => {
                let items: Vec<DocumentItem> = items.iter().map(|item| DocumentItem { path: item.path.clone(), bookmark: item.bookmark }).collect();
                // `open` ignores an empty list, so an event whose items are all refused queues nothing.
                sender.open(open_paths(&items));
            }
            AppleEvent::Quit => sender.quit(),
            // The handlers send only open-documents and quit events.
            _ => {}
        }
    }
}
