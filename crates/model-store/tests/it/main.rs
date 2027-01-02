//! Downloads with a real worker process. The host of the test gives the files.
#![cfg(any(unix, windows))]

mod host;

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use craft_model_store::{Download, DownloadError, Model, ModelFile, RESERVE, Store, StoreError, StoreOptions};
use sha2::{Digest as _, Sha256};
use tempfile::TempDir;

use host::{Host, Request};

const FILE: &[u8] = b"0123456789";
const LARGE_FILE_BYTES: u64 = 4 << 20;

fn plenty(_: &Path) -> Option<u64> {
    Some(RESERVE + 10)
}

/// A store with one model, which has one file, and the host of that file.
struct Home {
    store: Store,
    host: Host,
    folder: TempDir,
}

impl Home {
    /// The model has the file `m.bin` of 10 bytes.
    fn new(free_space: fn(&Path) -> Option<u64>) -> Self {
        Self::with_size(10, free_space)
    }

    fn with_size(bytes: u64, free_space: fn(&Path) -> Option<u64>) -> Self {
        let (host, folder) = (Host::start(), tempfile::tempdir().unwrap());
        let sum: String = Sha256::digest(FILE).iter().map(|byte| format!("{byte:02x}")).collect();
        let model = Model::new("m", vec![ModelFile::new("m.bin", format!("http://{}/m.bin", host.address), bytes, sum)]);
        let mut options = StoreOptions::default();
        options.free_space = free_space;
        let store = Store::open(folder.path(), vec![model], options).unwrap();
        Self { store, host, folder }
    }

    fn model(&self) -> &Model {
        self.store.find("m").unwrap()
    }

    fn is_installed(&self) -> bool {
        self.store.is_installed(self.model())
    }

    /// Whether there is something of a download.
    fn has_part(&self, file: &str) -> bool {
        self.folder.path().join("parts/m").join(file).exists()
    }

    fn run(&self, https_only: bool, stop: &AtomicBool, progress: impl FnMut(Option<f32>)) -> Result<(), DownloadError> {
        let mut worker = Command::new(craft_testkit::bin_path!("model-store-probe"));
        worker.env("NO_PROXY", "127.0.0.1");
        let mut how = Download::new(worker, "model-store-test/1");
        how.https_only = https_only;
        how.limits.machine = || Some(craft_guard::Machine { total: 32_000_000_000, free: 16_000_000_000 });
        self.store.download(self.model(), how, stop, progress)?.install()
    }

    /// Downloads and installs the model, whose file `answer` sends.
    fn install(&self, answer: impl FnOnce(Request)) -> Result<(), DownloadError> {
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let installs = std::thread::Builder::new().spawn_scoped(scope, || self.run(false, &stop, |_| {})).unwrap();
            answer(self.host.next("/m.bin"));
            installs.join().unwrap()
        })
    }

    fn installed(&self) -> Vec<u8> {
        std::fs::read(self.store.installed_folder(self.model()).unwrap().join("m.bin")).unwrap()
    }
}

#[test]
fn a_model_is_installed_and_removed() {
    let home = Home::new(plenty);
    let mut parts = Vec::new();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let installs = std::thread::Builder::new().spawn_scoped(scope, || home.run(false, &stop, |part| parts.push(part))).unwrap();
        let request = home.host.next("/m.bin");
        assert_eq!(request.header("range"), None);
        assert_eq!(request.header("user-agent"), Some("model-store-test/1"));
        assert_eq!(request.header("accept-encoding"), Some("identity"));
        request.answer(FILE);
        installs.join().unwrap().unwrap();
    });
    assert_eq!(parts.last(), Some(&Some(1.0)));
    assert!(home.is_installed());
    assert_eq!(home.installed(), FILE);
    assert!(!home.has_part(""));
    home.store.remove(home.model()).unwrap();
    assert!(!home.is_installed());
}

#[test]
fn a_download_that_was_cut_off_goes_on_from_there() {
    let home = Home::new(plenty);
    let error = home.install(|request| request.send("200 OK\r\nContent-Length: 10", &FILE[..4])).unwrap_err();
    assert!(error.to_string().contains("cut off"), "{error}");
    assert!(!home.is_installed());
    home.install(|request| {
        assert_eq!(request.header("range"), Some("bytes=4-"));
        request.send("206 Partial Content\r\nContent-Length: 6\r\nContent-Range: bytes 4-9/10", &FILE[4..]);
    })
    .unwrap();
    assert_eq!(home.installed(), FILE);
}

