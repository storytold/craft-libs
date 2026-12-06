//! The offer on Windows.
//!
//! arboard writes first and empties the clipboard; the formats it doesn't hold are added after
//! it without emptying, each with `clipboard-win`, SVG markup among them, and the owner marker last.

use std::num::{NonZeroU32, NonZeroUsize};

use clipboard_win::{Clipboard, EnumFormats, formats as cf, raw};

use super::{Plan, Primary, arboard_write, read_padded, read_stable, wrap_cf_html};
use crate::clipboard::dib::{Copied, Decoded, opaque_bmp, png_image, read_dibs, read_result};
use crate::clipboard::types::{ClipboardError, ClipboardImage, HTML, MATHML, PNG, RTF, SVG, TEXT, URI_LIST};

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
    state.unmarked = !add(OWNER_FORMAT, owner);
    Ok(index)
}

pub(super) fn rtf(_state: &mut State, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    read_registered(RTF_FORMAT, limit)
}

/// A clipboard block can be larger than the bytes put in it, so the block is read as
/// [`read_padded`] says.
pub(super) fn encoded(_state: &mut State, mime: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let name = match mime {
        SVG => SVG_FORMAT,
        PNG => PNG_FORMAT,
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

/// The bytes of the registered format `name`, at most `limit` of them.
fn read_registered(name: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let Some(format) = register(name) else { return Ok(None) };
    let _open = open()?;
    if !raw::is_format_avail(format) {
        return Ok(None);
    }
    // Checked before the copy, so a hostile owner's size never becomes an allocation.
    let Some(size) = raw::size(format) else { return Ok(None) };
    if size.get() as u64 > limit {
        return Err(ClipboardError::TooLarge { limit });
    }
    let mut out = Vec::new();
    raw::get_vec(format, &mut out).map_err(|error| ClipboardError::Other(error.to_string()))?;
    Ok(Some(out))
}

/// The MIME type a format is read as, for [`formats`]; `None` for formats nothing reads.
fn mime(format: u32, name: Option<&str>) -> Option<&'static str> {
    match format {
        cf::CF_UNICODETEXT => Some(TEXT),
        cf::CF_HDROP => Some(URI_LIST),
        cf::CF_DIB | cf::CF_DIBV5 => Some(PNG),
        _ => match name? {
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
