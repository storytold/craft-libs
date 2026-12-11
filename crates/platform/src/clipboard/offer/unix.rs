//! The offer on Linux and the BSDs.
//!
//! Wayland when `WAYLAND_DISPLAY` is set and the compositor has a data-control protocol, else
//! native Wayland `wl_data_device` when a Wayland display was attached (GNOME, KDE KWin, Niri,
//! Flatpak), else X11: the order arboard picks its own backend in. On Wayland a write is one offer
//! with SVG, PDF, the PNG of a bitmap, files and the owner marker in it; on X11 arboard owns the
//! selection, and ownership is the selection owner being the window arboard set.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
#[cfg(target_os = "linux")]
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Instant;

#[cfg(target_os = "linux")]
use craft_wayland::clipboard::{ReadError as WaylandReadError, WaylandClipboard, WriteError as WaylandWriteError};
#[cfg(target_os = "linux")]
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use wl_clipboard_rs::copy::{self, MimeSource, Options, Source};
use wl_clipboard_rs::paste::{self, ClipboardType, Seat, get_contents, get_mime_types_ordered};

use super::{Plan, Primary, arboard_write};
use crate::clipboard::convert::uri_list;
use crate::clipboard::reopen::{Asker, Reopen};
use crate::clipboard::types::{
    BITMAP, ClipboardError, ClipboardImage, EMF, EPS, GNOME_COPIED_FILES, HTML, MATHML, PDF, PNG, PORTAL_FILE_TRANSFER, RGBA8, RTF, SVG, TEXT,
    URI_LIST,
};

/// The Wayland text type the copy's text goes under.
const UTF8_TEXT: &str = "text/plain;charset=utf-8";
/// The plain-text names a Wayland offer serves its text under. The offer lists them itself:
/// wl-clipboard-rs would fill them from the first type it counts as text, which can be HTML or
/// SVG markup (any type ending in `xml`).
const TEXT_ALIASES: [&str; 5] = [UTF8_TEXT, "text/plain", "UTF8_STRING", "STRING", "TEXT"];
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
/// Most encoded image bytes read before decoding on `wl_data_device` (128 MiB).
const MAX_ENCODED_IMAGE_BYTES: u64 = 128 << 20;
/// Most bytes in a Flatpak FileTransfer portal key.
const MAX_PORTAL_KEY_BYTES: u64 = 1024;
/// Process-wide shared `wl_data_device` client so `ClipboardProbe` and `try_read_later` reuse it.
#[cfg(target_os = "linux")]
static WAYLAND_DISPLAY: Mutex<Option<Weak<WaylandClipboard>>> = Mutex::new(None);

/// How this process's last write can be recognised later.
#[derive(Clone, Copy)]
enum Mark {
    /// Nothing this process wrote is on offer.
    Nothing,
    /// A write that carries no marker and recorded no selection owner, so ownership can't be told.
    Unmarked,
    /// An X11 write; the window that owned the selection after it.
    X11(u32),
}

/// Whether an outage of the X11 connection for `TARGETS` has been logged and not yet followed by
/// "available again".
static X11_LOGGED: AtomicBool = AtomicBool::new(false);

