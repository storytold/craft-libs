//! Clipboard backends: the trait every clipboard implements and the OS clipboard.

use std::path::PathBuf;
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
use std::sync::atomic::AtomicBool;
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
use std::time::Instant;

#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32"), not(all(unix, not(target_os = "macos")))))]
use super::convert::trim_cr;
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
use super::convert::uri_list;
#[cfg(all(feature = "clipboard-system", unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
use super::convert::{file_list_bytes, parse_gnome_copied_files, parse_uri_list};
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
use super::offer;
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
use super::reopen::{Asker, Reopen};
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
use super::types::ClipboardLimits;
#[cfg(any(test, all(feature = "clipboard-system", not(target_arch = "wasm32"))))]
use super::types::{BITMAP, EMF, EPS, HTML, PDF, PNG, RGBA8, RTF, SVG, TEXT, URI_LIST, is_app_type};
use super::types::{ClipboardError, ClipboardImage, Flavor};

/// The slow part of a read, run off the UI thread ([`ClipboardBackend::read_later`]); `None` when it reads nothing.
pub type LaterRead = Box<dyn FnOnce() -> Option<Flavor> + Send>;

/// The slow part of a read, run off the UI thread ([`ClipboardBackend::try_read_later`]); `Ok(None)` when it reads
/// nothing, and the read's error (an image over the limit, a busy clipboard) when it fails.
pub type TryLaterRead = Box<dyn FnOnce() -> Result<Option<Flavor>, ClipboardError> + Send>;

/// A flavor and the clipboard text the backend observed when it acquired that flavor's bytes.
pub struct FlavorWithText {
    /// The requested flavor.
    pub flavor: Flavor,
    /// The text the clipboard held once the flavor's bytes had arrived, as UTF-8 bytes; no bytes when it held no
    /// text. `None` when the text couldn't be read (an error, a transfer that failed, text over the text limit) or
    /// the backend doesn't observe text ([`ClipboardBackend::try_read_later_with_text`]).
    pub text: Option<Vec<u8>>,
}

/// A deferred read that can include the text observed at acquisition.
pub type TryLaterReadWithText = Box<dyn FnOnce() -> Result<Option<FlavorWithText>, ClipboardError> + Send>;

/// [`ClipboardBackend::try_read_later`] for a backend whose bitmap read is slow (a full decode and an RGBA copy), and
/// whose RTF, SVG, PDF, PNG, EMF, EPS and app type ([`ClipFormat`](crate::clipboard::ClipFormat)) reads wait for the
/// source to send every byte. Text and HTML reads everywhere but Windows, and URI-list reads on Linux and the BSDs, are
/// deferred the same way.
///
/// The formats before the first deferred type in `mimes` are read now. When `holds` says the clipboard has (or, for
/// text and HTML, may have) that type, the returned closure opens a backend with `fresh` and reads `mimes` from that
/// type on, so the transfer runs on the thread that calls the closure, and returns that read's error. The closure reads
/// what the clipboard holds when it runs. A type the clipboard does not have is skipped, except that a bitmap is still
/// read now, as [`ClipboardBackend::read`] does, and the formats after it are read the same way. An error from `holds`
/// (no clipboard backend opens) is the read's error.
#[cfg(any(test, all(feature = "clipboard-system", not(target_arch = "wasm32"))))]
pub(crate) fn read_later_deferring_bitmaps<B: ClipboardBackend + 'static>(
    backend: &mut B,
    mimes: &[&str],
    limit: u64,
    mut holds: impl FnMut(&mut B, &str) -> Result<bool, ClipboardError>,
    fresh: impl FnOnce() -> B + Send + 'static,
) -> Result<Option<TryLaterRead>, ClipboardError> {
    let read_now = |flavor: Option<Flavor>| flavor.map(|flavor| Box::new(move || Ok(Some(flavor))) as TryLaterRead);
    let mut start = 0;
    loop {
        let rest = &mimes[start..];
        let Some(at) = rest.iter().position(|&mime| {
            matches!(mime, BITMAP | RGBA8 | RTF | SVG | PDF | PNG | EMF | EPS)
                || (cfg!(not(windows)) && matches!(mime, TEXT | HTML))
                || (cfg!(all(unix, not(target_os = "macos"))) && mime == URI_LIST)
                || is_app_type(mime)
        }) else {
            return Ok(read_now(backend.read(rest, limit)?));
        };
        if let Some(flavor) = backend.read(&rest[..at], limit)? {
            return Ok(read_now(Some(flavor)));
        }
        if holds(backend, rest[at])? {
            let rest: Vec<String> = rest[at..].iter().map(|&mime| mime.to_owned()).collect();
            return Ok(Some(Box::new(move || {
                let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
                fresh().read(&rest, limit)
            })));
        }
        if matches!(rest[at], BITMAP | RGBA8)
            && let Some(flavor) = backend.read(&rest[at..=at], limit)?
        {
            return Ok(read_now(Some(flavor)));
        }
        start += at + 1;
    }
}

/// The first of `mimes` that `read` reads, at most `limit` bytes of it (more is [`ClipboardError::TooLarge`]).
///
/// A type whose bytes are transferred whole (RTF, SVG, PDF, PNG, EMF, EPS or an app type) gives way to the next type
/// when its read fails or, for a file format, comes empty, as an X11 transfer that fails does (it reads as nothing).
/// The first such failure is the read's error when no later type reads. An error over a limit ends the read.
#[cfg(any(test, all(feature = "clipboard-system", not(target_arch = "wasm32"))))]
pub(crate) fn first_read(
    mimes: &[&str],
    limit: u64,
    mut read: impl FnMut(&str) -> Result<Option<Flavor>, ClipboardError>,
) -> Result<Option<Flavor>, ClipboardError> {
    let mut failed = None;
    for &mime in mimes {
        let file_format = matches!(mime, SVG | PDF | PNG | EMF | EPS);
        match read(mime) {
            Ok(Some(flavor)) if flavor.data.len() as u64 > limit => return Err(ClipboardError::TooLarge { limit }),
            Ok(Some(flavor)) if file_format && flavor.data.is_empty() => {
                failed.get_or_insert_with(|| ClipboardError::Other(format!("the clipboard's {mime} is empty")));
            }
            Ok(Some(flavor)) => return Ok(Some(flavor)),
            Ok(None) => {}
            Err(error) if (file_format || mime == RTF || is_app_type(mime)) && !matches!(error, ClipboardError::TooLarge { .. }) => {
                failed.get_or_insert(error);
            }
            Err(error) => return Err(error),
        }
    }
    failed.map_or(Ok(None), Err)
}

/// [`ClipboardBackend::try_read_later_with_text`] made from a deferred read: `None` when there is no `read`; else a
/// closure that runs `read` and, only when it gives a flavor, then runs `observe`, so the text is read after the
/// flavor's bytes arrived.
#[cfg(any(test, all(feature = "clipboard-system", unix, not(target_os = "macos"), not(target_arch = "wasm32"))))]
pub(crate) fn read_later_with_text(
    read: Option<TryLaterRead>,
    observe: impl FnOnce() -> Option<Vec<u8>> + Send + 'static,
) -> Option<TryLaterReadWithText> {
    let read = read?;
    Some(Box::new(move || {
        let Some(flavor) = read()? else { return Ok(None) };
        Ok(Some(FlavorWithText { flavor, text: observe() }))
    }))
}

