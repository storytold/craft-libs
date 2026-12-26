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

/// A clipboard shared by every handle made from it, counting the bitmap reads and the RTF, SVG, PDF, PNG, EMF, EPS and
/// app type reads that reach it.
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
            if matches!(mime, RTF | SVG | PDF | PNG | EMF | EPS | URI_LIST) || is_app_type(mime) {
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

/// Reads `clipboard`'s text as the system clipboard's deferred read observes it ([`observed_text`]), counting the calls.
fn observe_text(clipboard: &CountedClipboard, calls: &Arc<std::sync::atomic::AtomicUsize>) -> impl FnOnce() -> Option<Vec<u8>> + Send + 'static {
    let (mut clipboard, calls) = (clipboard.clone(), Arc::clone(calls));
    move || {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let text = clipboard.read(&[TEXT], u64::MAX);
        observed_text(text, || clipboard.has(&[TEXT]))
    }
}

// A deferred read with text reads the text once the bitmap's bytes have arrived, so a copy made during the transfer
// shows as other text. A read that finds no bitmap observes nothing, and a clipboard without one gives no read at all.
#[test]
fn a_deferred_read_observes_the_text_after_its_transfer() {
    let calls = Arc::default();
    let clipboard = counted(&[Flavor::rgba8(&image(1)), Flavor::text("copied with the bitmap")]);
    let mut transfer = clipboard.clone();
    let read: TryLaterRead = Box::new(move || {
        let bitmap = transfer.read(&[BITMAP], u64::MAX);
        transfer.write(&[Flavor::rgba8(&image(2)), Flavor::text("copied during the transfer")]).unwrap();
        bitmap
    });
    let read = read_later_with_text(Some(read), observe_text(&clipboard, &calls)).unwrap();
    let read = std::thread::spawn(read).join().unwrap().unwrap().unwrap();
    assert_eq!(read.flavor.rgba8_image(), Some(image(1)));
    assert_eq!(read.text.as_deref(), Some(b"copied during the transfer".as_slice()));

    let read = read_later_with_text(Some(Box::new(|| Ok(None))), observe_text(&clipboard, &calls)).unwrap();
    assert!(read().unwrap().is_none());
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1, "observed only after a bitmap arrived");

    let mut no_bitmap = counted(&[Flavor::text("words")]);
    assert!(read_later_with_text(read_later_counted(&mut no_bitmap, &[BITMAP]), observe_text(&no_bitmap, &calls)).is_none());
}

// The text a deferred read observed: what it read, empty text included; no text when it read none and none is
// offered; unknown when the read failed, or read none while text is still offered (an X11 transfer that failed).
#[test]
fn the_observed_text_tells_no_text_from_a_failed_read() {
    let text = |data: &str| Ok(Some(Flavor::text(data)));
    assert_eq!(observed_text(text("words"), || true).as_deref(), Some(b"words".as_slice()));
    assert_eq!(observed_text(text(""), || true), Some(Vec::new()));
    assert_eq!(observed_text(Ok(None), || false), Some(Vec::new()));
    assert_eq!(observed_text(Ok(None), || true), None);
    assert_eq!(observed_text(Err(ClipboardError::TimedOut), || false), None);
}

