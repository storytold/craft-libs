//! Writes a copy to the browser's clipboard.

use std::cell::RefCell;
use std::sync::Arc;

use js_sys::{Array, Object, Promise, Reflect};
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::{JsFuture, spawn_local};

use super::browser_copy::{Copy, Writes, browser_copy};
use super::types::{ClipboardError, Flavor, HTML, TEXT};

thread_local! {
    /// The page has one clipboard, whichever writer a copy goes through.
    static WRITES: RefCell<Writes> = RefCell::default();
}

/// Puts a copy's text, with its HTML beside it, on the browser's clipboard: the `out` of an
/// [`EventClipboard`](crate::clipboard::EventClipboard) in a page.
///
/// ```ignore
/// let writer = BrowserWriter::new(move |text| ctx.copy_text(text)).on_failure(tell_the_user);
/// let clipboard = EventClipboard::new(pass, move |flavors| writer.write(flavors));
/// ```
///
/// One write runs at a time: a copy made meanwhile waits, and only the latest one is written after it.
pub struct BrowserWriter {
    copy_text: Box<dyn Fn(String) + Send>,
    failed: Arc<dyn Fn() + Send + Sync>,
}

impl BrowserWriter {
    /// `copy_text` is the host's own way to copy text. It gets the text when the browser has no clipboard items, or the
    /// page may not use the clipboard.
    pub fn new(copy_text: impl Fn(String) + Send + 'static) -> Self {
        Self { copy_text: Box::new(copy_text), failed: Arc::new(|| {}) }
    }

    /// Runs `failed` when a copy reached the clipboard in no form, so that the app can tell the user. The browser
    /// answers after [`write`](Self::write) has returned, so this runs outside a pass: wake the app from it. A copy that
    /// waited for another writer's reports to that writer. Text handed to `copy_text` is the host's to follow: a failure
    /// there is not reported here.
    pub fn on_failure(mut self, failed: impl Fn() + Send + Sync + 'static) -> Self {
        self.failed = Arc::new(failed);
        self
    }

    /// Starts to write the text and HTML of `flavors` and answers the index of the text
    /// ([`ClipboardBackend::write`](crate::clipboard::ClipboardBackend::write)). Call it inside the copy event or the
    /// click, while the browser allows a write. A browser that refuses the item gets the text on its own.
    ///
    /// [`ClipboardError::NoFormat`] when `flavors` has no text.
    pub fn write(&self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
        let copy = browser_copy(flavors)?;
        let index = copy.index;
        if !WRITES.with_borrow_mut(|w| w.start(&copy)) {
            return Ok(index);
        }
        match write_item(&copy) {
            Ok(write) => spawn_local(finish(write, copy, self.failed.clone())),
            Err(e) => {
                log::warn!("copying text only: {e:?}");
                WRITES.with_borrow_mut(Writes::ended);
                (self.copy_text)(copy.text);
            }
        }
        Ok(index)
    }
}

/// Waits for `write`, which writes `written`, then writes the copies that came meanwhile.
async fn finish(mut write: Promise, mut written: Copy, failed: Arc<dyn Fn() + Send + Sync>) {
    loop {
        let mut result = JsFuture::from(write).await;
        if let Err(e) = &result {
            log::error!("couldn't copy the item: {e:?}");
            // Still the copy under way, so that a newer one waits for the text and is written after it.
            result = JsFuture::from(write_text(&written.text).unwrap_or_else(|e| Promise::reject(&e))).await;
        }
        let next = WRITES.with_borrow_mut(Writes::ended);
        // A newer copy replaces this one, whatever became of it.
        if let (Err(e), None) = (&result, &next) {
            log::error!("couldn't copy the text: {e:?}");
            failed();
        }
        let Some(next) = next else { return };
        write = write_item(&next).unwrap_or_else(|e| Promise::reject(&e));
        written = next;
    }
}

/// The page's clipboard, which only a secure context has.
fn clipboard() -> Result<web_sys::Clipboard, JsValue> {
    let window = web_sys::window().filter(|w| w.is_secure_context()).ok_or("the page has no clipboard access")?;
    Ok(window.navigator().clipboard())
}

/// Asks the browser to write `text` alone. An error means that the write did not start.
fn write_text(text: &str) -> Result<Promise, JsValue> {
    Ok(clipboard()?.write_text(text))
}

/// Asks the browser to write `copy` as one clipboard item. An error means that the write did not start.
fn write_item(copy: &Copy) -> Result<Promise, JsValue> {
    let clipboard = clipboard()?;
    let formats = Object::new();
    for (mime, data) in [(TEXT, Some(&copy.text)), (HTML, copy.html.as_ref())] {
        let Some(data) = data else { continue };
        let options = web_sys::BlobPropertyBag::new();
        options.set_type(mime);
        let blob = web_sys::Blob::new_with_str_sequence_and_options(&Array::of1(&data.into()), &options)?;
        Reflect::set(&formats, &mime.into(), &blob)?;
    }
    let item = web_sys::ClipboardItem::new_with_record_from_str_to_blob_promise(&formats)?;
    Ok(clipboard.write(&Array::of1(&item)))
}
