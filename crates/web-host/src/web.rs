//! The bridge an app's web shell calls: find the host, hear its messages, post the app's.
//!
//! ```ignore
//! if let Some(host) = craft_web_host::web::Host::connect("pdfcraft", &canvas) {
//!     host.listen(move |message| inbox.push(message));
//!     host.post_ready(env!("CARGO_PKG_VERSION"), false);
//! }
//! ```

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use web_sys::js_sys;

use crate::{
    FontIndex, FontsProblem, Inbox, Incoming, MAX_FONT_INDEX_URL_BYTES, MAX_FONT_INDEXES, Mode, Outgoing, SaveKind, VERSION, check_font_index_len,
    check_font_index_url, cleaned_name, file_name, message_type,
};

/// A file the host passes in, not yet copied into the app's memory: [`FileData::bytes`] measures
/// and copies it.
pub enum FileData {
    /// `bytes`: an `ArrayBuffer` or `Uint8Array`, viewed in place.
    Bytes(js_sys::Uint8Array),
    /// `file`: a `File` or `Blob`, for the app to read in slices.
    Blob(web_sys::Blob),
}

impl FileData {
    /// The file's length in bytes, from the data itself (a host's `size` field is not trusted):
    /// [`byte_count`] for bytes, the `Blob`'s own size for a file, read by `Blob.prototype`'s
    /// getter. Infinite when it can't be read, so every size limit refuses it. A view whose buffer
    /// was detached measures 0: [`FileData::bytes`] refuses it.
    pub fn size(&self) -> f64 {
        match self {
            Self::Bytes(array) => byte_count(array),
            Self::Blob(blob) => blob_size(blob),
        }
    }

    /// The bytes, copied into the app's memory: at most `limit` of them, else
    /// [`BytesRefused::TooLarge`] before anything is copied. A `Blob` is
    /// [`BytesRefused::NotBytes`]: it is read in slices, not copied whole. See [`copy_bytes`].
    pub fn bytes(&self, limit: usize) -> Result<Vec<u8>, BytesRefused> {
        match self {
            Self::Bytes(array) => copy_bytes(array, limit),
            Self::Blob(_) => Err(BytesRefused::NotBytes),
        }
    }
}

/// Why bytes a host passed in weren't copied into the app.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum BytesRefused {
    /// More than the app's limit: `size` bytes, as the page counts them.
    TooLarge { size: f64 },
    /// Not readable as bytes: not a typed array, its buffer detached (transferred away), or the
    /// view out of its buffer's bounds (a resizable buffer that shrank).
    Unreadable,
    /// The app's memory can't hold `size` bytes.
    NoMemory { size: usize },
    /// A `File` or `Blob`, for the app to read in slices.
    NotBytes,
}

/// Copies bytes a host passed in (a `Uint8Array`, as [`Message::Open`] and
/// [`Message::AttachPdf`] carry them) into the app's memory, with every failure an error rather
/// than a throw or an abort, which would end the app's message handler midway:
///
/// - the length is read once, by [`byte_count`], and more than `limit` is refused uncopied;
/// - the memory is reserved without aborting ([`BytesRefused::NoMemory`]);
/// - the bytes come through a view of exactly that length, built on the array's own buffer and
///   offset (read by the typed arrays' own getters, not the page's object) by this module's own
///   `Uint8Array` constructor, so a host's subclass or a property the page defined plays no part,
///   and a buffer that grew since is copied only up to the length measured;
/// - a view whose buffer was detached or shrank past it, which measures as empty, is
///   [`BytesRefused::Unreadable`], not an empty file.
pub fn copy_bytes(bytes: &js_sys::Uint8Array, limit: usize) -> Result<Vec<u8>, BytesRefused> {
    if !viewable(bytes) {
        return Err(BytesRefused::Unreadable);
    }
    let size = byte_count(bytes);
    if !size.is_finite() {
        return Err(BytesRefused::Unreadable);
    }
    if size > limit as f64 {
        return Err(BytesRefused::TooLarge { size });
    }
    copied(size as usize, |into| copy_view(bytes, into))
}

/// `len` bytes, reserved without aborting and filled by `copy`, which is called even for none (so
/// a detached view is still found unreadable).
fn copied(len: usize, copy: impl FnOnce(&mut [u8]) -> Result<(), BytesRefused>) -> Result<Vec<u8>, BytesRefused> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| BytesRefused::NoMemory { size: len })?;
    // Zeroed first: without `unsafe` (forbidden here) a `Vec`'s spare room can't be written by JS.
    bytes.resize(len, 0);
    copy(&mut bytes)?;
    Ok(bytes)
}

/// Fills `into` from `array`'s bytes through a view of exactly `into`'s length on its buffer.
fn copy_view(array: &js_sys::Uint8Array, into: &mut [u8]) -> Result<(), BytesRefused> {
    let buffer = typed_array_field(array, "buffer").ok_or(BytesRefused::Unreadable)?;
    let offset = typed_array_field(array, "byteOffset").ok_or(BytesRefused::Unreadable)?;
    let view = new_view(&js_sys::Array::of3(&buffer, &offset, &JsValue::from_f64(into.len() as f64))).ok_or(BytesRefused::Unreadable)?;
    if view.length() as usize != into.len() {
        return Err(BytesRefused::Unreadable);
    }
    view.copy_to(into);
    Ok(())
}

/// Whether `array` is a typed array whose bytes can be read: `%TypedArray%.prototype.at`, which
/// runs no page code, throws for anything else, and for a view whose buffer was detached or
/// shrank past it, which the getters read as empty.
fn viewable(array: &js_sys::Uint8Array) -> bool {
    let typed_array = js_sys::Object::get_prototype_of(&js_sys::Object::get_prototype_of(&js_sys::Uint8Array::new_with_length(0)));
    js_sys::Reflect::get(&typed_array, &JsValue::from_str("at"))
        .ok()
        .and_then(|at| at.dyn_into::<js_sys::Function>().ok())
        .is_some_and(|at| at.call1(array, &JsValue::from_f64(0.0)).is_ok())
}

/// A `Uint8Array` built by this module's own constructor from `args`, or `None` when the
/// constructor throws, as it does for a detached buffer.
fn new_view(args: &js_sys::Array) -> Option<js_sys::Uint8Array> {
    js_sys::Reflect::construct(&js_sys::Uint8Array::new_with_length(0).constructor(), args).ok()?.dyn_into().ok()
}

/// A `Blob`'s size, read by `Blob.prototype`'s getter (a `File`'s too), so an object the page
/// made to pass as one, or a `size` it defined, is not what is read. Infinite when it throws.
fn blob_size(blob: &web_sys::Blob) -> f64 {
    let Ok(fresh) = web_sys::Blob::new() else { return f64::INFINITY };
    prototype_getter(&js_sys::Object::get_prototype_of(&fresh), "size", blob)
        .and_then(|size| size.as_f64())
        .filter(|size| *size >= 0.0)
        .unwrap_or(f64::INFINITY)
}

/// A font index a host gives, checked for shape only, its `bytes` still a view: the bridge copies
/// no index's bytes into wasm memory until the app takes the set ([`FontIndexView::copy`]), so an app
/// that ignores `fonts` holds only the `url` and `sha256` strings (at most 1024 and 64 bytes). In
/// parent mode a queued message still keeps the browser's structured clone of each whole buffer
/// alive. In page mode the buffers must come from the app page's own realm. Mirrors [`FontIndex`].
#[derive(Debug, Clone)]
pub enum FontIndexView {
    /// `bytes`, 1 to [`crate::MAX_FONT_INDEX_BYTES`] of them, viewed in place.
    Bytes(js_sys::Uint8Array),
    /// An `https` URL and the sha256 of the index file there: copied, at most
    /// [`MAX_FONT_INDEX_URL_BYTES`] and 64 bytes once read. (Before the URL is judged it is copied
    /// from a string of at most that many UTF-16 units, so at most 3 times as many bytes.)
    Url { url: String, sha256: String },
}

impl FontIndexView {
    /// The contract's [`FontIndex`]. The bytes are copied by [`copy_bytes`], which measures them
    /// again (a view's buffer may have been transferred or resized since the message was read):
    /// at most [`crate::MAX_FONT_INDEX_BYTES`] per index and 16 times that for a set. Bytes that
    /// can no longer be read are [`FontsProblem::NoBytes`]; more than the limit, or than the
    /// app's memory can hold, [`FontsProblem::TooLarge`].
    pub fn copy(&self) -> Result<FontIndex, FontsProblem> {
        match self {
            Self::Bytes(view) => FontIndex::from_bytes(copy_bytes(view, crate::MAX_FONT_INDEX_BYTES).map_err(|refused| match refused {
                BytesRefused::TooLarge { .. } | BytesRefused::NoMemory { .. } => FontsProblem::TooLarge,
                BytesRefused::Unreadable | BytesRefused::NotBytes => FontsProblem::NoBytes,
            })?),
            Self::Url { url, sha256 } => FontIndex::from_url(url, sha256),
        }
    }
}

/// The length in bytes of bytes a host passed in, to check against a size limit before copying
/// them. Read as the page's own number: `Uint8Array::length` and `Uint8Array::byte_length` are
/// `u32`s, so a buffer past 4 GiB would wrap to a small length. Read by the typed arrays' own
/// `byteLength` getter, so a `byteLength` the page defined on its object is not what is measured.
/// Infinite when the length can't be read (the object isn't a typed array), so every size limit
/// refuses it.
pub fn byte_count(bytes: &js_sys::Uint8Array) -> f64 {
    typed_array_field(bytes, "byteLength").and_then(|length| length.as_f64()).filter(|length| *length >= 0.0).unwrap_or(f64::INFINITY)
}

/// A field of a typed array as the array itself holds it, read by `%TypedArray%.prototype`'s
/// getter for it: an own property or a subclass's getter of the same name is not consulted.
/// `None` when the getter throws, which it does for any object that isn't a typed array.
fn typed_array_field(array: &JsValue, field: &str) -> Option<JsValue> {
    let typed_array = js_sys::Object::get_prototype_of(&js_sys::Object::get_prototype_of(&js_sys::Uint8Array::new_with_length(0)));
    prototype_getter(&typed_array, field, array)
}

