//! The offer on Linux and the BSDs.
//!
//! Wayland when `WAYLAND_DISPLAY` is set and the compositor has a data-control protocol, else
//! native Wayland `wl_data_device` when a Wayland display was attached (GNOME, KDE KWin, Niri,
//! Flatpak), else X11. Both carry every part of a write ([`unix_offer`]): on Wayland as one offer
//! with the owner marker in it, on X11 as a native offer with the file list's paths prepared once,
//! whose content the native reader compares to tell whether the copy is still ours.

use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::sync::Weak;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use craft_wayland::clipboard::{OfferRead, OfferReceipt, WaylandClipboard, WriteError as WaylandWriteError};
use craft_wayland::pipe::{READ_STALL_TIMEOUT, ReadError as WaylandReadError, read_pipe};
#[cfg(target_os = "linux")]
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use wl_clipboard_rs::paste::{self, ClipboardType, Seat, get_contents, get_mime_types_ordered};
use wl_clipboard_rs::utils::is_text;

use super::{Content, Plan};
use crate::clipboard::backend::{SystemPaste, system_error, unix_copied_files};
use crate::clipboard::convert::{file_list_bytes, uri_list};
use crate::clipboard::facade::hash_bytes;
use crate::clipboard::reopen::{Asker, FIRST_WAIT, MAX_WAIT, Reopen};
use crate::clipboard::types::{
    BITMAP, ClipFormat, ClipboardError, ClipboardImage, EMF, EPS, GNOME_COPIED_FILES, HTML, MATHML, PDF, PNG, PORTAL_FILE_TRANSFER, RGBA8, RTF, SVG,
    TEXT, URI_LIST, is_app_type,
};

/// The Wayland text type the copy's text goes under.
const UTF8_TEXT: &str = "text/plain;charset=utf-8";
/// The plain-text names a Wayland offer serves its text under. The offer lists them itself:
/// wl-clipboard-rs would fill them from the first type it counts as text, which can be HTML or
/// SVG markup (any type ending in `xml`).
const TEXT_ALIASES: [&str; 5] = [UTF8_TEXT, "text/plain", "UTF8_STRING", "STRING", "TEXT"];
/// The plain-text names an X11 offer serves its text under: those of [`TEXT_ALIASES`] that are not ICCCM's `STRING`
/// and `TEXT`, which are Latin-1 and the copy's text is UTF-8.
const X11_TEXT_ALIASES: [&str; 3] = [UTF8_TEXT, "text/plain", "UTF8_STRING"];
/// HTML MIME names accepted by both offer probes and native Wayland HTML reads.
const HTML_ALIASES: [&str; 2] = [HTML, "text/html;charset=utf-8"];
/// BMP MIME names accepted by both bitmap offer probes and native Wayland image reads.
const BMP_ALIASES: [&str; 2] = ["image/bmp", "image/x-bmp"];
/// File-list and owner marker MIME types preserved even past [`MAX_TYPES`].
const RESERVED_MIMES: [&str; 4] = [URI_LIST, GNOME_COPIED_FILES, PORTAL_FILE_TRANSFER, OWNER_MIME];
/// The MIME type of the owner marker in a Wayland offer.
const OWNER_MIME: &str = "application/x-craft-clipboard-owner";
/// RTF types a clipboard may offer, best first.
const RTF_MIMES: [&str; 3] = ["text/rtf", "application/rtf", "text/richtext"];
/// Most formats looked at, so a hostile owner's list can't make the app allocate without end.
const MAX_TYPES: usize = 128;
/// Most encoded image bytes read before decoding on Wayland (128 MiB), where this crate decodes them.
const MAX_ENCODED_IMAGE_BYTES: u64 = 128 << 20;
/// Most bytes in a Flatpak FileTransfer portal key.
const MAX_PORTAL_KEY_BYTES: u64 = 1024;
/// Process-wide shared `wl_data_device` client so `ClipboardProbe` and `try_read_later` reuse it.
#[cfg(target_os = "linux")]
static WAYLAND_DISPLAY: Mutex<Option<Weak<WaylandClipboard>>> = Mutex::new(None);
/// The attached client for offer checks. This lock is held only while accessing the weak reference.
#[cfg(target_os = "linux")]
static ATTACHED_WAYLAND_CLIENT: Mutex<Option<Weak<WaylandClipboard>>> = Mutex::new(None);

/// How this process's last write can be recognized later.
#[derive(Clone)]
enum Mark {
    /// Nothing this process wrote is on offer.
    Nothing,
    /// A write that carries no marker and recorded no selection owner, so ownership can't be told.
    Unmarked,
    /// The content fingerprints of an X11 write, all of which a copy still ours matches.
    Content(Arc<Vec<X11Content>>),
}

/// The mark of this process's last write, by any `SystemClipboard` of the process; each one compares with its own
/// connections.
static MARK: Mutex<Mark> = Mutex::new(Mark::Nothing);

/// The [`MARK`] of this process's last write.
fn mark() -> Mark {
    MARK.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn set_mark(mark: Mark) {
    *MARK.lock().unwrap_or_else(PoisonError::into_inner) = mark;
}

enum X11Content {
    Bytes { target: String, hash: u64, limit: u64 },
    Files(Vec<PathBuf>),
    Image { hash: u64, width: u32, height: u32, limit: u64 },
}

impl X11Content {
    /// The fingerprint of the part at `index` that an X11 write served: its bytes under the first target it went
    /// under (text under `UTF8_STRING`), the bitmap's PNG bytes (its pixels when the PNG was encoded from them), or the file list's prepared
    /// paths.
    fn written(plan: &Plan<'_>, index: usize, published_files: Option<Vec<PathBuf>>) -> Option<Self> {
        let bytes = |target: &str, data: &[u8]| Self::Bytes { target: target.to_owned(), hash: hash_bytes(data), limit: data.len() as u64 };
        match &plan.parts.iter().find(|part| part.index == index)?.content {
            // Text by the X11 name every X11 owner of text offers it under.
            Content::Bytes { mime, data } => Some(bytes(if *mime == TEXT { "UTF8_STRING" } else { unix_name(mime)? }, &unix_bytes(mime, data))),
            // The offer serves the caller's PNG as it is, so those bytes are what a read-back is compared with.
            Content::Picture(picture) => match (picture.given_png(), &picture.pixels) {
                (Some((_, png)), _) => Some(bytes(PNG, png)),
                (None, Some((_, pixels))) => {
                    Some(Self::Image { hash: hash_bytes(&pixels.rgba), width: pixels.width, height: pixels.height, limit: pixels.rgba.len() as u64 })
                }
                (None, None) => None,
            },
            Content::Files(_) => Some(Self::Files(published_files?)),
        }
    }

    /// The fingerprints of an X11 write whose first part served is the one at `index` ([`written`](Self::written)),
    /// and of its text and its HTML when it has them besides that part, so another app's copy of the same first part
    /// with other text, or of the same plain text with other rich text, isn't taken for ours. The other parts are not
    /// compared: their reads would be large, and a clipboard manager that serves the copy again may leave them out.
    fn fingerprints(plan: &Plan<'_>, index: usize, published_files: Option<Vec<PathBuf>>) -> Option<Vec<Self>> {
        let held = |wanted: &str| {
            plan.parts.iter().find(|part| matches!(part.content, Content::Bytes { mime, .. } if mime == wanted)).map(|part| part.index)
        };
        let others = [TEXT, HTML].into_iter().filter_map(held).filter(|&other| other != index);
        std::iter::once(Self::written(plan, index, published_files)).chain(others.map(|other| Self::written(plan, other, None))).collect()
    }

    fn matches(&self, cache: &mut Reopen<x11::Reader>) -> bool {
        let (target, limit) = match self {
            Self::Bytes { target, limit, .. } => (target.as_str(), *limit),
            Self::Files(paths) => (URI_LIST, file_list_bytes(paths.len()).max(x11_write::serialize(paths).len() as u64)),
            Self::Image { limit, .. } => (PNG, limit.saturating_mul(2).saturating_add(4096)),
        };
        let Ok(Some(bytes)) = x11::read(cache, target, limit, x11::SYNC_PIECES_WAIT) else { return false };
        self.accepts(&bytes)
    }

    fn accepts(&self, bytes: &[u8]) -> bool {
        match self {
            Self::Bytes { hash, .. } => hash_bytes(bytes) == *hash,
            Self::Files(paths) => unix_uri_paths(bytes, paths.len()) == *paths,
            Self::Image { hash, width, height, limit } => image_matches(bytes, *hash, *width, *height, *limit),
        }
    }
}

/// Decodes local file URIs for comparison without treating Unix filename bytes as UTF-8.
fn unix_uri_paths(bytes: &[u8], expected: usize) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    bytes
        .split(|&b| b == b'\n')
        .filter_map(|line| {
            let uri = std::str::from_utf8(line).ok()?;
            let path = crate::clipboard::convert::file_uri_bytes(uri, false)?;
            Some(PathBuf::from(std::ffi::OsString::from_vec(path)))
        })
        // One extra path proves a mismatch without allocating for the rest of an oversized list.
        .take(expected.saturating_add(1))
        .collect()
}

/// Checks the PNG palette, then decodes with allocation limits and compares the dimensions, RGBA byte count, and pixel hash.
pub(super) fn image_matches(bytes: &[u8], hash: u64, width: u32, height: u32, rgba_bytes: u64) -> bool {
    use image::ImageDecoder;

    if craft_png::check_palette(bytes).is_err() {
        return false;
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some(rgba_bytes.saturating_mul(3).saturating_add(64 * 1024));
    reader.limits(limits);
    let Ok(decoder) = reader.into_decoder() else { return false };
    if decoder.dimensions() != (width, height) {
        return false;
    }
    let Ok(decoded) = image::DynamicImage::from_decoder(decoder) else { return false };
    let pixels = decoded.into_rgba8();
    pixels.width() == width && pixels.height() == height && pixels.as_raw().len() as u64 == rgba_bytes && hash_bytes(pixels.as_raw()) == hash
}

/// Whether an outage of the X11 connection for `TARGETS` has been logged and not yet followed by
/// "available again".
static X11_LOGGED: AtomicBool = AtomicBool::new(false);
static X11_COMPARE_LOGGED: AtomicBool = AtomicBool::new(false);
static X11_CONTENT_LOGGED: AtomicBool = AtomicBool::new(false);

/// This keeps separate X11 connections for `TARGETS`, paste targets and comparison, the optional Wayland
/// `wl_data_device` client, and whether `data-control` was available. The last write's owner mark is the process's
/// ([`MARK`]).
pub(super) struct State {
    _x11_client: x11_write::Client,
    x11: Reopen<x11::Targets>,
    content: Reopen<x11::Reader>,
    comparison: Reopen<x11::Reader>,
    alternatives: std::collections::HashMap<String, Reopen<x11::Reader>>,
    read_end: Option<Instant>,
    first_target: Option<String>,
    #[cfg(target_os = "linux")]
    wayland: Option<Arc<WaylandClipboard>>,
    #[cfg(target_os = "linux")]
    on_wayland: bool,
    /// Observes offers over its own connection when no display is attached and reads use data control.
    #[cfg(target_os = "linux")]
    offer_client: Option<Arc<WaylandClipboard>>,
    receipt_tracker: Option<Arc<x11_receipt::ReceiptTracker>>,
    data_control: Option<bool>,
    data_control_retry: DataControlRetry,
    /// How long a question to the compositor waits for its answer: [`questions::ANSWER_WAIT`], or what a test sets.
    compositor_wait: Duration,
    /// How long a copy or a clear waits until the display server has it: as long as `compositor_wait`, or what a test
    /// sets.
    publish_wait: Duration,
    /// A copy or a clear of this clipboard was given up since [`State::take_given_up`] was last asked.
    given_up: bool,
    deferred: bool,
    /// How long a data-control owner may send nothing during a deferred bitmap read: the whole read,
    /// [`x11::PIECES_WAIT`], as an app can take a while to encode a large picture, or what a test sets.
    deferred_image_stall: Duration,
    /// How long a deferred read lasts, [`x11::PIECES_WAIT`], or what a test sets.
    pub(super) deferred_wait: Duration,
    /// How long the X11 owner may take to begin its answer to a content request: [`x11::READ_WAIT`], or
    /// [`x11::TEXT_REPLY_WAIT`] while text or HTML is read.
    reply_wait: Duration,
    #[cfg(test)]
    fake: Option<FakeOffer>,
}

/// Why the compositor gave no list of the clipboard's types.
enum TypesError {
    /// It gave no answer in time, or an earlier question still waits for one ([`questions::ask`]).
    Silent,
    Failed(paste::Error),
}

impl TypesError {
    /// [`has_data_control`] for this error; no answer does not tell.
    fn has_data_control(&self) -> Option<bool> {
        match self {
            Self::Silent => None,
            Self::Failed(error) => has_data_control(error),
        }
    }
}

impl From<paste::Error> for TypesError {
    fn from(error: paste::Error) -> Self {
        Self::Failed(error)
    }
}

impl std::fmt::Display for TypesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Silent => f.write_str(NO_ANSWER),
            Self::Failed(error) => error.fmt(f),
        }
    }
}

/// What the log says when the compositor gives no answer in time.
const NO_ANSWER: &str = "the Wayland compositor did not answer in time";

/// The error of a copy or a clear that the display server did not take in time, and of each one after it while the
/// server may still take it.
const NOT_PUBLISHED: &str = "the display server did not take the copy in time";

/// When the paste probe may ask the compositor for data control again. Each question opens a connection, and one whose
/// error does not tell whether there is data control ([`has_data_control`]) comes back as often as it is asked: from a
/// `WAYLAND_DISPLAY` that nothing listens on, for one. A question without an answer in time counts as such an error.
#[derive(Default)]
struct DataControlRetry {
    /// When the probe's last question got such an error, or the user's first one, and how long the probe waits from
    /// then on.
    failed: Option<(Instant, Duration)>,
    /// How many questions were asked.
    #[cfg(test)]
    asked: usize,
}

impl DataControlRetry {
    /// The answer of `ask`, or `None` when `asker` is the probe and its wait is not over. The wait starts at
    /// [`FIRST_WAIT`] and doubles each time the probe gets such an error, up to [`MAX_WAIT`]. A Copy or Paste of the
    /// user's always asks, and such an error leaves a wait that is running as it is. Any other answer ends the wait.
    fn ask<E: Into<TypesError>>(
        &mut self,
        asker: Asker,
        now: impl Fn() -> Instant,
        ask: impl FnOnce() -> Result<Vec<String>, E>,
    ) -> Option<Result<Vec<String>, TypesError>> {
        if asker == Asker::Probe
            && let Some((at, wait)) = self.failed
            && now().saturating_duration_since(at) < wait
        {
            return None;
        }
        #[cfg(test)]
        {
            self.asked += 1;
        }
        let answer = ask().map_err(Into::into);
        let unclear = answer.as_ref().is_err_and(|error| error.has_data_control().is_none());
        self.failed = unclear.then(|| match self.failed {
            None => (now(), FIRST_WAIT),
            Some((_, wait)) if asker == Asker::Probe => (now(), (wait * 2).min(MAX_WAIT)),
            Some(failed) => failed,
        });
        Some(answer)
    }
}

