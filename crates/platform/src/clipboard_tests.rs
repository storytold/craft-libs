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

/// A clipboard shared by every handle made from it, counting the bitmap reads and the RTF, SVG, PDF, PNG, EMF and EPS
/// reads that reach it.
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
            if matches!(mime, RTF | SVG | PDF | PNG | EMF | EPS | URI_LIST) {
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
    fn try_read_later_with_text(&mut self, mimes: &[&str], limit: u64, _text_limit: u64) -> Result<Option<TryLaterReadWithText>, ClipboardError> {
        let held = Arc::clone(&self.held);
        let mimes: Vec<_> = mimes.iter().map(|mime| (*mime).to_owned()).collect();
        Ok(Some(Box::new(move || {
            let mimes: Vec<_> = mimes.iter().map(String::as_str).collect();
            let mut held = held.lock().unwrap();
            let Some(flavor) = held.read(&mimes, limit)? else { return Ok(None) };
            let text = held.read(&[TEXT], u64::MAX)?.map(|text| text.data);
            Ok(Some(FlavorWithText { flavor, text }))
        })))
    }
}

fn counted(flavors: &[Flavor]) -> CountedClipboard {
    let mut clipboard = CountedClipboard { held: Arc::default(), bitmap_reads: Arc::default(), encoded_reads: Arc::default(), busy: false };
    clipboard.write(flavors).unwrap();
    clipboard
}

#[test]
fn a_later_read_carries_the_text_from_acquisition_and_checks_both_limits() {
    let limits = ClipboardLimits { text_bytes: 8, image_bytes: 64, ..ClipboardLimits::DEFAULT };
    let mut backend = counted(&[Flavor::rgba8(&image(1)), Flavor::text("initial")]);
    let mut clipboard = Clipboard::new(Box::new(backend.clone()) as Box<dyn ClipboardBackend>).limits(limits);
    let later = clipboard.try_read_later_with_text(&[BITMAP]).unwrap().unwrap();
    backend.write(&[Flavor::rgba8(&image(2)), Flavor::text("acquired")]).unwrap();
    let read = std::thread::spawn(later).join().unwrap().unwrap().unwrap();
    assert_eq!(read.flavor.data, Flavor::rgba8(&image(2)).data);
    assert_eq!(read.text.as_deref(), Some(b"acquired".as_slice()));

    backend.write(&[Flavor::rgba8(&image(2)), Flavor::text("over the text limit")]).unwrap();
    let read = clipboard.try_read_later_with_text(&[BITMAP]).unwrap().unwrap()().unwrap().unwrap();
    assert!(read.text.is_none());

    let mut clipboard = clipboard.limits(ClipboardLimits { image_bytes: 16, ..limits });
    let read = clipboard.try_read_later_with_text(&[BITMAP]).unwrap().unwrap();
    assert!(matches!(read(), Err(ClipboardError::TooLarge { limit: 16 })));
}