/// [`FlavorWithText::text`] from a read of the clipboard's text: its bytes; no bytes when it read nothing and
/// `holds_text` says the clipboard offers no text; `None` when it read nothing while text is still offered (a
/// transfer that failed: arboard reads an X11 owner that never answers as no text) or the read failed.
#[cfg(any(test, all(feature = "clipboard-system", unix, not(target_os = "macos"), not(target_arch = "wasm32"))))]
pub(crate) fn observed_text(read: Result<Option<Flavor>, ClipboardError>, holds_text: impl FnOnce() -> bool) -> Option<Vec<u8>> {
    match read {
        Ok(Some(flavor)) => Some(flavor.data),
        Ok(None) => (!holds_text()).then(Vec::new),
        Err(error) => {
            log::debug!("the clipboard's text after a deferred read couldn't be read: {error}");
            None
        }
    }
}

/// What a write did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Written {
    /// The clipboard holds the new contents.
    Written,
    /// Dropped: the write came from synthetic input ([`Clipboard::set_synthetic`](crate::clipboard::Clipboard::set_synthetic)), and the
    /// clipboard keeps what the user copied.
    Fenced,
}

/// Where clipboard bytes go: the OS clipboard, the browser's, or a test's.
///
/// `Send` so a [`ClipboardProbe`](crate::clipboard::ClipboardProbe) can own one on its worker thread. Every method may block on a
/// slow clipboard owner (an X11 client that never answers); the UI thread calls only
/// [`Clipboard`](crate::clipboard::Clipboard)'s reads and writes, on a user's copy or paste.
pub trait ClipboardBackend: Send {
    /// Replaces the clipboard's contents with `flavors`, best first, as one offer; none empties
    /// it. A backend may hold fewer flavours than an app offers, so it answers the index in
    /// `flavors` of the one it wrote (`0` when it emptied the clipboard);
    /// [`Clipboard::holds_ours`](crate::clipboard::Clipboard::holds_ours) compares that one.
    fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError>;
    /// The first of `mimes` the clipboard holds, at most `limit` bytes of it (more is
    /// [`ClipboardError::TooLarge`]). `BITMAP` matches any bitmap, returned as an `RGBA8` flavor.
    fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError>;
    /// Reads an encoded flavor only when its offer also advertises `marker`.
    /// Backends without a reliable same-offer read return `None`.
    fn read_marked(&mut self, _mime: &str, _marker: &str, _limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        Ok(None)
    }
    /// The clipboard's bitmap as RGBA8, at most `limit` bytes of pixels.
    fn read_image(&mut self, limit: u64) -> Result<Option<ClipboardImage>, ClipboardError>;
    /// Copied files (Finder, Explorer, GNOME Files), at most `limit` of them.
    fn read_files(&mut self, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError>;
    /// Does the clipboard hold one of `mimes`? Cheap enough to ask a few times a second.
    fn has(&mut self, mimes: &[&str]) -> bool;
    /// As [`has`](Self::has), called only on the probe's worker thread.
    fn has_in_background(&mut self, mimes: &[&str]) -> bool {
        self.has(mimes)
    }
    /// As [`read`](Self::read), but the slow part (the Wayland pipe, a DIB conversion) is left in the returned
    /// closure, which runs off the UI thread. Reads now and wraps the result by default.
    fn read_later(&mut self, mimes: &[&str], limit: u64) -> Result<Option<LaterRead>, ClipboardError> {
        Ok(self.read(mimes, limit)?.map(|flavor| Box::new(move || Some(flavor)) as LaterRead))
    }
    /// As [`read_later`](Self::read_later), but the closure returns the read's error (an image over `limit`, a busy
    /// clipboard) instead of `None`, so a paste can report it. Reads now and wraps the result by default.
    fn try_read_later(&mut self, mimes: &[&str], limit: u64) -> Result<Option<TryLaterRead>, ClipboardError> {
        Ok(self.read(mimes, limit)?.map(|flavor| Box::new(move || Ok(Some(flavor))) as TryLaterRead))
    }
    /// As [`try_read_later`](Self::try_read_later), optionally with the text the backend acquired alongside the
    /// requested flavor, up to `text_limit` bytes ([`FlavorWithText::text`]). `SystemClipboard` on Linux and the BSDs,
    /// which have no clipboard change counter, reads the text in the closure once the flavor's bytes have arrived. The
    /// default, used by every other backend here, returns the flavor without a text observation.
    fn try_read_later_with_text(&mut self, mimes: &[&str], limit: u64, _text_limit: u64) -> Result<Option<TryLaterReadWithText>, ClipboardError> {
        Ok(self
            .try_read_later(mimes, limit)?
            .map(|read| Box::new(move || Ok(read()?.map(|flavor| FlavorWithText { flavor, text: None }))) as TryLaterReadWithText))
    }
    /// Whether the clipboard can be read at any time; `false` where it can be read only inside a paste event (the
    /// web).
    fn readable_any_time(&self) -> bool {
        true
    }
    /// The flavours of a paste the host delivered as an event (the browser's Paste). Only
    /// [`EventClipboard`](crate::clipboard::EventClipboard) keeps them; the system clipboard ignores them.
    fn offer(&mut self, _flavors: Vec<Flavor>) {}
    /// The MIME names of the formats on offer.
    fn formats(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// Whether this process owns the clipboard; `None` when the backend cannot tell. The answer may read the
    /// clipboard: `SystemClipboard` on X11 compares the copy's content (a read of the first flavour written) until
    /// the selection-owner signal replaces it, and a read that times out answers `Some(false)`.
    fn owns(&mut self) -> Option<bool> {
        None
    }
    /// The clipboard's numbered writes when it is the whole process's (the OS clipboard), so every
    /// [`Clipboard`](crate::clipboard::Clipboard) of the process shares one copy's snapshot; `None` when the clipboard
    /// is this backend's own, and each `Clipboard` keeps its own copy's snapshot. A wrapper forwards it to the backend
    /// it wraps, or answers with itself when it implements [`ProcessWide`] around that backend's.
    // One method for the whole capability: a wrapper that forwards it can't leave half of it at a default.
    fn process_wide(&mut self) -> Option<&mut dyn ProcessWide> {
        None
    }
    /// If the last [`write`](Self::write) wrote a bitmap's pixels rather than a caller-supplied
    /// encoded flavor (so reading that flavor back may return the platform's own encoding), the
    /// [`image_signature`](crate::clipboard::image_signature) of those pixels.
    fn written_image_signature(&self) -> Option<u64> {
        None
    }
    /// Whether a late paste arrived since the last call.
    fn take_arrived(&mut self) -> bool {
        false
    }
}

/// The numbered writes of a clipboard the whole process shares ([`ClipboardBackend::process_wide`]). A
/// [`Clipboard`](crate::clipboard::Clipboard) keeps the shared snapshot under the number of the write that put its copy
/// on the clipboard and gives it back while the clipboard holds that write.
pub trait ProcessWide {
    /// The number of the backend's last successful [`write`](ClipboardBackend::write) in a sequence that starts at 1
    /// and that every write to the clipboard advances, in the order the writes reached the clipboard; 0 before the
    /// first write. Every write to a process-wide backend keeps its snapshot in the process's slot under this number,
    /// so there is always one.
    fn written_serial(&mut self) -> u64;
    /// Whether the clipboard still holds the write numbered `serial`: `Some(false)` once a later write of the process
    /// replaced it, else as [`ClipboardBackend::owns`] answers.
    fn holds_write(&mut self, serial: u64) -> Option<bool>;
}

/// A boxed backend is the backend it holds, so a host can choose one at run time
/// (`Clipboard::new(services.clipboard)`).
impl<B: ClipboardBackend + ?Sized> ClipboardBackend for Box<B> {
    fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
        (**self).write(flavors)
    }
    fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        (**self).read(mimes, limit)
    }
    fn read_marked(&mut self, mime: &str, marker: &str, limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        (**self).read_marked(mime, marker, limit)
    }
    fn read_image(&mut self, limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
        (**self).read_image(limit)
    }
    fn read_files(&mut self, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        (**self).read_files(limit)
    }
    fn has(&mut self, mimes: &[&str]) -> bool {
        (**self).has(mimes)
    }
    fn has_in_background(&mut self, mimes: &[&str]) -> bool {
        (**self).has_in_background(mimes)
    }
    fn read_later(&mut self, mimes: &[&str], limit: u64) -> Result<Option<LaterRead>, ClipboardError> {
        (**self).read_later(mimes, limit)
    }
    fn try_read_later(&mut self, mimes: &[&str], limit: u64) -> Result<Option<TryLaterRead>, ClipboardError> {
        (**self).try_read_later(mimes, limit)
    }
    fn try_read_later_with_text(&mut self, mimes: &[&str], limit: u64, text_limit: u64) -> Result<Option<TryLaterReadWithText>, ClipboardError> {
        (**self).try_read_later_with_text(mimes, limit, text_limit)
    }
    fn readable_any_time(&self) -> bool {
        (**self).readable_any_time()
    }
    fn offer(&mut self, flavors: Vec<Flavor>) {
        (**self).offer(flavors);
    }
    fn formats(&mut self) -> Vec<String> {
        (**self).formats()
    }
    fn owns(&mut self) -> Option<bool> {
        (**self).owns()
    }
    fn process_wide(&mut self) -> Option<&mut dyn ProcessWide> {
        (**self).process_wide()
    }
    fn written_image_signature(&self) -> Option<u64> {
        (**self).written_image_signature()
    }
    fn take_arrived(&mut self) -> bool {
        (**self).take_arrived()
    }
}

