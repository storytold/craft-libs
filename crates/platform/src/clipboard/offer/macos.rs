//! The offer on macOS.
//!
//! A write makes one item with every type of every part ([`plan_items`]) set on it and a file URL item for each copied
//! file, as the system's file managers write them, then clears the pasteboard and writes them all at once. The file
//! URL items go first when the caller gave the files before every other type written, else after that item. The
//! pasteboard's change count after the write tells a later call whether the copy is still ours, so no marker is
//! written.

use std::sync::{Mutex, PoisonError};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSData, NSString, NSURL};

use super::Plan;
use super::pasteboard::{Item, RTF_TYPE, any_read_as, mime, plan_items, read_types};
use crate::clipboard::types::{ClipboardError, RTF};

/// Most types looked at.
const MAX_TYPES: usize = 128;

/// The pasteboard's change count recorded after this process's last write, by any `SystemClipboard` of the process.
static CHANGE: Mutex<Option<isize>> = Mutex::new(None);

pub(in crate::clipboard) fn sequence() -> Option<u64> {
    autoreleasepool(|_| u64::try_from(NSPasteboard::generalPasteboard().changeCount()).ok())
}

/// The pasteboard needs no state of its own: the general pasteboard and [`CHANGE`] are the process's.
pub(super) struct State;

impl State {
    pub(super) fn new() -> Self {
        Self
    }

    /// Nothing this process wrote is on offer any more.
    pub(super) fn forget(&mut self) {
        *CHANGE.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

pub(super) fn write(_state: &mut State, plan: &Plan<'_>, _owner: &[u8]) -> Result<usize, ClipboardError> {
    // Every item is made (the TIFF encoding included) before the pasteboard is cleared, so a write with nothing to set
    // leaves it as it was.
    let item = NSPasteboardItem::new();
    let mut sets = Vec::new();
    for (index, name, value) in plan_items(plan) {
        let set = match value {
            Item::String(text) => item.setString_forType(&NSString::from_str(&text), &NSString::from_str(name)),
            Item::Data(bytes) => item.setData_forType(&NSData::with_bytes(&bytes), &NSString::from_str(name)),
        };
        if !set {
            log::warn!("clipboard: couldn't set {name}");
        }
        sets.push((index, set.then_some(()).ok_or_else(|| "the pasteboard took none of the copy's types".to_owned())));
    }
    let typed = super::first_written(&sets).ok();
    let mut objects: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = Vec::new();
    if typed.is_some() {
        objects.push(ProtocolObject::from_retained(item));
    }
    if let Some((index, paths)) = plan.files() {
        let urls = paths.iter().map(|path| ProtocolObject::from_retained(NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))));
        if typed.is_none_or(|typed| index < typed) {
            objects.splice(0..0, urls);
        } else {
            objects.extend(urls);
        }
        sets.push((index, Ok(())));
    }
    let first = super::first_written(&sets)?;
    let board = NSPasteboard::generalPasteboard();
    // The count clearing gives is this write's: another app's write after it changes the count, whereas a count read
    // after the write could already be that app's.
    let change = board.clearContents();
    if !board.writeObjects(&NSArray::from_retained_slice(&objects)) {
        return Err(ClipboardError::Other("the pasteboard took none of the copy's items".to_owned()));
    }
    *CHANGE.lock().unwrap_or_else(PoisonError::into_inner) = Some(change);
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

/// The pasteboard's data of the app type `mime`, under the pasteboard type it goes under, at most `limit` bytes of it.
pub(super) fn app(state: &mut State, mime: &str, limit: u64, offered: &mut Option<super::Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    encoded(state, mime, limit, offered)
}

pub(super) fn encoded(_state: &mut State, mime: &str, limit: u64, _offered: &mut Option<super::Offered>) -> Result<Option<Vec<u8>>, ClipboardError> {
    let types = NSPasteboard::generalPasteboard().types();
    let held = |name: &str| types.as_ref().is_some_and(|types| types.iter().any(|offered| offered.to_string() == name));
    match read_types(mime).into_iter().find(|name| held(name)) {
        Some(name) => read_type(name, limit),
        None => Ok(None),
    }
}

/// Read both types from the same pasteboard item and discard the bytes if the board changed.
pub(super) fn read_marked(_state: &mut State, mime: &str, marker: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let board = NSPasteboard::generalPasteboard();
    let change = board.changeCount();
    let Some(items) = board.pasteboardItems() else { return Ok(None) };
    let markers = read_types(marker);
    let names = read_types(mime);
    for item in items.iter() {
        let types = item.types();
        let holds = |name: &str| types.iter().any(|offered| offered.to_string() == name);
        if !markers.iter().any(|name| holds(name)) {
            continue;
        }
        let Some(name) = names.iter().find(|name| holds(name)) else { continue };
        let Some(data) = item.dataForType(&NSString::from_str(name)) else { continue };
        if board.changeCount() != change {
            return Ok(None);
        }
        if data.len() as u64 > limit {
            return Err(ClipboardError::TooLarge { limit });
        }
        return Ok(Some(data.to_vec()));
    }
    Ok(None)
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
    let names = if mime == RTF { vec![RTF_TYPE] } else { read_types(mime) };
    if names.is_empty() {
        return None;
    }
    let Some(types) = NSPasteboard::generalPasteboard().types() else { return Some(false) };
    Some(types.iter().any(|offered| names.contains(&offered.to_string().as_str())))
}

/// Whether the pasteboard holds a type read as `mime`, looked for among all of its types, as [`holds_encoded`] does.
pub(super) fn holds_any(_state: &mut State, mime: &str) -> bool {
    NSPasteboard::generalPasteboard().types().is_some_and(|types| any_read_as(types.iter().map(|name| name.to_string()), mime))
}

pub(super) fn owns(_state: &mut State, _owner: &[u8]) -> Option<bool> {
    let Some(recorded) = *CHANGE.lock().unwrap_or_else(PoisonError::into_inner) else { return Some(false) };
    Some(NSPasteboard::generalPasteboard().changeCount() == recorded)
}
