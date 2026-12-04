//! The bridge an app's web shell calls: find the host, hear its messages, post the app's.
//!
//! ```ignore
//! if let Some(host) = craft_web_host::web::Host::connect("pdfcraft", &canvas) {
//!     host.listen(move |message| inbox.push(message));
//!     host.post_ready(env!("CARGO_PKG_VERSION"), false);
//! }
//! ```

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use web_sys::js_sys;

use crate::{Inbox, Incoming, Mode, Outgoing, VERSION, cleaned_name, file_name, message_type};

/// A file the host passes in, not yet copied into the app's memory: check its size first.
pub enum FileData {
    /// `bytes`: an `ArrayBuffer` or `Uint8Array`, viewed in place.
    Bytes(js_sys::Uint8Array),
    /// `file`: a `File` or `Blob`, for the app to read in slices.
    Blob(web_sys::Blob),
}

impl FileData {
    /// The file's length in bytes, from the data itself (a host's `size` field is not trusted).
    pub fn size(&self) -> f64 {
        match self {
            Self::Bytes(array) => f64::from(array.length()),
            Self::Blob(blob) => blob.size(),
        }
    }
}

/// A message from the host.
pub enum Message {
    /// What the host supports; `handoff`: it routes files the app hands off.
    Host { version: String, handoff: bool },
    /// Open a document as File › Open would. `name` is already cleaned ([`crate::cleaned_name`]); `None` when the page
    /// sent no name or one that cleans to nothing.
    Open { name: Option<String>, data: FileData },
    /// Attach one PDF page to the current drawing without opening another document.
    /// Bytes stay a view until the app checks their length. Page numbers start at one.
    AttachPdf { name: String, bytes: js_sys::Uint8Array, page: u32, insertion: [f64; 3], width: f64, height: f64 },
    /// The save with this `id` is stored.
    Saved { id: String },
    /// The host gave a handed-off file to the app that edits it.
    HandoffDone { name: String, app: String },
}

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
    commands: PendingCommands,
    queued_bytes: Cell<usize>,
    queued_id_bytes: Cell<usize>,
    repaint: SharedRepaint,
}

/// The connection to the page hosting the app. Clones share the one connection.
#[derive(Clone)]
pub struct Host(Rc<Inner>);

thread_local! {
    /// The connection [`Host::connect`] made, for the services that deliver through the page
    /// ([`crate::files::BrowserFiles`]).
    static CONNECTED: RefCell<Option<Host>> = const { RefCell::new(None) };
}

/// The connection to the hosting page, once [`Host::connect`] found one.
pub(crate) fn connected() -> Option<Host> {
    CONNECTED.with(|connected| connected.borrow().clone())
}

/// Commands the host sent, waiting for the next frame: (id, params JSON, request id).
type PendingCommands = RefCell<Vec<(String, String, Option<String>)>>;

/// A callback that wakes the frame loop when a command is queued.
type Repaint = Rc<dyn Fn()>;

