//! Printing in the browser.

use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Document, HtmlIFrameElement};

mod safari;

mod html;
pub use html::print_html;

/// The hidden iframe the last print loaded its PDF into.
const PRINT_FRAME_ID: &str = "craft-print-frame";

/// Presents `pdf` for browser printing; the wasm `Spool` backend calls it.
///
/// Desktop Safari offers to open the PDF in a separate tab for the user to print with Safari's
/// native command. Its embedded viewer can print blank pages or repeat a cancelled document.
/// Other browsers open their print dialog on the PDF in a hidden iframe. Closing or cancelling
/// the dialog releases the frame and URL when the viewer sends `afterprint`; the next print
/// releases them when that event isn't available.
pub fn print_pdf(pdf: &[u8]) -> Result<(), String> {
    let js = |e: JsValue| format!("{e:?}");
    let window = web_sys::window().ok_or("no window")?;
    let document = window.document().ok_or("no document")?;
    if safari::uses_top_level_viewer(&window) {
        let url = pdf_url(pdf).map_err(js)?;
        return safari::offer_pdf(&window, &document, &url)
            .inspect_err(|_| {
                let _ = web_sys::Url::revoke_object_url(&url);
            })
            .map_err(js);
    }

    if let Some(old) = print_frame(&document) {
        cleanup(&old, &old.src());
    }

    let iframe: HtmlIFrameElement = document.create_element("iframe").map_err(js)?.dyn_into().map_err(|_| "not an iframe")?;
    iframe.set_id(PRINT_FRAME_ID);
    iframe.set_tab_index(-1);
    // Keep the frame out of sight while leaving it in layout. Some browsers omit a frame
    // with display:none when printing.
    for (property, value) in [("position", "fixed"), ("right", "0"), ("bottom", "0"), ("width", "0"), ("height", "0"), ("border", "0")] {
        iframe.style().set_property(property, value).map_err(js)?;
    }
    let body = document.body().ok_or("no body")?;
    let url = pdf_url(pdf).map_err(js)?;
    if let Err(e) = body.append_child(&iframe) {
        cleanup(&iframe, &url);
        return Err(js(e));
    }

    // `onload` fires once the PDF has rendered inside the iframe; printing before that shows a
    // blank page. The handler is set before `src` so a fast or cached load can't fire unheard.
    let iframe_for_load = iframe.clone();
    let url_for_load = url.clone();
    let on_load = Closure::once(move || {
        iframe_for_load.set_onload(None);
        if iframe_for_load.is_connected()
            && let Err(error) = print_loaded(&document, &iframe_for_load, &url_for_load)
        {
            cleanup(&iframe_for_load, &url_for_load);
            log::error!("Browser print returned an error: {error:?}");
        }
    });
    iframe.set_onload(Some(on_load.as_ref().unchecked_ref()));
    let assigned = js_sys::Reflect::set(iframe.as_ref(), &"src".into(), &url.as_str().into())
        .map_err(js)
        .and_then(|set| set.then_some(()).ok_or_else(|| "could not load the print frame".into()));
    if let Err(error) = assigned {
        cleanup(&iframe, &url);
        return Err(error);
    }
    let _ = on_load.into_js_value();
    Ok(())
}

fn pdf_url(pdf: &[u8]) -> Result<String, JsValue> {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(pdf));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type("application/pdf");
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opts)?;
    web_sys::Url::create_object_url_with_blob(&blob)
}

fn print_frame(document: &Document) -> Option<HtmlIFrameElement> {
    document.get_element_by_id(PRINT_FRAME_ID)?.dyn_into().ok()
}

fn cleanup(frame: &HtmlIFrameElement, url: &str) {
    // Both operations are idempotent: print may dispatch `afterprint` before returning an error.
    frame.set_onload(None);
    frame.remove();
    if url.starts_with("blob:") {
        let _ = web_sys::Url::revoke_object_url(url);
    }
}

fn print_loaded(document: &Document, frame: &HtmlIFrameElement, url: &str) -> Result<(), JsValue> {
    let viewer = frame.content_window().ok_or_else(|| JsValue::from_str("no print content window"))?;
    let document = document.clone();
    let printed_url = url.to_owned();
    let after = Closure::once(move || {
        // A late event from a superseded viewer must leave the current frame and URL alone.
        if let Some(frame) = print_frame(&document)
            && frame.src() == printed_url
        {
            cleanup(&frame, &printed_url);
        }
    });
    let options = web_sys::AddEventListenerOptions::new();
    options.set_once(true);
    let callback = after.as_ref().unchecked_ref();
    let listening = match viewer.add_event_listener_with_callback_and_add_event_listener_options("afterprint", callback, &options) {
        Ok(()) => true,
        // A protected PDF viewer can disallow cross-origin listener access but still print.
        Err(error) if protected_viewer(&error) => false,
        Err(error) => return Err(error),
    };
    let _ = viewer.focus();
    if let Err(error) = viewer.print() {
        if !protected_viewer(&error) {
            if listening {
                let _ = viewer.remove_event_listener_with_callback("afterprint", callback);
            }
            return Err(error);
        }
        log::warn!("Browser PDF viewer restricted print access: {error:?}");
    }
    if listening {
        let _ = after.into_js_value();
    }
    Ok(())
}

fn protected_viewer(error: &JsValue) -> bool {
    let property = |name| js_sys::Reflect::get(error, &JsValue::from_str(name)).ok().and_then(|value| value.as_string());
    property("name").as_deref() == Some("SecurityError")
        || property("message").or_else(|| error.as_string()).is_some_and(|message| message.starts_with("Permission denied to access property"))
}
