//! Dragging something out of the app's window into another app.
//!
//! - [`DragOut`]: what to drag. It is the [`ClipCopy`] a Copy of the same thing would write, so another app gets the
//!   same formats from a drop as from a paste, with the picture that follows the pointer and a callback for the end.
//! - [`DragSource`]: starts the drag. `SystemDragSource` (feature `drag-out-system`) is the operating system's;
//!   [`MemoryDragSource`] stands in for it in tests, which play the other app.
//!
//! A drag offers copying only: the receiver can't ask for a move, and no result asks the app to change or delete the
//! original. The app's own windows take nothing from it.
//!
//! [`CopyPart::Later`] parts are made when a receiver asks for their format, once, and kept. That can be before the
//! drop, and after the drag has ended, for as long as the system keeps the drag's contents, so a part must hold a
//! snapshot of what was dragged. Requests usually come on the UI thread on macOS, but a part may be requested from
//! another thread. A request waits for its part: an app with slow formats starts them on a worker when the drag
//! starts, and has the part wait for it. Copied files ([`URI_LIST`]) are the exception: macOS takes them one by one,
//! so their list is made when the drag starts. Copied files must stay in place after the drag has ended, since the
//! receiver may still be reading them.
//!
//! The formats are listed when the drag starts, before the parts are made. A part that then makes nothing, or a PNG
//! the app's decoder can't read, has already been offered and gives the receiver no data, where a clipboard write
//! leaves it out.
//!
//! | Platform | `SystemDragSource` |
//! |---|---|
//! | macOS | `NSDraggingSession`, with the clipboard's pasteboard types |
//! | Windows, Linux, BSD | not supported yet: [`start`](DragSource::start) is [`DragError::NotSupported`] |
//! | Web | not built |
//!
//! [`URI_LIST`]: crate::clipboard::URI_LIST

use std::borrow::Cow;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use raw_window_handle::HasWindowHandle;

use crate::PlatformText;
use crate::clipboard::{ClipCopy, ClipboardImage, ClipboardLimits, CopyPart, Decode, Flavor, RGBA8, Render, TEXT, is_app_type};
use crate::logs::crash;

#[cfg(all(feature = "drag-out-system", not(target_arch = "wasm32")))]
mod system;

#[cfg(all(feature = "drag-out-system", not(target_arch = "wasm32")))]
pub use system::SystemDragSource;

/// How a drag ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DragEnd {
    /// Another app accepted the drop. It may still ask for formats or read the files after this.
    Dropped,
    /// Nothing took it: the user pressed Escape, or let go where nothing accepts it.
    Canceled,
}

/// Why no drag started. The [`on_end`](DragOut::on_end) callback is not called then.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DragError {
    /// This platform has no drag source here.
    NotSupported,
    /// An earlier drag has not ended.
    Busy,
    /// The primary button is not held down, or was released since the drag was asked for, so there is no press for the
    /// system to go on from.
    NoPress,
    /// The window has no native window of the platform's kind, or the call was not on the UI thread.
    NoWindow,
    /// None of the copy's parts has a format the platform can offer.
    NoFormat,
    /// The [`DragPicture`]'s pixels don't match its size, or its size on screen is not a positive number of points.
    BadPicture,
    /// The system refused the drag, in its own words.
    Other(String),
}

impl DragError {
    /// The library's own reason as a [`PlatformText`] the app looks up in its catalog, for the `{error}` of
    /// [`DRAG_FAILED`]. `None` for [`Other`](Self::Other).
    pub fn text(&self) -> Option<PlatformText> {
        match self {
            Self::NotSupported => Some(DRAG_NOT_SUPPORTED),
            Self::Busy => Some(DRAG_BUSY),
            Self::NoPress => Some(DRAG_NO_PRESS),
            Self::NoWindow => Some(DRAG_NO_WINDOW),
            Self::NoFormat => Some(DRAG_NO_FORMAT),
            Self::BadPicture => Some(DRAG_BAD_PICTURE),
            Self::Other(_) => None,
        }
    }
}

impl std::fmt::Display for DragError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Other(message) => f.write_str(message),
            other => f.write_str(other.text().map_or("", |text| text.english)),
        }
    }
}

