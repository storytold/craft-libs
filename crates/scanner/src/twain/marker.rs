//! The persistent in-flight marker RFC-0137 §2.2.8 asks for. A TWAIN driver runs inside the app, so a driver that
//! crashes takes the app down with the documents open in it. Before the TWAIN manager loads or a driver opens, the
//! marker file records what is loading and stays locked; a clean close empties it. A marker that still holds text
//! when no one holds its lock was left by a run that stopped with a driver loaded, and nothing loads again until the
//! app has told the person why and they agreed ([`DriverMarker::confirm_reload`]). A driver that does not close stays
//! loaded in the app, so its marker stays locked while the app runs: another instance sharing the marker finds TWAIN
//! in use, not a run that stopped.
//!
//! Listing the installed drivers loads each of them briefly, and opening one lists them first, so a marker left over
//! by any of these stops every TWAIN load, not only the driver it names.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::{ErrorKind, ScanError};

const LISTING: &str = "listing";
const DRIVER: &str = "driver";
const OCCURRENCE: &str = "occurrence ";

/// What a marker says was loading.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DriverLoad {
    /// The TWAIN manager, listing the installed drivers.
    Listing,
    /// The driver with this product name.
    Driver(String),
}

impl DriverLoad {
    fn text(&self) -> String {
        match self {
            Self::Listing => format!("{LISTING}\n"),
            Self::Driver(name) => format!("{DRIVER}\n{name}\n"),
        }
    }

    /// The load a marker's text names. Text this did not write still stops the next load, as a listing.
    fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let mut lines = text.lines();
        Some(match (lines.next(), lines.next()) {
            (Some(DRIVER), Some(name)) if !name.trim().is_empty() => Self::Driver(name.trim().to_owned()),
            _ => Self::Listing,
        })
    }

    fn what(&self) -> String {
        match self {
            Self::Listing => "The TWAIN manager was listing the installed scanners".to_owned(),
            Self::Driver(name) => format!("The TWAIN driver \"{name}\" was loaded"),
        }
    }
}

/// One load a marker records, as [`DriverMarker::left_over`] found it. Two loads of the same driver are told apart,
/// so agreeing to reload after one never clears a later one.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LeftOver {
    /// What was loading.
    pub load: DriverLoad,
    /// The marker's whole text, which names the load's occurrence.
    text: String,
}

/// The markers of loads that did not close in this run, each with its file still open and locked. A driver that did
/// not close stays loaded in the app, so its marker stays locked while the app runs: another instance that shares
/// the marker finds TWAIN in use, not a load left over by a run that stopped, and cannot load the manager beside the
/// session still open here. This run reads its own marker through the file it kept, and only a later run answers it: a
/// driver still loaded may yet stop the app. Tests keep them per thread, as they do the record of a session left open,
/// and end the run themselves ([`end_run`]).
#[cfg(not(test))]
static UNCLOSED: std::sync::Mutex<Vec<(PathBuf, File)>> = std::sync::Mutex::new(Vec::new());
#[cfg(test)]
thread_local! {
    static UNCLOSED: std::cell::RefCell<Vec<(PathBuf, File)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(not(test))]
