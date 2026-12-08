#![cfg(windows)]

use craft_window::native::{CaptionEvent, Hits, NativeWindow, Zone, set_draws_through_opengl};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use winsafe::{
    self as w, co, gui,
    prelude::{GuiEventsParent, GuiWindow},
};

static DESTROYED: AtomicBool = AtomicBool::new(false);
static OBSERVED: AtomicBool = AtomicBool::new(false);
static SECOND_OBSERVER: AtomicUsize = AtomicUsize::new(0);
static REGISTERED_DURING_DESTROY: AtomicBool = AtomicBool::new(false);
static HANDLED_DURING_DESTROY: AtomicBool = AtomicBool::new(false);
static REENTER_ON_STYLE_CHANGE: AtomicBool = AtomicBool::new(false);
const TITLE: &str = "craft-window caption guard test";

struct FrameHits;

impl Hits for FrameHits {
    fn zone_at(&self, _: [f32; 2]) -> Option<Zone> {
        Some(Zone::Move)
    }

    fn caption(&self, _: CaptionEvent) {}
}

fn first_observer(raw: isize) {
    OBSERVED.store(true, Ordering::Relaxed);
    REGISTERED_DURING_DESTROY.store(craft_win32::on_window_destroy(raw, "test/first", first_observer), Ordering::Relaxed);
}

fn second_observer(_: isize) {
    SECOND_OBSERVER.fetch_add(1, Ordering::Relaxed);
}

fn app_handler(window: &w::HWND, message: co::WM, _: usize, _: isize) -> Option<isize> {
    if message == co::WM::NCDESTROY {
        DESTROYED.store(true, Ordering::Relaxed);
        let _ = window.SetWindowText("Closing");
    } else if message == co::WM::SETTEXT && DESTROYED.load(Ordering::Relaxed) {
        HANDLED_DURING_DESTROY.store(true, Ordering::Relaxed);
    } else if message == co::WM::STYLECHANGING && REENTER_ON_STYLE_CHANGE.swap(false, Ordering::Relaxed) {
        set_draws_through_opengl(Some(false));
        if let Some(native) = NativeWindow::titled(TITLE, None) {
            native.keep_borderless(false);
        }
    }
    None
}

#[test]
fn the_caption_guard_leaves_the_app_subclass_available() {
    let style = gui::WindowMainOpts::default().style & !co::WS::VISIBLE;
    let window = gui::WindowMain::new(gui::WindowMainOpts { title: TITLE, style, ..Default::default() });
    let stripped = Rc::new(Cell::new(false));
    let registered = Rc::new(Cell::new(false));
    let routed = Rc::new(Cell::new(None));
    let restored = Rc::new(Cell::new(false));

    window.on().wm_create({
        let window = window.clone();
        let stripped = stripped.clone();
        let registered = registered.clone();
        let routed = routed.clone();
        let restored = restored.clone();
        move |_| {
            if let Some(native) = NativeWindow::titled(TITLE, None) {
                let raw = craft_win32::raw(window.hwnd());
                craft_win32::on_window_destroy(raw, "test/first", first_observer);
                stripped.set(native.keep_borderless(false));
                registered.set(craft_win32::subclass(raw, app_handler));
                routed.set(Some(native.route_hits(Arc::new(FrameHits))));
                craft_win32::on_window_destroy(raw, "test/first", second_observer);
                craft_win32::on_window_destroy(raw, "test/second", second_observer);
                set_draws_through_opengl(Some(false));
                native.keep_borderless(false);
                set_draws_through_opengl(None);
                REENTER_ON_STYLE_CHANGE.store(true, Ordering::Relaxed);
                native.keep_borderless(false);
                native.keep_borderless(false);
                restored.set(window.hwnd().style().has(co::WS::CAPTION));
                set_draws_through_opengl(None);
            }
            window.close();
            Ok(0)
        }
    });

    window.run_main(Some(co::SW::HIDE)).expect("run a hidden test window");
    assert!(stripped.get(), "the caption guard changed the window");
    assert!(registered.get(), "the app registered its message handler");
    assert_eq!(routed.get(), Some(false), "hit-test routing reported the occupied handler slot");
    assert!(restored.get(), "a reentrant style change left enough information to restore the caption");
    assert!(DESTROYED.load(Ordering::Relaxed), "the app's handler saw the window close");
    assert!(HANDLED_DURING_DESTROY.load(Ordering::Relaxed), "the app's handler stayed active during destruction");
    assert!(OBSERVED.load(Ordering::Relaxed), "the first observer saw the window close");
    let second = SECOND_OBSERVER.load(Ordering::Relaxed);
    let registered_during_destroy = REGISTERED_DURING_DESTROY.load(Ordering::Relaxed);
    assert_eq!((second, registered_during_destroy), (1, false), "both observers ran once and registration stopped during destruction");
}