#[test]
fn a_server_that_sends_the_whole_file_again_is_understood() {
    let home = Home::new(plenty);
    home.install(|request| request.send("200 OK\r\nContent-Length: 10", &FILE[..4])).unwrap_err();
    home.install(|request| {
        assert!(request.header("range").is_some());
        request.answer(FILE);
    })
    .unwrap();
    assert_eq!(home.installed(), FILE);
}

#[test]
fn a_file_that_is_wrong_is_removed_and_the_installed_model_stays() {
    let home = Home::new(plenty);
    home.install(|request| request.answer(FILE)).unwrap();
    for (head, body, reason) in [
        ("200 OK\r\nContent-Length: 11", &b"01234567890"[..], "expected size"),
        ("200 OK", b"01234567890", "expected size"),
        ("200 OK\r\nContent-Length: 10", b"012345678X", "SHA-256"),
    ] {
        let error = home.install(|request| {
            assert_eq!(request.header("range"), None, "nothing may be left of the last one");
            request.send(head, body);
        });
        assert!(matches!(&error, Err(DownloadError::Failed(text)) if text.contains(reason)), "{error:?}");
        assert!(!home.has_part("m.bin"));
        assert!(home.is_installed());
    }
    let error = home.install(|request| request.send("404 Not Found\r\nContent-Length: 0", b"")).unwrap_err();
    assert!(error.to_string().contains("404"), "{error}");
    assert_eq!(home.installed(), FILE);
}

#[test]
fn nothing_is_asked_of_a_host_when_a_download_cannot_start() {
    let stop = AtomicBool::new(false);
    // one byte less than the download and the space that has to stay free
    let home = Home::new(|_| Some(RESERVE + 9));
    let error = home.run(false, &stop, |_| {}).unwrap_err();
    assert!(matches!(error, DownloadError::Store(StoreError::TooLittleSpace { .. })), "{error}");
    assert!(!home.host.has_request());

    let home = Home::new(plenty);
    let error = home.run(true, &stop, |_| {}).unwrap_err();
    assert!(matches!(error, DownloadError::Failed(_)), "an address without encryption: {error}");
    assert!(!home.host.has_request());
}

/// The worker must still wait for the rest of the file when the store ends it.
/// A worker that ends by itself at that moment can leave half of a coverage profile.
#[test]
fn a_download_ends_and_is_removed_when_the_disk_becomes_full() {
    let home = Home::with_size(LARGE_FILE_BYTES, full_later);
    let stop = AtomicBool::new(false);
    let reports = AtomicUsize::new(0);
    let error = std::thread::scope(|scope| {
        let installs = std::thread::Builder::new()
            .spawn_scoped(scope, || {
                home.run(false, &stop, |_| {
                    reports.fetch_add(1, Ordering::Relaxed);
                })
            })
            .unwrap();
        let mut request = home.host.next("/m.bin");
        request.send_part(LARGE_FILE_BYTES, &vec![0; 2 << 20]);
        assert!(request.ends_unanswered(), "the worker must end");
        installs.join().unwrap().unwrap_err()
    });
    assert!(matches!(error, DownloadError::DiskFull), "{error}");
    assert!(reports.load(Ordering::Relaxed) > 0, "the store must receive progress before the worker ends");
    assert!(!home.is_installed());
    assert!(!home.has_part(""));
}

/// The folder of the download has enough space, and the disk is full when the store looks at it again.
fn full_later(folder: &Path) -> Option<u64> {
    Some(if folder.ends_with("m") { RESERVE + LARGE_FILE_BYTES } else { RESERVE - 1 })
}

/// The worker fails before it reports any progress.
#[test]
fn a_download_that_fails_on_a_full_disk_is_removed() {
    let home = Home::new(full_later);
    let error = home.install(|request| request.send("200 OK\r\nContent-Length: 10", b"")).unwrap_err();
    assert!(matches!(error, DownloadError::DiskFull), "{error}");
    assert!(!home.is_installed());
    assert!(!home.has_part(""));
}

#[test]
fn a_download_that_is_stopped_leaves_nothing() {
    let home = Home::new(plenty);
    let stop = AtomicBool::new(false);
    let error = std::thread::scope(|scope| {
        let installs = std::thread::Builder::new().spawn_scoped(scope, || home.run(false, &stop, |_| {})).unwrap();
        let request = home.host.next("/m.bin");
        stop.store(true, Ordering::Relaxed);
        assert!(request.ends_unanswered(), "the worker must end");
        installs.join().unwrap().unwrap_err()
    });
    assert!(matches!(error, DownloadError::Stopped), "{error}");
    assert!(!home.has_part(""));
}
