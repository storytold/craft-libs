//! The Clipboard: size limits, the synthetic-input fence, which copy is ours and its snapshot.

use std::any::Any;
use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::backend::{ClipboardBackend, LaterRead, TryLaterRead, TryLaterReadWithText, Written};
use super::types::{ClipCopy, ClipboardError, ClipboardImage, ClipboardLimits, CopyPart, Flavor, SVG, TEXT, is_app_type};

/// A copy's snapshot.
type Snapshot = Arc<dyn Any + Send + Sync>;

/// The snapshot of the latest write to a process-wide clipboard ([`ClipboardBackend::process_wide`]) that a
/// `Clipboard` made, with that write's number ([`ProcessWide::written_serial`](super::ProcessWide::written_serial)). A
/// write replaces it only when its number is higher, so the slot follows the order in which the writes reached the
/// clipboard.
static PROCESS_SNAPSHOT: Mutex<(u64, Option<Snapshot>)> = Mutex::new((0, None));

fn process_snapshot() -> MutexGuard<'static, (u64, Option<Snapshot>)> {
    PROCESS_SNAPSHOT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The app's clipboard: one per window, on the UI thread.
///
/// A copy ([`copy`](Self::copy)) is the app's own snapshot of what was copied plus the flavours other apps read.
/// Paste asks [`own_copy`](Self::own_copy) first: while the clipboard still holds this process's last copy, it gives
/// the snapshot back instead of the clipboard's flavours, in any window of the process when the clipboard is the OS's.
///
/// ```ignore
/// let mut clipboard = Clipboard::new(SystemClipboard::new().decoder(decode_png));
/// // Each frame, before running commands: input injected by automation must not copy.
/// clipboard.set_synthetic(app.automation_input);
/// // Copy: the app's snapshot, text now, a PNG rendered from the snapshot.
/// let snapshot = Arc::new(selection.clone());
/// let png = Arc::clone(&snapshot);
/// clipboard.copy(ClipCopy::new([Flavor::text(&label).into(), CopyPart::later(PNG, move || png.encode_png())]).local(snapshot))?;
/// // Paste: the snapshot while the clipboard holds this copy, else what another app copied.
/// if let Some(selection) = clipboard.own_copy::<Selection>() { paste(&selection) } else if let Some(text) = clipboard.read_text()? { paste_text(&text) }
/// ```
pub struct Clipboard {
    backend: Box<dyn ClipboardBackend>,
    limits: ClipboardLimits,
    synthetic: bool,
    ours: Option<Ours>,
    /// The snapshot of this instance's last copy, when the backend isn't process-wide.
    snapshot: Option<Snapshot>,
    /// The number of this instance's last write to a process-wide backend ([`ProcessWide::written_serial`](super::ProcessWide::written_serial)).
    written: Option<u64>,
}

/// What the last write put on the clipboard, as a fingerprint.
pub(super) enum Ours {
    /// [`image_signature`] of a bitmap.
    Image(u64),
    /// The flavor the backend wrote: its type and a hash of its bytes.
    Flavor { mime: String, hash: u64 },
}

impl Clipboard {
    /// A clipboard over `backend` with [`ClipboardLimits::DEFAULT`] and the synthetic fence off.
    pub fn new(backend: impl ClipboardBackend + 'static) -> Self {
        Self { backend: Box::new(backend), limits: ClipboardLimits::DEFAULT, synthetic: false, ours: None, snapshot: None, written: None }
    }

    /// Sets the size limits that writes are checked against.
    pub fn limits(mut self, limits: ClipboardLimits) -> Self {
        self.limits = limits;
        self
    }

    /// While `true` (a frame that processes input injected by automation or a test's control
    /// channel), writes are dropped with [`Written::Fenced`] and reads still work. FigCraft's
    /// rule: "Input injected through the control channel never replaces what the user copied."
    /// The app sets it at the start of each frame.
    // figcraft: crates/ui-egui/src/app/clipboard.rs:6 clipboard_set_text
    pub fn set_synthetic(&mut self, synthetic: bool) {
        self.synthetic = synthetic;
    }

