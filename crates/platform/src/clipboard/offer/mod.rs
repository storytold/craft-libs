//! What the system clipboard offers and how it is written, per platform.
//!
//! A write puts every flavour the caller gives that the platform has a format for on the clipboard as one offer, in
//! the caller's order, the first being the one the caller prefers. [`Plan`] lists the write's parts; each platform maps
//! every part to its own names and bytes in one place.
//!
//! - macOS: one pasteboard item with every type set on it: text, HTML, RTF, MathML, SVG, PDF, the PNG the caller
//!   gave and a TIFF of the pixels. Copied files go as one file URL item each, as the system's file managers write
//!   them, after that item or before it when the caller gave the files first. The pasteboard's change count after the
//!   write tells whether the copy is still ours.
//! - Windows: one opening of the clipboard, emptied and given every format: `CF_UNICODETEXT`, CF_HTML
//!   (`HTML Format`), `Rich Text Format`, MathML, SVG (`image/svg+xml`), `PNG`, the pixels as `CF_DIBV5` and over
//!   white as `CF_DIB`, the file list as `CF_HDROP`, PDF (`Portable Document Format` and `application/pdf`), an enhanced
//!   metafile (`CF_ENHMETAFILE`), and the owner marker last.
//! - Wayland (`data-control`, else `wl_data_device`): one offer of every part, the file list (`text/uri-list` and
//!   GNOME Files' list) among them, and the owner marker.
//! - X11: a native offer that serves every part, with the file list's paths prepared once; the native reader
//!   compares copied content to tell whether the copy is still ours.
//!
//! On Wayland the text also goes under every plain-text name, on X11 under its UTF-8 names (`UTF8_STRING`,
//! `text/plain` and `text/plain;charset=utf-8`). A bitmap given as pixels only is offered as PNG
//! on Windows, Wayland and X11 (encoded here) and as TIFF on macOS. Reading another program's RTF, SVG and PDF works
//! on all four.
//!
//! App types (the MIME types registered as a [`ClipFormat`](crate::clipboard::ClipFormat)) are parts like the
//! others, written as given, in the caller's order, and alone too: a copy of app types only is a whole write. Each
//! goes under one name, the same for a write and a read:
//!
//! - macOS: the format's pasteboard type (`ClipFormat::macos`, a UTI-style name).
//! - Windows: the format's clipboard format name (`ClipFormat::windows`). A read may get a few zero bytes past the
//!   bytes written, where Windows rounds up the block.
//! - Wayland and X11: the MIME type, served by the native X11 owner as a target.
//!
//! A flavour of a MIME type that is neither registered nor one this crate names is left out of a write, and a read
//! of it finds nothing.
//!
//! `formats` lists a registered format's native name and its MIME type.

#[cfg(all(test, feature = "drag-out-system"))]
mod drag_tests;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(test)]
mod tests;
#[cfg(all(unix, not(target_os = "macos")))]
mod unix;
#[cfg(any(windows, test))]
mod win_formats;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use self::macos as platform;
#[cfg(all(unix, not(target_os = "macos")))]
use self::unix as platform;
#[cfg(windows)]
use self::windows as platform;
#[cfg(windows)]
pub use self::windows::ClipboardSession;
#[cfg(windows)]
pub(super) use self::windows::in_session;

#[cfg(all(test, unix, not(target_os = "macos")))]
pub(super) use self::unix::FakeOffer;
#[cfg(any(windows, target_os = "macos"))]
pub(super) use platform::sequence;

use std::path::PathBuf;

use super::backend::Decode;
#[cfg(any(windows, target_os = "macos"))]
use super::backend::system_error;
use super::facade::image_signature;
#[cfg(any(target_os = "macos", test))]
use super::pasteboard;
#[cfg(any(windows, test))]
use super::plan::Part;
use super::plan::{Content, Picture, Plan};
use super::types::{ClipboardError, ClipboardImage, EMF, EPS, Flavor, PDF, PNG, SVG, is_app_type};

#[cfg(target_os = "linux")]
pub(super) type WaylandClient = std::sync::Arc<craft_wayland::clipboard::WaylandClipboard>;
#[cfg(not(target_os = "linux"))]
pub(super) type WaylandClient = ();

/// The platform's cached clipboard readers and ownership state.
pub(super) struct Offer {
    state: platform::State,
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) enum UnixOffer {
    #[cfg(target_os = "linux")]
    Wayland(platform::WaylandOffer),
    X11(platform::X11Offer),
}

impl Offer {
    /// An offer with nothing cached.
    pub(super) fn new() -> Self {
        Self { state: platform::State::new() }
    }

    /// Sets how long a question to the Wayland compositor waits for its answer.
    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(super) fn set_compositor_wait(&mut self, wait: std::time::Duration) {
        self.state.set_compositor_wait(wait);
    }

    /// Sets how long a copy or a clear waits until the display server has it.
    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(super) fn set_publish_wait(&mut self, wait: std::time::Duration) {
        self.state.set_publish_wait(wait);
    }

