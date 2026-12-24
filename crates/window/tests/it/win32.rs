use craft_window::native::{CaptionEvent, Hits, NativeWindow, Zone, set_draws_through_opengl};
use craft_window::system::{FilledRect, SystemWindows, WindowSystem as _};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;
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

#[derive(Clone, Copy, Default)]
struct TitleBarIconResults {
    custom_ok: bool,
    custom_changed_small: bool,
    big_unchanged: bool,
    refresh_noop_when_intact: bool,
    refresh_restores_after_overwrite: bool,
    keeps_sysmenu: bool,
    default_ok: bool,
    restored_small: bool,
}

fn exercise_title_bar_icon(native: &NativeWindow, hwnd: &w::HWND) -> TitleBarIconResults {
    use craft_window::native::{RgbaIcon, TitleBarIcon};

    let initial_big = craft_win32::get_big_icon(hwnd);
    let initial_small = craft_win32::get_small_icon(hwnd);

    // 32x32 astronomical crimson icon
    let mut red = Vec::with_capacity(32 * 32 * 4);
    for _ in 0..(32 * 32) {
        red.extend_from_slice(&[153, 0, 0, 255]);
    }
    let custom = RgbaIcon::new(&red, 32, 32).expect("valid 32x32 RGBA icon");
    let custom_ok = native.set_title_bar_icon(TitleBarIcon::Custom(custom));
    let small_after_custom = craft_win32::get_small_icon(hwnd);
    let custom_changed_small = small_after_custom != 0 && small_after_custom != initial_small;
    let big_unchanged = craft_win32::get_big_icon(hwnd) == initial_big;

    // Replacing a custom icon with another custom icon destroys the old handle cleanly.
    let replaced_ok = native.set_title_bar_icon(TitleBarIcon::Custom(custom));
    let active_custom = craft_win32::get_small_icon(hwnd);

    // Refreshing while the custom icon is still active is a clean no-op.
    let refresh_noop_when_intact = !native.refresh_title_bar_icon() && craft_win32::get_small_icon(hwnd) == active_custom;

    // Simulate an external layer (e.g. eframe's lazy AppTitleIconSetter) clobbering ICON_SMALL.
    let _ = craft_win32::set_small_icon(hwnd, initial_small);
    let refresh_restores_after_overwrite =
        native.refresh_title_bar_icon() && craft_win32::get_small_icon(hwnd) == active_custom && craft_win32::get_big_icon(hwnd) == initial_big;

    let keeps_sysmenu = hwnd.style().has(co::WS::SYSMENU) && hwnd.style().has(co::WS::CAPTION);
    let default_ok = native.set_title_bar_icon(TitleBarIcon::Default);
    let small_after_default = craft_win32::get_small_icon(hwnd);
    let restored_small = if initial_small == 0 { small_after_default == 0 } else { small_after_default != 0 && small_after_default != active_custom }
        && craft_win32::get_big_icon(hwnd) == initial_big;

    TitleBarIconResults {
        custom_ok: custom_ok && replaced_ok,
        custom_changed_small,
        big_unchanged,
        refresh_noop_when_intact,
        refresh_restores_after_overwrite,
        keeps_sysmenu,
        default_ok,
        restored_small,
    }
}