#[test]
fn a_backend_without_acquisition_text_can_still_read_a_flavor() {
    let mut clipboard = Clipboard::new(MemoryClipboard::default());
    clipboard.backend_mut().write(&[Flavor::rgba8(&image(1)), Flavor::text("initial")]).unwrap();
    let read = clipboard.try_read_later_with_text(&[BITMAP]).unwrap().unwrap()().unwrap().unwrap();
    assert_eq!(read.flavor.data, Flavor::rgba8(&image(1)).data);
    assert!(read.text.is_none());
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

// Paste of a copied metafile or EPS: the call on the UI thread transfers neither; the closure, run on another
// thread, reads the first one held.
#[test]
fn a_later_read_leaves_emf_and_eps_to_the_closure() {
    for mime in [EMF, EPS] {
        let mut clipboard = counted(&[Flavor::new(mime, b"art".to_vec()), Flavor::text("words")]);
        let make = read_later_counted(&mut clipboard, &[EMF, EPS, TEXT]).unwrap();
        assert_eq!(clipboard.encoded_reads.load(std::sync::atomic::Ordering::SeqCst), 0, "{mime}: read on the calling thread");
        let flavor = std::thread::spawn(make).join().unwrap().unwrap().unwrap();
        assert_eq!((flavor.mime.as_ref(), flavor.data.as_slice()), (mime, b"art".as_slice()));
    }
}

// Paste of copied EPS ahead of a bitmap: the call on the UI thread transfers no EPS bytes and the closure reads them,
// on every platform.
#[test]
fn a_later_read_leaves_eps_before_a_bitmap_to_the_closure() {
    let eps = b"%!PS-Adobe-3.0 EPSF-3.0\n".to_vec();
    let mut clipboard = counted(&[Flavor::new(EPS, eps.clone()), Flavor::rgba8(&image(7))]);
    let make = read_later_counted(&mut clipboard, &[EPS, BITMAP]).unwrap();
    assert_eq!(clipboard.encoded_reads.load(std::sync::atomic::Ordering::SeqCst), 0, "read on the calling thread");
    let flavor = std::thread::spawn(make).join().unwrap().unwrap().unwrap();
    assert_eq!((flavor.mime.as_ref(), flavor.data.as_slice()), (EPS, eps.as_slice()));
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

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_probe_worker_uses_the_background_check_through_a_boxed_backend() {
    struct BackgroundCheck {
        clipboard: MemoryClipboard,
        calls: std::sync::mpsc::Sender<bool>,
    }

    impl ClipboardBackend for BackgroundCheck {
        fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
            self.clipboard.write(flavors)
        }
        fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
            self.clipboard.read(mimes, limit)
        }
        fn read_image(&mut self, limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
            self.clipboard.read_image(limit)
        }
        fn read_files(&mut self, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
            self.clipboard.read_files(limit)
        }
        fn has(&mut self, _mimes: &[&str]) -> bool {
            self.calls.send(false).unwrap();
            false
        }
        fn has_in_background(&mut self, mimes: &[&str]) -> bool {
            assert_eq!(mimes, &[TEXT]);
            self.calls.send(true).unwrap();
            true
        }
    }

    let (calls, called) = std::sync::mpsc::channel();
    let backend: Box<dyn ClipboardBackend> = Box::new(BackgroundCheck { clipboard: MemoryClipboard::default(), calls });
    let mut probe = ClipboardProbe::start(Box::new(move || Box::new(backend)), vec![TEXT], craft_host::Wake::new(|| {})).unwrap();
    assert!(probe.pasteable(true).is_some());
    assert!(called.recv().unwrap(), "the worker calls has_in_background instead of has");
    drop(probe);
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

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn holds_ours_recognizes_a_png_first_bitmap_reencoded_by_the_backend() {
    struct ReencodingPngBackend {
        held_image: Option<ClipboardImage>,
        held_png: Option<Vec<u8>>,
        written_image: Option<u64>,
    }

    impl ClipboardBackend for ReencodingPngBackend {
        fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
            if flavors.iter().any(|flavor| flavor.mime == PNG) {
                let pixels = image(1);
                self.written_image = Some(image_signature(pixels.width, pixels.height, &pixels.rgba));
                self.held_image = Some(pixels);
                // Simulates X11/Windows arboard offering its own PNG encoding instead of the caller's bytes.
                self.held_png = Some(b"backend-reencoded-png".to_vec());
                return Ok(0);
            }
            self.written_image = None;
            self.held_image = None;
            self.held_png = None;
            Ok(0)
        }
        fn read(&mut self, mimes: &[&str], _limit: u64) -> Result<Option<Flavor>, ClipboardError> {
            if mimes.contains(&PNG)
                && let Some(png) = &self.held_png
            {
                return Ok(Some(Flavor::new(PNG, png.clone())));
            }
            Ok(None)
        }
        fn read_image(&mut self, _limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
            Ok(self.held_image.clone())
        }
        fn read_files(&mut self, _limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
            Ok(None)
        }
        fn has(&mut self, mimes: &[&str]) -> bool {
            mimes.contains(&PNG) && self.held_png.is_some()
        }
        fn written_image_signature(&self) -> Option<u64> {
            self.written_image
        }
    }

    let mut clipboard = Clipboard::new(ReencodingPngBackend { held_image: None, held_png: None, written_image: None });
    assert_eq!(clipboard.write(&[Flavor::new(PNG, b"caller-png".to_vec())]).unwrap(), Written::Written);
    assert!(clipboard.holds_ours(), "PNG-first bitmap copy is recognized via pixels when ownership cannot be told");
    assert!(clipboard.is_ours(&image(1)));

    // Another app replacing the clipboard with a different bitmap or text invalidates holds_ours.
    clipboard.backend_mut().write(&[Flavor::text("other")]).unwrap();
    assert!(!clipboard.holds_ours());

    let mut memory = Clipboard::new(MemoryClipboard::default());
    assert_eq!(memory.write(&[Flavor::new(PNG, b"caller-png".to_vec())]).unwrap(), Written::Written);
    assert!(memory.holds_ours(), "backends that store the caller's PNG verbatim still compare the PNG flavor");
}

