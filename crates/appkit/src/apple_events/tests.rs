//! Native descriptor tests: [`items`] on `NSAppleEventDescriptor`s built in-process. No Apple event is sent and the
//! handlers are not called, since they need the main thread, which libtest does not run tests on.

use super::{AppleEvent, Inbox, MAX_ITEMS, OpenedItem, items};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, msg_send};
use objc2_foundation::{NSAppleEventDescriptor, NSArray, NSData, NSString, NSURL, NSURLFileResourceIdentifierKey};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A scratch directory of its own, canonical so that bookmarks and paths compare equal.
fn scratch(tag: &str) -> PathBuf {
    let directory = std::env::temp_dir().canonicalize().expect("the temp dir").join(format!("craft-appkit-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("create the directory");
    directory
}

/// A `'furl'` descriptor, as AppleScript's `POSIX file "…"` sends one.
fn file_url(path: &Path) -> Retained<NSAppleEventDescriptor> {
    let path = NSString::from_str(path.to_str().expect("test paths are UTF-8"));
    NSAppleEventDescriptor::descriptorWithFileURL(&NSURL::fileURLWithPath(&path))
}

/// A list descriptor holding `items`, in order.
fn list(items: &[&NSAppleEventDescriptor]) -> Retained<NSAppleEventDescriptor> {
    let list = NSAppleEventDescriptor::listDescriptor();
    for item in items {
        list.insertDescriptor_atIndex(item, 0); // index 0 appends
    }
    list
}

/// A `'bmrk'` descriptor holding the bookmark data of `file`, which records the file's resource identifier, as the
/// bookmark of a file opened from Finder does.
fn bookmark(file: &Path) -> Retained<NSAppleEventDescriptor> {
    bookmark_data(file, true)
}

/// A `'bmrk'` descriptor holding the bookmark data of `file`. With `identifier`, the data records the file's resource
/// identifier; without it, the data records no identifier at all.
fn bookmark_data(file: &Path, identifier: bool) -> Retained<NSAppleEventDescriptor> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(file.to_str().expect("test paths are UTF-8")));
    // SAFETY: NSURLFileResourceIdentifierKey is an immutable NSString constant that Foundation initializes before any
    // code of the app runs.
    let key = unsafe { NSURLFileResourceIdentifierKey };
    let keys = NSArray::from_slice(&[key]);
    let keys = identifier.then_some(&*keys);
    // SAFETY: -[NSURL bookmarkDataWithOptions:includingResourceValuesForKeys:relativeToURL:error:] takes an
    // NSUInteger, two nullable objects and a nullable NSError**, and returns a nullable NSData; the keys are an array of
    // NSString keys or nil, a nil base URL and a null error pointer are all allowed. objc2-foundation binds this selector
    // behind its NSArray and NSError features, which the crate enables.
    let data: Option<Retained<NSData>> = unsafe {
        msg_send![&url, bookmarkDataWithOptions: 0usize, includingResourceValuesForKeys: keys,
            relativeToURL: None::<&NSURL>, error: std::ptr::null_mut::<*mut AnyObject>()]
    };
    let data = data.expect("bookmark data");
    // SAFETY: +[NSAppleEventDescriptor descriptorWithDescriptorType:data:] takes a DescType (a FourCharCode, whose ABI
    // is u32) and a nullable NSData, and returns a nullable descriptor. objc2-foundation binds it behind its
    // objc2-core-services feature, which this crate does not enable.
    let bookmark: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![NSAppleEventDescriptor::class(), descriptorWithDescriptorType: u32::from_be_bytes(*b"bmrk"), data: &*data] };
    bookmark.expect("a 'bmrk' descriptor")
}

fn file_item(path: PathBuf) -> OpenedItem {
    OpenedItem { path: Some(path), bookmark: false }
}

fn bookmark_item(path: Option<PathBuf>) -> OpenedItem {
    OpenedItem { path, bookmark: true }
}

/// AppleScript's `open POSIX file "…"` without braces makes the `'furl'` itself the direct object. It is one item, and
/// a list holding it yields the same item.
#[test]
fn a_file_url_direct_object_is_one_item() {
    let directory = scratch("direct");
    let file = directory.join("doc.pdf");
    std::fs::write(&file, b"%PDF-1.4\n").expect("create the file");
    let direct = file_url(&file);
    assert_eq!(direct.numberOfItems(), 0);
    assert_eq!(items(&direct), Some(vec![file_item(file.clone())]));
    assert_eq!(items(&list(&[&direct])), Some(vec![file_item(file.clone())]));
    std::fs::remove_dir_all(&directory).expect("clean up");
}

/// A list's items come in their order, and an item whose file is missing keeps its path: existence is checked by the
/// caller, for bookmarks only.
#[test]
fn a_list_gives_each_item_in_order() {
    let directory = scratch("list");
    let file = directory.join("doc.pdf");
    std::fs::write(&file, b"%PDF-1.4\n").expect("create the file");
    let missing = PathBuf::from("/definitely/missing/nowhere.pdf");
    let direct = list(&[&file_url(&file), &file_url(&missing)]);
    assert_eq!(items(&direct), Some(vec![file_item(file.clone()), file_item(missing)]));
    std::fs::remove_dir_all(&directory).expect("clean up");
}