/// A stand-in for the OS clipboard in tests: the formats it lists, the bytes behind each, and how often it was listed.
#[cfg(test)]
pub(in crate::clipboard) struct FakeOffer {
    pub(super) formats: Vec<String>,
    pub(super) payloads: std::collections::HashMap<String, Vec<u8>>,
    pub(super) listed: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            _x11_client: x11_write::Client::new(),
            x11: Reopen::new(&X11_LOGGED).named("the X11 connection for the clipboard's formats"),
            content: Reopen::new(&X11_CONTENT_LOGGED).named("the X11 connection for clipboard content"),
            comparison: Reopen::new(&X11_COMPARE_LOGGED).named("the X11 connection for clipboard comparison"),
            alternatives: std::collections::HashMap::new(),
            read_end: None,
            first_target: None,
            #[cfg(target_os = "linux")]
            wayland: None,
            #[cfg(target_os = "linux")]
            on_wayland: false,
            #[cfg(target_os = "linux")]
            offer_client: None,
            receipt_tracker: None,
            data_control: None,
            data_control_retry: DataControlRetry::default(),
            compositor_wait: questions::ANSWER_WAIT,
            publish_wait: questions::ANSWER_WAIT,
            given_up: false,
            deferred: false,
            deferred_image_stall: x11::PIECES_WAIT,
            deferred_wait: x11::PIECES_WAIT,
            reply_wait: x11::READ_WAIT,
            #[cfg(test)]
            fake: None,
        }
    }

    #[cfg(test)]
    pub(super) fn set_fake(&mut self, fake: FakeOffer) {
        self.fake = Some(fake);
    }

    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(super) fn set_compositor_wait(&mut self, wait: Duration) {
        self.compositor_wait = wait;
    }

    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(super) fn set_publish_wait(&mut self, wait: Duration) {
        self.publish_wait = wait;
    }

    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(super) fn set_deferred_image_stall(&mut self, stall: Duration) {
        self.deferred_image_stall = stall;
    }

    /// What `publish`, which puts a copy on the clipboard or clears it, gives on a worker within
    /// [`State::publish_wait`]. Past that the write is given up: it may still reach the clipboard, so until its worker
    /// ends no other write starts ([`State::check_unfinished`]).
    fn publish<T: Send + 'static>(&mut self, publish: impl FnOnce() -> T + Send + 'static) -> Result<T, ClipboardError> {
        questions::publish(self.publish_wait, publish).map_err(|missed| {
            self.given_up |= missed == questions::Missed::GivenUp;
            ClipboardError::Other(NOT_PUBLISHED.to_owned())
        })
    }

    /// Fails while a write that was given up may still reach the clipboard, where it would replace a newer one.
    pub(super) fn check_unfinished(&self) -> Result<(), ClipboardError> {
        if questions::unfinished() { Err(ClipboardError::Other(NOT_PUBLISHED.to_owned())) } else { Ok(()) }
    }

    /// Whether a write was given up since the last call, so the clipboard may come to hold it.
    pub(super) fn take_given_up(&mut self) -> bool {
        std::mem::take(&mut self.given_up)
    }

    /// Clears the clipboard through arboard, on a handle of the worker's own ([`State::publish`]).
    pub(super) fn clear(&mut self) -> Result<(), ClipboardError> {
        self.publish(|| arboard::Clipboard::new().and_then(|mut clipboard| clipboard.clear()))?.map_err(system_error)
    }

    /// Opens arboard's clipboard. On Wayland arboard asks the compositor for data control first, so this waits for it as
    /// long as any other question of a read that ends at `end` does ([`State::question_wait`]).
    pub(super) fn open_arboard(&self, end: Option<Instant>) -> Result<arboard::Clipboard, String> {
        let open = || arboard::Clipboard::new().map_err(|error| error.to_string());
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return open();
        }
        self.question_wait(end).and_then(|wait| questions::ask(wait, open)).unwrap_or_else(|| Err(NO_ANSWER.to_owned()))
    }

    pub(super) fn begin_read(&mut self) {
        self.read_end = Some(Instant::now() + self.pieces_wait());
    }

    pub(super) fn end_read(&mut self) {
        self.read_end = None;
    }

    /// When a transfer from the clipboard's owner gives up: inside a read, the end [`State::begin_read`] set, which
    /// every type the read tries shares on X11 and Wayland alike, so an owner that stalls holds the read once; outside
    /// one, [`State::pieces_wait`] from now.
    pub(super) fn read_deadline(&self) -> Instant {
        self.read_end.unwrap_or_else(|| Instant::now() + self.pieces_wait())
    }

    /// Whether the end that [`State::begin_read`] set is past, so nothing more is requested from the owner.
    fn is_read_over(&self) -> bool {
        self.read_end.is_some_and(|end| Instant::now() >= end)
    }

    /// [`State::read_deadline`] of a deferred read, which arboard's part of it shares; `None` in any other read.
    pub(super) fn deferred_end(&self) -> Option<Instant> {
        self.deferred.then(|| self.read_deadline())
    }

    /// How long a question to the compositor waits in a read that ends at `end`: [`State::compositor_wait`], or what is
    /// left of the read when that is less. `None` once the read is over.
    fn question_wait(&self, end: Option<Instant>) -> Option<Duration> {
        let Some(end) = end else { return Some(self.compositor_wait) };
        let left = end.saturating_duration_since(Instant::now());
        (!left.is_zero()).then(|| self.compositor_wait.min(left))
    }

    fn read_content(&mut self, target: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
        self.ask_content(target, limit).map(x11::Content::bytes)
    }

    fn ask_content(&mut self, target: &str, limit: u64) -> Result<x11::Content, ClipboardError> {
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            return Ok(fake.payloads.get(target).cloned().map_or(x11::Content::Unavailable, x11::Content::Bytes));
        }
        let end = self.read_deadline();
        if self.first_target.is_none() {
            self.first_target = Some(target.to_owned());
        }
        let cache = if self.first_target.as_deref() == Some(target) {
            &mut self.content
        } else {
            self.alternatives
                .entry(target.to_owned())
                .or_insert_with(|| Reopen::new(&X11_CONTENT_LOGGED).named("the X11 connection for clipboard content"))
        };
        x11::ask_until(cache, target, limit, end, self.reply_wait)
    }

    /// Runs `read`, a read of text or HTML, which gives the owner up to [`x11::TEXT_REPLY_WAIT`] to answer, within
    /// [`State::read_deadline`].
    fn read_as_text<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let previous = std::mem::replace(&mut self.reply_wait, x11::TEXT_REPLY_WAIT);
        let result = read(self);
        self.reply_wait = previous;
        result
    }

    fn content_targets(&mut self) -> (Vec<String>, bool) {
        self.ask_targets().unwrap_or_default()
    }

    /// The formats the owner lists within the read's remaining time and whether the list was cut, none when nobody owns
    /// the selection or the owner gives no list; `None` when no answer arrived.
    fn ask_targets(&mut self) -> Option<(Vec<String>, bool)> {
        let end = self.read_deadline();
        if Instant::now() >= end {
            return None;
        }
        x11::reopened(&mut self.x11, Asker::User, Instant::now, || x11::Targets::connect_until(end))?.listed_until(end)
    }

    /// Whether arboard reads the X11 selection: outside Wayland, and once the compositor is known to have no data
    /// control, which is asked here when no read has found out yet.
    fn arboard_reads_x11(&mut self) -> bool {
        #[cfg(test)]
        if self.fake.is_some() {
            return true;
        }
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return true;
        }
        if self.data_control.is_none() {
            data_control_types(self, Asker::User, self.read_end);
        }
        self.data_control == Some(false)
    }

    /// The formats the X11 selection's owner lists, from the read's list `offered`, and whether the list is whole. `None`
    /// for an empty list, which may be one the owner didn't give, and where arboard doesn't read the X11 selection.
    fn x11_list<'a>(&mut self, offered: &'a mut Option<Offered>) -> Option<(&'a [String], bool)> {
        if !self.arboard_reads_x11() {
            return None;
        }
        let offered = offered.get_or_insert_with(|| content_offered(self));
        (!offered.wayland && !offered.formats.is_empty()).then_some((offered.formats.as_slice(), offered.whole))
    }

    pub(super) fn set_deferred(&mut self, deferred: bool) {
        self.deferred = deferred;
    }

    pub(super) fn pieces_wait(&self) -> std::time::Duration {
        if self.deferred { self.deferred_wait } else { x11::SYNC_PIECES_WAIT }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn attach_wayland_display<D>(&mut self, display: Arc<D>)
    where
        D: HasDisplayHandle + Send + Sync + 'static,
    {
        let Ok(handle) = display.display_handle() else { return };
        let RawDisplayHandle::Wayland(raw) = handle.as_raw() else { return };
        self.on_wayland = true;
        self.offer_client = None;
        self.receipt_tracker = None;
        let ptr = raw.display.as_ptr() as usize;
        let mut slot = WAYLAND_DISPLAY.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = slot.as_ref().and_then(Weak::upgrade)
            && existing.display_ptr() == ptr
            && existing.is_running()
        {
            self.wayland = Some(existing);
            return;
        }
        match WaylandClipboard::start("craft-wayland-clipboard", display) {
            Ok(Some(wl)) => {
                let wl = Arc::new(wl);
                *slot = Some(Arc::downgrade(&wl));
                *ATTACHED_WAYLAND_CLIENT.lock().unwrap_or_else(PoisonError::into_inner) = slot.clone();
                self.wayland = Some(wl);
            }
            Ok(None) => {}
            Err(error) => log::warn!("wayland clipboard: {error}"),
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) fn attach_wayland_display<D>(&mut self, _display: std::sync::Arc<D>) {}

    /// Observes the clipboard that ordinary reads use: the attached display's, else data control's, else X11's. Where
    /// reads use data control and its offers can't be observed, nothing is captured, since the X11 selection can hold
    /// another copy.
    pub(in crate::clipboard) fn track_offers(&mut self) {
        #[cfg(target_os = "linux")]
        {
            if self.on_wayland {
                return;
            }
            if let Some(attached) = self.wayland_clipboard() {
                self.attach_wayland_client(attached);
                return;
            }
            if self.offer_client.as_ref().is_some_and(|client| client.is_running()) {
                return;
            }
            // The first data-control read takes an inherited `WAYLAND_SOCKET`, which can lead to another compositor
            // than `WAYLAND_DISPLAY`, and a second connection can't be opened on it.
            if std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var_os("WAYLAND_SOCKET").is_some() {
                self.offer_client = None;
                self.receipt_tracker = None;
                return;
            }
            // The start is bounded, so a compositor that stops answering can't hold the caller.
            self.offer_client = match WaylandClipboard::start_data_control("craft-wayland-clipboard-offers") {
                Ok(client) => client.map(Arc::new),
                Err(error) => {
                    log::warn!("wayland clipboard offers: {error}");
                    self.receipt_tracker = None;
                    return;
                }
            };
            if self.offer_client.is_some() {
                self.receipt_tracker = None;
                return;
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.probe_data_control();
            if self.found_data_control() == Some(true) {
                self.receipt_tracker = None;
                return;
            }
        }
        if self.receipt_tracker.as_ref().is_none_or(|tracker| !tracker.is_running()) && std::env::var_os("DISPLAY").is_some() {
            self.receipt_tracker = x11_receipt::ReceiptTracker::start().map(Arc::new);
        }
    }

    /// Asks for data control without waiting, for an app that captures an offer before any other read.
    #[cfg(any(test, not(target_os = "linux")))]
    fn probe_data_control(&self) {
        // The first data-control connection takes an inherited `WAYLAND_SOCKET`, which is left to a read.
        if self.data_control.is_none() && std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var_os("WAYLAND_SOCKET").is_none() {
            data_control::probe();
        }
    }

    /// Whether the compositor has data control, as a read or the probe found; `None` until one has.
    #[cfg(any(test, not(target_os = "linux")))]
    fn found_data_control(&self) -> Option<bool> {
        self.data_control.or_else(data_control::found)
    }

    /// Whether reads use the X11 selection: outside Wayland, and once the compositor is known to have no data control.
    #[cfg(any(test, not(target_os = "linux")))]
    fn reads_x11(&self) -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_none() || self.found_data_control() == Some(false)
    }

    pub(in crate::clipboard) fn capture_x11_offer(&self) -> Option<X11Offer> {
        #[cfg(not(target_os = "linux"))]
        if !self.reads_x11() {
            return None;
        }
        // A read may have taken up another clipboard's Wayland display since the observer started.
        #[cfg(target_os = "linux")]
        if self.reads_wayland() {
            return None;
        }
        let client = self.receipt_tracker.as_ref()?;
        let receipt = client.snapshot()?;
        Some(X11Offer { client: Arc::clone(client), receipt })
    }

    #[cfg(target_os = "linux")]
    fn wayland_clipboard(&mut self) -> Option<Arc<WaylandClipboard>> {
        if let Some(wl) = &self.wayland {
            if wl.is_running() {
                return Some(Arc::clone(wl));
            }
            self.wayland = None;
        }
        let mut slot = WAYLAND_DISPLAY.lock().unwrap_or_else(PoisonError::into_inner);
        let wl = slot.as_ref().and_then(Weak::upgrade)?;
        if !wl.is_running() {
            *slot = None;
            *ATTACHED_WAYLAND_CLIENT.lock().unwrap_or_else(PoisonError::into_inner) = None;
            return None;
        }
        self.wayland = Some(Arc::clone(&wl));
        self.receipt_tracker = None;
        Some(wl)
    }

    /// Checks whether reads use Wayland without waiting for an attach or owning the client.
    #[cfg(target_os = "linux")]
    fn reads_wayland(&self) -> bool {
        if self.on_wayland || self.wayland.is_some() {
            return true;
        }
        ATTACHED_WAYLAND_CLIENT.lock().unwrap_or_else(PoisonError::into_inner).as_ref().is_some_and(|client| client.strong_count() > 0)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn wayland_client(&mut self) -> Option<Arc<WaylandClipboard>> {
        self.wayland_clipboard()
    }

    #[cfg(target_os = "linux")]
    pub(in crate::clipboard) fn capture_wayland_offer(&self) -> Option<WaylandOffer> {
        let client = self.wayland.as_ref().or(self.offer_client.as_ref())?;
        let receipt = client.snapshot_offer()?;
        Some(WaylandOffer { client: Arc::clone(client), receipt })
    }

    #[cfg(target_os = "linux")]
    pub(super) fn attach_wayland_client(&mut self, wl: Arc<WaylandClipboard>) {
        self.on_wayland = true;
        self.offer_client = None;
        self.receipt_tracker = None;
        self.wayland = Some(wl);
    }

    /// Nothing this process wrote is on offer any more.
    pub(super) fn forget(&mut self) {
        set_mark(Mark::Nothing);
    }

    /// The connection, opened again after a failure, or after a `TARGETS` request on it was lost,
    /// only once its wait is over: the paste probe ([`probe_formats`]) waits the growing wait, a
    /// Copy or Paste a second at most.
    fn targets_for(&mut self, asker: Asker) -> Option<&x11::Targets> {
        x11::reopened(&mut self.x11, asker, Instant::now, x11::Targets::connect)
    }

    #[cfg(test)]
    fn targets(&mut self) -> Option<&x11::Targets> {
        self.targets_for(Asker::User)
    }
}

#[cfg(target_os = "linux")]
pub(in crate::clipboard) struct WaylandOffer {
    client: Arc<WaylandClipboard>,
    receipt: OfferReceipt,
}

#[cfg(target_os = "linux")]
impl WaylandOffer {
    pub(in crate::clipboard) fn read_files(&self, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        self.read_current(|end| self.read_files_until(limit, end))
    }

    pub(in crate::clipboard) fn read_paste(&self, text_limit: u64, file_limit: usize) -> Result<SystemPaste, ClipboardError> {
        self.read_current(|end| {
            let text = captured_wayland_text(text_limit, |mime| self.read(mime, text_limit, end))?;
            // An empty document is no artwork, so the files are read instead.
            let svg = self.read(SVG, text_limit, end)?.filter(|svg| !svg.is_empty());
            let files = if svg.is_none() { self.read_files_until(file_limit, end)? } else { None };
            Ok(SystemPaste { svg, text, files })
        })
    }

    /// Runs `read` with one deadline for all its transfers, then checks the receipt again: the selection can change
    /// during the last transfer or the file checks after it.
    fn read_current<T>(&self, read: impl FnOnce(Instant) -> Result<T, ClipboardError>) -> Result<T, ClipboardError> {
        let result = read(Instant::now() + x11::PIECES_WAIT);
        // The read may have used up its own deadline.
        match self.client.validate_offer(&self.receipt, Instant::now() + x11::SYNC_PIECES_WAIT) {
            Ok(true) => result,
            Ok(false) => Err(ClipboardError::Changed),
            Err(error) => result.and(Err(wayland_read_error(error, 0))),
        }
    }

    fn read(&self, mime: &str, cap: u64, end: Instant) -> Result<Option<Vec<u8>>, ClipboardError> {
        match self.client.read_offer(&self.receipt, mime, cap, end).map_err(|error| wayland_read_error(error, cap))? {
            OfferRead::Changed => Err(ClipboardError::Changed),
            OfferRead::Current(bytes) => Ok(bytes),
        }
    }

    fn read_files_until(&self, limit: usize, end: Instant) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        let files = unix_copied_files(
            &mut (),
            limit,
            |_| self.read(URI_LIST, file_list_bytes(limit), end),
            |_| self.read(GNOME_COPIED_FILES, file_list_bytes(limit), end),
            |_| {
                let key = self.read(PORTAL_FILE_TRANSFER, MAX_PORTAL_KEY_BYTES, end)?.as_deref().and_then(parse_portal_key);
                key.map(|key| portal_retrieve_files(&key, limit)).transpose()
            },
        )?;
        bounded_files(files, limit)
    }
}

pub(in crate::clipboard) struct X11Offer {
    client: Arc<x11_receipt::ReceiptTracker>,
    receipt: x11_receipt::Receipt,
}

pub(in crate::clipboard) fn read_x11_files(state: &mut State, offer: &X11Offer, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
    with_x11_offer(state, offer, |state| {
        let (formats, cut) = x11_formats(state)?;
        x11_files(state, &formats, cut, limit)
    })
}

pub(in crate::clipboard) fn read_x11_paste(
    state: &mut State,
    offer: &X11Offer,
    text_limit: u64,
    file_limit: usize,
) -> Result<SystemPaste, ClipboardError> {
    with_x11_offer(state, offer, |state| {
        let (formats, cut) = x11_formats(state)?;
        let text = x11_text(state, &formats, cut, &["UTF8_STRING", UTF8_TEXT, "text/plain", "STRING"], text_limit)?;
        // An empty document is no artwork, so the files are read instead.
        let svg = read_x11_format(state, &formats, cut, SVG, text_limit)?.filter(|svg| !svg.is_empty());
        let files = if svg.is_none() { x11_files(state, &formats, cut, file_limit)? } else { None };
        Ok(SystemPaste { svg, text, files })
    })
}

fn with_x11_offer<T>(state: &mut State, offer: &X11Offer, read: impl FnOnce(&mut State) -> Result<T, ClipboardError>) -> Result<T, ClipboardError> {
    // Another clipboard can attach the app's display before the read or during it.
    #[cfg(target_os = "linux")]
    if state.reads_wayland() {
        return Err(ClipboardError::Changed);
    }
    let result = read_x11_until(state, Instant::now() + x11::PIECES_WAIT, |end| offer.client.validate(&offer.receipt, end), read);
    #[cfg(target_os = "linux")]
    if state.reads_wayland() {
        return Err(ClipboardError::Changed);
    }
    result
}

/// Runs `read` with the deadline `end` between two checks that the offer is still `current`, each given the time it
/// must answer by.
fn read_x11_until<T>(
    state: &mut State,
    end: Instant,
    current: impl Fn(Instant) -> Result<bool, ClipboardError>,
    read: impl FnOnce(&mut State) -> Result<T, ClipboardError>,
) -> Result<T, ClipboardError> {
    if !current(end)? {
        return Err(ClipboardError::Changed);
    }
    let previous = state.read_end.replace(end);
    let result = read(state);
    state.read_end = previous;
    // The read may have used up `end`, and a check given no time fails for an unchanged offer too.
    match current(Instant::now() + x11::SYNC_PIECES_WAIT) {
        Ok(true) => result,
        Ok(false) => Err(ClipboardError::Changed),
        Err(error) => result.and(Err(error)),
    }
}

/// The formats of a captured offer and whether the list was cut, or [`ClipboardError::TimedOut`] when the owner didn't
/// answer: the paste would look empty instead.
fn x11_formats(state: &mut State) -> Result<(Vec<String>, bool), ClipboardError> {
    state.ask_targets().ok_or(ClipboardError::TimedOut)
}

/// Returns the bytes for `mime`, or `None` if the owner refuses it or a complete list omits it.
/// An unanswered request returns [`ClipboardError::TimedOut`] unless a cut list omits `mime`
/// and the read is still before its deadline. In that case, it returns `None`.
fn read_x11_format(state: &mut State, formats: &[String], cut: bool, mime: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let Some(target) = x11_target(formats, cut, mime) else { return Ok(None) };
    match state.ask_content(target, limit)? {
        x11::Content::Lost if cut && offered_name(formats, mime).is_none() && Instant::now() < state.read_deadline() => Ok(None),
        x11::Content::Lost => Err(ClipboardError::TimedOut),
        content => Ok(content.bytes()),
    }
}

/// The text of an X11 offer, from the first name in `order` that gives text. `STRING` is Latin-1; the others are read as
/// UTF-8.
fn x11_text(state: &mut State, formats: &[String], cut: bool, order: &[&str], limit: u64) -> Result<Option<String>, ClipboardError> {
    for &mime in order {
        if let Some(bytes) = read_x11_format(state, formats, cut, mime, limit)?
            && let Some(text) = decode_clipboard_text(bytes, mime == "STRING", limit)?
        {
            return Ok(Some(text));
        }
    }
    Ok(None)
}

/// The text of an X11 owner by a name it lists, and `None` where arboard reads it: when `UTF8_STRING` is listed, and when
/// no listed name gives text but the list is cut or has `TEXT`, whose encoding the owner picks. arboard requests
/// `UTF8_STRING` first, whatever the owner lists, and fails when the owner answers with another type instead of
/// refusing, as `xclip` does. It also reads the text when the read's time is over before any name is requested, since it
/// waits on its own.
pub(super) fn read_x11_text(state: &mut State, limit: u64, offered: &mut Option<Offered>) -> Option<Result<Option<String>, ClipboardError>> {
    let (formats, whole) = state.x11_list(offered)?;
    if formats.iter().any(|name| name == "UTF8_STRING") || state.is_read_over() {
        return None;
    }
    match state.read_as_text(|state| x11_text(state, formats, false, &["UTF8_STRING", UTF8_TEXT, "STRING", "text/plain"], limit)) {
        Ok(None) if !whole || offered_name(formats, "TEXT").is_some() => None,
        text => Some(text),
    }
}

/// The HTML of an X11 owner by a name it lists, and `None` where arboard, which requests only `text/html`, reads it: when
/// that name is listed, when no listed name gives HTML but the list is cut, and when the read's time is over before any
/// name is requested.
pub(super) fn read_x11_html(state: &mut State, limit: u64, offered: &mut Option<Offered>) -> Option<Result<Option<String>, ClipboardError>> {
    let (formats, whole) = state.x11_list(offered)?;
    if formats.iter().any(|name| name == HTML) || state.is_read_over() {
        return None;
    }
    match state.read_as_text(|state| x11_text(state, formats, false, &HTML_ALIASES, limit)) {
        Ok(None) if !whole => None,
        html => Some(html),
    }
}

/// Whether an X11 owner lists its formats without PNG, the only bitmap arboard requests.
pub(super) fn x11_lacks_image(state: &mut State, offered: &mut Option<Offered>) -> bool {
    state.x11_list(offered).is_some_and(|(formats, whole)| whole && offered_name(formats, PNG).is_none())
}

fn x11_files(state: &mut State, formats: &[String], cut: bool, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
    let read = |state: &mut State, mime| read_x11_format(state, formats, cut, mime, file_list_bytes(limit));
    let files = unix_copied_files(state, limit, |state| read(state, URI_LIST), |state| read(state, GNOME_COPIED_FILES), |_| Ok(None))?;
    bounded_files(files, limit)
}

fn bounded_files(files: Option<Vec<PathBuf>>, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
    if files.as_ref().is_some_and(|paths| paths.len() > limit) {
        return Err(ClipboardError::TooManyFiles { limit });
    }
    Ok(files)
}

/// The text of a captured Wayland offer, from the first of [`TEXT_ALIASES`] that decodes. Sources send UTF-8 under
/// `STRING` too, so it is read as Latin-1, ICCCM's encoding for it, only when it isn't UTF-8. When no name decodes, the
/// first one that was offered is read as the ordinary read does, with replacement characters.
#[cfg(target_os = "linux")]
fn captured_wayland_text(
    limit: u64,
    mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>, ClipboardError>,
) -> Result<Option<String>, ClipboardError> {
    let mut undecoded = None;
    for mime in TEXT_ALIASES {
        let Some(bytes) = read(mime)? else { continue };
        let utf8 = std::str::from_utf8(&bytes).is_ok();
        if utf8 || mime == "STRING" {
            return decode_clipboard_text(bytes, !utf8, limit);
        }
        undecoded.get_or_insert(bytes);
    }
    undecoded.map_or(Ok(None), |bytes| decode_clipboard_text(String::from_utf8_lossy(&bytes).into_owned().into_bytes(), false, limit))
}

fn decode_clipboard_text(bytes: Vec<u8>, latin1: bool, limit: u64) -> Result<Option<String>, ClipboardError> {
    let text = if latin1 {
        bytes.into_iter().map(char::from).collect()
    } else {
        let Ok(text) = String::from_utf8(bytes) else { return Ok(None) };
        text
    };
    if text.len() as u64 > limit {
        return Err(ClipboardError::TooLarge { limit });
    }
    Ok(Some(text))
}

#[cfg(test)]
#[test]
fn captured_text_rejects_invalid_utf8_and_counts_decoded_latin1_bytes() {
    assert!(decode_clipboard_text(vec![0xff], false, 1).unwrap().is_none());
    assert_eq!(decode_clipboard_text(vec![0xe9], true, 2).unwrap().as_deref(), Some("é"));
    assert!(matches!(decode_clipboard_text(vec![0xe9], true, 1), Err(ClipboardError::TooLarge { limit: 1 })));
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn captured_wayland_text_reads_latin1_strings_and_replaces_what_does_not_decode() {
    let text = |offered: &[(&str, &[u8])], limit| {
        captured_wayland_text(limit, |mime| Ok(offered.iter().find(|(name, _)| *name == mime).map(|(_, bytes)| bytes.to_vec())))
    };
    let some = |text: &str| Ok(Some(text.to_owned()));
    assert_eq!(text(&[("STRING", b"caf\xe9")], 64), some("café"), "ICCCM's STRING is Latin-1");
    assert_eq!(text(&[("STRING", "café".as_bytes())], 64), some("café"), "a source that sends UTF-8 under STRING");
    assert_eq!(text(&[("text/plain", b"caf\xe9"), ("STRING", b"caf\xe9")], 64), some("café"), "a later name that decodes comes first");
    assert_eq!(text(&[("text/plain", b"caf\xe9")], 64), some("caf\u{fffd}"));
    assert_eq!(text(&[("TEXT", b"\xe9")], 2), Err(ClipboardError::TooLarge { limit: 2 }), "the limit holds after replacement");
    assert_eq!(text(&[], 64), Ok(None));
}

/// Whether the target or MIME names in `offered` contain a format that can be read as `mime`.
/// Text includes the X11 text targets; a bitmap is `image/png`, plus `image/bmp` or `image/x-bmp`
/// when `data_device` is true (the native `wl_data_device` reader; X11 and `data-control` via
/// arboard read `image/png` only).
pub(super) fn offered_has(offered: &[String], mime: &str, data_device: bool) -> bool {
    let any = |names: &[&str]| offered.iter().any(|offer| names.iter().any(|name| offer.eq_ignore_ascii_case(name)));
    match mime {
        TEXT => any(&["text/plain", UTF8_TEXT, "UTF8_STRING", "STRING", "TEXT"]),
        HTML => any(&HTML_ALIASES),
        RTF => rtf_target(offered).is_some(),
        MATHML => any(&[MATHML]),
        SVG => any(&[SVG]),
        PDF => any(&[PDF]),
        EMF => any(&[EMF]),
        EPS => any(&[EPS]),
        BITMAP | RGBA8 if data_device => any(&[PNG, BMP_ALIASES[0], BMP_ALIASES[1]]),
        BITMAP | RGBA8 | PNG => any(&[PNG]),
        // GNOME Files' own list and Flatpak FileTransfer portal keys read as copied files too.
        URI_LIST => any(&[URI_LIST, GNOME_COPIED_FILES, PORTAL_FILE_TRANSFER]),
        // An app type goes under its MIME type.
        mime => is_app_type(mime) && any(&[mime]),
    }
}

/// The target that carries RTF among `offered`.
pub(super) fn rtf_target(offered: &[String]) -> Option<&'static str> {
    RTF_MIMES.into_iter().find(|mime| offered.iter().any(|offer| offer == mime))
}

/// Whether a read of `len` bytes with `remaining` left under `cap` is complete.
pub(super) fn complete(len: usize, remaining: usize, cap: usize) -> bool {
    remaining == 0 && len <= cap
}

/// What one piece of an X11 transfer sent in pieces (INCR) does to the bytes read so far.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Piece {
    /// The piece was added; the next one follows.
    More,
    /// An empty piece: the transfer is whole.
    Done,
    /// The piece, with the `remaining` bytes not yet read from it, would pass the cap.
    TooLarge,
}

