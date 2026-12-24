//! `ListingWindows` on the displays of the running Mac, on the main thread (`harness = false`): the primary display,
//! listed from Core Graphics as winit lists it, gets AppKit's visible frame as its work area, and gets none off the
//! main thread, where AppKit is out of reach.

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
    println!("mac_screens: ok");
}

#[cfg(not(target_os = "macos"))]
fn main() {}