    /// Sets how long a data-control owner may send nothing during a deferred bitmap read.
    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(super) fn set_deferred_image_stall(&mut self, stall: std::time::Duration) {
        self.state.set_deferred_image_stall(stall);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    pub(super) fn track_offers(&mut self) {
        self.state.track_offers();
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    pub(super) fn capture_unix_offer(&self) -> Option<UnixOffer> {
        #[cfg(target_os = "linux")]
        if let Some(wayland) = self.state.capture_wayland_offer() {
            return Some(UnixOffer::Wayland(wayland));
        }
        self.state.capture_x11_offer().map(UnixOffer::X11)
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    pub(super) fn read_unix_files(&mut self, offer: &UnixOffer, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        match offer {
            #[cfg(target_os = "linux")]
            UnixOffer::Wayland(offer) => offer.read_files(limit),
            UnixOffer::X11(offer) => platform::read_x11_files(&mut self.state, offer, limit),
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    pub(super) fn read_unix_paste(
        &mut self,
        offer: &UnixOffer,
        text_limit: u64,
        file_limit: usize,
    ) -> Result<super::backend::SystemPaste, ClipboardError> {
        match offer {
            #[cfg(target_os = "linux")]
            UnixOffer::Wayland(offer) => offer.read_paste(text_limit, file_limit),
            UnixOffer::X11(offer) => platform::read_x11_paste(&mut self.state, offer, text_limit, file_limit),
        }
    }

    /// Marks this offer as running off the UI thread (for `try_read_later`), allowing longer
    /// incremental X11 reads.
    pub(super) fn set_deferred(&mut self, deferred: bool) {
        #[cfg(all(unix, not(target_os = "macos")))]
        self.state.set_deferred(deferred);
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        let _ = deferred;
    }

    /// Makes reads see `fake` instead of the OS clipboard.
    #[cfg(all(test, unix, not(target_os = "macos")))]
    pub(super) fn set_fake(&mut self, fake: unix::FakeOffer) {
        self.state.set_fake(fake);
    }

    pub(super) fn begin_read(&mut self) {
        #[cfg(all(unix, not(target_os = "macos")))]
        self.state.begin_read();
    }

    pub(super) fn end_read(&mut self) {
        #[cfg(all(unix, not(target_os = "macos")))]
        self.state.end_read();
    }

    /// When the deferred read that runs gives up; `None` in any other read, and where a deferred read has no time limit,
    /// on Windows and macOS.
    pub(super) fn deferred_end(&self) -> Option<std::time::Instant> {
        #[cfg(all(unix, not(target_os = "macos")))]
        return self.state.deferred_end();
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        None
    }

    /// Whether the deferred read that runs is over while the attached Wayland display may still have what it reads. A type
    /// it found nothing for may be on offer then.
    pub(super) fn attached_read_ran_out(&mut self) -> bool {
        #[cfg(all(unix, not(target_os = "macos")))]
        return platform::attached_read_ran_out(&mut self.state);
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        false
    }

    pub(super) fn attach_wayland_display<D>(&mut self, display: std::sync::Arc<D>)
    where
        D: raw_window_handle::HasDisplayHandle + Send + Sync + 'static,
    {
        #[cfg(all(unix, not(target_os = "macos")))]
        self.state.attach_wayland_display(display);
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        let _ = display;
    }

    pub(super) fn wayland_client(&mut self) -> Option<WaylandClient> {
        #[cfg(target_os = "linux")]
        return self.state.wayland_client();
        #[cfg(not(target_os = "linux"))]
        None
    }

    #[cfg(target_os = "linux")]
    pub(super) fn attach_wayland_client(&mut self, client: WaylandClient) {
        self.state.attach_wayland_client(client);
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) fn attach_wayland_client(&mut self, _client: WaylandClient) {}
}

impl Plan<'_> {
    /// What a write whose first flavour written is the one at `index` reports: the [`image_signature`] of the
    /// bitmap's pixels when they come from that flavour.
    fn written(&self, index: usize) -> WrittenOffer {
        let image_signature = self.parts.iter().find_map(|part| match &part.content {
            Content::Picture(Picture { pixels: Some((at, pixels)), .. }) if *at == index => {
                Some(image_signature(pixels.width, pixels.height, &pixels.rgba))
            }
            _ => None,
        });
        WrittenOffer { index, image_signature }
    }
}

/// The index of the first of the caller's flavours a write put on the clipboard on macOS or Windows: the smallest
/// index among the `sets` that succeeded. When none did, the last set's error, or `NoFormat` when there was no set
/// to try.
#[cfg(any(windows, target_os = "macos", test))]
fn first_written(sets: &[(usize, Result<(), String>)]) -> Result<usize, ClipboardError> {
    let written = sets.iter().filter(|(_, set)| set.is_ok()).map(|&(index, _)| index).min();
    match written {
        Some(index) => Ok(index),
        None => Err(sets
            .iter()
            .rev()
            .find_map(|(_, set)| set.as_ref().err())
            .map_or(ClipboardError::NoFormat, |error| ClipboardError::Other(error.clone()))),
    }
}

/// What [`write`] or [`try_wayland_write`] put on the clipboard: the index of the first of the caller's flavours
/// written and, when that is the bitmap and it had pixels, the [`image_signature`] of its pixels.
pub(super) struct WrittenOffer {
    pub(super) index: usize,
    pub(super) image_signature: Option<u64>,
}

/// Writes every part of the write this platform has a format for, as one offer. On Linux and the BSDs,
/// [`try_wayland_write`] already wrote it when Wayland is active; this is X11's native offer, which uses no `owner`.
/// `handle` is needed only to clear the clipboard.
pub(super) fn write(
    handle: Option<&mut arboard::Clipboard>,
    offer: &mut Offer,
    flavors: &[Flavor],
    decode: Option<&Decode>,
    owner: &[u8],
) -> Result<WrittenOffer, ClipboardError> {
    if flavors.is_empty() {
        let handle = handle.ok_or(ClipboardError::Unavailable)?;
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            // The open handle would wait for the display server without a time limit.
            let _ = handle;
            offer.state.clear()?;
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        handle.clear().map_err(system_error)?;
        offer.state.forget();
        return Ok(WrittenOffer { index: 0, image_signature: None });
    }
    let plan = Plan::new(flavors, decode);
    if plan.parts.is_empty() {
        return Err(ClipboardError::NoFormat);
    }
    let _ = handle;
    #[cfg(all(unix, not(target_os = "macos")))]
    let index = {
        let _ = owner;
        platform::write_x11(&mut offer.state, &plan)?
    };
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let index = platform::write(&mut offer.state, &plan, owner)?;
    Ok(plan.written(index))
}

/// Opens arboard's clipboard; on Linux and the BSDs a Wayland compositor that does not answer can't hold the caller, in a
/// deferred read not past its `end`.
pub(super) fn open_arboard(offer: &Offer, end: Option<std::time::Instant>) -> Result<arboard::Clipboard, String> {
    #[cfg(all(unix, not(target_os = "macos")))]
    return offer.state.open_arboard(end);
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (offer, end);
        arboard::Clipboard::new().map_err(|error| error.to_string())
    }
}

/// Whether a Wayland compositor still owes an answer, so a call through an open arboard clipboard could wait for good. In
/// a deferred read that ends at `end`, another thread's question is waited for until then at most.
pub(super) fn compositor_silent(offer: &Offer, end: Option<std::time::Instant>) -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    return platform::compositor_silent(&offer.state, end);
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (offer, end);
        false
    }
}

/// Whether a write through this offer was given up since the last call; it may still reach the clipboard. Only Linux and
/// the BSDs give one up.
pub(super) fn take_given_up(offer: &mut Offer) -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    return offer.state.take_given_up();
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = offer;
        false
    }
}

