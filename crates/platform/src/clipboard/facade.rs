//! The Clipboard: size limits, the synthetic-input fence and which copy is ours.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use super::backend::{ClipboardBackend, LaterRead, TryLaterRead, TryLaterReadWithText, Written};
use super::types::{CUSTOM_BYTES, ClipboardError, ClipboardImage, ClipboardLimits, Flavor, SVG, TEXT, is_custom};

/// The app's clipboard: one per window, on the UI thread.
///
/// ```ignore
/// let mut clipboard = Clipboard::new(SystemClipboard::new().decoder(decode_png));
/// // Each frame, before running commands: input injected by automation must not copy.
/// clipboard.set_synthetic(app.automation_input);
/// // Copy
/// let _ = clipboard.write_image(&ClipboardImage { width, height, rgba })?;
/// // Paste: a new image from another app replaces the in-app copy.
/// if let Some(image) = clipboard.read_image()? && !clipboard.is_ours(&image) { session.clipboard = image.into(); }
/// ```
pub struct Clipboard {
    backend: Box<dyn ClipboardBackend>,
    limits: ClipboardLimits,
    custom_bytes: u64,
    synthetic: bool,
    ours: Option<Ours>,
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
        Self { backend: Box::new(backend), limits: ClipboardLimits::DEFAULT, custom_bytes: CUSTOM_BYTES, synthetic: false, ours: None }
    }

    /// Sets the size limits that writes are checked against.
    pub fn limits(mut self, limits: ClipboardLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets the most bytes one custom flavour (a type this crate has no name for, such as an app's own fragment format)
    /// may hold, on a read and on a write. The default is [`CUSTOM_BYTES`], 128 MiB.
    pub fn custom_limit(mut self, bytes: u64) -> Self {
        self.custom_bytes = bytes;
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
        self.write_remembering(&[Flavor::rgba8(image)], Some(image))
    }

    /// Replaces the clipboard with `flavors`, best first, unless fenced. What
    /// [`holds_ours`](Self::holds_ours) compares is the flavour the backend reports it wrote, or
    /// the bitmap's [`image_signature`] when the backend wrote pixels.
    pub fn write(&mut self, flavors: &[Flavor]) -> Result<Written, ClipboardError> {
        self.write_remembering(flavors, None)
    }

    /// [`write`](Self::write); with `image`, a backend that reports no signature of its own
    /// remembers `image`'s [`image_signature`] instead of a hash of the flavour, so the pixels are
    /// hashed once.
    fn write_remembering(&mut self, flavors: &[Flavor], image: Option<&ClipboardImage>) -> Result<Written, ClipboardError> {
        if self.synthetic {
            return Ok(Written::Fenced);
        }
        // A custom flavour over its limit would be refused by the next reader of this crate, so it is not offered.
        if flavors.iter().any(|flavor| is_custom(&flavor.mime) && flavor.data.len() as u64 > self.custom_bytes) {
            return Err(ClipboardError::TooLarge { limit: self.custom_bytes });
        }
        let wrote = self.backend.write(flavors)?;
        self.ours = self.backend.written_image_signature().map(Ours::Image).or_else(|| match image {
            Some(image) => Some(Ours::Image(image_signature(image.width, image.height, &image.rgba))),
            None => flavors.get(wrote).map(|f| Ours::Flavor { mime: f.mime.to_string(), hash: hash_bytes(&f.data) }),
        });
        Ok(Written::Written)
    }

    /// Clipboard text; text that isn't UTF-8 is `None` (PhotoCraft `clipboard_text`).
    // pc: apps/photocraft/src/services.rs:611 clipboard_text
    pub fn read_text(&mut self) -> Result<Option<String>, ClipboardError> {
        Ok(self.read(&[TEXT])?.and_then(|flavor| String::from_utf8(flavor.data).ok()))
    }

    /// The first of `mimes` the clipboard holds, within [`ClipboardLimits::text_bytes`] for text
    /// types, [`Clipboard::custom_limit`] for custom ones and [`ClipboardLimits::image_bytes`] for the rest.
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
        let mut found = None;
        for run in runs(mimes) {
            if let Some(flavor) = self.backend.read(run, read_limit(&self.limits, self.custom_bytes, run))? {
                found = Some(flavor);
                break;
            }
        }
        let Some(flavor) = found else { return Ok(None) };
        let cap = read_limit(&self.limits, self.custom_bytes, &[&*flavor.mime]);
        if flavor.data.len() as u64 > cap {
            return Err(ClipboardError::TooLarge { limit: cap });
        }
        Ok(Some(flavor))
    }

    /// As [`read`](Self::read), with its limits and gates, but the slow part of the read is the returned closure,
    /// which runs off the UI thread. A flavour over its limit, found only once the closure has made it, is `None`.
    /// When a run's closure reads nothing, the closure goes on to the closures of the runs after it.
    pub fn read_later(&mut self, mimes: &[&str]) -> Result<Option<LaterRead>, ClipboardError> {
        let makes = self.acquire(mimes, |backend, run, limit| backend.read_later(run, limit))?;
        if makes.is_empty() {
            return Ok(None);
        }
        let (limits, custom) = (self.limits, self.custom_bytes);
        Ok(Some(Box::new(move || {
            for make in makes {
                let make = match make {
                    Ok(make) => make,
                    Err(error) => {
                        log::warn!("clipboard read failed: {error}");
                        continue;
                    }
                };
                if let Some(flavor) = make() {
                    return (flavor.data.len() as u64 <= read_limit(&limits, custom, &[&*flavor.mime])).then_some(flavor);
                }
            }
            None
        })))
    }

    /// As [`read_later`](Self::read_later), but the closure returns the read's error (a busy clipboard, an OS
    /// error), and a flavour over its limit, found only once the closure has made it, is
    /// [`ClipboardError::TooLarge`], as in [`read`](Self::read). On the system clipboard a bitmap the offer lists is
    /// decoded in the closure.
    pub fn try_read_later(&mut self, mimes: &[&str]) -> Result<Option<TryLaterRead>, ClipboardError> {
        let makes = self.acquire(mimes, |backend, run, limit| backend.try_read_later(run, limit))?;
        if makes.is_empty() {
            return Ok(None);
        }
        let (limits, custom) = (self.limits, self.custom_bytes);
        Ok(Some(Box::new(move || {
            for make in makes {
                let Some(flavor) = make?()? else { continue };
                let cap = read_limit(&limits, custom, &[&*flavor.mime]);
                if flavor.data.len() as u64 > cap {
                    return Err(ClipboardError::TooLarge { limit: cap });
                }
                return Ok(Some(flavor));
            }
            Ok(None)
        })))
    }

    /// As [`try_read_later`](Self::try_read_later), with optional text observed alongside the requested flavor.
    /// An observation larger than [`ClipboardLimits::text_bytes`] is unavailable.
    pub fn try_read_later_with_text(&mut self, mimes: &[&str]) -> Result<Option<TryLaterReadWithText>, ClipboardError> {
        let (limits, custom) = (self.limits, self.custom_bytes);
        let makes = self.acquire(mimes, |backend, run, limit| backend.try_read_later_with_text(run, limit, limits.text_bytes))?;
        if makes.is_empty() {
            return Ok(None);
        }
        Ok(Some(Box::new(move || {
            for make in makes {
                let Some(mut read) = make?()? else { continue };
                let cap = read_limit(&limits, custom, &[&*read.flavor.mime]);
                if read.flavor.data.len() as u64 > cap {
                    return Err(ClipboardError::TooLarge { limit: cap });
                }
                read.text = read.text.filter(|text| text.len() as u64 <= limits.text_bytes);
                return Ok(Some(read));
            }
            Ok(None)
        })))
    }

    /// The deferred reads of `mimes`, one per run ([`runs`]) the backend gave one for, each acquired under its run's
    /// own limit, in order. A deferred read may still read nothing, so the runs after the first that gives one are
    /// acquired too, for the closure to fall back on. An acquisition error before any run gives a read is the
    /// call's error; one after it is kept in its place, for the closure to return if it gets that far.
    fn acquire<T>(
        &mut self,
        mimes: &[&str],
        mut get: impl FnMut(&mut dyn ClipboardBackend, &[&str], u64) -> Result<Option<T>, ClipboardError>,
    ) -> Result<Vec<Result<T, ClipboardError>>, ClipboardError> {
        let mut makes = Vec::new();
        for run in runs(mimes) {
            match get(&mut *self.backend, run, read_limit(&self.limits, self.custom_bytes, run)) {
                Ok(Some(make)) => makes.push(Ok(make)),
                Ok(None) => {}
                Err(error) if makes.is_empty() => return Err(error),
                Err(error) => makes.push(Err(error)),
            }
        }
        Ok(makes)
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
    /// tests; on the desktop a [`ClipboardProbe`](crate::clipboard::ClipboardProbe) asks off the UI thread.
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

    /// Does the clipboard still hold what this app wrote last (nothing copied since, here or in
    /// another app)? Reads the clipboard's flavour of the type the backend wrote last and compares
    /// it with what was written (an image by [`image_signature`]); for a pasted image the app
    /// already read, [`is_ours`](Self::is_ours) answers without another read.
    ///
    /// The check runs synchronously. After an X11 write, `SystemClipboard` reads back the text,
    /// HTML, file list or PNG it wrote with one read capped at the short wait for incremental
    /// transfers, and compares a PNG by its decoded size and pixels. If that read times out or
    /// fails, this method returns `false` without another read. The fallback read runs only when
    /// the backend cannot tell ownership itself ([`ClipboardBackend::owns`] returns `None`), and it
    /// reads the flavor written last through the backend's normal read path.
    // vectorcraft: crates/ui-egui/src/sysclip.rs:25 SystemClipboard::holds_ours
    pub fn holds_ours(&mut self) -> bool {
        if self.ours.is_none() {
            return false;
        }
        // The platform's owner marker answers without a read; content is compared only when it cannot tell.
        if let Some(owned) = self.backend.owns() {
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
                let limit = read_limit(&self.limits, self.custom_bytes, &[mime.as_str()]);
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

    /// Forgets the last write's signature (the in-app copy was cleared).
    pub fn forget_ours(&mut self) {
        self.ours = None;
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

/// `mimes` split into consecutive runs of custom and non-custom types, so each run is read under its own limit and a
/// custom type is never transferred under the image limit.
fn runs<'a, 'b>(mimes: &'a [&'b str]) -> impl Iterator<Item = &'a [&'b str]> {
    mimes.chunk_by(|a, b| is_custom(a) == is_custom(b))
}

/// The byte limit a read of `mimes` runs under: the largest of each type's, which is text's for a text type, the
/// custom limit for a custom type ([`is_custom`]) and the image limit for the rest.
fn read_limit(limits: &ClipboardLimits, custom: u64, mimes: &[&str]) -> u64 {
    mimes
        .iter()
        .map(|mime| {
            if is_custom(mime) {
                custom
            } else if is_text(mime) {
                limits.text_bytes
            } else {
                limits.image_bytes
            }
        })
        .max()
        .unwrap_or(limits.text_bytes)
}

pub(super) fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}