// A paste's SVG that comes empty or whose transfer fails gives way to the types after it; when none of them reads,
// the failure is the read's error rather than an empty clipboard. A flavor over the limit still ends the read.
#[test]
fn an_empty_or_failed_encoded_read_gives_way_to_the_next_type() {
    let failed = || Err(ClipboardError::Other("the transfer failed".into()));
    for svg in [Ok(Some(Flavor::new(SVG, Vec::new()))), failed()] {
        let paste = |png: Option<Flavor>| {
            let svg = svg.clone();
            first_read(&[SVG, PNG], 8, move |mime| if mime == SVG { svg.clone() } else { Ok(png.clone()) })
        };
        let png = Flavor::new(PNG, b"png".to_vec());
        assert_eq!(paste(Some(png.clone())).unwrap().map(|f| f.mime), Some(png.mime.clone()));
        assert!(paste(None).is_err(), "{svg:?}: the failure, not nothing");
        assert!(matches!(paste(Some(Flavor::new(PNG, vec![0; 9]))), Err(ClipboardError::TooLarge { limit: 8 })));
    }
    let over = first_read(&[SVG, PNG], 8, |mime| {
        if mime == SVG { Err(ClipboardError::TooLarge { limit: 8 }) } else { Ok(Some(Flavor::new(PNG, b"png".to_vec()))) }
    });
    assert!(matches!(over, Err(ClipboardError::TooLarge { .. })), "over the limit ends the read");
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

// Paste of an app's own type: the call on the UI thread transfers none of its bytes, as for the encoded types; the
// closure, run on another thread, reads it.
#[test]
fn a_later_read_leaves_an_app_type_to_the_closure() {
    let mut clipboard = counted(&[Flavor::new(FRAGMENT, b"{}".to_vec()), Flavor::text("words")]);
    let make = read_later_counted(&mut clipboard, &[FRAGMENT, TEXT]).unwrap();
    assert_eq!(clipboard.encoded_reads.load(std::sync::atomic::Ordering::SeqCst), 0, "read on the calling thread");
    let flavor = std::thread::spawn(make).join().unwrap().unwrap().unwrap();
    assert_eq!((flavor.mime.as_ref(), flavor.data.as_slice()), (FRAGMENT, b"{}".as_slice()));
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

/// A clipboard whose owner answers a text or HTML read only once the test lets it: a read on the thread `ui` gets no
/// answer (`TimedOut`), and a read on another thread tells the test its type and then waits for the flavor to answer
/// with.
#[cfg(not(windows))]
#[derive(Clone)]
struct BlockedOwner {
    ui: std::thread::ThreadId,
    asked: std::sync::mpsc::Sender<String>,
    answers: Arc<std::sync::Mutex<std::sync::mpsc::Receiver<Option<Flavor>>>>,
}

#[cfg(not(windows))]
impl ClipboardBackend for BlockedOwner {
    fn write(&mut self, _flavors: &[Flavor]) -> Result<usize, ClipboardError> {
        Err(ClipboardError::Unavailable)
    }
    fn read(&mut self, mimes: &[&str], _limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        for &mime in mimes {
            if std::thread::current().id() == self.ui {
                return Err(ClipboardError::TimedOut);
            }
            self.asked.send(mime.to_owned()).unwrap();
            if let Some(flavor) = self.answers.lock().unwrap().recv().unwrap() {
                return Ok(Some(flavor));
            }
        }
        Ok(None)
    }
    fn read_image(&mut self, _limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
        Ok(None)
    }
    fn read_files(&mut self, _limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        Ok(None)
    }
    fn has(&mut self, mimes: &[&str]) -> bool {
        mimes.iter().any(|mime| matches!(*mime, TEXT | HTML))
    }
}

// Paste of text whose owner does not answer: the call on the UI thread asks the owner for no text or HTML and returns
// at once; the closure, run on another thread, waits for the answer, and goes on from HTML that reads nothing to text.
#[cfg(not(windows))]
#[test]
fn a_later_read_leaves_text_and_html_to_the_closure() {
    for mimes in [&[TEXT][..], &[HTML, TEXT][..]] {
        let (asked, asks) = std::sync::mpsc::channel();
        let (answer, answers) = std::sync::mpsc::channel();
        let mut owner = BlockedOwner { ui: std::thread::current().id(), asked, answers: Arc::new(std::sync::Mutex::new(answers)) };
        let fresh = owner.clone();
        let make = read_later_deferring_bitmaps(&mut owner, mimes, u64::MAX, |owner, mime| Ok(owner.has(&[mime])), move || fresh);
        let make = make.expect("no read on the calling thread").expect("text is on offer");
        assert!(asks.try_recv().is_err(), "{mimes:?}: the owner was asked before the closure ran");
        let paste = std::thread::spawn(make);
        for &mime in mimes {
            assert_eq!(asks.recv().unwrap(), mime);
            answer.send((mime == TEXT).then(|| Flavor::text("words"))).unwrap();
        }
        assert_eq!(paste.join().unwrap(), Ok(Some(Flavor::text("words"))), "{mimes:?}");
    }
}

// A clipboard that offers no text gives no text read, and the bitmap after it is still found.
#[cfg(not(windows))]
#[test]
fn a_later_read_passes_over_text_that_is_not_on_offer() {
    let mut empty = counted(&[]);
    assert!(read_later_counted(&mut empty, &[HTML, TEXT]).is_none());
    let mut bitmap = counted(&[Flavor::rgba8(&image(9))]);
    let make = read_later_counted(&mut bitmap, &[HTML, TEXT, BITMAP]).unwrap();
    assert_eq!(bitmap.bitmap_reads.load(std::sync::atomic::Ordering::SeqCst), 0, "read on the calling thread");
    assert_eq!(make().unwrap().unwrap().rgba8_image(), Some(image(9)));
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

/// A clipboard that, like macOS's, may only be asked from the thread that draws: it records who asked and offers
/// text while `offers` is set.
#[cfg(not(target_arch = "wasm32"))]
struct CallerOnly {
    offers: Arc<std::sync::atomic::AtomicBool>,
    asked: std::sync::mpsc::Sender<std::thread::ThreadId>,
}

#[cfg(not(target_arch = "wasm32"))]
impl ClipboardBackend for CallerOnly {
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
        self.asked.send(std::thread::current().id()).unwrap();
        self.offers.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn caller_thread_only(&self) -> bool {
        true
    }
}

/// A probe for `backend`, and where its wakes arrive.
#[cfg(not(target_arch = "wasm32"))]
fn woken_probe(backend: CallerOnly) -> (ClipboardProbe, std::sync::mpsc::Receiver<()>) {
    let (woken, wakes) = std::sync::mpsc::channel();
    // Boxed, as a host that picks its backend at run time hands it over.
    let backend: Box<dyn ClipboardBackend> = Box::new(backend);
    let wake = craft_host::Wake::new(move || {
        let _ = woken.send(());
    });
    (ClipboardProbe::start(Box::new(move || Box::new(backend)), vec![TEXT], wake).unwrap(), wakes)
}

/// Longer than a loaded machine lets a thread wait: a probe that went wrong fails its test and does not hang it.
#[cfg(not(target_arch = "wasm32"))]
const LONG: std::time::Duration = std::time::Duration::from_secs(20);

// NSPasteboard is not safe to use from two threads, so a backend that says only its caller may ask it must never be
// asked on a thread of the probe's own.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_caller_thread_clipboard_is_only_asked_by_the_caller() {
    let offers = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (asked, askers) = std::sync::mpsc::channel();
    let (mut probe, wakes) = woken_probe(CallerOnly { offers, asked });
    assert!(probe.pasteable(true).is_some(), "the probe is there before it has the clipboard");
    wakes.recv_timeout(LONG).expect("the app is woken to look");
    assert_eq!(probe.pasteable(true), Some(true));
    assert_eq!(probe.pasteable(false), Some(false));
    drop(probe);
    let here = std::thread::current().id();
    let askers: Vec<_> = askers.try_iter().collect();
    assert!(!askers.is_empty() && askers.iter().all(|asker| *asker == here), "the clipboard was asked off the calling thread");
}

// macOS counts a copy when the pasteboard is cleared, before its data is added: a look between the two must not be
// kept until the next copy.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_answer_that_changes_without_a_new_copy_is_seen_at_the_next_look() {
    let offers = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (asked, _askers) = std::sync::mpsc::channel();
    let (mut probe, wakes) = woken_probe(CallerOnly { offers: offers.clone(), asked });
    wakes.recv_timeout(LONG).expect("the app is woken to look");
    assert_eq!(probe.pasteable(true), Some(false));
    offers.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(probe.pasteable(true), Some(true));
}

// A wake draws a frame, and an idle window needs none: the probe looks in every frame drawn anyway. After the one wake
// that hands the clipboard over, nothing is left that could call it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_caller_thread_probe_wakes_the_app_once() {
    let (asked, _askers) = std::sync::mpsc::channel();
    let (mut probe, wakes) = woken_probe(CallerOnly { offers: Arc::default(), asked });
    wakes.recv_timeout(LONG).expect("the app is woken to look");
    assert_eq!(probe.pasteable(true), Some(false));
    // The wake is dropped with the worker, which ends the wait.
    assert_eq!(wakes.recv_timeout(LONG), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
    assert_eq!(probe.pasteable(true), Some(false), "the probe goes on without its worker");
}

// A backend can take long to build: that is the worker's, and the window goes on drawing.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_clipboard_that_is_slow_to_build_does_not_hold_the_caller() {
    let (asked, _askers) = std::sync::mpsc::channel();
    let (go, gone) = std::sync::mpsc::channel();
    let (woken, wakes) = std::sync::mpsc::channel();
    let make = move || -> Box<dyn ClipboardBackend> {
        // Set once the caller went on after `start`.
        let went_on = gone.recv_timeout(LONG).is_ok();
        Box::new(CallerOnly { offers: Arc::new(went_on.into()), asked })
    };
    let wake = craft_host::Wake::new(move || {
        let _ = woken.send(());
    });
    let mut probe = ClipboardProbe::start(Box::new(make), vec![TEXT], wake).unwrap();
    let _ = go.send(());
    assert!(probe.pasteable(true).is_some());
    let _ = wakes.recv_timeout(LONG);
    assert_eq!(probe.pasteable(true), Some(true), "`start` waited for the clipboard to be built");
}