/// Reads the bitmap of a deferred read from a Wayland data-control offer, with that read's time limit; `None` where
/// arboard's own read ends by itself.
pub(super) fn read_deferred_image(offer: &mut Offer, limit: u64) -> Option<Result<Option<ClipboardImage>, ClipboardError>> {
    #[cfg(all(unix, not(target_os = "macos")))]
    return platform::read_deferred_image(&mut offer.state, limit);
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (offer, limit);
        None
    }
}

/// Whether the regular Wayland `wl_data_device` backend is active on this offer.
pub(super) fn uses_wayland_data_device(offer: &mut Offer) -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    return platform::uses_data_device(&mut offer.state);
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = offer;
        false
    }
}

/// Writes `flavors` directly over Wayland (`data-control` or `wl_data_device`) when active,
/// avoiding `arboard::Clipboard::new()` on Wayland sessions without `DISPLAY`. An error, on X11 too, while a write that
/// was given up may still reach the clipboard and replace this one.
pub(super) fn try_wayland_write(
    offer: &mut Offer,
    flavors: &[Flavor],
    decode: Option<&Decode>,
    owner: &[u8],
) -> Option<Result<WrittenOffer, ClipboardError>> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Err(error) = offer.state.check_unfinished() {
            return Some(Err(error));
        }
        if flavors.is_empty() {
            if let Some(result) = platform::clear_wayland_data_device(&mut offer.state) {
                if result.is_ok() {
                    offer.state.forget();
                }
                return Some(result.map(|()| WrittenOffer { index: 0, image_signature: None }));
            }
            return None;
        }
        let plan = Plan::new(flavors, decode);
        platform::try_wayland_write(&mut offer.state, &plan, owner).map(|result| result.map(|index| plan.written(index)))
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (offer, flavors, decode, owner);
        None
    }
}

/// Reads plain text from the Wayland `wl_data_device` backend when active (`None` otherwise).
pub(super) fn read_wayland_text(offer: &mut Offer, limit: u64) -> Option<Result<Option<String>, ClipboardError>> {
    #[cfg(all(unix, not(target_os = "macos")))]
    return platform::read_wayland_text(&mut offer.state, limit);
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (offer, limit);
        None
    }
}

/// Reads HTML from the Wayland `wl_data_device` backend when active (`None` otherwise).
pub(super) fn read_wayland_html(offer: &mut Offer, limit: u64) -> Option<Result<Option<String>, ClipboardError>> {
    #[cfg(all(unix, not(target_os = "macos")))]
    return platform::read_wayland_html(&mut offer.state, limit);
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (offer, limit);
        None
    }
}

/// Reads a bitmap from the Wayland `wl_data_device` backend when active (`None` otherwise).
pub(super) fn read_wayland_image(offer: &mut Offer, limit: u64) -> Option<Result<Option<ClipboardImage>, ClipboardError>> {
    #[cfg(all(unix, not(target_os = "macos")))]
    return platform::read_wayland_image(&mut offer.state, limit);
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (offer, limit);
        None
    }
}