/// `object`'s `field`, read by the getter `prototype` itself defines for it; `None` when there is
/// none or it throws (as a built-in getter does for an object it doesn't belong to).
fn prototype_getter(prototype: &js_sys::Object, field: &str, object: &JsValue) -> Option<JsValue> {
    let descriptor = js_sys::Object::get_own_property_descriptor(prototype, &JsValue::from_str(field));
    let getter: js_sys::Function = js_sys::Reflect::get(&descriptor, &JsValue::from_str("get")).ok()?.dyn_into().ok()?;
    getter.call0(object).ok()
}

/// A message from the host.
pub enum Message {
    /// What the host supports; `handoff`: it routes files the app hands off.
    Host { version: String, handoff: bool },
    /// Open a document as File › Open would. `name` is already cleaned ([`crate::cleaned_name`]); `None` when the page
    /// sent no name or one that cleans to nothing.
    Open { name: Option<String>, data: FileData },
    /// Attach one PDF page to the current drawing without opening another document.
    /// Bytes stay a view until the app copies them with [`copy_bytes`], which checks their length
    /// first. Page numbers start at one.
    AttachPdf { name: String, bytes: js_sys::Uint8Array, page: u32, insertion: [f64; 3], width: f64, height: f64 },
    /// Font indexes the host supplies (RFC-0034), each checked for shape only and its bytes still a
    /// view ([`FontIndexView::copy`] copies them): the app checks the indexes' contents itself and
    /// takes the list whole or not at all. A list the bridge refuses arrives as its problem, for the
    /// app to report with `failed` (no `id`, the text starting `fonts:`). The host's sending it is
    /// its consent; a script able to run in the host page or the app's frame can send it too.
    Fonts { indexes: Result<Vec<FontIndexView>, FontsProblem> },
    /// The save with this `id` is stored.
    Saved { id: String },
    /// The host gave a handed-off file to the app that edits it.
    HandoffDone { name: String, app: String },
}

/// The host's answer to a `pick` ([`Host::post_pick`]).
pub enum PickReply {
    /// The files the host chose, each with its cleaned name ([`crate::cleaned_name`]; `None` when it sent none) and
    /// its bytes, not yet copied ([`FileData::bytes`]).
    Files(Vec<(Option<String>, FileData)>),
    /// The user chose no file.
    Cancelled,
    /// The host opened the document itself; its `open` follows.
    Opened,
    /// The pick could not be sent, or the host's answer is not one of the above; the text says which.
    Refused(String),
}

/// How many given-up picks a host remembers ([`ExportState::given_up`]): a host sends its `open` right after its
/// `picked`, so a few are plenty.
const GIVEN_UP_KEPT: usize = 8;

/// A pick posted and not answered yet: its id, and what takes the answer and says whether the app still wants it.
type WaitingPick = (String, Box<dyn FnOnce(PickReply) -> bool>);

#[derive(Clone)]
enum Transport {
    /// The same-origin parent window; only it is heard and answered.
    Parent { window: web_sys::Window, parent: web_sys::Window, origin: String },
    /// The app's canvas; messages are `CustomEvent`s on it.
    Page { canvas: web_sys::EventTarget },
}

struct Inner {
    app: &'static str,
    transport: Transport,
    dirty: Cell<Option<bool>>,
    /// Whether the host advertised export support. Shared by the connections made to the same host (same app id and
    /// the same canvas or parent window and origin), so it does not matter which one listened, and never by another
    /// host or another canvas: only a `host` message on this connection's own target sets it, and only through the
    /// first connection whose `host` listener registered (see [`ExportState`]).
    export: Rc<ExportState>,
}

/// What the connections to one host share about export support.
#[derive(Default)]
struct ExportState {
    /// Whether the host advertised export support.
    advertised: Cell<bool>,
    /// Whether the host advertised that it answers `pick`.
    picks: Cell<bool>,
    /// Picks posted through any connection to this host and not answered yet, oldest first. Shared, because the
    /// connection that listens hears the answer to a pick another connection posted.
    waiting_picks: RefCell<Vec<WaitingPick>>,
    /// The last pick id given out to this host: one counter for all its connections, so no two picks share an id.
    last_pick: Cell<u64>,
    /// Picks the host answered `open: true` after the app had given them up, most recent last: every `open` that
    /// names one of them is dropped, by every listener, so a document the app no longer asked for does not open.
    given_up: RefCell<VecDeque<String>>,
    /// Whether a connection's `host` listener has registered and so applies the `host` messages to `advertised`; a
    /// failed registration does not take the role. Every listener hears every message, so if each applied it, a
    /// message dispatched while an earlier one is still being delivered would be overwritten by the earlier one
    /// reaching the second listener; one applier keeps the flag at the message dispatched last.
    listening: Cell<bool>,
}

/// The connection to the page hosting the app. Clones share the one connection.
#[derive(Clone)]
pub struct Host(Rc<Inner>);

thread_local! {
    /// The connection [`Host::connect`] made, for the services that deliver through the page
    /// ([`crate::files::BrowserFiles`]).
    static CONNECTED: RefCell<Option<Host>> = const { RefCell::new(None) };
    /// The export flag of every host this page connected to, by app id and target, so a reconnect to an earlier host
    /// finds the flag its messages still update. An entry holds its canvas or windows. It is pruned on the next
    /// connect once no `Host` and no listener holds its flag, and by `forget_connection` in the tests. Any connection
    /// that listened, page or parent, stays for the life of the page, because its leaked listener holds the flag. The
    /// registry therefore grows by one entry per listening canvas, and `connect` scans it linearly; that is accepted
    /// because a page mounts few canvases.
    static EXPORT_FLAGS: RefCell<Vec<KnownHost>> = const { RefCell::new(Vec::new()) };
}

/// A host this page connected to: app id, target, and its export flag.
type KnownHost = (&'static str, Transport, Rc<ExportState>);

/// The export flag for a connection to `app` at `transport`: the one a connection to the same host already has, or a
/// new one (no export support until the host advertises it).
fn export_flag(app: &'static str, transport: &Transport) -> Rc<ExportState> {
    EXPORT_FLAGS.with(|flags| {
        let mut flags = flags.borrow_mut();
        // Drop the entries only the registry holds: no connection and no listener can update them, so a fresh flag
        // loses nothing, and the canvas they hold can go. Every other entry has a connection or a leaked listener
        // that still updates its flag, so it stays: a reconnect to that host must find the same flag.
        flags.retain(|(.., flag)| Rc::strong_count(flag) > 1);
        if let Some((.., flag)) = flags.iter().find(|(known, target, _)| *known == app && target.same_target(transport)) {
            return flag.clone();
        }
        let flag = Rc::new(ExportState::default());
        flags.push((app, transport.clone(), flag.clone()));
        flag
    })
}

/// The connection to the hosting page, once [`Host::connect`] found one.
pub(crate) fn connected() -> Option<Host> {
    CONNECTED.with(|connected| connected.borrow().clone())
}

/// Whether this page has connected to one host at most: one canvas, or one parent window and origin, however often.
/// The file service's hooks reach the host through [`connected`], the last connection, and cannot tell which canvas
/// a request came from; where there are several hosts, a pick stays with the browser's picker so that no host is
/// handed a request, or answers it with a file, meant for another.
pub(crate) fn one_host() -> bool {
    EXPORT_FLAGS.with(|flags| flags.borrow().iter().filter(|(.., flag)| Rc::strong_count(flag) > 1).count() <= 1)
}

impl Transport {
    /// Whether both reach the same host: the same canvas (a canvas mounted later is another host until its own `host`
    /// message arrives, so it never inherits another's export support), or the same parent window and origin.
    fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Page { canvas: a }, Self::Page { canvas: b }) => js_sys::Object::is(a, b),
            (Self::Parent { window: wa, parent: pa, origin: oa }, Self::Parent { window: wb, parent: pb, origin: ob }) => {
                js_sys::Object::is(wa, wb) && js_sys::Object::is(pa, pb) && oa == ob
            }
            _ => false,
        }
    }
}

impl Host {
    /// The host for `app` (its id, as in `<app>:ready`) running on `canvas`, or `None` when the
    /// app is not hosted: no `?host=parent` and no `data-host="page"`, no framing parent, or a
    /// parent on another origin (messages only go to this origin, so the browser would drop them).
    pub fn connect(app: &'static str, canvas: &web_sys::Element) -> Option<Self> {
        let window = web_sys::window()?;
        let query = window.location().search().unwrap_or_default();
        let transport = match Mode::detect(&query, canvas.get_attribute("data-host").as_deref())? {
            Mode::Parent => {
                let parent = window.parent().ok().flatten()?;
                if js_sys::Object::is(&parent, &window) {
                    return None;
                }
                let origin = window.location().origin().ok()?;
                // An opaque origin cannot be a postMessage target.
                if origin == "null" {
                    return None;
                }
                // Reading another origin's location throws, which is `None` too.
                if parent.location().origin().ok()? != origin {
                    return None;
                }
                Transport::Parent { window, parent, origin }
            }
            Mode::Page => Transport::Page { canvas: canvas.clone().into() },
        };
        // Connections to the same host (same app id and target) share one export flag; another host starts without
        // export support until it advertises it.
        let export = export_flag(app, &transport);
        let host = Self(Rc::new(Inner { app, transport, dirty: Cell::new(None), export }));
        CONNECTED.with(|connected| *connected.borrow_mut() = Some(host.clone()));
        Some(host)
    }

    pub fn mode(&self) -> Mode {
        match self.0.transport {
            Transport::Parent { .. } => Mode::Parent,
            Transport::Page { .. } => Mode::Page,
        }
    }