/// Adds `piece`, with `remaining` bytes of it left unread, to `out`, which may hold at most `cap`
/// bytes in all.
pub(super) fn add_piece(out: &mut Vec<u8>, piece: &[u8], remaining: usize, cap: usize) -> Piece {
    if piece.is_empty() && remaining == 0 {
        return Piece::Done;
    }
    if out.len().saturating_add(piece.len()).saturating_add(remaining) > cap {
        return Piece::TooLarge;
    }
    out.extend_from_slice(piece);
    Piece::More
}

enum WaylandBackend {
    DataControl,
    #[cfg(target_os = "linux")]
    DataDevice(Arc<WaylandClipboard>),
}

impl WaylandBackend {
    fn is_data_device(&self) -> bool {
        #[cfg(target_os = "linux")]
        return matches!(self, Self::DataDevice(_));
        #[cfg(not(target_os = "linux"))]
        false
    }
}

pub(in crate::clipboard) struct Offered {
    pub(super) formats: Vec<String>,
    pub(super) data_device: bool,
    pub(super) wayland: bool,
    /// Whether `formats` is known to be the whole offer; `false` for a list cut at [`MAX_TYPES`] and for an
    /// X11 owner that gave none.
    pub(super) whole: bool,
}

/// Whether a read of text or HTML (`mime`) may give it though `offered` does not list it: the list may lack it, or
/// the read is of text on Wayland's data control, where arboard takes any type [`is_text`] names.
pub(super) fn may_hold_unlisted(offered: &Offered, mime: &str) -> bool {
    !offered.whole || (mime == TEXT && offered.wayland && !offered.data_device && offered.formats.iter().any(|name| is_text(name)))
}

