//! Printing in the browser.

use wasm_bindgen::JsCast;

/// The hidden iframe the last print loaded its PDF into.
const PRINT_FRAME_ID: &str = "craft-print-frame";

/// Prints `pdf` through one hidden iframe; the wasm `Spool` backend calls it.
///
/// The PDF opens as an object URL in a hidden iframe whose own `print()` runs once it has
/// loaded: the browser's print dialog on the PDF, without a download or a popup window the
/// browser might block. Closing or cancelling the print dialog releases the frame and URL when
/// the viewer sends `afterprint`. Otherwise the next print releases the previous frame.
pub fn print_pdf(pdf: &[u8]) -> Result<(), String> {
    let js = |e: wasm_bindgen::JsValue| format!("{e:?}");
    let window = web_sys::window().ok_or("no window")?;
    let document = window.document().ok_or("no document")?;

    if let Some(old) = document.get_element_by_id(PRINT_FRAME_ID) {
        if let Ok(frame) = old.clone().dyn_into::<web_sys::HtmlIFrameElement>() {
            let src = frame.src();
            if src.starts_with("blob:") {
                web_sys::Url::revoke_object_url(&src).ok();
            }
        }
        old.remove();
    }

    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(pdf));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type("application/pdf");
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opts).map_err(js)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(js)?;

    let iframe: web_sys::HtmlIFrameElement =
        match document.create_element("iframe").map_err(js).and_then(|e| e.dyn_into().map_err(|_| "not an iframe".to_string())) {
            Ok(f) => f,
            Err(e) => {
                web_sys::Url::revoke_object_url(&url).ok();
                return Err(e);
            }
        };
    iframe.set_id(PRINT_FRAME_ID);
    iframe.set_tab_index(-1);
    // Keep the frame out of sight while leaving it in layout. Some browsers omit a frame
    // with display:none when printing.
    let style = iframe.style();
    let attached = [("position", "fixed"), ("right", "0"), ("bottom", "0"), ("width", "0"), ("height", "0"), ("border", "0")]
        .into_iter()
        .try_for_each(|(property, value)| style.set_property(property, value))
        .map_err(js)
        .and_then(|()| document.body().ok_or_else(|| "no body".to_string()))
        .and_then(|body| body.append_child(&iframe).map_err(js));
    if let Err(e) = attached {
        iframe.remove();
        web_sys::Url::revoke_object_url(&url).ok();
        return Err(e);
    }

    // `onload` fires once the PDF has rendered inside the iframe; printing before that shows a
    // blank page. The handler is set before `src` so a fast or cached load can't fire unheard.
    let iframe_for_load = iframe.clone();
    let on_load = wasm_bindgen::closure::Closure::once_into_js(move || {
        iframe_for_load.set_onload(None);
        if iframe_for_load.is_connected()
            && let Some(w) = iframe_for_load.content_window()
        {
            // Viewer windows can reject access to their event listeners. Still open the print
            // dialog in that case, and let the next print reclaim the previous frame.
            let printed_url = iframe_for_load.src();
            let after = wasm_bindgen::closure::Closure::once(move || {
                // A late event from the previous viewer must leave the new print alone.
                if let Some(frame) = document.get_element_by_id(PRINT_FRAME_ID).and_then(|e| e.dyn_into::<web_sys::HtmlIFrameElement>().ok())
                    && frame.src() == printed_url
                {
                    frame.remove();
                    let _ = web_sys::Url::revoke_object_url(&printed_url);
                }
            });
            let options = web_sys::AddEventListenerOptions::new();
            options.set_once(true);
            if w.add_event_listener_with_callback_and_add_event_listener_options("afterprint", after.as_ref().unchecked_ref(), &options).is_ok() {
                let _ = after.into_js_value();
            }
            let _ = w.focus();
            // Some browsers (Firefox with its built-in PDF viewer) print fine but report a
            // cross-origin-style error back on this call, so log it without reporting failure
            // to the caller, which has already handed the job to the browser.
            if let Err(error) = w.print() {
                log::error!("Browser print returned an error: {error:?}");
            }
        }
    });
    iframe.set_onload(Some(on_load.unchecked_ref()));
    iframe.set_src(&url);
    Ok(())
}