// A bitmap that matches the written one in its first byte but differs later is another app's copy:
// the signature covers every pixel, and the memory backend cannot tell ownership (`owns()` is None).
#[test]
fn holds_ours_tells_bitmaps_apart_past_their_first_byte() {
    let ours = image(1);
    let mut other = ours.clone();
    other.rgba[9] ^= 0xff;
    assert_eq!(ours.rgba[0], other.rgba[0]);
    assert_ne!(image_signature(ours.width, ours.height, &ours.rgba), image_signature(other.width, other.height, &other.rgba));

    let mut clipboard = Clipboard::new(MemoryClipboard::default());
    assert_eq!(clipboard.backend_mut().owns(), None);
    assert_eq!(clipboard.write_image(&ours).unwrap(), Written::Written);
    assert!(clipboard.holds_ours());
    assert!(!clipboard.is_ours(&other));

    clipboard.backend_mut().write(&[Flavor::rgba8(&other)]).unwrap();
    assert!(!clipboard.holds_ours(), "another app's bitmap of the same size is not ours");

    // The same pixels in a new buffer, as a backend's own encoding decodes back, are still ours.
    clipboard.backend_mut().write(&[Flavor::rgba8(&ClipboardImage { rgba: ours.rgba.to_vec(), ..ours.clone() })]).unwrap();
    assert!(clipboard.holds_ours());
    assert!(clipboard.is_ours(&image(1)));
}

#[cfg(not(target_arch = "wasm32"))]
mod reopen {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use crate::clipboard::{Asker, FIRST_WAIT, Reopen};

    /// A clock that starts now and moves only when told.
    struct Clock(Cell<Instant>);

    impl Clock {
        fn new() -> Self {
            Self(Cell::new(Instant::now()))
        }
        fn now(&self) -> Instant {
            self.0.get()
        }
        fn advance(&self, by: Duration) {
            self.0.set(self.0.get() + by);
        }
    }

    fn fail() -> Result<u8, String> {
        Err("no compositor".into())
    }

