//! Browser downloads. Caller owns MIME/name decisions; this module owns pacing and resource cleanup.
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Blob, BlobPropertyBag, HtmlAnchorElement, Url, Window};

pub use crate::pacer::Pacer;

thread_local! {
    static PACER: std::cell::RefCell<Pacer> = const { std::cell::RefCell::new(Pacer::new()) };
}

/// Lets the next download click at once, as the first one on a page does. Tests share the page and its pacer.
#[cfg(test)]
pub(crate) fn reset_pacer() {
    PACER.with(|pacer| *pacer.borrow_mut() = Pacer::new());
}

/// Object-URL lifetime for a requested download; the default is 60 seconds.
#[derive(Clone, Copy, Debug)]
pub struct DownloadOptions {
    /// Positive delay in milliseconds before cleanup; nonpositive values reject the click.
    pub revoke_after_ms: i32,
}
impl Default for DownloadOptions {
    fn default() -> Self {
        Self { revoke_after_ms: 60_000 }
    }
}

/// Prepared DOM link and object URL. Dropping without clicking cleans both up.
/// Preparation can occur before the page's download pacer yields.
pub struct PreparedDownload {
    window: Window,
    anchor: HtmlAnchorElement,
    url: Option<String>,
}
impl PreparedDownload {
    /// Prepare an owned Blob and hidden link using the caller's bytes, MIME and filename.
    /// No download is requested until [`Self::click`]; browser setup failures return an error.
    pub fn bytes(name: &str, mime: &str, bytes: &[u8]) -> Result<Self, JsValue> {
        let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
        let options = BlobPropertyBag::new();
        options.set_type(mime);
        Self::blob(name, &Blob::new_with_u8_array_sequence_and_options(&parts, &options)?)
    }
    /// Prepare a hidden link and owned object URL for an existing Blob.
    /// Blank filenames, missing browser DOM and setup failures return an error.
    pub fn blob(name: &str, blob: &Blob) -> Result<Self, JsValue> {
        if name.trim().is_empty() {
            return Err(JsValue::from_str("a file name is required"));
        }
        let window = web_sys::window().ok_or_else(|| JsValue::from_str("no browser window"))?;
        let document = window.document().ok_or_else(|| JsValue::from_str("no browser document"))?;
        document.body().ok_or_else(|| JsValue::from_str("the page has no body"))?;
        let anchor = document.create_element("a")?.dyn_into::<HtmlAnchorElement>()?;
        anchor.set_download(name);
        anchor.set_attribute("style", "display:none")?;
        let download = Self { window, anchor, url: Some(Url::create_object_url_with_blob(blob)?) };
        if let Some(url) = &download.url {
            download.anchor.set_href(url);
        }
        Ok(download)
    }
    /// Schedule a paced click, registering cleanup at the click. Immediate setup or scheduling
    /// failures are returned; a delayed click failure is logged. A failed timer registration
    /// leaves its reserved slot, so a later download may wait one extra gap.
    /// Browser acceptance is unobservable.
    pub fn click(self, options: DownloadOptions) -> Result<(), JsValue> {
        if options.revoke_after_ms <= 0 {
            return Err(JsValue::from_str("download lifetime must be positive"));
        }
        if self.url.is_none() {
            return Err(JsValue::from_str("download has no object URL"));
        }
        self.window.document().and_then(|d| d.body()).ok_or_else(|| JsValue::from_str("the page has no body"))?;
        let now = self.window.performance().ok_or_else(|| JsValue::from_str("no performance clock"))?.now();
        let delay = PACER.with(|pacer| pacer.borrow_mut().reserve(now));
        if delay <= 0.0 {
            return self.click_now(options);
        }
        let window = self.window.clone();
        let callback = Closure::once(move || {
            if let Err(error) = self.click_now(options) {
                log::warn!("download click failed: {error:?}");
            }
        });
        window.set_timeout_with_callback_and_timeout_and_arguments_0(callback.as_ref().unchecked_ref(), delay.ceil().min(i32::MAX as f64) as i32)?;
        callback.forget();
        Ok(())
    }

    fn click_now(mut self, options: DownloadOptions) -> Result<(), JsValue> {
        let Some(url) = self.url.as_ref().cloned() else {
            return Err(JsValue::from_str("download has no object URL"));
        };
        let body = self.window.document().and_then(|d| d.body()).ok_or_else(|| JsValue::from_str("the page has no body"))?;
        body.append_child(&self.anchor)?;
        let revoke = Closure::once(move || {
            let _ = Url::revoke_object_url(&url);
        });
        self.window.set_timeout_with_callback_and_timeout_and_arguments_0(revoke.as_ref().unchecked_ref(), options.revoke_after_ms)?;
        revoke.forget(); // Ownership transfers only after successful timer registration.
        self.url = None;
        self.anchor.click();
        Ok(())
    }
}
impl Drop for PreparedDownload {
    fn drop(&mut self) {
        self.anchor.remove();
        if let Some(url) = self.url.take() {
            let _ = Url::revoke_object_url(&url);
        }
    }
}
/// Prepare bytes and request a download with the specified URL lifetime.
/// Success means the click was issued or scheduled, not that the browser saved the file.
pub fn download_bytes(name: &str, mime: &str, bytes: &[u8], options: DownloadOptions) -> Result<(), JsValue> {
    PreparedDownload::bytes(name, mime, bytes)?.click(options)
}
/// Prepare a Blob and request a download with the specified URL lifetime.
/// Setup or scheduling failures clean up owned resources and return an error.
pub fn download_blob(name: &str, blob: &Blob, options: DownloadOptions) -> Result<(), JsValue> {
    PreparedDownload::blob(name, blob)?.click(options)
}