    /// Whether writes are fenced this frame ([`set_synthetic`](Self::set_synthetic)), so a caller that renders a
    /// copy's flavours elsewhere can skip the rendering.
    pub fn is_synthetic(&self) -> bool {
        self.synthetic
    }

    /// Puts `text` on the clipboard as a plain-text flavor; see [`fn@write`](Self::write).
    pub fn write_text(&mut self, text: &str) -> Result<Written, ClipboardError> {
        self.write(&[Flavor::text(text)])
    }

    /// Puts a bitmap on the clipboard and remembers its [`image_signature`].
    // pc: crates/ui-egui/src/app/clipboard.rs:13 export_os_clipboard
    pub fn write_image(&mut self, image: &ClipboardImage) -> Result<Written, ClipboardError> {
        if !image.is_whole() {
            return Err(ClipboardError::BadImage);
        }
        self.write_remembering(1, Cow::Owned(vec![Flavor::rgba8(image)]), Some(image), None)
    }

    /// Replaces the clipboard with `flavors`, best first, unless fenced: a [`copy`](Self::copy) with no snapshot.
    /// An app flavour over [`ClipboardLimits::app_bytes`] is left out, since every reader of this crate would refuse
    /// it, and the others are written; when every flavour is left out, the write is [`ClipboardError::TooLarge`] and
    /// the clipboard keeps what it held. What [`holds_ours`](Self::holds_ours) compares is the flavour the backend
    /// reports it wrote, or the bitmap's [`image_signature`] when the backend wrote pixels.
    pub fn write(&mut self, flavors: &[Flavor]) -> Result<Written, ClipboardError> {
        self.write_remembering(flavors.len(), Cow::Borrowed(flavors), None, None)
    }

    /// Replaces the clipboard with `copy`, unless fenced ([`set_synthetic`](Self::set_synthetic)), which renders and
    /// changes nothing. Each [`CopyPart::Later`] is rendered here, in order, and one that renders `None` is left out;
    /// the flavours are then written as [`write`](Self::write) writes them, an app flavour over
    /// [`ClipboardLimits::app_bytes`] left out too, and the copy's snapshot is kept for [`own_copy`](Self::own_copy).
    /// A copy whose parts are all left out writes nothing and the clipboard keeps what it held: it is
    /// [`ClipboardError::TooLarge`] when one of them was over its limit, else [`ClipboardError::NoFormat`], as a
    /// write of only unsupported flavours is. A copy with no parts empties the
    /// clipboard, as an empty [`write`](Self::write) does. A write that fails keeps the earlier snapshot, which
    /// [`own_copy`](Self::own_copy) gives back only while the clipboard still holds that copy.
    pub fn copy(&mut self, copy: ClipCopy) -> Result<Written, ClipboardError> {
        if self.synthetic {
            return Ok(Written::Fenced);
        }
        let ClipCopy { local, parts } = copy;
        let given = parts.len();
        let flavors: Vec<Flavor> = parts.into_iter().filter_map(CopyPart::into_flavor).collect();
        self.write_remembering(given, Cow::Owned(flavors), None, local)
    }