fn unclosed<T>(with: impl FnOnce(&mut Vec<(PathBuf, File)>) -> T) -> T {
    with(&mut UNCLOSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

#[cfg(test)]
fn unclosed<T>(with: impl FnOnce(&mut Vec<(PathBuf, File)>) -> T) -> T {
    UNCLOSED.with(|kept| with(&mut kept.borrow_mut()))
}

/// End this thread's run, as the app stopping does: the markers it kept locked are let go.
#[cfg(test)]
pub(super) fn end_run() {
    unclosed(Vec::clear);
}

/// The refusal while a driver that did not close is still loaded in this run.
pub(super) fn still_loaded() -> ScanError {
    ScanError::new(
        ErrorKind::Busy,
        "A TWAIN driver did not close in this run of the app and may still be running. Restart the app before using TWAIN again.",
    )
}

/// A name for one load, unlike any other this or another run writes.
fn occurrence() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{OCCURRENCE}{}-{since}-{next}\n", std::process::id())
}

/// Where the app keeps its TWAIN crash marker: a file path the app chooses, such as one in its settings folder.
/// Listing and opening take it, and a scanner's jobs keep the one it was opened with, so none loads a driver without
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverMarker {
    path: PathBuf,
}

impl DriverMarker {
    /// The marker at `path`. Its folder must exist; the file is created on the first load.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What was loading when the app last stopped without closing it, read without loading anything: show the person
    /// why before calling [`DriverMarker::confirm_reload`]. `None` when nothing was left, or while TWAIN is in use by
    /// this app or another, as it is by an instance with a driver that did not close until that stops. A load of
    /// this run that did not close is left over too, to show which driver it was; the person answers for it once the
    /// app has been restarted.
    pub fn left_over(&self) -> Result<Option<LeftOver>, ScanError> {
        if let Some(own) = self.kept(|file| self.read(file)) {
            return own;
        }
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(self.failed(&e)),
        };
        match file.try_lock() {
            Ok(()) => self.read(&mut file),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(self.failed(&e)),
        }
    }

    /// The person agreed to load TWAIN again after being told why: `shown` is the [`DriverMarker::left_over`] they
    /// saw. Clears the marker only while it still records that load, the same occurrence of it; a marker another app
    /// or run has since changed, even by loading the same driver again, is not cleared, and `ConfirmReload` names
    /// what it records now, for the person to see first. While a driver that did not close is still loaded in this
    /// run it is `Busy`: that driver may yet stop the app, and the next run must then ask.
    pub fn confirm_reload(&self, shown: &LeftOver) -> Result<(), ScanError> {
        if self.kept(|_| ()).is_some() {
            return Err(still_loaded());
        }
        let mut file = match OpenOptions::new().read(true).write(true).open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(self.failed(&e)),
        };
        self.lock(&file)?;
        self.answer(&mut file, shown)
    }

    /// Empty the marker in `file`, which the caller holds locked, if it still records the load `shown`.
    fn answer(&self, file: &mut File, shown: &LeftOver) -> Result<(), ScanError> {
        match self.read(file)? {
            None => Ok(()),
            Some(left) if left == *shown => file.set_len(0).and_then(|()| file.sync_data()).map_err(|e| self.failed(&e)),
            Some(left) => Err(Self::refused(&left.load)),
        }
    }

    /// Run `with` on the file this run kept for the marker, when a load under it did not close.
    fn kept<T>(&self, with: impl FnOnce(&mut File) -> T) -> Option<T> {
        unclosed(|kept| kept.iter_mut().find(|(path, _)| *path == self.path).map(|(_, file)| with(file)))
    }

    /// Refuse, before anything else is tried, while a marker is left over.
    pub(super) fn check(&self) -> Result<(), ScanError> {
        self.left_over()?.map_or(Ok(()), |left| Err(Self::refused(&left.load)))
    }

    /// Record `load` before it starts, holding the marker until the returned guard ends. A marker left over refuses.
    pub(super) fn begin(&self, load: &DriverLoad) -> Result<InFlight, ScanError> {
        // A load of this run that did not close: its driver is still loaded.
        if self.kept(|_| ()).is_some() {
            return Err(still_loaded());
        }
        let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&self.path).map_err(|e| self.failed(&e))?;
        self.lock(&file)?;
        if let Some(left) = self.read(&mut file)? {
            return Err(Self::refused(&left.load));
        }
        let written = file.write_all((load.text() + &occurrence()).as_bytes()).and_then(|()| file.sync_data());
        if let Err(e) = written {
            let _ = file.set_len(0);
            return Err(self.failed(&e));
        }
        Ok(InFlight { file: Some(file), keep: false, path: self.path.clone() })
    }

    fn refused(left: &DriverLoad) -> ScanError {
        ScanError::new(
            ErrorKind::ConfirmReload,
            format!(
                "{} when the app last stopped without closing it, so the driver may have stopped the app. Ask before \
                 loading TWAIN again.",
                left.what()
            ),
        )
    }

    fn lock(&self, file: &File) -> Result<(), ScanError> {
        match file.try_lock() {
            Ok(()) => Ok(()),
            Err(TryLockError::WouldBlock) => Err(ScanError::new(ErrorKind::Busy, "Another app is using a TWAIN driver. Let it finish first.")),
            Err(TryLockError::Error(e)) => Err(self.failed(&e)),
        }
    }

    /// The load the marker records. Bytes that are not text are read as a load too, which the person can still answer.
    fn read(&self, file: &mut File) -> Result<Option<LeftOver>, ScanError> {
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(0)).and_then(|_| file.read_to_end(&mut bytes)).map_err(|e| self.failed(&e))?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok(DriverLoad::read(&text).map(|load| LeftOver { load, text }))
    }

    fn failed(&self, e: &std::io::Error) -> ScanError {
        ScanError::new(ErrorKind::Other, format!("The TWAIN crash marker {} could not be used: {e}", self.path.display()))
    }
}

/// A load in progress. Ending it empties the marker and lets its lock go. One whose session is still open as it ends
/// keeps the marker its text, and its lock for as long as the app runs; one that [`InFlight::keep`] says did not close
/// cleanly keeps the text. A run that stops while it is held leaves the marker behind too.
pub(super) struct InFlight {
    file: Option<File>,
    keep: bool,
    path: PathBuf,
}

impl InFlight {
    /// The driver did not close when first asked: leave the marker for the next load to ask about, though it may close
    /// when asked again.
    pub(super) fn keep(&mut self) {
        self.keep = true;
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        let Some(file) = self.file.take() else { return };
        if super::ffi::left_open() {
            // The session, which ended before this, is still open: the marker stays locked while the app runs, as the
            // manager or driver is still loaded in it.
            unclosed(|kept| kept.push((std::mem::take(&mut self.path), file)));
        } else if !self.keep {
            // A marker that cannot be emptied stays, and the next load asks first.
            let _ = file.set_len(0).and_then(|()| file.sync_data());
        }
        // A session that closed when asked again leaves the marker its text and lets the lock go with the file: nothing
        // of it is loaded here.
    }
}