// One that can't be built takes the worker down, not the window: the probe says it is gone, and the app asks in line.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_clipboard_that_fails_to_build_leaves_the_caller_running() {
    let make = || -> Box<dyn ClipboardBackend> { panic!("no clipboard: this test wants the worker to end like this") };
    let (woken, wakes) = std::sync::mpsc::channel();
    let wake = craft_host::Wake::new(move || {
        let _ = woken.send(());
    });
    let mut probe = ClipboardProbe::start(Box::new(make), vec![TEXT], wake).unwrap();
    // The wake is dropped as the worker ends. Its side of the answers goes with it, but not in the same instant.
    assert_eq!(wakes.recv_timeout(LONG), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
    let gone = (0..100_000).any(|_| {
        std::thread::yield_now();
        probe.pasteable(true).is_none()
    });
    assert!(gone, "the probe never says that its worker is gone");
}

// The rule above holds for the real clipboard only if it says it needs it. Asks no pasteboard.
#[cfg(all(target_os = "macos", feature = "clipboard-system"))]
#[test]
fn the_macos_clipboard_asks_to_be_looked_at_by_the_caller() {
    assert!(SystemClipboard::new().caller_thread_only());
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
    // Where a host other than localhost names a network path (Windows), the list names a file and the GNOME list is not read.
    let with_remote = if cfg!(windows) { 1 } else { 2 };
    assert_eq!(held(&[remote, gnome]).read_files().unwrap().unwrap().len(), with_remote);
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
/// The app format of [`FRAGMENT`], registered by the tests that use it.
static FRAGMENT_FORMAT: ClipFormat = ClipFormat { mime: FRAGMENT, macos: "com.example.wordcraft-fragment", windows: "WordCraft Fragment" };

// An app's own type is written with the other flavours of a copy, or alone, and read back by its MIME type; the
// copy's text stays readable, and `has` and `formats` list the type.
#[test]
fn an_app_type_round_trips_beside_the_text_and_alone() {
    FRAGMENT_FORMAT.register();
    let mut clipboard = Clipboard::new(MemoryClipboard::default());
    assert_eq!(clipboard.write(&[Flavor::text("hi"), Flavor::new(FRAGMENT, b"{\"v\":1}".to_vec())]).unwrap(), Written::Written);
    assert_eq!(clipboard.read(&[FRAGMENT]).unwrap().map(|flavor| flavor.data), Some(b"{\"v\":1}".to_vec()));
    assert_eq!(clipboard.read_text().unwrap().as_deref(), Some("hi"));
    assert!(clipboard.has(&[FRAGMENT]));
    assert!(clipboard.formats().iter().any(|mime| mime == FRAGMENT));
    assert_eq!(clipboard.write(&[CRAFT_OBJECTS.flavor(b"objects".to_vec())]).unwrap(), Written::Written);
    assert_eq!(clipboard.read(&[FRAGMENT, CRAFT_OBJECTS.mime]).unwrap().map(|flavor| flavor.data), Some(b"objects".to_vec()));
}

// An app flavour over `app_bytes` is left out of a write or copy and the rest is written, so no reader of this crate
// meets it; one with nothing else left (the others rendered nothing) writes nothing and keeps the earlier snapshot.
// Every read path refuses one, so another owner's block is never handed on. Its limit is its own: the text and image
// limits don't apply to it.
#[test]
fn an_app_flavour_over_its_limit_is_left_out_of_a_write_and_refused_on_every_read() {
    FRAGMENT_FORMAT.register();
    let limits = ClipboardLimits { text_bytes: 4, image_bytes: 4, app_bytes: 8, ..ClipboardLimits::DEFAULT };
    let mut clipboard = Clipboard::new(MemoryClipboard::default()).limits(limits);
    let within = ClipCopy::new([Flavor::new(FRAGMENT, vec![b'x'; 8]).into()]).local(Arc::new(Shapes(1)));
    assert_eq!(clipboard.copy(within), Ok(Written::Written));
    assert_eq!(clipboard.read(&[FRAGMENT]).unwrap().map(|flavor| flavor.data.len()), Some(8), "within its own limit");

    let big = Flavor::new(FRAGMENT, vec![b'y'; 9]);
    let nothing_else = ClipCopy::new([big.clone().into(), CopyPart::later(PNG, || None)]).local(Arc::new(Shapes(2)));
    assert_eq!(clipboard.copy(nothing_else), Err(ClipboardError::TooLarge { limit: 8 }));
    assert_eq!(clipboard.write(std::slice::from_ref(&big)), Err(ClipboardError::TooLarge { limit: 8 }));
    assert_eq!(clipboard.read(&[FRAGMENT]).unwrap().map(|flavor| flavor.data), Some(vec![b'x'; 8]), "the refused writes wrote nothing");
    assert_eq!(clipboard.own_copy::<Shapes>().as_deref(), Some(&Shapes(1)), "and kept the earlier snapshot");

    let over = [Flavor::text("hi"), big];
    let with_text = ClipCopy::new(over.clone().map(CopyPart::from)).local(Arc::new(Shapes(3)));
    assert_eq!(clipboard.copy(with_text), Ok(Written::Written));
    assert_eq!(clipboard.formats(), [TEXT], "the flavour over its limit is left out, the text written");
    assert_eq!(clipboard.own_copy::<Shapes>().as_deref(), Some(&Shapes(3)));
    assert_eq!(clipboard.write(&over), Ok(Written::Written));
    assert_eq!(clipboard.read_text().unwrap().as_deref(), Some("hi"));
    assert_eq!(clipboard.read(&[FRAGMENT]), Ok(None));

    // Another app's copy, past the facade.
    clipboard.backend_mut().write(&over).unwrap();
    assert_eq!(clipboard.read(&[FRAGMENT]), Err(ClipboardError::TooLarge { limit: 8 }));
    assert!(clipboard.read_later(&[FRAGMENT]).unwrap().unwrap()().is_none());
    assert_eq!(clipboard.try_read_later(&[FRAGMENT]).unwrap().unwrap()(), Err(ClipboardError::TooLarge { limit: 8 }));
    assert!(matches!(clipboard.try_read_later_with_text(&[FRAGMENT]).unwrap().unwrap()(), Err(ClipboardError::TooLarge { limit: 8 })));
}

// A read of several types asks the backend under the largest of their limits, and the flavour that comes back is
// checked against its own.
#[test]
fn a_mixed_read_runs_under_the_largest_limit_and_checks_the_flavour_against_its_own() {
    FRAGMENT_FORMAT.register();
    struct Asked(Arc<std::sync::Mutex<Vec<u64>>>, MemoryClipboard);
    impl ClipboardBackend for Asked {
        fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
            self.1.write(flavors)
        }
        fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
            self.0.lock().unwrap().push(limit);
            self.1.read(mimes, limit)
        }
        fn read_image(&mut self, limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
            self.1.read_image(limit)
        }
        fn read_files(&mut self, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
            self.1.read_files(limit)
        }
        fn has(&mut self, mimes: &[&str]) -> bool {
            self.1.has(mimes)
        }
    }
    let asked = Arc::default();
    let limits = ClipboardLimits { text_bytes: 16, image_bytes: 32, app_bytes: 8, ..ClipboardLimits::DEFAULT };
    let mut clipboard = Clipboard::new(Asked(Arc::clone(&asked), MemoryClipboard::default())).limits(limits);
    clipboard.backend_mut().write(&[Flavor::new(FRAGMENT, vec![b'x'; 12])]).unwrap();
    assert_eq!(clipboard.read(&[FRAGMENT, TEXT]), Err(ClipboardError::TooLarge { limit: 8 }), "the fragment's own limit");
    assert!(clipboard.try_read_later(&[PNG, FRAGMENT]).unwrap().is_some());
    assert!(clipboard.read(&[FRAGMENT]).is_err());
    assert_eq!(*asked.lock().unwrap(), [16, 32, 8]);
}

