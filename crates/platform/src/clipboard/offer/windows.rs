//! The offer on Windows.
//!
//! A write opens the clipboard once, empties it (`EmptyClipboard`), sets every format of every part
//! ([`win_formats::formats`]), the file list as `CF_HDROP` among them, and last the owner marker. Nothing else writes
//! to the clipboard in that opening.
//!
//! A read checks the size the clipboard gives for a block before copying it: an enhanced metafile's
//! records, EPS, text and the file list. Text and the file list are read here rather than through
//! arboard, so the check and the copy happen in one opening of the clipboard; the list's names are
//! counted in its block before any is copied.

use std::cell::Cell;
use std::marker::PhantomData;
use std::num::{NonZeroU32, NonZeroUsize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use clipboard_win::{Clipboard, EnumFormats, formats as cf, raw};

use super::win_formats::{self, Format, HTML_FORMAT, MATHML_FORMATS, PDF_FORMATS, PNG_FORMAT, RTF_FORMAT, SVG_FORMAT, app_format, app_mime};
use super::{MAX_FILE_LIST_BYTES, Plan, drop_files_within, read_enhmetafile_with, read_padded, read_stable, utf16_prefix, utf16_text};
use crate::clipboard::dib::{Copied, Decoded, png_image, read_dibs, read_result};
use crate::clipboard::types::{ClipboardError, ClipboardImage, EMF, EPS, HTML, MATHML, PDF, PNG, RTF, SVG, TEXT, URI_LIST};

/// The registered format the owner marker goes under.
const OWNER_FORMAT: &str = "Craft Clipboard Owner";
/// The registered formats EPS is read from, the first one held first.
const EPS_FORMATS: [&str; 2] = ["Encapsulated PostScript", EPS];
/// Most formats looked at.
const MAX_FORMATS: usize = 64;

/// Whether this process's last write, by any `SystemClipboard` of the process, couldn't add the owner marker. The
/// marker is on the clipboard itself, so only that is recorded.
static UNMARKED: AtomicBool = AtomicBool::new(false);

pub(in crate::clipboard) fn sequence() -> Option<u64> {
    raw::seq_num().map(|sequence| u64::from(sequence.get()))
}

/// The clipboard needs no state of its own: the clipboard and [`UNMARKED`] are the process's.
pub(super) struct State;

impl State {
    pub(super) fn new() -> Self {
        Self
    }

    /// Emptying the clipboard removes the marker with everything else.
    pub(super) fn forget(&mut self) {
        UNMARKED.store(false, Ordering::Relaxed);
    }
}

thread_local! {
    /// Whether a [`ClipboardSession`] holds the clipboard open on this thread.
    static SESSION: Cell<bool> = const { Cell::new(false) };
}

/// The clipboard opened for one call, closed when it is dropped; `None` while a [`ClipboardSession`] holds the
/// clipboard open on this thread, and the call uses that opening.
fn open() -> Result<Option<Clipboard>, ClipboardError> {
    if in_session() {
        return Ok(None);
    }
    Clipboard::new_attempts(OPEN_ATTEMPTS).map(Some).map_err(|_| ClipboardError::Busy)
}

/// How many more times a read tries to open the clipboard while another app holds it; clipboard-win sleeps 5 ms
/// between tries.
const OPEN_ATTEMPTS: usize = 10;

/// Whether a [`ClipboardSession`] holds the clipboard open on this thread.
pub(in crate::clipboard) fn in_session() -> bool {
    SESSION.get()
}

/// The clipboard held open on the thread that opened it, until the session is dropped (Windows).
///
/// While it is held, every read and write of a [`SystemClipboard`](crate::clipboard::SystemClipboard) on that
/// thread uses this opening instead of opening and closing the clipboard itself, and other apps can't open the
/// clipboard, so the reads made in one session see one clipboard: no other copy lands between them. The owner can
/// still render a format it offered when that format is read, which advances the clipboard's sequence number. The
/// clipboard's own calls (`GetClipboardData`, `EnumClipboardFormats`) work for the caller too while the session
/// lasts. Reads and clears that go through arboard (HTML, clearing the clipboard) open the clipboard themselves and
/// would end the session's opening, so they fail as `Busy` while a session is held.
///
/// Keep a session short: no other app can copy or paste while it lasts.
pub struct ClipboardSession {
    _open: Clipboard,
    /// A session belongs to the thread that opened it.
    _thread: PhantomData<*const ()>,
}

impl ClipboardSession {
    /// Opens the clipboard on this thread, trying as often as a single read does. `Busy` when another app holds it
    /// open, or when this thread already holds a session.
    pub fn open() -> Result<Self, ClipboardError> {
        Self::open_attempts(OPEN_ATTEMPTS)
    }

    /// As [`open`](Self::open), retrying at most `attempts` more times (5 ms apart) while another app holds the
    /// clipboard; 0 tries once. A caller with its own time budget retries between its own deadline checks.
    pub fn open_attempts(attempts: usize) -> Result<Self, ClipboardError> {
        if in_session() {
            return Err(ClipboardError::Busy);
        }
        let open = Clipboard::new_attempts(attempts).map_err(|_| ClipboardError::Busy)?;
        SESSION.set(true);
        Ok(Self { _open: open, _thread: PhantomData })
    }
}

impl Drop for ClipboardSession {
    fn drop(&mut self) {
        // The clipboard closes after this, when `_open` drops.
        SESSION.set(false);
    }
}

fn register(name: &str) -> Option<u32> {
    raw::register_format(name).map(|format| format.get())
}

/// A format ready to be set: the format, its number and its bytes, or the metafile made from its bytes.
enum Ready<'a> {
    Bytes(Format<'a>, u32, &'a [u8]),
    Metafile(craft_win32::EnhMetafile),
}