/// The callback `set_repaint` installs, if any.
type SharedRepaint = RefCell<Option<Repaint>>;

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
        let host = Self(Rc::new(Inner {
            app,
            transport,
            dirty: Cell::new(None),
            commands: RefCell::new(Vec::new()),
            queued_bytes: Cell::new(0),
            queued_id_bytes: Cell::new(0),
            repaint: RefCell::new(None),
        }));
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
        let host = self.clone();
        match &self.0.transport {
            Transport::Parent { window, parent, origin } => {
                let (parent, origin, inbox, host) = (parent.clone(), origin.clone(), inbox.clone(), host.clone());
                let on_message = Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
                    if !same_source(&event, &parent, &origin) {
                        return;
                    }
                    let data = event.data();
                    let Some(kind) = string(&data, "type").and_then(|t| Incoming::parse(app, &t)) else { return };
                    if kind == Incoming::Cmd {
                        let id_raw = match bounded_string(&data, "id") {
                            Ok(id) => id,
                            Err(_) => {
                                host.post_response("", None, false, Some(&format!("id is larger than {} bytes", crate::MAX_ID_BYTES)));
                                let _repaint_cb = host.0.repaint.borrow().clone();
                                if let Some(f) = _repaint_cb {
                                    f();
                                }
                                return;
                            }
                        };
                        let request_id = match bounded_string(&data, "requestId") {
                            Ok(id) => id,
                            Err(_) => {
                                let id_text = id_raw.as_deref().filter(|i| !i.trim().is_empty()).unwrap_or("");
                                host.post_response(id_text, None, false, Some(&format!("requestId is larger than {} bytes", crate::MAX_ID_BYTES)));
                                let _repaint_cb = host.0.repaint.borrow().clone();
                                if let Some(f) = _repaint_cb {
                                    f();
                                }
                                return;
                            }
                        };
                        let Some(id) = id_raw.filter(|i| !i.trim().is_empty()) else {
                            host.post_response("", request_id.as_deref(), false, Some("a command needs an id"));
                            let _repaint_cb = host.0.repaint.borrow().clone();
                            if let Some(f) = _repaint_cb {
                                f();
                            }
                            return;
                        };
                        let params = match js_sys::Reflect::get(&data, &JsValue::from_str("params")) {
                            Err(_) => {
                                host.post_response(&id, request_id.as_deref(), false, Some("params could not be read"));
                                let _repaint_cb = host.0.repaint.borrow().clone();
                                if let Some(f) = _repaint_cb {
                                    f();
                                }
                                return;
                            }
                            Ok(v) if v.is_undefined() || v.is_null() => "{}".to_string(),
                            Ok(v) => {
                                let Some(js) = v.dyn_ref::<js_sys::JsString>() else {
                                    host.post_response(&id, request_id.as_deref(), false, Some("params must be a string of valid JSON"));
                                    let _repaint_cb = host.0.repaint.borrow().clone();
                                    if let Some(f) = _repaint_cb {
                                        f();
                                    }
                                    return;
                                };
                                let js_len = js.length() as usize;
                                if js_len > crate::MAX_PARAMS_BYTES {
                                    host.post_response(
                                        &id,
                                        request_id.as_deref(),
                                        false,
                                        Some(&format!("params are larger than {} bytes", crate::MAX_PARAMS_BYTES)),
                                    );
                                    let _repaint_cb = host.0.repaint.borrow().clone();
                                    if let Some(f) = _repaint_cb {
                                        f();
                                    }
                                    return;
                                }
                                match v.as_string() {
                                    Some(text) if text.len() <= crate::MAX_PARAMS_BYTES => text,
                                    Some(_) => {
                                        host.post_response(
                                            &id,
                                            request_id.as_deref(),
                                            false,
                                            Some(&format!("params are larger than {} bytes", crate::MAX_PARAMS_BYTES)),
                                        );
                                        let _repaint_cb = host.0.repaint.borrow().clone();
                                        if let Some(f) = _repaint_cb {
                                            f();
                                        }
                                        return;
                                    }
                                    None => {
                                        host.post_response(&id, request_id.as_deref(), false, Some("params must be a string of valid JSON"));
                                        let _repaint_cb = host.0.repaint.borrow().clone();
                                        if let Some(f) = _repaint_cb {
                                            f();
                                        }
                                        return;
                                    }
                                }
                            }
                        };
                        let id_bytes = id.len() + request_id.as_deref().map(str::len).unwrap_or(0);
                        if !crate::has_room(
                            host.0.commands.borrow().len(),
                            host.0.queued_bytes.get(),
                            host.0.queued_id_bytes.get(),
                            params.len(),
                            id_bytes,
                        ) {
                            host.post_response(&id, request_id.as_deref(), false, Some("too many commands are waiting; try again"));
                            let _repaint_cb = host.0.repaint.borrow().clone();
                            if let Some(f) = _repaint_cb {
                                f();
                            }
                            return;
                        }
                        host.0.queued_bytes.set(host.0.queued_bytes.get().saturating_add(params.len()));
                        host.0.queued_id_bytes.set(host.0.queued_id_bytes.get().saturating_add(id_bytes));
                        host.0.commands.borrow_mut().push((id, params, request_id));
                        let _repaint_cb = host.0.repaint.borrow().clone();
                        if let Some(f) = _repaint_cb {
                            f();
                        }
                        return;
                    }
                    if let Some(message) = read(kind, &data) {
                        inbox.deliver(message);
                    }
                });
                if window.add_event_listener_with_callback("message", on_message.as_ref().unchecked_ref()).is_ok() {
                    on_message.forget();
                }
            }
            Transport::Page { canvas } => {
                for kind in Incoming::ALL {
                    let inbox = inbox.clone();
                    let host = host.clone();
                    let on_event = Closure::<dyn Fn(web_sys::CustomEvent)>::new(move |event: web_sys::CustomEvent| {
                        if kind == Incoming::Cmd {
                            let data = event.detail();
                            let id_raw = match bounded_string(&data, "id") {
                                Ok(id) => id,
                                Err(_) => {
                                    host.post_response("", None, false, Some(&format!("id is larger than {} bytes", crate::MAX_ID_BYTES)));
                                    let _repaint_cb = host.0.repaint.borrow().clone();
                                    if let Some(f) = _repaint_cb {
                                        f();
                                    }
                                    return;
                                }
                            };
                            let request_id = match bounded_string(&data, "requestId") {
                                Ok(id) => id,
                                Err(_) => {
                                    let id_text = id_raw.as_deref().filter(|i| !i.trim().is_empty()).unwrap_or("");
                                    host.post_response(
                                        id_text,
                                        None,
                                        false,
                                        Some(&format!("requestId is larger than {} bytes", crate::MAX_ID_BYTES)),
                                    );
                                    let _repaint_cb = host.0.repaint.borrow().clone();
                                    if let Some(f) = _repaint_cb {
                                        f();
                                    }
                                    return;
                                }
                            };
                            let Some(id) = id_raw.filter(|i| !i.trim().is_empty()) else {
                                host.post_response("", request_id.as_deref(), false, Some("a command needs an id"));
                                let _repaint_cb = host.0.repaint.borrow().clone();
                                if let Some(f) = _repaint_cb {
                                    f();
                                }
                                return;
                            };
                            let params = match js_sys::Reflect::get(&data, &JsValue::from_str("params")) {
                                Err(_) => {
                                    host.post_response(&id, request_id.as_deref(), false, Some("params could not be read"));
                                    let _repaint_cb = host.0.repaint.borrow().clone();
                                    if let Some(f) = _repaint_cb {
                                        f();
                                    }
                                    return;
                                }
                                Ok(v) if v.is_undefined() || v.is_null() => "{}".to_string(),
                                Ok(v) => {
                                    let Some(js) = v.dyn_ref::<js_sys::JsString>() else {
                                        host.post_response(&id, request_id.as_deref(), false, Some("params must be a string of valid JSON"));
                                        let _repaint_cb = host.0.repaint.borrow().clone();
                                        if let Some(f) = _repaint_cb {
                                            f();
                                        }
                                        return;
                                    };
                                    let js_len = js.length() as usize;
                                    if js_len > crate::MAX_PARAMS_BYTES {
                                        host.post_response(
                                            &id,
                                            request_id.as_deref(),
                                            false,
                                            Some(&format!("params are larger than {} bytes", crate::MAX_PARAMS_BYTES)),
                                        );
                                        let _repaint_cb = host.0.repaint.borrow().clone();
                                        if let Some(f) = _repaint_cb {
                                            f();
                                        }
                                        return;
                                    }
                                    match v.as_string() {
                                        Some(text) if text.len() <= crate::MAX_PARAMS_BYTES => text,
                                        Some(_) => {
                                            host.post_response(
                                                &id,
                                                request_id.as_deref(),
                                                false,
                                                Some(&format!("params are larger than {} bytes", crate::MAX_PARAMS_BYTES)),
                                            );
                                            let _repaint_cb = host.0.repaint.borrow().clone();
                                            if let Some(f) = _repaint_cb {
                                                f();
                                            }
                                            return;
                                        }
                                        None => {
                                            host.post_response(&id, request_id.as_deref(), false, Some("params must be a string of valid JSON"));
                                            let _repaint_cb = host.0.repaint.borrow().clone();
                                            if let Some(f) = _repaint_cb {
                                                f();
                                            }
                                            return;
                                        }
                                    }
                                }
                            };
                            let id_bytes = id.len() + request_id.as_deref().map(str::len).unwrap_or(0);
                            if !crate::has_room(
                                host.0.commands.borrow().len(),
                                host.0.queued_bytes.get(),
                                host.0.queued_id_bytes.get(),
                                params.len(),
                                id_bytes,
                            ) {
                                host.post_response(&id, request_id.as_deref(), false, Some("too many commands are waiting; try again"));
                                let _repaint_cb = host.0.repaint.borrow().clone();
                                if let Some(f) = _repaint_cb {
                                    f();
                                }
                                return;
                            }
                            host.0.queued_bytes.set(host.0.queued_bytes.get().saturating_add(params.len()));
                            host.0.queued_id_bytes.set(host.0.queued_id_bytes.get().saturating_add(id_bytes));
                            host.0.commands.borrow_mut().push((id, params, request_id));
                            let _repaint_cb = host.0.repaint.borrow().clone();
                            if let Some(f) = _repaint_cb {
                                f();
                            }
                            return;
                        }
                        if let Some(message) = read(kind, &event.detail()) {
                            inbox.deliver(message);
                        }
                    });
                    let name = message_type(app, kind.kind());
                    if canvas.add_event_listener_with_callback(&name, on_event.as_ref().unchecked_ref()).is_ok() {
                        on_event.forget();
                    }
                }
            }
        }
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

    /// Hand the host a file the app would otherwise download: Save, Save As, Export. With an
    /// `id`, the host answers [`Message::Saved`] once it is stored; without one the save is done
    /// once it is posted. The bytes go as a transferred `ArrayBuffer`.
    pub fn post_save(&self, name: &str, bytes: &[u8], id: Option<&str>, save_as: bool) -> Result<(), String> {
        let buffer = js_sys::Uint8Array::from(bytes).buffer();
        let mut fields =
            vec![("name", JsValue::from(file_name(Some(name), "document"))), ("bytes", buffer.clone().into()), ("saveAs", save_as.into())];
        if let Some(id) = id {
            fields.push(("id", id.into()));
        }
        self.post(Outgoing::Save, &fields, Some(&buffer))
    }

    /// The app couldn't start, couldn't take a document, or a save went unconfirmed (`id`).
    pub fn post_failed(&self, error: &str, id: Option<&str>) -> Result<(), String> {
        let mut fields = vec![("error", JsValue::from(error))];
        if let Some(id) = id {
            fields.push(("id", id.into()));
        }
        self.post(Outgoing::Failed, &fields, None)
    }

    /// Tell the host how a command (`<app>:cmd`) ended.
    pub fn post_response(&self, id: &str, request_id: Option<&str>, ok: bool, text: Option<&str>) {
        let mut fields: Vec<(&str, JsValue)> = vec![("id", JsValue::from(id))];
        if let Some(request_id) = request_id {
            fields.push(("requestId", JsValue::from(request_id)));
        }
        fields.push(("ok", JsValue::from(ok)));
        if ok {
            if let Some(value) = text {
                fields.push(("value", JsValue::from(value)));
            }
        } else {
            fields.push(("error", JsValue::from(text.unwrap_or("unknown failure"))));
        }
        let _ = self.post(Outgoing::Response, &fields, None);
    }

    /// Tell the host the document it opened has closed.
    pub fn post_doc_closed(&self) {
        let _ = self.post(Outgoing::DocClosed, &[], None);
    }

    /// Let the host wake the frame loop when a command is queued.
    pub fn set_repaint(&self, f: Rc<dyn Fn()>) {
        *self.0.repaint.borrow_mut() = Some(f);
    }

    /// Commands the host sent since the last frame, oldest first: (id, params JSON, request id).
    pub fn take_commands(&self) -> Vec<(String, String, Option<String>)> {
        self.0.queued_bytes.set(0);
        self.0.queued_id_bytes.set(0);
        std::mem::take(&mut *self.0.commands.borrow_mut())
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

/// The message a host's object describes, or `None` when a required field is missing.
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
        Incoming::Saved => Message::Saved { id: string(data, "id")? },
        Incoming::HandoffDone => {
            Message::HandoffDone { name: string(data, "name").unwrap_or_default(), app: string(data, "app").unwrap_or_default() }
        }
        Incoming::Cmd => return None,
    })
}