/// Whether the compositor has data control, from the `error` that answered a request for the clipboard's types; `None`
/// when the error does not tell.
fn has_data_control(error: &paste::Error) -> Option<bool> {
    match error {
        // Nothing is copied.
        paste::Error::NoSeats | paste::Error::ClipboardEmpty | paste::Error::NoMimeType => Some(true),
        paste::Error::MissingProtocol { .. } | paste::Error::PrimarySelectionUnsupported => Some(false),
        _ => None,
    }
}

/// The types on offer through data control, where the question to the compositor ends at `end` ([`State::question_wait`]).
/// `None` without data control or an answer. A question not asked because `end` has passed is no failed one for
/// [`DataControlRetry`].
fn data_control_types(state: &mut State, asker: Asker, end: Option<Instant>) -> Option<Vec<String>> {
    std::env::var_os("WAYLAND_DISPLAY")?;
    if state.data_control == Some(false) {
        return None;
    }
    let wait = state.question_wait(end)?;
    let ask = || match questions::ask(wait, || get_mime_types_ordered(ClipboardType::Regular, Seat::Unspecified)) {
        Some(answer) => answer.map_err(TypesError::Failed),
        None => Err(TypesError::Silent),
    };
    match state.data_control_retry.ask(asker, Instant::now, ask)? {
        Ok(types) => {
            state.data_control = Some(true);
            Some(limit_types(types))
        }
        Err(error) => match error.has_data_control() {
            Some(true) => {
                state.data_control = Some(true);
                Some(Vec::new())
            }
            Some(false) => {
                log::debug!("no Wayland data control for the clipboard, falling back: {error}");
                state.data_control = Some(false);
                None
            }
            None => {
                log::debug!("Wayland data control probe failed transiently, falling back: {error}");
                None
            }
        },
    }
}

fn resolve_wayland(state: &mut State) -> Option<(WaylandBackend, Vec<String>)> {
    resolve_wayland_for(state, Asker::User)
}

/// [`resolve_wayland`], where the paste probe asks for data control only once its wait is over ([`DataControlRetry`]).
fn resolve_wayland_for(state: &mut State, asker: Asker) -> Option<(WaylandBackend, Vec<String>)> {
    resolve_wayland_until(state, asker, None)
}

/// [`resolve_wayland`] for the content of a type that is read by [`State::read_deadline`]: the question ends with the
/// read, and nothing is asked once it is over. Text, HTML and bitmaps do not use it, as arboard reads them from data
/// control with a time limit of their own.
fn resolve_wayland_in_read(state: &mut State) -> Option<(WaylandBackend, Vec<String>)> {
    let end = state.read_end;
    state.question_wait(end)?;
    resolve_wayland_until(state, Asker::User, end)
}

/// [`resolve_wayland_for`], where the questions to the compositor and to the attached display end at `end`.
fn resolve_wayland_until(state: &mut State, asker: Asker, end: Option<Instant>) -> Option<(WaylandBackend, Vec<String>)> {
    if let Some(types) = data_control_types(state, asker, end) {
        return Some((WaylandBackend::DataControl, types));
    }
    #[cfg(target_os = "linux")]
    if let Some(wl) = state.wayland_clipboard() {
        return match end.map_or_else(|| wl.formats(), |end| wl.formats_until(end)) {
            Ok(types) => Some((WaylandBackend::DataDevice(wl), limit_types(types))),
            Err(error) => {
                log::debug!("Wayland wl_data_device formats failed: {error}");
                None
            }
        };
    }
    None
}

/// Whether the compositor owes the answer to an earlier question ([`questions::silent`]), unless it is known to have no
/// data control: arboard's open handle is then X11's. Waits for a question another thread asks now as long as for one of
/// its own in a read that ends at `end`.
pub(super) fn compositor_silent(state: &State, end: Option<Instant>) -> bool {
    state.data_control != Some(false) && questions::silent(state.question_wait(end).unwrap_or_default())
}

/// Whether a read that ends at `end` is over while a display is attached, so no other clipboard answers in its place.
#[cfg(target_os = "linux")]
fn attached_read_over(state: &mut State, end: Option<Instant>) -> bool {
    state.question_wait(end).is_none() && state.wayland_clipboard().is_some()
}

/// Whether a deferred read is over while a display is attached and data control is not known to be the clipboard. The
/// attached display was then not asked, or did not answer, so what it has is not known.
pub(super) fn attached_read_ran_out(state: &mut State) -> bool {
    #[cfg(target_os = "linux")]
    {
        let end = state.read_end.filter(|_| state.deferred);
        state.data_control != Some(true) && attached_read_over(state, end)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = state;
        false
    }
}

/// Whether reads use the attached display. In a read that is over they do whenever there is one, without a question.
pub(super) fn uses_data_device(state: &mut State) -> bool {
    #[cfg(target_os = "linux")]
    {
        let end = state.read_end;
        matches!(resolve_wayland_until(state, Asker::User, end), Some((WaylandBackend::DataDevice(_), _))) || attached_read_over(state, end)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = state;
        false
    }
}

/// The Wayland offer's MIME types, best first; `None` outside Wayland or without a data-control
/// or `wl_data_device` backend, where X11 answers.
fn wayland_types(state: &mut State) -> Option<Vec<String>> {
    resolve_wayland_in_read(state).map(|(_, types)| types)
}

/// The first [`MAX_TYPES`] of a Wayland offer's `types`, followed by the file-list and owner
/// types ([`URI_LIST`], [`GNOME_COPIED_FILES`], [`PORTAL_FILE_TRANSFER`], [`OWNER_MIME`]) and the
/// registered app types ([`ClipFormat::register`]), in any letter case, that the offer lists after
/// them, deduplicated case-insensitively: every file-list and owner type, and at most [`MAX_TYPES`] app types, so
/// app types can't crowd out the others.
pub(super) fn limit_types(mut types: Vec<String>) -> Vec<String> {
    let mut later: Vec<String> = Vec::new();
    let mut apps = 0;
    for name in types.iter().skip(MAX_TYPES) {
        let reserved = RESERVED_MIMES.iter().any(|mime| name.eq_ignore_ascii_case(mime));
        let app = !reserved && apps < MAX_TYPES && ClipFormat::named(name).is_some();
        if (reserved || app) && !later.iter().any(|seen| seen.eq_ignore_ascii_case(name)) {
            apps += usize::from(app);
            later.push(name.clone());
        }
    }
    types.truncate(MAX_TYPES);
    types.extend(later);
    types
}

/// Read a payload and marker from one Wayland offer or one X11 MULTIPLE request.
pub(super) fn read_marked(state: &mut State, mime: &str, marker: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    #[cfg(target_os = "linux")]
    {
        let data_control = wayland && state.data_control != Some(false);
        let native = if data_control { None } else { state.wayland_clipboard() };
        if data_control || native.is_some() {
            state.begin_read();
            let end = state.read_deadline();
            let read = if let Some(wl) = native {
                wl.read_marked(mime, marker, limit, end)
            } else {
                craft_wayland::clipboard::read_data_control_marked(mime, marker, limit, end)
            };
            state.end_read();
            // An offer invalidated before receive cannot authorize a data-control read.
            return match read {
                Ok(bytes) => Ok(bytes),
                Err(WaylandReadError::Failed(reason)) if data_control => {
                    log::debug!("Wayland marked clipboard read unavailable: {reason}");
                    Ok(None)
                }
                Err(error) => Err(wayland_read_error(error, limit)),
            };
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = state;
    if wayland {
        return Ok(None);
    }
    x11::read_marked(mime, marker, limit, Instant::now() + x11::ANSWER_WAIT)
}

/// Why [`data_control_pipe`] gave no pipe.
#[derive(Debug, PartialEq, Eq)]
enum NoPipe {
    /// The compositor has no seat, so it has no clipboard. arboard uses X11 then.
    NoSeats,
    /// The type is not on offer.
    NotOffered,
    /// The time of the read was over before the question.
    OutOfTime,
    /// [`ClipboardError::Unavailable`] when the compositor does not answer.
    Failed(ClipboardError),
}

/// The pipe that the owner of the data-control offer sends `mime` on. The question waits for `wait`, which is
/// [`State::question_wait`].
fn data_control_pipe(mime: &str, wait: Option<Duration>) -> Result<impl std::os::fd::AsFd + use<>, NoPipe> {
    let answer = match wait {
        Some(wait) => {
            let mime = mime.to_owned();
            questions::ask(wait, move || get_contents(ClipboardType::Regular, Seat::Unspecified, paste::MimeType::Specific(&mime)))
        }
        // An earlier question can have used up the time without an answer.
        None if questions::unanswered() => None,
        None => return Err(NoPipe::OutOfTime),
    };
    match answer {
        Some(Ok((pipe, _))) => Ok(pipe),
        Some(Err(paste::Error::NoSeats)) => Err(NoPipe::NoSeats),
        Some(Err(paste::Error::ClipboardEmpty | paste::Error::NoMimeType)) => Err(NoPipe::NotOffered),
        Some(Err(error)) => Err(NoPipe::Failed(ClipboardError::Other(error.to_string()))),
        None => {
            log::debug!("no clipboard data: {NO_ANSWER}");
            Err(NoPipe::Failed(ClipboardError::Unavailable))
        }
    }
}

/// One Wayland MIME type's bytes, at most `limit` of them, read by [`State::read_deadline`]; `Ok(None)` once that has
/// passed, as on X11. A question the compositor leaves without an answer ends then too, or after its own wait when that
/// is shorter.
fn wayland_read(state: &mut State, mime: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let end = state.read_deadline();
    if Instant::now() >= end {
        return Ok(None);
    }
    #[cfg(target_os = "linux")]
    if data_control_types(state, Asker::User, Some(end)).is_none()
        && let Some(wl) = state.wayland_clipboard()
    {
        return wl.read(mime, limit, end).map_err(|error| wayland_read_error(error, limit));
    }
    match data_control_pipe(mime, state.question_wait(Some(end))) {
        Ok(pipe) => data_control_bytes(pipe, limit, end, READ_STALL_TIMEOUT),
        Err(NoPipe::NoSeats | NoPipe::NotOffered | NoPipe::OutOfTime) => Ok(None),
        Err(NoPipe::Failed(error)) => Err(error),
    }
}

/// The bytes a data-control owner sends on `pipe`, at most `limit` of them, read with the `wl_data_device` reader's
/// loop; `Ok(None)` when it stops sending for `stall` or has not closed the pipe by `end`, so an unfinished transfer
/// reads as absent, as on X11.
pub(super) fn data_control_bytes(
    pipe: impl std::os::fd::AsFd,
    limit: u64,
    end: Instant,
    stall: std::time::Duration,
) -> Result<Option<Vec<u8>>, ClipboardError> {
    let bytes = read_pipe(pipe, limit, end, stall).map_err(|error| wayland_read_error(error, limit))?;
    if bytes.is_none() {
        log::debug!("the Wayland data-control owner did not finish sending the clipboard's data");
    }
    Ok(bytes)
}

fn wayland_read_error(error: WaylandReadError, limit: u64) -> ClipboardError {
    match error {
        WaylandReadError::TooLarge => ClipboardError::TooLarge { limit },
        WaylandReadError::TimedOut => ClipboardError::TimedOut,
        WaylandReadError::Failed(reason) => ClipboardError::Other(reason),
    }
}

/// `pixels` as PNG bytes for a native clipboard offer.
fn encode_png(pixels: &ClipboardImage) -> Result<Vec<u8>, ClipboardError> {
    let mut png = Vec::new();
    craft_png::write_8bit(&mut png, pixels.width, pixels.height, craft_png::Layout::Rgba, &pixels.rgba).map_err(|error| match error {
        craft_png::EncodeError::Dimensions(..) | craft_png::EncodeError::SampleLength { .. } => ClipboardError::BadImage,
        craft_png::EncodeError::Png(error) => ClipboardError::Other(error.to_string()),
    })?;
    Ok(png)
}

/// A Wayland offer's MIME types, or an X11 offer's targets, with their bytes, in the order offered.
pub(super) type UnixOffer<'a> = Vec<(&'a str, Vec<u8>)>;

/// The MIME type (X11 target) the bytes of `mime`, one of the write's byte types or an app type, go under on Wayland
/// and X11. Text goes under every plain-text name ([`TEXT_ALIASES`], on X11 [`X11_TEXT_ALIASES`]), this one first.
fn unix_name(mime: &str) -> Option<&str> {
    match mime {
        TEXT => Some(UTF8_TEXT),
        HTML | RTF | MATHML | SVG | PDF => Some(mime),
        mime if is_app_type(mime) => Some(mime),
        _ => None,
    }
}

/// The bytes the part of `mime` goes under on Wayland and X11: text, HTML and MathML as UTF-8, where they go under
/// UTF-8 names (bytes that aren't UTF-8 become replacement characters, as on macOS and Windows), and the rest as given.
fn unix_bytes<'a>(mime: &str, data: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
    match mime {
        TEXT | HTML | MATHML => match String::from_utf8_lossy(data) {
            std::borrow::Cow::Borrowed(text) => std::borrow::Cow::Borrowed(text.as_bytes()),
            std::borrow::Cow::Owned(text) => std::borrow::Cow::Owned(text.into_bytes()),
        },
        _ => std::borrow::Cow::Borrowed(data),
    }
}