impl std::error::Error for DragError {}

/// A drag that didn't start; `{error}` is the reason: [`DragError::text`] looked up in the catalog, or the system's own
/// text of [`DragError::Other`].
pub const DRAG_FAILED: PlatformText = PlatformText { id: "dragOut.failed", english: "Couldn't drag to another app: {error}" };
/// [`DragError::NotSupported`] as the `{error}` of [`DRAG_FAILED`].
pub const DRAG_NOT_SUPPORTED: PlatformText = PlatformText { id: "dragOut.notSupported", english: "it isn't supported on this system" };
/// [`DragError::Busy`] as the `{error}` of [`DRAG_FAILED`].
pub const DRAG_BUSY: PlatformText = PlatformText { id: "dragOut.busy", english: "another drag has not ended" };
/// [`DragError::NoPress`] as the `{error}` of [`DRAG_FAILED`].
pub const DRAG_NO_PRESS: PlatformText = PlatformText { id: "dragOut.noPress", english: "the mouse button is no longer held down" };
/// [`DragError::NoWindow`] as the `{error}` of [`DRAG_FAILED`].
pub const DRAG_NO_WINDOW: PlatformText = PlatformText { id: "dragOut.noWindow", english: "the window can't start a drag" };
/// [`DragError::NoFormat`] as the `{error}` of [`DRAG_FAILED`].
pub const DRAG_NO_FORMAT: PlatformText = PlatformText { id: "dragOut.noFormat", english: "none of the formats can be dragged" };
/// [`DragError::BadPicture`] as the `{error}` of [`DRAG_FAILED`].
pub const DRAG_BAD_PICTURE: PlatformText = PlatformText { id: "dragOut.badPicture", english: "the drag's picture can't be shown" };
/// Every [`PlatformText`] of this module, for the missing-translation report ([`crate::texts`]).
pub const TEXTS: &[PlatformText] = &[DRAG_FAILED, DRAG_NOT_SUPPORTED, DRAG_BUSY, DRAG_NO_PRESS, DRAG_NO_WINDOW, DRAG_NO_FORMAT, DRAG_BAD_PICTURE];

/// The picture that follows the pointer during a drag.
#[derive(Clone, Debug, PartialEq)]
pub struct DragPicture {
    image: ClipboardImage,
    size: (f32, f32),
    grab: (f32, f32),
}

impl DragPicture {
    /// `image` drawn `size` points wide and high, held at its middle.
    pub fn new(image: ClipboardImage, size: (f32, f32)) -> Self {
        Self { image, size, grab: (size.0 / 2.0, size.1 / 2.0) }
    }

    /// The picture held at `grab`, in points from its top left corner. A point outside the picture keeps it that far
    /// from the pointer.
    pub fn held_at(mut self, grab: (f32, f32)) -> Self {
        self.grab = grab;
        self
    }

    /// Whether the picture can be drawn: whole pixels, a finite size over zero and a finite place to hold it.
    fn is_drawable(&self) -> bool {
        let positive = |points: f32| points.is_finite() && points > 0.0;
        self.image.is_whole() && positive(self.size.0) && positive(self.size.1) && self.grab.0.is_finite() && self.grab.1.is_finite()
    }
}

/// The callback of [`DragOut::on_end`].
type OnEnd = Box<dyn FnOnce(DragEnd) + Send>;

/// One drag to another app.
#[must_use = "a drag starts when a `DragSource` is given it"]
pub struct DragOut {
    copy: ClipCopy,
    picture: Option<DragPicture>,
    decode: Option<Decode>,
    on_end: Option<OnEnd>,
}

impl DragOut {
    /// A drag of `copy`'s parts, best first. The copy's snapshot for the app itself
    /// ([`ClipCopy::local`]) is not used. An app type is offered up to [`ClipboardLimits::app_bytes`] of
    /// [`ClipboardLimits::DEFAULT`]; a larger one gives a receiver no data.
    pub fn new(copy: ClipCopy) -> Self {
        Self { copy, picture: None, decode: None, on_end: None }
    }

    /// The picture that follows the pointer. Without one the pointer alone shows the drag.
    pub fn picture(mut self, picture: DragPicture) -> Self {
        self.picture = Some(picture);
        self
    }

