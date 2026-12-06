//! `craft_platform::clipboard`.
#![allow(clippy::unwrap_used, reason = "tests fail by panicking")]

use std::path::PathBuf;
use std::sync::Arc;

use crate::clipboard::*;

fn image(seed: u8) -> ClipboardImage {
    ClipboardImage { width: 4, height: 2, rgba: (0..32).map(|i| i as u8 ^ seed).collect() }
}

// While synthetic, write_text and write_image answer Fenced and the backend keeps the user's
// copy; reads still work; after set_synthetic(false) writes go through.
#[test]
fn synthetic_input_never_replaces_what_the_user_copied() {
    let mut clipboard = Clipboard::new(MemoryClipboard::default());
    // Copied elsewhere: straight to the backend, past the fence.
    clipboard.backend_mut().write(&[Flavor::text("the user's")]).unwrap();
    clipboard.set_synthetic(true);
    assert_eq!(clipboard.write_text("injected").unwrap(), Written::Fenced);
    assert_eq!(clipboard.write_image(&image(1)).unwrap(), Written::Fenced);
    assert_eq!(clipboard.read_text().unwrap().as_deref(), Some("the user's"));
    clipboard.set_synthetic(false);
    assert_eq!(clipboard.write_text("mine").unwrap(), Written::Written);
    assert_eq!(clipboard.read_text().unwrap().as_deref(), Some("mine"));
}

// A paste read off the UI thread keeps a read's limits: the memory backend enforces none, so a
// flavour over the text limit gets through only if `read_later` drops its gate.
#[test]
fn a_later_read_keeps_the_limits_of_a_read_now() {
    let mut clipboard = Clipboard::new(MemoryClipboard::default()).limits(ClipboardLimits { text_bytes: 8, ..ClipboardLimits::DEFAULT });
    assert!(clipboard.read_later(&[TEXT]).unwrap().is_none(), "nothing copied");
    clipboard.backend_mut().write(&[Flavor::text("short")]).unwrap();
    let make = clipboard.read_later(&[TEXT]).unwrap().unwrap();
    assert_eq!(std::thread::spawn(make).join().unwrap().map(|f| f.data), Some(b"short".to_vec()));
    clipboard.backend_mut().write(&[Flavor::text("longer than eight bytes")]).unwrap();
    let make = clipboard.read_later(&[TEXT]).unwrap().unwrap();
    assert!(make().is_none(), "over the text limit");
}

// try_read_later keeps the same limits, and a flavour over one is TooLarge, as a read now is, not nothing.
#[test]
fn a_fallible_later_read_over_a_limit_is_too_large() {
    let limits = ClipboardLimits { text_bytes: 8, image_bytes: 16, ..ClipboardLimits::DEFAULT };
    let mut clipboard = Clipboard::new(MemoryClipboard::default()).limits(limits);
    assert!(clipboard.try_read_later(&[TEXT]).unwrap().is_none(), "nothing copied");
    clipboard.backend_mut().write(&[Flavor::text("short")]).unwrap();
    let make = clipboard.try_read_later(&[TEXT]).unwrap().unwrap();
    assert_eq!(std::thread::spawn(make).join().unwrap().unwrap().map(|f| f.data), Some(b"short".to_vec()));
    clipboard.backend_mut().write(&[Flavor::text("longer than eight bytes")]).unwrap();
    let make = clipboard.try_read_later(&[TEXT]).unwrap().unwrap();
    assert!(matches!(make(), Err(ClipboardError::TooLarge { limit: 8 })), "over the text limit");
    clipboard.backend_mut().write(&[Flavor::rgba8(&image(4))]).unwrap();
    let make = clipboard.try_read_later(&[BITMAP]).unwrap().unwrap();
    assert!(matches!(make(), Err(ClipboardError::TooLarge { limit: 16 })), "over the image limit");
}

/// A clipboard shared by every handle made from it, counting the bitmap reads and the RTF, SVG, PDF and PNG reads
/// that reach it.
#[derive(Clone)]
struct CountedClipboard {
    held: Arc<std::sync::Mutex<MemoryClipboard>>,
    bitmap_reads: Arc<std::sync::atomic::AtomicUsize>,
    encoded_reads: Arc<std::sync::atomic::AtomicUsize>,
    /// A bitmap read answers Busy, as when another read holds the clipboard handle.
    busy: bool,
}

