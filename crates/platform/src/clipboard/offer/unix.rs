//! The offer on Linux and the BSDs.
//!
//! Wayland when `WAYLAND_DISPLAY` is set and the compositor has a data-control protocol, else
//! X11: the order arboard picks its own backend in. On Wayland a write is one offer from
//! `wl_clipboard_rs::copy` with SVG, PDF, the PNG of a bitmap and the owner marker in it; on X11 arboard owns the selection, and
//! ownership is the selection owner being the window arboard set.

use std::io::Read;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use wl_clipboard_rs::copy::{self, MimeSource, Options, Source};
use wl_clipboard_rs::paste::{self, ClipboardType, Seat, get_contents, get_mime_types_ordered};

use super::{Plan, Primary, arboard_write};
use crate::clipboard::reopen::{Asker, Reopen};
use crate::clipboard::types::{
    BITMAP, ClipboardError, ClipboardImage, EMF, EPS, GNOME_COPIED_FILES, HTML, MATHML, PDF, PNG, RGBA8, RTF, SVG, TEXT, URI_LIST,
};

/// The Wayland text type the copy's text goes under.
const UTF8_TEXT: &str = "text/plain;charset=utf-8";
/// The plain-text names a Wayland offer serves its text under. The offer lists them itself:
/// wl-clipboard-rs would fill them from the first type it counts as text, which can be HTML or
/// SVG markup (any type ending in `xml`).
const TEXT_ALIASES: [&str; 5] = [UTF8_TEXT, "text/plain", "UTF8_STRING", "STRING", "TEXT"];
/// The MIME type of the owner marker in a Wayland offer.
const OWNER_MIME: &str = "application/x-craft-clipboard-owner";
/// RTF types a clipboard may offer, best first.
const RTF_MIMES: [&str; 3] = ["text/rtf", "application/rtf", "text/richtext"];
/// Most formats looked at, so a hostile owner's list can't make the app allocate without end.
const MAX_TYPES: usize = 128;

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

/// The cached X11 connection for `TARGETS` and the selection owner, and how the last write
/// can be recognised.
pub(super) struct State {
    x11: Reopen<x11::Targets>,
    mark: Mark,
}