/// What a test copies as its snapshot.
#[derive(Debug, PartialEq)]
struct Shapes(u32);

/// A copy of `n` shapes: their text now and the snapshot.
fn shapes_copy(n: u32) -> ClipCopy {
    ClipCopy::new([Flavor::text(&format!("{n} shapes")).into()]).local(Arc::new(Shapes(n)))
}

// A copy renders its later parts when it is written, in order, and leaves out one that renders nothing; a fenced copy
// renders and writes nothing.
#[test]
fn clip_copy_renders_later_parts_in_order_and_a_fenced_copy_renders_nothing() {
    let rendered = Arc::new(std::sync::Mutex::new(Vec::new()));
    let part = |mime: &'static str, bytes: Option<&'static [u8]>| {
        let rendered = Arc::clone(&rendered);
        CopyPart::later(mime, move || {
            rendered.lock().unwrap().push(mime);
            bytes.map(<[u8]>::to_vec)
        })
    };
    let mut clipboard = Clipboard::new(MemoryClipboard::default());
    let copy = ClipCopy::new([Flavor::text("label").into(), part(SVG, Some(&b"<svg/>"[..])), part(PNG, None), part(HTML, Some(&b"<b>x</b>"[..]))]);
    assert_eq!(clipboard.copy(copy), Ok(Written::Written));
    assert_eq!(*rendered.lock().unwrap(), [SVG, PNG, HTML]);
    assert_eq!(clipboard.formats(), [TEXT, SVG, HTML], "the part that rendered nothing is left out");
    assert_eq!(clipboard.read(&[SVG]).unwrap().unwrap().data, b"<svg/>");

    clipboard.set_synthetic(true);
    assert_eq!(clipboard.copy(ClipCopy::new([part(RTF, Some(&b"{\\rtf1}"[..]))]).local(Arc::new(Shapes(1)))), Ok(Written::Fenced));
    assert_eq!(*rendered.lock().unwrap(), [SVG, PNG, HTML], "a fenced copy renders nothing");
    assert_eq!(clipboard.formats(), [TEXT, SVG, HTML], "a fenced copy writes nothing");
    assert_eq!(clipboard.own_copy::<Shapes>(), None, "a fenced copy keeps no snapshot");
}

