//! The offer on macOS.
//!
//! A write clears the pasteboard and sets every type of every part ([`items`]) on its one item. Copied files are
//! written by arboard, one item per file, and the other types are set on the first of them, except the text type, which
//! that item already carries. The pasteboard's change count after the write tells a later call whether the copy is
//! still ours, so no marker is written.

use objc2_app_kit::NSPasteboard;
use objc2_foundation::{NSData, NSString};

use super::Plan;
use super::pasteboard::{Item, RTF_TYPE, TEXT_TYPE, items, mime, pasteboard_type};
use crate::clipboard::backend::system_error;
use crate::clipboard::types::{ClipboardError, RTF};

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
    let files = plan.files();
    // Every type's data (the TIFF encoding included) is made before the pasteboard is cleared, so a write with nothing
    // to set leaves it as it was. The file items arboard writes already carry the text type.
    let parts: Vec<_> = plan
        .parts
        .iter()
        .map(|part| {
            let mut items = items(&part.content);
            if files.is_some() {
                items.retain(|&(name, _)| name != TEXT_TYPE);
            }
            (part.index, items)
        })
        .collect();
    super::check_settable(files.is_some(), parts.iter().map(|(_, items)| items.len()).sum())?;
    let board = NSPasteboard::generalPasteboard();
    match files {
        Some((_, paths)) => handle.set().file_list(paths).map_err(system_error)?,
        None => {
            board.clearContents();
        }
    }
    let mut sets = Vec::new();
    for (index, items) in &parts {
        for (name, item) in items {
            let set = match item {
                Item::String(text) => board.setString_forType(&NSString::from_str(text), &NSString::from_str(name)),
                Item::Data(bytes) => board.setData_forType(Some(&NSData::with_bytes(bytes)), &NSString::from_str(name)),
            };
            if !set {
                log::warn!("clipboard: couldn't set {name}");
            }
            sets.push((*index, set.then_some(()).ok_or_else(|| "the pasteboard took none of the copy's types".to_owned())));
        }
    }
    let first = super::first_written(files.map(|(index, _)| index), &sets)?;
    state.change = Some(board.changeCount());
    Ok(first)
}

/// The pasteboard's data of type `name`, at most `limit` bytes of it.
fn read_type(name: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let Some(data) = NSPasteboard::generalPasteboard().dataForType(&NSString::from_str(name)) else { return Ok(None) };
    if data.len() as u64 > limit {
        return Err(ClipboardError::TooLarge { limit });
    }
    Ok(Some(data.to_vec()))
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
    let name = if mime == RTF { RTF_TYPE } else { pasteboard_type(mime)? };
    let Some(types) = NSPasteboard::generalPasteboard().types() else { return Some(false) };
    Some(types.iter().any(|offered| offered.to_string() == name))
}

pub(super) fn owns(state: &mut State, _owner: &[u8]) -> Option<bool> {
    let Some(recorded) = state.change else { return Some(false) };
    Some(NSPasteboard::generalPasteboard().changeCount() == recorded)
}
