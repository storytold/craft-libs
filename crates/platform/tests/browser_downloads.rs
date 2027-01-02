//! Integration tests of craft-platform: browser downloads.

#![cfg(all(target_arch = "wasm32", feature = "browser"))]
use craft_platform::browser::{DownloadOptions, download_bytes};
use wasm_bindgen::{JsValue, prelude::wasm_bindgen};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};
wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen(module = "/tests/browser_harness.js")]
extern "C" {
    fn setup();
    fn restore();
    fn revoked_count() -> u32;
    fn clicked_count() -> u32;
    fn anchor_count() -> u32;
    fn last_name() -> String;
    fn last_mime() -> String;
    fn timer_before_click() -> bool;
    fn wait_for_cleanup() -> js_sys::Promise;
}
struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        restore();
    }
}

#[wasm_bindgen_test]
async fn successful_download_releases_its_url_after_the_click() -> Result<(), JsValue> {
    setup();
    let _restore = Restore;
    crate::browser::reset_pacer();
    download_bytes("export.txt", "text/plain", b"content", DownloadOptions { revoke_after_ms: 5 })?;
    assert_eq!(clicked_count(), 1);
    assert_eq!(last_name(), "export.txt");
    assert_eq!(last_mime(), "text/plain");
    assert!(timer_before_click());
    assert_eq!(revoked_count(), 0);
    assert_eq!(anchor_count(), 0);
    wasm_bindgen_futures::JsFuture::from(wait_for_cleanup()).await?;
    assert_eq!(revoked_count(), 1);
    Ok(())
}

#[wasm_bindgen_test]
async fn a_queued_webkit_open_offers_a_real_input_that_can_be_cancelled() -> Result<(), JsValue> {
    use craft_host::{Files, PickRequest, Picked};
    use craft_platform::browser_files::BrowserFiles;
    use js_sys::{Object, Promise, Reflect};
    use std::future::poll_fn;
    use std::sync::{Arc, Mutex};
    use std::task::{Poll, Waker};
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    setup();
    let _restore = Restore;
    let window = web_sys::window().ok_or("no browser window")?;
    let document = window.document().ok_or("no browser document")?;
    let navigator = window.navigator();
    let object: &Object = navigator.unchecked_ref();
    let vendor = JsValue::from_str("vendor");
    let descriptor = Object::new();
    Reflect::set(&descriptor, &"configurable".into(), &true.into())?;
    Reflect::set(&descriptor, &"value".into(), &"Apple Computer, Inc.".into())?;
    let existing = Object::get_own_property_descriptor(object, &vendor);
    Reflect::define_property(object, &vendor, &descriptor)?;
    let waiter = Arc::new(Mutex::new(None::<Waker>));
    let wake = Arc::clone(&waiter);
    let service = BrowserFiles::new(move || {
        let waker = wake.lock().unwrap().take();
        if let Some(waker) = waker {
            waker.wake();
        }
    });
    let id = service.pick(PickRequest::open("file.open").title("Open a PDF"));
    if existing.is_undefined() {
        Reflect::delete_property(object, &vendor)?;
    } else {
        Reflect::define_property(object, &vendor, existing.unchecked_ref())?;
    }

    JsFuture::from(Promise::resolve(&JsValue::UNDEFINED)).await?;
    let dialog: web_sys::HtmlDialogElement =
        document.query_selector("dialog[open][aria-label='Open a PDF']")?.ok_or("no visible picker")?.dyn_into()?;
    assert!(dialog.query_selector("input[type=file]")?.is_some());
    dialog.close();
    let picked = poll_fn(|cx| {
        let mut waiter = waiter.lock().unwrap();
        if let Some(answer) = service.take_answer(id) {
            Poll::Ready(answer)
        } else {
            *waiter = Some(cx.waker().clone());
            Poll::Pending
        }
    })
    .await;
    assert_eq!(picked, Picked::Cancelled);
    assert!(document.query_selector("dialog[aria-label='Open a PDF']")?.is_none());
    Ok(())
}