// The snapshot comes back while the clipboard holds its copy: not after a plain write, another app's copy, or for
// another type, and not in another Clipboard over its own store. A copy whose parts all render nothing leaves the
// clipboard and the snapshot as they were; a copy with no parts empties the clipboard.
#[test]
fn clip_copy_snapshot_comes_back_until_the_clipboard_changes() {
    let mut clipboard = Clipboard::new(MemoryClipboard::default());
    assert_eq!(clipboard.copy(shapes_copy(1)), Ok(Written::Written));
    assert_eq!(clipboard.own_copy::<Shapes>().as_deref(), Some(&Shapes(1)));
    assert_eq!(clipboard.own_copy::<String>(), None, "a snapshot of another type");

    let formats = clipboard.formats();
    let rendered_nothing = ClipCopy::new([CopyPart::later(PNG, || None)]).local(Arc::new(Shapes(9)));
    assert_eq!(clipboard.copy(rendered_nothing), Err(ClipboardError::NoFormat));
    assert_eq!(clipboard.formats(), formats, "a copy that rendered nothing leaves the clipboard alone");
    assert_eq!(clipboard.own_copy::<Shapes>().as_deref(), Some(&Shapes(1)), "and the earlier snapshot");
    assert_eq!(clipboard.copy(ClipCopy::new([]).local(Arc::new(Shapes(9)))), Ok(Written::Written));
    assert_eq!(clipboard.formats(), Vec::<String>::new(), "a copy with no parts empties the clipboard");
    assert_eq!(clipboard.own_copy::<Shapes>(), None, "and leaves no snapshot");

    assert_eq!(clipboard.write_text("plain"), Ok(Written::Written));
    assert_eq!(clipboard.own_copy::<Shapes>(), None, "a plain write leaves no snapshot");

    assert_eq!(clipboard.copy(shapes_copy(2)), Ok(Written::Written));
    clipboard.backend_mut().write(&[Flavor::text("another app's")]).unwrap();
    assert_eq!(clipboard.own_copy::<Shapes>(), None, "another app replaced the copy");

    assert_eq!(clipboard.copy(shapes_copy(3)), Ok(Written::Written));
    let mut other = Clipboard::new(MemoryClipboard::default());
    assert_eq!(other.own_copy::<Shapes>(), None, "a clipboard of its own doesn't share the snapshot");
    clipboard.forget_ours();
    assert_eq!(clipboard.own_copy::<Shapes>(), None, "forgetting the copy drops its snapshot");
}