/// Reads the text of an X11 owner whose formats lack the one arboard requests first, and `None` where arboard reads it
/// or the platform has no X11.
pub(super) fn read_x11_text(offer: &mut Offer, limit: u64, offered: &mut Option<Offered>) -> Option<Result<Option<String>, ClipboardError>> {
    #[cfg(all(unix, not(target_os = "macos")))]
    return platform::read_x11_text(&mut offer.state, limit, offered);
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (offer, limit, offered);
        None
    }
}

/// Reads the HTML of an X11 owner whose formats lack the one arboard requests, and `None` where arboard reads it or the
/// platform has no X11.
pub(super) fn read_x11_html(offer: &mut Offer, limit: u64, offered: &mut Option<Offered>) -> Option<Result<Option<String>, ClipboardError>> {
    #[cfg(all(unix, not(target_os = "macos")))]
    return platform::read_x11_html(&mut offer.state, limit, offered);
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (offer, limit, offered);
        None
    }
}

/// Whether an X11 owner's formats lack the bitmap arboard requests.
pub(super) fn x11_lacks_image(offer: &mut Offer, offered: &mut Option<Offered>) -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    return platform::x11_lacks_image(&mut offer.state, offered);
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (offer, offered);
        false
    }
}

/// The clipboard's RTF text, at most `limit` bytes of it.
pub(super) fn read_rtf(offer: &mut Offer, limit: u64, offered: &mut Option<Offered>) -> Result<Option<String>, ClipboardError> {
    let Some(bytes) = platform::rtf(&mut offer.state, limit, offered)? else { return Ok(None) };
    // RTF is 7-bit by the spec; stray 8-bit bytes become replacement characters. Windows
    // programs NUL-terminate it.
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_end_matches('\0');
    Ok(text.trim_start().starts_with("{\\rtf").then(|| text.to_owned()))
}

/// The clipboard's bytes of `mime` ([`SVG`], [`PDF`], [`PNG`], [`EMF`] or [`EPS`]), at most `limit` of them. `None`
/// for any other type.
pub(super) fn read_encoded(offer: &mut Offer, mime: &str, limit: u64, offered: &mut Option<Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    if ![SVG, PDF, PNG, EMF, EPS].contains(&mime) {
        return Ok(None);
    }
    platform::encoded(&mut offer.state, mime, limit, offered)
}

/// Read an encoded flavor with its marker from a single clipboard offer.
pub(super) fn read_marked(offer: &mut Offer, mime: &str, marker: &str, limit: u64) -> Result<Option<Flavor>, ClipboardError> {
    if ![SVG, PDF, PNG, EMF, EPS].contains(&mime) || !is_app_type(marker) {
        return Ok(None);
    }
    platform::read_marked(&mut offer.state, mime, marker, limit).map(|bytes| bytes.map(|data| Flavor::new(mime.to_owned(), data)))
}

/// The clipboard's bytes of the app type `mime`, as the clipboard holds them under the platform's name for it, at most
/// `limit` of them. `None` for any other type.
pub(super) fn read_app(offer: &mut Offer, mime: &str, limit: u64, offered: &mut Option<Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    if !is_app_type(mime) {
        return Ok(None);
    }
    platform::app(&mut offer.state, mime, limit, offered)
}

/// The clipboard's text, at most `limit` bytes of UTF-8, read in one opening of the clipboard with the size of its
/// block checked before the copy (Windows). `None` where arboard reads the text.
pub(super) fn read_text(offer: &mut Offer, limit: u64) -> Option<Result<Option<String>, ClipboardError>> {
    #[cfg(windows)]
    return Some(platform::text(&mut offer.state, limit));
    #[cfg(not(windows))]
    {
        let _ = (offer, limit);
        None
    }
}

/// The clipboard's bitmap read by the platform's own code, at most `limit` bytes of pixels, or `None`
/// where arboard reads it (everywhere but Windows).
pub(super) fn read_image(offer: &mut Offer, limit: u64) -> Option<Result<Option<ClipboardImage>, ClipboardError>> {
    #[cfg(windows)]
    return Some(platform::read_image(&mut offer.state, limit));
    #[cfg(not(windows))]
    {
        let _ = (offer, limit);
        None
    }
}

/// Read only the Windows DIB formats, using the same bounded decoder as the bitmap read.
#[cfg(windows)]
pub(super) fn read_dib_image(limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
    platform::read_dib_image(limit)
}

/// The copied files, read in one opening of the clipboard with the list counted in its block before any name is
/// copied: `TooManyFiles` past `limit` files and `TooLarge` for a block of more than `MAX_FILE_LIST_BYTES` (64 MiB)
/// (Windows). `None`
/// where arboard reads the list.
#[cfg(not(all(unix, not(target_os = "macos"))))]
pub(super) fn read_files(offer: &mut Offer, limit: usize) -> Option<Result<Option<Vec<PathBuf>>, ClipboardError>> {
    #[cfg(windows)]
    return Some(platform::files(&mut offer.state, limit));
    #[cfg(not(windows))]
    {
        let _ = (offer, limit);
        None
    }
}

/// The largest Windows file list (`CF_HDROP`) block read.
#[cfg(windows)]
const MAX_FILE_LIST_BYTES: usize = 64 << 20;

