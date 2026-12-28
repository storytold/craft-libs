//! Browser printing of application-generated HTML sheets, with the supplied image URLs
//! kept alive through the print dialog. Adapted from Raj Patel's PdfCraft web print.

use std::cell::RefCell;

use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{HtmlIFrameElement, HtmlImageElement, Window};

struct ImageUrls(Vec<String>);

impl Drop for ImageUrls {
    fn drop(&mut self) {
        for url in &self.0 {
            let _ = web_sys::Url::revoke_object_url(url);
        }
    }
}

type Listener = Closure<dyn FnMut()>;

struct Frame {
    element: HtmlIFrameElement,
    _images: ImageUrls,
    _load: Listener,
    after_print: Option<(Window, Listener)>,
}

impl Drop for Frame {
    fn drop(&mut self) {
        self.element.set_onload(None);
        if let Some((window, _)) = &self.after_print {
            window.set_onafterprint(None);
        }
        self.element.remove();
    }
}

thread_local! {
    static ACTIVE_FRAME: RefCell<Option<Frame>> = const { RefCell::new(None) };
}

/// Open the browser's print dialog on app-generated HTML after all its images decode.
///
/// The caller lays out the sheets and transfers ownership of their object URLs. They are
/// revoked on error, at `afterprint` (including cancel), or when a later HTML print replaces
/// the frame. An error after the initial setup is delivered to `on_error` for the current
/// job. The caller must pass trusted HTML, including its escaped image URLs.
pub fn print_html(html: &str, image_urls: Vec<String>, on_error: impl FnOnce(String) + 'static) -> Result<(), String> {
    let images = ImageUrls(image_urls);
    clear_frame();
    let document = web_sys::window().and_then(|window| window.document()).ok_or("no document")?;
    let body = document.body().ok_or("no document body")?;
    let element: HtmlIFrameElement = document.create_element("iframe").map_err(js_error)?.dyn_into().map_err(|_| "not an iframe")?;
    // Keep the frame in layout while hiding it from view and keyboard navigation.
    element.set_attribute("style", "position:fixed;right:0;bottom:0;width:0;height:0;border:0;opacity:0;pointer-events:none").map_err(js_error)?;
    element.set_attribute("aria-hidden", "true").map_err(js_error)?;
    element.set_tab_index(-1);
    let for_load = element.clone();
    let load = Closure::once(move || {
        for_load.set_onload(None);
        spawn_local(async move {
            if let Err(error) = print_loaded(&for_load).await
                && for_load.is_connected()
            {
                clear_frame();
                on_error(error);
            }
        });
    });
    element.set_srcdoc(html);
    element.set_onload(Some(load.as_ref().unchecked_ref()));
    ACTIVE_FRAME.with_borrow_mut(|current| *current = Some(Frame { element: element.clone(), _images: images, _load: load, after_print: None }));
    body.append_child(&element).map(|_| ()).map_err(|error| {
        clear_frame();
        js_error(error)
    })
}

async fn print_loaded(element: &HtmlIFrameElement) -> Result<(), String> {
    if !element.is_connected() {
        return Ok(());
    }
    let (Some(window), Some(document)) = (element.content_window(), element.content_document()) else {
        return Err("the print page didn't load".into());
    };
    let images = document.images();
    for i in 0..images.length() {
        let Some(image) = images.item(i).and_then(|node| node.dyn_into::<HtmlImageElement>().ok()) else { continue };
        JsFuture::from(image.decode()).await.map_err(|error| format!("sheet {} couldn't be prepared for printing: {}", i + 1, js_error(error)))?;
        if !element.is_connected() {
            return Ok(());
        }
    }

    let printed = element.clone();
    let after = Closure::once(move || {
        if printed.is_connected() {
            clear_frame();
        }
    });
    window.set_onafterprint(Some(after.as_ref().unchecked_ref()));
    ACTIVE_FRAME.with_borrow_mut(|current| {
        if let Some(frame) = current {
            frame.after_print = Some((window.clone(), after));
        }
    });
    window.print().map_err(|error| format!("the browser wouldn't open its print dialog: {}", js_error(error)))
}

fn clear_frame() {
    // Remove listeners and revoke URLs outside the borrow of ACTIVE_FRAME.
    drop(ACTIVE_FRAME.with_borrow_mut(Option::take));
}

fn js_error(error: JsValue) -> String {
    error
        .as_string()
        .or_else(|| js_sys::Reflect::get(&error, &JsValue::from_str("message")).ok().and_then(|message| message.as_string()))
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| format!("{error:?}"))
}