/// The desktop's clipboard through arboard and the platform's own offer code: X11 and Wayland,
/// macOS, Windows. Not on wasm.
///
/// The handle opens on first use and stays open (on X11 the last handle alive hands what the app
/// copied to the clipboard manager at exit). When no backend opens, every call that needs the handle
/// answers [`ClipboardError::Unavailable`] and [`unreadable`](Self::unreadable) turns true; a read of
/// copied files that finds no list on offer is one of them. After a failure the handle is opened
/// again at most once a second ([`Reopen`], asked as [`Asker::User`]), and the outage is logged once
/// for every `SystemClipboard` in the process. When a Wayland compositor leaves a question
/// without an answer for 2 s, the calls that need the handle answer [`ClipboardError::Unavailable`] until it answers,
/// and ask it nothing more. A copy or a clear that the display server does not take within 2 s fails with
/// [`ClipboardError::Other`]. It may still reach the clipboard later, so further ones fail the same way at once until
/// it has ended. On Linux and the BSDs arboard reads a bitmap only as `image/png`; one offered only as `image/jpeg`,
/// `image/bmp` or another type (a screenshot tool or an image viewer, storytold/photocraft#2546) is read with the
/// [`decoder`](Self::decoder), and reads as `None` without one.
///
/// A write puts every flavour it can hold on the clipboard as one offer, tagged with a token that
/// is unique to this process, so [`owns`](ClipboardBackend::owns) on any `SystemClipboard` of the
/// process can tell a copy the process made from another app's.
///
/// On Windows each read opens and closes the clipboard; reads that must see one clipboard run while
/// a `ClipboardSession` holds it open on their thread.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
pub struct SystemClipboard {
    handle: Reopen<arboard::Clipboard>,
    decode: Option<SharedDecode>,
    offer: offer::Offer,
    written_image: Option<u64>,
    /// The [`LATEST_WRITE`] number of this clipboard's last write; 0 before its first.
    written: u64,
    /// Whether a deferred read opened this clipboard ([`SystemClipboard::deferred`]).
    deferred: bool,
    /// The worker that arboard reads with a time limit run on.
    #[cfg(all(unix, not(target_os = "macos")))]
    bounded: super::bounded::Bounded,
    /// As `bounded`, for the reads this clipboard deferred: one that timed out and still runs fails the deferred reads
    /// after it at once, and not a read now.
    #[cfg(all(unix, not(target_os = "macos")))]
    deferred_bounded: super::bounded::Bounded,
}

/// Identity of a system clipboard offer captured before handing a paste to a worker.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
pub struct SystemClipboardOffer {
    #[cfg(any(windows, target_os = "macos"))]
    sequence: u64,
    #[cfg(all(unix, not(target_os = "macos")))]
    native: offer::UnixOffer,
}

/// The text, artwork format and file paths read from one captured offer.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
#[derive(Default)]
pub struct SystemPaste {
    /// Advertised SVG, when present.
    pub svg: Option<Vec<u8>>,
    /// Plain clipboard text, when present.
    pub text: Option<String>,
    /// Native file list, when present.
    pub files: Option<Vec<PathBuf>>,
}

/// The app's decoder for encoded bitmaps ([`SystemClipboard::decoder`]).
#[cfg(any(feature = "drag-out", all(feature = "clipboard-system", not(target_arch = "wasm32"))))]
pub(crate) type Decode = Box<dyn Fn(&[u8]) -> Option<ClipboardImage> + Send>;

/// [`Decode`] as a `SystemClipboard` keeps it, shared with the clipboard a deferred read opens on another thread.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
type SharedDecode = std::sync::Arc<std::sync::Mutex<Decode>>;

/// A bitmap read by arboard or the Wayland readers, which read PNG (the `wl_data_device` one BMP too) on Linux and
/// the BSDs, or else the one `decoded` reads from another type on offer. A PNG or BMP those readers can't decode, or
/// one over the limit, gives way to it too, as the decoder's own candidates do; the error stands when it finds none.
/// Any other error ends the read.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
fn or_decoded(
    read: Result<Option<ClipboardImage>, ClipboardError>,
    decoded: impl FnOnce() -> Result<Option<ClipboardImage>, ClipboardError>,
) -> Result<Option<ClipboardImage>, ClipboardError> {
    match read {
        Ok(None) => decoded(),
        Err(error @ (ClipboardError::Undecodable | ClipboardError::TooLarge { .. })) => match decoded() {
            Ok(None) => Err(error),
            decoded => decoded,
        },
        read => read,
    }
}

