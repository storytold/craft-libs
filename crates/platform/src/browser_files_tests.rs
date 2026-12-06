//! The browser save picker's refusal rule (#1246).

use craft_host::Picked;
use wasm_bindgen::JsValue;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

use craft_host::WriteIntent;

use crate::browser_files::{page_or_download, rejected};

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen_test]
fn a_rejected_picker_downloads_once_unless_cancelled() {
    let mut calls = 0;
    let picked = rejected("AbortError", "Report.docx", || {
        calls += 1;
        Ok(())
    });
    assert_eq!(picked, Picked::Cancelled);
    assert_eq!(calls, 0, "a cancelled picker never downloads");

    for error in ["SecurityError", "NotSupportedError", "TypeError", ""] {
        let mut calls = 0;
        let picked = rejected(error, "Report.docx", || {
            calls += 1;
            Ok(())
        });
        assert_eq!(calls, 1, "{error:?} downloads exactly once");
        assert_eq!(picked, Picked::Downloaded("Report.docx".into()), "{error:?}");
    }

    let mut calls = 0;
    let picked = rejected("SecurityError", "Report.docx", || {
        calls += 1;
        Err("the download was blocked".into())
    });
    assert_eq!(calls, 1);
    assert_eq!(picked, Picked::Failed("the download was blocked".into()), "a failed fallback stays a failed save");
}

/// A write goes to the embedding page whenever it answers, Save As passed on, and downloads only when no page hosts
/// the app: an app embedded in a file manager saves back into it, not into the downloads folder.
#[wasm_bindgen_test]
fn a_write_goes_to_the_embedding_page_and_downloads_only_without_one() {
    let page = |name: &str, bytes: &[u8], intent: WriteIntent| {
        Some(if intent == WriteIntent::SaveAs { Err(format!("{name} {}", bytes.len())) } else { Ok(()) })
    };
    let mut downloads = 0;
    assert_eq!(
        page_or_download(Some(&page), "a.pdf", b"pdf", WriteIntent::Save, || {
            downloads += 1;
            Ok(())
        }),
        Ok(true)
    );
    assert_eq!(
        page_or_download(Some(&page), "a.pdf", b"pdf", WriteIntent::SaveAs, || {
            downloads += 1;
            Ok(())
        }),
        Err(craft_host::FileError::Other("a.pdf 3".into())),
        "the page's refusal is the write's"
    );
    assert_eq!(downloads, 0, "a page that answers is the only save");
    let unhosted = |_: &str, _: &[u8], _: WriteIntent| None;
    assert_eq!(
        page_or_download(Some(&unhosted), "a.pdf", b"pdf", WriteIntent::Save, || {
            downloads += 1;
            Ok(())
        }),
        Ok(false)
    );
    assert_eq!(
        page_or_download(None, "a.pdf", b"pdf", WriteIntent::Save, || {
            downloads += 1;
            Ok(())
        }),
        Ok(false)
    );
    assert_eq!(downloads, 2, "without a page each write downloads once");
}

/// The page is told which of Save, Save As and Copy a write is, and the old bool hook reads a copy as a new file,
/// never as the document's own.
#[wasm_bindgen_test]
fn a_write_tells_the_page_its_intent() {
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use craft_host::Files;

    use crate::browser_files::BrowserFiles;

    let seen = Arc::new(Mutex::new(Vec::new()));
    let by_page = seen.clone();
    let files = BrowserFiles::new(|| {}).page_saves_for(move |_, _, intent| {
        by_page.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(intent);
        Some(Ok(()))
    });
    for intent in [WriteIntent::Save, WriteIntent::SaveAs, WriteIntent::Copy] {
        assert_eq!(files.write(Path::new("a.pdf"), b"pdf", intent), Ok(true));
    }
    assert_eq!(*seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner), [WriteIntent::Save, WriteIntent::SaveAs, WriteIntent::Copy]);

    let flags = Arc::new(Mutex::new(Vec::new()));
    let by_page = flags.clone();
    let old = BrowserFiles::new(|| {}).page_saves(move |_, _, save_as| {
        by_page.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(save_as);
        Some(Ok(()))
    });
    for intent in [WriteIntent::Save, WriteIntent::SaveAs, WriteIntent::Copy] {
        assert_eq!(old.write(Path::new("a.pdf"), b"pdf", intent), Ok(true));
    }
    assert_eq!(*flags.lock().unwrap_or_else(std::sync::PoisonError::into_inner), [false, true, true], "a copy never writes the document's file");
}