    /// The snapshot of this process's last [`copy`](Self::copy) while the clipboard still holds that copy, if it is
    /// a `T`. A write without a snapshot, or another app's copy, leaves none.
    ///
    /// On a process-wide backend ([`ClipboardBackend::process_wide`], the OS clipboard) every `Clipboard` of the
    /// process shares the snapshot of the latest copy, which the backend's check of that write
    /// ([`ProcessWide::holds_write`](super::ProcessWide::holds_write)) answers for: any later write of the process,
    /// through a `Clipboard` or the backend directly, and another app's copy leave none. Where the backend can't tell, only the `Clipboard` that
    /// made the copy answers, through [`holds_ours`](Self::holds_ours). On any other backend the snapshot is this
    /// `Clipboard`'s, while [`holds_ours`](Self::holds_ours).
    ///
    /// The check runs on the calling thread and may read the clipboard: on X11 it compares the copy's content (a read
    /// of the first flavour written, and its text and HTML) until the selection-owner signal replaces it, and a read
    /// that times out answers "not ours" for that paste and keeps the snapshot.
    pub fn own_copy<T: Any + Send + Sync>(&mut self) -> Option<Arc<T>> {
        let snapshot = match self.backend.process_wide() {
            Some(shared) => {
                let (serial, snapshot) = {
                    let slot = process_snapshot();
                    (slot.0, slot.1.clone()?)
                };
                match shared.holds_write(serial) {
                    Some(holds) => holds.then_some(snapshot),
                    None => (self.written == Some(serial) && self.holds_ours()).then_some(snapshot),
                }
            }
            None => self.snapshot.clone().filter(|_| self.holds_ours()),
        };
        snapshot?.downcast::<T>().ok()
    }

    /// [`write`](Self::write) of what is left of `given` parts once those that rendered nothing were left out, with
    /// `local` as the copy's snapshot; with `image`, a backend that reports no signature of its own remembers
    /// `image`'s [`image_signature`] instead of a hash of the flavour, so the pixels are hashed once. The one place
    /// that leaves out an app flavour over its limit and refuses a write of `given` parts with nothing left.
    fn write_remembering(
        &mut self,
        given: usize,
        mut flavors: Cow<'_, [Flavor]>,
        image: Option<&ClipboardImage>,
        local: Option<Snapshot>,
    ) -> Result<Written, ClipboardError> {
        if self.synthetic {
            return Ok(Written::Fenced);
        }
        // An app flavour over its limit would be refused by every reader of this crate, so it is left out.
        let app_bytes = self.limits.app_bytes;
        let over = |flavor: &Flavor| is_app_type(&flavor.mime) && flavor.data.len() as u64 > app_bytes;
        let oversized = flavors.iter().filter(|flavor| over(flavor)).count();
        if oversized > 0 {
            log::warn!("{oversized} clipboard flavour(s) over the {app_bytes}-byte app type limit left out of the copy");
            flavors.to_mut().retain(|flavor| !over(flavor));
        }
        if given > 0 && flavors.is_empty() {
            return Err(if oversized > 0 { ClipboardError::TooLarge { limit: app_bytes } } else { ClipboardError::NoFormat });
        }
        let flavors = &*flavors;
        let wrote = self.backend.write(flavors)?;
        self.ours = self.backend.written_image_signature().map(Ours::Image).or_else(|| match image {
            Some(image) => Some(Ours::Image(image_signature(image.width, image.height, &image.rgba))),
            None => flavors.get(wrote).map(|f| Ours::Flavor { mime: f.mime.to_string(), hash: hash_bytes(&f.data) }),
        });
        // The same decision as `own_copy`'s: a process-wide backend's snapshot goes in the process slot.
        self.written = self.backend.process_wide().map(|shared| shared.written_serial());
        match self.written {
            Some(serial) => {
                // A write that reached the clipboard before a later one, and resumed after it, keeps out of the slot.
                // The retired snapshot is dropped after the slot is released: its `Drop` may use a clipboard.
                let retired = {
                    let mut slot = process_snapshot();
                    if serial > slot.0 { std::mem::replace(&mut *slot, (serial, local)).1 } else { local }
                };
                drop(retired);
            }
            None => self.snapshot = local,
        }
        Ok(Written::Written)
    }

    /// Clipboard text; text that isn't UTF-8 is `None` (PhotoCraft `clipboard_text`).
    // pc: apps/photocraft/src/services.rs:611 clipboard_text
    pub fn read_text(&mut self) -> Result<Option<String>, ClipboardError> {
        Ok(self.read(&[TEXT])?.and_then(|flavor| String::from_utf8(flavor.data).ok()))
    }

