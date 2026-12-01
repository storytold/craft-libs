//! File input with a browser-handled click, for browsers that reject a queued programmatic click.

use craft_host::{PickRequest, Picked};
use js_sys::{Promise, Uint8Array};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{FileList, HtmlDialogElement, HtmlInputElement};

pub(super) async fn pick(request: &PickRequest, many: bool, max_files: usize, remaining: usize) -> Picked {
    match choose(request, many).await {
        Ok(Some(files)) => {
            let mut remaining = remaining;
            let mut contents = Vec::new();
            for file in (0..files.length()).take(max_files).filter_map(|index| files.get(index)) {
                let bytes = if file.size() > remaining as f64 {
                    Vec::new()
                } else {
                    match JsFuture::from(file.array_buffer()).await {
                        Ok(buffer) => Uint8Array::new(&buffer).to_vec(),
                        Err(error) => return Picked::Failed(super::js_text(&error)),
                    }
                };
                remaining = remaining.saturating_sub(bytes.len());
                contents.push((file.name(), bytes));
            }
            if contents.is_empty() { Picked::Cancelled } else { Picked::Contents(contents) }
        }
        Ok(None) => Picked::Cancelled,
        Err(error) => Picked::Unavailable(super::js_text(&error)),
    }
}

async fn choose(request: &PickRequest, many: bool) -> Result<Option<FileList>, JsValue> {
    let document = web_sys::window().and_then(|window| window.document()).ok_or("no browser document")?;
    let body = document.body().ok_or("no document body")?;
    let dialog: HtmlDialogElement = document.create_element("dialog")?.dyn_into()?;
    let form = document.create_element("form")?;
    form.set_attribute("method", "dialog")?;
    let label = document.create_element("label")?;
    label.set_text_content(Some(request.title.as_deref().unwrap_or("Open file")));
    let input: HtmlInputElement = document.create_element("input")?.dyn_into()?;
    input.set_type("file");
    input.set_multiple(many);
    input.set_accept(&request.filters.iter().flat_map(|filter| &filter.extensions).map(|ext| format!(".{ext}")).collect::<Vec<_>>().join(","));
    label.append_child(&input)?;
    form.append_child(&label)?;
    let cancel = document.create_element("button")?;
    cancel.set_text_content(Some("Cancel"));
    form.append_child(&cancel)?;
    dialog.set_attribute("aria-label", request.title.as_deref().unwrap_or("Open file"))?;
    dialog.append_child(&form)?;

    let mut resolve = None;
    let done = Promise::new(&mut |callback, _reject| resolve = Some(callback));
    let resolve = resolve.ok_or("the file dialog could not wait for input")?;
    let on_close = Closure::<dyn FnMut()>::new(move || {
        let _ = resolve.call0(&JsValue::UNDEFINED);
    });
    let selected = dialog.clone();
    let on_change = Closure::<dyn FnMut()>::new(move || selected.close());
    dialog.add_event_listener_with_callback("close", on_close.as_ref().unchecked_ref())?;
    input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
    body.append_child(&dialog)?;
    let result = match dialog.show_modal() {
        Ok(()) => JsFuture::from(done).await.map(|_| input.files()),
        Err(error) => Err(error),
    };
    input.set_onchange(None);
    let _ = dialog.remove_event_listener_with_callback("close", on_close.as_ref().unchecked_ref());
    dialog.remove();
    result
}