/// The data `copy` takes off the clipboard, called only when `size` (what the clipboard reports before the copy) is
/// known and from 1 to `limit` bytes. `None` without a call otherwise, and when the copy comes to more than `limit`.
#[cfg(any(windows, test))]
fn copy_within(size: Option<usize>, limit: usize, copy: impl FnOnce() -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    size.filter(|&n| n > 0 && n <= limit)?;
    copy().filter(|data| data.len() <= limit)
}

/// The records of an enhanced metafile, which the Windows clipboard holds as a handle (`CF_ENHMETAFILE`) whose
/// records `GetEnhMetaFileBits` copies: `bits` called without a buffer gives their size, and with a buffer copies
/// them and gives how many bytes it copied (0 when it failed). Nothing is copied when the size is 0 or more than
/// `limit` bytes ([`copy_within`]).
#[cfg(any(windows, test))]
fn enhmetafile_bits(mut bits: impl FnMut(Option<&mut [u8]>) -> u32, limit: usize) -> Option<Vec<u8>> {
    let size = usize::try_from(bits(None)).ok();
    copy_within(size, limit, || {
        let mut data = vec![0; size?];
        let copied = usize::try_from(bits(Some(&mut data))).ok()?;
        (copied > 0 && copied <= data.len()).then(|| {
            data.truncate(copied);
            data
        })
    })
}

/// The enhanced metafile the clipboard holds, as the bytes of an EMF file ([`enhmetafile_bits`]). `bits` is
/// `GetEnhMetaFileBits` on the clipboard's handle, `None` when the handle cannot be retrieved. A metafile that
/// cannot be retrieved gives `Ok(None)`, so a read that asks for other formats after it goes on to them; one of
/// more than `limit` bytes gives `TooLarge`.
#[cfg(any(windows, test))]
fn read_enhmetafile_with(mut bits: impl FnMut(Option<&mut [u8]>) -> Option<u32>, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let Some(size) = bits(None) else { return Ok(None) };
    if u64::from(size) > limit {
        return Err(ClipboardError::TooLarge { limit });
    }
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    Ok(enhmetafile_bits(|buffer| bits(buffer).unwrap_or(0), limit))
}

/// How many bytes of a UTF-16 block of `size` bytes are copied to read text of at most `limit` bytes of UTF-8: every
/// two bytes of UTF-16 are at least one byte of UTF-8, so the text and its NUL lie within `2 * limit + 2` bytes, and
/// nothing past them is copied however large the block is.
#[cfg(any(windows, test))]
fn utf16_prefix(size: usize, limit: u64) -> usize {
    usize::try_from(limit.saturating_mul(2).saturating_add(2)).unwrap_or(usize::MAX).min(size)
}

/// The text at the start of a UTF-16LE clipboard block of `size` bytes, of which `prefix` holds the first bytes
/// ([`utf16_prefix`]), up to its first NUL. `TooLarge` with `limit` when it comes to more than `limit` bytes of UTF-8,
/// or when `prefix` holds no NUL and the block goes on past it.
#[cfg(any(windows, test))]
fn utf16_text(prefix: &[u8], size: usize, limit: u64) -> Result<String, ClipboardError> {
    let units = prefix.as_chunks::<2>().0;
    let end = units.iter().position(|unit| *unit == [0, 0]);
    if end.is_none() && size > prefix.len() {
        return Err(ClipboardError::TooLarge { limit });
    }
    let units = units[..end.unwrap_or(units.len())].iter().map(|unit| u16::from_le_bytes(*unit));
    let mut text = String::new();
    for character in char::decode_utf16(units) {
        text.push(character.unwrap_or(char::REPLACEMENT_CHARACTER));
        if text.len() as u64 > limit {
            return Err(ClipboardError::TooLarge { limit });
        }
    }
    Ok(text)
}

/// The size of a Windows `DROPFILES` header.
#[cfg(any(windows, test))]
const DROPFILES_SIZE: usize = 20;

/// Whether a Windows file list (`CF_HDROP`: a `DROPFILES` header, then file names each ended by a NUL and the list
/// by one more, in UTF-16 when the header's `fWide` is set) names at most `limit` files: `Some(false)` at the first
/// name past `limit`. `None` when the block is not a whole list: too short for its header, names that start inside
/// the header or past the block's end, or no NUL that ends the list.
#[cfg(any(windows, test))]
fn drop_files_within(block: &[u8], limit: usize) -> Option<bool> {
    let field = |at: usize| Some(u32::from_le_bytes(block.get(at..at.checked_add(4)?)?.try_into().ok()?));
    let (start, wide) = (usize::try_from(field(0)?).ok()?, field(16)?);
    let names = block.get(start.max(DROPFILES_SIZE)..).filter(|_| start >= DROPFILES_SIZE)?;
    let (mut count, mut in_name) = (0usize, false);
    for unit in names.chunks_exact(if wide != 0 { 2 } else { 1 }) {
        if unit.iter().all(|&b| b == 0) {
            if !in_name {
                return Some(true);
            }
            in_name = false;
        } else if !in_name {
            in_name = true;
            count += 1;
            if count > limit {
                return Some(false);
            }
        }
    }
    None
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn read_uri_list(offer: &mut Offer, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    platform::file_list(&mut offer.state, super::types::URI_LIST, limit)
}

/// The bytes of GNOME Files' list of copied files, at most `limit` of them.
#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn read_gnome_copied_files(offer: &mut Offer, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    platform::file_list(&mut offer.state, super::types::GNOME_COPIED_FILES, limit)
}