    /// Hear the host's messages for this app. The listener lives as long as the page. The
    /// listeners are `Fn`: a page host can dispatch an event while one is still running (a
    /// `saved` for the `save` the handler just posted), and wasm-bindgen refuses to re-enter an
    /// `FnMut` closure before its body runs, so the message would never reach the queue.
    pub fn listen(&self, handler: impl FnMut(Message) + 'static) {
        let app = self.0.app;
        let inbox = Rc::new(Inbox::new(handler));
        // Only the first listener of a host applies its `host` messages to the shared export flag. The role is taken
        // once a listener for `host` messages is registered, so a failed registration leaves it to a later listener.
        let applies_export = !self.0.export.listening.get();
        match &self.0.transport {
            Transport::Parent { window, parent, origin } => {
                let (parent, origin, inbox) = (parent.clone(), origin.clone(), inbox.clone());
                let host = self.clone();
                let on_message = Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
                    if !same_source(&event, &parent, &origin) {
                        return;
                    }
                    let data = event.data();
                    let Some(kind) = string(&data, "type").and_then(|t| Incoming::parse(app, &t)) else { return };
                    if let Some(message) = host.receive(kind, &data, applies_export) {
                        inbox.deliver(message);
                    }
                });
                if window.add_event_listener_with_callback("message", on_message.as_ref().unchecked_ref()).is_ok() {
                    on_message.forget();
                    self.0.export.listening.set(true);
                }
            }
            Transport::Page { canvas } => {
                for kind in Incoming::ALL {
                    let inbox = inbox.clone();
                    let host = self.clone();
                    // Only `host` messages touch the flag, so the applier is the listener of that kind.
                    let applies_export = applies_export && matches!(kind, Incoming::Host);
                    let on_event = Closure::<dyn Fn(web_sys::CustomEvent)>::new(move |event: web_sys::CustomEvent| {
                        if let Some(message) = host.receive(kind, &event.detail(), applies_export) {
                            inbox.deliver(message);
                        }
                    });
                    let name = message_type(app, kind.kind());
                    if canvas.add_event_listener_with_callback(&name, on_event.as_ref().unchecked_ref()).is_ok() {
                        on_event.forget();
                        if applies_export {
                            self.0.export.listening.set(true);
                        }
                    }
                }
            }
        }
    }

    fn receive(&self, kind: Incoming, data: &JsValue, applies_export: bool) -> Option<Message> {
        if matches!(kind, Incoming::Picked) {
            self.answer_pick(data);
            return None;
        }
        if matches!(kind, Incoming::Open) && string(data, "pick").is_some_and(|pick| self.gave_up(&pick)) {
            return None;
        }
        let message = read(kind, data)?;
        if applies_export && matches!(message, Message::Host { .. }) {
            self.0.export.advertised.set(get(data, "export").as_bool() == Some(true));
            self.0.export.picks.set(get(data, "pick").as_bool() == Some(true));
        }
        Some(message)
    }

    /// Hands a `picked` to the pick it answers. An answer for an id this connection is not waiting for (answered
    /// already, or never asked) is dropped.
    fn answer_pick(&self, data: &JsValue) {
        let Some(id) = string(data, "id") else { return };
        let waiting = {
            let mut picks = self.0.export.waiting_picks.borrow_mut();
            let Some(at) = picks.iter().position(|(waiting, _)| *waiting == id) else { return };
            picks.remove(at).1
        };
        let reply = pick_reply(data);
        let opened = matches!(reply, PickReply::Opened);
        if !waiting(reply) && opened {
            let mut given_up = self.0.export.given_up.borrow_mut();
            if given_up.len() == GIVEN_UP_KEPT {
                given_up.pop_front();
            }
            given_up.push_back(id);
        }
    }

    /// Whether `pick` is a pick the app gave up before the host opened its document. The id stays remembered:
    /// every listener on the target hears the same `open`, and each must drop it.
    fn gave_up(&self, pick: &str) -> bool {
        self.0.export.given_up.borrow().iter().any(|id| id == pick)
    }

    /// Whether the hosting page has advertised, in its `host` message, that it answers `pick`: it shared, as
    /// [`Self::supports_export`] is.
    pub fn supports_picks(&self) -> bool {
        self.0.export.picks.get()
    }

    /// Ask the host for the files of an Open: `purpose` is what they are for (`"document"`, `"image"`), `accept` the
    /// file types as `.docx` (empty: any), `many` whether more than one is taken. `reply` gets the host's `picked`,
    /// handled before the app's message handler sees anything, and says whether the app still wanted it: the `open` a
    /// host sends after answering `open: true` to a pick the app no longer wanted is dropped when it names that pick.
    /// When the pick cannot be posted, `reply` gets [`PickReply::Refused`] at once and the error is returned too. Send a
    /// pick only to a host that [`Self::supports_picks`]: another never answers, and `reply` then waits for the life of
    /// the connection.
    pub fn post_pick(&self, purpose: &str, accept: &[String], many: bool, reply: impl FnOnce(PickReply) -> bool + 'static) -> Result<(), String> {
        let counter = &self.0.export.last_pick;
        counter.set(counter.get().wrapping_add(1));
        let id = format!("pick-{}", counter.get());
        let accept: js_sys::Array = accept.iter().map(|a| JsValue::from_str(a)).collect();
        // Waiting before the post: a page host can answer inside the dispatch.
        self.0.export.waiting_picks.borrow_mut().push((id.clone(), Box::new(reply)));
        let posted = self.post(
            Outgoing::Pick,
            &[("id", id.as_str().into()), ("purpose", purpose.into()), ("accept", accept.into()), ("multiple", many.into())],
            None,
        );
        if let Err(error) = &posted {
            let waiting = {
                let mut picks = self.0.export.waiting_picks.borrow_mut();
                picks.iter().position(|(waiting, _)| *waiting == id).map(|at| picks.remove(at).1)
            };
            if let Some(waiting) = waiting {
                waiting(PickReply::Refused(error.clone()));
            }
        }
        posted
    }

    /// Whether the hosting page has advertised, with a `host` message on this connection's own canvas or parent window,
    /// that it keeps exports separate from the document's file. Connections to the same host (same app id and canvas,
    /// or parent window and origin) share the answer, so it does not matter which one listened; a new canvas starts
    /// without it, and a `host` on another canvas never changes it. When this app's connections listen more than once,
    /// a `host` message dispatched from one of their handlers while another is being delivered still wins; a page
    /// listener registered earlier on the same target can still reorder them.
    pub fn supports_export(&self) -> bool {
        self.0.export.advertised.get()
    }

    /// The app is listening: send a document now. `app_version` is the app's own release;
    /// `reads_files`: it takes a `File`/`Blob` and reads it in slices.
    pub fn post_ready(&self, app_version: &str, reads_files: bool) -> Result<(), String> {
        self.post(Outgoing::Ready, &[("version", VERSION.into()), ("appVersion", app_version.into()), ("file", reads_files.into())], None)
    }

    /// Unsaved changes appeared or went away. Repeats of the last state reported are not sent.
    /// The new state is recorded before the send: a page host can report another state while the
    /// event is still dispatching, and that later report wins. A failed send is forgotten.
    pub fn post_dirty(&self, dirty: bool) {
        crate::note_dirty(&self.0.dirty, dirty, || self.post(Outgoing::Dirty, &[("dirty", dirty.into())], None).is_ok());
    }

    /// Hand the host a file the app would otherwise download: Save or Save As (an export or copy goes through
    /// [`Host::post_save_kind`] with [`SaveKind::Export`]). With an
    /// `id`, the host answers [`Message::Saved`] once it is stored; without one the save is done
    /// once it is posted. The bytes go as a transferred `ArrayBuffer`.
    pub fn post_save(&self, name: &str, bytes: &[u8], id: Option<&str>, save_as: bool) -> Result<(), String> {
        self.post_save_kind(name, bytes, id, SaveKind::from_save_as(save_as))
    }

    /// [`Host::post_save`] that also says whether the file is a copy: the message carries `saveAs` and `export`
    /// as `kind` sets them ([`SaveKind`]), so the host knows which file the document keeps. Returns an error
    /// before posting an export unless the host has advertised [`Self::supports_export`].
    pub fn post_save_kind(&self, name: &str, bytes: &[u8], id: Option<&str>, kind: SaveKind) -> Result<(), String> {
        if !kind.deliverable(self.supports_export()) {
            return Err("The host has not advertised export support.".into());
        }
        let buffer = js_sys::Uint8Array::from(bytes).buffer();
        let mut fields = vec![
            ("name", JsValue::from(file_name(Some(name), "document"))),
            ("bytes", buffer.clone().into()),
            ("saveAs", kind.save_as().into()),
            ("export", kind.export().into()),
        ];
        if let Some(id) = id {
            fields.push(("id", id.into()));
        }
        self.post(Outgoing::Save, &fields, Some(&buffer))
    }

    /// The app couldn't start, couldn't take a document, a save went unconfirmed (`id`), or the
    /// bridge refused a `fonts` list ([`Message::Fonts`]: no `id`, and the error starts `fonts:`).
    pub fn post_failed(&self, error: &str, id: Option<&str>) -> Result<(), String> {
        let mut fields = vec![("error", JsValue::from(error))];
        if let Some(id) = id {
            fields.push(("id", id.into()));
        }
        self.post(Outgoing::Failed, &fields, None)
    }

    /// Pass the host a file another app edits; it answers [`Message::HandoffDone`] or, when no
    /// app it hosts takes the type, `failed`. Without a host, tell the user which app the file
    /// needs instead.
    pub fn post_handoff(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let buffer = js_sys::Uint8Array::from(bytes).buffer();
        self.post(Outgoing::Handoff, &[("name", file_name(Some(name), "document").into()), ("bytes", buffer.clone().into())], Some(&buffer))
    }

    fn post(&self, kind: Outgoing, fields: &[(&str, JsValue)], transfer: Option<&js_sys::ArrayBuffer>) -> Result<(), String> {
        let message_type = message_type(self.0.app, kind.kind());
        let error = |e: JsValue| e.as_string().unwrap_or_else(|| format!("{e:?}"));
        match &self.0.transport {
            Transport::Parent { parent, origin, .. } => {
                let message = object(&[("type", message_type.as_str().into())], fields)?;
                match transfer {
                    Some(buffer) => parent.post_message_with_transfer(&message, origin, &js_sys::Array::of1(buffer)),
                    None => parent.post_message(&message, origin),
                }
                .map_err(error)
            }
            Transport::Page { canvas } => {
                let init = web_sys::CustomEventInit::new();
                init.set_detail(&object(&[], fields)?.into());
                let event = web_sys::CustomEvent::new_with_event_init_dict(&message_type, &init).map_err(error)?;
                canvas.dispatch_event(&event).map(|_| ()).map_err(error)
            }
        }
    }
}