/// The MIME types (X11 targets) and bytes of one part of a write on Wayland and X11. A bitmap's PNG is the caller's
/// when it is the bitmap's PNG ([`given_png`](super::Picture::given_png)), else its pixels encoded here, and a failed
/// encoding is the write's error. `files` is the file list's types and bytes, which each protocol prepares its own way.
fn offer_part<'a>(content: &Content<'a>, files: &mut Option<UnixOffer<'static>>) -> Result<UnixOffer<'a>, ClipboardError> {
    Ok(match content {
        Content::Bytes { mime, data } => unix_name(mime).map(|name| (name, unix_bytes(mime, data).into_owned())).into_iter().collect(),
        Content::Picture(picture) => match (picture.given_png(), &picture.pixels) {
            (Some((_, png)), _) => vec![(PNG, png.to_vec())],
            (None, Some((_, pixels))) => vec![(PNG, encode_png(pixels)?)],
            (None, None) => Vec::new(),
        },
        Content::Files(_) => files.take().unwrap_or_default(),
    })
}

/// The plan as one Wayland or X11 offer, and the index of the first flavour it holds; `None` when it holds nothing.
/// Every part goes in the caller's order ([`offer_part`]). The plain-text names (`aliases`) hold the copy's
/// text, or without text the first of the text-like parts the offer holds: HTML, or for a copy without a bitmap RTF
/// or MathML. A copy with none of these offers no plain text. A name already in the offer is not offered again.
fn unix_offer<'a>(
    plan: &Plan<'a>,
    mut files: Option<UnixOffer<'static>>,
    aliases: &[&'static str],
) -> Result<Option<(usize, UnixOffer<'a>)>, ClipboardError> {
    let held = |wanted: &str| plan.parts.iter().find(|part| matches!(part.content, Content::Bytes { mime, .. } if mime == wanted));
    let fallbacks: &[&str] = if plan.has_picture() { &[TEXT, HTML] } else { &[TEXT, HTML, RTF, MATHML] };
    let plain = fallbacks.iter().find_map(|&wanted| held(wanted)).map(|part| part.index);
    let mut offer: UnixOffer<'a> = Vec::new();
    let mut first = None;
    for part in &plan.parts {
        let mut entries = offer_part(&part.content, &mut files)?;
        if Some(part.index) == plain
            && let Some((_, data)) = entries.first().cloned()
        {
            for &alias in aliases {
                if !entries.iter().any(|&(name, _)| name == alias) {
                    entries.push((alias, data.clone()));
                }
            }
        }
        entries.retain(|&(name, _)| !offer.iter().any(|&(offered, _)| offered == name));
        if !entries.is_empty() {
            first.get_or_insert(part.index);
        }
        offer.extend(entries);
    }
    Ok(first.map(|first| (first, offer)))
}

/// The plan as one Wayland offer with the owner marker, and the index of the first flavour written ([`unix_offer`]):
/// the file list goes as `text/uri-list` and as GNOME Files' list.
pub(super) fn wayland_offer<'a>(plan: &Plan<'a>, owner: &[u8]) -> Result<Option<(usize, UnixOffer<'a>)>, ClipboardError> {
    let files = plan.parts.iter().find_map(|part| match &part.content {
        Content::Files(paths) => {
            let list = uri_list(paths, false);
            // GNOME Files' list is the action and the URIs, each on a line of its own, ended by `\n` alone.
            let gnome: String = std::iter::once("copy").chain(list.lines()).collect::<Vec<_>>().join("\n");
            Some(vec![(URI_LIST, list.into_bytes()), (GNOME_COPIED_FILES, gnome.into_bytes())])
        }
        _ => None,
    });
    let Some((first, mut offer)) = unix_offer(plan, files, &TEXT_ALIASES)? else { return Ok(None) };
    offer.push((OWNER_MIME, owner.to_vec()));
    Ok(Some((first, offer)))
}

/// Clears the Wayland `wl_data_device` selection when that backend is active.
pub(super) fn clear_wayland_data_device(state: &mut State) -> Option<Result<(), ClipboardError>> {
    #[cfg(target_os = "linux")]
    if let Some((WaylandBackend::DataDevice(wl), _)) = resolve_wayland(state) {
        return Some(wl.write(Vec::new()).map_err(|error| match error {
            WaylandWriteError::Unavailable => ClipboardError::Unavailable,
            WaylandWriteError::Failed(reason) => ClipboardError::Other(reason),
        }));
    }
    let _ = state;
    None
}

/// Writes `plan` via `data-control` or `wl_data_device` when active.
/// Returns `None` when X11 should handle the write.
pub(super) fn try_wayland_write(state: &mut State, plan: &Plan<'_>, owner: &[u8]) -> Option<Result<usize, ClipboardError>> {
    let backend = resolve_wayland(state)?.0;
    let (first, offer) = match wayland_offer(plan, owner) {
        Ok(Some(offer)) => offer,
        Ok(None) => return Some(Err(ClipboardError::NoFormat)),
        Err(error) => return Some(Err(error)),
    };
    match backend {
        WaylandBackend::DataControl => {
            let items = offer.into_iter().map(|(mime, data)| (mime.to_owned(), data)).collect();
            // Its own connection waits for the compositor without a time limit, and ends once the compositor has the copy,
            // so that a clear or a copy after this one, on another connection, can't arrive before it.
            match state.publish(move || craft_wayland::data_control_copy::publish(items)) {
                Ok(Ok(())) => {}
                Ok(Err(reason)) => return Some(Err(ClipboardError::Other(reason))),
                Err(error) => return Some(Err(error)),
            }
        }
        #[cfg(target_os = "linux")]
        WaylandBackend::DataDevice(wl) => {
            let items: Vec<(String, Vec<u8>)> = offer.into_iter().map(|(mime, data)| (mime.to_owned(), data)).collect();
            if let Err(error) = wl.write(items) {
                return Some(Err(match error {
                    WaylandWriteError::Unavailable => ClipboardError::Unavailable,
                    WaylandWriteError::Failed(reason) => ClipboardError::Other(reason),
                }));
            }
        }
    }
    state.forget();
    Some(Ok(first))
}

/// The plan as one X11 offer ([`unix_offer`]), the index of the first flavour it holds, and the file list's paths
/// as it holds them, so the offer and the fingerprint that tells our copy later hold the same ones. X11 serves the
/// paths resolved (`canonicalize`), and leaves out one that no longer resolves.
pub(super) fn x11_offer<'a>(plan: &Plan<'a>) -> Result<(usize, UnixOffer<'a>, Option<Vec<PathBuf>>), ClipboardError> {
    let published_files = plan
        .parts
        .iter()
        .find_map(|part| match &part.content {
            Content::Files(paths) => Some(paths.iter().filter_map(|path| path.canonicalize().ok()).collect::<Vec<_>>()),
            _ => None,
        })
        .filter(|paths| !paths.is_empty());
    let files = published_files.as_ref().map(|paths| vec![(URI_LIST, x11_write::serialize(paths))]);
    let (first, offer) = unix_offer(plan, files, &X11_TEXT_ALIASES)?.ok_or(ClipboardError::NoFormat)?;
    Ok((first, offer, published_files))
}

/// Publishes every part of `plan` as the X11 CLIPBOARD selection's native offer ([`x11_offer`]).
pub(super) fn write_x11(state: &mut State, plan: &Plan<'_>) -> Result<usize, ClipboardError> {
    let (first, offer, published_files) = x11_offer(plan)?;
    x11_write::NativeOffer::publish(offer).ok_or(ClipboardError::Unavailable)?;
    set_mark(X11Content::fingerprints(plan, first, published_files).map_or(Mark::Unmarked, |contents| Mark::Content(Arc::new(contents))));
    if state.comparison.failed() {
        state.comparison = Reopen::new(&X11_COMPARE_LOGGED).named("the X11 connection for clipboard comparison");
    }
    Ok(first)
}

/// Reads plain text directly from `wl_data_device` when that backend is active (`None` otherwise).
pub(super) fn read_wayland_text(state: &mut State, limit: u64) -> Option<Result<Option<String>, ClipboardError>> {
    #[cfg(target_os = "linux")]
    if let Some((WaylandBackend::DataDevice(wl), types)) = resolve_wayland(state) {
        let Some(mime) = TEXT_ALIASES.into_iter().find_map(|alias| offered_name(&types, alias)) else {
            return Some(Ok(None));
        };
        let bytes = match wl.read(mime, limit, state.read_deadline()) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Some(Ok(None)),
            Err(error) => return Some(Err(wayland_read_error(error, limit))),
        };
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
        };
        if text.len() as u64 > limit {
            return Some(Err(ClipboardError::TooLarge { limit }));
        }
        return Some(Ok(Some(text)));
    }
    let _ = (state, limit);
    None
}

/// Reads HTML directly from `wl_data_device` when that backend is active (`None` otherwise).
pub(super) fn read_wayland_html(state: &mut State, limit: u64) -> Option<Result<Option<String>, ClipboardError>> {
    #[cfg(target_os = "linux")]
    if let Some((WaylandBackend::DataDevice(wl), types)) = resolve_wayland(state) {
        let Some(mime) = HTML_ALIASES.into_iter().find_map(|alias| offered_name(&types, alias)) else {
            return Some(Ok(None));
        };
        let bytes = match wl.read(mime, limit, state.read_deadline()) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Some(Ok(None)),
            Err(error) => return Some(Err(wayland_read_error(error, limit))),
        };
        let html = decode_html_bytes(bytes);
        if html.len() as u64 > limit {
            return Some(Err(ClipboardError::TooLarge { limit }));
        }
        return Some(Ok(Some(html)));
    }
    let _ = (state, limit);
    None
}

#[cfg(target_os = "linux")]
pub(super) fn decode_html_bytes(bytes: Vec<u8>) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c)).collect();
        return String::from_utf16_lossy(&units).trim_end_matches('\0').to_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c)).collect();
        return String::from_utf16_lossy(&units).trim_end_matches('\0').to_owned();
    }
    String::from_utf8_lossy(&bytes).trim_end_matches('\0').to_owned()
}

/// Reads a bitmap directly from `wl_data_device` when that backend is active (`None` otherwise). In a deferred read the
/// questions end with the read. Once that is over, [`read_deferred_image`] answers, or this one with
/// [`ClipboardError::TimedOut`] when the attached display may have the bitmap ([`attached_read_ran_out`]).
pub(super) fn read_wayland_image(state: &mut State, limit: u64) -> Option<Result<Option<ClipboardImage>, ClipboardError>> {
    #[cfg(target_os = "linux")]
    let end = state.read_end.filter(|_| state.deferred);
    #[cfg(target_os = "linux")]
    if let Some((WaylandBackend::DataDevice(wl), types)) = resolve_wayland_until(state, Asker::User, end) {
        let (mime, format) = if let Some(name) = offered_name(&types, PNG) {
            (name, image::ImageFormat::Png)
        } else if let Some(name) = BMP_ALIASES.into_iter().find_map(|alias| offered_name(&types, alias)) {
            (name, image::ImageFormat::Bmp)
        } else {
            return Some(Ok(None));
        };
        let bytes = match wl.read(mime, MAX_ENCODED_IMAGE_BYTES, state.read_deadline()) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Some(Ok(None)),
            Err(error) => return Some(Err(wayland_read_error(error, MAX_ENCODED_IMAGE_BYTES))),
        };
        return Some(decode_image_bytes(&bytes, format, limit).map(Some));
    }
    let _ = limit;
    attached_read_ran_out(state).then_some(Err(ClipboardError::TimedOut))
}

/// The bitmap of a data-control offer in a deferred read, from its PNG; `None` where arboard reads it from X11: outside
/// Wayland, once the compositor is known to have no data control, and while it has no seat. arboard's data-control read
/// has no time limit, and one on its worker would leave the worker and the pipe waiting. [`ClipboardError::TimedOut`]
/// when the owner does not finish by [`State::read_deadline`], which the questions to the compositor count toward.
pub(super) fn read_deferred_image(state: &mut State, limit: u64) -> Option<Result<Option<ClipboardImage>, ClipboardError>> {
    std::env::var_os("WAYLAND_DISPLAY")?;
    let end = state.read_deadline();
    if state.data_control.is_none() {
        data_control_types(state, Asker::User, Some(end));
    }
    if state.data_control == Some(false) {
        return None;
    }
    // The PNG is asked for by name, as arboard does: `limit_types` can cut it from the offer's list.
    let pipe = match data_control_pipe(PNG, state.question_wait(Some(end))) {
        Ok(pipe) => pipe,
        Err(NoPipe::NoSeats) => return None,
        Err(NoPipe::NotOffered) => return Some(Ok(None)),
        Err(NoPipe::OutOfTime) => return Some(Err(ClipboardError::TimedOut)),
        Err(NoPipe::Failed(error)) => return Some(Err(error)),
    };
    let bytes = data_control_bytes(pipe, MAX_ENCODED_IMAGE_BYTES, end, state.deferred_image_stall);
    let png = bytes.and_then(|bytes| bytes.ok_or(ClipboardError::TimedOut));
    Some(png.and_then(|png| decode_image_bytes(&png, image::ImageFormat::Png, limit)).map(Some))
}

pub(super) fn decode_image_bytes(bytes: &[u8], format: image::ImageFormat, limit: u64) -> Result<ClipboardImage, ClipboardError> {
    craft_png::check_palette(bytes).map_err(|_| ClipboardError::Undecodable)?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(limit.max(64 * 1024));
    reader.limits(limits);
    let dynamic = reader.decode().map_err(|error| match error {
        image::ImageError::Limits(_) => ClipboardError::TooLarge { limit },
        _ => ClipboardError::Undecodable,
    })?;
    let rgba_bytes = u64::from(dynamic.width())
        .checked_mul(u64::from(dynamic.height()))
        .and_then(|pixels| pixels.checked_mul(4))
        .filter(|&bytes| bytes <= limit && usize::try_from(bytes).is_ok());
    if rgba_bytes.is_none() {
        return Err(ClipboardError::TooLarge { limit });
    }
    let rgba = dynamic.into_rgba8();
    let (width, height) = rgba.dimensions();
    let raw = rgba.into_raw();
    Ok(ClipboardImage { width, height, rgba: raw })
}

