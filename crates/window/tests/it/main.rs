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

/// Hits of a window whose every point is `Zone::Through` once `on`, and its own content before.
struct ThroughHits(AtomicBool);

impl Hits for ThroughHits {
    fn zone_at(&self, _: [f32; 2]) -> Option<Zone> {
        self.0.load(Ordering::Relaxed).then_some(Zone::Through)
    }

    fn caption(&self, _: CaptionEvent) {}
}

/// Where a point `client` of the window's client area lies on the screen, and whether the system finds the window there.
fn found_at(window: &w::HWND, client: [i32; 2]) -> bool {
    let at = window.ClientToScreen(w::POINT::with(client[0], client[1])).expect("a client point has a place on the screen");
    w::HWND::WindowFromPoint(at).is_some_and(|found| found == *window)
}

/// A window with a frame is cut to rects of its client area: the system has the window only inside them, takes no rects as
/// a window that is nowhere, and passes over a window whose hits are `Zone::Through`.
#[test]
fn a_shaped_window_is_only_inside_its_shape_and_lets_the_pointer_through() {
    const TITLE: &str = "craft-window shape test";
    const INSIDE: [[i32; 2]; 2] = [[60, 21], [21, 60]];
    const OUTSIDE: [[i32; 2]; 3] = [[60, 60], [19, 60], [60, 24]];
    let shape = [[20, 20, 120, 24], [20, 20, 24, 90]];
    let style = gui::WindowMainOpts::default().style & !co::WS::VISIBLE;
    let window = gui::WindowMain::new(gui::WindowMainOpts { title: TITLE, style, size: (200, 150), ..Default::default() });
    let checked = Rc::new(Cell::new(false));

    window.on().wm_create({
        let window = window.clone();
        let checked = checked.clone();
        move |_| {
            let hwnd = window.hwnd();
            let native = NativeWindow::titled(TITLE, None).expect("the window is found by its title");
            let hits = Arc::new(ThroughHits(AtomicBool::new(false)));
            assert!(native.route_hits(hits.clone()), "the hit test is routed");
            let top = w::HwndPlace::Place(co::HWND_PLACE::TOPMOST);
            hwnd.SetWindowPos(top, w::POINT::new(), w::SIZE::new(), co::SWP::NOMOVE | co::SWP::NOSIZE | co::SWP::NOACTIVATE)?;
            hwnd.ShowWindow(co::SW::SHOWNOACTIVATE);
            assert!(found_at(hwnd, OUTSIDE[0]), "a window without a shape is found all over");

            assert!(native.set_shape(&shape), "the system takes the shape");
            let (frame, client) = (hwnd.GetWindowRect()?, hwnd.ClientToScreen(w::POINT::with(0, 0))?);
            let region = w::HRGN::CreateRectRgn(w::RECT::default())?;
            hwnd.GetWindowRgn(&region)?;
            let has = |[x, y]: [i32; 2]| region.PtInRegion(x + client.x - frame.left, y + client.y - frame.top);
            assert!(INSIDE.into_iter().all(has) && !OUTSIDE.into_iter().any(has), "the region is the shape, from the client area's corner");
            assert!(INSIDE.into_iter().all(|at| found_at(hwnd, at)) && !OUTSIDE.into_iter().any(|at| found_at(hwnd, at)));
            assert!(native.set_shape(&shape), "a shape the window has already is no failure");

            hits.0.store(true, Ordering::Relaxed);
            assert!(!INSIDE.into_iter().any(|at| found_at(hwnd, at)), "the pointer goes through the shape");
            hits.0.store(false, Ordering::Relaxed);

            assert!(native.set_shape(&[]), "the system takes an empty shape");
            assert!(!INSIDE.into_iter().chain(OUTSIDE).any(|at| found_at(hwnd, at)), "nothing of the window is left");
            assert!(native.set_shape(&shape) && found_at(hwnd, INSIDE[0]), "a new shape brings the window back");
            checked.set(true);
            window.close();
            Ok(0)
        }
    });

    window.run_main(Some(co::SW::HIDE)).expect("run the test window");
    assert!(checked.get(), "every check ran");
}