/// Whether `event` came from `source` at `origin`.
pub(crate) fn same_source(event: &web_sys::MessageEvent, source: &web_sys::Window, origin: &str) -> bool {
    event.origin() == origin && event.source().is_some_and(|sender| js_sys::Object::is(&sender, source))
}

/// The message a host's object describes, or `None` when a required field is missing. `fonts` is
/// the exception: it always reaches the app, with its [`FontsProblem`] in place of the indexes, even
/// when `indexes` is missing.
fn read(kind: Incoming, data: &JsValue) -> Option<Message> {
    Some(match kind {
        Incoming::Host => Message::Host {
            version: string(data, "version").unwrap_or_else(|| VERSION.to_string()),
            handoff: get(data, "handoff").as_bool() == Some(true),
        },
        Incoming::Open => {
            let name = cleaned_name(string(data, "name").as_deref());
            Message::Open { name, data: file_data(data)? }
        }
        Incoming::AttachPdf => {
            let FileData::Bytes(bytes) = file_data(data)? else { return None };
            let page = get(data, "page").as_f64()?;
            if !(page.is_finite() && page >= 1.0 && page <= f64::from(u32::MAX) && page.fract() == 0.0) {
                return None;
            }
            let coords = get(data, "insertion").dyn_into::<js_sys::Array>().ok()?;
            if coords.length() != 3 {
                return None;
            }
            let mut insertion = [0.0; 3];
            for (i, out) in insertion.iter_mut().enumerate() {
                *out = coords.get(u32::try_from(i).ok()?).as_f64().filter(|v| v.is_finite())?;
            }
            let width = get(data, "width").as_f64().filter(|v| v.is_finite() && *v > 0.0)?;
            let height = get(data, "height").as_f64().filter(|v| v.is_finite() && *v > 0.0)?;
            Message::AttachPdf {
                name: file_name(string(data, "name").as_deref(), "document.pdf"),
                bytes,
                page: page as u32,
                insertion,
                width,
                height,
            }
        }
        Incoming::Fonts => Message::Fonts { indexes: font_indexes(&get(data, "indexes")) },
        Incoming::Saved => Message::Saved { id: string(data, "id")? },
        Incoming::HandoffDone => {
            Message::HandoffDone { name: string(data, "name").unwrap_or_default(), app: string(data, "app").unwrap_or_default() }
        }
        // The bridge answers the pick itself (`Host::receive`); the app's handler never sees a `picked`.
        Incoming::Picked => return None,
    })
}

/// The answer a `picked` gives: `cancelled`, `open`, or `files`, in that order of precedence. A picked file carries
/// its `bytes`; unlike an `open`, it can't be a `Blob`.
fn pick_reply(data: &JsValue) -> PickReply {
    if get(data, "cancelled").as_bool() == Some(true) {
        return PickReply::Cancelled;
    }
    if get(data, "open").as_bool() == Some(true) {
        return PickReply::Opened;
    }
    let Ok(list) = get(data, "files").dyn_into::<js_sys::Array>() else {
        return PickReply::Refused("the host's picked has no files, cancelled or open".into());
    };
    let mut files = Vec::new();
    for entry in list.iter() {
        let Some(file) = bytes_data(&entry) else {
            return PickReply::Refused("a picked file has no bytes".into());
        };
        files.push((cleaned_name(string(&entry, "name").as_deref()), file));
    }
    PickReply::Files(files)
}

/// The `indexes` of a `fonts` message: all of them (one or more), or the problem with the first one
/// refused. The host is trusted and its message is plain data (see the crate's `fonts` notes), so
/// this reads it as `open` does.
fn font_indexes(list: &JsValue) -> Result<Vec<FontIndexView>, FontsProblem> {
    let list = list.dyn_ref::<js_sys::Array>().ok_or(FontsProblem::NotAList)?;
    let count = list.length();
    if count == 0 {
        return Err(FontsProblem::NoIndexes);
    }
    if count as usize > MAX_FONT_INDEXES {
        return Err(FontsProblem::TooMany);
    }
    (0..count).map(|i| font_index(&list.get(i))).collect()
}

/// One entry: exactly `{bytes}` or `{url, sha256}`, where `undefined` and `null` count as absent.
fn font_index(entry: &JsValue) -> Result<FontIndexView, FontsProblem> {
    if !entry.is_object() {
        return Err(FontsProblem::BadEntry);
    }
    let (bytes, url, sha256) = (get(entry, "bytes"), get(entry, "url"), get(entry, "sha256"));
    let absent = |v: &JsValue| v.is_undefined() || v.is_null();
    match (absent(&bytes), absent(&url)) {
        (false, true) if absent(&sha256) => font_bytes(&bytes).map(FontIndexView::Bytes),
        (true, false) => {
            // `length()` counts UTF-16 units, so the URL is copied from at most 1024 units: at most
            // 3072 bytes, and `check_font_index_url` refuses one over 1024 bytes. A sha256 is copied only at 64.
            let Some(url) = url.dyn_ref::<js_sys::JsString>().filter(|u| u.length() as usize <= MAX_FONT_INDEX_URL_BYTES) else {
                return Err(FontsProblem::BadUrl);
            };
            let sha256 = sha256.dyn_ref::<js_sys::JsString>().filter(|s| s.length() == 64).map(String::from).unwrap_or_default();
            let url = String::from(url);
            // The URL is judged before the sha256, as `FontIndex::from_url` judges them.
            check_font_index_url(&url, &sha256)?;
            Ok(FontIndexView::Url { url, sha256 })
        }
        _ => Err(FontsProblem::BadEntry),
    }
}

/// `bytes` as a view, not copied: a `Uint8Array` as it is, an `ArrayBuffer` viewed by this module's
/// own constructor, each after its length is checked (a detached one reads 0, so it is
/// [`FontsProblem::NoBytes`]). The length is read by the built-in `byteLength` getter, not the
/// page's object, and an object that only claims one of the two prototypes is a
/// [`FontsProblem::BadEntry`].
fn font_bytes(bytes: &JsValue) -> Result<js_sys::Uint8Array, FontsProblem> {
    if bytes.is_instance_of::<js_sys::Uint8Array>() {
        font_index_len(typed_array_field(bytes, "byteLength"))?;
        Ok(bytes.clone().unchecked_into())
    } else if bytes.is_instance_of::<js_sys::ArrayBuffer>() {
        let array_buffer = js_sys::Object::get_prototype_of(&js_sys::ArrayBuffer::new(0));
        font_index_len(prototype_getter(&array_buffer, "byteLength", bytes))?;
        new_view(&js_sys::Array::of1(bytes)).ok_or(FontsProblem::NoBytes)
    } else {
        Err(FontsProblem::BadEntry)
    }
}

/// A font index's length in bytes (`None`: unreadable), checked: read as a float, since the `u32`
/// getters wrap a buffer of 4 GiB or more to a small length.
fn font_index_len(length: Option<JsValue>) -> Result<usize, FontsProblem> {
    let length = length.and_then(|length| length.as_f64()).ok_or(FontsProblem::BadEntry)?;
    if length > crate::MAX_FONT_INDEX_BYTES as f64 {
        return Err(FontsProblem::TooLarge);
    }
    let length = length as usize;
    check_font_index_len(length)?;
    Ok(length)
}

/// `file` (a `Blob`; its `size` field is ignored for the Blob's own) or `bytes` (an `ArrayBuffer` or `Uint8Array`), not copied.
/// An `ArrayBuffer` the page detached (transferred away) can't be viewed, so it is `None` too.
fn file_data(data: &JsValue) -> Option<FileData> {
    let file = get(data, "file");
    if let Some(blob) = file.dyn_ref::<web_sys::Blob>() {
        return Some(FileData::Blob(blob.clone()));
    }
    bytes_data(data)
}

/// The `bytes` of [`file_data`] alone.
fn bytes_data(data: &JsValue) -> Option<FileData> {
    let bytes = get(data, "bytes");
    if let Some(array) = bytes.dyn_ref::<js_sys::Uint8Array>() {
        Some(FileData::Bytes(array.clone()))
    } else if bytes.is_instance_of::<js_sys::ArrayBuffer>() {
        new_view(&js_sys::Array::of1(&bytes)).map(FileData::Bytes)
    } else {
        None
    }
}

/// Builds one message object so both window transports use the same field encoding.
pub(crate) fn object(head: &[(&str, JsValue)], fields: &[(&str, JsValue)]) -> Result<js_sys::Object, String> {
    let m = js_sys::Object::new();
    for (key, value) in head.iter().chain(fields) {
        js_sys::Reflect::set(&m, &JsValue::from_str(key), value).map_err(|_| "couldn't build the message".to_string())?;
    }
    Ok(m)
}