/// The cached X11 connection for `TARGETS` and the selection owner, the optional `wl_data_device`
/// Wayland client, whether `data-control` was available, and how the last write can be recognised.
pub(super) struct State {
    x11: Reopen<x11::Targets>,
    mark: Mark,
    #[cfg(target_os = "linux")]
    wayland: Option<Arc<WaylandClipboard>>,
    data_control: Option<bool>,
    deferred: bool,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            x11: Reopen::new(&X11_LOGGED).named("the X11 connection for the clipboard's formats"),
            mark: Mark::Nothing,
            #[cfg(target_os = "linux")]
            wayland: None,
            data_control: None,
            deferred: false,
        }
    }

    pub(super) fn set_deferred(&mut self, deferred: bool) {
        self.deferred = deferred;
    }

    pub(super) fn pieces_wait(&self) -> std::time::Duration {
        if self.deferred { x11::PIECES_WAIT } else { x11::SYNC_PIECES_WAIT }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn attach_wayland_display<D>(&mut self, display: Arc<D>)
    where
        D: HasDisplayHandle + Send + Sync + 'static,
    {
        let Ok(handle) = display.display_handle() else { return };
        let RawDisplayHandle::Wayland(raw) = handle.as_raw() else { return };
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
                self.wayland = Some(wl);
            }
            Ok(None) => {}
            Err(error) => log::warn!("wayland clipboard: {error}"),
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) fn attach_wayland_display<D>(&mut self, _display: std::sync::Arc<D>) {}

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
            return None;
        }
        self.wayland = Some(Arc::clone(&wl));
        Some(wl)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn wayland_client(&mut self) -> Option<Arc<WaylandClipboard>> {
        self.wayland_clipboard()
    }

    #[cfg(target_os = "linux")]
    pub(super) fn attach_wayland_client(&mut self, wl: Arc<WaylandClipboard>) {
        self.wayland = Some(wl);
    }

    /// Nothing this process wrote is on offer any more.
    pub(super) fn forget(&mut self) {
        self.mark = Mark::Nothing;
    }

    /// The connection, opened again after a failure only once its wait is over: the paste probe
    /// ([`probe_formats`]) waits the growing wait, a Copy or Paste a second at most.
    fn targets_for(&mut self, asker: Asker) -> Option<&x11::Targets> {
        let open = || x11::Targets::connect().ok_or_else(|| "no X11 display".to_string());
        self.x11.get(asker, Instant::now, open, |_| "X11").map(|targets| &*targets)
    }

    fn targets(&mut self) -> Option<&x11::Targets> {
        self.targets_for(Asker::User)
    }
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
        _ => false,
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
}

fn data_control_types(state: &mut State) -> Option<Vec<String>> {
    std::env::var_os("WAYLAND_DISPLAY")?;
    if state.data_control == Some(false) {
        return None;
    }
    match get_mime_types_ordered(ClipboardType::Regular, Seat::Unspecified) {
        Ok(types) => {
            state.data_control = Some(true);
            Some(limit_types(types))
        }
        // Nothing is copied.
        Err(paste::Error::NoSeats | paste::Error::ClipboardEmpty | paste::Error::NoMimeType) => {
            state.data_control = Some(true);
            Some(Vec::new())
        }
        Err(error @ (paste::Error::MissingProtocol { .. } | paste::Error::PrimarySelectionUnsupported)) => {
            log::debug!("no Wayland data control for the clipboard, falling back: {error}");
            state.data_control = Some(false);
            None
        }
        Err(error) => {
            log::debug!("Wayland data control probe failed transiently, falling back: {error}");
            None
        }
    }
}

fn resolve_wayland(state: &mut State) -> Option<(WaylandBackend, Vec<String>)> {
    if let Some(types) = data_control_types(state) {
        return Some((WaylandBackend::DataControl, types));
    }
    #[cfg(target_os = "linux")]
    if let Some(wl) = state.wayland_clipboard() {
        return match wl.formats() {
            Ok(types) => Some((WaylandBackend::DataDevice(wl), limit_types(types))),
            Err(error) => {
                log::debug!("Wayland wl_data_device formats failed: {error}");
                None
            }
        };
    }
    None
}