/// `bytes` under `format`, ready to be set: a registered format's number is looked up and a metafile is made.
fn prepare<'a>(format: Format<'a>, bytes: &'a [u8]) -> Result<Ready<'a>, String> {
    Ok(match format {
        Format::Standard(id) => Ready::Bytes(format, id, bytes),
        Format::Registered(name) => Ready::Bytes(format, register(name).ok_or_else(|| format!("couldn't register {name}"))?, bytes),
        Format::EnhMetafile => Ready::Metafile(craft_win32::EnhMetafile::from_bytes(bytes).map_err(|error| format!("{format:?}: {error}"))?),
    })
}

/// Sets a prepared format beside what the open clipboard holds.
fn set(ready: Ready<'_>) -> Result<(), String> {
    match ready {
        Ready::Bytes(format, id, bytes) => raw::set_without_clear(id, bytes).map_err(|error| format!("{format:?}: {error}")),
        Ready::Metafile(metafile) => metafile.set_clipboard().map_err(|error| format!("{:?}: {error}", Format::EnhMetafile)),
    }
}

/// Adds `bytes` under the registered format `name` beside what is there; one that can't be added is logged. Whether
/// it was added.
fn add(name: &str, bytes: &[u8]) -> bool {
    prepare(Format::Registered(name), bytes).and_then(set).inspect_err(|error| log::warn!("clipboard: {error}")).is_ok()
}

pub(super) fn write(_state: &mut State, plan: &Plan<'_>, owner: &[u8]) -> Result<usize, ClipboardError> {
    // Every format's bytes, number and metafile are made before the clipboard is opened, so it is held open only for
    // the writes, and a write with nothing that can be set leaves the clipboard as it was.
    let formats: Vec<_> = win_formats::plan_formats(plan);
    let mut sets = Vec::new();
    let mut ready = Vec::new();
    for (index, format, bytes) in &formats {
        match prepare(*format, bytes) {
            Ok(format) => ready.push((*index, format)),
            Err(error) => {
                log::warn!("clipboard: {error}");
                sets.push((*index, Err(error)));
            }
        }
    }
    if ready.is_empty() {
        // Nothing was set: the error of the last format tried, or `NoFormat`.
        return super::first_written(&sets);
    }
    let _open = open()?;
    raw::empty().map_err(|error| ClipboardError::Other(error.to_string()))?;
    // Until the marker is on the clipboard, `owns` can't tell and the caller compares content.
    UNMARKED.store(true, Ordering::Relaxed);
    for (index, format) in ready {
        let result = set(format);
        if let Err(error) = &result {
            log::warn!("clipboard: {error}");
        }
        sets.push((index, result));
    }
    let first = super::first_written(&sets)?;
    UNMARKED.store(!add(OWNER_FORMAT, owner), Ordering::Relaxed);
    Ok(first)
}