pub(super) fn parse_portal_key(bytes: &[u8]) -> Option<String> {
    let key = std::str::from_utf8(bytes).ok()?.trim();
    if key.is_empty() || key.len() > 512 || key.bytes().any(|b| b == 0 || b < 0x20) {
        return None;
    }
    Some(key.to_owned())
}

/// Reads copied file paths from an `application/vnd.portal.filetransfer` offer via XDG FileTransfer portal.
pub(super) fn read_portal_files(state: &mut State, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
    let Some(types) = wayland_types(state) else { return Ok(None) };
    let Some(name) = offered_name(&types, PORTAL_FILE_TRANSFER) else { return Ok(None) };
    let Some(bytes) = wayland_read(state, name, MAX_PORTAL_KEY_BYTES)? else { return Ok(None) };
    let Some(key) = parse_portal_key(&bytes) else { return Ok(None) };
    portal_retrieve_files(&key, limit).map(Some)
}

fn portal_retrieve_files(key: &str, limit: usize) -> Result<Vec<PathBuf>, ClipboardError> {
    use zbus::zvariant::Value;

    let key = key.to_owned();
    let call = async move {
        let conn = zbus::Connection::session().await.map_err(|e| e.to_string())?;
        let options: std::collections::HashMap<&str, Value<'_>> = std::collections::HashMap::new();
        let reply = conn
            .call_method(
                Some("org.freedesktop.portal.Documents"),
                "/org/freedesktop/portal/documents",
                Some("org.freedesktop.portal.FileTransfer"),
                "RetrieveFiles",
                &(key.as_str(), options),
            )
            .await
            .map_err(|e| e.to_string())?;
        let files: Vec<String> = reply.body().deserialize().map_err(|e| e.to_string())?;
        Ok::<Vec<String>, String>(files)
    };
    let timeout = async {
        async_io::Timer::after(std::time::Duration::from_secs(2)).await;
        Err::<Vec<String>, String>("timed out waiting for FileTransfer portal".to_owned())
    };
    let files = async_io::block_on(futures_lite::future::or(call, timeout)).map_err(ClipboardError::Other)?;
    Ok(files.into_iter().take(limit.saturating_add(1)).map(PathBuf::from).collect())
}

pub(super) fn read_offered_with<S>(
    state: &mut S,
    offered: &mut Option<Offered>,
    list: impl FnOnce(&mut S) -> Offered,
    pick: impl FnOnce(&[String]) -> Option<String>,
    read: impl FnOnce(&mut S, bool, &str) -> Result<Option<Vec<u8>>, ClipboardError>,
) -> Result<Option<Vec<u8>>, ClipboardError> {
    let cached = offered.get_or_insert_with(|| list(state));
    let Some(target) = pick(&cached.formats) else {
        return Ok(None);
    };
    read(state, cached.wayland, &target)
}

fn read_offered(
    state: &mut State,
    offered: &mut Option<Offered>,
    limit: u64,
    pick: impl FnOnce(&[String]) -> Option<String>,
) -> Result<Option<Vec<u8>>, ClipboardError> {
    read_offered_with(state, offered, content_offered, pick, |state, wayland, target| {
        #[cfg(test)]
        if let Some(fake) = &state.fake {
            return Ok(fake.payloads.get(target).cloned());
        }
        if wayland { wayland_read(state, target, limit) } else { state.read_content(target, limit) }
    })
}

pub(super) fn rtf(state: &mut State, limit: u64, offered: &mut Option<Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    read_offered(state, offered, limit, |formats| rtf_target(formats).map(str::to_owned))
}

/// The name in `offered` that matches `mime` in any letter case, as [`offered_has`] matches it,
/// spelled as the source offers it. A name spelled exactly as `mime` wins, so a type read by the
/// name the offer lists is that one even when another spelling of it comes first.
pub(super) fn offered_name<'a>(offered: &'a [String], mime: &str) -> Option<&'a str> {
    offered.iter().find(|offer| *offer == mime).or_else(|| offered.iter().find(|offer| offer.eq_ignore_ascii_case(mime))).map(String::as_str)
}

/// The X11 target a list of copied files or an app type is read by: the name `offered` lists for `mime`, or
/// `mime` itself when `cut` is true: the owner's `TARGETS` reply held more atoms than were read.
pub(super) fn x11_target<'a>(offered: &'a [String], cut: bool, mime: &'a str) -> Option<&'a str> {
    offered_name(offered, mime).or_else(|| cut.then_some(mime))
}

/// Whether X11 requests `mime` even when the owner's `TARGETS` reply was longer than the part read ([`x11_target`]):
/// a list of copied files ([`file_list`]) or an app type ([`app`]). [`holds_encoded`] answers for these types as their
/// reads find them, so a check and a read agree.
fn read_past_cut(mime: &str) -> bool {
    mime == URI_LIST || is_app_type(mime)
}

/// Whether an X11 offer may hold `mime`, a type [`read_past_cut`] names, as its read finds it: [`x11_target`] gives a
/// target for it, or for a list of copied files one for `text/uri-list` or GNOME Files' list.
pub(super) fn x11_may_hold(offered: &[String], cut: bool, mime: &str) -> bool {
    let held = |name: &str| x11_target(offered, cut, name).is_some();
    if mime == URI_LIST { held(URI_LIST) || held(GNOME_COPIED_FILES) } else { held(mime) }
}

/// A list of copied files under `mime`, read as [`encoded`] reads a type. On X11 the type is
/// also requested when the owner's `TARGETS` list is longer than the part that was read; on
/// Wayland [`limit_types`] keeps the file-list types of the whole offer.
pub(super) fn file_list(state: &mut State, mime: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    if let Some(types) = wayland_types(state) {
        return match offered_name(&types, mime).map(str::to_owned) {
            Some(name) => wayland_read(state, &name, limit),
            None => Ok(None),
        };
    }
    let (offered, cut) = state.content_targets();
    match x11_target(&offered, cut, mime) {
        Some(target) => state.read_content(target, limit),
        None => Ok(None),
    }
}

/// The bytes of `mime` on offer, read by the name the source offers it under. On X11 that is the
/// target name; a copy from this process there holds its writer's targets.
pub(super) fn encoded(state: &mut State, mime: &str, limit: u64, offered: &mut Option<Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    read_offered(state, offered, limit, |formats| offered_name(formats, mime).map(str::to_owned))
}

/// The bytes of the app type `mime`, read by the name the source offers it under, as [`encoded`] reads a type. On
/// X11 it is also requested when the owner's `TARGETS` list is longer than the part that was read, as [`file_list`]
/// requests a list; on Wayland [`limit_types`] keeps the registered app types of the whole offer. The owner is asked for
/// its list again only when the read has none yet, or an empty one, which may be one the owner didn't give.
pub(super) fn app(state: &mut State, mime: &str, limit: u64, offered: &mut Option<Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    if wayland_types(state).is_some() {
        return encoded(state, mime, limit, offered);
    }
    let (targets, cut) = match offered {
        Some(list) if !list.wayland && !list.formats.is_empty() => (list.formats.clone(), !list.whole),
        _ => state.content_targets(),
    };
    match x11_target(&targets, cut, mime) {
        Some(target) => state.read_content(target, limit),
        None => Ok(None),
    }
}

/// The Wayland offer of `formats`, which [`limit_types`] cut to [`MAX_TYPES`] or more when the source listed more.
pub(super) fn wayland_offered(formats: Vec<String>, data_device: bool) -> Offered {
    let whole = formats.len() < MAX_TYPES;
    Offered { formats, data_device, wayland: true, whole }
}

fn offered_for(state: &mut State, asker: Asker) -> Offered {
    if let Some((backend, formats)) = resolve_wayland_for(state, asker) {
        return wayland_offered(formats, backend.is_data_device());
    }
    let (formats, whole) = state.targets_for(asker).map(x11::Targets::offered_and_whole).unwrap_or_default();
    Offered { formats, data_device: false, wayland: false, whole }
}

pub(super) fn offered(state: &mut State) -> Offered {
    offered_for(state, Asker::User)
}

/// [`offered`] for a content read: the types are listed within the read's remaining
/// budget, and not at all once its deadline has passed.
pub(super) fn content_offered(state: &mut State) -> Offered {
    #[cfg(test)]
    if let Some(fake) = &state.fake {
        fake.listed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        return Offered { formats: fake.formats.clone(), data_device: false, wayland: false, whole: true };
    }
    if let Some((backend, formats)) = resolve_wayland_in_read(state) {
        return wayland_offered(formats, backend.is_data_device());
    }
    let (formats, cut) = state.content_targets();
    // An empty list may be one the owner didn't give.
    let whole = !cut && !formats.is_empty();
    Offered { formats, data_device: false, wayland: false, whole }
}

/// [`offered`] for the paste probe, which retries a failed X11 or data-control connection after the growing wait.
pub(super) fn probe_offered(state: &mut State) -> Offered {
    offered_for(state, Asker::Probe)
}

pub(super) fn formats(state: &mut State) -> Vec<String> {
    offered_for(state, Asker::User).formats
}

/// `None` for every type but [`URI_LIST`] and app types on X11: [`encoded`] reads only a type that [`formats`]
/// lists, so that list answers for it. A list of copied files or an app type on X11 is looked up as [`file_list`]
/// and [`app`] read it ([`x11_may_hold`]), so one past the targets [`formats`] lists still counts.
pub(super) fn holds_encoded(state: &mut State, mime: &str) -> Option<bool> {
    holds_encoded_for(state, mime, Asker::User)
}

/// [`holds_encoded`] for the paste probe, which retries as [`probe_offered`] does.
pub(super) fn probe_holds_encoded(state: &mut State, mime: &str) -> Option<bool> {
    holds_encoded_for(state, mime, Asker::Probe)
}

fn holds_encoded_for(state: &mut State, mime: &str, asker: Asker) -> Option<bool> {
    if !read_past_cut(mime) || resolve_wayland_for(state, asker).is_some() {
        return None;
    }
    let (offered, cut) = state.targets_for(asker).map(x11::Targets::offered_and_cut).unwrap_or_default();
    Some(x11_may_hold(&offered, cut, mime))
}

pub(super) fn owns(state: &mut State, owner: &[u8]) -> Option<bool> {
    let mark = mark();
    if !matches!(mark, Mark::Content(_))
        && let Some(types) = wayland_types(state)
    {
        if matches!(mark, Mark::Unmarked) {
            return None;
        }
        if !types.iter().any(|mime| mime == OWNER_MIME) {
            return Some(false);
        }
        return match wayland_read(state, OWNER_MIME, owner.len() as u64) {
            Ok(marker) => Some(marker.is_some_and(|marker| marker == owner)),
            // A marker longer than ours is another process's.
            Err(ClipboardError::TooLarge { .. }) => Some(false),
            Err(_) => None,
        };
    }
    match &mark {
        Mark::Nothing => Some(false),
        Mark::Unmarked => None,
        Mark::Content(contents) => Some(contents.iter().all(|content| content.matches(&mut state.comparison))),
    }
}

#[path = "unix_x11_write.rs"]
mod x11_write;

#[path = "unix_x11_wire.rs"]
mod x11_wire;

#[path = "unix_x11_receipt.rs"]
mod x11_receipt;

#[path = "unix_questions.rs"]
mod questions;

/// Linux asks through its own bounded client, so only the tests use the probe there.
#[cfg(any(test, not(target_os = "linux")))]
#[path = "unix_data_control.rs"]
mod data_control;

/// The X11 CLIPBOARD selection: its owner's `TARGETS` on a cached connection, and its content
/// read into a property of a hidden window, neither of which arboard offers.
mod x11 {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    use x11rb::connection::Connection;
    use x11rb::errors::ReplyError;
    use x11rb::protocol::xproto::{
        Atom, AtomEnum, ConnectionExt, CreateWindowAux, EventMask, GetPropertyReply, PropMode, Property, Timestamp, Window, WindowClass,
    };
    use x11rb::protocol::{ErrorKind, Event};
    use x11rb::wrapper::ConnectionExt as _;
    use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

    use super::x11_wire;
    use crate::clipboard::reopen::{Asker, Reopen};
    use crate::clipboard::types::ClipboardError;

    /// How long a `TARGETS` request waits for the owner: on the probe's worker, and on the calling thread for a Copy
    /// or Paste, which has to know what is on offer before it can leave the rest to a worker.
    pub(super) const ANSWER_WAIT: Duration = Duration::from_millis(250);
    /// How long a content read waits for the selection's owner to answer, and for each piece of a
    /// transfer sent in pieces.
    pub(super) const READ_WAIT: Duration = Duration::from_secs(1);
    /// How long a read of text or HTML waits for the owner to answer, as long as arboard's read of them.
    pub(super) const TEXT_REPLY_WAIT: Duration = crate::clipboard::backend::TEXT_WAIT;
    /// How long a synchronous transfer sent in pieces may take in all (on the calling thread).
    pub(super) const SYNC_PIECES_WAIT: Duration = Duration::from_secs(2);
    /// How long a deferred transfer sent in pieces may take in all (off the UI thread).
    pub(super) const PIECES_WAIT: Duration = Duration::from_secs(30);
    /// Most targets looked at: a longer list is cut short, not refused.
    const MAX_TARGETS: u32 = super::MAX_TYPES as u32;
    // Read the same-offer targets in chunks and bound the total atom scan.
    const MARKED_TARGET_PAGE: u32 = 4096;
    const MARKED_TARGET_LIMIT: u32 = 4 * MARKED_TARGET_PAGE;

    fn atom<C: Connection>(conn: &C, name: &[u8]) -> Option<Atom> {
        conn.intern_atom(false, name).ok()?.reply().ok().map(|reply| reply.atom)
    }

    /// Why a `TARGETS` request failed because of the connection.
    const BROKEN: &str = "the X11 connection failed";

    /// The atoms a `TARGETS` request names: the selection, the target, the property the answer
    /// goes into, and the type of an answer sent in pieces.
    #[derive(Clone, Copy, Debug)]
    pub(super) struct Names {
        pub(super) clipboard: Atom,
        pub(super) targets: Atom,
        pub(super) property: Atom,
        pub(super) incr: Atom,
    }