/// The shared decoder as a [`Decode`] that locks it only while it decodes, so a write that decodes nothing doesn't
/// wait for a deferred read that is decoding. One that panicked in another read still decodes.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
fn decode_when_called(decode: &Option<SharedDecode>) -> Option<Decode> {
    let decode = decode.clone()?;
    Some(Box::new(move |bytes| (decode.lock().unwrap_or_else(std::sync::PoisonError::into_inner))(bytes)))
}

/// The number of the process's last write that reached the system clipboard, by any `SystemClipboard`; one that was
/// given up counts too, as it may still get there, and then no clipboard holds its number. A write holds
/// it while it writes, so the writes reach the clipboard, record their marks and are numbered in one order, and
/// [`ProcessWide::holds_write`] holds it while it checks, so no write lands between its two answers.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
static LATEST_WRITE: std::sync::Mutex<u64> = std::sync::Mutex::new(0);

#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
pub(in crate::clipboard) fn latest_write() -> std::sync::MutexGuard<'static, u64> {
    LATEST_WRITE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The process's owner token, which every `SystemClipboard` of the process writes and compares and
/// no other process shares: random hasher keys, the process id and the time, made on first use.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
pub(crate) fn owner_token() -> &'static [u8; 16] {
    static TOKEN: std::sync::OnceLock<[u8; 16]> = std::sync::OnceLock::new();
    TOKEN.get_or_init(new_owner_token)
}

// random/source: allow(the system seeds the keys of `RandomState` on every target this function is built for)
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
fn new_owner_token() -> [u8; 16] {
    use std::hash::{BuildHasher, Hash, Hasher};
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|time| time.as_nanos()).unwrap_or_default();
    let mut token = [0u8; 16];
    for (half, chunk) in token.chunks_mut(8).enumerate() {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        half.hash(&mut hasher);
        std::process::id().hash(&mut hasher);
        nanos.hash(&mut hasher);
        chunk.copy_from_slice(&hasher.finish().to_le_bytes());
    }
    token
}

/// How long arboard's text or HTML read waits for the clipboard owner on Linux and the BSDs, in a deferred read too: it is
/// shorter than arboard's own X11 wait, which reads an owner that never answers as no text, so that owner is
/// [`ClipboardError::TimedOut`] instead.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
pub(super) const TEXT_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
/// As [`TEXT_WAIT`], for a bitmap, which decodes and copies the whole image. A deferred read has its own, longer limit
/// instead ([`offer::Offer::deferred_end`]); on Wayland's data control it doesn't use arboard
/// ([`offer::read_deferred_image`]).
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
const IMAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
impl SystemClipboard {
    /// Starts tracking offers on platforms that deliver clipboard changes to a worker.
    /// Call when installing paste support, so capturing an offer later performs no I/O.
    /// On Linux without a [`wayland_display`](Self::wayland_display) this asks the compositor `WAYLAND_DISPLAY` names for
    /// data control and waits a bounded time for its answer. While `WAYLAND_SOCKET` is set too, it tracks nothing.
    /// On the BSDs a worker asks, and nothing waits for it. While `WAYLAND_SOCKET` is set, only a read asks there.
    /// Calling again starts tracking once that is unset, and replaces an observer whose worker stopped.
    pub fn track_offers(&mut self) {
        #[cfg(all(unix, not(target_os = "macos")))]
        self.offer.track_offers();
    }

    /// Captures the current offer without opening the clipboard or requesting a payload.
    /// Returns `None` when the platform cannot identify the offer. On the BSDs in a Wayland session, that is until the
    /// compositor has answered [`track_offers`](Self::track_offers) or a read that it has no data control.
    pub fn capture_offer(&self) -> Option<SystemClipboardOffer> {
        #[cfg(any(windows, target_os = "macos"))]
        return offer::sequence().map(|sequence| SystemClipboardOffer { sequence });
        #[cfg(all(unix, not(target_os = "macos")))]
        return self.offer.capture_unix_offer().map(|native| SystemClipboardOffer { native });
        #[cfg(not(any(windows, unix)))]
        None
    }

    /// Reads the files from a previously captured offer, with the normal file count limits.
    /// Returns [`ClipboardError::Changed`] if that offer has been replaced. Call from the paste worker.
    pub fn read_files_from(&mut self, captured: &SystemClipboardOffer, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        #[cfg(any(windows, target_os = "macos"))]
        return self.with_captured_offer(captured, |clipboard| clipboard.read_files(limit));
        #[cfg(all(unix, not(target_os = "macos")))]
        return self.offer.read_unix_files(&captured.native, limit);
        #[cfg(not(any(windows, unix)))]
        {
            let _ = (captured, limit);
            Err(ClipboardError::Unavailable)
        }
    }