pub(super) fn rtf(_state: &mut State, limit: u64, _offered: &mut Option<super::Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    read_registered(RTF_FORMAT, limit)
}

/// A clipboard block can be larger than the bytes put in it, so the block is read as
/// [`read_padded`] says.
pub(super) fn encoded(_state: &mut State, mime: &str, limit: u64, _offered: &mut Option<super::Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    let name = match mime {
        SVG => SVG_FORMAT,
        PNG => PNG_FORMAT,
        EMF => return read_enhmetafile(limit),
        PDF => return read_padded(mime, limit, |padded| read_first_registered(&PDF_FORMATS, padded)),
        EPS => return read_padded(mime, limit, |padded| read_first_registered(&EPS_FORMATS, padded)),
        _ => return Ok(None),
    };
    read_padded(mime, limit, |padded| read_registered(name, padded))
}

/// The open clipboard prevents another write while both formats are inspected.
pub(super) fn read_marked(state: &mut State, mime: &str, marker: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let _session = if in_session() { None } else { Some(ClipboardSession::open()?) };
    if holds_encoded(state, marker) != Some(true) {
        return Ok(None);
    }
    encoded(state, mime, limit, &mut None)
}

/// The bytes of the app type `mime` under its registered format ([`app_format`]), at most `limit` of them. The block
/// can be larger than the bytes put in it, so it is read as [`read_padded`] says.
pub(super) fn app(_state: &mut State, mime: &str, limit: u64, _offered: &mut Option<super::Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    let Some(name) = app_format(mime) else { return Ok(None) };
    read_padded(mime, limit, |padded| read_registered(name, padded))
}

/// Reads PNG, then `CF_DIBV5` and `CF_DIB`, with at most `limit` bytes of RGBA pixels.
/// Makes up to three attempts when the clipboard sequence changes, and is `Busy` when it changed
/// during all three.
pub(super) fn read_image(_state: &mut State, limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
    read_bitmap(limit, true)
}

pub(super) fn read_dib_image(limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
    read_bitmap(limit, false)
}

fn read_bitmap(limit: u64, include_png: bool) -> Result<Option<ClipboardImage>, ClipboardError> {
    read_stable(|| {
        let sequence = raw::seq_num();
        let mut changed = false;
        let read = read_image_once(limit, sequence, &mut changed, include_png);
        (read, changed || raw::seq_num() != sequence)
    })
}

fn read_image_once(
    limit: u64,
    sequence: Option<NonZeroU32>,
    changed: &mut bool,
    include_png: bool,
) -> Result<Option<ClipboardImage>, ClipboardError> {
    let mut too_large = false;
    let mut present = false;
    if include_png && let Some(format) = register(PNG_FORMAT) {
        // Encoded PNGs can use 16 bits per channel and include headers and padding.
        let clipboard = open()?;
        let png = copy_bitmap(format, limit.saturating_mul(3).saturating_add(65_536));
        drop(clipboard);
        match png {
            Copied::Bytes(png) => {
                present = true;
                match png_image(&png, limit) {
                    Decoded::Image(image) => return Ok(Some(image)),
                    Decoded::TooLarge => too_large = true,
                    Decoded::Unreadable => {}
                }
            }
            Copied::TooLarge => too_large = true,
            Copied::Unreadable => present = true,
            Copied::Missing => {}
        }
    }
    let mut busy = None;
    let read = read_dibs(limit, |format, limit| {
        let _open = match open() {
            Ok(open) => open,
            Err(error) => {
                busy = Some(error);
                return Copied::Missing;
            }
        };
        if *changed || raw::seq_num() != sequence {
            *changed = true;
            return Copied::Missing;
        }
        // Allow headers, color tables, masks, and allocation padding beside the pixels.
        let dib = copy_bitmap(format, limit.saturating_add(65_536));
        present |= !matches!(&dib, Copied::Missing);
        dib
    });
    read_result(read, too_large, present, busy, limit)
}

