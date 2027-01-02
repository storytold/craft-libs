//! The AppKit calls that start a system drag from one of the app's views (`NSDraggingSource`), for craft-platform's
//! `drag_out`. The drag offers copying only, and only to other apps.
//!
//! The data of each pasteboard type is made when a receiver asks for it (`NSPasteboardItemDataProvider`), which can be
//! before the drop or after the drag has ended.
//!
//! `-beginDraggingSessionWithItems:event:source:` returns at once and AppKit runs the drag from the run loop. The drag
//! takes the release of the button that began it: the view gets no `mouseUp:` for it, so the window library reports none.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession, NSDraggingSource, NSEvent, NSEventType, NSImage, NSPasteboard,
    NSPasteboardItem, NSPasteboardItemDataProvider, NSPasteboardType, NSPasteboardWriting, NSView,
};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
use objc2_foundation::{NSArray, NSData, NSObject, NSObjectProtocol, NSPoint, NSProcessInfo, NSRect, NSSize, NSString, NSURL};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Makes the data of a pasteboard type, given the type's name. `None` answers the request with no data. AppKit may ask
/// from any thread that reads the drag's pasteboard.
pub type Provide = Box<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// One pasteboard item of a drag.
pub enum DragItem {
    /// An item with several types, best first, whose data `provide` makes when it is asked for. AppKit keeps `provide`
    /// until the drag's pasteboard is used again. A type that was given data is not asked for again.
    /// The item is omitted if the pasteboard takes none of its types.
    Typed {
        /// The pasteboard types (uniform type identifiers).
        types: Vec<String>,
        /// Makes a type's data. Nothing catches a panic in it, so it must not panic.
        provide: Provide,
    },
    /// A file, as its URL.
    File(PathBuf),
}

/// The picture that follows the pointer.
pub struct DragPicture {
    /// The picture in a format `NSImage` reads.
    pub encoded: Vec<u8>,
    /// Its width and height in points.
    pub size: (f64, f64),
    /// The place in the picture that stays under the pointer, in points from its top left corner.
    pub grab: (f64, f64),
}

/// Why [`begin_for_press`] started no drag. The end callback is not called then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DragError {
    /// It was called off the main thread.
    NotMainThread,
    /// An earlier drag has not ended.
    Busy,
    /// The primary button is not held down, or the press that asked for the drag has ended once the drag is ready to
    /// start.
    NoPress,
    /// The handle names no AppKit view in a window.
    NoWindow,
    /// There are no usable items in the drag.
    NoType,
    /// The picture has invalid geometry or AppKit can't read its bytes.
    BadPicture,
    /// AppKit made no mouse event for the drag.
    NoEvent,
}

impl std::fmt::Display for DragError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotMainThread => "a drag must start on the main thread",
            Self::Busy => "an earlier drag has not ended",
            Self::NoPress => "the primary mouse button is not held down by the press that asked for the drag",
            Self::NoWindow => "the handle names no AppKit view in a window",
            Self::NoType => "the pasteboard takes none of the drag's types",
            Self::BadPicture => "AppKit can't read the drag's picture",
            Self::NoEvent => "AppKit made no mouse event for the drag",
        })
    }
}

impl std::error::Error for DragError {}