    /// The app's PNG decoder, as `SystemClipboard::decoder` takes it: with it a PNG is also offered in the platform's
    /// formats made from pixels, and one it can't read is passed over where a clipboard write passes over it.
    pub fn decoder(mut self, decode: impl Fn(&[u8]) -> Option<ClipboardImage> + Send + 'static) -> Self {
        self.decode = Some(Box::new(decode));
        self
    }

    /// Calls `on_end` once when a drag that started ends. On macOS that is on the UI thread, from the run loop and not
    /// in one of the app's frames, so it should note the end and ask for a frame.
    pub fn on_end(mut self, on_end: impl FnOnce(DragEnd) + Send + 'static) -> Self {
        self.on_end = Some(Box::new(on_end));
        self
    }
}

impl std::fmt::Debug for DragOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DragOut").field("copy", &self.copy).field("picture", &self.picture.is_some()).finish_non_exhaustive()
    }
}

/// Starts drags to other apps.
///
/// The sources in this module implement this trait, and a [`DragOut`] gives other code no access to its parts.
pub trait DragSource {
    /// Whether [`start`](Self::start) can work on this platform. An app that gets `false` keeps its own drag going.
    fn is_supported(&self) -> bool;

    /// Starts `drag` at the pointer, from `window`, the window the press was in. Call it on the UI thread while the
    /// primary button is held down.
    ///
    /// The system has the pointer from then until the drag ends, and takes the release of the button: the window
    /// library reports none. The app ends its own press only when this returns `Ok`.
    ///
    /// The drag may still be going when this returns; the [`on_end`](DragOut::on_end) callback tells when it ends.
    fn start(&mut self, window: &dyn HasWindowHandle, drag: DragOut) -> Result<(), DragError>;
}

/// Runs the end callback. A panic in it is logged and stops there, as the caller can be the operating system.
fn end(on_end: Option<OnEnd>, how: DragEnd) {
    if let Some(on_end) = on_end
        && let Err(panicked) = crash::catch(|| on_end(how))
    {
        log::error!("drag out: the end callback panicked: {panicked}");
    }
}

/// One part of a drag's copy, made at most once.
pub(crate) enum DragPart {
    /// Bytes the app already has.
    Now(Flavor),
    /// Bytes made at the first request, and kept.
    Later {
        /// The MIME type.
        mime: Cow<'static, str>,
        /// Makes the bytes.
        render: Render,
        /// What it made.
        made: OnceLock<Option<Flavor>>,
    },
}

impl DragPart {
    /// The parts of `copy`.
    pub(crate) fn all(copy: ClipCopy) -> Vec<Self> {
        copy.parts
            .into_iter()
            .map(|part| match part {
                CopyPart::Now(flavor) => Self::Now(flavor),
                CopyPart::Later { mime, render } => Self::Later { mime, render, made: OnceLock::new() },
            })
            .collect()
    }

    /// The part's MIME type.
    pub(crate) fn mime(&self) -> &str {
        match self {
            Self::Now(flavor) => &flavor.mime,
            Self::Later { mime, .. } => mime,
        }
    }

    /// Whether the part can have something to offer, as far as is known before it is made.
    pub(crate) fn may_hold(&self) -> bool {
        match self {
            Self::Now(flavor) => offerable(flavor),
            Self::Later { made, .. } => made.get().is_none_or(Option::is_some),
        }
    }

    /// The part's flavor, made now if it was not made yet. `None` when it has nothing a clipboard write would offer. A
    /// panic while making it is logged and makes nothing: the caller can be the operating system.
    pub(crate) fn flavor(&self) -> Option<&Flavor> {
        match self {
            Self::Now(flavor) => Some(flavor).filter(|flavor| offerable(flavor)),
            Self::Later { mime, render, made } => made
                .get_or_init(|| match crash::catch(|| render()) {
                    Ok(data) => data.map(|data| Flavor { mime: mime.clone(), data }).filter(offerable),
                    Err(panicked) => {
                        log::error!("drag out: making {mime} panicked: {panicked}");
                        None
                    }
                })
                .as_ref(),
        }
    }
}