#[test]
fn the_caption_guard_leaves_the_app_subclass_available() {
    let style = gui::WindowMainOpts::default().style & !co::WS::VISIBLE;
    let window = gui::WindowMain::new(gui::WindowMainOpts { title: TITLE, style, ..Default::default() });
    let stripped = Rc::new(Cell::new(false));
    let registered = Rc::new(Cell::new(false));
    let routed = Rc::new(Cell::new(None));
    let caption_styles = Rc::new(Cell::new([0; 3]));
    let icon_results = Rc::new(Cell::new(TitleBarIconResults::default()));

    window.on().wm_create({
        let window = window.clone();
        let stripped = stripped.clone();
        let registered = registered.clone();
        let routed = routed.clone();
        let caption_styles = caption_styles.clone();
        let icon_results = icon_results.clone();
        move |_| {
            if let Some(native) = NativeWindow::titled(TITLE, None) {
                // Exercise title-bar icon transitions before `keep_borderless` strips `WS_CAPTION`.
                icon_results.set(exercise_title_bar_icon(&native, window.hwnd()));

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
    let icon = icon_results.get();
    assert!(icon.custom_ok, "applying and replacing a custom title-bar icon succeeded");
    assert!(icon.custom_changed_small, "custom title-bar icon assigned ICON_SMALL");
    assert!(icon.big_unchanged, "custom title-bar icon left ICON_BIG unaltered");
    assert!(icon.refresh_noop_when_intact, "refresh_title_bar_icon is a no-op when custom ICON_SMALL is intact");
    assert!(icon.refresh_restores_after_overwrite, "refresh_title_bar_icon restores custom ICON_SMALL after external overwrite");
    assert!(icon.keeps_sysmenu, "custom title-bar icon kept WS_SYSMENU and WS_CAPTION");
    assert!(icon.default_ok, "restoring the default title-bar icon succeeded");
    assert!(icon.restored_small, "restoring default restored ICON_SMALL and left ICON_BIG unaltered");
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

/// How often a check looks at the screen before it fails, and how long it waits in between.
const TRIES: usize = 500;
const BETWEEN_TRIES: Duration = Duration::from_millis(10);

const HALO: [u8; 4] = [0x20, 0x30, 0x40, 0xff];
const BAND: [u8; 4] = [0xf0, 0x60, 0x10, 0xff];
/// The colour of the window below, which stands in for the dragged panel's.
const BELOW: [u8; 4] = [0x00, 0xaa, 0x00, 0xff];
/// The window below: its top left corner on the screen and its size.
const BELOW_AT: ([i32; 2], [u32; 2]) = ([40, 30], [400, 300]);

/// Where the point `at` of the window below is on the screen.
fn on_screen(at: [i32; 2]) -> w::POINT {
    w::POINT::with(BELOW_AT.0[0] + at[0], BELOW_AT.0[1] + at[1])
}

/// Waits until the screen shows `colors` at points of the window below, and says what else it shows if it does not.
fn shows(what: &str, colors: &[([i32; 2], [u8; 4])]) {
    let seen = |at: [i32; 2]| craft_win32::screen_color(on_screen(at));
    let wrong = || -> Vec<_> { colors.iter().filter(|(at, color)| seen(*at).as_ref().map(<[u8; 3]>::as_slice) != Some(&color[..3])).collect() };
    for _ in 0..TRIES {
        if wrong().is_empty() {
            return;
        }
        std::thread::sleep(BETWEEN_TRIES);
    }
    let wrong = wrong();
    assert!(wrong.is_empty(), "{what}: the screen shows {:x?}, not {wrong:x?}", wrong.iter().map(|(at, _)| seen(*at)).collect::<Vec<_>>());
}

fn windows_of_this_thread() -> usize {
    let mut count = 0;
    let _ = w::EnumThreadWindows(w::GetCurrentThreadId(), |_| {
        count += 1;
        true
    });
    count
}

/// The rects show over a topmost window in their colours and leave the rest of it alone, also after they change, move with
/// the window, or the window below was raised over them. The pointer finds the window under both, and no window is
/// activated. Nothing is left once they hide or the window closes.
#[test]
fn a_rects_window_shows_its_rects_alone_and_lets_the_pointer_through() {
    // The points of the screen are then its pixels at any scale.
    let _ = w::SetProcessDPIAware();
    let (origin, size) = BELOW_AT;
    let line = |top: i32| [FilledRect { rect: [20, top, 200, top + 6], color: HALO }, FilledRect { rect: [21, top + 1, 199, top + 5], color: BAND }];
    let first = |own| [([100, 50], if own { HALO } else { BELOW }), ([100, 52], if own { BAND } else { BELOW })];
    let outside = [([100, 49], BELOW), ([100, 56], BELOW), ([19, 52], BELOW), ([200, 52], BELOW), ([300, 200], BELOW)];
    let (found, active) = (w::HWND::WindowFromPoint(on_screen([100, 52])), w::HWND::GetForegroundWindow());
    let untouched = || w::HWND::WindowFromPoint(on_screen([100, 52])) == found && w::HWND::GetForegroundWindow() == active;

    let mut below = SystemWindows.open_rects().expect("the system gives a window");
    let mut fill = || below.show(origin, size, &[FilledRect { rect: [0, 0, 400, 300], color: BELOW }]);
    assert!(fill());
    shows("before", &outside);
    let others = windows_of_this_thread();
    let mut rects = SystemWindows.open_rects().expect("the system gives another window");
    shows("open", &first(false));
    assert!(rects.show(origin, size, &line(50)));
    shows("a line", &first(true));
    shows("beside the line", &outside);
    assert!(untouched(), "the pointer goes through the line, and no window is activated");

    assert!(fill());
    shows("covered", &first(false));
    assert!(rects.show(origin, size, &line(50)));
    shows("in front again", &first(true));

    assert!(rects.show(origin, size, &line(120)));
    shows("another line", &[([100, 120], HALO), ([100, 122], BAND), ([100, 125], HALO), ([100, 50], BELOW), ([100, 52], BELOW)]);
    // Elsewhere and smaller: the rects end at the window's edge.
    assert!(rects.show([origin[0] + 30, origin[1] + 10], [100, 124], &line(120)));
    shows("moved", &[([100, 130], HALO), ([100, 132], BAND), ([100, 134], BELOW), ([131, 132], BELOW), ([100, 125], BELOW), ([40, 132], BELOW)]);

    assert!(rects.hide() && rects.hide());
    shows("hidden", &[([100, 130], BELOW), ([100, 132], BELOW)]);
    assert!(rects.show(origin, size, &line(50)));
    shows("back", &first(true));
    assert!(rects.show(origin, size, &[]), "no rects");
    shows("no rects", &first(false));
    for empty in [[0, size[1]], [size[0], 0]] {
        assert!(rects.show(origin, size, &line(50)) && rects.show(origin, empty, &[FilledRect { rect: [0, 0, 400, 300], color: BAND }]));
        shows("a window without an area", &[([0, 0], BELOW), ([0, 200], BELOW), ([200, 0], BELOW), ([100, 52], BELOW)]);
    }
    assert!(rects.show([i32::MIN, i32::MAX], [1, u32::MAX], &[FilledRect { rect: [i32::MIN, 5, i32::MAX, 9], color: BAND }]), "off the desktop");
    assert!(rects.show(origin, size, &line(50)));
    shows("back from there", &first(true));
    assert!(untouched());

    drop(rects);
    shows("closed", &first(false));
    assert_eq!(windows_of_this_thread(), others, "and no window is left");
}