    /// Reads the SVG, text and file list of one captured offer on the paste worker.
    /// Each field uses its ordinary format limits. A stale offer fails the whole read, and so does a format on offer
    /// whose transfer fails or gets no answer, so that the paste doesn't use another format in its place unnoticed.
    /// An empty SVG counts as absent.
    pub fn read_paste_from(&mut self, captured: &SystemClipboardOffer, text_limit: u64, file_limit: usize) -> Result<SystemPaste, ClipboardError> {
        #[cfg(any(windows, target_os = "macos"))]
        return self.with_captured_offer(captured, |clipboard| {
            let text = clipboard.read(&[TEXT], text_limit)?.and_then(|text| String::from_utf8(text.data).ok());
            // `read` fails for an empty SVG, which would lose the text and the files.
            let svg = offer::read_encoded(&mut clipboard.offer, SVG, text_limit, &mut None)?.filter(|svg| !svg.is_empty());
            let files = if svg.is_none() { clipboard.read_files(file_limit)? } else { None };
            Ok(SystemPaste { svg, text, files })
        });
        #[cfg(all(unix, not(target_os = "macos")))]
        return self.offer.read_unix_paste(&captured.native, text_limit, file_limit);
        #[cfg(not(any(windows, unix)))]
        {
            let _ = (captured, text_limit, file_limit);
            Err(ClipboardError::Unavailable)
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn with_captured_offer<T>(
        &mut self,
        captured: &SystemClipboardOffer,
        read: impl FnOnce(&mut Self) -> Result<T, ClipboardError>,
    ) -> Result<T, ClipboardError> {
        // The session prevents another writer while the file list is copied. Delayed
        // rendering can advance Windows' sequence during that same session.
        #[cfg(windows)]
        let _session = if offer::in_session() { None } else { Some(offer::ClipboardSession::open()?) };
        if offer::sequence() != Some(captured.sequence) {
            return Err(ClipboardError::Changed);
        }
        let result = read(self);
        #[cfg(target_os = "macos")]
        if offer::sequence() != Some(captured.sequence) {
            return Err(ClipboardError::Changed);
        }
        result
    }

    /// Read a Windows DIB bitmap without retrying an already rejected registered PNG.
    /// `limit` bounds the decoded RGBA pixels, as in `read_image`.
    #[cfg(windows)]
    pub fn read_dib_image(&mut self, limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
        self.open()?;
        offer::read_dib_image(limit)
    }

    /// A clipboard whose offer is `fake`, so a test drives [`read`](ClipboardBackend::read) without an OS clipboard.
    #[cfg(all(test, unix, not(target_os = "macos")))]
    pub(super) fn with_fake_offer(fake: offer::FakeOffer) -> Self {
        let mut clipboard = Self::new();
        clipboard.offer.set_fake(fake);
        clipboard
    }

    /// A clipboard that connects to the system clipboard on first use.
    pub fn new() -> Self {
        Self {
            handle: Reopen::new(&UNAVAILABLE_LOGGED),
            decode: None,
            offer: offer::Offer::new(),
            written_image: None,
            written: 0,
            deferred: false,
            #[cfg(all(unix, not(target_os = "macos")))]
            bounded: super::bounded::Bounded::default(),
            #[cfg(all(unix, not(target_os = "macos")))]
            deferred_bounded: super::bounded::Bounded::default(),
        }
    }

    /// Decodes a `image/png` flavor to pixels for [`ClipboardBackend::write`](crate::clipboard::ClipboardBackend::write), which makes
    /// the platform's bitmap formats from pixels (a TIFF on macOS, `CF_DIBV5` and `CF_DIB` on Windows). Without one, a
    /// PNG flavor is offered as its bytes only, and those formats come from an `RGBA8` flavor, if there is one. A write
    /// of pixels only offers them as PNG on Windows, Wayland and X11, where this crate encodes it. On Linux and the BSDs
    /// it also decodes a bitmap another program offers in a type other than PNG (`image/jpeg`, `image/bmp`…) for
    /// [`read_image`](ClipboardBackend::read_image); it returns `None` for bytes it can't read, and should bound what
    /// it allocates, since the bytes come from another program.
    pub fn decoder(mut self, decode: impl Fn(&[u8]) -> Option<ClipboardImage> + Send + 'static) -> Self {
        self.decode = Some(std::sync::Arc::new(std::sync::Mutex::new(Box::new(decode))));
        self
    }

    /// Attaches the app's window or display handle so the Wayland `wl_data_device` fallback can
    /// read and write the clipboard on compositors without `data-control` (GNOME, KDE KWin,
    /// Niri, Flatpak sandboxes). Does nothing when `display` is not a Wayland display handle.
    pub fn wayland_display<D>(mut self, display: std::sync::Arc<D>) -> Self
    where
        D: raw_window_handle::HasDisplayHandle + Send + Sync + 'static,
    {
        self.offer.attach_wayland_display(display);
        self
    }

    /// Calls [`wayland_display`](Self::wayland_display) when `display` is `Some`.
    pub fn with_wayland_display<D>(self, display: Option<std::sync::Arc<D>>) -> Self
    where
        D: raw_window_handle::HasDisplayHandle + Send + Sync + 'static,
    {
        match display {
            Some(display) => self.wayland_display(display),
            None => self,
        }
    }

    /// Opens the clipboard a deferred read uses, on the thread that runs it, which is not the UI's: longer waits for an
    /// owner that sends in pieces and for arboard's bitmap read, and this clipboard's Wayland client and
    /// `deferred_bounded`.
    fn deferred(&mut self) -> impl FnOnce() -> Self + Send + use<> {
        let wayland_client = self.offer.wayland_client();
        let decode = self.decode.clone();
        #[cfg(all(unix, not(target_os = "macos")))]
        let bounded = self.deferred_bounded.clone();
        move || {
            let mut clipboard = SystemClipboard { decode, ..SystemClipboard::new() };
            clipboard.deferred = true;
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                clipboard.bounded = bounded;
            }
            clipboard.offer.set_deferred(true);
            if let Some(client) = wayland_client {
                clipboard.offer.attach_wayland_client(client);
            }
            clipboard
        }
    }

    /// True when the last attempt to open the clipboard found no backend at all.
    pub fn unreadable(&self) -> bool {
        self.handle.failed()
    }

    /// One arboard read. On Linux and the BSDs it runs on a worker ([`Bounded`](super::bounded::Bounded)) for up to
    /// `wait`, or in a deferred read with an `end` until then, so a clipboard owner that never answers can't freeze the
    /// caller. Elsewhere it runs here.
    fn read_arboard<T: Send + 'static>(
        &mut self,
        wait: std::time::Duration,
        end: Option<Instant>,
        unconvertible: bool,
        read: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error> + Send + 'static,
    ) -> Result<Option<T>, ClipboardError> {
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            self.open_by(end)?;
            let wait = end.map_or(wait, |end| end.saturating_duration_since(Instant::now()));
            self.bounded.run(wait, move || {
                let mut clipboard = arboard::Clipboard::new().map_err(system_error)?;
                present(read(&mut clipboard), unconvertible)
            })
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            let _ = wait;
            // arboard opens and closes the clipboard itself, which would end a session's opening.
            #[cfg(windows)]
            if offer::in_session() {
                return Err(ClipboardError::Busy);
            }
            present(read(self.open_by(end)?), unconvertible)
        }
    }

    /// [`ClipboardBackend::read_image`] in a read that lists the clipboard's formats in `offered` once.
    fn read_bitmap(&mut self, limit: u64, offered: &mut Option<offer::Offered>) -> Result<Option<ClipboardImage>, ClipboardError> {
        let read = self.read_png_bitmap(limit, offered);
        or_decoded(read, || self.read_decoded_bitmap(limit, offered))
    }

    /// [`Self::read_bitmap`] without the app's decoder.
    fn read_png_bitmap(&mut self, limit: u64, offered: &mut Option<offer::Offered>) -> Result<Option<ClipboardImage>, ClipboardError> {
        if let Some(read) = offer::read_wayland_image(&mut self.offer, limit) {
            return read;
        }
        let end = self.offer.deferred_end();
        // Before arboard opens, as its data-control read would leave the owner's pipe open.
        if self.deferred
            && let Some(read) = offer::read_deferred_image(&mut self.offer, limit)
        {
            return read;
        }
        if offer::x11_lacks_image(&mut self.offer, offered) {
            return Ok(None);
        }
        // On Windows the bitmap is decoded here (`CF_DIB` too, and an untrusted header refused), not by arboard.
        self.open_by(end)?;
        if let Some(read) = offer::read_image(&mut self.offer, limit) {
            return read;
        }
        let Some(image) = self.read_arboard(IMAGE_WAIT, end, false, |clipboard| clipboard.get_image())? else { return Ok(None) };
        if image.bytes.len() as u64 > limit {
            return Err(ClipboardError::TooLarge { limit });
        }
        Ok(Some(ClipboardImage { width: image.width as u32, height: image.height as u32, rgba: image.bytes.into_owned() }))
    }

    /// Replaces the clipboard's contents with `flavors` ([`ClipboardBackend::write`]), while the caller holds
    /// [`LATEST_WRITE`].
    fn write_native(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
        if let Some(result) = offer::try_wayland_write(&mut self.offer, flavors, decode_when_called(&self.decode).as_ref(), owner_token()) {
            match result {
                Err(ClipboardError::Unavailable) => {}
                Ok(written) => {
                    self.written_image = written.image_signature;
                    return Ok(written.index);
                }
                Err(error) => return Err(error),
            }
        }
        // A write with flavours is the platform's own offer; only clearing the clipboard needs arboard, so a failure
        // to open it doesn't fail a write that can be made without it.
        if flavors.is_empty() {
            // arboard clears the clipboard, opening and closing it itself, which would end a session's opening.
            #[cfg(windows)]
            if offer::in_session() {
                return Err(ClipboardError::Busy);
            }
            self.open()?;
        }
        let Self { handle, offer, decode, written_image, .. } = self;
        let written = offer::write(handle.opened(), offer, flavors, decode_when_called(decode).as_ref(), owner_token())?;
        *written_image = written.image_signature;
        Ok(written.index)
    }

    /// The open handle, for a call that can ask the compositor. [`ClipboardError::Unavailable`] when none opens, or while
    /// a Wayland compositor still owes the answer to an earlier question: the call could wait for good.
    fn open(&mut self) -> Result<&mut arboard::Clipboard, ClipboardError> {
        self.open_by(None)
    }

    /// [`Self::open`] in a deferred read that ends at `end` ([`offer::Offer::deferred_end`]): the compositor is asked no
    /// longer than that, and nothing is asked once it has passed, which is [`ClipboardError::TimedOut`].
    fn open_by(&mut self, end: Option<Instant>) -> Result<&mut arboard::Clipboard, ClipboardError> {
        if end.is_some_and(|end| Instant::now() >= end) {
            return Err(ClipboardError::TimedOut);
        }
        if self.handle.opened().is_some() && offer::compositor_silent(&self.offer, end) {
            return Err(ClipboardError::Unavailable);
        }
        let Self { handle, offer, .. } = self;
        handle.get(Asker::User, Instant::now, || offer::open_arboard(offer, end), |_| "arboard").ok_or(ClipboardError::Unavailable)
    }

    /// Sets how long a question to the Wayland compositor waits for its answer.
    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(in crate::clipboard) fn set_compositor_wait(&mut self, wait: std::time::Duration) {
        self.offer.set_compositor_wait(wait);
    }

    /// Sets how long a copy or a clear waits until the display server has it.
    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(in crate::clipboard) fn set_publish_wait(&mut self, wait: std::time::Duration) {
        self.offer.set_publish_wait(wait);
    }

    /// Reads bitmaps as a deferred read does, where a data-control owner may send nothing for `stall`.
    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(in crate::clipboard) fn defer_images(&mut self, stall: std::time::Duration) {
        self.deferred = true;
        self.offer.set_deferred(true);
        self.offer.set_deferred_image_stall(stall);
    }

    /// The offer this clipboard reads.
    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(in crate::clipboard) fn offer_mut(&mut self) -> &mut offer::Offer {
        &mut self.offer
    }

    /// Whether `mime` asks for a bitmap and the offer holds one only the decoder reads (Linux and the BSDs: a type other
    /// than PNG, which arboard reads). `offered` caches the formats on offer as [`offer::holds`] does; `probe` lists
    /// them as the paste probe does.
    fn holds_decoded_bitmap(&mut self, mime: &str, offered: &mut Option<offer::Offered>, probe: bool) -> bool {
        #[cfg(all(unix, not(target_os = "macos")))]
        if self.decode.is_some() && matches!(mime, BITMAP | RGBA8) {
            return offer::holds_other_bitmap(&mut self.offer, offered, probe);
        }
        let _ = (mime, offered, probe);
        false
    }

    /// The bitmap on offer in a type neither arboard nor the `wl_data_device` reader decodes (`image/jpeg`,
    /// `image/webp`…), read with the app's decoder on Linux and the BSDs; `None` without a decoder or elsewhere.
    fn read_decoded_bitmap(&mut self, limit: u64, offered: &mut Option<offer::Offered>) -> Result<Option<ClipboardImage>, ClipboardError> {
        #[cfg(all(unix, not(target_os = "macos")))]
        if let Some(decode) = self.decode.clone() {
            // Locked for each decode only: a deferred read sharing the decoder may wait on its owner meanwhile.
            let decode = |bytes: &[u8]| (decode.lock().unwrap_or_else(std::sync::PoisonError::into_inner))(bytes);
            return offer::read_other_bitmap(&mut self.offer, offered, &decode, limit);
        }
        let _ = (limit, offered);
        Ok(None)
    }

    /// The copied files from the URI list on Linux and the BSDs, or arboard on Windows and macOS.
    /// GNOME Files' list is read only when the URI list names no local file. On Linux and the
    /// BSDs, at most `limit` + 1 paths are kept. `None` when neither list is on offer.
    fn copied_files(&mut self, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            // The offer is read first, so a list the offer holds is read even when arboard can't
            // open. With nothing on offer, no clipboard at all answers Unavailable, as the other
            // reads do.
            let files = unix_copied_files(
                &mut self.offer,
                limit,
                |offer| offer::read_uri_list(offer, file_list_bytes(limit)),
                |offer| offer::read_gnome_copied_files(offer, file_list_bytes(limit)),
                |offer| offer::read_portal_files(offer, limit),
            )?;
            if files.is_some() {
                return Ok(files);
            }
            // A deferred read that is over asks nothing more and finds no list.
            let end = self.offer.deferred_end();
            if !offer::uses_wayland_data_device(&mut self.offer)
                && let Err(error) = self.open_by(end)
                && error != ClipboardError::TimedOut
            {
                return Err(error);
            }
            Ok(None)
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            self.open()?;
            // On Windows the list is counted in its own block before any name is copied.
            match offer::read_files(&mut self.offer, limit) {
                Some(files) => files,
                None => present(self.open()?.get().file_list(), false),
            }
        }
    }
}

