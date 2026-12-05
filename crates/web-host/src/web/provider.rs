use std::collections::HashSet;

use wasm_bindgen::{JsCast as _, JsValue, prelude::wasm_bindgen};
use web_sys::js_sys;

use super::{FileData, Host, error, field};
use crate::provider::{Destination, MAX_FILE_BYTES, MAX_ID_BYTES, MAX_NAME_BYTES, MAX_RESOURCES, Resource, valid_id, valid_name};
use crate::{Outgoing, VERSION};

const MAX_TIMESTAMP_BYTES: usize = 64;
const MAX_ERROR_BYTES: usize = 512;

/// A message from a host using the optional file provider.
pub enum ProviderMessage {
    /// Activate this connection or replace its current resource list.
    Resources { connection_id: String, resources: Vec<Resource> },
    /// Pause or resume new provider operations on this connection.
    Enabled { connection_id: String, enabled: bool },
    /// End this connection.
    Disconnect { connection_id: String },
    /// Supply a previously requested file. The bytes are still in the browser's memory.
    Opened { connection_id: String, request_id: String, name: String, data: FileData },
    /// A requested file could not be read.
    OpenFailed { connection_id: String, request_id: String, error: String },
    /// Answer a pending save-destination choice.
    Destination { connection_id: String, request_id: String, destination: Destination, name: Option<String>, resource_id: Option<String> },
    /// The host has durably stored a provider save.
    Saved { connection_id: String, request_id: String, resource_id: String },
    /// The host could not store a provider save.
    SaveFailed { connection_id: String, request_id: String, error: String },
}

/// An app's request on its current provider connection.
pub enum ProviderRequest<'a> {
    /// Read a file from the current resource list.
    Open { connection_id: &'a str, request_id: &'a str, resource_id: &'a str },
    /// Ask the host to choose the destination for a captured document.
    ChooseDestination {
        connection_id: &'a str,
        request_id: &'a str,
        document_id: &'a str,
        name: &'a str,
        save_as: bool,
        resource_id: Option<&'a str>,
    },
    /// Store a captured document after the host has chosen the provider.
    Save {
        connection_id: &'a str,
        request_id: &'a str,
        document_id: &'a str,
        name: &'a str,
        save_as: bool,
        resource_id: Option<&'a str>,
        bytes: &'a [u8],
    },
}

#[derive(Clone, Copy)]
enum Kind {
    Resources,
    Enabled,
    Disconnect,
    Opened,
    OpenFailed,
    Destination,
    Saved,
    SaveFailed,
}

impl Kind {
    const ALL: [Self; 8] =
        [Self::Resources, Self::Enabled, Self::Disconnect, Self::Opened, Self::OpenFailed, Self::Destination, Self::Saved, Self::SaveFailed];

    fn name(self) -> &'static str {
        match self {
            Self::Resources => "provider-resources",
            Self::Enabled => "provider-enabled",
            Self::Disconnect => "provider-disconnect",
            Self::Opened => "provider-opened",
            Self::OpenFailed => "provider-open-failed",
            Self::Destination => "provider-destination",
            Self::Saved => "provider-saved",
            Self::SaveFailed => "provider-save-failed",
        }
    }
}

impl Host {
    /// Listen for the optional provider on this host connection. The listener lives for the page,
    /// like [`Self::listen`]. Check the connection and request IDs against current app state before
    /// acting on a reply. Register both listeners before [`Self::post_ready_with_provider`].
    pub fn listen_provider(&self, handler: impl FnMut(ProviderMessage) + 'static) {
        self.listen_messages(&Kind::ALL, Kind::name, read, handler);
    }

    /// Advertise provider support on the regular `ready` message. A host may then publish a
    /// resource list to activate the extension.
    pub fn post_ready_with_provider(&self, app_version: &str, reads_files: bool) -> Result<(), String> {
        self.post(
            Outgoing::Ready,
            &[("version", VERSION.into()), ("appVersion", app_version.into()), ("file", reads_files.into()), ("provider", true.into())],
            None,
        )
    }