/// The provider's closure.
struct ProviderIvars {
    provide: Provide,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class implements no `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = ProviderIvars]
    #[name = "CraftDragDataProvider"]
    struct Provider;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for Provider {}

    // SAFETY: the method has the protocol's signature. The closure is `Send + Sync`, so any thread may ask.
    unsafe impl NSPasteboardItemDataProvider for Provider {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn provide(&self, _pasteboard: Option<&NSPasteboard>, item: &NSPasteboardItem, name: &NSPasteboardType) {
            if let Some(data) = (self.ivars().provide)(&name.to_string()) {
                item.setData_forType(&NSData::with_bytes(&data), name);
            }
        }
    }
);

impl Provider {
    fn new(provide: Provide) -> Retained<Self> {
        let this = Self::alloc().set_ivars(ProviderIvars { provide });
        // SAFETY: NSObject's designated initializer, called once on the allocated subclass.
        unsafe { msg_send![super(this), init] }
    }
}

/// A pasteboard item that offers those of `types` the pasteboard takes, in order, their data made by `provide`. `None`
/// when it takes none.
fn typed_item(types: &[String], provide: Provide) -> Option<Retained<NSPasteboardItem>> {
    let item = NSPasteboardItem::new();
    let provider = Provider::new(provide);
    let provider: &ProtocolObject<dyn NSPasteboardItemDataProvider> = ProtocolObject::from_ref(&*provider);
    let mut taken = false;
    // One type at a time, so a name the pasteboard refuses leaves the others on offer.
    for name in types {
        taken |= item.setDataProvider_forTypes(provider, &NSArray::from_retained_slice(&[NSString::from_str(name)]));
    }
    taken.then_some(item)
}

fn pasteboard_writers(items: Vec<DragItem>) -> Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
    items
        .into_iter()
        .filter_map(|item| match item {
            DragItem::Typed { types, provide } => typed_item(&types, provide).map(ProtocolObject::from_retained),
            DragItem::File(path) => Some(ProtocolObject::from_retained(NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy())))),
        })
        .collect()
}

/// The callback a [`Source`] calls when the drag ends.
type Ended = Box<dyn FnOnce(bool)>;

/// The callback, taken by the one call.
struct SourceIvars {
    ended: Cell<Option<Ended>>,
}

fn operations(context: NSDraggingContext) -> NSDragOperation {
    if context == NSDraggingContext::OutsideApplication { NSDragOperation::Copy } else { NSDragOperation::None }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class implements no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SourceIvars]
    #[name = "CraftDragSource"]
    struct Source;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for Source {}

    // SAFETY: each method has the protocol's signature.
    unsafe impl NSDraggingSource for Source {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn operations(&self, _session: &NSDraggingSession, context: NSDraggingContext) -> NSDragOperation {
            operations(context)
        }

        // A modifier key would otherwise ask for a move or a link, which the drag does not offer, and refuse the drop.
        #[unsafe(method(ignoreModifierKeysForDraggingSession:))]
        fn ignore_modifiers(&self, _session: &NSDraggingSession) -> bool {
            true
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _session: &NSDraggingSession, _at: NSPoint, operation: NSDragOperation) {
            // The next drag may start from the callback.
            if let Some(source) = ACTIVE.with(RefCell::take) {
                // AppKit is still calling this object, so it is released with the pool and not here.
                let _ = Retained::autorelease_ptr(source);
            }
            if let Some(ended) = self.ivars().ended.take() {
                ended(operation != NSDragOperation::None);
            }
        }
    }
);

impl Source {
    fn new(mtm: MainThreadMarker, ended: Ended) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(SourceIvars { ended: Cell::new(Some(ended)) });
        // SAFETY: NSObject's designated initializer, called once on the allocated subclass.
        unsafe { msg_send![super(this), init] }
    }
}

thread_local! {
    /// The source of the drag in progress, kept alive here until it ends. Used on the main thread only.
    static ACTIVE: RefCell<Option<Retained<Source>>> = const { RefCell::new(None) };
}

/// Whether the primary mouse button is held down now, for the whole system.
pub fn primary_button_is_down() -> bool {
    NSEvent::pressedMouseButtons() & 1 != 0
}

/// How often the primary mouse button was released in this login session. The count wraps.
fn primary_releases() -> u32 {
    CGEventSource::counter_for_event_type(CGEventSourceStateID::CombinedSessionState, CGEventType::LeftMouseUp)
}

/// One press of the primary mouse button, which tells it from a later one.
#[derive(Debug)]
pub struct PrimaryPress {
    /// The releases counted while the button was down.
    releases: u32,
}

impl PrimaryPress {
    /// The press that holds the primary button down now, for the whole system. `None` while the button is up.
    pub fn now() -> Option<Self> {
        Self::found(primary_releases, primary_button_is_down)
    }

    /// Whether the button has been down since [`PrimaryPress::now`] found this press.
    pub fn is_held(&self) -> bool {
        self.holds(primary_button_is_down, primary_releases)
    }

    // The releases are counted before the button is looked at, so a release between the two ends the press.
    fn found(releases: impl FnOnce() -> u32, is_down: impl FnOnce() -> bool) -> Option<Self> {
        let releases = releases();
        is_down().then_some(Self { releases })
    }

    // Counted after the button is looked at, for the same reason.
    fn holds(&self, is_down: impl FnOnce() -> bool, releases: impl FnOnce() -> u32) -> bool {
        is_down() && releases() == self.releases
    }
}

/// Where `picture` goes in a view for its grab point to be at `at`. In a flipped view, as window libraries make them,
/// y grows downward.
fn picture_frame(picture: &DragPicture, at: NSPoint, flipped: bool) -> NSRect {
    let ((width, height), (x, y)) = (picture.size, picture.grab);
    let y = if flipped { y } else { height - y };
    NSRect::new(NSPoint::new(at.x - x, at.y - y), NSSize::new(width, height))
}

fn image(picture: &DragPicture) -> Result<Retained<NSImage>, DragError> {
    let positive = |points: f64| points.is_finite() && points > 0.0;
    if !positive(picture.size.0) || !positive(picture.size.1) || !picture.grab.0.is_finite() || !picture.grab.1.is_finite() {
        return Err(DragError::BadPicture);
    }
    NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&picture.encoded)).ok_or(DragError::BadPicture)
}

/// Whether a drag can start now: none is in progress and its press is held, which is asked last.
fn can_start(is_held: impl FnOnce() -> bool) -> Result<(), DragError> {
    if ACTIVE.with(|active| active.borrow().is_some()) {
        return Err(DragError::Busy);
    }
    if is_held() { Ok(()) } else { Err(DragError::NoPress) }
}

/// Starts a system drag of `items` from the view of `window`, at the pointer. Call it on the main thread with the
/// `press` that asks for the drag, taken before its items were made. If the button was released since then, no drag
/// starts ([`DragError::NoPress`]), also when it is down again. Several items go as several objects, in order.
///
/// The drag goes on after this returns. `ended` is called once when it ends, on the main thread, with whether another
/// app accepted the items, which it may read later. The window gets no release of the button that began the drag. Nothing catches a panic in `ended`,
/// so it must not panic.
pub fn begin_for_press(
    window: &dyn HasWindowHandle,
    press: &PrimaryPress,
    items: Vec<DragItem>,
    picture: Option<&DragPicture>,
    ended: impl FnOnce(bool) + 'static,
) -> Result<(), DragError> {
    begin_while(window, || press.is_held(), items, picture, ended)
}

/// [`begin_for_press`] for whichever press holds the button down once the drag is ready to start.
#[deprecated(note = "use begin_for_press, which starts no drag for a press that has ended")]
pub fn begin(
    window: &dyn HasWindowHandle,
    items: Vec<DragItem>,
    picture: Option<&DragPicture>,
    ended: impl FnOnce(bool) + 'static,
) -> Result<(), DragError> {
    begin_while(window, primary_button_is_down, items, picture, ended)
}

/// Starts the drag if `is_held` says so once the drag is ready to start.
fn begin_while(
    window: &dyn HasWindowHandle,
    is_held: impl FnOnce() -> bool,
    items: Vec<DragItem>,
    picture: Option<&DragPicture>,
    ended: impl FnOnce(bool) + 'static,
) -> Result<(), DragError> {
    let mtm = MainThreadMarker::new().ok_or(DragError::NotMainThread)?;
    let handle = window.window_handle().map_err(|_| DragError::NoWindow)?;
    let RawWindowHandle::AppKit(raw) = handle.as_raw() else { return Err(DragError::NoWindow) };
    // SAFETY: a `WindowHandle` holds a valid `NSView` for as long as it is borrowed, which is this whole call, and this
    // is the main thread, where views are used.
    let view: &NSView = unsafe { raw.ns_view.cast::<NSView>().as_ref() };
    let native = view.window().ok_or(DragError::NoWindow)?;
    let at = native.mouseLocationOutsideOfEventStream();
    let local = view.convertPoint_fromView(at, None);

    let image = picture.map(image).transpose()?;
    let writers = pasteboard_writers(items);
    let mut dragged = Vec::with_capacity(writers.len());
    for writer in writers {
        let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), &writer);
        // The picture stands for the whole drag, so it goes on the first item.
        match (picture, &image) {
            (Some(picture), Some(image)) if dragged.is_empty() => {
                let contents: &AnyObject = image;
                // SAFETY: the contents of a dragging item are an `NSImage`, one of the kinds the call takes.
                unsafe { item.setDraggingFrame_contents(picture_frame(picture, local, view.isFlipped()), Some(contents)) };
            }
            _ => item.setDraggingFrame(NSRect::new(local, NSSize::new(1.0, 1.0))),
        }
        dragged.push(item);
    }
    if dragged.is_empty() {
        return Err(DragError::NoType);
    }
    // The app's current event can be of any kind by the time it draws a frame, so the drag gets a mouse event of its own.
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::LeftMouseDragged,
        at,
        NSEvent::modifierFlags_class(),
        NSProcessInfo::processInfo().systemUptime(),
        native.windowNumber(),
        None,
        0,
        1,
        1.0,
    )
    .ok_or(DragError::NoEvent)?;

    // None of the caller's code runs between this check and the drag's own entry, and reading the picture and making the
    // items, which can be slow, come before it.
    can_start(is_held)?;
    let source = Source::new(mtm, Box::new(ended));
    ACTIVE.with(|active| active.replace(Some(source.clone())));
    let session =
        view.beginDraggingSessionWithItems_event_source(&NSArray::from_retained_slice(&dragged), &event, ProtocolObject::from_ref(&*source));
    // A drag nobody takes ends at once, without the picture sliding back first.
    session.setAnimatesToStartingPositionsOnCancelOrFail(false);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    use super::*;

    /// Held by each test that makes pasteboard items. AppKit keeps the type names it refused in one set with no lock of
    /// its own, and tests run on several threads.
    fn pasteboard_turn() -> MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        TURN.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A window with no handle.
    struct NoHandle;

    impl HasWindowHandle for NoHandle {
        fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::NotSupported)
        }
    }

    #[test]
    fn a_drag_off_the_main_thread_is_refused() {
        // `cargo test` runs tests on worker threads, never on the main thread.
        let refused = std::thread::spawn(|| begin_for_press(&NoHandle, &PrimaryPress { releases: 0 }, Vec::new(), None, |_| {})).join().unwrap();
        assert_eq!(refused, Err(DragError::NotMainThread));
    }

    #[test]
    fn a_new_press_after_a_release_is_not_the_press_that_asked_for_the_drag() {
        assert!(PrimaryPress::found(|| 4, || false).is_none(), "the button is up");
        let press = PrimaryPress::found(|| 4, || true).expect("a press");
        assert!(press.holds(|| true, || 4), "still held");
        assert!(!press.holds(|| false, || 4), "released, and not counted yet");
        assert!(!press.holds(|| true, || 5), "released and pressed again");
        assert_eq!(can_start(|| press.holds(|| true, || 5)), Err(DragError::NoPress));
    }

    #[test]
    fn a_release_during_the_first_look_ends_the_press() {
        let count = Cell::new(4);
        let press = PrimaryPress::found(
            || count.get(),
            || {
                count.set(5);
                true
            },
        )
        .expect("a press");
        assert!(!press.holds(|| true, || count.get()));
    }

    #[test]
    fn a_released_button_starts_no_drag() {
        assert_eq!(can_start(|| false), Err(DragError::NoPress));
        assert_eq!(can_start(|| true), Ok(()));
    }

    #[test]
    fn only_another_app_can_copy() {
        assert_eq!(operations(NSDraggingContext::OutsideApplication), NSDragOperation::Copy);
        assert_eq!(operations(NSDraggingContext::WithinApplication), NSDragOperation::None);
    }

    #[test]
    fn a_picture_needs_readable_bytes_and_finite_geometry() {
        std::thread::spawn(|| {
            // A one-pixel, 24-bit BMP.
            let encoded = vec![
                66, 77, 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 24, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 0,
            ];
            let mut picture = DragPicture { encoded, size: (1.0, 1.0), grab: (-1.0, 2.0) };
            assert!(image(&picture).is_ok());
            for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
                for size in [(invalid, 1.0), (1.0, invalid)] {
                    picture.size = size;
                    assert_eq!(image(&picture).err(), Some(DragError::BadPicture));
                }
            }
            picture.size = (1.0, 1.0);
            for grab in [(f64::NAN, 0.0), (0.0, f64::INFINITY)] {
                picture.grab = grab;
                assert_eq!(image(&picture).err(), Some(DragError::BadPicture));
            }
            picture.grab = (0.0, 0.0);
            picture.encoded = b"broken".to_vec();
            assert_eq!(image(&picture).err(), Some(DragError::BadPicture));
        })
        .join()
        .unwrap();
    }

    // The item goes on a pasteboard of its own, which stands for the drag's. Nothing is made until the pasteboard is
    // read. A type with data is read once; a type with nothing to give leaves the others readable.
    #[test]
    fn a_type_is_made_when_it_is_read_and_once() {
        let _turn = pasteboard_turn();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let types = ["public.svg-image", "not a type", "com.example.empty", "public.utf8-plain-text"].map(str::to_owned);
        let provide: Provide = {
            let asked = asked.clone();
            Box::new(move |name| {
                asked.lock().unwrap().push(name.to_owned());
                (name != "com.example.empty").then(|| format!("made {name}").into_bytes())
            })
        };
        let item = typed_item(&types, provide).expect("an item");
        assert_eq!(Arc::strong_count(&asked), 2, "the item keeps the provider");
        let board = NSPasteboard::pasteboardWithUniqueName();
        let writer: Retained<ProtocolObject<dyn NSPasteboardWriting>> = ProtocolObject::from_retained(item);
        board.clearContents();
        assert!(board.writeObjects(&NSArray::from_retained_slice(&[writer])));
        let offered: Vec<String> = board.types().expect("types").iter().map(|name| name.to_string()).collect();
        let at = |name: &str| offered.iter().position(|held| held == name);
        assert!(at("public.svg-image").is_some() && at("public.svg-image") < at("public.utf8-plain-text"), "{offered:?}");
        assert!(asked.lock().unwrap().is_empty(), "nothing is made before a request");

        let read = |name: &str| board.dataForType(&NSString::from_str(name)).map(|data| data.to_vec());
        for _ in 0..2 {
            assert_eq!(read("public.utf8-plain-text").as_deref(), Some(&b"made public.utf8-plain-text"[..]));
        }
        assert_eq!(*asked.lock().unwrap(), ["public.utf8-plain-text"]);
        assert!(read("com.example.empty").is_none_or(|data| data.is_empty()));
        assert_eq!(read("public.svg-image").as_deref(), Some(&b"made public.svg-image"[..]));
        // SAFETY: the method takes nothing and returns nothing, and the board is this test's own.
        let () = unsafe { msg_send![&*board, releaseGlobally] };
    }

    #[test]
    fn an_item_with_no_type_the_pasteboard_takes_is_none() {
        let _turn = pasteboard_turn();
        assert!(typed_item(&["not a type".to_owned()], Box::new(|_| None)).is_none());
        assert!(typed_item(&[], Box::new(|_| None)).is_none());
    }

    #[test]
    fn refused_items_leave_usable_items() {
        let _turn = pasteboard_turn();
        std::thread::spawn(|| {
            let refused = || DragItem::Typed { types: vec!["not a type".to_owned()], provide: Box::new(|_| None) };
            let file = DragItem::File(PathBuf::from("/tmp/drag-file.svg"));
            assert_eq!(pasteboard_writers(vec![refused(), file, refused()]).len(), 1);
            assert!(pasteboard_writers(vec![refused(), refused()]).is_empty());
        })
        .join()
        .unwrap();
    }

    // The grab point is measured from the picture's top edge, whichever way the view's y axis runs.
    #[test]
    fn the_grab_point_stays_under_the_pointer() {
        let picture = DragPicture { encoded: Vec::new(), size: (40.0, 30.0), grab: (10.0, 5.0) };
        let at = NSPoint::new(100.0, 200.0);
        let down = picture_frame(&picture, at, true);
        assert_eq!((at.x - down.origin.x, at.y - down.origin.y), picture.grab);
        let up = picture_frame(&picture, at, false);
        assert_eq!((at.x - up.origin.x, up.origin.y + up.size.height - at.y), picture.grab);
    }
}
