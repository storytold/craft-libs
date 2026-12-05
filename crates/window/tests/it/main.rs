//! AppKit checks that need the main thread.

fn main() {
    #[cfg(target_os = "macos")]
    a_sheet_attaches_to_its_parent_and_ends();
}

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

    assert!(craft_window::mac::begin_sheet("Sheet test parent", "Sheet test sheet"));
    assert!(craft_window::mac::begin_sheet("Sheet test parent", "Sheet test sheet"));
    assert_eq!(sheet.sheetParent().as_deref(), Some(&*parent), "the sheet hangs from the parent");
    assert_eq!(parent.sheets().count(), 1, "a second call attaches no second sheet");

    assert!(craft_window::mac::end_sheet("Sheet test sheet"));
    assert!(sheet.sheetParent().is_none() && parent.attachedSheet().is_none(), "the parent has its sheet no more");
    assert!(!craft_window::mac::end_sheet("Sheet test sheet"));

    // A window that was a sheet before attaches again.
    assert!(craft_window::mac::begin_sheet("Sheet test parent", "Sheet test sheet"));
    assert_eq!(sheet.sheetParent().as_deref(), Some(&*parent), "the same window hangs from the parent again");
    assert!(craft_window::mac::end_sheet("Sheet test sheet"));
    println!("a_sheet_attaches_to_its_parent_and_ends ... ok");
}