    /// Post a provider request on this host connection. `Save` uses the regular `save` envelope
    /// with a connection ID and a transferred `ArrayBuffer`.
    pub fn post_provider(&self, request: ProviderRequest<'_>) -> Result<(), String> {
        match request {
            ProviderRequest::Open { connection_id, request_id, resource_id } => {
                let mut fields = request_fields(connection_id, request_id)?;
                if !valid_id(resource_id) {
                    return Err("invalid provider resource identifier".into());
                }
                fields.push(("resourceId", resource_id.into()));
                self.post_kind("provider-open", &fields, None)
            }
            ProviderRequest::ChooseDestination { connection_id, request_id, document_id, name, save_as, resource_id } => {
                let fields = save_fields(connection_id, request_id, document_id, name, save_as, resource_id)?;
                self.post_kind("provider-choose-destination", &fields, None)
            }
            ProviderRequest::Save { connection_id, request_id, document_id, name, save_as, resource_id, bytes } => {
                if bytes.len() > MAX_FILE_BYTES {
                    return Err("file exceeds the provider limit".into());
                }
                let fields = save_fields(connection_id, request_id, document_id, name, save_as, resource_id)?;
                let buffer = copy_bytes(bytes).map_err(error)?.buffer();
                self.post_save_buffer(fields, buffer)
            }
        }
    }
}

#[wasm_bindgen]
extern "C" {
    // Return JavaScript copy errors so the shell can retire the pending save.
    #[wasm_bindgen(catch, js_namespace = Uint8Array, js_name = from)]
    fn copy_bytes(bytes: &[u8]) -> Result<js_sys::Uint8Array, JsValue>;

    #[wasm_bindgen(js_name = Uint8Array, extends = js_sys::Uint8Array)]
    type BufferView;

    // A page may pass a detached ArrayBuffer. Creating a view over it throws in JavaScript.
    #[wasm_bindgen(catch, constructor, js_class = "Uint8Array")]
    fn view_buffer(buffer: &js_sys::ArrayBuffer) -> Result<BufferView, JsValue>;
}

fn request_fields(connection_id: &str, request_id: &str) -> Result<Vec<(&'static str, JsValue)>, String> {
    if !valid_id(connection_id) || !valid_id(request_id) {
        return Err("invalid provider connection or request identifier".into());
    }
    Ok(vec![("connectionId", connection_id.into()), ("id", request_id.into())])
}

fn save_fields(
    connection_id: &str,
    request_id: &str,
    document_id: &str,
    name: &str,
    save_as: bool,
    resource_id: Option<&str>,
) -> Result<Vec<(&'static str, JsValue)>, String> {
    if !valid_id(document_id) || !valid_name(name) || resource_id.is_some_and(|id| !valid_id(id)) {
        return Err("invalid provider save metadata".into());
    }
    let mut fields = request_fields(connection_id, request_id)?;
    fields.extend([("documentId", document_id.into()), ("name", name.into()), ("saveAs", save_as.into())]);
    if let Some(id) = resource_id {
        fields.push(("resourceId", id.into()));
    }
    Ok(fields)
}

fn read(kind: Kind, data: &JsValue) -> Option<ProviderMessage> {
    let connection_id = id(data, "connectionId")?;
    let request_id = || id(data, "id");
    let failure = || text(&field(data, "error")?, MAX_ERROR_BYTES);
    Some(match kind {
        Kind::Resources => ProviderMessage::Resources { connection_id, resources: resources(data)? },
        Kind::Enabled => ProviderMessage::Enabled { connection_id, enabled: field(data, "enabled")?.as_bool()? },
        Kind::Disconnect => ProviderMessage::Disconnect { connection_id },
        Kind::Opened => ProviderMessage::Opened {
            connection_id,
            request_id: request_id()?,
            name: text(&field(data, "name")?, MAX_NAME_BYTES).filter(|name| valid_name(name))?,
            data: opened_file(data)?,
        },
        Kind::OpenFailed => ProviderMessage::OpenFailed { connection_id, request_id: request_id()?, error: failure()? },
        Kind::Destination => {
            let destination = match field(data, "destination")? {
                value if value == JsValue::from_str("provider") => Destination::Provider,
                value if value == JsValue::from_str("device") => Destination::Device,
                value if value == JsValue::from_str("cancel") => Destination::Cancel,
                _ => return None,
            };
            let name = optional_text(data, "name", MAX_NAME_BYTES, valid_name)?;
            let resource_id = optional_text(data, "resourceId", MAX_ID_BYTES, valid_id)?;
            if destination != Destination::Provider && resource_id.is_some() {
                return None;
            }
            ProviderMessage::Destination { connection_id, request_id: request_id()?, destination, name, resource_id }
        }
        Kind::Saved => ProviderMessage::Saved { connection_id, request_id: request_id()?, resource_id: id(data, "resourceId")? },
        Kind::SaveFailed => ProviderMessage::SaveFailed { connection_id, request_id: request_id()?, error: failure()? },
    })
}