    /// The fields of a `SelectionNotify` event that say which request it answers.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(super) struct Notify {
        pub(super) requestor: Window,
        pub(super) selection: Atom,
        pub(super) target: Atom,
        pub(super) property: Atom,
        pub(super) time: Timestamp,
        pub(super) sent: bool,
    }

    /// The next event on the connection.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(super) enum Polled {
        Notify(Notify),
        Other,
        Empty,
    }

    /// The answer property as read: its type, format, atoms, and the bytes left unread.
    #[derive(Clone, Debug)]
    pub(super) struct AtomList {
        pub(super) type_: Atom,
        pub(super) format: u8,
        pub(super) atoms: Vec<Atom>,
        pub(super) bytes_after: u32,
    }

    /// The connection failed: a request could not be sent or its reply could not be read.
    #[derive(Debug)]
    pub(super) struct Broken;

    /// The calls a [`Probe`] makes on an X11 connection.
    pub(super) trait Wire {
        /// The atoms the requests name.
        fn names(&self) -> Names;
        /// The window that owns the CLIPBOARD selection; `None` when nobody does.
        fn owner(&self, end: Instant) -> Result<Option<Window>, Broken>;
        /// A new hidden window to receive answers in.
        fn create_requestor(&self) -> Result<Window, Broken>;
        /// Destroys a window [`create_requestor`](Self::create_requestor) made.
        fn destroy_requestor(&self, window: Window);
        fn close(&self) {}
        /// This deletes the answer property on `window` and asks the CLIPBOARD owner for its
        /// `TARGETS` there. The result is the timestamp supplied with the request.
        fn request(&self, window: Window, end: Instant, current_time: bool) -> Result<Timestamp, Broken>;
        /// The next queued event, without waiting.
        fn poll(&self) -> Result<Polled, Broken>;
        /// This reads at most `max` 32-bit units of the answer property on `window`, requesting
        /// `type_`. A complete matching property is deleted.
        fn read(&self, window: Window, max: u32, type_: Atom) -> Result<AtomList, Broken>;
        /// This returns the names of `atoms`, omitting invalid atoms and names that are not
        /// UTF-8. Send and transport failures return [`Broken`].
        fn atom_names(&self, atoms: &[Atom]) -> Result<Vec<String>, Broken>;
        /// The current time.
        fn now(&self) -> Instant;
        /// A short wait before the next [`poll`](Self::poll) when none was queued.
        fn pause(&self);
    }

    /// How a `TARGETS` request ended.
    #[derive(Clone, PartialEq, Eq, Debug)]
    pub(super) enum Asked {
        /// Nobody owns CLIPBOARD; no request was sent.
        NoOwner,
        /// The owner answered that it can't convert to `TARGETS`.
        Refused,
        /// The reply property has an invalid type or format.
        Malformed,
        /// The target names, and whether the answer held more than [`MAX_TARGETS`].
        Answered(Vec<String>, bool),
        /// No usable answer arrived: the owner didn't answer in time or sent its answer in
        /// pieces, or the connection failed. The window the request named was destroyed.
        Lost(&'static str),
    }

    /// How the last request on a [`Probe`] ended, for [`reopened`] to act on.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(super) enum Report {
        /// The connection and the owner's answer worked as they should.
        Healthy,
        /// A request was lost at `at`, for the reason `why`. `healthy_first` is true when an
        /// earlier request since the last report worked as it should.
        Lost { at: Instant, why: &'static str, healthy_first: bool },
    }

    /// This asks the CLIPBOARD owner for its `TARGETS` on one connection. A hidden window receives
    /// replies after the first request that has an owner. A refusal allows one `CURRENT_TIME`
    /// fallback on a separate window. Completed conversions retain both windows, and a lost
    /// request destroys both. Each reply must match the request's timestamp.
    pub(super) struct Probe<W: Wire> {
        wire: W,
        requestor: Cell<Option<Window>>,
        fallback: Cell<Option<Window>>,
        report: Cell<Option<Report>>,
    }

    /// The probe on a real X11 connection.
    pub(super) type Targets = Probe<X11>;

    impl<W: Wire> Probe<W> {
        pub(super) fn new(wire: W) -> Self {
            Self { wire, requestor: Cell::new(None), fallback: Cell::new(None), report: Cell::new(None) }
        }

        /// The target names the CLIPBOARD owner offers; none when nobody owns it or answers.
        #[cfg(test)]
        pub(super) fn offered(&self) -> Vec<String> {
            self.offered_and_cut().0
        }

        /// The target names the CLIPBOARD owner offers (none when nobody owns it or answers), and whether its reply
        /// held more targets than [`MAX_TARGETS`] (the property's `bytes_after`).
        pub(super) fn offered_and_cut(&self) -> (Vec<String>, bool) {
            match self.ask() {
                Asked::Answered(names, cut) => (names, cut),
                Asked::NoOwner | Asked::Refused | Asked::Malformed | Asked::Lost(_) => (Vec::new(), false),
            }
        }

        /// The target names the CLIPBOARD owner offers, and whether they are the whole offer: `false` when the owner
        /// gave no list or a cut one, and `true` with no names when nobody owns the selection.
        pub(super) fn offered_and_whole(&self) -> (Vec<String>, bool) {
            match self.ask() {
                Asked::Answered(names, cut) => (names, !cut),
                Asked::NoOwner => (Vec::new(), true),
                Asked::Refused | Asked::Malformed | Asked::Lost(_) => (Vec::new(), false),
            }
        }

        /// [`offered_and_cut`](Self::offered_and_cut) with an answer by `end`; `None` when none arrived.
        pub(super) fn listed_until(&self, end: Instant) -> Option<(Vec<String>, bool)> {
            match self.ask_until(end) {
                Asked::Answered(names, cut) => Some((names, cut)),
                Asked::NoOwner | Asked::Refused | Asked::Malformed => Some((Vec::new(), false)),
                Asked::Lost(_) => None,
            }
        }

        /// Asks the owner for its `TARGETS` once, and records how it ended for [`reopened`].
        pub(super) fn ask(&self) -> Asked {
            self.ask_until(self.wire.now() + ANSWER_WAIT)
        }

        fn ask_until(&self, end: Instant) -> Asked {
            let asked = self.query(end.min(self.wire.now() + ANSWER_WAIT));
            match asked {
                Asked::Lost(why) => self.lose(why),
                Asked::NoOwner | Asked::Malformed => {}
                Asked::Refused | Asked::Answered(..) => {
                    if self.report.get().is_none() {
                        self.report.set(Some(Report::Healthy));
                    }
                }
            }
            asked
        }

        /// How the requests since the last call ended: [`Report::Lost`] when any was lost.
        pub(super) fn take_report(&self) -> Option<Report> {
            self.report.take()
        }

        /// The window answers are received in, made when there is none.
        fn requestor(&self, fallback: bool) -> Result<Window, Broken> {
            let slot = if fallback { &self.fallback } else { &self.requestor };
            if let Some(window) = slot.get() {
                return Ok(window);
            }
            let window = self.wire.create_requestor()?;
            slot.set(Some(window));
            Ok(window)
        }

        fn query(&self, end: Instant) -> Asked {
            if self.wire.now() >= end {
                return Asked::Lost("the read deadline expired");
            }
            let names = self.wire.names();
            match self.wire.owner(end) {
                Ok(Some(_)) => {}
                Ok(None) => return Asked::NoOwner,
                Err(Broken) => return Asked::Lost(BROKEN),
            }
            let mut retried = false;
            'request: loop {
                if self.wire.now() >= end {
                    return Asked::Lost("the owner did not answer in time");
                }
                let Ok(window) = self.requestor(retried) else { return Asked::Lost(BROKEN) };
                let Ok(time) = self.wire.request(window, end, retried) else { return Asked::Lost(BROKEN) };
                while self.wire.now() < end {
                    match self.wire.poll() {
                        Err(Broken) => return Asked::Lost(BROKEN),
                        Ok(Polled::Notify(notify))
                            if notify.requestor == window
                                && notify.selection == names.clipboard
                                && notify.target == names.targets
                                && notify.time == time =>
                        {
                            if notify.property == NONE {
                                if !notify.sent {
                                    return Asked::NoOwner;
                                }
                                if self.report.get().is_none() {
                                    self.report.set(Some(Report::Healthy));
                                }
                                if !retried && self.wire.now() < end {
                                    retried = true;
                                    continue 'request;
                                }
                                return Asked::Refused;
                            }
                            if notify.property != names.property {
                                continue;
                            }
                            let Ok(list) = self.wire.read(window, MAX_TARGETS, AtomEnum::ATOM.into()) else { return Asked::Lost(BROKEN) };
                            if list.type_ == names.incr {
                                // The owner goes on writing pieces into the property: stop using the window.
                                return Asked::Lost("the owner sent its targets in pieces");
                            }
                            if list.type_ != Atom::from(AtomEnum::ATOM) || list.format != 32 {
                                return Asked::Malformed;
                            }
                            let take = list.atoms.len().min(MAX_TARGETS as usize);
                            let cut = list.bytes_after > 0 || list.atoms.len() > take;
                            return match self.wire.atom_names(&list.atoms[..take]) {
                                Ok(names) => Asked::Answered(names, cut),
                                Err(Broken) => Asked::Lost(BROKEN),
                            };
                        }
                        Ok(Polled::Empty) => self.wire.pause(),
                        Ok(Polled::Notify(_) | Polled::Other) => {}
                    }
                }
                return Asked::Lost("the owner did not answer in time");
            }
        }

        /// Destroys the window a lost request named and records the loss.
        fn lose(&self, why: &'static str) {
            if let Some(window) = self.requestor.take() {
                self.wire.destroy_requestor(window);
            }
            if let Some(window) = self.fallback.take() {
                self.wire.destroy_requestor(window);
            }
            self.wire.close();
            let healthy_first = match self.report.get() {
                Some(Report::Healthy) => true,
                Some(Report::Lost { healthy_first, .. }) => healthy_first,
                None => false,
            };
            self.report.set(Some(Report::Lost { at: self.wire.now(), why, healthy_first }));
        }
    }

    impl<W: Wire> Drop for Probe<W> {
        fn drop(&mut self) {
            if let Some(window) = self.requestor.take() {
                self.wire.destroy_requestor(window);
            }
            if let Some(window) = self.fallback.take() {
                self.wire.destroy_requestor(window);
            }
        }
    }

    /// The probe in `reopen`, opened with `open` as [`Reopen::get`] allows. A probe whose last
    /// request was lost is dropped first, closing its connection, and opened again only after
    /// the wait [`Reopen::retire`] sets; one that answered resets that wait.
    pub(super) fn reopened<W: Wire>(
        reopen: &mut Reopen<Probe<W>>,
        asker: Asker,
        now: impl Fn() -> Instant,
        open: impl FnOnce() -> Option<Probe<W>>,
    ) -> Option<&Probe<W>> {
        match reopen.opened().and_then(|probe| probe.take_report()) {
            Some(Report::Lost { at, why, healthy_first }) => {
                if healthy_first {
                    reopen.healthy();
                }
                reopen.retire(at, why);
            }
            Some(Report::Healthy) => reopen.healthy(),
            None => {}
        }
        reopen.get(asker, now, || open().ok_or_else(|| "no X11 display".to_string()), |_| "X11").map(|probe| &*probe)
    }

    /// An X11 connection for [`Probe`].
    pub(super) struct X11 {
        conn: x11_wire::Connection,
        root: Window,
        names: Names,
        last_time: Cell<Option<Timestamp>>,
    }

    impl Probe<X11> {
        /// A probe on a new connection to the display; no window is made until a request needs one.
        pub(super) fn connect() -> Option<Self> {
            Self::connect_until(Instant::now() + ANSWER_WAIT)
        }

        pub(super) fn connect_until(end: Instant) -> Option<Self> {
            let (conn, screen, property) = x11_wire::connect(end.min(Instant::now() + ANSWER_WAIT))?;
            let root = conn.setup().roots.get(screen)?.root;
            let names = Names {
                clipboard: atom(&conn, b"CLIPBOARD")?,
                targets: atom(&conn, b"TARGETS")?,
                property: atom(&conn, property.as_bytes())?,
                incr: atom(&conn, b"INCR")?,
            };
            Some(Self::new(X11 { conn, root, names, last_time: Cell::new(None) }))
        }
    }

    impl X11 {
        fn request_time(&self, window: Window, end: Instant) -> Result<Timestamp, Broken> {
            while Instant::now() < end {
                let cookie =
                    self.conn.change_property8(PropMode::REPLACE, window, self.names.property, AtomEnum::INTEGER, &[0]).map_err(|_| Broken)?;
                let sequence = cookie.sequence_number() as u16;
                drop(cookie);
                self.conn.flush().map_err(|_| Broken)?;
                loop {
                    if Instant::now() >= end {
                        return Err(Broken);
                    }
                    match self.conn.poll_for_event().map_err(|_| Broken)? {
                        Some(Event::Error(error)) if error.sequence == sequence => return Err(Broken),
                        Some(Event::PropertyNotify(event))
                            if event.window == window
                                && event.atom == self.names.property
                                && event.state == Property::NEW_VALUE
                                && event.sequence == sequence =>
                        {
                            if event.time != CURRENT_TIME && self.last_time.get() != Some(event.time) {
                                self.last_time.set(Some(event.time));
                                return Ok(event.time);
                            }
                            self.pause();
                            break;
                        }
                        Some(_) => {}
                        None => self.pause(),
                    }
                }
            }
            Err(Broken)
        }
    }

    impl Wire for X11 {
        fn names(&self) -> Names {
            self.names
        }

        fn owner(&self, end: Instant) -> Result<Option<Window>, Broken> {
            self.conn.stream().deadline(end);
            let reply = self.conn.get_selection_owner(self.names.clipboard).map_err(|_| Broken)?.reply().map_err(|_| Broken)?;
            Ok((reply.owner != NONE).then_some(reply.owner))
        }

        fn create_requestor(&self) -> Result<Window, Broken> {
            let setup = self.conn.setup();
            let window = x11_wire::requestor_id(setup.resource_id_base, setup.resource_id_mask).ok_or(Broken)?;
            self.conn
                .create_window(
                    COPY_DEPTH_FROM_PARENT,
                    window,
                    self.root,
                    0,
                    0,
                    1,
                    1,
                    0,
                    WindowClass::INPUT_OUTPUT,
                    0,
                    &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
                )
                .map_err(|_| Broken)?;
            Ok(window)
        }

        fn destroy_requestor(&self, window: Window) {
            let _ = self.conn.destroy_window(window);
            let _ = self.conn.flush();
        }

        fn close(&self) {
            self.conn.stream().close();
        }

        fn request(&self, window: Window, end: Instant, current_time: bool) -> Result<Timestamp, Broken> {
            self.conn.stream().deadline(end);
            let time = if current_time { CURRENT_TIME } else { self.request_time(window, end)? };
            self.conn.delete_property(window, self.names.property).map_err(|_| Broken)?;
            self.conn.convert_selection(window, self.names.clipboard, self.names.targets, self.names.property, time).map_err(|_| Broken)?;
            self.conn.flush().map_err(|_| Broken)?;
            Ok(time)
        }

        fn poll(&self) -> Result<Polled, Broken> {
            Ok(match self.conn.poll_for_event().map_err(|_| Broken)? {
                Some(Event::SelectionNotify(event)) => Polled::Notify(Notify {
                    requestor: event.requestor,
                    selection: event.selection,
                    target: event.target,
                    property: event.property,
                    time: event.time,
                    sent: event.response_type & 0x80 != 0,
                }),
                Some(_) => Polled::Other,
                None => Polled::Empty,
            })
        }

        fn read(&self, window: Window, max: u32, type_: Atom) -> Result<AtomList, Broken> {
            let reply = self.conn.get_property(true, window, self.names.property, type_, 0, max).map_err(|_| Broken)?.reply().map_err(|_| Broken)?;
            let atoms = reply.value32().map(Iterator::collect).unwrap_or_default();
            Ok(AtomList { type_: reply.type_, format: reply.format, atoms, bytes_after: reply.bytes_after })
        }

        fn atom_names(&self, atoms: &[Atom]) -> Result<Vec<String>, Broken> {
            // The name requests go out together; their answers are collected after.
            let cookies = atoms.iter().map(|&atom| self.conn.get_atom_name(atom)).collect::<Result<Vec<_>, _>>().map_err(|_| Broken)?;
            let mut names = Vec::new();
            for cookie in cookies {
                let reply = match cookie.reply() {
                    Ok(reply) => reply,
                    Err(ReplyError::X11Error(error)) if error.error_kind == ErrorKind::Atom => continue,
                    Err(_) => return Err(Broken),
                };
                if let Ok(name) = String::from_utf8(reply.name) {
                    names.push(name);
                }
            }
            Ok(names)
        }

        fn now(&self) -> Instant {
            Instant::now()
        }

        fn pause(&self) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// How a content read ended.
    #[derive(Debug, PartialEq, Eq)]
    pub(super) enum Content {
        /// The whole content.
        Bytes(Vec<u8>),
        /// The owner refused the target, nobody owns the selection, or the answer has no bytes to read or holds
        /// another type's content.
        Unavailable,
        /// No whole answer arrived in time, or there is no connection to ask on.
        Lost,
    }

    impl Content {
        /// The content for a read that doesn't tell a refused target from one that got no answer.
        pub(super) fn bytes(self) -> Option<Vec<u8>> {
            match self {
                Self::Bytes(bytes) => Some(bytes),
                Self::Unavailable | Self::Lost => None,
            }
        }
    }

    /// Whether an answer of the type `kind` holds other content than the requested `target`: `kind` is a MIME type that
    /// differs from it in more than letter case and parameters, and is no other name of RTF for an RTF target. Owners
    /// also answer with the type of the encoding (`STRING`, `UTF8_STRING`) or `text/plain`, which don't tell.
    pub(super) fn is_other_content(target: &str, kind: &str) -> bool {
        let essence = |name: &str| name.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        let (target, kind) = (essence(target), essence(kind));
        let both_rtf = [&target, &kind].into_iter().all(|name| super::RTF_MIMES.contains(&name.as_str()));
        kind.contains('/') && kind != "text/plain" && kind != target && !both_rtf
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ReadEnd {
        Incomplete,
        Complete,
        OtherContent,
    }

    /// A hidden window the selection's owner writes a conversion into.
    pub(super) struct Reader {
        conn: x11_wire::Connection,
        window: Window,
        clipboard: Atom,
        property: Atom,
        deadline: Instant,
        /// How long the owner may take to begin its answer.
        reply_wait: Duration,
        read_end: ReadEnd,
    }

    impl Reader {
        fn new(end: Instant) -> Option<Self> {
            let (conn, screen, property) = x11_wire::connect(end)?;
            let root = conn.setup().roots.get(screen)?.root;
            let setup = conn.setup();
            let window = x11_wire::requestor_id(setup.resource_id_base, setup.resource_id_mask)?;
            conn.create_window(
                COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                COPY_FROM_PARENT,
                // The owner's pieces of an INCR transfer are announced as property changes.
                &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )
            .ok()?;
            let (clipboard, property) = (atom(&conn, b"CLIPBOARD")?, atom(&conn, property.as_bytes())?);
            Some(Self { conn, window, clipboard, property, deadline: end, reply_wait: READ_WAIT, read_end: ReadEnd::Incomplete })
        }

        /// The selection converted to `target`, read as at most one unit past `cap` bytes so a
        /// larger value shows in its length or `bytes_after`; `None` when the owner refuses or
        /// doesn't answer in time.
        fn convert(&mut self, target: Atom, cap: usize) -> Option<GetPropertyReply> {
            let end = self.deadline.min(Instant::now() + self.reply_wait);
            self.conn.stream().deadline(end);
            self.conn.convert_selection(self.window, self.clipboard, target, self.property, CURRENT_TIME).ok()?;
            self.conn.flush().ok()?;
            loop {
                // Checked every time round, so a stream of other events can't keep us here.
                if Instant::now() >= end {
                    return None;
                }
                match self.conn.poll_for_event().ok()? {
                    Some(Event::SelectionNotify(event))
                        if event.requestor == self.window
                            && event.selection == self.clipboard
                            && event.target == target
                            && event.time == CURRENT_TIME =>
                    {
                        if event.property == NONE {
                            self.read_end = ReadEnd::Complete;
                            return None;
                        }
                        if event.property != self.property {
                            continue;
                        }
                        break;
                    }
                    Some(_) => {}
                    None => std::thread::sleep(Duration::from_millis(5)),
                }
            }
            // In 32-bit units.
            let units = u32::try_from(cap / 4 + 1).unwrap_or(u32::MAX);
            self.conn.get_property(true, self.window, self.property, AtomEnum::ANY, 0, units).ok()?.reply().ok()
        }

        /// The pieces of an INCR transfer, at most `cap` bytes in all. Deleting the INCR property
        /// ([`convert`](Self::convert) reads it with delete) asks the owner for the first piece, and
        /// deleting each piece asks for the next; an empty piece ends the transfer. [`Content::Lost`] when
        /// the owner stops sending or exceeds the read's total deadline, and [`Content::Unavailable`] when
        /// a piece holds other content than `target`, whose name is `name`.
        fn pieces(&self, target: Atom, name: &str, cap: usize, limit: u64) -> Result<Content, ClipboardError> {
            let mut other = false;
            let bytes = collect_pieces(cap, limit, self.deadline, Instant::now, |remaining, end| {
                let wait = end.min(Instant::now() + READ_WAIT);
                self.conn.stream().deadline(wait);
                loop {
                    if Instant::now() >= wait {
                        log::debug!("the clipboard owner stopped sending its content in pieces");
                        return None;
                    }
                    match self.conn.poll_for_event() {
                        Ok(Some(Event::PropertyNotify(event)))
                            if event.window == self.window && event.atom == self.property && event.state == Property::NEW_VALUE =>
                        {
                            break;
                        }
                        Ok(Some(_)) => {}
                        Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                        Err(_) => return None,
                    }
                }
                // In 32-bit units, one past what still fits, so a larger piece shows in `bytes_after`.
                let units = u32::try_from(remaining / 4 + 1).unwrap_or(u32::MAX);
                let piece = self.conn.get_property(true, self.window, self.property, AtomEnum::ANY, 0, units).ok()?.reply().ok()?;
                if self.holds_other_content(&piece, target, name) {
                    other = true;
                    return None;
                }
                Some(piece)
            })?;
            Ok(match bytes {
                Some(bytes) => Content::Bytes(bytes),
                None if other => Content::Unavailable,
                None => Content::Lost,
            })
        }

        /// Whether `reply`, the owner's answer to a request for `target`, whose name is `name`, holds other content
        /// ([`is_other_content`]).
        fn holds_other_content(&self, reply: &GetPropertyReply, target: Atom, name: &str) -> bool {
            if reply.type_ == target || reply.value.is_empty() {
                return false;
            }
            let kind = self.conn.get_atom_name(reply.type_).ok().and_then(|kind| kind.reply().ok());
            kind.and_then(|kind| String::from_utf8(kind.name).ok()).is_some_and(|kind| is_other_content(name, &kind))
        }

        fn read(&mut self, name: &str, limit: u64, end: Instant) -> Result<Content, ClipboardError> {
            self.read_end = ReadEnd::Incomplete;
            self.deadline = end;
            self.conn.stream().deadline(end);
            let cap = usize::try_from(limit).unwrap_or(usize::MAX);
            let (Some(target), Some(incr)) = (atom(&self.conn, name.as_bytes()), atom(&self.conn, b"INCR")) else { return Ok(Content::Lost) };
            let Some(reply) = self.convert(target, cap) else {
                return Ok(if self.read_end == ReadEnd::Complete { Content::Unavailable } else { Content::Lost });
            };
            if Instant::now() >= end {
                return Ok(Content::Lost);
            }
            if reply.type_ == incr {
                if reply.format != 32 {
                    return Ok(Content::Unavailable);
                }
                let content = self.pieces(target, name, cap, limit)?;
                self.read_end = match content {
                    Content::Bytes(_) => ReadEnd::Complete,
                    Content::Unavailable => ReadEnd::OtherContent,
                    Content::Lost => ReadEnd::Incomplete,
                };
                return Ok(content);
            }
            if reply.bytes_after == 0 {
                self.read_end = ReadEnd::Complete;
            }
            if self.holds_other_content(&reply, target, name) {
                if reply.bytes_after != 0 {
                    self.read_end = ReadEnd::OtherContent;
                }
                return Ok(Content::Unavailable);
            }
            if reply.format != 8 {
                return Ok(Content::Unavailable);
            }
            if !super::complete(reply.value.len(), usize::try_from(reply.bytes_after).unwrap_or(usize::MAX), cap) {
                return Err(ClipboardError::TooLarge { limit });
            }
            Ok(Content::Bytes(reply.value))
        }
    }

    pub(super) fn collect_pieces(
        cap: usize,
        limit: u64,
        end: Instant,
        now: impl Fn() -> Instant,
        mut next: impl FnMut(usize, Instant) -> Option<GetPropertyReply>,
    ) -> Result<Option<Vec<u8>>, ClipboardError> {
        let mut out = Vec::new();
        loop {
            if now() >= end {
                return Ok(None);
            }
            let Some(reply) = next(cap.saturating_sub(out.len()), end) else { return Ok(None) };
            if now() >= end {
                return Ok(None);
            }
            if reply.format != 8 {
                return Ok(None);
            }
            match super::add_piece(&mut out, &reply.value, usize::try_from(reply.bytes_after).unwrap_or(usize::MAX), cap) {
                super::Piece::More => {}
                super::Piece::Done => return Ok(Some(out)),
                super::Piece::TooLarge => return Err(ClipboardError::TooLarge { limit }),
            }
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            let _ = self.conn.destroy_window(self.window);
            let _ = self.conn.flush();
        }
    }

    /// Ask one owner for its offered targets and these bytes in a single conversion.
    /// Use a fresh requestor so an incomplete answer cannot affect any fallback read.
    pub(super) fn read_marked(mime: &str, marker: &str, limit: u64, end: Instant) -> Result<Option<Vec<u8>>, ClipboardError> {
        let Some(mut reader) = Reader::new(end) else { return Ok(None) };
        let intern = |name: &[u8]| atom(&reader.conn, name);
        let (Some(multiple), Some(pair), Some(targets), Some(marker), Some(target), Some(list_property), Some(data_property)) = (
            intern(b"MULTIPLE"),
            intern(b"ATOM_PAIR"),
            intern(b"TARGETS"),
            intern(marker.as_bytes()),
            intern(mime.as_bytes()),
            intern(b"CRAFT_CLIPBOARD_MARKED_TARGETS"),
            intern(b"CRAFT_CLIPBOARD_MARKED_PAYLOAD"),
        ) else {
            return Ok(None);
        };
        let expected = [targets, list_property, target, data_property];
        if reader.conn.change_property32(PropMode::REPLACE, reader.window, reader.property, pair, &expected).is_err() {
            return Ok(None);
        }
        let Some(reply) = reader.convert(multiple, size_of_val(&expected)) else { return Ok(None) };
        if reply.type_ != pair || reply.bytes_after != 0 || !reply.value32().is_some_and(|pairs| pairs.eq(expected)) {
            return Ok(None);
        }
        let get = |property, offset, units| reader.conn.get_property(false, reader.window, property, AtomEnum::ANY, offset, units).ok()?.reply().ok();
        let mut offset = 0;
        loop {
            if offset >= MARKED_TARGET_LIMIT || Instant::now() >= end {
                return Ok(None);
            }
            let page = MARKED_TARGET_PAGE.min(MARKED_TARGET_LIMIT - offset);
            let Some(list) = get(list_property, offset, page) else { return Ok(None) };
            if list.type_ != u32::from(AtomEnum::ATOM) {
                return Ok(None);
            }
            let Some(mut types) = list.value32() else { return Ok(None) };
            if types.any(|kind| kind == marker) {
                break;
            }
            if list.bytes_after == 0 || list.value_len != page {
                return Ok(None);
            }
            offset += page;
        }
        if Instant::now() >= end {
            return Ok(None);
        }
        let cap = usize::try_from(limit).unwrap_or(usize::MAX);
        let Some(data) = get(data_property, 0, u32::try_from(cap / 4 + 1).unwrap_or(u32::MAX)) else { return Ok(None) };
        // Incremental transfers use a different property type. Leave them to ordinary reads.
        if Instant::now() >= end || data.type_ != target || data.format != 8 {
            return Ok(None);
        }
        if !super::complete(data.value.len(), usize::try_from(data.bytes_after).unwrap_or(usize::MAX), cap) {
            return Err(ClipboardError::TooLarge { limit });
        }
        Ok(Some(data.value))
    }

    /// The CLIPBOARD selection as `target`, at most `limit` bytes. Copies too large to send at
    /// once arrive in pieces (INCR), read as [`Reader::pieces`] says within `pieces_wait`.
    pub(super) fn read(cache: &mut Reopen<Reader>, target: &str, limit: u64, pieces_wait: Duration) -> Result<Option<Vec<u8>>, ClipboardError> {
        ask_until(cache, target, limit, Instant::now() + pieces_wait, READ_WAIT).map(Content::bytes)
    }

    /// As [`read`], with an answer that begins within `reply_wait` and is whole by `end`, telling a target the owner
    /// refused from one it didn't answer.
    pub(super) fn ask_until(
        cache: &mut Reopen<Reader>,
        target: &str,
        limit: u64,
        end: Instant,
        reply_wait: Duration,
    ) -> Result<Content, ClipboardError> {
        if Instant::now() >= end {
            return Ok(Content::Lost);
        }
        let (result, read_end) =
            match cache.get(Asker::User, Instant::now, || Reader::new(end).ok_or_else(|| "no X11 display".to_string()), |_| "X11") {
                Some(reader) => {
                    reader.reply_wait = reply_wait;
                    let result = reader.read(target, limit, end);
                    (result, reader.read_end)
                }
                None => return Ok(Content::Lost),
            };
        match read_end {
            ReadEnd::Complete => cache.healthy(),
            // Destroy the window to clear unread content and stop unfinished transfers.
            ReadEnd::OtherContent => cache.discard(),
            ReadEnd::Incomplete => cache.retire(Instant::now(), "the content read did not complete"),
        }
        result
    }
}

#[cfg(test)]
#[cfg(target_os = "linux")]
#[path = "unix_wayland_tests.rs"]
mod wayland_tests;

#[cfg(test)]
#[path = "unix_x11_tests.rs"]
mod x11_tests;