pub(super) fn uses_data_device(state: &mut State) -> bool {
    #[cfg(target_os = "linux")]
    {
        matches!(resolve_wayland(state), Some((WaylandBackend::DataDevice(_), _)))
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
    resolve_wayland(state).map(|(_, types)| types)
}

/// The first [`MAX_TYPES`] of a Wayland offer's `types`, followed by the file-list and owner
/// types ([`URI_LIST`], [`GNOME_COPIED_FILES`], [`PORTAL_FILE_TRANSFER`], [`OWNER_MIME`], in any
/// letter case) the offer lists after them, deduplicated case-insensitively.
pub(super) fn limit_types(mut types: Vec<String>) -> Vec<String> {
    let mut later: Vec<String> = Vec::new();
    for name in types.iter().skip(MAX_TYPES) {
        if RESERVED_MIMES.iter().any(|mime| name.eq_ignore_ascii_case(mime)) && !later.iter().any(|seen| seen.eq_ignore_ascii_case(name)) {
            later.push(name.clone());
            if later.len() == RESERVED_MIMES.len() {
                break;
            }
        }
    }
    types.truncate(MAX_TYPES);
    types.extend(later);
    types
}

/// One Wayland MIME type's bytes, at most `limit` of them. Over data-control the transfer gets the
/// time the X11 reader gives a transfer in pieces ([`State::pieces_wait`]): a short wait on the
/// calling thread, a longer one when deferred; an owner that takes longer reads as nothing.
fn wayland_read(state: &mut State, mime: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    #[cfg(target_os = "linux")]
    if data_control_types(state).is_none()
        && let Some(wl) = state.wayland_clipboard()
    {
        return wl.read(mime, limit).map_err(|error| match error {
            WaylandReadError::TooLarge => ClipboardError::TooLarge { limit },
            WaylandReadError::Failed(reason) => ClipboardError::Other(reason),
        });
    }
    let deadline = Instant::now() + state.pieces_wait();
    let (pipe, _) = match get_contents(ClipboardType::Regular, Seat::Unspecified, paste::MimeType::Specific(mime)) {
        Ok(contents) => contents,
        Err(paste::Error::NoSeats | paste::Error::ClipboardEmpty | paste::Error::NoMimeType) => return Ok(None),
        Err(error) => return Err(ClipboardError::Other(error.to_string())),
    };
    read_pipe(pipe, limit, deadline)
}

/// The bytes the owner writes to `pipe` until it closes its end, at most `limit` of them, or `None`
/// when `deadline` passes first, so an owner that stops sending can't hold the read.
pub(super) fn read_pipe(pipe: impl Into<std::os::fd::OwnedFd>, limit: u64, deadline: Instant) -> Result<Option<Vec<u8>>, ClipboardError> {
    use futures_lite::{AsyncReadExt, FutureExt};
    let failed = |error: std::io::Error| ClipboardError::Other(error.to_string());
    let pipe = async_io::Async::new(std::fs::File::from(pipe.into())).map_err(failed)?;
    let read = async {
        let mut out = Vec::new();
        pipe.take(limit.saturating_add(1)).read_to_end(&mut out).await.map(|_| Some(out))
    };
    let late = async {
        async_io::Timer::at(deadline).await;
        Ok(None)
    };
    let Some(out) = futures_lite::future::block_on(read.or(late)).map_err(failed)? else {
        log::debug!("the Wayland clipboard owner took too long sending its content");
        return Ok(None);
    };
    if out.len() as u64 > limit {
        return Err(ClipboardError::TooLarge { limit });
    }
    Ok(Some(out))
}

/// `pixels` as PNG bytes, for a Wayland offer whose copy gave its bitmap as pixels only.
fn encode_png(pixels: &ClipboardImage) -> Result<Vec<u8>, ClipboardError> {
    let mut png = Vec::new();
    craft_png::write_8bit(&mut png, pixels.width, pixels.height, craft_png::Layout::Rgba, &pixels.rgba).map_err(|error| match error {
        craft_png::EncodeError::Dimensions(..) | craft_png::EncodeError::SampleLength { .. } => ClipboardError::BadImage,
        craft_png::EncodeError::Png(error) => ClipboardError::Other(error.to_string()),
    })?;
    Ok(png)
}

/// A Wayland offer's MIME types with their bytes, in the order offered.
type WaylandOffer = Vec<(&'static str, Vec<u8>)>;

/// The plan as one Wayland offer with the owner marker, and the index of the first flavour
/// written. A bitmap given as pixels only is encoded as PNG here, and a failed encoding is the
/// write's error. The plain-text names ([`TEXT_ALIASES`]) hold the copy's text, or without text
/// its HTML, RTF or MathML, the first of them the copy has; a copy with none of these offers no
/// plain text. `None` when the plan needs arboard (a file list) or offers nothing.
pub(super) fn wayland_offer(plan: &Plan<'_>, owner: &[u8]) -> Result<Option<(usize, WaylandOffer)>, ClipboardError> {
    build_wayland_offer(plan, owner, false)
}

pub(super) fn build_wayland_offer(plan: &Plan<'_>, owner: &[u8], include_files: bool) -> Result<Option<(usize, WaylandOffer)>, ClipboardError> {
    let text = |part: &Option<super::Part<'_>>, mime: &'static str| part.as_ref().map(|part| (part.index, mime, part.text.as_bytes().to_vec()));
    let parts: Vec<(usize, &'static str, Vec<u8>)> = match plan.primary() {
        Some(Primary::Picture) => {
            let Some(picture) = plan.picture.as_ref() else { return Ok(None) };
            let png = match picture.png {
                Some(png) => png.to_vec(),
                None => encode_png(&picture.pixels)?,
            };
            [Some((picture.index, PNG, png)), text(&plan.text, UTF8_TEXT), text(&plan.html, HTML)].into_iter().flatten().collect()
        }
        // `data-control` lets arboard offer a file list; `wl_data_device` publishes it directly.
        Some(Primary::Files) if !include_files => return Ok(None),
        Some(Primary::Files) => {
            let Some(files) = plan.files.as_ref() else { return Ok(None) };
            let list = uri_list(&files.paths, false);
            let gnome = format!("copy\n{list}");
            vec![(files.index, URI_LIST, list.into_bytes()), (files.index, GNOME_COPIED_FILES, gnome.into_bytes())]
        }
        _ => [text(&plan.text, UTF8_TEXT), text(&plan.html, HTML), text(&plan.rtf, RTF), text(&plan.mathml, MATHML)].into_iter().flatten().collect(),
    };
    let Some(first) = parts.iter().map(|&(index, _, _)| index).min() else { return Ok(None) };
    let plain = [&plan.text, &plan.html, &plan.rtf, &plan.mathml].into_iter().flatten().next().map(|part| part.text.as_bytes().to_vec());
    let mut offer: WaylandOffer = parts.into_iter().map(|(_, mime, data)| (mime, data)).collect();
    if let Some(plain) = plain {
        for alias in TEXT_ALIASES {
            if !offer.iter().any(|&(mime, _)| mime == alias) {
                offer.push((alias, plain.clone()));
            }
        }
    }
    // SVG and PDF go beside the bitmap or the text, after them.
    offer.extend(plan.encoded.iter().map(|encoded| (encoded.mime, encoded.data.to_vec())));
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

/// Writes `plan` via `wl-clipboard-rs` (`data-control`) or `wl_data_device` when active.
/// Returns `None` when X11/arboard should handle the write.
pub(super) fn try_wayland_write(state: &mut State, plan: &Plan<'_>, owner: &[u8]) -> Option<Result<usize, ClipboardError>> {
    match resolve_wayland(state)? {
        (WaylandBackend::DataControl, _) => {
            let (first, offer) = match wayland_offer(plan, owner) {
                Ok(Some(offer)) => offer,
                Ok(None) => return None,
                Err(error) => return Some(Err(error)),
            };
            let sources = offer
                .into_iter()
                .map(|(mime, data)| MimeSource { source: Source::Bytes(data.into()), mime_type: copy::MimeType::Specific(mime.into()) })
                .collect();
            let mut options = Options::new();
            options.omit_additional_text_mime_types(true);
            if let Err(error) = options.copy_multi(sources) {
                return Some(Err(ClipboardError::Other(error.to_string())));
            }
            state.forget();
            Some(Ok(first))
        }
        #[cfg(target_os = "linux")]
        (WaylandBackend::DataDevice(wl), _) => {
            let (first, offer) = match build_wayland_offer(plan, owner, true) {
                Ok(Some(offer)) => offer,
                Ok(None) => return Some(Err(ClipboardError::NoFormat)),
                Err(error) => return Some(Err(error)),
            };
            let items: Vec<(String, Vec<u8>)> = offer.into_iter().map(|(mime, data)| (mime.to_owned(), data)).collect();
            if let Err(error) = wl.write(items) {
                return Some(Err(match error {
                    WaylandWriteError::Unavailable => ClipboardError::Unavailable,
                    WaylandWriteError::Failed(reason) => ClipboardError::Other(reason),
                }));
            }
            state.forget();
            Some(Ok(first))
        }
    }
}

pub(super) fn write_arboard(handle: &mut arboard::Clipboard, state: &mut State, plan: &Plan<'_>) -> Result<usize, ClipboardError> {
    let wayland_data_control = data_control_types(state).is_some();
    let (index, _) = arboard_write(handle, plan)?;
    // On Wayland data-control arboard's offer carries no marker, and on X11 the owner may be
    // unreadable: `owns` can't tell then, and the caller compares content.
    let recorded = if wayland_data_control { None } else { state.targets().and_then(x11::Targets::owner) };
    state.mark = recorded.map_or(Mark::Unmarked, Mark::X11);
    Ok(index)
}

/// Reads plain text directly from `wl_data_device` when that backend is active (`None` otherwise).
pub(super) fn read_wayland_text(state: &mut State, limit: u64) -> Option<Result<Option<String>, ClipboardError>> {
    #[cfg(target_os = "linux")]
    if let Some((WaylandBackend::DataDevice(wl), types)) = resolve_wayland(state) {
        let Some(mime) = TEXT_ALIASES.into_iter().find_map(|alias| offered_name(&types, alias)) else {
            return Some(Ok(None));
        };
        let bytes = match wl.read(mime, limit) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Some(Ok(None)),
            Err(WaylandReadError::TooLarge) => return Some(Err(ClipboardError::TooLarge { limit })),
            Err(WaylandReadError::Failed(reason)) => return Some(Err(ClipboardError::Other(reason))),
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
        let bytes = match wl.read(mime, limit) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Some(Ok(None)),
            Err(WaylandReadError::TooLarge) => return Some(Err(ClipboardError::TooLarge { limit })),
            Err(WaylandReadError::Failed(reason)) => return Some(Err(ClipboardError::Other(reason))),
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

/// Reads a bitmap directly from `wl_data_device` when that backend is active (`None` otherwise).
pub(super) fn read_wayland_image(state: &mut State, limit: u64) -> Option<Result<Option<ClipboardImage>, ClipboardError>> {
    #[cfg(target_os = "linux")]
    if let Some((WaylandBackend::DataDevice(wl), types)) = resolve_wayland(state) {
        let (mime, format) = if let Some(name) = offered_name(&types, PNG) {
            (name, image::ImageFormat::Png)
        } else if let Some(name) = BMP_ALIASES.into_iter().find_map(|alias| offered_name(&types, alias)) {
            (name, image::ImageFormat::Bmp)
        } else {
            return Some(Ok(None));
        };
        let bytes = match wl.read(mime, MAX_ENCODED_IMAGE_BYTES) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Some(Ok(None)),
            Err(WaylandReadError::TooLarge) => return Some(Err(ClipboardError::TooLarge { limit: MAX_ENCODED_IMAGE_BYTES })),
            Err(WaylandReadError::Failed(reason)) => return Some(Err(ClipboardError::Other(reason))),
        };
        return Some(decode_image_bytes(&bytes, format, limit).map(Some));
    }
    let _ = (state, limit);
    None
}

#[cfg(target_os = "linux")]
pub(super) fn decode_image_bytes(bytes: &[u8], format: image::ImageFormat, limit: u64) -> Result<ClipboardImage, ClipboardError> {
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

pub(super) fn rtf(state: &mut State, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    if let Some(types) = wayland_types(state) {
        return match rtf_target(&types) {
            Some(mime) => wayland_read(state, mime, limit),
            None => Ok(None),
        };
    }
    let pieces_wait = state.pieces_wait();
    let offered = state.targets().map(x11::Targets::offered).unwrap_or_default();
    match rtf_target(&offered) {
        Some(target) => x11::read(target, limit, pieces_wait),
        None => Ok(None),
    }
}

/// The name in `offered` that matches `mime` in any letter case, as [`offered_has`] matches it,
/// spelled as the source offers it.
pub(super) fn offered_name<'a>(offered: &'a [String], mime: &str) -> Option<&'a str> {
    offered.iter().find(|offer| offer.eq_ignore_ascii_case(mime)).map(String::as_str)
}

/// The X11 target a list of copied files is read by: the name `offered` lists for `mime`, or
/// `mime` itself when `cut` is true: the owner's `TARGETS` reply held more atoms than were read.
pub(super) fn x11_file_list_target<'a>(offered: &'a [String], cut: bool, mime: &'a str) -> Option<&'a str> {
    offered_name(offered, mime).or_else(|| cut.then_some(mime))
}

/// Whether an X11 offer may hold a list of copied files: `offered` names one, or `cut` is true.
pub(super) fn x11_may_hold_file_list(offered: &[String], cut: bool) -> bool {
    [URI_LIST, GNOME_COPIED_FILES].into_iter().any(|mime| x11_file_list_target(offered, cut, mime).is_some())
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
    let pieces_wait = state.pieces_wait();
    let (offered, cut) = state.targets().map(x11::Targets::offered_and_cut).unwrap_or_default();
    match x11_file_list_target(&offered, cut, mime) {
        Some(target) => x11::read(target, limit, pieces_wait),
        None => Ok(None),
    }
}

/// The bytes of `mime` on offer, read by the name the source offers it under. On X11 that is the
/// target name; a copy from this process there holds only arboard's targets.
pub(super) fn encoded(state: &mut State, mime: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    if let Some(types) = wayland_types(state) {
        return match offered_name(&types, mime).map(str::to_owned) {
            Some(name) => wayland_read(state, &name, limit),
            None => Ok(None),
        };
    }
    let pieces_wait = state.pieces_wait();
    let offered = state.targets().map(x11::Targets::offered).unwrap_or_default();
    match offered_name(&offered, mime) {
        Some(target) => x11::read(target, limit, pieces_wait),
        None => Ok(None),
    }
}

fn offered_for(state: &mut State, asker: Asker) -> Offered {
    if let Some((backend, formats)) = resolve_wayland(state) {
        return Offered { formats, data_device: backend.is_data_device() };
    }
    Offered { formats: state.targets_for(asker).map(x11::Targets::offered).unwrap_or_default(), data_device: false }
}

pub(super) fn offered(state: &mut State) -> Offered {
    offered_for(state, Asker::User)
}

/// [`offered`] for the paste probe, which retries a failed X11 connection after the growing wait.
pub(super) fn probe_offered(state: &mut State) -> Offered {
    offered_for(state, Asker::Probe)
}

pub(super) fn formats(state: &mut State) -> Vec<String> {
    offered_for(state, Asker::User).formats
}

/// `None` for every type but [`URI_LIST`] on X11: [`encoded`] reads only a type that [`formats`]
/// lists, so that list answers for it. A list of copied files on X11 is looked up as [`file_list`]
/// reads it, so one past the targets [`formats`] lists still counts.
pub(super) fn holds_encoded(state: &mut State, mime: &str) -> Option<bool> {
    holds_encoded_for(state, mime, Asker::User)
}

/// [`holds_encoded`] for the paste probe, which retries a failed X11 connection after the growing wait.
pub(super) fn probe_holds_encoded(state: &mut State, mime: &str) -> Option<bool> {
    holds_encoded_for(state, mime, Asker::Probe)
}

fn holds_encoded_for(state: &mut State, mime: &str, asker: Asker) -> Option<bool> {
    if mime != URI_LIST || wayland_types(state).is_some() {
        return None;
    }
    let (offered, cut) = state.targets_for(asker).map(x11::Targets::offered_and_cut).unwrap_or_default();
    Some(x11_may_hold_file_list(&offered, cut))
}

pub(super) fn owns(state: &mut State, owner: &[u8]) -> Option<bool> {
    if let Mark::X11(recorded) = state.mark {
        let current = state.targets()?.owner();
        return Some(current == Some(recorded));
    }
    if let Some(types) = wayland_types(state) {
        if matches!(state.mark, Mark::Unmarked) {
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
    let recorded = match state.mark {
        Mark::Nothing => return Some(false),
        Mark::Unmarked => return None,
        Mark::X11(recorded) => recorded,
    };
    let current = state.targets()?.owner();
    Some(current == Some(recorded))
}

/// The X11 CLIPBOARD selection: its owner's `TARGETS` on a cached connection, and its content
/// read into a property of a hidden window, neither of which arboard offers.
mod x11 {
    use std::time::{Duration, Instant};

    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, CreateWindowAux, EventMask, GetPropertyReply, Property, Window, WindowClass};
    use x11rb::rust_connection::RustConnection;
    use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

    use crate::clipboard::types::ClipboardError;

    /// How long a `TARGETS` request waits for the owner. The probe's worker waits, not the UI.
    const ANSWER_WAIT: Duration = Duration::from_millis(250);
    /// How long a content read waits for the selection's owner to answer, and for each piece of a
    /// transfer sent in pieces.
    const READ_WAIT: Duration = Duration::from_secs(1);
    /// How long a synchronous transfer sent in pieces may take in all (on the calling thread).
    pub(super) const SYNC_PIECES_WAIT: Duration = Duration::from_secs(2);
    /// How long a deferred transfer sent in pieces may take in all (off the UI thread).
    pub(super) const PIECES_WAIT: Duration = Duration::from_secs(30);
    /// Most targets looked at: a longer list is cut short, not refused.
    const MAX_TARGETS: u32 = super::MAX_TYPES as u32;

    fn atom(conn: &RustConnection, name: &[u8]) -> Option<Atom> {
        conn.intern_atom(false, name).ok()?.reply().ok().map(|reply| reply.atom)
    }

    /// A connection and a window that receive the clipboard owner's `TARGETS` answer.
    pub(super) struct Targets {
        conn: RustConnection,
        window: Window,
        clipboard: Atom,
        targets: Atom,
        property: Atom,
    }

    impl Targets {
        pub(super) fn connect() -> Option<Self> {
            let (conn, screen) = RustConnection::connect(None).ok()?;
            let root = conn.setup().roots.get(screen)?.root;
            let window = conn.generate_id().ok()?;
            conn.create_window(
                COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )
            .ok()?;
            let (clipboard, targets, property) = (atom(&conn, b"CLIPBOARD")?, atom(&conn, b"TARGETS")?, atom(&conn, b"CRAFT_CLIPBOARD_TARGETS")?);
            Some(Self { conn, window, clipboard, targets, property })
        }

        /// The target names the CLIPBOARD owner offers; none when nobody owns it or answers.
        pub(super) fn offered(&self) -> Vec<String> {
            self.offered_and_cut().0
        }

        /// [`offered`](Self::offered), and whether the owner's reply held more targets than
        /// [`MAX_TARGETS`] (the property's `bytes_after`).
        pub(super) fn offered_and_cut(&self) -> (Vec<String>, bool) {
            self.ask().unwrap_or_default()
        }

        /// The window that owns the CLIPBOARD selection; `None` when nobody does.
        pub(super) fn owner(&self) -> Option<Window> {
            let reply = self.conn.get_selection_owner(self.clipboard).ok()?.reply().ok()?;
            (reply.owner != NONE).then_some(reply.owner)
        }

        fn ask(&self) -> Option<(Vec<String>, bool)> {
            self.conn.delete_property(self.window, self.property).ok()?;
            self.conn.convert_selection(self.window, self.clipboard, self.targets, self.property, CURRENT_TIME).ok()?;
            self.conn.flush().ok()?;
            let end = Instant::now() + ANSWER_WAIT;
            while Instant::now() < end {
                match self.conn.poll_for_event().ok()? {
                    Some(Event::SelectionNotify(event)) if event.requestor == self.window && event.selection == self.clipboard => {
                        if event.property == NONE {
                            return None;
                        }
                        let reply = self.conn.get_property(true, self.window, self.property, AtomEnum::ATOM, 0, MAX_TARGETS).ok()?.reply().ok()?;
                        // The name requests go out together; their answers are collected after.
                        let cookies: Vec<_> =
                            reply.value32()?.take(MAX_TARGETS as usize).filter_map(|atom| self.conn.get_atom_name(atom).ok()).collect();
                        let names = cookies
                            .into_iter()
                            .filter_map(|cookie| cookie.reply().ok())
                            .filter_map(|name| String::from_utf8(name.name).ok())
                            .collect();
                        return Some((names, reply.bytes_after > 0));
                    }
                    Some(_) => {}
                    None => std::thread::sleep(Duration::from_millis(1)),
                }
            }
            None
        }
    }

    /// A hidden window the selection's owner writes a conversion into.
    struct Reader {
        conn: RustConnection,
        window: Window,
        clipboard: Atom,
        property: Atom,
        deadline: Instant,
    }

    impl Reader {
        fn new() -> Option<Self> {
            let (conn, screen) = RustConnection::connect(None).ok()?;
            let root = conn.setup().roots.get(screen)?.root;
            let window = conn.generate_id().ok()?;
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
            let (clipboard, property) = (atom(&conn, b"CLIPBOARD")?, atom(&conn, b"CRAFT_CLIPBOARD_PASTE")?);
            Some(Self { conn, window, clipboard, property, deadline: Instant::now() + READ_WAIT })
        }

        /// The selection converted to `target`, read as at most one unit past `cap` bytes so a
        /// larger value shows in its length or `bytes_after`; `None` when the owner refuses or
        /// doesn't answer in time.
        fn convert(&self, target: Atom, cap: usize) -> Option<GetPropertyReply> {
            self.conn.convert_selection(self.window, self.clipboard, target, self.property, CURRENT_TIME).ok()?;
            self.conn.flush().ok()?;
            loop {
                // Checked every time round, so a stream of other events can't keep us here.
                if Instant::now() >= self.deadline {
                    return None;
                }
                match self.conn.poll_for_event().ok()? {
                    Some(Event::SelectionNotify(event)) if event.requestor == self.window => {
                        if event.property == NONE {
                            return None;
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
        /// deleting each piece asks for the next; an empty piece ends the transfer. `Ok(None)` when
        /// the owner stops sending or exceeds `pieces_wait`.
        fn pieces(&self, cap: usize, limit: u64, pieces_wait: Duration) -> Result<Option<Vec<u8>>, ClipboardError> {
            let mut out = Vec::new();
            let end = Instant::now() + pieces_wait;
            loop {
                if Instant::now() >= end {
                    log::debug!("the clipboard owner took too long sending its content in pieces");
                    return Ok(None);
                }
                let wait = end.min(Instant::now() + READ_WAIT);
                loop {
                    if Instant::now() >= wait {
                        log::debug!("the clipboard owner stopped sending its content in pieces");
                        return Ok(None);
                    }
                    match self.conn.poll_for_event() {
                        Ok(Some(Event::PropertyNotify(event)))
                            if event.window == self.window && event.atom == self.property && event.state == Property::NEW_VALUE =>
                        {
                            break;
                        }
                        Ok(Some(_)) => {}
                        Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                        Err(_) => return Ok(None),
                    }
                }
                // In 32-bit units, one past what still fits, so a larger piece shows in `bytes_after`.
                let units = u32::try_from(cap.saturating_sub(out.len()) / 4 + 1).unwrap_or(u32::MAX);
                let Some(reply) =
                    self.conn.get_property(true, self.window, self.property, AtomEnum::ANY, 0, units).ok().and_then(|cookie| cookie.reply().ok())
                else {
                    return Ok(None);
                };
                match super::add_piece(&mut out, &reply.value, usize::try_from(reply.bytes_after).unwrap_or(usize::MAX), cap) {
                    super::Piece::More => {}
                    super::Piece::Done => return Ok(Some(out)),
                    super::Piece::TooLarge => return Err(ClipboardError::TooLarge { limit }),
                }
            }
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            let _ = self.conn.destroy_window(self.window);
            let _ = self.conn.flush();
        }
    }

    /// The CLIPBOARD selection as `target`, at most `limit` bytes. Copies too large to send at
    /// once arrive in pieces (INCR), read as [`Reader::pieces`] says within `pieces_wait`.
    pub(super) fn read(target: &str, limit: u64, pieces_wait: Duration) -> Result<Option<Vec<u8>>, ClipboardError> {
        let cap = usize::try_from(limit).unwrap_or(usize::MAX);
        let Some(reader) = Reader::new() else { return Ok(None) };
        let (Some(target), Some(incr)) = (atom(&reader.conn, target.as_bytes()), atom(&reader.conn, b"INCR")) else { return Ok(None) };
        let Some(reply) = reader.convert(target, cap) else { return Ok(None) };
        if reply.type_ == incr {
            return reader.pieces(cap, limit, pieces_wait);
        }
        if !super::complete(reply.value.len(), usize::try_from(reply.bytes_after).unwrap_or(usize::MAX), cap) {
            return Err(ClipboardError::TooLarge { limit });
        }
        Ok(Some(reply.value))
    }
}