    fn name(_: &u8) -> &'static str {
        "fake"
    }

    #[test]
    fn the_paste_check_retries_with_a_growing_wait() {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let (clock, attempts) = (Clock::new(), Cell::new(0));
        let mut cb = Reopen::new(&LOGGED);
        // Every 250 ms for a minute, as `ClipboardProbe` asks.
        for _ in 0..240 {
            let open = || {
                attempts.set(attempts.get() + 1);
                fail()
            };
            assert!(cb.get(Asker::Probe, || clock.now(), open, name).is_none());
            clock.advance(Duration::from_millis(250));
        }
        // 0, 1, 3, 7, 15 and 31 s: not one connection a check.
        assert_eq!(attempts.get(), 6);
        assert!(LOGGED.load(Ordering::Relaxed), "the outage is logged");
    }

    #[test]
    fn the_wait_stops_growing_at_a_minute() {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let (clock, attempts) = (Clock::new(), Cell::new(0));
        let mut cb = Reopen::new(&LOGGED);
        for _ in 0..(20 * 60) {
            let open = || {
                attempts.set(attempts.get() + 1);
                fail()
            };
            let _ = cb.get(Asker::Probe, || clock.now(), open, name);
            clock.advance(Duration::from_secs(1));
        }
        // 0, 1, 3, 7, 15, 31, 63 s, then a minute apart until 20 minutes are up.
        assert_eq!(attempts.get(), 7 + (20 * 60 - 63 - 1) / 60);
    }

    #[test]
    fn a_copy_or_paste_retries_at_most_once_a_second() {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let (clock, attempts) = (Clock::new(), Cell::new(0));
        let mut cb = Reopen::new(&LOGGED);
        let mut ask = |asker| {
            let open = || {
                attempts.set(attempts.get() + 1);
                fail()
            };
            let _ = cb.get(asker, || clock.now(), open, name);
        };
        // Long after the paste check gave up for a minute, a held Ctrl+V for 3 s at 30 a second.
        for _ in 0..8 {
            ask(Asker::Probe);
            clock.advance(Duration::from_secs(70));
        }
        let before = attempts.get();
        for _ in 0..90 {
            ask(Asker::User);
            clock.advance(Duration::from_millis(33));
        }
        assert_eq!(attempts.get() - before, 3);
    }

    #[test]
    fn a_success_is_kept_and_ends_the_outage() {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let clock = Clock::new();
        let mut cb = Reopen::new(&LOGGED);
        assert!(cb.get(Asker::Probe, || clock.now(), fail, name).is_none());
        assert!(LOGGED.load(Ordering::Relaxed));
        assert!(cb.failed());
        clock.advance(FIRST_WAIT);
        assert_eq!(cb.get(Asker::Probe, || clock.now(), || Ok(7), name).copied(), Some(7));
        assert!(!LOGGED.load(Ordering::Relaxed), "the recovery is logged");
        assert!(!cb.failed());
        // Kept: not opened again, even where opening would now fail.
        assert_eq!(cb.get(Asker::Probe, || clock.now(), fail, name).copied(), Some(7));
        assert_eq!(cb.opened().copied(), Some(7));
    }

    #[test]
    fn one_outage_is_logged_once_across_handles() {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let clock = Clock::new();
        let (mut ui, mut probe) = (Reopen::new(&LOGGED), Reopen::new(&LOGGED));
        assert!(probe.get(Asker::Probe, || clock.now(), fail, name).is_none());
        assert!(LOGGED.load(Ordering::Relaxed));
        // The other handle's failure is the same outage: `swap` reports it already logged.
        assert!(ui.get(Asker::User, || clock.now(), fail, name).is_none());
        assert!(LOGGED.load(Ordering::Relaxed));
        assert!(probe.opened().is_none() && ui.opened().is_none());
    }

    #[test]
    fn the_wait_starts_when_a_slow_failure_returns() {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let (clock, attempts) = (Clock::new(), Cell::new(0));
        let mut cb = Reopen::new(&LOGGED);
        let slow_fail = || {
            attempts.set(attempts.get() + 1);
            // The connection attempt takes longer than the wait it earns.
            clock.advance(FIRST_WAIT * 3);
            fail()
        };
        assert!(cb.get(Asker::User, || clock.now(), slow_fail, name).is_none());
        let open = || {
            attempts.set(attempts.get() + 1);
            fail()
        };
        assert!(cb.get(Asker::User, || clock.now(), open, name).is_none());
        assert_eq!(attempts.get(), 1, "no retry straight after a slow failure");
    }

    #[test]
    fn a_retired_handle_waits_and_a_failed_reopen_waits_longer() {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let (clock, attempts) = (Clock::new(), Cell::new(0));
        let mut cb = Reopen::new(&LOGGED);
        // Retiring a handle that isn't open sets no wait.
        cb.retire(clock.now(), "lost");
        assert_eq!(cb.get(Asker::Probe, || clock.now(), || Ok(5), name).copied(), Some(5));
        cb.retire(clock.now(), "lost");
        assert!(cb.opened().is_none() && cb.failed());
        assert!(!LOGGED.load(Ordering::Relaxed), "a retirement is not an outage");
        let mut ask = |by| {
            clock.advance(by);
            let open = || {
                attempts.set(attempts.get() + 1);
                fail()
            };
            cb.get(Asker::Probe, || clock.now(), open, name).is_some()
        };
        assert!(!ask(FIRST_WAIT / 2));
        assert_eq!(attempts.get(), 0, "no reopen before the wait is over");
        assert!(!ask(FIRST_WAIT / 2));
        assert_eq!(attempts.get(), 1);
        // The failed reopen doubles the wait it started from.
        assert!(!ask(FIRST_WAIT));
        assert_eq!(attempts.get(), 1);
        assert!(!ask(FIRST_WAIT));
        assert_eq!(attempts.get(), 2);
    }

    #[test]
    fn a_handle_not_yet_asked_is_neither_open_nor_failed() {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let clock = Clock::new();
        let mut cb = Reopen::<u8>::new(&LOGGED);
        assert!(!cb.failed() && cb.opened().is_none());
        // A first ask always tries, whoever asks.
        assert_eq!(cb.get(Asker::User, || clock.now(), || Ok(3), name).copied(), Some(3));
        assert!(!LOGGED.load(Ordering::Relaxed));
    }
}