impl State {
    pub(super) fn new() -> Self {
        Self { x11: Reopen::new(&X11_LOGGED).named("the X11 connection for the clipboard's formats"), mark: Mark::Nothing }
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
/// Text includes the X11 text targets; a bitmap is `image/png`, the only bitmap arboard reads
/// on Linux.
pub(super) fn offered_has(offered: &[String], mime: &str) -> bool {
    let any = |names: &[&str]| offered.iter().any(|offer| names.iter().any(|name| offer.eq_ignore_ascii_case(name)));
    match mime {
        TEXT => any(&["text/plain", UTF8_TEXT, "UTF8_STRING", "STRING", "TEXT"]),
        HTML => any(&[HTML]),
        RTF => rtf_target(offered).is_some(),
        MATHML => any(&[MATHML]),
        SVG => any(&[SVG]),
        PDF => any(&[PDF]),
        EMF => any(&[EMF]),
        EPS => any(&[EPS]),
        BITMAP | RGBA8 | PNG => any(&[PNG]),
        // GNOME Files' own list reads as copied files too.
        URI_LIST => any(&[URI_LIST, GNOME_COPIED_FILES]),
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

/// The Wayland offer's MIME types, best first; `None` outside Wayland or without a data-control
/// protocol, where X11 answers.
fn wayland_types() -> Option<Vec<String>> {
    std::env::var_os("WAYLAND_DISPLAY")?;
    match get_mime_types_ordered(ClipboardType::Regular, Seat::Unspecified) {
        Ok(types) => Some(limit_types(types)),
        // Nothing is copied.
        Err(paste::Error::NoSeats | paste::Error::ClipboardEmpty | paste::Error::NoMimeType) => Some(Vec::new()),
        Err(error) => {
            log::debug!("no Wayland data control for the clipboard, using X11: {error}");
            None
        }
    }
}

/// The first [`MAX_TYPES`] of a Wayland offer's `types`, followed by the file-list types
/// ([`URI_LIST`] and [`GNOME_COPIED_FILES`], in any letter case) the offer lists after them.
pub(super) fn limit_types(mut types: Vec<String>) -> Vec<String> {
    let later: Vec<String> = types
        .iter()
        .skip(MAX_TYPES)
        .filter(|name| [URI_LIST, GNOME_COPIED_FILES].iter().any(|mime| name.eq_ignore_ascii_case(mime)))
        .take(2)
        .cloned()
        .collect();
    types.truncate(MAX_TYPES);
    types.extend(later);
    types
}

/// One Wayland MIME type's bytes, at most `limit` of them.
fn wayland_read(mime: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    let (pipe, _) = match get_contents(ClipboardType::Regular, Seat::Unspecified, paste::MimeType::Specific(mime)) {
        Ok(contents) => contents,
        Err(paste::Error::NoSeats | paste::Error::ClipboardEmpty | paste::Error::NoMimeType) => return Ok(None),
        Err(error) => return Err(ClipboardError::Other(error.to_string())),
    };
    let mut out = Vec::new();
    pipe.take(limit.saturating_add(1)).read_to_end(&mut out).map_err(|error| ClipboardError::Other(error.to_string()))?;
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
        // arboard offers a file list with the names file managers read (`text/uri-list` and GNOME's own).
        Some(Primary::Files) => return Ok(None),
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

/// The plan written as one Wayland offer ([`wayland_offer`]), with no plain-text names added by
/// wl-clipboard-rs; `None` when the plan needs arboard.
fn wayland_write(plan: &Plan<'_>, owner: &[u8]) -> Result<Option<usize>, ClipboardError> {
    let Some((first, offer)) = wayland_offer(plan, owner)? else { return Ok(None) };
    let sources = offer
        .into_iter()
        .map(|(mime, data)| MimeSource { source: Source::Bytes(data.into()), mime_type: copy::MimeType::Specific(mime.into()) })
        .collect();
    let mut options = Options::new();
    options.omit_additional_text_mime_types(true);
    options.copy_multi(sources).map_err(|error| ClipboardError::Other(error.to_string()))?;
    Ok(Some(first))
}

pub(super) fn write(handle: &mut arboard::Clipboard, state: &mut State, plan: &Plan<'_>, owner: &[u8]) -> Result<usize, ClipboardError> {
    let wayland = wayland_types().is_some();
    if wayland && let Some(index) = wayland_write(plan, owner)? {
        state.forget();
        return Ok(index);
    }
    let (index, _) = arboard_write(handle, plan)?;
    // On Wayland arboard's offer carries no marker, and on X11 the owner may be unreadable:
    // `owns` can't tell then, and the caller compares content.
    let recorded = if wayland { None } else { state.targets().and_then(x11::Targets::owner) };
    state.mark = recorded.map_or(Mark::Unmarked, Mark::X11);
    Ok(index)
}

pub(super) fn rtf(state: &mut State, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    if let Some(types) = wayland_types() {
        return match rtf_target(&types) {
            Some(mime) => wayland_read(mime, limit),
            None => Ok(None),
        };
    }
    let offered = state.targets().map(x11::Targets::offered).unwrap_or_default();
    match rtf_target(&offered) {
        Some(target) => x11::read(target, limit),
        None => Ok(None),
    }
}

/// The name in `offered` that matches `mime` in any letter case, as [`offered_has`] matches it,
/// spelled as the source offers it. A name spelled exactly as `mime` wins, so a type read by the
/// name the offer lists is that one even when another spelling of it comes first.
pub(super) fn offered_name<'a>(offered: &'a [String], mime: &str) -> Option<&'a str> {
    offered.iter().find(|offer| *offer == mime).or_else(|| offered.iter().find(|offer| offer.eq_ignore_ascii_case(mime))).map(String::as_str)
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
    if let Some(types) = wayland_types() {
        return match offered_name(&types, mime) {
            Some(name) => wayland_read(name, limit),
            None => Ok(None),
        };
    }
    let (offered, cut) = state.targets().map(x11::Targets::offered_and_cut).unwrap_or_default();
    match x11_file_list_target(&offered, cut, mime) {
        Some(target) => x11::read(target, limit),
        None => Ok(None),
    }
}

/// The bytes of `mime` on offer, read by the name the source offers it under. On X11 that is the
/// target name; a copy from this process there holds only arboard's targets.
pub(super) fn encoded(state: &mut State, mime: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
    if let Some(types) = wayland_types() {
        return match offered_name(&types, mime) {
            Some(name) => wayland_read(name, limit),
            None => Ok(None),
        };
    }
    let offered = state.targets().map(x11::Targets::offered).unwrap_or_default();
    match offered_name(&offered, mime) {
        Some(target) => x11::read(target, limit),
        None => Ok(None),
    }
}

pub(super) fn formats(state: &mut State) -> Vec<String> {
    if let Some(types) = wayland_types() {
        return types;
    }
    state.targets().map(x11::Targets::offered).unwrap_or_default()
}

/// [`formats`] for the paste probe, which retries a failed X11 connection after the growing wait.
pub(super) fn probe_formats(state: &mut State) -> Vec<String> {
    if let Some(types) = wayland_types() {
        return types;
    }
    state.targets_for(Asker::Probe).map(x11::Targets::offered).unwrap_or_default()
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
    if mime != URI_LIST || wayland_types().is_some() {
        return None;
    }
    let (offered, cut) = state.targets_for(asker).map(x11::Targets::offered_and_cut).unwrap_or_default();
    Some(x11_may_hold_file_list(&offered, cut))
}

pub(super) fn owns(state: &mut State, owner: &[u8]) -> Option<bool> {
    if let Some(types) = wayland_types() {
        if matches!(state.mark, Mark::Unmarked) {
            return None;
        }
        if !types.iter().any(|mime| mime == OWNER_MIME) {
            return Some(false);
        }
        return match wayland_read(OWNER_MIME, owner.len() as u64) {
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
    /// How long a transfer sent in pieces may take in all.
    const PIECES_WAIT: Duration = Duration::from_secs(30);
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
        /// the owner stops sending.
        fn pieces(&self, cap: usize, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
            let mut out = Vec::new();
            let end = Instant::now() + PIECES_WAIT;
            loop {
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
    /// once arrive in pieces (INCR), read as [`Reader::pieces`] says.
    pub(super) fn read(target: &str, limit: u64) -> Result<Option<Vec<u8>>, ClipboardError> {
        let cap = usize::try_from(limit).unwrap_or(usize::MAX);
        let Some(reader) = Reader::new() else { return Ok(None) };
        let (Some(target), Some(incr)) = (atom(&reader.conn, target.as_bytes()), atom(&reader.conn, b"INCR")) else { return Ok(None) };
        let Some(reply) = reader.convert(target, cap) else { return Ok(None) };
        if reply.type_ == incr {
            return reader.pieces(cap, limit);
        }
        if !super::complete(reply.value.len(), usize::try_from(reply.bytes_after).unwrap_or(usize::MAX), cap) {
            return Err(ClipboardError::TooLarge { limit });
        }
        Ok(Some(reply.value))
    }
}