/// Reads local URI paths first, with the GNOME and FileTransfer formats as fallbacks.
#[cfg(all(feature = "clipboard-system", unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
pub(super) fn unix_copied_files<S>(
    source: &mut S,
    limit: usize,
    uri: impl FnOnce(&mut S) -> Result<Option<Vec<u8>>, ClipboardError>,
    gnome: impl FnOnce(&mut S) -> Result<Option<Vec<u8>>, ClipboardError>,
    portal: impl FnOnce(&mut S) -> Result<Option<Vec<PathBuf>>, ClipboardError>,
) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
    let listed = uri(source)?.map(|list| parse_uri_list(&list, limit));
    if listed.as_deref().is_some_and(all_paths_exist) {
        return Ok(listed);
    }
    let gnome = if listed.as_ref().is_none_or(Vec::is_empty) { gnome(source)?.map(|list| parse_gnome_copied_files(&list, limit)) } else { None };
    if gnome.as_deref().is_some_and(all_paths_exist) {
        return Ok(gnome);
    }
    let fallback = listed.filter(|files| !files.is_empty()).or_else(|| gnome.filter(|files| !files.is_empty()));
    let portal = portal(source);
    if matches!(portal, Err(ClipboardError::Changed)) {
        return portal;
    }
    resolve_portal_or_fallback(portal, fallback)
}

/// Whether a non-empty file list has every path locally accessible without portal retrieval.
#[cfg(all(feature = "clipboard-system", unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
pub(super) fn all_paths_exist(files: &[PathBuf]) -> bool {
    !files.is_empty() && files.iter().all(|path| path.exists())
}