const FRAGMENT: &str = "application/x-wordcraft-fragment";

// An app's own type is written with the other flavours of the copy and read back by its MIME type; the copy's text
// stays readable.
#[test]
fn a_custom_flavour_round_trips_beside_the_text() {
    let mut clipboard = Clipboard::new(MemoryClipboard::default());
    let written = clipboard.write(&[Flavor::text("hi"), Flavor::new(FRAGMENT, b"{\"v\":1}".to_vec())]).unwrap();
    assert_eq!(written, Written::Written);
    assert_eq!(clipboard.read(&[FRAGMENT]).unwrap().map(|flavor| flavor.data), Some(b"{\"v\":1}".to_vec()));
    assert_eq!(clipboard.read_text().unwrap().as_deref(), Some("hi"));
    assert!(clipboard.has(&[FRAGMENT]));
}

// A custom flavour over the custom limit is refused on a write, so no reader of this crate meets it, and on a read, so a
// hostile owner's block is never handed on; the limit is its own, not the text or image one.
#[test]
fn a_custom_flavour_over_its_limit_is_refused() {
    let mut clipboard = Clipboard::new(MemoryClipboard::default()).custom_limit(8);
    assert!(matches!(clipboard.write(&[Flavor::text("hi"), Flavor::new(FRAGMENT, vec![b'x'; 9])]), Err(ClipboardError::TooLarge { limit: 8 })));
    assert!(clipboard.read(&[FRAGMENT]).unwrap().is_none(), "a refused write put nothing on the clipboard");
    assert_eq!(clipboard.write(&[Flavor::new(FRAGMENT, vec![b'x'; 8])]).unwrap(), Written::Written);
    assert_eq!(clipboard.read(&[FRAGMENT]).unwrap().map(|flavor| flavor.data.len()), Some(8));

    // Another app's copy, past the backend: the read still stops it.
    clipboard.backend_mut().write(&[Flavor::new(FRAGMENT, vec![b'x'; 9])]).unwrap();
    assert!(matches!(clipboard.read(&[FRAGMENT]), Err(ClipboardError::TooLarge { limit: 8 })));
    let make = clipboard.try_read_later(&[FRAGMENT]).unwrap().unwrap();
    assert!(matches!(make(), Err(ClipboardError::TooLarge { limit: 8 })));
}

