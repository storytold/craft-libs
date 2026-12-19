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
static OVERRIDE_RESTORE: AtomicUsize = AtomicUsize::new(0);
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
    } else if message == co::WM::STYLECHANGED {
        let cleared = match OVERRIDE_RESTORE.swap(0, Ordering::Relaxed) {
            1 => Some(co::WS::DLGFRAME),
            2 => Some(co::WS::BORDER),
            _ => None,
        };
        if let Some(cleared) = cleared {
            window.set_style(window.style() & !cleared);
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
    let caption_styles = Rc::new(Cell::new([0; 3]));

    window.on().wm_create({
        let window = window.clone();
        let stripped = stripped.clone();
        let registered = registered.clone();
        let routed = routed.clone();
        let caption_styles = caption_styles.clone();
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
                OVERRIDE_RESTORE.store(1, Ordering::Relaxed);
                native.keep_borderless(false);
                let first = (window.hwnd().style() & co::WS::CAPTION).raw();
                OVERRIDE_RESTORE.store(2, Ordering::Relaxed);
                native.keep_borderless(false);
                let second = (window.hwnd().style() & co::WS::CAPTION).raw();
                native.keep_borderless(false);
                let last = (window.hwnd().style() & co::WS::CAPTION).raw();
                caption_styles.set([first, second, last]);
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
    assert_eq!(
        caption_styles.get(),
        [co::WS::BORDER.raw(), co::WS::DLGFRAME.raw(), co::WS::CAPTION.raw()],
        "the handler overrode each bit and the next pass restored both"
    );
    assert!(DESTROYED.load(Ordering::Relaxed), "the app's handler saw the window close");
    assert!(HANDLED_DURING_DESTROY.load(Ordering::Relaxed), "the app's handler stayed active during destruction");
    assert!(OBSERVED.load(Ordering::Relaxed), "the first observer saw the window close");
    let second = SECOND_OBSERVER.load(Ordering::Relaxed);
    let registered_during_destroy = REGISTERED_DURING_DESTROY.load(Ordering::Relaxed);
    assert_eq!((second, registered_during_destroy), (1, false), "both observers ran once and registration stopped during destruction");
}

#[test]
fn the_caption_icon_visibility_can_be_toggled_without_dropping_the_system_menu() {
    const ICON_TITLE: &str = "craft-window caption icon test";
    let style = gui::WindowMainOpts::default().style & !co::WS::VISIBLE;
    let window = gui::WindowMain::new(gui::WindowMainOpts { title: ICON_TITLE, style, ..Default::default() });
    let results = Rc::new(Cell::new((false, false, false)));

    window.on().wm_create({
        let window = window.clone();
        let results = results.clone();
        move |_| {
            if let Some(native) = NativeWindow::titled(ICON_TITLE, None) {
                let hid = native.set_caption_icon_visible(false);
                let keeps_sysmenu = window.hwnd().style().has(co::WS::SYSMENU) && window.hwnd().style().has(co::WS::CAPTION);
                let showed = native.set_caption_icon_visible(true);
                results.set((hid, keeps_sysmenu, showed));
            }
            window.close();
            Ok(0)
        }
    });

    window.run_main(Some(co::SW::HIDE)).expect("run a hidden test window");
    let (hid, keeps_sysmenu, showed) = results.get();
    assert!(hid, "hiding the caption icon succeeded");
    assert!(keeps_sysmenu, "hiding the caption icon kept WS_SYSMENU and WS_CAPTION");
    assert!(showed, "restoring the caption icon succeeded");
}