/// Whether a flavor holds usable data for a drag.
fn offerable(flavor: &Flavor) -> bool {
    let limit = ClipboardLimits::DEFAULT.app_bytes;
    if is_app_type(&flavor.mime) && flavor.data.len() as u64 > limit {
        log::warn!("drag out: {} is over the {limit}-byte app type limit and is left out", flavor.mime);
        return false;
    }
    if flavor.mime == RGBA8 {
        return crate::clipboard::rgba8_is_whole(&flavor.data);
    }
    !flavor.data.is_empty() || flavor.mime == TEXT
}

/// A drag source that keeps the drag in memory, for tests: the test plays the app the drag goes to. Clones share one
/// drag, so a test keeps one and gives the app the other. It uses no window, and reports each format by its MIME type.
#[derive(Clone, Default)]
pub struct MemoryDragSource {
    state: Arc<Mutex<MemoryState>>,
}

/// What a [`MemoryDragSource`] holds.
#[derive(Default)]
struct MemoryState {
    started: usize,
    dragging: bool,
    parts: Arc<Vec<DragPart>>,
    picture: Option<DragPicture>,
    on_end: Option<OnEnd>,
    refuse: Option<DragError>,
}

impl MemoryDragSource {
    fn state(&self) -> MutexGuard<'_, MemoryState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many drags have started.
    pub fn started(&self) -> usize {
        self.state().started
    }

    /// Whether a drag has started and not ended.
    pub fn is_dragging(&self) -> bool {
        self.state().dragging
    }

    #[cfg(test)]
    pub(crate) fn try_is_dragging(&self) -> Option<bool> {
        self.state.try_lock().ok().map(|state| state.dragging)
    }

    /// The MIME types the last drag offers, best first. No format is made.
    pub fn formats(&self) -> Vec<String> {
        let parts = self.state().parts.clone();
        parts.iter().filter(|part| part.may_hold()).map(|part| part.mime().to_owned()).collect()
    }

    /// The picture of the last drag.
    pub fn picture(&self) -> Option<DragPicture> {
        self.state().picture.clone()
    }

    /// Asks the last drag for `mime`, as the app the drag is over does: the first part of that type that gives
    /// something, made now if it was not made yet. It answers after the drag has ended too.
    pub fn request(&self, mime: &str) -> Option<Vec<u8>> {
        // The part is made with the state unlocked, so it may use this source.
        let parts = self.state().parts.clone();
        parts.iter().filter(|part| part.mime() == mime).find_map(|part| part.flavor()).map(|flavor| flavor.data.clone())
    }

    /// Ends the drag as `how` and calls its callback. `false` when no drag is going on.
    pub fn finish(&self, how: DragEnd) -> bool {
        let on_end = {
            let mut state = self.state();
            if !std::mem::take(&mut state.dragging) {
                return false;
            }
            state.on_end.take()
        };
        end(on_end, how);
        true
    }

    /// Makes the next [`start`](DragSource::start) fail with `error`.
    pub fn refuse_next(&self, error: DragError) {
        self.state().refuse = Some(error);
    }
}

impl DragSource for MemoryDragSource {
    fn is_supported(&self) -> bool {
        true
    }

    fn start(&mut self, _window: &dyn HasWindowHandle, drag: DragOut) -> Result<(), DragError> {
        let DragOut { mut copy, picture, decode: _, on_end } = drag;
        // Keep discarded values alive until the state is unlocked.
        let _local = copy.local.take();
        let parts;
        let mut state = self.state();
        if let Some(error) = state.refuse.take() {
            return Err(error);
        }
        if state.dragging {
            return Err(DragError::Busy);
        }
        if picture.as_ref().is_some_and(|picture| !picture.is_drawable()) {
            return Err(DragError::BadPicture);
        }
        parts = DragPart::all(copy);
        if !parts.iter().any(DragPart::may_hold) {
            return Err(DragError::NoFormat);
        }
        state.started += 1;
        state.dragging = true;
        let previous = (
            std::mem::replace(&mut state.parts, Arc::new(parts)),
            std::mem::replace(&mut state.picture, picture),
            std::mem::replace(&mut state.on_end, on_end),
        );
        drop(state);
        drop(previous);
        Ok(())
    }
}