/// Copies a bitmap block while the clipboard is open, up to `limit` bytes.
fn copy_bitmap(format: u32, limit: u64) -> Copied {
    if !raw::is_format_avail(format) {
        return Copied::Missing;
    }
    match raw::size(format).map(NonZeroUsize::get) {
        None => Copied::Unreadable,
        Some(size) if size as u64 > limit => Copied::TooLarge,
        Some(_) => {
            let mut bytes = Vec::new();
            match raw::get_vec(format, &mut bytes) {
                Ok(_) => Copied::Bytes(bytes),
                Err(_) => Copied::Unreadable,
            }
        }
    }
}

/// The enhanced metafile the clipboard holds, as the bytes of an EMF file, at most `limit` of them; its size is
/// asked first and nothing is copied when it is 0 or over `limit`. A metafile that cannot be retrieved gives `Ok(None)`
/// ([`read_enhmetafile_with`]).
fn read_enhmetafile(limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let _open = open()?;
    if !raw::is_format_avail(cf::CF_ENHMETAFILE) {
        return Ok(None);
    }
    // `_open` keeps the clipboard open for both calls, so both read the same metafile.
    read_enhmetafile_with(craft_win32::clipboard_enhmetafile_bits, limit)
}

/// The clipboard's text (`CF_UNICODETEXT`) up to its first NUL, at most `limit` bytes of UTF-8. Only the start of
/// the block that could hold that much is copied ([`utf16_prefix`]).
pub(super) fn text(_state: &mut State, limit: u64) -> Result<Option<String>, ClipboardError> {
    let _open = open()?;
    if !raw::is_format_avail(cf::CF_UNICODETEXT) {
        return Ok(None);
    }
    let Some(size) = raw::size(cf::CF_UNICODETEXT) else { return Ok(None) };
    let mut prefix = vec![0; utf16_prefix(size.get(), limit)];
    let copied = raw::get(cf::CF_UNICODETEXT, &mut prefix).map_err(|error| ClipboardError::Other(error.to_string()))?;
    prefix.truncate(copied);
    utf16_text(&prefix, size.get(), limit).map(Some)
}

/// The copied files (`CF_HDROP`). The block is copied only when the size the clipboard gives for it is at most
/// [`MAX_FILE_LIST_BYTES`], and its header and names are counted in the copy before any name is read
/// ([`drop_files_within`]): `TooLarge` when the block is larger than [`MAX_FILE_LIST_BYTES`], `TooManyFiles` when it
/// names more than `limit` files, and
/// `Ok(None)` when the block cannot be read, is not a whole list, or its paths cannot be read.
pub(super) fn files(_state: &mut State, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
    let _open = open()?;
    if !raw::is_format_avail(cf::CF_HDROP) {
        return Ok(None);
    }
    let Some(size) = raw::size(cf::CF_HDROP) else { return Ok(None) };
    if size.get() > MAX_FILE_LIST_BYTES {
        return Err(ClipboardError::TooLarge { limit: MAX_FILE_LIST_BYTES as u64 });
    }
    let mut block = Vec::new();
    if raw::get_vec(cf::CF_HDROP, &mut block).is_err() {
        return Ok(None);
    }
    match drop_files_within(&block, limit) {
        Some(true) => {}
        Some(false) => return Err(ClipboardError::TooManyFiles { limit }),
        None => return Ok(None),
    }
    let mut files = Vec::new();
    if raw::get_file_list_path(&mut files).is_err() {
        return Ok(None);
    }
    Ok((!files.is_empty()).then_some(files))
}

/// The bytes of the registered format `name`, at most `limit` of them.
fn read_registered(name: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    read_first_registered(&[name], limit)
}

/// The bytes of the first of the registered formats `names` the clipboard holds, chosen and read in one opening of
/// the clipboard, at most `limit` of them. A held format whose block cannot be read is passed over for the next one;
/// the last read error is returned when none can be read.
fn read_first_registered(names: &[&str], limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let formats: Vec<u32> = names.iter().filter_map(|name| register(name)).collect();
    let _open = open()?;
    let mut failed = None;
    for format in formats.into_iter().filter(|&format| raw::is_format_avail(format)) {
        // Checked before the copy, so a hostile owner's size never becomes an allocation.
        let Some(size) = raw::size(format) else { continue };
        if size.get() as u64 > limit {
            return Err(ClipboardError::TooLarge { limit });
        }
        let mut out = Vec::new();
        match raw::get_vec(format, &mut out) {
            Ok(_) => return Ok(Some(out)),
            Err(error) => failed = Some(ClipboardError::Other(error.to_string())),
        }
    }
    failed.map_or(Ok(None), Err)
}

