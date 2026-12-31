//! The program's side of a download: it starts a worker and watches it.

use std::cell::Cell;
use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use craft_guard::{End, Limits, Record, write_head};

use crate::error::{DownloadError, StoreError};
use crate::model::Model;
use crate::store::Store;
use crate::worker::{Head, kind};

/// How to run a download.
#[derive(Debug)]
#[non_exhaustive]
pub struct Download {
    /// Starts a program that calls [`download_worker`](crate::download_worker), such as this program with an
    /// argument of its own. The store sets its current folder and closes its standard error, because what a
    /// worker prints about a failure can have a path in it.
    /// Use an absolute path for a program outside `PATH`, such as the path returned by `std::env::current_exe`.
    pub worker: Command,
    /// The name and version of the program, for the servers that it asks.
    pub user_agent: String,
    /// Whether the files may come only from encrypted addresses.
    pub https_only: bool,
    /// What the worker may use. It keeps nothing in memory but its buffers.
    pub limits: Limits,
}

impl Download {
    /// A download from encrypted addresses that may take a day and 300 MB of memory, and that ends when nothing
    /// arrives for two minutes.
    pub fn new(worker: Command, user_agent: impl Into<String>) -> Self {
        let mut limits = Limits::new(Duration::from_secs(24 * 60 * 60), 300_000_000);
        limits.quiet = Duration::from_secs(120);
        Self { worker, user_agent: user_agent.into(), https_only: true, limits }
    }
}

/// A download whose files were all checked. It can be installed now or by a later download, which finds the
/// files and checks them again.
#[derive(Debug)]
#[must_use = "the model is not installed yet"]
pub struct Downloaded<'a> {
    store: &'a Store,
    model: &'a Model,
    number: u64,
}

impl Downloaded<'_> {
    /// Installs the downloaded model in place of an older revision. After an error, the older revision stays
    /// installed or remains in `parts` for [`Store::open`] to restore if it could not be moved back at once.
    /// It returns [`StoreError::DownloadGone`] if files are missing or have changed size, or if a later
    /// download of the model was started.
    pub fn install(self) -> Result<(), DownloadError> {
        self.store.finish(self.model, self.number).map_err(|e| match e {
            // the files can be the ones of a later download
            StoreError::DownloadGone => e.into(),
            _ if self.store.is_full() => full(self.store, self.model),
            _ => e.into(),
        })
    }
}

impl Store {
    /// Gets the files of `model` and checks their size and SHA-256. It waits for the end, so call it on a
    /// thread of its own. It downloads a model that is installed again.
    ///
    /// `progress` gets the part that is there, from 0 to 1, and `None` when the model has no bytes. `stop`
    /// ends the download and removes what there is of it. After another error the rest stays, and the next
    /// download goes on from there, except when the disk is full.
    pub fn download<'a>(
        &'a self,
        model: &'a Model,
        mut how: Download,
        stop: &AtomicBool,
        mut progress: impl FnMut(Option<f32>),
    ) -> Result<Downloaded<'a>, DownloadError> {
        self.offers(model)?;
        if stop.load(Ordering::Relaxed) {
            self.discard(model)?;
            return Err(DownloadError::Stopped);
        }
        let folder = self.prepare(model);
        if stop.load(Ordering::Relaxed) {
            self.discard(model)?;
            return Err(DownloadError::Stopped);
        }
        let folder = folder?;
        let total = model.bytes();
        let head = Head { https_only: how.https_only, user_agent: how.user_agent, files: model.files.clone() };
        how.worker.current_dir(folder).stderr(Stdio::null());

        let is_full = Cell::new(false);
        let invalid = Cell::new(false);
        let mut done = false;
        let mut error = None;
        let take = |record: Record| match record.kind {
            kind::THERE if !invalid.get() => {
                let Some(there) = there(record.bytes, total) else {
                    invalid.set(true);
                    return;
                };
                progress((total > 0).then_some(there as f32 / total as f32));
                // another program can fill the disk meanwhile
                is_full.set(is_full.get() || self.is_full());
            }
            kind::ERROR => error = Some(String::from_utf8_lossy(&record.bytes).into_owned()),
            kind::DONE => done = true,
            _ => {}
        };
        let input = Box::new(move |to: &mut dyn Write| write_head(to, &head));
        let ends = || invalid.get() || is_full.get() || stop.load(Ordering::Relaxed);
        let end = craft_guard::work(&mut how.worker, &how.limits, &ends, input, take);
        if stop.load(Ordering::Relaxed) {
            self.discard(model)?;
            return Err(DownloadError::Stopped);
        }
        if invalid.get() {
            return Err(DownloadError::Crashed(end.map_err(DownloadError::NotStarted)?));
        }
        match ended(end, &how.limits, error, done) {
            _ if is_full.get() => Err(full(self, model)),
            Ok(()) => Ok(Downloaded { store: self, model, number: self.check(model) }),
            Err(_) if self.is_full() => Err(full(self, model)),
            Err(e) => Err(e),
        }
    }
}

/// The count of a progress record. `None` when it has another length or is above `total`.
fn there(bytes: Vec<u8>, total: u64) -> Option<u64> {
    let count = u64::from_le_bytes(bytes.try_into().ok()?);
    (count <= total).then_some(count)
}

/// Removes the download, and gives the error for a full disk.
fn full(store: &Store, model: &Model) -> DownloadError {
    store.discard(model).map_or_else(DownloadError::Store, |()| DownloadError::DiskFull)
}

