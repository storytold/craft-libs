//! The offer on Windows.
//!
//! arboard writes first and empties the clipboard; the formats it doesn't hold are added after
//! it without emptying, each with `clipboard-win`, SVG markup among them, and the owner marker last.
//!
//! A read checks the size the clipboard gives for a block before copying it: an enhanced metafile's
//! records, EPS, text and the file list. Text and the file list are read here rather than through
//! arboard, so the check and the copy happen in one opening of the clipboard; the list's names are
//! counted in its block before any is copied.

use std::path::PathBuf;

use std::num::{NonZeroU32, NonZeroUsize};

use clipboard_win::{Clipboard, EnumFormats, formats as cf, raw};

use super::{
    MAX_FILE_LIST_BYTES, Plan, Primary, arboard_write, drop_files_within, read_enhmetafile_with, read_padded, read_stable, utf16_prefix, utf16_text,
    wrap_cf_html,
};
use crate::clipboard::dib::{Copied, Decoded, opaque_bmp, png_image, read_dibs, read_result};
use crate::clipboard::types::{ClipboardError, ClipboardImage, EMF, EPS, HTML, MATHML, PNG, RTF, SVG, TEXT, URI_LIST, is_custom};

/// The registered format the owner marker goes under.
const OWNER_FORMAT: &str = "Craft Clipboard Owner";
/// RTF's registered format.
const RTF_FORMAT: &str = "Rich Text Format";
/// HTML's registered format (CF_HTML).
const HTML_FORMAT: &str = "HTML Format";
/// The encoded picture's registered format.
const PNG_FORMAT: &str = "PNG";
/// SVG markup's registered format, named by its MIME type as browsers and drawing programs name it.
const SVG_FORMAT: &str = SVG;
/// The clipboard format names for MathML that Windows programs read (W3C MathML 3 §6.2.4; Office
/// reads and writes both).
const MATHML_FORMATS: [&str; 2] = ["MathML", "MathML Presentation"];
/// The registered formats EPS is read from, the first one held first.
const EPS_FORMATS: [&str; 2] = ["Encapsulated PostScript", EPS];
/// Most formats looked at.
const MAX_FORMATS: usize = 64;

/// The owner marker is on the clipboard itself; only a write that couldn't add it is recorded.
pub(super) struct State {
    unmarked: bool,
    /// The registered format names custom types go under, as `(MIME type, name)`; a type not listed goes under its MIME type.
    names: Vec<(String, String)>,
}

impl State {
    pub(super) fn new() -> Self {
        Self { unmarked: false, names: Vec::new() }
    }

    /// Puts the custom type `mime` under the registered format `name`.
    pub(super) fn name_custom(&mut self, mime: &str, name: &str) {
        self.names.retain(|(known, _)| !known.eq_ignore_ascii_case(mime));
        self.names.push((mime.to_owned(), name.to_owned()));
    }

    /// The registered format names of custom types, as `(MIME type, name)`.
    pub(super) fn custom_names(&self) -> Vec<(String, String)> {
        self.names.clone()
    }