/// The bitmap on offer in a format arboard does not read, as `decode` reads it: the first `image/*` type other than
/// PNG and SVG, in the order the source offers them, that decodes (a screenshot tool or an image viewer may offer
/// only `image/jpeg`, `image/bmp` or `image/webp`). Each type's read takes at most `limit` bytes, and the pixels
/// must fit `limit` too; a type over either limit gives way to the next, and the read is `TooLarge` only when no
/// later type fits. Linux and the BSDs only: arboard asks for PNG alone there.
#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn read_other_bitmap(
    offer: &mut Offer,
    offered: &mut Option<Offered>,
    decode: &dyn Fn(&[u8]) -> Option<ClipboardImage>,
    limit: u64,
) -> Result<Option<ClipboardImage>, ClipboardError> {
    // Listed as a content read lists them: within the read's end, and not at all once it is past.
    let names = offered.get_or_insert_with(|| platform::content_offered(&mut offer.state)).formats.clone();
    other_bitmap(&names, |mime| platform::encoded(&mut offer.state, mime, limit, offered), decode, limit)
}

/// [`read_other_bitmap`] over the type names `offered`, reading a type's bytes with `read`.
#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn other_bitmap(
    offered: &[String],
    mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>, ClipboardError>,
    decode: &dyn Fn(&[u8]) -> Option<ClipboardImage>,
    limit: u64,
) -> Result<Option<ClipboardImage>, ClipboardError> {
    let mut too_large = None;
    for name in offered.iter().filter(|name| other_bitmap_type(name)) {
        let bytes = match read(name) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(error @ ClipboardError::TooLarge { .. }) => {
                too_large.get_or_insert(error);
                continue;
            }
            Err(error) => return Err(error),
        };
        let Some(image) = decode(&bytes) else { continue };
        if image.rgba.len() as u64 > limit {
            too_large.get_or_insert(ClipboardError::TooLarge { limit });
            continue;
        }
        return Ok(Some(image));
    }
    too_large.map_or(Ok(None), Err)
}

/// Whether the offered type `name` is a bitmap [`read_other_bitmap`] reads: `image/*`, not SVG (with or without
/// parameters such as `;charset=utf-8`) and not the bare `image/png` arboard reads.
#[cfg(all(unix, not(target_os = "macos")))]
fn other_bitmap_type(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let essence = name.split(';').next().unwrap_or_default().trim();
    essence.starts_with("image/") && name != PNG && essence != SVG
}

/// Whether the offer holds a bitmap [`read_other_bitmap`] reads. The formats on offer are listed once into `offered`,
/// as [`holds`] lists them, or as the paste probe lists them when `probe` is true.
#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn holds_other_bitmap(offer: &mut Offer, offered: &mut Option<Offered>, probe: bool) -> bool {
    let list = |offer: &mut Offer| if probe { platform::probe_offered(&mut offer.state) } else { platform::offered(&mut offer.state) };
    offered.get_or_insert_with(|| list(offer)).formats.iter().any(|name| other_bitmap_type(name))
}

/// Files granted via XDG `org.freedesktop.portal.FileTransfer` (`application/vnd.portal.filetransfer`).
#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn read_portal_files(offer: &mut Offer, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
    platform::read_portal_files(&mut offer.state, limit)
}

/// The MIME names of the formats on offer.
pub(super) fn formats(offer: &mut Offer) -> Vec<String> {
    platform::formats(&mut offer.state)
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) type Offered = unix::Offered;
#[cfg(any(windows, target_os = "macos"))]
pub(super) type Offered = Vec<String>;

/// Whether the offer holds one of `mimes`, each looked up as [`holds`] does. This is the paste
/// probe's check: on Linux and the BSDs a failed X11 or data-control connection is retried after a growing wait.
pub(super) fn has(offer: &mut Offer, mimes: &[&str]) -> bool {
    let mut offered = None;
    mimes.iter().any(|&mime| {
        #[cfg(all(unix, not(target_os = "macos")))]
        let encoded = platform::probe_holds_encoded(&mut offer.state, mime);
        #[cfg(any(windows, target_os = "macos"))]
        let encoded = platform::holds_encoded(&mut offer.state, mime);
        #[cfg(all(unix, not(target_os = "macos")))]
        let formats = || platform::probe_offered(&mut offer.state);
        #[cfg(any(windows, target_os = "macos"))]
        let formats = || platform::formats(&mut offer.state);
        held_offered(mime, encoded, &mut offered, formats)
    })
}

/// Whether the offer holds `mime`. [`RTF`](super::types::RTF), [`SVG`], [`PDF`], [`PNG`] and app types on Windows and macOS, are looked up by the one format [`read_rtf`], [`read_encoded`] or [`read_app`] reads, so a bitmap in another format does not count as PNG, and a
/// format past the fixed count [`formats`] lists is still found. On X11 a list of copied files and an app type are
/// looked up as their reads request them, so one past the targets [`formats`] lists still counts. Any other type is
/// looked up in [`formats`], which is asked once and kept in `offered` for the next lookup.
pub(super) fn holds(offer: &mut Offer, mime: &str, offered: &mut Option<Offered>) -> bool {
    let encoded = platform::holds_encoded(&mut offer.state, mime);
    #[cfg(all(unix, not(target_os = "macos")))]
    let formats = || platform::offered(&mut offer.state);
    #[cfg(any(windows, target_os = "macos"))]
    let formats = || platform::formats(&mut offer.state);
    held_offered(mime, encoded, offered, formats)
}