// A custom type read beside an image type is transferred under the custom limit, not the larger image one: the
// backend must be asked for it with a limit no larger than the custom limit.
#[test]
fn a_custom_type_beside_an_image_type_is_read_under_the_custom_limit() {
    #[derive(Default)]
    struct Recording {
        asked: Arc<std::sync::Mutex<Vec<(String, u64)>>>,
    }
    impl ClipboardBackend for Recording {
        fn write(&mut self, _flavors: &[Flavor]) -> Result<usize, ClipboardError> {
            Ok(0)
        }
        fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
            self.asked.lock().unwrap().extend(mimes.iter().map(|mime| (mime.to_string(), limit)));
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
    let backend = Recording::default();
    let asked = backend.asked.clone();
    let mut clipboard = Clipboard::new(backend).limits(ClipboardLimits { image_bytes: 1 << 20, ..ClipboardLimits::DEFAULT }).custom_limit(8);
    assert!(clipboard.read(&[FRAGMENT, PNG]).unwrap().is_none());
    assert!(clipboard.try_read_later(&[PNG, FRAGMENT]).unwrap().is_none());
    let asked = asked.lock().unwrap();
    for mime in [FRAGMENT, PNG] {
        assert!(asked.iter().any(|(asked, _)| asked == mime), "{mime} was asked for");
    }
    assert!(asked.iter().filter(|(mime, _)| mime == FRAGMENT).all(|&(_, limit)| limit <= 8), "{asked:?}");
}

// A deferred read of a custom run that reads nothing goes on to the runs after it, each under its own limit.
#[test]
fn a_deferred_custom_read_that_reads_nothing_falls_back_to_the_next_run() {
    struct Vanishing;
    impl ClipboardBackend for Vanishing {
        fn write(&mut self, _flavors: &[Flavor]) -> Result<usize, ClipboardError> {
            Ok(0)
        }
        fn read(&mut self, mimes: &[&str], _limit: u64) -> Result<Option<Flavor>, ClipboardError> {
            Ok(mimes.contains(&TEXT).then(|| Flavor::text("hi")))
        }
        fn read_image(&mut self, _limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
            Ok(None)
        }
        fn read_files(&mut self, _limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
            Ok(None)
        }
        fn has(&mut self, _mimes: &[&str]) -> bool {
            true
        }
        // The offer lists the custom type, but its owner sends nothing once the closure asks.
        fn try_read_later(&mut self, mimes: &[&str], limit: u64) -> Result<Option<TryLaterRead>, ClipboardError> {
            if mimes.contains(&FRAGMENT) {
                return Ok(Some(Box::new(|| Ok(None))));
            }
            Ok(self.read(mimes, limit)?.map(|flavor| Box::new(move || Ok(Some(flavor))) as TryLaterRead))
        }
        fn read_later(&mut self, mimes: &[&str], limit: u64) -> Result<Option<LaterRead>, ClipboardError> {
            let Some(make) = self.try_read_later(mimes, limit)? else { return Ok(None) };
            Ok(Some(Box::new(move || make().ok().flatten())))
        }
    }
    let mut clipboard = Clipboard::new(Vanishing);
    let text = |flavor: Option<Flavor>| flavor.map(|flavor| flavor.data);
    assert_eq!(text(clipboard.read_later(&[FRAGMENT, TEXT]).unwrap().unwrap()()), Some(b"hi".to_vec()));
    assert_eq!(text(clipboard.try_read_later(&[FRAGMENT, TEXT]).unwrap().unwrap()().unwrap()), Some(b"hi".to_vec()));
    let read = clipboard.try_read_later_with_text(&[FRAGMENT, TEXT]).unwrap().unwrap()().unwrap();
    assert_eq!(text(read.map(|read| read.flavor)), Some(b"hi".to_vec()));
}

// What counts as custom: no type the crate reads itself, and no name a platform could not carry. A custom flavour has
// its own limit, apart from the text and image ones.
#[test]
fn only_an_unknown_well_formed_name_is_custom() {
    for known in [TEXT, HTML, RTF, MATHML, PNG, SVG, PDF, EMF, EPS, URI_LIST, BITMAP, RGBA8] {
        assert!(!is_custom(known), "{known}");
    }
    assert!(is_custom(FRAGMENT));
    assert!(!is_custom(""), "an empty name is no type");
    assert!(!is_custom("bad\nname"), "a control character is no type");

    let limits = ClipboardLimits { text_bytes: 4, image_bytes: 4, ..ClipboardLimits::DEFAULT };
    let mut clipboard = Clipboard::new(MemoryClipboard::default()).limits(limits);
    assert_eq!(clipboard.write(&[Flavor::new(FRAGMENT, vec![b'x'; 64])]).unwrap(), Written::Written);
    assert_eq!(clipboard.read(&[FRAGMENT]).unwrap().map(|flavor| flavor.data.len()), Some(64), "the text and image limits don't apply");
}