/// The bound: a list of [`MAX_ITEMS`] items is read whole, and one more is refused whole.
#[test]
fn a_list_longer_than_the_bound_is_refused() {
    let file = file_url(Path::new("/tmp/bounded.pdf"));
    let refs: Vec<&NSAppleEventDescriptor> = (0..=MAX_ITEMS).map(|_| &*file).collect();
    assert_eq!(items(&list(&refs)), None);
    assert_eq!(items(&list(&refs[..MAX_ITEMS])).map(|items| items.len()), Some(MAX_ITEMS));
}

/// Nothing to open: a null descriptor and an empty list each yield one item with no path, which the caller drops.
#[test]
fn a_null_descriptor_or_an_empty_list_names_no_file() {
    for direct in [NSAppleEventDescriptor::nullDescriptor(), NSAppleEventDescriptor::listDescriptor()] {
        let items = items(&direct).expect("within the bound");
        assert!(items.iter().all(|item| item.path.is_none() && !item.bookmark), "{items:?}");
    }
}

/// A bookmark that resolves opens the file it names.
#[test]
fn a_resolved_bookmark_opens_its_file() {
    let directory = scratch("bookmark");
    let file = directory.join("doc.pdf");
    std::fs::write(&file, b"%PDF-1.4\n").expect("create the file");
    let direct = bookmark(&file);
    assert_eq!(items(&direct), Some(vec![bookmark_item(Some(file.clone()))]));
    assert_eq!(items(&list(&[&direct])), Some(vec![bookmark_item(Some(file.clone()))]));
    std::fs::remove_dir_all(&directory).expect("clean up");
}

/// A moved file resolves to where it now is, so it opens there.
#[test]
fn a_moved_bookmark_opens_the_file_where_it_now_is() {
    let directory = scratch("moved");
    let before = directory.join("before");
    let after = directory.join("after");
    std::fs::create_dir_all(&before).expect("create the directory");
    std::fs::write(before.join("doc.pdf"), b"%PDF-1.4\n").expect("create the file");
    let direct = bookmark(&before.join("doc.pdf"));
    std::fs::rename(&before, &after).expect("move the directory");
    assert_eq!(items(&direct), Some(vec![bookmark_item(Some(after.join("doc.pdf")))]));
    std::fs::remove_dir_all(&directory).expect("clean up");
}

/// Foundation may return the old name even while the original file still exists at its new name. Both forms of the
/// event must either open the original document or refuse the bookmark.
#[test]
fn a_moved_bookmark_never_opens_the_replacement_at_its_old_name() {
    let directory = scratch("replaced");
    let original = directory.join("original");
    let moved = directory.join("moved");
    std::fs::write(&original, b"original").expect("create the original");
    let direct = bookmark(&original);
    std::fs::rename(&original, &moved).expect("move the original");
    std::fs::write(&original, b"replacement").expect("reuse the old name");

    for descriptor in [list(&[&direct]), direct] {
        let opened = items(&descriptor).expect("within the bound");
        let [item] = opened.as_slice() else { panic!("expected one item, got {opened:?}") };
        assert!(item.bookmark);
        if let Some(path) = &item.path {
            assert_eq!(path, &moved);
        }
    }
    std::fs::remove_dir_all(&directory).expect("clean up");
}

/// A bookmark that records no file identifier cannot show that its file is the one Foundation resolved it to, so it is
/// refused even though its file exists where it resolves.
#[test]
fn a_bookmark_recording_no_identifier_is_refused() {
    let directory = scratch("no-identifier");
    let file = directory.join("doc.pdf");
    std::fs::write(&file, b"%PDF-1.4\n").expect("create the file");
    let direct = bookmark_data(&file, false);
    assert_eq!(items(&direct), Some(vec![bookmark_item(None)]));
    assert_eq!(items(&list(&[&direct])), Some(vec![bookmark_item(None)]));
    std::fs::remove_dir_all(&directory).expect("clean up");
}

/// A stale bookmark, whose file is gone and whose recorded path now holds another file, yields no path: the other file
/// is never opened in its place. Foundation may resolve it to that path, and the identifier check refuses it because
/// the file there has a different identifier. Checked on macOS only.
#[test]
fn a_stale_bookmark_is_not_replaced_by_the_file_now_at_its_path() {
    let directory = scratch("stale");
    let file = directory.join("doc.pdf");
    std::fs::write(&file, b"%PDF-1.4\n").expect("create the file");
    let direct = bookmark(&file);
    std::fs::remove_file(&file).expect("remove the file");
    std::fs::write(&file, b"a different file\n").expect("create another file at the same path");
    let items = items(&direct).expect("one item");
    assert_eq!(items.len(), 1);
    assert!(items[0].bookmark);
    assert_ne!(items[0].path.as_deref(), Some(file.as_path()), "the file now at the recorded path was substituted");
    std::fs::remove_dir_all(&directory).expect("clean up");
}

/// The inbox queues events in arrival order and calls its wake once per event, with no borrow of the inbox held.
#[test]
fn the_inbox_keeps_arrival_order_and_wakes_once_per_event() {
    let inbox = Inbox::default();
    let wakes = Rc::new(Cell::new(0));
    let counted = wakes.clone();
    inbox.set_wake(move || counted.set(counted.get() + 1));
    inbox.push(AppleEvent::Quit);
    inbox.push(AppleEvent::Open(vec![file_item(PathBuf::from("/a.pdf"))]));
    assert_eq!(wakes.get(), 2);
    assert_eq!(inbox.drain(), vec![AppleEvent::Quit, AppleEvent::Open(vec![file_item(PathBuf::from("/a.pdf"))])]);
    assert!(inbox.drain().is_empty());
}