/// What the end of the worker means. `error` is what it said, and `done` whether it said that it was done.
fn ended(end: io::Result<End>, limits: &Limits, error: Option<String>, done: bool) -> Result<(), DownloadError> {
    let end = end.map_err(DownloadError::NotStarted)?;
    if let Some(reason) = end.reason(limits) {
        return Err(DownloadError::Limit { end, reason });
    }
    match (end, error) {
        (End::Exit(Some(0)), Some(text)) => Err(DownloadError::Failed(text)),
        (End::Exit(Some(0)), None) if done => Ok(()),
        _ => Err(DownloadError::Crashed(end)),
    }
}

#[cfg(test)]
mod tests {
    use super::{AtomicBool, Command, Download, DownloadError, Downloaded, Duration, End, Limits, Ordering, Store, StoreError, ended, io, there};
    use crate::store::tests::{model, open, place, plenty};

    #[test]
    fn a_download_stopped_before_it_starts_discards_the_partial_file_even_on_a_full_disk() {
        let place = place();
        let a = model("a", "a.bin");
        let parts = open(&place, &[&a], plenty).prepare(&a).unwrap();
        std::fs::write(parts.join("a.bin"), [0; 5]).unwrap();
        let store = open(&place, &[&a], |_| Some(0));
        let how = Download::new(Command::new("unused"), "test");
        assert!(matches!(store.download(&a, how, &AtomicBool::new(true), |_| panic!("Unexpected progress.")), Err(DownloadError::Stopped)));
        assert!(!parts.exists());
    }

    #[test]
    fn a_download_stopped_while_preparation_fails_is_discarded() {
        static STOP: AtomicBool = AtomicBool::new(false);
        let place = place();
        let a = model("a", "a.bin");
        let parts = open(&place, &[&a], plenty).prepare(&a).unwrap();
        std::fs::write(parts.join("a.bin"), [0; 5]).unwrap();
        let store = open(&place, &[&a], |_| {
            STOP.store(true, Ordering::Relaxed);
            Some(0)
        });
        let how = Download::new(Command::new("unused"), "test");
        assert!(matches!(store.download(&a, how, &STOP, |_| panic!("Unexpected progress.")), Err(DownloadError::Stopped)));
        assert!(!parts.exists());
    }

    #[test]
    fn a_progress_record_has_eight_bytes_and_counts_at_most_the_model_size() {
        assert_eq!(there(10u64.to_le_bytes().to_vec(), 10), Some(10));
        assert_eq!(there(11u64.to_le_bytes().to_vec(), 10), None);
        assert_eq!(there(vec![0; 7], 10), None);
        assert_eq!(there(vec![0; 9], 10), None);
    }

    #[test]
    fn a_download_that_fills_the_disk_at_its_end_is_removed() {
        let place = place();
        let a = model("a", "a.bin");
        let (free, full) = (open(&place, &[&a], plenty), open(&place, &[&a], |_| Some(0)));
        let parts = free.prepare(&a).unwrap();
        std::fs::write(parts.join("a.bin"), [0; 10]).unwrap();
        // the last step fails
        std::fs::remove_dir(place.path().join("models")).unwrap();
        let install = |store: &Store| Downloaded { store, model: &a, number: store.check(&a) }.install().unwrap_err();
        assert!(matches!(install(&free), DownloadError::Store(StoreError::Files(_))));
        assert!(parts.exists(), "a later try goes on from there");
        assert!(matches!(install(&full), DownloadError::DiskFull));
        assert!(!parts.exists());
    }

    #[test]
    fn a_download_is_installed_only_while_its_checked_files_are_there() {
        let place = place();
        let a = model("a", "a.bin");
        // there is space for a download when it starts, and the disk is full later
        let store = open(&place, &[&a], |folder| if folder.ends_with("a") { plenty(folder) } else { Some(0) });
        let download = || Downloaded { store: &store, model: &a, number: store.check(&a) };
        let is_gone = |old: Downloaded| matches!(old.install(), Err(DownloadError::Store(StoreError::DownloadGone)));

        let parts = store.prepare(&a).unwrap();
        let old = download();
        // the next download was cut off
        store.prepare(&a).unwrap();
        assert!(is_gone(old));
        assert!(parts.exists(), "the next one goes on from there");

        let old = download();
        store.prepare(&a).unwrap();
        std::fs::write(parts.join("a.bin"), [0; 10]).unwrap();
        let new = download();
        assert!(is_gone(old), "the files are the ones of the next download");
        assert!(new.install().is_ok());

        store.prepare(&a).unwrap();
        let old = download();
        store.discard(&a).unwrap();
        assert!(is_gone(old));
    }

    #[test]
    fn a_worker_is_done_only_when_it_says_so_and_ends_well() {
        let limits = Limits::new(Duration::from_secs(60), 1);
        let ended = |end, error: Option<&str>, done| ended(end, &limits, error.map(str::to_owned), done);
        let well = End::Exit(Some(0));
        assert!(ended(Ok(well), None, true).is_ok());
        assert!(matches!(ended(Ok(well), None, false), Err(DownloadError::Crashed(_))));
        assert!(matches!(ended(Ok(End::Exit(Some(1))), None, true), Err(DownloadError::Crashed(_))));
        assert!(matches!(ended(Ok(End::Signal(9)), None, true), Err(DownloadError::Crashed(_))));
        assert!(matches!(ended(Ok(well), Some("why"), false), Err(DownloadError::Failed(text)) if text == "why"));
        assert!(matches!(ended(Ok(End::Quiet), None, false), Err(DownloadError::Limit { end: End::Quiet, .. })));
        assert!(matches!(ended(Err(io::ErrorKind::NotFound.into()), None, false), Err(DownloadError::NotStarted(_))));
    }
}