/// Resolves XDG FileTransfer portal results against a parsed URI-list fallback: non-empty portal
/// results win, portal errors fall back to a non-empty parsed URI list, and errors without a
/// fallback are propagated.
#[cfg(all(feature = "clipboard-system", unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
pub(super) fn resolve_portal_or_fallback(
    portal: Result<Option<Vec<PathBuf>>, ClipboardError>,
    fallback: Option<Vec<PathBuf>>,
) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
    let fallback = fallback.filter(|files| !files.is_empty());
    match portal {
        Ok(Some(portal_files)) if !portal_files.is_empty() => Ok(Some(portal_files)),
        Ok(_) => Ok(fallback),
        Err(error) => match fallback {
            Some(files) => Ok(Some(files)),
            None => Err(error),
        },
    }
}

/// Whether an outage of the system clipboard has been logged and not yet followed by "available
/// again": every `SystemClipboard` in the process shares it.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
static UNAVAILABLE_LOGGED: AtomicBool = AtomicBool::new(false);

#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
pub(super) fn system_error(error: arboard::Error) -> ClipboardError {
    match error {
        arboard::Error::ClipboardOccupied => ClipboardError::Busy,
        arboard::Error::ClipboardNotSupported => ClipboardError::Unavailable,
        error => ClipboardError::Other(error.to_string()),
    }
}

/// The description of arboard's error for an X11 owner that answers with another type than the requested one.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
const ANOTHER_TYPE: &str = "incorrect type received from clipboard";

/// A read's value, or `None` when the clipboard holds nothing in that format. `unconvertible`
/// also counts content the format can't be converted from (text that isn't UTF-8) as nothing. So does an answer of
/// another type, which an X11 owner may give instead of refusing a format it doesn't have.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
pub(super) fn present<T>(read: Result<T, arboard::Error>, unconvertible: bool) -> Result<Option<T>, ClipboardError> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(arboard::Error::Unknown { description }) if description == ANOTHER_TYPE => Ok(None),
        Err(arboard::Error::ConversionFailure) if unconvertible => Ok(None),
        Err(error) => Err(system_error(error)),
    }
}

#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
impl Default for SystemClipboard {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
impl ClipboardBackend for SystemClipboard {
    // pc: apps/photocraft/src/services.rs:702 clipboard_set_image (open on first use, "clipboard is busy")
    fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
        let mut latest = latest_write();
        let written = self.write_native(flavors);
        if offer::take_given_up(&mut self.offer) {
            // It may replace the last write later, under the same owner token.
            *latest += 1;
        }
        let index = written?;
        *latest += 1;
        self.written = *latest;
        Ok(index)
    }

    // vectorcraft: crates/ui-egui/src/sysclip.rs:27 SystemClipboard::read
    fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        self.offer.begin_read();
        let mut offered = None;
        let result = first_read(mimes, limit, |mime| {
            Ok(match mime {
                TEXT => {
                    let native =
                        offer::read_wayland_text(&mut self.offer, limit).or_else(|| offer::read_x11_text(&mut self.offer, limit, &mut offered));
                    let text = match native {
                        Some(text) => text?,
                        None => {
                            self.open()?;
                            // On Windows read with its size checked first; elsewhere through arboard.
                            match offer::read_text(&mut self.offer, limit) {
                                Some(text) => text?,
                                None => self.read_arboard(TEXT_WAIT, None, true, |clipboard| clipboard.get().text())?,
                            }
                        }
                    };
                    text.map(|text| Flavor::text(&text))
                }
                HTML => {
                    let native =
                        offer::read_wayland_html(&mut self.offer, limit).or_else(|| offer::read_x11_html(&mut self.offer, limit, &mut offered));
                    let html = match native {
                        Some(html) => html?,
                        None => self.read_arboard(TEXT_WAIT, None, true, |clipboard| clipboard.get().html())?,
                    };
                    html.map(|html| Flavor::new(HTML, html.into_bytes()))
                }
                RTF => offer::read_rtf(&mut self.offer, limit, &mut offered)?.map(|text| Flavor::new(RTF, text.into_bytes())),
                // The bytes as the clipboard holds them; a read converts nothing to PNG. The PNG held may be one a
                // write gave, or one this crate made from its pixels when it was written (on Windows, Wayland and
                // X11; none on macOS).
                SVG => offer::read_encoded(&mut self.offer, SVG, limit, &mut offered)?.map(|data| Flavor::new(SVG, data)),
                PDF => offer::read_encoded(&mut self.offer, PDF, limit, &mut offered)?.map(|data| Flavor::new(PDF, data)),
                PNG => offer::read_encoded(&mut self.offer, PNG, limit, &mut offered)?.map(|data| Flavor::new(PNG, data)),
                EMF => offer::read_encoded(&mut self.offer, EMF, limit, &mut offered)?.map(|data| Flavor::new(EMF, data)),
                EPS => offer::read_encoded(&mut self.offer, EPS, limit, &mut offered)?.map(|data| Flavor::new(EPS, data)),
                BITMAP | RGBA8 => self.read_bitmap(limit, &mut offered)?.map(|image| Flavor::rgba8(&image)),
                URI_LIST => {
                    let files = self.copied_files(ClipboardLimits::DEFAULT.files)?.filter(|files| !files.is_empty());
                    if files.as_ref().is_some_and(|files| files.len() > ClipboardLimits::DEFAULT.files) {
                        return Err(ClipboardError::TooManyFiles { limit: ClipboardLimits::DEFAULT.files });
                    }
                    files.map(|files| Flavor::new(URI_LIST, uri_list(&files, cfg!(windows)).into_bytes()))
                }
                // An app's own type, as given, under the name the platform gives it.
                app if is_app_type(app) => offer::read_app(&mut self.offer, app, limit, &mut offered)?.map(|data| Flavor::new(app.to_owned(), data)),
                _ => None,
            })
        });
        let ran_out = matches!(result, Ok(None)) && self.offer.attached_read_ran_out();
        self.offer.end_read();
        if ran_out { Err(ClipboardError::TimedOut) } else { result }
    }

    // pc: apps/photocraft/src/services.rs:714 clipboard_get_image, :536 wayland_clipboard_image, :601 clipboard_read
    fn read_marked(&mut self, mime: &str, marker: &str, limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        offer::read_marked(&mut self.offer, mime, marker, limit)
    }

    fn read_image(&mut self, limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
        // One end for every type the read tries, as `read` sets: an owner that answers none of several bitmap types
        // holds the read once, not once a type.
        self.offer.begin_read();
        let read = self.read_bitmap(limit, &mut None);
        self.offer.end_read();
        read
    }

    // pc: apps/photocraft/src/services.rs:506 image_from_files (trailing '\r' of text/uri-list lines trimmed)
    fn read_files(&mut self, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        let Some(files) = self.copied_files(limit)? else { return Ok(None) };
        if files.len() > limit {
            return Err(ClipboardError::TooManyFiles { limit });
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        let files = files.into_iter().map(trim_cr).collect::<Vec<PathBuf>>();
        Ok((!files.is_empty()).then_some(files))
    }

    // vectorcraft: crates/ui-egui/src/sysclip.rs:29 SystemClipboard::has
    fn has(&mut self, mimes: &[&str]) -> bool {
        let mut offered = None;
        mimes.iter().any(|&mime| offer::holds(&mut self.offer, mime, &mut offered) || self.holds_decoded_bitmap(mime, &mut offered, false))
    }

    fn has_in_background(&mut self, mimes: &[&str]) -> bool {
        if offer::has(&mut self.offer, mimes) {
            return true;
        }
        let mut offered = None;
        mimes.iter().any(|&mime| self.holds_decoded_bitmap(mime, &mut offered, true))
    }

    // arboard's get_image decodes the whole bitmap and copies it, and an RTF, SVG, PDF, PNG or app type read waits for
    // the source to send all of its bytes, so these are read in the closure, as are text and HTML everywhere but
    // Windows: an X11 owner that doesn't answer holds a text read for its whole time limit. NSPasteboard has no
    // main-thread requirement, so on macOS the closure may run on any thread, as it does for the bitmap. The check
    // opens the handle first, as `read_image` does, so a missing backend answers Unavailable and sets
    // `unreadable`. When the offer lists no bitmap, the bitmap is still tried now, as `read` does, so a bitmap that
    // arboard decodes but the offer misses still pastes, and an empty clipboard gives no closure.
    fn try_read_later(&mut self, mimes: &[&str], limit: u64) -> Result<Option<TryLaterRead>, ClipboardError> {
        // The list of formats on offer, asked for once per call: an X11 owner that doesn't answer costs one wait.
        let mut offered = None;
        let deferred = self.deferred();
        read_later_deferring_bitmaps(
            self,
            mimes,
            limit,
            move |clipboard, mime| {
                // On Linux and the BSDs copied files are read from the offer, as `copied_files` reads
                // them, so a list on offer is held even when arboard can't open.
                if cfg!(all(unix, not(target_os = "macos"))) && mime == URI_LIST && offer::holds(&mut clipboard.offer, mime, &mut offered) {
                    return Ok(true);
                }
                if !offer::uses_wayland_data_device(&mut clipboard.offer) {
                    clipboard.open()?;
                }
                if matches!(mime, TEXT | HTML) {
                    return Ok(offer::may_hold(&mut clipboard.offer, mime, &mut offered));
                }
                Ok(offer::holds(&mut clipboard.offer, mime, &mut offered) || clipboard.holds_decoded_bitmap(mime, &mut offered, false))
            },
            deferred,
        )
    }

    // The text is read on a clipboard of its own once the flavor's bytes have arrived, so the caller can tell whether
    // the clipboard still holds the copy the flavor came from. An earlier UI read still waiting on an owner that
    // doesn't answer doesn't fail this read at once, as it would on the UI's clipboard.
    #[cfg(all(unix, not(target_os = "macos")))]
    fn try_read_later_with_text(&mut self, mimes: &[&str], limit: u64, text_limit: u64) -> Result<Option<TryLaterReadWithText>, ClipboardError> {
        let deferred = self.deferred();
        let read = self.try_read_later(mimes, limit)?;
        Ok(read_later_with_text(read, move || {
            let mut clipboard = deferred();
            let text = clipboard.read(&[TEXT], text_limit);
            observed_text(text, || offer::holds(&mut clipboard.offer, TEXT, &mut None))
        }))
    }

    // The same deferred read for callers of the Option closure; its error is logged, and try_read_later returns it.
    fn read_later(&mut self, mimes: &[&str], limit: u64) -> Result<Option<LaterRead>, ClipboardError> {
        let Some(make) = self.try_read_later(mimes, limit)? else { return Ok(None) };
        Ok(Some(Box::new(move || {
            make().unwrap_or_else(|error| {
                log::warn!("clipboard read failed: {error}");
                None
            })
        })))
    }

    fn formats(&mut self) -> Vec<String> {
        offer::formats(&mut self.offer)
    }

    /// Whether the clipboard holds the last copy any `SystemClipboard` of this process wrote: by the owner token on
    /// Windows and Wayland, by the pasteboard's change count on macOS, and on X11 by reads of the first flavour written and of the write's text
    /// and HTML, compared with what was written (a read that times out answers `Some(false)`).
    fn owns(&mut self) -> Option<bool> {
        offer::owns(&mut self.offer, owner_token())
    }

    fn process_wide(&mut self) -> Option<&mut dyn ProcessWide> {
        Some(self)
    }

    fn written_image_signature(&self) -> Option<u64> {
        self.written_image
    }
}