/// The MIME type a format is read as, for [`formats`]; `None` for formats nothing reads.
fn mime(format: u32, name: Option<&str>) -> Option<&'static str> {
    match format {
        cf::CF_UNICODETEXT => Some(TEXT),
        cf::CF_HDROP => Some(URI_LIST),
        cf::CF_DIB | cf::CF_DIBV5 => Some(PNG),
        cf::CF_ENHMETAFILE => Some(EMF),
        _ => match name? {
            name if EPS_FORMATS.iter().any(|format| format.eq_ignore_ascii_case(name)) => Some(EPS),
            name if PDF_FORMATS.iter().any(|format| format.eq_ignore_ascii_case(name)) => Some(PDF),
            HTML_FORMAT => Some(HTML),
            PNG_FORMAT => Some(PNG),
            SVG_FORMAT => Some(SVG),
            RTF_FORMAT => Some(RTF),
            name if MATHML_FORMATS.contains(&name) => Some(MATHML),
            name => app_mime(name),
        },
    }
}

/// The registered and standard names of the formats on offer, and the MIME type of each format
/// a read takes. No content is read.
pub(super) fn formats(_state: &mut State) -> Vec<String> {
    let Ok(_open) = open() else { return Vec::new() };
    names_of(EnumFormats::new().take(MAX_FORMATS))
}

/// What [`formats`] lists, when that is all the clipboard holds: `None` when it holds more than [`MAX_FORMATS`], or
/// can't be opened, as while another app keeps it open.
pub(super) fn lists_all() -> Option<Vec<String>> {
    let _open = open().ok()?;
    all_listed(EnumFormats::new()).map(|held| names_of(held.into_iter()))
}

/// All of `held`, or `None` when they are more than [`MAX_FORMATS`]. `held` is not asked again once it has ended: an
/// ended `EnumFormats` starts over.
pub(super) fn all_listed(held: impl Iterator<Item = u32>) -> Option<Vec<u32>> {
    let listed: Vec<u32> = held.take(MAX_FORMATS + 1).collect();
    (listed.len() <= MAX_FORMATS).then_some(listed)
}

/// The names and types of `formats`, while the clipboard is open.
fn names_of(formats: impl Iterator<Item = u32>) -> Vec<String> {
    let mut names = Vec::new();
    for format in formats {
        let name = raw::format_name_big(format);
        let mime = mime(format, name.as_deref());
        names.extend(name);
        if let Some(mime) = mime
            && !names.iter().any(|offered| offered == mime)
        {
            names.push(mime.to_owned());
        }
    }
    names
}

/// Whether the clipboard holds the registered format [`encoded`] (or [`rtf`]) reads `mime` from, asked of that format
/// alone, so a format past the first [`MAX_FORMATS`] that [`formats`] lists is still found. `None` for any other type.
pub(super) fn holds_encoded(_state: &mut State, mime: &str) -> Option<bool> {
    let name = match mime {
        SVG => SVG_FORMAT,
        PNG => PNG_FORMAT,
        RTF => RTF_FORMAT,
        EMF => return Some(raw::is_format_avail(cf::CF_ENHMETAFILE)),
        EPS => return Some(EPS_FORMATS.into_iter().any(|name| register(name).is_some_and(raw::is_format_avail))),
        PDF => return Some(PDF_FORMATS.into_iter().any(|name| register(name).is_some_and(raw::is_format_avail))),
        mime => app_format(mime)?,
    };
    let Some(format) = register(name) else { return Some(false) };
    Some(raw::is_format_avail(format))
}

pub(super) fn owns(_state: &mut State, owner: &[u8]) -> Option<bool> {
    if UNMARKED.load(Ordering::Relaxed) {
        return None;
    }
    let format = register(OWNER_FORMAT)?;
    let _open = open().ok()?;
    if !raw::is_format_avail(format) {
        return Some(false);
    }
    // A marker longer than ours is another process's; it is never copied.
    if raw::size(format).is_some_and(|size| size.get() > owner.len()) {
        return Some(false);
    }
    let mut out = Vec::new();
    raw::get_vec(format, &mut out).ok()?;
    Some(out == owner)
}