impl ClipboardBackend for CountedClipboard {
    fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
        self.held.lock().unwrap().write(flavors)
    }
    fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        for &mime in mimes {
            if matches!(mime, BITMAP | RGBA8) {
                self.bitmap_reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if self.busy {
                    return Err(ClipboardError::Busy);
                }
            }
            if matches!(mime, RTF | SVG | PDF | PNG | URI_LIST) {
                self.encoded_reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            if let Some(flavor) = self.held.lock().unwrap().read(&[mime], limit)? {
                return Ok(Some(flavor));
            }
        }
        Ok(None)
    }
    fn read_image(&mut self, limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
        self.held.lock().unwrap().read_image(limit)
    }
    fn read_files(&mut self, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        self.held.lock().unwrap().read_files(limit)
    }
    fn has(&mut self, mimes: &[&str]) -> bool {
        self.held.lock().unwrap().has(mimes)
    }
}

fn counted(flavors: &[Flavor]) -> CountedClipboard {
    let mut clipboard = CountedClipboard { held: Arc::default(), bitmap_reads: Arc::default(), encoded_reads: Arc::default(), busy: false };
    clipboard.write(flavors).unwrap();
    clipboard
}

fn read_later_counted(clipboard: &mut CountedClipboard, mimes: &[&str]) -> Option<TryLaterRead> {
    let fresh = clipboard.clone();
    read_later_deferring_bitmaps(clipboard, mimes, u64::MAX, |clipboard, mime| Ok(clipboard.has(&[mime])), move || fresh).unwrap()
}

// With no clipboard backend, a read that reaches a bitmap answers Unavailable, as a plain read does, not nothing.
#[test]
fn a_later_read_of_a_bitmap_without_a_backend_is_unavailable() {
    let mut clipboard = counted(&[]);
    let fresh = clipboard.clone();
    let read = read_later_deferring_bitmaps(&mut clipboard, &[BITMAP], u64::MAX, |_, _| Err(ClipboardError::Unavailable), move || fresh);
    assert!(matches!(read, Err(ClipboardError::Unavailable)));
}

// A bitmap read that fails in the closure (a busy clipboard) returns its error to the caller, not nothing.
#[test]
fn a_later_bitmap_read_that_fails_returns_the_error() {
    let mut clipboard = counted(&[Flavor::rgba8(&image(2))]);
    clipboard.busy = true;
    let make = read_later_counted(&mut clipboard, &[BITMAP]).unwrap();
    assert!(matches!(std::thread::spawn(make).join().unwrap(), Err(ClipboardError::Busy)));
}

// A bitmap the offer does not list is still read, now, as a plain read reads it, and is not dropped.
#[test]
fn a_bitmap_the_offer_misses_is_read_now() {
    let mut clipboard = counted(&[Flavor::rgba8(&image(5))]);
    let fresh = clipboard.clone();
    let make = read_later_deferring_bitmaps(&mut clipboard, &[SVG, BITMAP], u64::MAX, |_, _| Ok(false), move || fresh).unwrap().unwrap();
    assert_eq!(clipboard.bitmap_reads.load(std::sync::atomic::Ordering::SeqCst), 1, "read on the calling thread");
    assert_eq!(make().unwrap().unwrap().rgba8_image(), Some(image(5)));
}

// Paste of a copied bitmap: the call on the UI thread reads no bitmap; the closure, run on another thread, does.
#[test]
fn a_later_read_leaves_the_bitmap_to_the_closure() {
    let mut clipboard = counted(&[Flavor::rgba8(&image(3))]);
    let make = read_later_counted(&mut clipboard, &[SVG, BITMAP]).unwrap();
    assert_eq!(clipboard.bitmap_reads.load(std::sync::atomic::Ordering::SeqCst), 0, "read on the calling thread");
    let flavor = std::thread::spawn(make).join().unwrap().unwrap().unwrap();
    assert_eq!(flavor.rgba8_image(), Some(image(3)));
    assert_eq!(clipboard.bitmap_reads.load(std::sync::atomic::Ordering::SeqCst), 1);
}