/// The OS clipboard as the windows of one process see it: one store, writes numbered in the order they reach it, and
/// an owner signal the test sets. A write can be held after it reaches the store, before it returns.
#[derive(Clone, Default)]
struct ProcessClipboard {
    held: Arc<std::sync::Mutex<MemoryClipboard>>,
    latest: Arc<std::sync::Mutex<u64>>,
    owns: Arc<std::sync::Mutex<Option<bool>>>,
    written: u64,
    hold: Option<Hold>,
}

/// Where a held write says it reached the store, and what it waits on to return.
type Hold = (std::sync::mpsc::SyncSender<()>, Arc<std::sync::Mutex<std::sync::mpsc::Receiver<()>>>);

impl ProcessClipboard {
    fn set_owns(&self, owns: Option<bool>) {
        *self.owns.lock().unwrap() = owns;
    }
}

impl ClipboardBackend for ProcessClipboard {
    fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
        let index = {
            let mut latest = self.latest.lock().unwrap();
            let index = self.held.lock().unwrap().write(flavors)?;
            *latest += 1;
            self.written = *latest;
            index
        };
        if let Some((reached, resume)) = &self.hold {
            reached.send(()).unwrap();
            resume.lock().unwrap().recv().unwrap();
        }
        Ok(index)
    }
    fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        self.held.lock().unwrap().read(mimes, limit)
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
    fn owns(&mut self) -> Option<bool> {
        *self.owns.lock().unwrap()
    }
    fn process_wide(&mut self) -> Option<&mut dyn ProcessWide> {
        Some(self)
    }
}