    /// The first of `mimes` the clipboard holds, within [`ClipboardLimits::app_bytes`] for app types
    /// ([`ClipFormat`](crate::clipboard::ClipFormat)), [`ClipboardLimits::text_bytes`] for text types and
    /// [`ClipboardLimits::image_bytes`] for the rest. The backend reads under the largest limit of `mimes`, and the
    /// flavour it answers is checked against its own.
    ///
    /// Runs synchronously on the calling thread. Prefer [`try_read_later`](Self::try_read_later)
    /// on the UI thread for large or encoded formats. With `SystemClipboard` on X11, RTF, encoded
    /// formats (SVG, PDF, PNG, EMF, EPS), and file lists share a short wait for X11 selection
    /// requests. The wait starts before the backend tries any type in `mimes`, and earlier arboard
    /// reads of text, HTML or bitmaps can use it up. When the wait expires, unfinished incremental
    /// transfers count as absent and the backend skips new requests for the covered formats.
    /// Arboard reads can still run after it expires. The wait does not bound the filesystem checks
    /// made after a file list arrives.
    pub fn read(&mut self, mimes: &[&str]) -> Result<Option<Flavor>, ClipboardError> {
        let Some(flavor) = self.backend.read(mimes, read_limit(&self.limits, mimes))? else { return Ok(None) };
        let cap = limit_for(&self.limits, &flavor.mime);
        if flavor.data.len() as u64 > cap {
            return Err(ClipboardError::TooLarge { limit: cap });
        }
        Ok(Some(flavor))
    }

    /// Read an encoded flavor when the same system offer also advertises `marker`.
    /// Returns `None` when the association cannot be established, so the caller can use its normal paste path.
    pub fn read_marked(&mut self, mime: &str, marker: &str) -> Result<Option<Flavor>, ClipboardError> {
        let limit = limit_for(&self.limits, mime);
        let flavor = self.backend.read_marked(mime, marker, limit)?;
        if flavor.as_ref().is_some_and(|flavor| flavor.data.len() as u64 > limit) {
            return Err(ClipboardError::TooLarge { limit });
        }
        Ok(flavor)
    }

    /// As [`read`](Self::read), with its limits and gates, but the slow part of the read is the returned closure,
    /// which runs off the UI thread. A flavour over its limit, found only once the closure has made it, is `None`.
    /// On macOS run the system clipboard's closure on the thread that draws: the pasteboard is not safe across threads.
    pub fn read_later(&mut self, mimes: &[&str]) -> Result<Option<LaterRead>, ClipboardError> {
        let Some(make) = self.backend.read_later(mimes, read_limit(&self.limits, mimes))? else { return Ok(None) };
        let limits = self.limits;
        Ok(Some(Box::new(move || make().filter(|flavor| flavor.data.len() as u64 <= limit_for(&limits, &flavor.mime)))))
    }

    /// As [`read_later`](Self::read_later), but the closure returns the read's error (a busy clipboard, an OS
    /// error), and a flavour over its limit, found only once the closure has made it, is
    /// [`ClipboardError::TooLarge`], as in [`read`](Self::read). On the system clipboard a bitmap the offer lists is
    /// decoded in the closure, and so are text and HTML read everywhere but Windows, where this call reads them. The
    /// closure reads what the clipboard holds when it runs, and gives `Ok(None)` when that is none of `mimes`. On
    /// X11 a text or HTML read whose owner never answers is [`ClipboardError::TimedOut`]. On macOS run the system
    /// clipboard's closure on the thread that draws: the pasteboard is not safe across threads.
    pub fn try_read_later(&mut self, mimes: &[&str]) -> Result<Option<TryLaterRead>, ClipboardError> {
        let Some(make) = self.backend.try_read_later(mimes, read_limit(&self.limits, mimes))? else { return Ok(None) };
        let limits = self.limits;
        Ok(Some(Box::new(move || {
            let Some(flavor) = make()? else { return Ok(None) };
            let cap = limit_for(&limits, &flavor.mime);
            if flavor.data.len() as u64 > cap {
                return Err(ClipboardError::TooLarge { limit: cap });
            }
            Ok(Some(flavor))
        })))
    }