// Paste of a copied SVG: the call on the UI thread transfers no SVG bytes, and skips a PDF that is not on offer; the
// closure, run on another thread, reads the SVG.
#[test]
fn a_later_read_leaves_svg_to_the_closure() {
    let mut clipboard = counted(&[Flavor::new(SVG, b"<svg/>".to_vec()), Flavor::rgba8(&image(6))]);
    let make = read_later_counted(&mut clipboard, &[PDF, SVG, BITMAP]).unwrap();
    assert_eq!(clipboard.encoded_reads.load(std::sync::atomic::Ordering::SeqCst), 0, "read on the calling thread");
    assert_eq!(clipboard.bitmap_reads.load(std::sync::atomic::Ordering::SeqCst), 0, "read on the calling thread");
    let flavor = std::thread::spawn(make).join().unwrap().unwrap().unwrap();
    assert_eq!((flavor.mime.as_ref(), flavor.data.as_slice()), (SVG, b"<svg/>".as_slice()));
    assert_eq!(clipboard.encoded_reads.load(std::sync::atomic::Ordering::SeqCst), 1);
}

// Paste of copied rich text: the call on the UI thread reads no RTF, which an X11 owner may send in pieces; the
// closure, run on another thread, reads it.
#[test]
fn a_later_read_leaves_rtf_to_the_closure() {
    let rtf = Flavor::new(RTF, b"{\\rtf1 words}".to_vec());
    let mut clipboard = counted(&[rtf.clone(), Flavor::text("words")]);
    let make = read_later_counted(&mut clipboard, &[RTF, TEXT]).unwrap();
    assert_eq!(clipboard.encoded_reads.load(std::sync::atomic::Ordering::SeqCst), 0, "read on the calling thread");
    let flavor = std::thread::spawn(make).join().unwrap().unwrap().unwrap();
    assert_eq!(flavor.data, rtf.data);
    assert_eq!(clipboard.encoded_reads.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_later_read_leaves_uri_list_transfers_to_the_closure() {
    let files = Flavor::new(URI_LIST, b"file:///a%0D\r\n".to_vec());
    let mut clipboard = counted(&[files.clone(), Flavor::text("names")]);
    let make = read_later_counted(&mut clipboard, &[URI_LIST, TEXT]).unwrap();
    assert_eq!(clipboard.encoded_reads.load(std::sync::atomic::Ordering::SeqCst), 0);
    let flavor = std::thread::spawn(make).join().unwrap().unwrap().unwrap();
    assert_eq!(flavor, files);
    assert_eq!(clipboard.encoded_reads.load(std::sync::atomic::Ordering::SeqCst), 1);

    let mut clipboard = counted(&[Flavor::text("names")]);
    let make = read_later_counted(&mut clipboard, &[URI_LIST, TEXT]).unwrap();
    assert_eq!(make().unwrap().map(|flavor| flavor.data), Some(b"names".to_vec()));
    assert_eq!(clipboard.encoded_reads.load(std::sync::atomic::Ordering::SeqCst), 0);
}

// A format ahead of the bitmap is read now and wins; with no bitmap held, the formats after it are read now. An
// empty clipboard gives no closure, so a later copy can't reach an earlier paste.
#[test]
fn a_later_read_takes_earlier_formats_now_and_reads_past_a_missing_bitmap() {
    let mut clipboard = counted(&[Flavor::text("words"), Flavor::rgba8(&image(1))]);
    let make = read_later_counted(&mut clipboard, &[TEXT, BITMAP]).unwrap();
    assert_eq!(make().unwrap().map(|flavor| flavor.data), Some(b"words".to_vec()));
    assert_eq!(clipboard.bitmap_reads.load(std::sync::atomic::Ordering::SeqCst), 0);

    let mut clipboard = counted(&[Flavor::text("only text")]);
    let make = read_later_counted(&mut clipboard, &[BITMAP, TEXT]).unwrap();
    assert_eq!(make().unwrap().map(|flavor| flavor.data), Some(b"only text".to_vec()));

    assert!(read_later_counted(&mut counted(&[]), &[BITMAP, TEXT]).is_none(), "nothing held");
}

// The web's clipboard is read only inside a paste event; an app that reads it at any other time
// pastes nothing.
#[test]
fn only_a_clipboard_outside_paste_events_is_readable_any_time() {
    assert!(Clipboard::new(MemoryClipboard::default()).readable_any_time());
    assert!(!Clipboard::new(EventClipboard::new(|| 0, |_| Ok(0))).readable_any_time());
}

// A host picks its backend at run time and hands it over boxed; the box answers what the backend
// overrides, not the trait's defaults.
#[test]
fn a_boxed_backend_answers_as_the_backend_it_holds() {
    let event: Box<dyn ClipboardBackend> = Box::new(EventClipboard::new(|| 0, |_| Ok(0)));
    assert!(!Clipboard::new(event).readable_any_time());
    let mut memory: Box<dyn ClipboardBackend> = Box::new(MemoryClipboard::default());
    memory.write(&[Flavor::text("held")]).unwrap();
    assert_eq!(memory.formats(), vec![TEXT.to_owned()]);
}

/// A backend that takes longer to drop than the probe's old 250 ms wait, as an X11 handle does
/// while it hands the copy to the clipboard manager.
struct SlowToDrop(Arc<std::sync::atomic::AtomicBool>);

impl ClipboardBackend for SlowToDrop {
    fn write(&mut self, _flavors: &[Flavor]) -> Result<usize, ClipboardError> {
        Ok(0)
    }
    fn read(&mut self, _mimes: &[&str], _limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        Ok(None)
    }
    fn read_image(&mut self, _limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
        Ok(None)
    }
    fn read_files(&mut self, _limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        Ok(None)
    }
    fn has(&mut self, _mimes: &[&str]) -> bool {
        false
    }
}

impl Drop for SlowToDrop {
    fn drop(&mut self) {
        std::thread::sleep(std::time::Duration::from_millis(400));
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

// Quitting drops the probe before the app's own handle: a probe that stopped waiting early would
// leave its handle the last one alive, and on X11 the copy would be lost at exit.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn dropping_the_probe_waits_until_its_handle_has_dropped() {
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let handle = dropped.clone();
    let probe =
        ClipboardProbe::start(Box::new(move || Box::new(SlowToDrop(handle)) as Box<dyn ClipboardBackend>), vec![TEXT], craft_host::Wake::new(|| {}))
            .unwrap();
    drop(probe);
    assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
}

// Copied files arrive as a text/uri-list. A backend that holds the list but answers no files
// turns every file paste in tests, and in hosts without a system clipboard, into a no-op.
#[test]
fn a_held_uri_list_reads_as_files() {
    let mut clipboard = Clipboard::new(MemoryClipboard::default());
    let list = "# copied\r\nfile:///tmp/a%20b.txt\r\nfile:///tmp/c.csv\r\n";
    clipboard.backend_mut().write(&[Flavor::new(URI_LIST, list.as_bytes().to_vec())]).unwrap();
    let files = clipboard.read_files().unwrap().unwrap();
    assert_eq!(files.len(), 2);
    assert!(files[0].ends_with("a b.txt") && files[1].ends_with("c.csv"));
}

// GNOME Files' own list reads as copied files when no text/uri-list names a local file, and a
// list of more files than the limit (10,000 by default) reads as too large.
#[test]
fn a_gnome_list_reads_as_files_and_a_long_list_is_too_large() {
    let held = |flavors: &[Flavor]| {
        let mut clipboard = Clipboard::new(MemoryClipboard::default());
        clipboard.backend_mut().write(flavors).unwrap();
        clipboard
    };
    let gnome = Flavor::new(GNOME_COPIED_FILES, b"copy\nfile:///tmp/a.svg\nfile:///tmp/b.png".to_vec());
    let files = held(std::slice::from_ref(&gnome)).read_files().unwrap().unwrap();
    assert_eq!(files, [PathBuf::from("/tmp/a.svg"), PathBuf::from("/tmp/b.png")]);
    let remote = Flavor::new(URI_LIST, b"file://server/a.svg\r\n".to_vec());
    assert_eq!(held(&[remote, gnome]).read_files().unwrap().unwrap().len(), 2);
    assert_eq!(ClipboardLimits::DEFAULT.files, 10_000);
    let list = |n: usize| (0..n).map(|i| format!("file:///tmp/f{i}.svg\r\n")).collect::<String>().into_bytes();
    assert_eq!(held(&[Flavor::new(URI_LIST, list(10_000))]).read_files().unwrap().unwrap().len(), 10_000);
    let too_many = held(&[Flavor::new(URI_LIST, list(10_001))]).read_files();
    assert_eq!(too_many, Err(ClipboardError::TooManyFiles { limit: 10_000 }));
    assert_eq!(too_many.unwrap_err().to_string(), "What's on the clipboard is too large to paste (more than 10000 files).");
}

// With no display to reach, a read of copied files answers Unavailable, as other reads do, not nothing.
#[cfg(all(feature = "clipboard-system", unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
#[test]
fn copied_files_without_a_display_are_unavailable() {
    if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return;
    }
    let mut clipboard = SystemClipboard::new();
    assert_eq!(clipboard.read_files(16), Err(ClipboardError::Unavailable));
}
