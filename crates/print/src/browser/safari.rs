//! Desktop Safari needs a top-level PDF viewer to print reliably.

use std::cell::Cell;
use std::rc::Rc;

use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Document, Element, HtmlDialogElement, HtmlElement, Url, Window};

const DIALOG_ID: &str = "craft-safari-print";

/// Keep the direct print flow on other browsers and on untested touch devices.
pub(super) fn uses_top_level_viewer(window: &Window) -> bool {
    let navigator = window.navigator();
    navigator.max_touch_points() == 0
        && navigator.user_agent().is_ok_and(|ua| {
            ua.contains("Macintosh") && ua.contains("Version/") && ua.contains("Safari/") && !ua.contains("Chrome/") && !ua.contains("Chromium/")
        })
}

/// A separate gesture opens the viewer even if a print job generated its PDF after the original
/// activation expired. A blocked tab leaves the PDF and the retry button available.
pub(super) fn offer_pdf(window: &Window, document: &Document, url: &str) -> Result<(), JsValue> {
    let body = document.body().ok_or_else(|| JsValue::from_str("no body for the Safari print dialog"))?;
    let dialog = document.create_element("dialog")?.dyn_into::<HtmlDialogElement>()?;
    dialog.set_id(DIALOG_ID);
    dialog.set_attribute("aria-labelledby", "craft-safari-print-title")?;
    dialog.set_attribute("aria-describedby", "craft-safari-print-instructions")?;
    dialog.set_attribute("style", "max-width: min(28rem, calc(100vw - 3rem)); font: 1rem system-ui; color-scheme: light dark;")?;

    let heading = text_element(document, "h2", "Print PDF")?;
    heading.set_id("craft-safari-print-title");
    dialog.append_child(&heading)?;
    let instructions = text_element(document, "p", "Open the PDF in another tab, then choose File > Print or press Command-P in Safari.")?;
    instructions.set_id("craft-safari-print-instructions");
    dialog.append_child(&instructions)?;
    let status = document.create_element("p")?;
    status.set_attribute("role", "alert")?;
    dialog.append_child(&status)?;

    let form = document.create_element("form")?;
    form.set_attribute("method", "dialog")?;
    form.set_attribute("style", "display: flex; justify-content: end; gap: .75rem;")?;
    let cancel = text_element(document, "button", "Cancel")?;
    form.append_child(&cancel)?;
    let open = text_element(document, "button", "Open PDF")?.dyn_into::<HtmlElement>()?;
    open.set_attribute("type", "button")?;
    open.set_attribute("autofocus", "")?;
    form.append_child(&open)?;
    dialog.append_child(&form)?;

    let pending = Rc::new(Cell::new(Some(url.to_owned())));
    let parent = window.clone();
    let offering = dialog.clone();
    let opening = pending.clone();
    let click = Closure::<dyn FnMut()>::new(move || {
        let Some(url) = opening.take() else { return };
        match open_pdf(&parent, &url) {
            Ok(viewer) => {
                release_after_viewer_closes(&parent, viewer, url);
                offering.close();
            }
            Err(error) => {
                opening.set(Some(url));
                status.set_text_content(Some(error));
            }
        }
    });
    open.set_onclick(Some(click.as_ref().unchecked_ref()));

    let closing = dialog.clone();
    let close = Closure::once(move || {
        open.set_onclick(None);
        if let Some(url) = pending.take() {
            let _ = Url::revoke_object_url(&url);
        }
        closing.remove();
    });
    let once = web_sys::AddEventListenerOptions::new();
    once.set_once(true);
    dialog.add_event_listener_with_callback_and_add_event_listener_options("close", close.as_ref().unchecked_ref(), &once)?;

    if let Some(old) = document.get_element_by_id(DIALOG_ID).and_then(|element| element.dyn_into::<HtmlDialogElement>().ok()) {
        old.close();
        old.remove();
    }
    body.append_child(&dialog)?;
    if let Err(error) = dialog.show_modal() {
        dialog.remove();
        return Err(error);
    }
    let _ = click.into_js_value();
    let _ = close.into_js_value();
    Ok(())
}

fn text_element(document: &Document, tag: &str, text: &str) -> Result<Element, JsValue> {
    let element = document.create_element(tag)?;
    element.set_text_content(Some(text));
    Ok(element)
}

fn open_pdf(parent: &Window, url: &str) -> Result<Window, &'static str> {
    let viewer = parent
        .open_with_url_and_target("about:blank", "_blank")
        .map_err(|_| "Safari could not open the PDF tab. Try again.")?
        .ok_or("Safari blocked the PDF tab. Allow pop-ups for this site and try again.")?;
    // Keep the handle to detect a blocked tab, then disown the opener before navigation.
    if viewer.set_opener(&JsValue::NULL).and_then(|()| viewer.location().set_href(url)).is_err() {
        let _ = viewer.close();
        return Err("Safari could not load the PDF in the new tab. Try again.");
    }
    let _ = viewer.focus();
    Ok(viewer)
}

fn release_after_viewer_closes(parent: &Window, viewer: Window, url: String) {
    // Keep the URL usable for the viewer's Save and Print commands until its tab closes.
    let timer = Rc::new(Cell::new(None));
    let handle = timer.clone();
    let owner = parent.clone();
    let callback = Closure::<dyn FnMut()>::new(move || {
        if viewer.closed().unwrap_or(false) {
            if let Some(id) = handle.take() {
                owner.clear_interval_with_handle(id);
            }
            let _ = Url::revoke_object_url(&url);
        }
    });
    if let Ok(id) = parent.set_interval_with_callback_and_timeout_and_arguments_0(callback.as_ref().unchecked_ref(), 1000) {
        timer.set(Some(id));
        let _ = callback.into_js_value();
    }
}