    /// As [`try_read_later`](Self::try_read_later), with optional text observed alongside the requested flavor.
    /// An observation larger than [`ClipboardLimits::text_bytes`] is unavailable.
    pub fn try_read_later_with_text(&mut self, mimes: &[&str]) -> Result<Option<TryLaterReadWithText>, ClipboardError> {
        let limits = self.limits;
        let Some(make) = self.backend.try_read_later_with_text(mimes, read_limit(&limits, mimes), limits.text_bytes)? else { return Ok(None) };
        Ok(Some(Box::new(move || {
            let Some(mut read) = make()? else { return Ok(None) };
            let cap = limit_for(&limits, &read.flavor.mime);
            if read.flavor.data.len() as u64 > cap {
                return Err(ClipboardError::TooLarge { limit: cap });
            }
            read.text = read.text.filter(|text| text.len() as u64 <= limits.text_bytes);
            Ok(Some(read))
        })))
    }

    /// Whether the clipboard can be read at any time; `false` where it can be read only inside a paste event (the
    /// web).
    pub fn readable_any_time(&self) -> bool {
        self.backend.readable_any_time()
    }

    /// The clipboard's bitmap. An image that isn't [`ClipboardImage::is_whole`] reads as `None`.
    pub fn read_image(&mut self) -> Result<Option<ClipboardImage>, ClipboardError> {
        let limit = self.limits.image_bytes;
        let Some(image) = self.backend.read_image(limit)? else { return Ok(None) };
        if image.rgba.len() as u64 > limit {
            return Err(ClipboardError::TooLarge { limit });
        }
        Ok(Some(image).filter(ClipboardImage::is_whole))
    }