fn resources(data: &JsValue) -> Option<Vec<Resource>> {
    let items = field(data, "resources")?;
    if !js_sys::Array::is_array(&items) {
        return None;
    }
    let length = field(&items, "length")?.as_f64()?;
    if !(0.0..=f64::from(MAX_RESOURCES)).contains(&length) || length.fract() != 0.0 {
        return None;
    }
    let resources = (0..length as u32)
        .map(|index| {
            let item = js_sys::Reflect::get(&items, &index.into()).ok()?;
            Some(Resource {
                id: id(&item, "id")?,
                name: text(&field(&item, "name")?, MAX_NAME_BYTES).filter(|name| valid_name(name))?,
                updated_at: optional_text(&item, "updatedAt", MAX_TIMESTAMP_BYTES, |value| !value.chars().any(char::is_control))?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let mut ids = HashSet::new();
    resources.iter().all(|resource| ids.insert(resource.id.as_str())).then_some(resources)
}

fn opened_file(data: &JsValue) -> Option<FileData> {
    let bytes = field(data, "bytes")?;
    let file = field(data, "file")?;
    match (missing(&bytes), missing(&file)) {
        (true, false) => {
            let blob = file.dyn_into::<web_sys::Blob>().ok()?;
            let size = native_file_size(builtin_prototype("Blob")?, "size", &blob)?;
            within_file_limit(size).then_some(FileData::Blob(blob))
        }
        (false, true) => match bytes.dyn_into::<js_sys::Uint8Array>() {
            Ok(view) => {
                // The byteLength getter lives on the shared typed-array prototype.
                let array_prototype = builtin_prototype("Uint8Array")?;
                let prototype = js_sys::Reflect::get_prototype_of(&array_prototype).ok()?;
                let size = native_file_size(prototype, "byteLength", &view)?;
                within_file_limit(size).then_some(FileData::Bytes(view))
            }
            Err(bytes) => {
                let buffer = bytes.dyn_ref::<js_sys::ArrayBuffer>()?;
                let size = native_file_size(builtin_prototype("ArrayBuffer")?, "byteLength", buffer)?;
                if !within_file_limit(size) {
                    return None;
                }
                Some(FileData::Bytes(BufferView::view_buffer(buffer).ok()?.into()))
            }
        },
        _ => None,
    }
}

fn builtin_prototype(constructor: &str) -> Option<js_sys::Object> {
    let constructor = field(&js_sys::global(), constructor)?;
    field(&constructor, "prototype")?.dyn_into().ok()
}

fn native_file_size(prototype: js_sys::Object, property: &str, receiver: &JsValue) -> Option<f64> {
    // Invoke the built-in getter with the binary data as its receiver and retain the full JS number.
    let descriptor = js_sys::Reflect::get_own_property_descriptor(&prototype, &JsValue::from_str(property)).ok()?;
    let getter = field(&descriptor, "get")?.dyn_into::<js_sys::Function>().ok()?;
    getter.call0(receiver).ok()?.as_f64()
}

fn within_file_limit(size: f64) -> bool {
    (0.0..=MAX_FILE_BYTES as f64).contains(&size) && size.fract() == 0.0
}

fn id(data: &JsValue, key: &str) -> Option<String> {
    text(&field(data, key)?, MAX_ID_BYTES).filter(|id| valid_id(id))
}

fn optional_text(data: &JsValue, key: &str, limit: usize, valid: fn(&str) -> bool) -> Option<Option<String>> {
    let value = field(data, key)?;
    if missing(&value) { Some(None) } else { text(&value, limit).filter(|text| valid(text)).map(Some) }
}

fn missing(value: &JsValue) -> bool {
    value.is_null() || value.is_undefined()
}

fn text(value: &JsValue, limit: usize) -> Option<String> {
    let js = value.dyn_ref::<js_sys::JsString>()?;
    if js.length() as usize > limit {
        return None;
    }
    let text = value.as_string()?;
    // Match the wire string exactly. Conversion replaces invalid UTF-16 surrogate code units.
    (text.len() <= limit && *value == JsValue::from_str(&text)).then_some(text)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use wasm_bindgen::closure::Closure;
    use wasm_bindgen_test::wasm_bindgen_test;

    use super::*;
    use crate::web::{Inner, Message, Transport, object};

    fn obj(fields: &[(&str, JsValue)]) -> Result<JsValue, JsValue> {
        Ok(object(&[], fields)?.into())
    }

    #[wasm_bindgen_test]
    fn resource_updates_reject_oversized_lists_and_bad_entries_atomically() -> Result<(), JsValue> {
        let item = obj(&[("id", "record-1".into()), ("name", "子犬.craft".into()), ("updatedAt", "2026-12-03".into())])?;
        let publish = |items| Ok::<_, JsValue>(read(Kind::Resources, &obj(&[("connectionId", "session-1".into()), ("resources", items)])?));
        let Some(ProviderMessage::Resources { resources, .. }) = publish(js_sys::Array::of1(&item).into())? else {
            return Err("a valid list should be delivered".into());
        };
        assert_eq!(resources[0].name, "子犬.craft");

        assert!(publish(js_sys::Array::of2(&item, &item).into())?.is_none(), "duplicate IDs are not routed");
        assert!(publish(js_sys::Array::new_with_length(MAX_RESOURCES + 1).into())?.is_none(), "oversized lists are rejected");
        js_sys::Reflect::set(&item, &"updatedAt".into(), &"é".repeat(MAX_TIMESTAMP_BYTES).into())?;
        assert!(publish(js_sys::Array::of1(&item).into())?.is_none(), "metadata also fits the UTF-8 budget");
        js_sys::Reflect::set(&item, &"updatedAt".into(), &true.into())?;
        assert!(publish(js_sys::Array::of1(&item).into())?.is_none(), "malformed optional fields are rejected");
        Ok(())
    }

    #[wasm_bindgen_test]
    fn opened_bytes_are_a_view_and_the_actual_size_controls_admission() -> Result<(), JsValue> {
        let opened = |bytes| -> Result<_, JsValue> {
            Ok(read(
                Kind::Opened,
                &obj(&[
                    ("connectionId", "session-1".into()),
                    ("id", "request-1".into()),
                    ("name", "project.craft".into()),
                    ("bytes", bytes),
                    ("size", 1.into()),
                ])?,
            ))
        };
        let array = js_sys::Uint8Array::from(&b"abc"[..]);
        let Some(ProviderMessage::Opened { data: FileData::Bytes(bytes), .. }) = opened(array.buffer().into())? else {
            return Err("an ArrayBuffer should be accepted".into());
        };
        array.set_index(0, b'z');
        assert_eq!(bytes.get_index(0), b'z', "the bridge should only create a view");

        let view = array.subarray(1, 3);
        let Some(ProviderMessage::Opened { data: FileData::Bytes(bytes), .. }) = opened(view.clone().into())? else {
            return Err("a Uint8Array should be accepted".into());
        };
        assert!(js_sys::Object::is(bytes.as_ref(), view.as_ref()), "the bridge should retain the supplied view");

        let oversized = js_sys::ArrayBuffer::new((MAX_FILE_BYTES + 1) as u32);
        assert!(opened(oversized.into())?.is_none(), "the host cannot understate the binary payload length");
        let detached = js_sys::ArrayBuffer::new(1);
        detached.transfer()?;
        assert!(opened(detached.into())?.is_none(), "a detached ArrayBuffer is rejected without an exception");
        assert!(opened("abc".into())?.is_none(), "text is not coerced into file data");
        Ok(())
    }

    #[wasm_bindgen_test]
    fn opened_blob_stays_in_the_browser() -> Result<(), JsValue> {
        let bytes = js_sys::Uint8Array::from(&b"abc"[..]);
        let blob = web_sys::Blob::new_with_u8_array_sequence(&js_sys::Array::of1(&bytes))?;
        let message = obj(&[
            ("connectionId", "session-1".into()),
            ("id", "request-1".into()),
            ("name", "project.craft".into()),
            ("file", blob.clone().into()),
        ])?;
        let Some(ProviderMessage::Opened { data: FileData::Blob(received), .. }) = read(Kind::Opened, &message) else {
            return Err("a bounded Blob should be accepted".into());
        };
        assert_eq!(received, blob, "the bridge should retain the supplied Blob");
        Ok(())
    }

    #[wasm_bindgen_test]
    fn provider_listener_requires_the_expected_parent_and_origin() -> Result<(), JsValue> {
        let window = web_sys::window().ok_or("missing window")?;
        let origin = window.location().origin()?;
        let host = Host(Rc::new(Inner {
            app: "provider-parent-test",
            transport: Transport::Parent { window: window.clone(), parent: window.clone(), origin: origin.clone() },
            dirty: Cell::new(None),
        }));
        let received = Rc::new(Cell::new(0));
        let count = received.clone();
        host.listen_provider(move |_| count.set(count.get() + 1));
        let send = |name: &str, origin: &str, source: Option<&web_sys::Window>| -> Result<(), JsValue> {
            let init = web_sys::MessageEventInit::new();
            init.set_origin(origin);
            init.set_source(source.map(|value| value.as_ref()));
            init.set_data(&obj(&[("type", name.into()), ("connectionId", "account-1".into())])?);
            let event = web_sys::MessageEvent::new_with_event_init_dict("message", &init)?;
            window.dispatch_event(&event)?;
            Ok(())
        };
        send("provider-parent-test:provider-disconnect", "https://foreign.example", Some(&window))?;
        send("provider-parent-test:provider-disconnect", &origin, None)?;
        send("another-app:provider-disconnect", &origin, Some(&window))?;
        assert_eq!(received.get(), 0);
        send("provider-parent-test:provider-disconnect", &origin, Some(&window))?;
        assert_eq!(received.get(), 1);
        Ok(())
    }

    #[wasm_bindgen_test]
    fn page_provider_save_uses_the_regular_save_event_and_its_own_confirmation() -> Result<(), JsValue> {
        let document = web_sys::window().and_then(|window| window.document()).ok_or("missing document")?;
        let canvas = document.create_element("canvas")?;
        canvas.set_attribute("data-host", "page")?;
        let host = Host::connect("provider-page-test", &canvas).ok_or("the canvas should connect")?;
        let seen = Rc::new(RefCell::new(Vec::new()));
        let legacy = seen.clone();
        host.listen(move |message| {
            if let Message::Saved { id } = message {
                legacy.borrow_mut().push(id);
            }
        });
        let provider = seen.clone();
        host.listen_provider(move |message| {
            if let ProviderMessage::Saved { request_id, .. } = message {
                provider.borrow_mut().push(request_id);
            }
        });

        let sent = Rc::new(RefCell::new(JsValue::UNDEFINED));
        let (detail, events) = (sent.clone(), canvas.clone());
        let listener = Closure::<dyn Fn(web_sys::CustomEvent) -> Result<(), JsValue>>::new(move |event: web_sys::CustomEvent| {
            let payload = event.detail();
            let init = web_sys::CustomEventInit::new();
            init.set_detail(&payload);
            let kind = if field(&payload, "connectionId").and_then(|value| value.as_string()).is_some() {
                "provider-page-test:provider-saved"
            } else {
                "provider-page-test:saved"
            };
            *detail.borrow_mut() = payload;
            let reply = web_sys::CustomEvent::new_with_event_init_dict(kind, &init)?;
            events.dispatch_event(&reply)?;
            Ok(())
        });
        canvas.add_event_listener_with_callback("provider-page-test:save", listener.as_ref().unchecked_ref())?;

        host.post_save("project.craft", b"device", Some("legacy"), false)?;
        host.post_provider(ProviderRequest::Save {
            connection_id: "account-1",
            request_id: "provider",
            document_id: "doc-1",
            name: "project.craft",
            resource_id: Some("resource-1"),
            save_as: false,
            bytes: b"provider",
        })?;
        assert_eq!(*seen.borrow(), ["legacy", "provider"], "the two acknowledgements go to their respective listeners");
        let payload = sent.borrow();
        let buffer = field(&payload, "bytes").ok_or("missing save bytes")?.dyn_into::<js_sys::ArrayBuffer>()?;
        assert_eq!(js_sys::Uint8Array::new(&buffer).to_vec(), b"provider");
        assert_eq!(field(&payload, "documentId").and_then(|id| id.as_string()).as_deref(), Some("doc-1"));
        Ok(())
    }
}
