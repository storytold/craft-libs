//! AppKit checks that need the main thread.

#[cfg(target_os = "macos")]
fn main() {
    // Answer cargo-nextest's `--list` (and nothing for `--ignored`), as every `harness = false`
    // test must; `macos_sheet --exact` falls through to the test.
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--list") {
        if !args.iter().any(|arg| arg == "--ignored") {
            println!("macos_sheet: test");
        }
        return;
    }

    a_sheet_attaches_to_its_parent_and_ends();
}

#[cfg(not(target_os = "macos"))]
fn main() {}

/// `begin_sheet` attaches the window to its parent, once however often it runs, and `end_sheet` detaches it.
#[cfg(target_os = "macos")]
fn a_sheet_attaches_to_its_parent_and_ends() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSView, NSViewController, NSWindow};
    use objc2_foundation::NSString;

    let mtm = MainThreadMarker::new().expect("the test runs on the main thread");
    let _app = NSApplication::sharedApplication(mtm);
    let window = |title: &str| {
        let controller = NSViewController::new(mtm);
        controller.setView(&NSView::new(mtm));
        controller.setTitle(Some(&NSString::from_str(title)));
        NSWindow::windowWithContentViewController(&controller)
    };
    let (parent, sheet) = (window("Sheet test parent"), window("Sheet test sheet"));

    use craft_window::mac::{begin_sheet, end_sheet};
    let other = window("Other parent");
    let attach = || begin_sheet("Sheet test parent", "Sheet test sheet").expect("attached to its parent");
    let first = attach();
    assert!(begin_sheet("Other parent", "Sheet test sheet").is_none());
    assert!(begin_sheet("Sheet test parent", "Sheet test sheet").is_none());
    assert!(other.attachedSheet().is_none());
    assert_eq!(sheet.sheetParent().as_deref(), Some(&*parent));
    assert_eq!(parent.sheets().count(), 1);
    parent.endSheet(&sheet);
    let next = attach();
    assert!(!end_sheet(&first), "delayed cleanup must spare the new attachment");
    assert_eq!(sheet.sheetParent().as_deref(), Some(&*parent));
    sheet.setTitle(&NSString::from_str("Renamed"));
    std::thread::scope(|scope| {
        assert!(!scope.spawn(|| end_sheet(&next)).join().unwrap());
    });
    assert_eq!(sheet.sheetParent().as_deref(), Some(&*parent));
    assert!(end_sheet(&next));
    assert!(sheet.sheetParent().is_none() && parent.attachedSheet().is_none());
    println!("a_sheet_attaches_to_its_parent_and_ends ... ok");
}