    /// Copied files, in the order the file manager listed them.
    pub fn read_files(&mut self) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        let limit = self.limits.files;
        let Some(files) = self.backend.read_files(limit)? else { return Ok(None) };
        if files.len() > limit {
            return Err(ClipboardError::TooManyFiles { limit });
        }
        Ok(Some(files).filter(|files| !files.is_empty()))
    }

    /// Does the clipboard hold one of `mimes`? For Paste's enabled state on the web and in
    /// tests; on the desktop a [`ClipboardProbe`](crate::clipboard::ClipboardProbe) asks: on its worker, or on macOS on
    /// the thread that draws.
    pub fn has(&mut self, mimes: &[&str]) -> bool {
        self.backend.has(mimes)
    }

    /// The MIME names of the formats on offer.
    pub fn formats(&mut self) -> Vec<String> {
        self.backend.formats()
    }

    /// Whether a late paste arrived since the last call.
    pub fn take_arrived_paste(&mut self) -> bool {
        self.backend.take_arrived()
    }

    /// Does the clipboard still hold what this `Clipboard` wrote last (nothing copied since, here, in another
    /// `Clipboard` of the process or in another app)? Reads the clipboard's flavour of the type the backend wrote last and compares
    /// it with what was written (an image by [`image_signature`]); for a pasted image the app
    /// already read, [`is_ours`](Self::is_ours) answers without another read.
    ///
    /// The check runs synchronously. After an X11 write, `SystemClipboard` reads back the first
    /// part it wrote and, when the write also held text or HTML, those too: up to three reads,
    /// each capped at the short wait for incremental transfers. A PNG it encoded from pixels is
    /// compared by its decoded size and pixels. The first read that differs, times out or fails
    /// makes this method return `false` without the reads after it. The fallback read runs only when
    /// the backend cannot tell ownership itself ([`ProcessWide::holds_write`](super::ProcessWide::holds_write), or
    /// [`ClipboardBackend::owns`] on a backend that doesn't number its writes, returns `None`), and it reads the
    /// flavor written last through the backend's normal read path.
    // vectorcraft: crates/ui-egui/src/sysclip.rs:25 SystemClipboard::holds_ours
    pub fn holds_ours(&mut self) -> bool {
        if self.ours.is_none() {
            return false;
        }
        // The platform's owner signal answers first, for this instance's write when the backend numbers writes;
        // content is compared here only when it cannot tell.
        let owned = match self.written {
            Some(serial) => self.backend.process_wide().and_then(|shared| shared.holds_write(serial)),
            None => self.backend.owns(),
        };
        if let Some(owned) = owned {
            return owned;
        }
        match &self.ours {
            None => false,
            Some(Ours::Image(signature)) => {
                let signature = *signature;
                let limit = self.limits.image_bytes;
                matches!(self.backend.read_image(limit), Ok(Some(image)) if image_signature(image.width, image.height, &image.rgba) == signature)
            }
            Some(Ours::Flavor { mime, hash }) => {
                let (mime, hash) = (mime.clone(), *hash);
                let limit = limit_for(&self.limits, &mime);
                matches!(self.backend.read(&[mime.as_str()], limit), Ok(Some(flavor)) if hash_bytes(&flavor.data) == hash)
            }
        }
    }

    /// Whether `image`, already read, is the one this app wrote last: PhotoCraft's check that a
    /// pasted bitmap is its own copy (paste the in-app clipboard with its layers) or another
    /// app's, without a second read.
    // pc: crates/ui-egui/src/app/clipboard.rs:69 import_os_clipboard (os_clip_sig == sig)
    pub fn is_ours(&self, image: &ClipboardImage) -> bool {
        matches!(self.ours, Some(Ours::Image(signature)) if signature == image_signature(image.width, image.height, &image.rgba))
    }

    /// A paste event's flavours for the backend ([`ClipboardBackend::offer`](crate::clipboard::ClipboardBackend::offer)); the web shell
    /// calls it with `flavors_from_event` before the paste command runs.
    pub fn offer_paste(&mut self, flavors: Vec<Flavor>) {
        self.backend.offer(flavors);
    }

    /// Forgets the last write's signature and snapshot (the in-app copy was cleared). The process-wide snapshot is
    /// dropped only if this `Clipboard` wrote it.
    pub fn forget_ours(&mut self) {
        self.ours = None;
        self.snapshot = None;
        if let Some(serial) = self.written.take() {
            let retired = {
                let mut slot = process_snapshot();
                if slot.0 == serial { slot.1.take() } else { None }
            };
            drop(retired);
        }
    }

    /// The backend, for calls the wrapper does not forward.
    pub fn backend_mut(&mut self) -> &mut dyn ClipboardBackend {
        &mut *self.backend
    }
}

/// A fingerprint of an image: a 64-bit hash of its size and every RGBA byte. It depends on the
/// decoded pixels only, so the same pixels read back from another encoding match. Two images with
/// the same signature are taken to be the same copy; as with any 64-bit hash, two different images
/// can collide, though a change to any byte changes the signature with high probability.
// pc: crates/ui-egui/src/app/clipboard.rs:3 clip_signature
pub fn image_signature(width: u32, height: u32, rgba: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    rgba.hash(&mut hasher);
    hasher.finish()
}

/// Text types read under [`ClipboardLimits::text_bytes`]: plain, HTML and RTF text and SVG markup.
pub(super) fn is_text(mime: &str) -> bool {
    mime.starts_with("text/") || mime == SVG
}

/// The byte limit of one flavour of `mime`: [`ClipboardLimits::app_bytes`] for an app type, text's for a text type
/// ([`is_text`]) and the image limit for the rest.
fn limit_for(limits: &ClipboardLimits, mime: &str) -> u64 {
    if is_app_type(mime) {
        limits.app_bytes
    } else if is_text(mime) {
        limits.text_bytes
    } else {
        limits.image_bytes
    }
}

/// The byte limit a read of `mimes` runs under: the largest of their limits ([`limit_for`]).
fn read_limit(limits: &ClipboardLimits, mimes: &[&str]) -> u64 {
    mimes.iter().map(|mime| limit_for(limits, mime)).max().unwrap_or(limits.text_bytes)
}

pub(super) fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}