/// `file` (a `Blob`; its `size` field is ignored for the Blob's own) or `bytes` (an `ArrayBuffer` or `Uint8Array`), not copied.
fn file_data(data: &JsValue) -> Option<FileData> {
    let file = get(data, "file");
    if let Some(blob) = file.dyn_ref::<web_sys::Blob>() {
        return Some(FileData::Blob(blob.clone()));
    }
    let bytes = get(data, "bytes");
    if let Some(array) = bytes.dyn_ref::<js_sys::Uint8Array>() {
        Some(FileData::Bytes(array.clone()))
    } else if bytes.is_instance_of::<js_sys::ArrayBuffer>() {
        Some(FileData::Bytes(js_sys::Uint8Array::new(&bytes)))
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

/// The identifier under `key`, with its length checked on the JavaScript side before the text is
/// copied into WebAssembly memory. `Err(len)` means it is longer than [`crate::MAX_ID_BYTES`];
/// `Ok(None)` means it is missing, empty, or not a string.
fn bounded_string(data: &JsValue, key: &str) -> Result<Option<String>, usize> {
    let value = get(data, key);
    let Some(js) = value.dyn_ref::<js_sys::JsString>() else { return Ok(None) };
    let js_len = js.length() as usize;
    if js_len > crate::MAX_ID_BYTES {
        return Err(js_len);
    }
    let text = value.as_string().unwrap_or_default();
    if text.len() > crate::MAX_ID_BYTES {
        return Err(text.len());
    }
    Ok((!text.is_empty()).then_some(text))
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
            commands: RefCell::new(Vec::new()),
            queued_bytes: Cell::new(0),
            queued_id_bytes: Cell::new(0),
            repaint: RefCell::new(None),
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

    fn buffer(len: u32) -> js_sys::ArrayBuffer {
        js_sys::ArrayBuffer::new(len)
    }
}
