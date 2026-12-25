//! `ListingWindows` on the displays of the running Mac, on the main thread (`harness = false`): the primary display,
//! listed from Core Graphics as winit lists it, gets AppKit's visible frame as its work area, and gets none off the
//! main thread, where AppKit is out of reach. Then `mac::is_zoomed` on windows of this process, which are never shown.

/// The zoomed state follows the window: true once it is zoomed, false once its frame is made smaller, which is what
/// dragging its edge does. Two windows of one title tell a state only while both are in it, and none when the user cannot
/// resize one of them.
#[cfg(target_os = "macos")]
fn zoomed_state_follows_the_window(mtm: objc2::MainThreadMarker) {
    use craft_window::mac::is_zoomed;
    use objc2_app_kit::{NSView, NSViewController, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    const TITLE: &str = "craft-window zoomed state";
    let open = || {
        let content = NSViewController::new(mtm);
        content.setView(&NSView::new(mtm));
        let window = NSWindow::windowWithContentViewController(&content);
        window.setTitle(&NSString::from_str(TITLE));
        window.setFrame_display(NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(400.0, 300.0)), false);
        window
    };
    assert_eq!(is_zoomed(TITLE), None, "no window has the title");
    let window = open();
    assert_eq!(is_zoomed(TITLE), Some(false), "a small window");
    window.zoom(None);
    assert_eq!(is_zoomed(TITLE), Some(true), "zoomed");
    let second = open();
    assert_eq!(is_zoomed(TITLE), None, "a zoomed and a small window share the title");
    let zoomed = window.frame();
    let smaller = NSSize::new(zoomed.size.width * 0.6, zoomed.size.height * 0.6);
    window.setFrame_display(NSRect::new(zoomed.origin, smaller), false);
    assert_eq!(is_zoomed(TITLE), Some(false), "resized after the zoom");
    second.setStyleMask(second.styleMask() & !NSWindowStyleMask::Resizable);
    assert_eq!(is_zoomed(TITLE), None, "the resizable window does not answer for the one of its title the user cannot resize");
}

#[cfg(target_os = "macos")]
fn main() {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_window::system::{ListingWindows, WindowSystem};
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    use objc2_core_graphics::{CGDisplayBounds, CGDisplayPixelsHigh, CGDisplayPixelsWide, CGMainDisplayID};

    // Answer cargo-nextest's `--list` (and nothing for `--ignored`), as every `harness = false` test must.
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--list") {
        if !args.iter().any(|arg| arg == "--ignored") {
            println!("mac_screens: test");
        }
        return;
    }

    let mtm = MainThreadMarker::new().expect("harness = false runs on the main thread");
    let Some(screen) = NSScreen::screens(mtm).firstObject() else {
        println!("mac_screens: skipped, no display is connected");
        return;
    };
    let scale = screen.backingScaleFactor();
    let display = CGMainDisplayID();
    let bounds = CGDisplayBounds(display);
    let px = |points: f64| (points * scale).round();
    let size = [px(CGDisplayPixelsWide(display) as f64) as u32, px(CGDisplayPixelsHigh(display) as f64) as u32];
    let pos = [px(bounds.origin.x) as i32, px(bounds.origin.y) as i32];
    let monitor = Monitor::new(MonitorKey::new("Main", size), pos, size, scale as f32);
    let listing = move || {
        let monitor = monitor.clone();
        ListingWindows::new(move || Some(vec![monitor.clone()])).monitors()
    };

    let listed = listing();
    let work = listed[0].work_px.expect("the primary display has a work area");
    let visible = screen.visibleFrame();
    assert_eq!(work.1, [px(visible.size.width) as u32, px(visible.size.height) as u32], "the size of the visible frame");
    // The room left under the work area is what the visible frame leaves at the foot of the screen (a Dock there).
    let foot = i64::from(pos[1]) + i64::from(size[1]) - i64::from(work.0[1]) - i64::from(work.1[1]);
    assert_eq!(foot, px(visible.origin.y) as i64, "work area {work:?} on {size:?}");

    let elsewhere = std::thread::spawn(listing).join().expect("list off the main thread");
    assert_eq!(elsewhere.iter().map(|monitor| monitor.work_px).collect::<Vec<_>>(), [None], "listed, with no work area");
    zoomed_state_follows_the_window(mtm);
    println!("mac_screens: ok");
}

#[cfg(not(target_os = "macos"))]
fn main() {}
