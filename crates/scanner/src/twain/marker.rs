//! The persistent in-flight marker RFC-0137 §2.2.8 asks for. A TWAIN driver runs inside the app, so a driver that
//! crashes takes the app down with the documents open in it. Before the TWAIN manager loads or a driver opens, the
//! marker file records what is loading and stays locked; a clean close empties it. A marker that still holds text
//! when no one holds its lock was left by a run that stopped with a driver loaded, and nothing loads again until the
//! app has told the person why and they agreed ([`DriverMarker::confirm_reload`]).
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
    /// why before calling [`DriverMarker::confirm_reload`]. `None` when nothing was left, or another app is using
    /// TWAIN now.
    pub fn left_over(&self) -> Result<Option<LeftOver>, ScanError> {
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
    /// what it records now, for the person to see first.
    pub fn confirm_reload(&self, shown: &LeftOver) -> Result<(), ScanError> {
        let mut file = match OpenOptions::new().read(true).write(true).open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(self.failed(&e)),
        };
        self.lock(&file)?;
        match self.read(&mut file)? {
            None => Ok(()),
            Some(left) if left == *shown => file.set_len(0).and_then(|()| file.sync_data()).map_err(|e| self.failed(&e)),
            Some(left) => Err(Self::refused(&left.load)),
        }
    }

    /// Refuse, before anything else is tried, while a marker is left over.
    pub(super) fn check(&self) -> Result<(), ScanError> {
        self.left_over()?.map_or(Ok(()), |left| Err(Self::refused(&left.load)))
    }

    /// Record `load` before it starts, holding the marker until the returned guard ends. A marker left over refuses.
    pub(super) fn begin(&self, load: &DriverLoad) -> Result<InFlight, ScanError> {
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
        Ok(InFlight { file: Some(file), keep: false })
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

    fn read(&self, file: &mut File) -> Result<Option<LeftOver>, ScanError> {
        let mut text = String::new();
        file.seek(SeekFrom::Start(0)).and_then(|_| file.read_to_string(&mut text)).map_err(|e| self.failed(&e))?;
        Ok(DriverLoad::read(&text).map(|load| LeftOver { load, text }))
    }

    fn failed(&self, e: &std::io::Error) -> ScanError {
        ScanError::new(ErrorKind::Other, format!("The TWAIN crash marker {} could not be used: {e}", self.path.display()))
    }
}

/// A load in progress. Ending it empties the marker, unless [`InFlight::keep`] says the driver did not close cleanly;
/// either way the lock goes with the file. Only a run that stops while it is held leaves the marker behind.
pub(super) struct InFlight {
    file: Option<File>,
    keep: bool,
}

impl InFlight {
    /// The driver or manager did not close cleanly: leave the marker for the next run to ask about.
    pub(super) fn keep(&mut self) {
        self.keep = true;
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        if let Some(file) = self.file.take()
            && !self.keep
        {
            // A marker that cannot be emptied stays, and the next load asks first.
            let _ = file.set_len(0).and_then(|()| file.sync_data());
        }
    }
}