/// A page save must finish inside the gesture and record its file before any picker or download starts.
#[wasm_bindgen_test]
fn a_save_goes_to_the_embedding_page_with_save_as_and_records_its_file() -> Result<(), JsValue> {
    use std::cell::Cell;
    use std::path::Path;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    use craft_host::{Files, PickRequest};
    use js_sys::{Object, Reflect};
    use wasm_bindgen::closure::Closure;

    use crate::browser_files::BrowserFiles;

    struct SavePatches {
        window: web_sys::Window,
        prototype: JsValue,
        original_picker: JsValue,
        original_click: JsValue,
    }

    impl Drop for SavePatches {
        fn drop(&mut self) {
            let _ = Reflect::set(&self.window, &JsValue::from_str("showSaveFilePicker"), &self.original_picker);
            let _ = Reflect::set(&self.prototype, &JsValue::from_str("click"), &self.original_click);
        }
    }

    let window = web_sys::window().ok_or_else(|| JsValue::from_str("no browser window"))?;
    let picker_key = JsValue::from_str("showSaveFilePicker");
    let original_picker = Reflect::get(&window, &picker_key)?;
    let anchor = Reflect::get(&window, &JsValue::from_str("HTMLAnchorElement"))?;
    let prototype = Reflect::get(&anchor, &JsValue::from_str("prototype"))?;
    let click_key = JsValue::from_str("click");
    let original_click = Reflect::get(&prototype, &click_key)?;

    let picker_calls = Rc::new(Cell::new(0));
    let calls = picker_calls.clone();
    let aborted = Object::new();
    Reflect::set(&aborted, &JsValue::from_str("name"), &JsValue::from_str("AbortError"))?;
    let picker = Closure::<dyn FnMut() -> Result<JsValue, JsValue>>::new(move || {
        calls.set(calls.get() + 1);
        Err(aborted.clone().into())
    });
    let downloads = Rc::new(Cell::new(0));
    let clicks = downloads.clone();
    let click = Closure::<dyn FnMut()>::new(move || clicks.set(clicks.get() + 1));
    let _patches = SavePatches { window: window.clone(), prototype: prototype.clone(), original_picker, original_click };
    Reflect::set(&window, &picker_key, picker.as_ref())?;
    // Observe the real download path without navigating the test page.
    Reflect::set(&prototype, &click_key, click.as_ref())?;

    let received = Arc::new(Mutex::new(Vec::new()));
    let received_by_page = received.clone();
    let files = BrowserFiles::new(|| {}).page_saves(move |name, bytes, save_as| {
        received_by_page.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((name.to_owned(), bytes.to_vec(), save_as));
        Some(Ok(()))
    });
    let name = "Report.pdf";
    let bytes = b"page contents";
    let mut answers = Vec::new();
    for save_as in [false, true] {
        let request = PickRequest::save("document").file_name(format!("folder/{name}")).save_as(save_as);
        let id = files.save(request, bytes.to_vec());
        answers.push(files.take_answer(id));
    }
    let hosted_pickers = picker_calls.get();
    let hosted_downloads = downloads.get();

    let unhosted = BrowserFiles::new(|| {}).page_saves(|_, _, _| None);
    let request = PickRequest::save("document").file_name(name);
    let cancelled = unhosted.save(request.clone(), bytes.to_vec());
    // The mock throws AbortError synchronously, so save answers before returning.
    let cancelled = unhosted.take_answer(cancelled);
    Reflect::set(&window, &picker_key, &JsValue::UNDEFINED)?;
    let downloaded = unhosted.save(request, bytes.to_vec());
    let downloaded = unhosted.take_answer(downloaded);

    for answer in answers {
        let answer = answer.ok_or_else(|| JsValue::from_str("the page must answer synchronously"))?;
        assert!(answer.records_file());
        assert!(matches!(answer, Picked::Saved { path, .. } if path == Path::new(name)));
    }
    assert_eq!(
        *received.lock().unwrap_or_else(std::sync::PoisonError::into_inner),
        [false, true].map(|save_as| (name.to_owned(), bytes.to_vec(), save_as))
    );
    assert_eq!(hosted_pickers, 0, "a page save never opens the picker");
    assert_eq!(hosted_downloads, 0, "a page save never downloads");
    assert_eq!(picker_calls.get(), 1, "a page that declines leaves the picker available");
    assert_eq!(cancelled, Some(Picked::Cancelled));
    assert_eq!(downloaded, Some(Picked::Downloaded(name.to_owned())));
    assert_eq!(downloads.get(), 1, "without a page or picker the save downloads once");
    Ok(())
}