#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
impl ProcessWide for SystemClipboard {
    fn written_serial(&mut self) -> u64 {
        self.written
    }

    fn holds_write(&mut self, serial: u64) -> Option<bool> {
        let latest = latest_write();
        if *latest != serial {
            return Some(false);
        }
        offer::owns(&mut self.offer, owner_token())
    }
}

#[cfg(all(test, feature = "clipboard-system", unix, not(target_os = "macos")))]
mod tests {
    use super::*;

    // A PNG or BMP the built-in readers can't decode or that is over the limit gives way to another type the decoder
    // reads, and stands when the decoder finds none; an error of the clipboard itself ends the read untried.
    #[test]
    fn a_bitmap_the_built_in_readers_refuse_gives_way_to_the_decoder() {
        let picture = || ClipboardImage { width: 1, height: 1, rgba: vec![7; 4] };
        let too_large = ClipboardError::TooLarge { limit: 4 };
        for refused in [ClipboardError::Undecodable, too_large.clone()] {
            assert_eq!(or_decoded(Err(refused.clone()), || Ok(Some(picture()))), Ok(Some(picture())));
            assert_eq!(or_decoded(Err(refused.clone()), || Ok(None)), Err(refused));
        }
        assert_eq!(or_decoded(Ok(None), || Ok(Some(picture()))), Ok(Some(picture())));
        assert_eq!(or_decoded(Ok(Some(picture())), || panic!("decoded after a read")), Ok(Some(picture())));
        for ended in [ClipboardError::Busy, ClipboardError::TimedOut, ClipboardError::Unavailable] {
            assert_eq!(or_decoded(Err(ended.clone()), || panic!("decoded after {ended:?}")), Err(ended));
        }
    }

    // Only the answer of another type counts as nothing; a read that failed stays an error.
    #[test]
    fn an_answer_of_another_type_reads_as_nothing() {
        let unknown = |description: &str| Err::<(), _>(arboard::Error::Unknown { description: description.to_owned() });
        assert_eq!(present(unknown("incorrect type received from clipboard"), false), Ok(None));
        assert!(matches!(present(unknown("the connection was closed"), true), Err(ClipboardError::Other(_))));
        assert_eq!(present(Err::<(), _>(arboard::Error::ClipboardOccupied), true), Err(ClipboardError::Busy));
    }

    // A deferred read whose owner never answers leaves one worker behind, however often the paste is tried again: the
    // next deferred read of the same clipboard fails at once. A read now still runs.
    #[test]
    fn deferred_reads_share_the_limit_on_a_silent_owner() {
        let mut clipboard = SystemClipboard::new();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let first = clipboard.deferred()().bounded.run(std::time::Duration::ZERO, move || Ok(held.recv().is_ok()));
        assert_eq!(first, Err(ClipboardError::TimedOut));
        let second = clipboard.deferred()().bounded.run(std::time::Duration::MAX, || Ok(()));
        assert_eq!(second, Err(ClipboardError::TimedOut));
        assert_eq!(clipboard.bounded.run(std::time::Duration::MAX, || Ok(())), Ok(()));
        release.send(()).unwrap();
    }
}