fn get(data: &JsValue, key: &str) -> JsValue {
    js_sys::Reflect::get(data, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
}

/// Reads a string field without coercing malformed message data.
pub(crate) fn string(data: &JsValue, key: &str) -> Option<String> {
    get(data, key).as_string()
}

/// Browser tests for parsing and delivery of a host's objects, including origin/source checks.
#[cfg(test)]
mod tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test;

    wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);

    #[wasm_bindgen_test]
    fn test_attach_pdf_rejects_foreign_origin() {
        let window = web_sys::window().unwrap();
        let origin = window.location().origin().unwrap();
        let host = Host(Rc::new(Inner {
            app: "pdf-attach-test",
            transport: Transport::Parent { window: window.clone(), parent: window.clone(), origin: origin.clone() },
            dirty: Cell::new(None),
            export: Rc::new(ExportState::default()),
        }));
        let received = Rc::new(Cell::new(0));
        let counter = received.clone();
        host.listen(move |_| counter.set(counter.get() + 1));
        let data = obj(&[
            ("type", "pdf-attach-test:attach-pdf".into()),
            ("name", "page.pdf".into()),
            ("bytes", buffer(3).into()),
            ("page", 1.into()),
            ("insertion", js_sys::Array::of3(&10.into(), &20.into(), &3.into()).into()),
            ("width", 100.into()),
            ("height", 80.into()),
        ]);
        let send = |origin: &str, source: Option<&web_sys::Window>| {
            let init = web_sys::MessageEventInit::new();
            init.set_origin(origin);
            init.set_source(source.map(|s| s.as_ref()));
            init.set_data(&data);
            let event = web_sys::MessageEvent::new_with_event_init_dict("message", &init).unwrap();
            window.dispatch_event(&event).unwrap();
        };
        send("https://foreign.example", Some(&window));
        assert_eq!(received.get(), 0, "a foreign origin changes nothing");
        send(&origin, None);
        assert_eq!(received.get(), 0, "the expected origin with another source changes nothing");
        send(&origin, Some(&window));
        assert_eq!(received.get(), 1, "the same payload from the authorized parent is delivered");
    }

    fn obj(fields: &[(&str, JsValue)]) -> JsValue {
        object(&[], fields).expect("an object").into()
    }

    #[wasm_bindgen_test]
    fn a_copy_waits_for_the_hosts_export_capability() {
        forget_connection();
        let canvas = web_sys::window().unwrap().document().unwrap().create_element("canvas").unwrap();
        canvas.set_attribute("data-host", "page").unwrap();
        let host = Host::connect("copy-test", &canvas).unwrap();
        host.listen(|_| {});
        let received = Rc::new(RefCell::new(Vec::new()));
        let messages = received.clone();
        let save = Closure::<dyn Fn(web_sys::CustomEvent)>::new(move |event: web_sys::CustomEvent| {
            let message = event.detail();
            messages.borrow_mut().push((
                get(&message, "name").as_string().unwrap(),
                get(&message, "saveAs").as_bool(),
                get(&message, "export").as_bool(),
            ));
        });
        canvas.add_event_listener_with_callback("copy-test:save", save.as_ref().unchecked_ref()).unwrap();
        let announce = |fields: &[(&str, JsValue)]| {
            let init = web_sys::CustomEventInit::new();
            init.set_detail(&obj(fields));
            canvas.dispatch_event(&web_sys::CustomEvent::new_with_event_init_dict("copy-test:host", &init).unwrap()).unwrap();
        };

        assert!(crate::files::page_save_for("copy.pdf", b"copy", craft_host::WriteIntent::Copy).is_none());
        assert!(host.post_save_kind("copy.pdf", b"copy", None, SaveKind::Export).is_err());
        host.post_save("original.pdf", b"save", None, false).unwrap();
        host.post_save("new.pdf", b"save as", None, true).unwrap();
        announce(&[("export", true.into())]);
        assert_eq!(crate::files::page_save_for("copy.pdf", b"copy", craft_host::WriteIntent::Copy), Some(Ok(())));
        announce(&[("handoff", true.into())]);
        assert!(crate::files::page_save_for("copy.pdf", b"copy", craft_host::WriteIntent::Copy).is_none());
        assert_eq!(
            *received.borrow(),
            [
                ("original.pdf".into(), Some(false), Some(false)),
                ("new.pdf".into(), Some(true), Some(false)),
                ("copy.pdf".into(), Some(false), Some(true)),
            ]
        );
        canvas.remove_event_listener_with_callback("copy-test:save", save.as_ref().unchecked_ref()).unwrap();
        CONNECTED.with(|connected| connected.borrow_mut().take());
    }

    fn forget_connection() {
        CONNECTED.with(|connected| connected.borrow_mut().take());
        EXPORT_FLAGS.with(|flags| flags.borrow_mut().clear());
    }

    fn page_canvas() -> web_sys::Element {
        let canvas = web_sys::window().unwrap().document().unwrap().create_element("canvas").unwrap();
        canvas.set_attribute("data-host", "page").unwrap();
        canvas
    }

    fn announce_export(canvas: &web_sys::Element, app: &str, export: bool) {
        let init = web_sys::CustomEventInit::new();
        init.set_detail(&obj(&[("export", export.into())]));
        canvas.dispatch_event(&web_sys::CustomEvent::new_with_event_init_dict(&format!("{app}:host"), &init).unwrap()).unwrap();
    }

    #[wasm_bindgen_test]
    fn export_support_is_shared_by_every_connection_to_one_host() {
        forget_connection();
        let canvas = page_canvas();
        let first = Host::connect("twice-test", &canvas).unwrap();
        let second = Host::connect("twice-test", &canvas).unwrap();
        first.listen(|_| {});
        let received = Rc::new(RefCell::new(Vec::new()));
        let messages = received.clone();
        let save = Closure::<dyn Fn(web_sys::CustomEvent)>::new(move |event: web_sys::CustomEvent| {
            let message = event.detail();
            messages.borrow_mut().push((get(&message, "saveAs").as_bool(), get(&message, "export").as_bool()));
        });
        canvas.add_event_listener_with_callback("twice-test:save", save.as_ref().unchecked_ref()).unwrap();
        announce_export(&canvas, "twice-test", true);
        assert!(second.supports_export(), "the connected host sees what the listening one heard");
        assert_eq!(crate::files::page_save_for("copy.pdf", b"copy", craft_host::WriteIntent::Copy), Some(Ok(())));
        assert_eq!(*received.borrow(), [(Some(false), Some(true))], "the copy went out as an export, not a Save As");
        announce_export(&canvas, "twice-test", false);
        assert!(!second.supports_export());
        canvas.remove_event_listener_with_callback("twice-test:save", save.as_ref().unchecked_ref()).unwrap();
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn a_host_message_dispatched_during_another_wins_with_two_listeners() {
        forget_connection();
        let canvas = page_canvas();
        let first = Host::connect("nested-test", &canvas).unwrap();
        let second = Host::connect("nested-test", &canvas).unwrap();
        let nested = Rc::new(Cell::new(false));
        let (target, once) = (canvas.clone(), nested.clone());
        // The first handler answers the outer `export: false` with `export: true` while the outer one is still delivered.
        first.listen(move |message| {
            if matches!(message, Message::Host { .. }) && !once.replace(true) {
                announce_export(&target, "nested-test", true);
            }
        });
        second.listen(|_| {});
        announce_export(&canvas, "nested-test", false);
        assert!(nested.get(), "the handler ran and dispatched the nested message");
        assert!(second.supports_export(), "the host message dispatched last decides, not the one delivered last");
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn another_app_id_starts_without_export_support() {
        forget_connection();
        let canvas = page_canvas();
        let first = Host::connect("host-a-test", &canvas).unwrap();
        first.listen(|_| {});
        announce_export(&canvas, "host-a-test", true);
        assert!(first.supports_export());
        // Only the app id differs from the first connection: same canvas, same page.
        let other = Host::connect("host-b-test", &canvas).unwrap();
        assert!(!other.supports_export(), "another app id is another host");
        assert!(crate::files::page_save_for("copy.pdf", b"copy", craft_host::WriteIntent::Copy).is_none());
        assert!(first.supports_export(), "the first host keeps what it advertised");
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn a_reconnect_to_an_earlier_host_finds_its_export_support() {
        forget_connection();
        let canvas = page_canvas();
        let a1 = Host::connect("host-a-test", &canvas).unwrap();
        a1.listen(|_| {});
        let _b = Host::connect("host-b-test", &canvas).unwrap();
        let a2 = Host::connect("host-a-test", &canvas).unwrap();
        announce_export(&canvas, "host-a-test", true);
        assert!(a2.supports_export(), "A, B, A: the third connection shares A's flag");
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn a_remounted_canvas_gains_export_support_from_its_own_host() {
        forget_connection();
        let old = page_canvas();
        let first = Host::connect("remount-test", &old).unwrap();
        first.listen(|_| {});
        announce_export(&old, "remount-test", true);
        let new = page_canvas();
        let remounted = Host::connect("remount-test", &new).unwrap();
        remounted.listen(|_| {});
        assert!(!remounted.supports_export(), "a canvas whose host never advertised export does not export");
        assert!(crate::files::page_save_for("copy.pdf", b"copy", craft_host::WriteIntent::Copy).is_none());
        // The old canvas's listener is still alive: its `host` must not change the new connection.
        announce_export(&old, "remount-test", false);
        announce_export(&old, "remount-test", true);
        assert!(!remounted.supports_export(), "a `host` on the old canvas is not the new host");
        announce_export(&new, "remount-test", true);
        assert!(remounted.supports_export(), "its own host answered with export");
        assert!(first.supports_export());
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn a_live_canvas_is_not_evicted_by_later_connections() {
        forget_connection();
        let c1 = page_canvas();
        let first = Host::connect("evict-test", &c1).unwrap();
        first.listen(|_| {});
        announce_export(&c1, "evict-test", true);
        // Many live (listening) hosts: later connections must never evict a live entry.
        let others: Vec<Host> = (0..20)
            .map(|_| {
                let host = Host::connect("evict-test", &page_canvas()).unwrap();
                host.listen(|_| {});
                host
            })
            .collect();
        assert!(others.iter().all(|host| !host.supports_export()));
        let again = Host::connect("evict-test", &c1).unwrap();
        assert!(again.supports_export(), "the live canvas's listener still updates the flag a reconnect finds");
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn parent_transports_match_by_window_and_origin() {
        let window = web_sys::window().unwrap();
        let origin = window.location().origin().unwrap();
        let parent = |origin: &str| Transport::Parent { window: window.clone(), parent: window.clone(), origin: origin.to_owned() };
        assert!(parent(&origin).same_target(&parent(&origin)));
        assert!(!parent(&origin).same_target(&parent("https://other.example")), "another origin is another host");
        assert!(!parent(&origin).same_target(&Transport::Page { canvas: page_canvas().into() }));
    }

    #[wasm_bindgen_test]
    fn attach_pdf_checks_page_rectangle_and_bytes() {
        let valid = || {
            obj(&[
                ("name", "../sheet.pdf".into()),
                ("bytes", buffer(3).into()),
                ("page", 2.into()),
                ("insertion", js_sys::Array::of3(&10.into(), &20.into(), &3.into()).into()),
                ("width", 100.into()),
                ("height", 80.into()),
            ])
        };
        let Some(Message::AttachPdf { name, bytes, page, insertion, width, height }) = read(Incoming::AttachPdf, &valid()) else {
            panic!("valid attachment must be delivered");
        };
        assert_eq!(name, "sheet.pdf");
        assert_eq!(bytes.length(), 3);
        assert_eq!((page, insertion, width, height), (2, [10.0, 20.0, 3.0], 100.0, 80.0));
        for (key, value) in [
            ("bytes", JsValue::NULL),
            ("bytes", detached().into()),
            ("page", 0.into()),
            ("page", 1.5.into()),
            ("page", f64::INFINITY.into()),
            ("page", 4294967296.0.into()),
            ("insertion", js_sys::Array::of2(&0.into(), &0.into()).into()),
            ("insertion", js_sys::Array::of3(&0.into(), &f64::NAN.into(), &0.into()).into()),
            ("width", 0.into()),
            ("height", (-1).into()),
            ("width", "100".into()),
        ] {
            let data = valid();
            js_sys::Reflect::set(&data, &key.into(), &value).unwrap();
            assert!(read(Incoming::AttachPdf, &data).is_none(), "invalid {key} must be dropped");
        }
    }

    fn index_list(entries: &[JsValue]) -> JsValue {
        let list = js_sys::Array::new();
        for entry in entries {
            list.push(entry);
        }
        obj(&[("indexes", list.into())])
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// What the app is handed for a `fonts` message: the indexes, or why the bridge refused the list.
    fn fonts(data: &JsValue) -> Result<Vec<FontIndex>, FontsProblem> {
        match read(Incoming::Fonts, data) {
            // A list the bridge took must copy; one it refuses is the bridge's problem, not the copy's.
            Some(Message::Fonts { indexes }) => Ok(indexes?.iter().map(|index| index.copy().expect("a list the bridge took copies")).collect()),
            _ => panic!("a fonts message always reaches the app"),
        }
    }

    /// `buffer` with its contents transferred away: it reads 0 bytes, and `Uint8Array::new` on it throws.
    fn detach(buffer: &js_sys::ArrayBuffer) {
        let global = js_sys::global();
        let clone = js_sys::Reflect::get(&global, &JsValue::from_str("structuredClone")).and_then(|f| f.dyn_into::<js_sys::Function>());
        let options = obj(&[("transfer", js_sys::Array::of1(buffer).into())]);
        assert!(matches!(clone, Ok(f) if f.call2(&global, buffer, &options).is_ok()), "structuredClone transfers it away");
    }

    fn good_url() -> JsValue {
        obj(&[("url", "https://fonts.example/i.json".into()), ("sha256", SHA.into())])
    }

    #[wasm_bindgen_test]
    fn fonts_take_both_forms_of_index() {
        let array = js_sys::Uint8Array::from(&[1u8, 2, 3][..]);
        let source = js_sys::Uint8Array::from(&[0u8, 1, 2, 3, 4, 5, 6, 7][..]);
        let window = js_sys::Uint8Array::new_with_byte_offset_and_length(&source.buffer(), 2, 3);
        let data = index_list(&[good_url(), obj(&[("bytes", array.into())]), obj(&[("bytes", buffer(2).into())]), obj(&[("bytes", window.into())])]);
        assert_eq!(
            fonts(&data),
            Ok(vec![
                FontIndex::Url { url: "https://fonts.example/i.json".into(), sha256: SHA.into() },
                FontIndex::Bytes(vec![1, 2, 3]),
                FontIndex::Bytes(vec![0, 0]),
                FontIndex::Bytes(vec![2, 3, 4]),
            ])
        );
    }

    #[wasm_bindgen_test]
    fn a_fonts_list_has_one_to_sixteen_entries() {
        for data in [obj(&[]), obj(&[("indexes", "https://fonts.example/i.json".into())]), obj(&[("indexes", obj(&[]))]), JsValue::NULL] {
            assert_eq!(fonts(&data), Err(FontsProblem::NotAList));
        }
        assert_eq!(fonts(&index_list(&[])), Err(FontsProblem::NoIndexes));
        let many: Vec<JsValue> = (0..=MAX_FONT_INDEXES).map(|_| good_url()).collect();
        assert_eq!(fonts(&index_list(&many)), Err(FontsProblem::TooMany));
        assert_eq!(fonts(&index_list(&many[1..])).map(|i| i.len()), Ok(MAX_FONT_INDEXES));
    }

    #[wasm_bindgen_test]
    fn a_fonts_message_with_one_bad_entry_is_refused_whole_with_its_problem() {
        let a = "https://a.example/i";
        let detached = buffer(8);
        detach(&detached);
        for (entry, problem) in [
            (JsValue::from_str("a string"), FontsProblem::BadEntry),
            (obj(&[]), FontsProblem::BadEntry),
            (obj(&[("bytes", buffer(1).into()), ("url", a.into()), ("sha256", SHA.into())]), FontsProblem::BadEntry),
            (obj(&[("bytes", buffer(1).into()), ("sha256", SHA.into())]), FontsProblem::BadEntry),
            (obj(&[("bytes", "text".into())]), FontsProblem::BadEntry),
            (obj(&[("bytes", buffer(0).into())]), FontsProblem::NoBytes),
            (obj(&[("bytes", js_sys::Uint8Array::new_with_length(0).into())]), FontsProblem::NoBytes),
            (obj(&[("bytes", js_sys::Uint8Array::new_with_length(crate::MAX_FONT_INDEX_BYTES as u32 + 1).into())]), FontsProblem::TooLarge),
            (obj(&[("bytes", detached.into())]), FontsProblem::NoBytes),
            (obj(&[("bytes", buffer(crate::MAX_FONT_INDEX_BYTES as u32 + 1).into())]), FontsProblem::TooLarge),
            (obj(&[("url", 3.into()), ("sha256", SHA.into())]), FontsProblem::BadUrl),
            (obj(&[("url", "http://a.example/i".into()), ("sha256", SHA.into())]), FontsProblem::BadUrl),
            (obj(&[("url", a.into())]), FontsProblem::BadSha256),
            (obj(&[("url", a.into()), ("sha256", SHA.to_uppercase().into())]), FontsProblem::BadSha256),
        ] {
            assert_eq!(fonts(&index_list(&[good_url(), entry])), Err(problem));
        }
    }

    #[wasm_bindgen_test]
    fn the_bytes_are_copied_only_when_the_app_takes_them() {
        let buffer = buffer(4);
        let Some(Message::Fonts { indexes: Ok(indexes) }) = read(Incoming::Fonts, &index_list(&[obj(&[("bytes", buffer.clone().into())])])) else {
            panic!("a valid list is read");
        };
        // Written after the message was read: the app's copy sees it, so nothing was copied before.
        js_sys::Uint8Array::new(&buffer).fill(7, 0, 4);
        assert_eq!(indexes[0].copy(), Ok(FontIndex::Bytes(vec![7; 4])));
        detach(&buffer);
        assert_eq!(indexes[0].copy(), Err(FontsProblem::NoBytes), "transferred away before the app took it");
    }

    #[wasm_bindgen_test]
    fn font_bytes_are_measured_and_copied_as_the_view_holds_them() {
        let view = js_sys::Uint8Array::new_with_byte_offset_and_length(&counting(8), 2, 3);
        define(&view, "byteLength", (crate::MAX_FONT_INDEX_BYTES as f64 + 1.0).into());
        define(&view, "buffer", buffer(8).into());
        define(&view, "subarray", js_sys::Function::new_no_args("throw new Error('subarray')").into());
        assert_eq!(fonts(&index_list(&[obj(&[("bytes", view.into())])])), Ok(vec![FontIndex::Bytes(vec![2, 3, 4])]));
    }

    #[wasm_bindgen_test]
    fn an_object_posing_as_font_bytes_is_a_bad_entry() {
        for prototype in [js_sys::Object::get_prototype_of(&js_sys::Uint8Array::new_with_length(0)), js_sys::Object::get_prototype_of(&buffer(0))] {
            let posing: JsValue = js_sys::Object::create(&prototype).into();
            assert_eq!(fonts(&index_list(&[obj(&[("bytes", posing)])])), Err(FontsProblem::BadEntry));
        }
    }

    #[wasm_bindgen_test]
    fn a_buffer_past_4_gib_keeps_its_size() {
        // A buffer's pages are committed only when written, so a 4 GiB + 10 byte one costs little.
        let past = 4_294_967_306.0;
        // Safari caps a buffer at 4 GiB: a browser that can't make one can't be handed one either.
        match js_sys::Reflect::construct(&js_sys::ArrayBuffer::new(0).constructor(), &js_sys::Array::of1(&past.into())) {
            Ok(big) => assert_eq!(FileData::Bytes(js_sys::Uint8Array::new(&big)).size(), past, "not wrapped to a small length"),
            Err(_) => web_sys::console::log_1(&"skipped: this browser can't make a 4 GiB + 10 byte ArrayBuffer".into()),
        }
        let unreadable: js_sys::Uint8Array = obj(&[]).unchecked_into();
        assert_eq!(FileData::Bytes(unreadable).size(), f64::INFINITY, "an unreadable length is over every limit");
        assert_eq!(FileData::Bytes(js_sys::Uint8Array::new(&buffer(3))).size(), 3.0);
    }

    #[wasm_bindgen_test]
    fn a_length_the_page_defined_on_its_array_is_not_the_size() {
        let array = js_sys::Uint8Array::new(&buffer(3));
        let shadow = obj(&[("value", 2.0.into())]);
        js_sys::Reflect::define_property(&array, &JsValue::from_str("byteLength"), &shadow.unchecked_into()).unwrap();
        assert_eq!(js_sys::Reflect::get(&array, &JsValue::from_str("byteLength")).unwrap().as_f64(), Some(2.0), "the shadow is in place");
        assert_eq!(FileData::Bytes(array).size(), 3.0);
    }

    /// A buffer of `len` bytes counting up from 0.
    fn counting(len: u8) -> js_sys::ArrayBuffer {
        let buffer = buffer(len.into());
        js_sys::Uint8Array::new(&buffer).copy_from(&(0..len).collect::<Vec<_>>());
        buffer
    }

    fn define(object: &JsValue, field: &str, value: JsValue) {
        let descriptor: js_sys::Object = obj(&[("value", value)]).unchecked_into();
        js_sys::Reflect::define_property(object.unchecked_ref::<js_sys::Object>(), &JsValue::from_str(field), &descriptor).unwrap();
    }

    #[wasm_bindgen_test]
    fn an_empty_view_copies_as_empty() {
        assert_eq!(copy_bytes(&js_sys::Uint8Array::new(&buffer(0)), 0), Ok(Vec::new()));
    }

    #[wasm_bindgen_test]
    fn fields_the_page_defined_on_its_array_play_no_part() {
        let view = js_sys::Uint8Array::new_with_byte_offset_and_length(&counting(8), 4, 3);
        define(&view, "byteLength", 8.into());
        define(&view, "byteOffset", 0.into());
        define(&view, "buffer", buffer(8).into());
        define(&view, "subarray", js_sys::Function::new_no_args("throw new Error('subarray')").into());
        define(&view, "constructor", js_sys::Function::new_no_args("throw new Error('constructor')").into());
        assert_eq!(copy_bytes(&view, 3), Ok(vec![4, 5, 6]));
    }

    #[wasm_bindgen_test]
    fn a_detached_view_is_unreadable_not_empty() {
        let buffer = counting(4);
        let view = js_sys::Uint8Array::new(&buffer);
        buffer.transfer().expect("ArrayBuffer.prototype.transfer");
        assert_eq!(byte_count(&view), 0.0, "a detached view measures as empty");
        assert_eq!(copy_bytes(&view, 4), Err(BytesRefused::Unreadable));
    }

    #[wasm_bindgen_test]
    fn a_view_its_resizable_buffer_shrank_past_is_unreadable_not_empty() {
        let options = obj(&[("maxByteLength", 8.into())]);
        let buffer: js_sys::ArrayBuffer =
            js_sys::Reflect::construct(&js_sys::ArrayBuffer::new(0).constructor(), &js_sys::Array::of2(&8.into(), &options))
                .unwrap()
                .unchecked_into();
        let view = js_sys::Uint8Array::new_with_byte_offset_and_length(&buffer, 4, 4);
        let resize: js_sys::Function = js_sys::Reflect::get(&buffer, &JsValue::from_str("resize")).unwrap().unchecked_into();
        resize.call1(&buffer, &2.into()).unwrap();
        assert_eq!(byte_count(&view), 0.0, "out of bounds, it measures as empty");
        assert_eq!(copy_bytes(&view, 4), Err(BytesRefused::Unreadable));
    }

    #[wasm_bindgen_test]
    fn what_isnt_a_typed_array_is_unreadable() {
        let posing: js_sys::Uint8Array =
            js_sys::Object::create(&js_sys::Object::get_prototype_of(&js_sys::Uint8Array::new_with_length(0))).unchecked_into();
        assert_eq!(copy_bytes(&posing, 3), Err(BytesRefused::Unreadable), "an object with Uint8Array's prototype");
    }

    /// Past what any allocator gives, so the reservation fails as a real one would: an infallible
    /// `Vec::with_capacity` or `to_vec` aborts here instead.
    #[wasm_bindgen_test]
    fn bytes_the_memory_cant_hold_are_refused_uncopied() {
        let refused = copied(usize::MAX, |_: &mut [u8]| panic!("copied with no room"));
        assert_eq!(refused, Err(BytesRefused::NoMemory { size: usize::MAX }));
    }

    #[wasm_bindgen_test]
    fn a_blob_is_measured_by_its_own_getter_and_never_copied() {
        let blob = web_sys::Blob::new_with_u8_array_sequence(&js_sys::Array::of1(&js_sys::Uint8Array::new(&counting(3)))).unwrap();
        define(&blob, "size", 1.into());
        assert_eq!(FileData::Blob(blob.clone()).size(), 3.0, "not the size the page defined");
        let posing: web_sys::Blob = js_sys::Object::create(&js_sys::Object::get_prototype_of(&web_sys::Blob::new().unwrap())).unchecked_into();
        assert_eq!(FileData::Blob(posing).size(), f64::INFINITY, "an object with Blob's prototype doesn't throw");
    }

    fn buffer(len: u32) -> js_sys::ArrayBuffer {
        js_sys::ArrayBuffer::new(len)
    }

    /// A buffer the page transferred away, so no view can be built on it.
    fn detached() -> js_sys::ArrayBuffer {
        let detached = buffer(3);
        detached.transfer().expect("ArrayBuffer.prototype.transfer");
        detached
    }

    /// A page host for picks on `canvas`: it records each `pick` and answers it at once with what `answer` gives for
    /// the pick's id (fields of a `picked`; `None`: no answer).
    fn pick_host(canvas: &web_sys::Element, app: &str, answer: impl Fn(&str) -> Option<JsValue> + 'static) -> Rc<RefCell<Vec<JsValue>>> {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let (seen, target, picked) = (asked.clone(), canvas.clone(), format!("{app}:picked"));
        let on_pick = Closure::<dyn Fn(web_sys::CustomEvent)>::new(move |event: web_sys::CustomEvent| {
            let pick = event.detail();
            let id = get(&pick, "id").as_string().unwrap();
            seen.borrow_mut().push(pick);
            if let Some(fields) = answer(&id) {
                js_sys::Reflect::set(&fields, &"id".into(), &id.as_str().into()).unwrap();
                let init = web_sys::CustomEventInit::new();
                init.set_detail(&fields);
                target.dispatch_event(&web_sys::CustomEvent::new_with_event_init_dict(&picked, &init).unwrap()).unwrap();
            }
        });
        canvas.add_event_listener_with_callback(&format!("{app}:pick"), on_pick.as_ref().unchecked_ref()).unwrap();
        on_pick.forget();
        asked
    }

    fn announce(canvas: &web_sys::Element, app: &str, fields: &[(&str, JsValue)]) {
        let init = web_sys::CustomEventInit::new();
        init.set_detail(&obj(fields));
        canvas.dispatch_event(&web_sys::CustomEvent::new_with_event_init_dict(&format!("{app}:host"), &init).unwrap()).unwrap();
    }

    fn picked_files(files: &[(&str, &[u8])]) -> JsValue {
        let list: js_sys::Array =
            files.iter().map(|(name, bytes)| obj(&[("name", (*name).into()), ("bytes", js_sys::Uint8Array::from(*bytes).into())])).collect();
        obj(&[("files", list.into())])
    }

    #[wasm_bindgen_test]
    fn an_open_goes_to_a_host_that_takes_picks_and_its_files_answer_it() {
        use craft_host::{Files as _, PickRequest, Picked};
        forget_connection();
        let canvas = page_canvas();
        let host = Host::connect("pick-test", &canvas).unwrap();
        let heard = Rc::new(Cell::new(0));
        let count = heard.clone();
        host.listen(move |_| count.set(count.get() + 1));
        let asked = pick_host(&canvas, "pick-test", |_| Some(picked_files(&[("folder/Report.docx", b"doc")])));
        let files = craft_platform::browser_files::BrowserFiles::new(|| {}).page_picks(crate::files::page_pick);

        announce(&canvas, "pick-test", &[("export", true.into())]);
        assert!(!host.supports_picks(), "a host that does not say pick: true gets no pick");
        announce(&canvas, "pick-test", &[("pick", true.into())]);
        assert!(host.supports_picks());

        let id = files.pick(PickRequest::open("document").filter("Word", &["DOCX", ".docx", "odt"]));
        assert_eq!(files.take_answer(id), Some(Picked::Contents(vec![("Report.docx".into(), b"doc".to_vec())])));
        let pick = asked.borrow()[0].clone();
        assert_eq!(get(&pick, "purpose").as_string().as_deref(), Some("document"));
        let accept: Vec<String> = js_sys::Array::from(&get(&pick, "accept")).iter().filter_map(|a| a.as_string()).collect();
        assert_eq!(accept, [".docx", ".odt"], "each type once, as the browser's accept names it");
        assert_eq!(get(&pick, "multiple").as_bool(), Some(false));
        assert_eq!(heard.get(), 2, "the app's handler heard the two host messages and no picked");
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn a_pick_is_answered_once_and_within_what_it_takes() {
        use craft_host::{Files as _, PickRequest, Picked};
        forget_connection();
        let canvas = page_canvas();
        let host = Host::connect("pick-once-test", &canvas).unwrap();
        host.listen(|_| {});
        let replies = Rc::new(RefCell::new(VecDeque::from([
            picked_files(&[("a.png", b"a"), ("b.png", b"b")]),
            obj(&[("cancelled", true.into())]),
            obj(&[("open", true.into())]),
            obj(&[("files", "not a list".into())]),
            picked_files(&[("big.png", &[0; 64])]),
        ])));
        let next = replies.clone();
        pick_host(&canvas, "pick-once-test", move |_| next.borrow_mut().pop_front());
        announce(&canvas, "pick-once-test", &[("pick", true.into())]);
        let files = craft_platform::browser_files::BrowserFiles::new(|| {}).page_picks(crate::files::page_pick);

        let mut answers = Vec::new();
        for _ in 0..4 {
            let id = files.pick(PickRequest::open("image"));
            answers.push(files.take_answer(id));
        }
        assert!(matches!(answers[0], Some(Picked::Failed(_))), "two files for an Open of one fail the pick");
        assert_eq!(answers[1], Some(Picked::Cancelled));
        assert_eq!(answers[2], Some(Picked::Cancelled), "the host opened the document itself");
        assert!(matches!(answers[3], Some(Picked::Failed(_))), "an answer the contract does not describe");
        let id = files.pick_with_read_limit(PickRequest::open_many("image"), 16);
        assert!(matches!(files.take_answer(id), Some(Picked::Failed(_))), "a file over the read limit");

        // A second picked for an id already answered, or one never asked, changes nothing.
        let init = web_sys::CustomEventInit::new();
        init.set_detail(&obj(&[("id", "pick-1".into()), ("cancelled", true.into())]));
        canvas.dispatch_event(&web_sys::CustomEvent::new_with_event_init_dict("pick-once-test:picked", &init).unwrap()).unwrap();
        assert_eq!(files.take_answer(id), None);

        // A service that holds no files fails even an Open of one.
        let none = craft_platform::browser_files::BrowserFiles::new(|| {})
            .limits(craft_platform::browser_files::PickLimits { files: 0, pending_bytes: 1 << 20 })
            .page_picks(crate::files::page_pick);
        replies.borrow_mut().push_back(picked_files(&[("one.png", b"1")]));
        let id = none.pick(PickRequest::open("image"));
        assert!(matches!(none.take_answer(id), Some(Picked::Failed(_))));
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn a_pick_posted_through_one_connection_is_answered_through_the_one_that_listens() {
        use craft_host::{Files as _, PickRequest, Picked};
        forget_connection();
        let canvas = page_canvas();
        let listening = Host::connect("pick-shared-test", &canvas).unwrap();
        listening.listen(|_| {});
        // A second connection to the same host, which does not listen, is the one the file service posts through.
        let posting = Host::connect("pick-shared-test", &canvas).unwrap();
        let replies = Rc::new(RefCell::new(VecDeque::from([picked_files(&[("first.txt", b"1")]), picked_files(&[("second.txt", b"2")])])));
        let next = replies.clone();
        pick_host(&canvas, "pick-shared-test", move |_| next.borrow_mut().pop_front());
        announce(&canvas, "pick-shared-test", &[("pick", true.into())]);
        assert!(posting.supports_picks());
        let files = craft_platform::browser_files::BrowserFiles::new(|| {}).page_picks(crate::files::page_pick);

        let first = files.pick(PickRequest::open("document"));
        let second = files.pick(PickRequest::open("document"));
        assert_eq!(files.take_answer(first), Some(Picked::Contents(vec![("first.txt".into(), b"1".to_vec())])));
        assert_eq!(files.take_answer(second), Some(Picked::Contents(vec![("second.txt".into(), b"2".to_vec())])), "each pick gets its own answer");
        drop(listening);
        forget_connection();
    }

    /// Sends the host's `picked` for `id` with `fields`, as a host that answers later than the pick.
    fn answer_later(canvas: &web_sys::Element, app: &str, id: &str, fields: JsValue) {
        js_sys::Reflect::set(&fields, &"id".into(), &id.into()).unwrap();
        let init = web_sys::CustomEventInit::new();
        init.set_detail(&fields);
        canvas.dispatch_event(&web_sys::CustomEvent::new_with_event_init_dict(&format!("{app}:picked"), &init).unwrap()).unwrap();
    }

    fn pick_ids(asked: &Rc<RefCell<Vec<JsValue>>>) -> Vec<String> {
        asked.borrow().iter().map(|pick| get(pick, "id").as_string().unwrap()).collect()
    }

    #[wasm_bindgen_test]
    fn picks_outstanding_from_two_connections_keep_their_own_answers() {
        use craft_host::{Files as _, PickRequest, Picked};
        forget_connection();
        let canvas = page_canvas();
        let listening = Host::connect("pick-outstanding-test", &canvas).unwrap();
        listening.listen(|_| {});
        let asked = pick_host(&canvas, "pick-outstanding-test", |_| None);
        announce(&canvas, "pick-outstanding-test", &[("pick", true.into())]);
        let files = craft_platform::browser_files::BrowserFiles::new(|| {}).page_picks(crate::files::page_pick);

        // Each pick goes out through the connection made last; both wait while the host has answered neither.
        let _first_poster = Host::connect("pick-outstanding-test", &canvas).unwrap();
        let first = files.pick(PickRequest::open("document"));
        let _second_poster = Host::connect("pick-outstanding-test", &canvas).unwrap();
        let second = files.pick(PickRequest::open("document"));
        let ids = pick_ids(&asked);
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1], "two connections to one host never give out the same pick id");

        answer_later(&canvas, "pick-outstanding-test", &ids[1], picked_files(&[("second.txt", b"2")]));
        answer_later(&canvas, "pick-outstanding-test", &ids[0], picked_files(&[("first.txt", b"1")]));
        assert_eq!(files.take_answer(first), Some(Picked::Contents(vec![("first.txt".into(), b"1".to_vec())])));
        assert_eq!(files.take_answer(second), Some(Picked::Contents(vec![("second.txt".into(), b"2".to_vec())])));
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn the_hosts_open_for_a_pick_the_app_gave_up_does_not_reach_it() {
        use craft_host::{Files as _, PickRequest};
        forget_connection();
        let canvas = page_canvas();
        let opened = Rc::new(Cell::new(0));
        // Two connections listen on the same canvas: each hears every `open`.
        let listeners: Vec<Host> = (0..2).map(|_| Host::connect("pick-open-test", &canvas).unwrap()).collect();
        for host in &listeners {
            let count = opened.clone();
            host.listen(move |message| {
                if matches!(message, Message::Open { .. }) {
                    count.set(count.get() + 1);
                }
            });
        }
        let asked = pick_host(&canvas, "pick-open-test", |_| None);
        announce(&canvas, "pick-open-test", &[("pick", true.into())]);
        let files = craft_platform::browser_files::BrowserFiles::new(|| {}).page_picks(crate::files::page_pick);
        let open = |pick: Option<&str>| {
            let mut fields = vec![("name", "Report.docx".into()), ("bytes", js_sys::Uint8Array::from(&b"doc"[..]).into())];
            if let Some(pick) = pick {
                fields.push(("pick", pick.into()));
            }
            let init = web_sys::CustomEventInit::new();
            init.set_detail(&obj(&fields));
            canvas.dispatch_event(&web_sys::CustomEvent::new_with_event_init_dict("pick-open-test:open", &init).unwrap()).unwrap();
        };

        let gave_up = files.pick(PickRequest::open("document"));
        files.forget(gave_up);
        let id = pick_ids(&asked)[0].clone();
        answer_later(&canvas, "pick-open-test", &id, obj(&[("open", true.into())]));
        open(Some(&id));
        assert_eq!(opened.get(), 0, "no listener opens the document of a pick the app gave up");
        open(Some(&id));
        assert_eq!(opened.get(), 0, "an open naming it again is dropped too");

        let wanted = files.pick(PickRequest::open("document"));
        let id = pick_ids(&asked)[1].clone();
        answer_later(&canvas, "pick-open-test", &id, obj(&[("open", true.into())]));
        open(Some(&id));
        assert_eq!(opened.get(), 2, "the document of a pick the app still waits for opens, for each listener");
        assert_eq!(files.take_answer(wanted), Some(craft_host::Picked::Cancelled), "the pick itself took no file");
        open(None);
        assert_eq!(opened.get(), 4, "an open that names no pick is the host's own, as before");
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn of_several_picked_files_those_that_fit_are_taken() {
        use craft_host::{Files as _, PickRequest, Picked};
        forget_connection();
        let canvas = page_canvas();
        let host = Host::connect("pick-fit-test", &canvas).unwrap();
        host.listen(|_| {});
        pick_host(&canvas, "pick-fit-test", |_| Some(picked_files(&[("a.png", b"aa"), ("b.png", b"bbb"), ("c.png", b"c")])));
        announce(&canvas, "pick-fit-test", &[("pick", true.into())]);
        let files = craft_platform::browser_files::BrowserFiles::new(|| {})
            .limits(craft_platform::browser_files::PickLimits { files: 2, pending_bytes: 4 })
            .page_picks(crate::files::page_pick);

        let id = files.pick(PickRequest::open_many("image"));
        let Some(Picked::Contents(taken)) = files.take_answer(id) else { panic!("several files fail no pick") };
        let names: Vec<&str> = taken.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["a.png", "b.png"], "no more files than the service takes");
        assert_eq!(taken[0].1, b"aa", "a file that fits is taken");
        assert!(taken[1].1.is_empty(), "a file past the bytes the app holds comes back empty, as from the browser");
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn a_file_over_the_asked_read_limit_fails_the_pick_before_the_held_bytes_empty_it() {
        use craft_host::{Files as _, PickRequest, Picked};
        forget_connection();
        let canvas = page_canvas();
        let host = Host::connect("pick-limit-test", &canvas).unwrap();
        host.listen(|_| {});
        pick_host(&canvas, "pick-limit-test", |_| Some(picked_files(&[("a.png", b"aa"), ("b.png", b"bbb")])));
        announce(&canvas, "pick-limit-test", &[("pick", true.into())]);
        let files = craft_platform::browser_files::BrowserFiles::new(|| {})
            .limits(craft_platform::browser_files::PickLimits { files: 2, pending_bytes: 4 })
            .page_picks(crate::files::page_pick);

        // b.png fits neither the bytes held nor the read limit: the browser's picker refuses the whole pick.
        let id = files.pick_with_read_limit(PickRequest::open_many("image"), 2);
        assert!(matches!(files.take_answer(id), Some(Picked::Failed(_))), "a file over the asked limit is not left empty");
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn a_picked_blob_fails_the_pick_even_when_it_would_not_fit() {
        use craft_host::{Files as _, PickRequest, Picked};
        forget_connection();
        let canvas = page_canvas();
        let host = Host::connect("pick-blob-test", &canvas).unwrap();
        host.listen(|_| {});
        pick_host(&canvas, "pick-blob-test", |_| {
            let blob = web_sys::Blob::new_with_u8_array_sequence(&js_sys::Array::of1(&js_sys::Uint8Array::from(&b"bbbbb"[..]))).unwrap();
            let entry = obj(&[("name", "b.png".into()), ("file", blob.into())]);
            Some(obj(&[("files", js_sys::Array::of1(&entry).into())]))
        });
        announce(&canvas, "pick-blob-test", &[("pick", true.into())]);
        let files = craft_platform::browser_files::BrowserFiles::new(|| {})
            .limits(craft_platform::browser_files::PickLimits { files: 2, pending_bytes: 4 })
            .page_picks(crate::files::page_pick);

        let id = files.pick(PickRequest::open_many("image"));
        assert!(matches!(files.take_answer(id), Some(Picked::Failed(_))), "a Blob is refused, not left empty as a file that does not fit");
        forget_connection();
    }

    #[wasm_bindgen_test]
    fn a_page_with_two_hosts_keeps_picks_with_the_browser() {
        forget_connection();
        let first = page_canvas();
        let a = Host::connect("pick-hosts-test", &first).unwrap();
        let again = Host::connect("pick-hosts-test", &first).unwrap();
        assert!(one_host(), "two connections to one canvas are one host");
        let second = page_canvas();
        let b = Host::connect("pick-hosts-test", &second).unwrap();
        assert!(!one_host(), "a second canvas is a second host, and the file service cannot tell which one asked");
        drop((a, again, b));
        forget_connection();
    }
}