impl ProcessWide for ProcessClipboard {
    fn written_serial(&mut self) -> u64 {
        self.written
    }
    fn holds_write(&mut self, serial: u64) -> Option<bool> {
        if *self.latest.lock().unwrap() != serial {
            return Some(false);
        }
        self.owns()
    }
}

/// An app's wrapper around the backend it holds: it forwards the required methods, `owns`, and `process_wide` only
/// when `shares` is set.
struct Wrapper<B> {
    inner: B,
    shares: bool,
}

impl<B: ClipboardBackend> ClipboardBackend for Wrapper<B> {
    fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
        self.inner.write(flavors)
    }
    fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        self.inner.read(mimes, limit)
    }
    fn read_image(&mut self, limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
        self.inner.read_image(limit)
    }
    fn read_files(&mut self, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        self.inner.read_files(limit)
    }
    fn has(&mut self, mimes: &[&str]) -> bool {
        self.inner.has(mimes)
    }
    fn owns(&mut self) -> Option<bool> {
        self.inner.owns()
    }
    fn process_wide(&mut self) -> Option<&mut dyn ProcessWide> {
        if self.shares { self.inner.process_wide() } else { None }
    }
}

// Two windows over a process-wide clipboard share the snapshot while the clipboard reports this process owns it; when
// it can't tell, only the window that copied takes it back; a check that answers "not ours" declines it without
// dropping it; a later write in either window, or straight to the backend, retires it. When two windows write at once
// and the first write to reach the clipboard returns last, the snapshot is still the copy the clipboard holds. A
// wrapper that forwards `process_wide` shares the snapshot as its backend does; one that doesn't keeps each window's
// own. One test, as the process-wide snapshot is one slot.
#[test]
fn clip_copy_snapshot_is_shared_by_every_window_on_a_process_wide_clipboard() {
    let os = ProcessClipboard::default();
    os.set_owns(Some(true));
    let mut first = Clipboard::new(Wrapper { inner: os.clone(), shares: true });
    let mut second = Clipboard::new(Wrapper { inner: os.clone(), shares: true });
    assert_eq!(first.copy(shapes_copy(1)), Ok(Written::Written));
    assert_eq!(first.own_copy::<Shapes>().as_deref(), Some(&Shapes(1)), "through a wrapper, the window that copied");
    assert_eq!(second.own_copy::<Shapes>().as_deref(), Some(&Shapes(1)), "through a wrapper, another window");
    assert_eq!(second.write_text("plain"), Ok(Written::Written));
    assert_eq!(first.own_copy::<Shapes>(), None, "through a wrapper, a later write retires the snapshot");
    let mut alone = Clipboard::new(Wrapper { inner: os.clone(), shares: false });
    assert_eq!(alone.copy(shapes_copy(1)), Ok(Written::Written));
    assert_eq!(alone.own_copy::<Shapes>().as_deref(), Some(&Shapes(1)), "a wrapper that doesn't share keeps its own");
    assert_eq!(second.own_copy::<Shapes>(), None, "which another window doesn't see");

    let mut first = Clipboard::new(os.clone());
    let mut second = Clipboard::new(os.clone());
    assert_eq!(first.copy(shapes_copy(1)), Ok(Written::Written));
    assert_eq!(second.own_copy::<Shapes>().as_deref(), Some(&Shapes(1)), "another window takes the snapshot back");
    assert_eq!(first.own_copy::<Shapes>().as_deref(), Some(&Shapes(1)));
    assert!(first.holds_ours());
    assert!(!second.holds_ours(), "the window that didn't write holds nothing");

    os.set_owns(None);
    assert_eq!(first.own_copy::<Shapes>().as_deref(), Some(&Shapes(1)), "the window that copied compares its copy");
    assert_eq!(second.own_copy::<Shapes>(), None, "another window can't tell without the owner signal");

    os.set_owns(Some(false));
    assert_eq!(second.own_copy::<Shapes>(), None, "a check that answers not ours");
    os.set_owns(Some(true));
    assert_eq!(first.own_copy::<Shapes>().as_deref(), Some(&Shapes(1)), "an X11 read that timed out doesn't drop the snapshot");

    assert_eq!(second.copy(shapes_copy(2)), Ok(Written::Written));
    assert_eq!(first.own_copy::<Shapes>().as_deref(), Some(&Shapes(2)), "the last copy of any window");
    assert!(!first.holds_ours(), "another window's write replaced this window's copy");
    assert!(second.holds_ours());
    assert_eq!(first.write_text("plain"), Ok(Written::Written));
    assert_eq!(second.own_copy::<Shapes>(), None, "a plain write in one window retires the other's snapshot");

    assert_eq!(second.copy(shapes_copy(3)), Ok(Written::Written));
    second.backend_mut().write(&[Flavor::text("straight to the backend")]).unwrap();
    assert_eq!(first.own_copy::<Shapes>(), None, "a write past the Clipboard retires the snapshot too");

    let (reached, reach) = std::sync::mpsc::sync_channel(1);
    let (release, resume) = std::sync::mpsc::sync_channel(1);
    let mut held = os.clone();
    held.hold = Some((reached, Arc::new(std::sync::Mutex::new(resume))));
    let mut first = Clipboard::new(held);
    let late = std::thread::spawn(move || {
        assert_eq!(first.copy(shapes_copy(4)), Ok(Written::Written));
        first
    });
    reach.recv().unwrap();
    assert_eq!(second.copy(shapes_copy(5)), Ok(Written::Written));
    release.send(()).unwrap();
    let mut first = late.join().unwrap();
    assert_eq!(first.own_copy::<Shapes>().as_deref(), Some(&Shapes(5)), "the copy that reached the clipboard last");
}

// Every SystemClipboard of the process writes and compares one owner token, so a second window recognises the first
// one's copy.
#[cfg(all(feature = "clipboard-system", not(target_arch = "wasm32")))]
#[test]
fn clip_copy_owner_token_is_one_per_process() {
    let token = *owner_token();
    assert_eq!(std::thread::spawn(|| *owner_token()).join().unwrap(), token);
    assert_ne!(token, [0; 16]);
}