    /// The registered format name of the custom type `mime`.
    fn custom_name<'a>(&'a self, mime: &'a str) -> &'a str {
        self.names.iter().find(|(known, _)| known.eq_ignore_ascii_case(mime)).map_or(mime, |(_, name)| name.as_str())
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

/// Adds `bytes` under the registered format `name` beside what is there. A format that can't be
/// added is logged: what arboard wrote still carries the copy. Whether it was added.
fn add(name: &str, bytes: &[u8]) -> bool {
    let Some(format) = register(name) else {
        log::warn!("clipboard: couldn't register {name}");
        return false;
    };
    if let Err(error) = raw::set_without_clear(format, bytes) {
        log::warn!("clipboard: {name}: {error}");
        return false;
    }
    true
}

pub(super) fn write(handle: &mut arboard::Clipboard, state: &mut State, plan: &Plan<'_>, owner: &[u8]) -> Result<usize, ClipboardError> {
    // The bitmap over white is made before arboard publishes, so the clipboard is reopened as soon
    // as arboard closes it. Only a write whose primary part is the picture adds it.
    let opaque = match plan.primary() {
        Some(Primary::Picture) => plan.picture.as_ref().and_then(|picture| opaque_bmp(&picture.pixels)),
        _ => None,
    };
    let (index, primary) = arboard_write(handle, plan)?;
    // Until the marker is on the clipboard, `owns` can't tell and the caller compares content.
    state.unmarked = true;
    let written = raw::seq_num();
    let _open = match open() {
        Ok(open) => open,
        Err(error) => {
            log::warn!("clipboard: couldn't open it to add formats beside arboard's: {error}");
            return Ok(index);
        }
    };
    // Another app wrote between arboard's write and this one: its contents get none of ours.
    if raw::seq_num() != written {
        log::warn!("clipboard: changed by another app before the other formats were added");
        return Ok(index);
    }
    match primary {
        Primary::Rich => {
            if let Some(rtf) = &plan.rtf {
                // NUL-terminated, as is usual.
                let bytes: Vec<u8> = rtf.text.as_bytes().iter().copied().chain(std::iter::once(0)).collect();
                add(RTF_FORMAT, &bytes);
            }
            if let Some(mathml) = &plan.mathml {
                // UTF-16LE text with its terminating NUL, as Windows text formats have.
                let bytes: Vec<u8> = mathml.text.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
                for name in MATHML_FORMATS {
                    add(name, &bytes);
                }
            }
        }
        Primary::Picture => {
            if let Some(picture) = &plan.picture {
                if let Some(png) = picture.png {
                    add(PNG_FORMAT, png);
                }
                // The bitmap over white as `CF_DIB` (the BMP without its 14-byte file header), for apps
                // that read arboard's `CF_DIBV5` alpha as black.
                if let Some(dib) = opaque.as_deref().and_then(|bmp| bmp.get(14..))
                    && let Err(error) = raw::set_without_clear(cf::CF_DIB, dib)
                {
                    log::warn!("clipboard: CF_DIB: {error}");
                }
            }
            if let Some(html) = &plan.html {
                add(HTML_FORMAT, &wrap_cf_html(&html.text));
            }
        }
        // arboard's file list is the whole copy.
        Primary::Files => {}
    }
    // Windows has no standard PDF format, so a PDF is not added.
    if primary != Primary::Files
        && let Some(svg) = plan.encoded.iter().find(|encoded| encoded.mime == SVG)
    {
        add(SVG_FORMAT, svg.data);
    }
    // An app's own types, each under its registered format, beside everything else.
    for custom in &plan.custom {
        add(state.custom_name(custom.mime), custom.data);
    }
    state.unmarked = !add(OWNER_FORMAT, owner);
    Ok(index)
}

/// The bytes of the custom type `mime` under its registered format, at most `limit` of them and as the block holds them.
pub(super) fn custom(state: &mut State, mime: &str, limit: u64, _offered: &mut Option<super::Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    read_registered(state.custom_name(mime), limit)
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
///
/// A format registered under a name given with [`State::name_custom`] (matched ignoring ASCII case, as
/// [`State::custom_name`] matches) also reports its custom MIME type, so `formats` agrees with
/// [`holds_encoded`]. Any other registered name is listed as it is: a custom type nobody named goes under its MIME
/// type, so that name already is the type a read of it asks for.
pub(super) fn formats(state: &mut State) -> Vec<String> {
    let Ok(_open) = open() else { return Vec::new() };
    let mut names = Vec::new();
    for format in EnumFormats::new().take(MAX_FORMATS) {
        let name = raw::format_name_big(format);
        let custom = name
            .as_deref()
            .and_then(|name| state.names.iter().find(|(_, registered)| registered.eq_ignore_ascii_case(name)))
            .map(|(mime, _)| mime.as_str());
        let mime = custom.or_else(|| mime(format, name.as_deref()));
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
pub(super) fn holds_encoded(state: &mut State, mime: &str) -> Option<bool> {
    let name = match mime {
        SVG => SVG_FORMAT,
        PNG => PNG_FORMAT,
        RTF => RTF_FORMAT,
        EMF => return Some(raw::is_format_avail(cf::CF_ENHMETAFILE)),
        EPS => return Some(EPS_FORMATS.into_iter().any(|name| register(name).is_some_and(raw::is_format_avail))),
        mime if is_custom(mime) => state.custom_name(mime),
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
