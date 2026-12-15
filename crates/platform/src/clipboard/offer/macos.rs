//! The offer on macOS.
//!
//! arboard writes first (it clears the pasteboard); the types it doesn't hold are added to the
//! item it wrote, SVG and PDF included. The pasteboard's change count after the write tells a later
//! call whether the copy is still ours, so no marker is written.

use objc2_app_kit::NSPasteboard;
use objc2_foundation::{NSData, NSString};

use super::pasteboard::{MATHML_TYPES, PNG_TYPE, RTF_TYPE, mime, pasteboard_type};
use super::{Plan, Primary, arboard_write};
use crate::clipboard::types::{ClipboardError, RTF, is_custom};

/// Most types looked at.
const MAX_TYPES: usize = 128;

/// The pasteboard's change count recorded after this process's last write.
pub(super) struct State {
    change: Option<isize>,
}

impl State {
    pub(super) fn new() -> Self {
        Self { change: None }
    }

    /// Nothing this process wrote is on offer any more.
    pub(super) fn forget(&mut self) {
        self.change = None;
    }
}

pub(super) fn write(handle: &mut arboard::Clipboard, state: &mut State, plan: &Plan<'_>, _owner: &[u8]) -> Result<usize, ClipboardError> {
    let (index, primary) = arboard_write(handle, plan)?;
    let board = NSPasteboard::generalPasteboard();
    // A type that can't be added is logged: what arboard wrote still carries the copy.
    let data = |name: &str, bytes: &[u8]| {
        if !board.setData_forType(Some(&NSData::with_bytes(bytes)), &NSString::from_str(name)) {
            log::warn!("clipboard: couldn't add {name}");
        }
    };
    let string = |name: &str, text: &str| {
        if !board.setString_forType(&NSString::from_str(text), &NSString::from_str(name)) {
            log::warn!("clipboard: couldn't add {name}");
        }
    };
    match primary {
        Primary::Rich => {
            if let Some(rtf) = &plan.rtf {
                data(RTF_TYPE, rtf.text.as_bytes());
            }
            if let Some(mathml) = &plan.mathml {
                for name in MATHML_TYPES {
                    string(name, &mathml.text);
                }
            }
        }
        Primary::Picture => {
            if let Some(png) = plan.picture.as_ref().and_then(|picture| picture.png) {
                data(PNG_TYPE, png);
            }
            if let Some(html) = &plan.html {
                string("public.html", &html.text);
            }
        }
        // arboard's file list is the whole copy.
        Primary::Files => {}
    }
    if primary != Primary::Files {
        for encoded in &plan.encoded {
            data(pasteboard_type(encoded.mime).unwrap_or(encoded.mime), encoded.data);
        }
    }
    // An app's own types go under their MIME type as the pasteboard type, beside everything else.
    for custom in &plan.custom {
        data(custom.mime, custom.data);
    }
    state.change = Some(board.changeCount());
    Ok(index)
}

/// The pasteboard's data of type `name`, at most `limit` bytes of it.
fn read_type(name: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let Some(data) = NSPasteboard::generalPasteboard().dataForType(&NSString::from_str(name)) else { return Ok(None) };
    if data.len() as u64 > limit {
        return Err(ClipboardError::TooLarge { limit });
    }
    Ok(Some(data.to_vec()))
}

/// The pasteboard's data of the custom type `mime`, at most `limit` bytes of it.
pub(super) fn custom(_state: &mut State, mime: &str, limit: u64, _offered: &mut Option<super::Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    read_type(mime, limit)
}

pub(super) fn rtf(_state: &mut State, limit: u64, _offered: &mut Option<super::Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    read_type(RTF_TYPE, limit)
}

pub(super) fn encoded(_state: &mut State, mime: &str, limit: u64, _offered: &mut Option<super::Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    match pasteboard_type(mime) {
        Some(name) => read_type(name, limit),
        None => Ok(None),
    }
}

/// The pasteboard's types, and the MIME type of each a read takes. `types` lists the formats on
/// offer; no item's data is fetched.
pub(super) fn formats(_state: &mut State) -> Vec<String> {
    let Some(types) = NSPasteboard::generalPasteboard().types() else { return Vec::new() };
    let mut names = Vec::new();
    for offered in types.iter().take(MAX_TYPES) {
        let name = offered.to_string();
        let mime = mime(&name);
        names.push(name);
        if let Some(mime) = mime
            && !names.iter().any(|offered| offered == mime)
        {
            names.push(mime.to_owned());
        }
    }
    names
}

/// Whether the pasteboard holds the type [`encoded`] (or [`rtf`]) reads `mime` from, looked for among all of its types,
/// so a type past the first [`MAX_TYPES`] that [`formats`] lists is still found. `None` for any other type.
pub(super) fn holds_encoded(_state: &mut State, mime: &str) -> Option<bool> {
    let name = if mime == RTF {
        RTF_TYPE
    } else if is_custom(mime) {
        mime
    } else {
        pasteboard_type(mime)?
    };
    let Some(types) = NSPasteboard::generalPasteboard().types() else { return Some(false) };
    Some(types.iter().any(|offered| offered.to_string() == name))
}

pub(super) fn owns(state: &mut State, _owner: &[u8]) -> Option<bool> {
    let Some(recorded) = state.change else { return Some(false) };
    Some(NSPasteboard::generalPasteboard().changeCount() == recorded)
}
