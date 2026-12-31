//! What can go wrong. The text of each error is for a person, in English and without a path in it.

use std::fmt;
use std::io;

use craft_guard::End;

/// Why the store could not do something.
#[derive(Debug)]
#[non_exhaustive]
pub enum StoreError {
    /// The files or folders of the store could not be changed.
    Files(io::Error),
    /// The system does not say how much space the disk has.
    SpaceUnknown,
    /// The disk has too little space for a download.
    TooLittleSpace {
        /// The bytes that are missing of the download.
        missing: u64,
        /// The bytes that have to stay free.
        reserve: u64,
    },
    /// The model is not one of the store.
    NotOffered,
    /// A checked download is missing files, has files of the wrong size, or was superseded by a later download.
    DownloadGone,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Files(e) => write!(f, "The model's files could not be changed: {}.", e.kind()),
            Self::SpaceUnknown => f.write_str("The system does not say how much space the disk has."),
            Self::TooLittleSpace { missing, reserve } => write!(
                f,
                "There is not enough free space on the disk. The download needs {} MB, and {} MB have to stay free.",
                missing / 1_000_000,
                reserve / 1_000_000
            ),
            Self::NotOffered => f.write_str("This model is not available here."),
            Self::DownloadGone => f.write_str("The checked download is no longer available. Install the model again."),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Files(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        Self::Files(e)
    }
}

/// Why a model was not downloaded or not installed.
#[derive(Debug)]
#[non_exhaustive]
pub enum DownloadError {
    /// The store could not get ready, or could not put the model in its place.
    Store(StoreError),
    /// The disk became full. What there was of the download is removed.
    DiskFull,
    /// The caller stopped the download. What there was of it is removed.
    Stopped,
    /// A file could not be loaded, or is not the expected one. The text is the worker's.
    Failed(String),
    /// The worker went over a limit and was ended.
    Limit {
        /// How it ended.
        end: End,
        /// Why, as the second half of a sentence.
        reason: String,
    },
    /// The worker could not be started or watched.
    NotStarted(io::Error),
    /// The worker ended without a valid result.
    Crashed(End),
}

impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(e) => e.fmt(f),
            Self::DiskFull => f.write_str("The disk became full, so the download was stopped and removed."),
            Self::Stopped => f.write_str("The download was stopped."),
            Self::Failed(text) => f.write_str(text),
            Self::Limit { reason, .. } => write!(f, "The download was stopped, because {reason}."),
            Self::NotStarted(_) | Self::Crashed(_) => f.write_str("The download stopped unexpectedly. Try again."),
        }
    }
}

impl std::error::Error for DownloadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            // the text is the one of the store's error, so the source is what is behind it
            Self::Store(e) => e.source(),
            Self::NotStarted(e) => Some(e),
            _ => None,
        }
    }
}

impl From<StoreError> for DownloadError {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}