/// Whether a read of `mime`, plain text or HTML, may give it: the offer [`holds`] it, or can hold it without listing
/// it ([`unix::may_hold_unlisted`]). On macOS a type past the ones [`formats`] lists is still found
/// ([`macos::holds_any`]).
pub(super) fn may_hold(offer: &mut Offer, mime: &str, offered: &mut Option<Offered>) -> bool {
    let held = holds(offer, mime, offered);
    #[cfg(all(unix, not(target_os = "macos")))]
    return held || offered.as_ref().is_some_and(|offered| unix::may_hold_unlisted(offered, mime));
    #[cfg(target_os = "macos")]
    return held || macos::holds_any(&mut offer.state, mime);
    #[cfg(windows)]
    held
}

fn held_with<T>(encoded: Option<bool>, offered: &mut Option<T>, formats: impl FnOnce() -> T, lookup: impl FnOnce(&T) -> bool) -> bool {
    match encoded {
        Some(held) => held,
        None => lookup(offered.get_or_insert_with(formats)),
    }
}

fn held_offered(mime: &str, encoded: Option<bool>, offered: &mut Option<Offered>, formats: impl FnOnce() -> Offered) -> bool {
    held_with(encoded, offered, formats, |cached| {
        #[cfg(all(unix, not(target_os = "macos")))]
        return unix::offered_has(&cached.formats, mime, cached.data_device);
        #[cfg(any(windows, target_os = "macos"))]
        return named_has(cached, mime);
    })
}

/// Whether `mime` is on offer: `encoded`, the platform's answer for a type it looks up by its own format, else a
/// lookup in the formats on offer, which `formats` lists the first time `offered` is empty.
#[cfg(test)]
fn held(mime: &str, encoded: Option<bool>, offered: &mut Option<Vec<String>>, formats: impl FnOnce() -> Vec<String>) -> bool {
    held_with(encoded, offered, formats, |cached| {
        #[cfg(all(unix, not(target_os = "macos")))]
        return unix::offered_has(cached, mime, false);
        #[cfg(any(windows, target_os = "macos"))]
        return named_has(cached, mime);
    })
}

/// Whether this process owns the clipboard, by the `owner` marker; `None` when the platform cannot tell.
pub(super) fn owns(offer: &mut Offer, owner: &[u8]) -> Option<bool> {
    platform::owns(&mut offer.state, owner)
}

/// Whether `offered`, as Windows and macOS `formats` name the standard formats (by the MIME
/// type each is read as), holds `mime`. Any bitmap is listed as `image/png`.
#[cfg(any(windows, target_os = "macos"))]
fn named_has(offered: &[String], mime: &str) -> bool {
    use super::types::{BITMAP, RGBA8};
    let mime = match mime {
        BITMAP | RGBA8 => PNG,
        mime => mime,
    };
    offered.iter().any(|name| name == mime)
}

/// Most bytes a clipboard block holds past what was put in it that a read of SVG, PNG, EPS or text allows for.
#[cfg(any(windows, test))]
const BLOCK_PADDING: u64 = 4096;

/// The bytes of `mime` from a clipboard block that can be larger than the bytes put in it. `read`
/// takes up to [`BLOCK_PADDING`] bytes past `limit`, the padding after the markup or the picture
/// is dropped ([`trim_padding`]), and what is left must fit `limit`, but for zero bytes past it, which are the
/// block's padding (an app type's bytes, which nothing here can trim, fill a block rounded up past `limit`). A block
/// too large for the padded read is `TooLarge` with `limit`, the caller's, as is what is left over `limit`.
#[cfg(any(windows, test))]
fn read_padded(mime: &str, limit: u64, read: impl FnOnce(u64) -> Result<Option<Vec<u8>>, ClipboardError>) -> Result<Option<Vec<u8>>, ClipboardError> {
    let read = match read(limit.saturating_add(BLOCK_PADDING)) {
        Err(ClipboardError::TooLarge { .. }) => return Err(ClipboardError::TooLarge { limit }),
        read => read?,
    };
    let Some(mut bytes) = read.map(|bytes| trim_padding(mime, bytes)) else { return Ok(None) };
    let within = usize::try_from(limit).unwrap_or(usize::MAX);
    if bytes.len() > within {
        if bytes[within..].iter().any(|&byte| byte != 0) {
            return Err(ClipboardError::TooLarge { limit });
        }
        bytes.truncate(within);
    }
    Ok(Some(bytes))
}

/// Runs `read` up to three times and returns the first result whose clipboard sequence stayed
/// the same. `read` returns its result and whether the sequence changed during it. When every
/// attempt saw a change, the third attempt's value is kept if it read one (rendering a delayed
/// format also changes the sequence), and otherwise the read is `Busy`.
#[cfg(any(windows, test))]
fn read_stable<T>(mut read: impl FnMut() -> (Result<Option<T>, ClipboardError>, bool)) -> Result<Option<T>, ClipboardError> {
    for attempt in 0..3 {
        let (result, changed) = read();
        if !changed || (attempt == 2 && matches!(result, Ok(Some(_)))) {
            return result;
        }
    }
    Err(ClipboardError::Busy)
}

