//! The offer on Windows.
//!
//! A write opens the clipboard once, empties it and sets every format of every part ([`win_formats::formats`]), then
//! the owner marker. Copied files are written by arboard (`CF_HDROP`), which empties the clipboard itself; the other
//! formats are then added beside them in a second opening.
//!
//! A read checks the size the clipboard gives for a block before copying it: an enhanced metafile's
//! records, EPS, text and the file list. Text and the file list are read here rather than through
//! arboard, so the check and the copy happen in one opening of the clipboard; the list's names are
//! counted in its block before any is copied.

use std::path::PathBuf;

use std::num::{NonZeroU32, NonZeroUsize};

use clipboard_win::{Clipboard, EnumFormats, formats as cf, raw};

use super::win_formats::{self, Format, HTML_FORMAT, MATHML_FORMATS, PNG_FORMAT, RTF_FORMAT, SVG_FORMAT};
use super::{MAX_FILE_LIST_BYTES, Plan, drop_files_within, read_enhmetafile_with, read_padded, read_stable, utf16_prefix, utf16_text};
use crate::clipboard::backend::system_error;
use crate::clipboard::dib::{Copied, Decoded, png_image, read_dibs, read_result};
use crate::clipboard::types::{ClipboardError, ClipboardImage, EMF, EPS, HTML, MATHML, PNG, RTF, SVG, TEXT, URI_LIST};

/// The registered format the owner marker goes under.
const OWNER_FORMAT: &str = "Craft Clipboard Owner";
/// The registered formats EPS is read from, the first one held first.
const EPS_FORMATS: [&str; 2] = ["Encapsulated PostScript", EPS];
/// Most formats looked at.
const MAX_FORMATS: usize = 64;

/// The owner marker is on the clipboard itself; only a write that couldn't add it is recorded.
pub(super) struct State {
    unmarked: bool,
}

impl State {
    pub(super) fn new() -> Self {
        Self { unmarked: false }
    }

    /// Emptying the clipboard removes the marker with everything else.
    pub(super) fn forget(&mut self) {
        self.unmarked = false;
    }
}

fn open() -> Result<Clipboard, ClipboardError> {
    Clipboard::new_attempts(10).map_err(|_| ClipboardError::Busy)
}

fn register(name: &str) -> Option<u32> {
    raw::register_format(name).map(|format| format.get())
}

/// Sets `bytes` under `format` beside what the open clipboard holds.
fn set(format: Format<'_>, bytes: &[u8]) -> Result<(), String> {
    let id = match format {
        Format::Standard(id) => id,
        Format::Registered(name) => register(name).ok_or_else(|| format!("couldn't register {name}"))?,
    };
    raw::set_without_clear(id, bytes).map_err(|error| format!("{format:?}: {error}"))
}

/// Adds `bytes` under the registered format `name` beside what is there; one that can't be added is logged. Whether
/// it was added.
fn add(name: &str, bytes: &[u8]) -> bool {
    set(Format::Registered(name), bytes).inspect_err(|error| log::warn!("clipboard: {error}")).is_ok()
}

pub(super) fn write(handle: &mut arboard::Clipboard, state: &mut State, plan: &Plan<'_>, owner: &[u8]) -> Result<usize, ClipboardError> {
    // Every format's bytes are made before the clipboard is opened, so it is held open only for the writes.
    let parts: Vec<_> = plan.parts.iter().map(|part| (part.index, win_formats::formats(&part.content))).collect();
    // Until the marker is on the clipboard, `owns` can't tell and the caller compares content.
    state.unmarked = true;
    let mut first = None;
    let _open = match plan.files() {
        Some((index, paths)) => {
            handle.set().file_list(paths).map_err(system_error)?;
            first = Some(index);
            let written = raw::seq_num();
            let open = match open() {
                Ok(open) => open,
                Err(error) => {
                    log::warn!("clipboard: couldn't open it to add formats beside the file list: {error}");
                    return Ok(index);
                }
            };
            // Another app wrote after arboard's file list: its contents get none of ours.
            if raw::seq_num() != written {
                log::warn!("clipboard: changed by another app before the formats beside the file list were added");
                return Ok(index);
            }
            open
        }
        None => {
            let open = open()?;
            raw::empty().map_err(|error| ClipboardError::Other(error.to_string()))?;
            open
        }
    };
    let mut failed = None;
    for (index, formats) in &parts {
        for (format, bytes) in formats {
            match set(*format, bytes) {
                Ok(()) => first = Some(first.map_or(*index, |first: usize| first.min(*index))),
                Err(error) => {
                    log::warn!("clipboard: {error}");
                    failed = Some(error);
                }
            }
        }
    }
    let Some(first) = first else { return Err(failed.map_or(ClipboardError::NoFormat, ClipboardError::Other)) };
    state.unmarked = !add(OWNER_FORMAT, owner);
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
        EPS => return read_padded(mime, limit, |padded| read_first_registered(&EPS_FORMATS, padded)),
        _ => return Ok(None),
    };
    read_padded(mime, limit, |padded| read_registered(name, padded))
}

/// Reads PNG, then `CF_DIBV5` and `CF_DIB`, with at most `limit` bytes of RGBA pixels.
/// Makes up to three attempts when the clipboard sequence changes, and is `Busy` when it changed
/// during all three.
pub(super) fn read_image(_state: &mut State, limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
    read_stable(|| {
        let sequence = raw::seq_num();
        let mut changed = false;
        let read = read_image_once(limit, sequence, &mut changed);
        (read, changed || raw::seq_num() != sequence)
    })
}

fn read_image_once(limit: u64, sequence: Option<NonZeroU32>, changed: &mut bool) -> Result<Option<ClipboardImage>, ClipboardError> {
    let mut too_large = false;
    let mut present = false;
    if let Some(format) = register(PNG_FORMAT) {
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
            HTML_FORMAT => Some(HTML),
            PNG_FORMAT => Some(PNG),
            SVG_FORMAT => Some(SVG),
            RTF_FORMAT => Some(RTF),
            name if MATHML_FORMATS.contains(&name) => Some(MATHML),
            _ => None,
        },
    }
}

/// The registered and standard names of the formats on offer, and the MIME type of each format
/// a read takes. No content is read.
pub(super) fn formats(_state: &mut State) -> Vec<String> {
    let Ok(_open) = open() else { return Vec::new() };
    let mut names = Vec::new();
    for format in EnumFormats::new().take(MAX_FORMATS) {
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
        _ => return None,
    };
    let Some(format) = register(name) else { return Some(false) };
    Some(raw::is_format_avail(format))
}

pub(super) fn owns(state: &mut State, owner: &[u8]) -> Option<bool> {
    if state.unmarked {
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