/// `bytes` of `mime` read from a clipboard block that may be longer than what was put in it: a PNG
/// ends at its `IEND` chunk, and SVG markup at its last character that is not NUL. UTF-16LE markup
/// (a byte order mark, or a NUL after its first byte) loses only whole NUL code units. A PNG whose
/// chunks can't be followed to `IEND` is kept whole. EPS ends at the last part a DOS EPS binary header places (kept
/// whole when the header can't be followed), and PostScript text at its last byte that is not NUL.
#[cfg(any(windows, test))]
fn trim_padding(mime: &str, mut bytes: Vec<u8>) -> Vec<u8> {
    match mime {
        PNG => {
            if let Some(end) = png_end(&bytes) {
                bytes.truncate(end);
            }
        }
        SVG if bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0) => {
            let end = bytes.as_chunks::<2>().0.iter().rposition(|unit| *unit != [0, 0]).map_or(0, |unit| 2 * unit + 2);
            bytes.truncate(end);
        }
        SVG | PDF => {
            let end = bytes.iter().rposition(|&byte| byte != 0).map_or(0, |at| at + 1);
            bytes.truncate(end);
        }
        EPS => {
            let end = match bytes.starts_with(DOS_EPS) {
                // A file the header's parts can't be followed in is kept whole.
                true => dos_eps_end(&bytes).unwrap_or(bytes.len()),
                false => bytes.iter().rposition(|&byte| byte != 0).map_or(0, |at| at + 1),
            };
            bytes.truncate(end);
        }
        _ => {}
    }
    bytes
}

/// The first bytes of a DOS EPS binary file, whose header places its PostScript and its WMF and TIFF previews.
#[cfg(any(windows, test))]
const DOS_EPS: &[u8] = b"\xc5\xd0\xd3\xc6";

/// The size of a DOS EPS binary header: the signature, an offset and a length for each of the PostScript and the WMF
/// and TIFF previews, and a checksum.
#[cfg(any(windows, test))]
const DOS_EPS_HEADER: usize = 30;

/// The end of the last part a DOS EPS binary header places, or `None` when the header is cut short, the PostScript is
/// empty or starts inside the header, or a part starts inside the header or ends past `bytes`.
#[cfg(any(windows, test))]
fn dos_eps_end(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < DOS_EPS_HEADER {
        return None;
    }
    let field = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize);
    let mut end = 0;
    for at in [4, 12, 20] {
        let (offset, len) = (field(at)?, field(at + 4)?);
        if at == 4 && len == 0 {
            return None;
        }
        if len > 0 {
            let part = offset.checked_add(len).filter(|&part| offset >= DOS_EPS_HEADER && part <= bytes.len())?;
            end = end.max(part);
        }
    }
    Some(end)
}

/// The length of the PNG at the start of `bytes`, through the CRC of its `IEND` chunk.
#[cfg(any(windows, test))]
fn png_end(bytes: &[u8]) -> Option<usize> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    let mut at = SIGNATURE.len();
    if !bytes.starts_with(SIGNATURE) {
        return None;
    }
    loop {
        let [l0, l1, l2, l3, kind @ ..] = <[u8; 8]>::try_from(bytes.get(at..at.checked_add(8)?)?).ok()?;
        let len = usize::try_from(u32::from_be_bytes([l0, l1, l2, l3])).ok()?;
        // Length, type, data and CRC.
        let next = at.checked_add(12)?.checked_add(len)?;
        if next > bytes.len() {
            return None;
        }
        if &kind == b"IEND" {
            return Some(next);
        }
        at = next;
    }
}

/// `fragment` wrapped as a CF_HTML clipboard payload.
///
/// Offsets are zero-padded byte offsets from the start of the payload; `EndHTML` excludes the
/// trailing NUL.
#[cfg(any(windows, test))]
fn wrap_cf_html(fragment: &str) -> Vec<u8> {
    let version = "Version:0.9";
    let start_html = "\r\nStartHTML:";
    let end_html = "\r\nEndHTML:";
    let start_fragment = "\r\nStartFragment:";
    let end_fragment = "\r\nEndFragment:";
    let before = "\r\n<html>\r\n<body>\r\n<!--StartFragment-->\r\n";
    let after = "\r\n<!--EndFragment-->\r\n</body>\r\n</html>\0";
    // Each offset is written as ten digits.
    let header = version.len() + start_html.len() + 10 + end_html.len() + 10 + start_fragment.len() + 10 + end_fragment.len() + 10;
    // `before` opens with a line break, so the document starts two bytes after the header.
    let html_at = header + 2;
    let fragment_at = header + before.len();
    let fragment_end = fragment_at + fragment.len();
    let html_end = fragment_end + after.len() - 1;
    format!(
        "{version}{start_html}{html_at:010}{end_html}{html_end:010}{start_fragment}{fragment_at:010}{end_fragment}{fragment_end:010}{before}{fragment}{after}"
    )
    .into_bytes()
}
